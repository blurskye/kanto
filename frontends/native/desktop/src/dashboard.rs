//! Running work across this computer and its paired machines.
mod data;
mod timeline;
use crate::{
    avatar,
    composer::input::{InputEvent, TextInput},
    icons,
    live::{Live, LiveEvent, MachineKey},
    motion, net,
    session::Session,
    settings::catalog::Page,
    sidebar::Sidebar,
    single_line::SingleLine,
    theme::{px, Theme},
};
use chrono::{Local, TimeZone};
use data::{History, Listing};
use gpui::{
    canvas, div, prelude::*, Animation, AnimationExt, AnyElement, ClickEvent, Context, Entity,
    EventEmitter, Focusable, IntoElement, Render, SharedString, Subscription, Task, Window,
};
use kanto_client::{attention::AttentionConnection, connection::RuntimeConnection};
use kanto_contracts::{
    attention::{AttentionKind, AttentionRow},
    runs::questions::{AnswerQuestion, AskUser, PendingQuestion, QuestionKind},
    runs::{history::RunKind, RunLifecycleState, RunPhase},
    schedules::ScheduleView,
};
use std::{cell::Cell, collections::HashSet, rc::Rc, time::Duration};

pub enum DashboardEvent {
    Open(Session, i64, String),
    Sidebar,
    Schedules(Session),
    Settings(Session, MachineKey, Page, Option<String>),
}
struct Answer {
    session: Session,
    pending: PendingQuestion,
    input: Entity<TextInput>,
    sending: bool,
    error: Option<&'static str>,
}

const ANSWER_ERROR: &str = "Couldn't send your answer. Try again.";

#[derive(Debug, PartialEq)]
enum Actor {
    Bot {
        look: avatar::Look,
        attention: bool,
        working: bool,
    },
    Agent {
        name: String,
        profile: Option<kanto_contracts::configuration::StoredAgent>,
        done: bool,
    },
    Kind,
}

impl Actor {
    fn of(
        bot_id: Option<&str>,
        bots: &[kanto_contracts::bots::Bot],
        attention: bool,
        working: bool,
    ) -> Self {
        match bot_id {
            Some(id) => Self::Bot {
                look: bots
                    .iter()
                    .find(|bot| bot.id == id)
                    .map_or_else(|| avatar::Look::face(id), avatar::Look::of),
                attention,
                working,
            },
            None => Self::Kind,
        }
    }

    fn render(
        self,
        key: String,
        size: f32,
        color: gpui::Hsla,
        host: &avatar::Host,
        theme: Theme,
    ) -> AnyElement {
        let actor = match self {
            Self::Bot {
                look,
                attention,
                working,
            } => avatar::avatar(SharedString::from(key), look, size, theme)
                .attention(attention)
                .working(working)
                .host(host)
                .into_any_element(),
            Self::Agent {
                name,
                profile,
                done,
            } => avatar::agent::face(&name, profile.as_ref(), size.min(22.), done, theme),
            Self::Kind => div()
                .size(px(8.))
                .rounded_full()
                .bg(color)
                .shadow(vec![gpui::BoxShadow {
                    color: gpui::Hsla { a: 0.25, ..color },
                    offset: gpui::point(px(0.), px(0.)),
                    blur_radius: px(0.),
                    spread_radius: px(2.),
                }])
                .into_any_element(),
        };
        div()
            .size(px(size))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .child(actor)
            .into_any_element()
    }
}

pub struct Dashboard {
    session: Session,
    live: Entity<Live>,
    sidebar: Entity<Sidebar>,
    listing: Option<Listing>,
    project: Option<Option<String>>,
    machine: Option<String>,
    menu: bool,
    loading: bool,
    stopping: HashSet<(String, String)>,
    stop_failed: HashSet<(String, String)>,
    answer: Option<Answer>,
    need_error: Option<(MachineKey, String, &'static str)>,
    time: timeline::TimeWindow,
    done_width: Rc<Cell<f32>>,
    _clock: Task<()>,
    _live: Subscription,
    _sidebar: Subscription,
}
impl EventEmitter<DashboardEvent> for Dashboard {}
impl Dashboard {
    pub fn new(
        session: Session,
        live: Entity<Live>,
        sidebar: Entity<Sidebar>,
        cx: &mut Context<Self>,
    ) -> Self {
        // Relative ages advance locally; only the push stream reads data again.
        let clock = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            if this
                .update(cx, |this, cx| {
                    this.time.tick(timeline::now());
                    cx.notify();
                })
                .is_err()
            {
                break;
            }
        });
        let subscription = cx.subscribe(&live, |this: &mut Self, _, event: &LiveEvent, cx| {
            let LiveEvent::Lists(machine) = event;
            let runtime = machine.as_deref().unwrap_or(&this.session.runtime_id);
            let shown = machine.is_none()
                || this.listing.as_ref().is_some_and(|listing| {
                    listing.failed.contains(runtime)
                        || listing.machines.iter().any(|machine| machine.id == runtime)
                });
            if shown && machine_matches(this.machine.as_deref(), runtime) {
                this.need_error = None;
                this.load(cx);
                cx.notify();
            }
        });
        let sidebar_subscription = cx.observe(&sidebar, |_, _, cx| cx.notify());
        let mut dashboard = Self {
            session,
            live,
            sidebar,
            listing: None,
            project: None,
            machine: None,
            menu: false,
            loading: false,
            stopping: HashSet::new(),
            stop_failed: HashSet::new(),
            answer: None,
            need_error: None,
            time: timeline::TimeWindow::new(timeline::now()),
            done_width: Rc::new(Cell::new(0.)),
            _clock: clock,
            _live: subscription,
            _sidebar: sidebar_subscription,
        };
        dashboard.load(cx);
        dashboard
    }
    fn actor(
        &self,
        runtime: &str,
        bot_id: Option<&str>,
        attention: bool,
        working: bool,
        cx: &Context<Self>,
    ) -> Actor {
        let bots = self
            .sidebar
            .read(cx)
            .bots_on(runtime)
            .or_else(|| self.listing.as_ref()?.bots.get(runtime).map(Vec::as_slice));
        Actor::of(bot_id, bots.unwrap_or_default(), attention, working)
    }

    fn worker_actor(&self, run: &data::Running, attention: bool, cx: &Context<Self>) -> Actor {
        let worker = &run.worker;
        if worker.bot_id.is_some() {
            return self.actor(
                &run.machine,
                worker.bot_id.as_deref(),
                attention,
                worker.status.is_active() && !attention,
                cx,
            );
        }
        let agents = self
            .listing
            .as_ref()
            .and_then(|listing| listing.agents.get(&run.machine))
            .map(Vec::as_slice)
            .unwrap_or_default();
        Actor::Agent {
            name: worker.name.clone(),
            profile: avatar::agent::profile(agents, worker.agent_id.as_deref(), &worker.name)
                .cloned(),
            done: !worker.status.is_active(),
        }
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.loading = true;
        let session = self.session.clone();
        // Fetch the range the day controls can show, not just the current viewport.
        net::run(
            cx,
            data::load(session, self.time.earliest, self.time.latest),
            |this, result, cx| {
                this.apply_load(result);
                cx.notify();
            },
        );
    }
    fn apply_load(&mut self, result: Result<Listing, String>) {
        self.loading = false;
        if let Ok(mut listing) = result {
            if let Some(previous) = self.listing.take() {
                listing.merge_previous(previous);
            }
            self.stop_failed.retain(|(runtime, id)| {
                listing
                    .runs
                    .iter()
                    .any(|run| &run.session.runtime_id == runtime && &run.worker.run_id == id)
            });
            self.listing = Some(listing);
        }
    }

    fn stop(&mut self, session: Session, id: String, cx: &mut Context<Self>) {
        let key = (session.runtime_id, id.clone());
        if !self.stopping.insert(key.clone()) {
            return;
        }
        self.stop_failed.remove(&key);
        let connection = session.connection;
        net::run(
            cx,
            async move {
                connection
                    .cancel_run(&id)
                    .await
                    .map_err(|error| error.to_string())
            },
            move |this, result, cx| this.finish_stop(key, result, cx),
        );
        cx.notify();
    }

    fn finish_stop(
        &mut self,
        key: (String, String),
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        self.stopping.remove(&key);
        if result.is_ok() {
            self.load(cx);
        } else {
            self.stop_failed.insert(key);
        }
        cx.notify();
    }

    fn stop_error(&self, key: &(String, String)) -> Option<&'static str> {
        self.stop_failed
            .contains(key)
            .then_some("Couldn't stop. Try again.")
    }

    fn begin_answer(
        &mut self,
        session: Session,
        pending: PendingQuestion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| TextInput::new(cx, "Your answer", false, false));
        cx.subscribe(&input, |this, _, event, cx| {
            if *event == InputEvent::Submit {
                this.send_answer(cx);
            }
        })
        .detach();
        window.focus(&input.focus_handle(cx));
        self.answer = Some(Answer {
            session,
            pending,
            input,
            sending: false,
            error: None,
        });
        cx.notify();
    }

    fn send_answer(&mut self, cx: &mut Context<Self>) {
        let Some(answer) = self.answer.as_mut().filter(|answer| !answer.sending) else {
            return;
        };
        let answers = vec![vec![answer.input.read(cx).text().trim().to_owned()]];
        if (AskUser {
            questions: answer.pending.questions.clone(),
        })
        .validate_answers(&answers)
        .is_err()
        {
            answer.error = Some(ANSWER_ERROR);
            cx.notify();
            return;
        }
        let request = AnswerQuestion {
            question_id: answer.pending.id.clone(),
            answers,
        };
        answer.sending = true;
        answer.error = None;
        let input = answer.input.clone();
        let connection = answer.session.connection.clone();
        net::run(
            cx,
            async move {
                connection
                    .answer_question(request)
                    .await
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            },
            move |this, result, cx| this.finish_answer(&input, result, cx),
        );
        cx.notify();
    }

    fn finish_answer(
        &mut self,
        input: &Entity<TextInput>,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        let Some(answer) = self.answer.as_mut().filter(|answer| answer.input == *input) else {
            return;
        };
        if result.is_ok() {
            if let Some(listing) = &mut self.listing {
                for run in &mut listing.runs {
                    if run.session.runtime_id == answer.session.runtime_id {
                        run.questions
                            .retain(|pending| pending.id != answer.pending.id);
                    }
                }
            }
            self.answer = None;
            self.load(cx);
        } else {
            answer.sending = false;
            answer.error = Some(ANSWER_ERROR);
        }
        cx.notify();
    }

    fn done(&self, theme: Theme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let day = self.time.selected_day();
        let mut completed: Vec<_> =
            self.listing
                .iter()
                .flat_map(|l| &l.history)
                .filter(|run| {
                    machine_matches(self.machine.as_deref(), &run.machine)
                        && project_matches(&self.project, run.project.as_deref())
                        && run.record.settled_at.is_some_and(|at| {
                            Local.timestamp_opt(at, 0).unwrap().date_naive() == day
                        })
                })
                .collect();
        completed.sort_by_key(|run| std::cmp::Reverse(run.record.settled_at));
        let groups = done_groups(completed);
        let measured = self.done_width.clone();
        let owner = cx.entity().downgrade();
        let columns = if measured.get() >= 620. { 2 } else { 1 };
        let mut stacks = vec![
            div().flex_1().min_w_0().flex().flex_col(),
            div().flex_1().min_w_0().flex().flex_col(),
        ];
        let split = groups.len().div_ceil(columns);
        for (index, (name, rows)) in groups.iter().enumerate() {
            let done = rows
                .iter()
                .filter(|run| run.record.status == RunLifecycleState::Completed)
                .count();
            let stopped = rows
                .iter()
                .filter(|run| {
                    matches!(
                        run.record.status,
                        RunLifecycleState::Cancelled | RunLifecycleState::Interrupted
                    )
                })
                .count();
            let counts = [
                (done > 0).then(|| format!("{done} done")),
                (stopped > 0).then(|| format!("{stopped} stopped")),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
            let mut card = div()
                .pt(px(4.))
                .pb(px(6.))
                .mb(px(14.))
                .rounded(px(10.))
                .border_1()
                .border_color(theme.line)
                .bg(theme.content)
                .overflow_hidden()
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(8.))
                        .px(px(14.))
                        .pt(px(8.))
                        .pb(px(6.))
                        .text_size(px(12.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(name.clone())
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_weight(gpui::FontWeight::NORMAL)
                                .text_color(theme.muted)
                                .child(counts),
                        ),
                );
            for run in rows {
                let record = &run.record;
                let stopped = matches!(
                    record.status,
                    RunLifecycleState::Cancelled | RunLifecycleState::Interrupted
                );
                let detail = if stopped {
                    let elapsed = (record.settled_at.unwrap() - record.created_at).max(0);
                    let duration = if elapsed >= 3600 {
                        format!("{}h {:02}m", elapsed / 3600, elapsed % 3600 / 60)
                    } else if elapsed >= 60 {
                        format!("{}m {:02}s", elapsed / 60, elapsed % 60)
                    } else {
                        format!("{elapsed}s")
                    };
                    format!("Stopped after {duration}")
                } else {
                    record.report.clone().unwrap_or_default()
                };
                let id = SharedString::from(format!("done-{}-{}", run.machine, record.run_id));
                let host = avatar::Host::new(SharedString::from(format!("{id}-gaze")), window, cx);
                let color = match record.kind {
                    RunKind::Chat => {
                        gpui::rgb(if window.appearance() == gpui::WindowAppearance::Light {
                            0x2a78d6
                        } else {
                            0x3987e5
                        })
                    }
                    RunKind::Subagent => {
                        gpui::rgb(if window.appearance() == gpui::WindowAppearance::Light {
                            0x1f8f45
                        } else {
                            0x008300
                        })
                    }
                    RunKind::Bot => {
                        gpui::rgb(if window.appearance() == gpui::WindowAppearance::Light {
                            0xe09a00
                        } else {
                            0xc98500
                        })
                    }
                    RunKind::Workflow => {
                        gpui::rgb(if window.appearance() == gpui::WindowAppearance::Light {
                            0xd8578c
                        } else {
                            0xd55181
                        })
                    }
                };
                let actor = if let Some(bot_id) = &record.bot_id {
                    avatar::avatar(
                        id.clone(),
                        run.bot
                            .as_ref()
                            .map(|(_, look)| look.clone())
                            .unwrap_or_else(|| avatar::Look::face(bot_id)),
                        18.,
                        theme,
                    )
                    .host(&host)
                    .into_any_element()
                } else {
                    div()
                        .size(px(8.))
                        .rounded_full()
                        .bg(color)
                        .shadow(vec![gpui::BoxShadow {
                            color: gpui::Hsla {
                                a: 0.25,
                                ..color.into()
                            },
                            offset: gpui::point(px(0.), px(0.)),
                            blur_radius: px(0.),
                            spread_radius: px(2.),
                        }])
                        .into_any_element()
                };
                let session = run.session.clone();
                let keyboard = session.clone();
                let chat = record.chat_id;
                let title = record.title.clone();
                let key_title = title.clone();
                let row = div()
                    .id(id.clone())
                    .relative()
                    .px(px(14.))
                    .py(px(7.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .cursor_pointer()
                    .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                        cx.emit(DashboardEvent::Open(session.clone(), chat, title.clone()))
                    }))
                    .on_key_down(cx.listener(move |_, event: &gpui::KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.emit(DashboardEvent::Open(
                                keyboard.clone(),
                                chat,
                                key_title.clone(),
                            ));
                            cx.stop_propagation();
                        }
                    }));
                let row = motion::feedback(
                    row,
                    gpui::transparent_black(),
                    theme.hover,
                    theme.hover,
                    true,
                )
                .timing(Duration::from_millis(150), motion::ease)
                .focus_outline(theme.secondary)
                .child(host.layer())
                .child(
                    div()
                        .w(px(38.))
                        .flex_none()
                        .font_family(crate::theme::MONO)
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_size(px(11.))
                        .text_color(theme.muted)
                        .child(timeline::clock(record.settled_at.unwrap())),
                )
                .child(
                    div()
                        .w(px(18.))
                        .flex_none()
                        .flex()
                        .justify_center()
                        .child(actor),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .line_height(px(18.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if stopped { theme.secondary } else { theme.text })
                                .single_line()
                                .child(record.title.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .text_color(if stopped {
                                    theme.muted
                                } else {
                                    theme.secondary
                                })
                                .when(stopped, |line| line.italic())
                                .single_line()
                                .child(detail),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(11.))
                        .text_color(theme.muted)
                        .child(run.agent.clone()),
                );
                card = card.child(done_flip(id, row.into_any_element(), theme, window, cx));
            }
            let column = if columns == 2 && index >= split { 1 } else { 0 };
            let stack = std::mem::replace(&mut stacks[column], div());
            stacks[column] = stack.child(done_flip(
                format!("done-group-{name}").into(),
                card.into_any_element(),
                theme,
                window,
                cx,
            ));
        }
        div()
            .relative()
            .flex()
            .gap(px(14.))
            .when(
                groups.is_empty() && self.listing.as_ref().is_some_and(|l| l.history_ready),
                |grid| {
                    grid.child(div().text_size(px(12.)).text_color(theme.muted).child(
                        if self.time.is_today() {
                            "Nothing finished yet today."
                        } else {
                            "Nothing finished that day."
                        },
                    ))
                },
            )
            .when(!groups.is_empty(), |grid| {
                grid.children(stacks.into_iter().take(columns))
            })
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, _, cx| {
                        if measured.replace(f32::from(bounds.size.width))
                            != f32::from(bounds.size.width)
                        {
                            let _ = owner.update(cx, |_, cx| cx.notify());
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
            .into_any_element()
    }

    fn attention_action(
        &mut self,
        key: MachineKey,
        row: AttentionRow,
        dismiss: bool,
        cx: &mut Context<Self>,
    ) {
        self.need_error = None;
        let local = self.session.clone();
        let event_id = row.event_id.clone();
        let source = key.clone();
        net::run(
            cx,
            async move {
                let session = match source.as_deref() {
                    Some(id) => Session::paired(id).await?,
                    None => local,
                };
                if dismiss {
                    session
                        .connection
                        .dismiss_attention(row.event_id.clone())
                        .await
                        .map_err(|e| e.to_string())?;
                }
                Ok::<_, String>((session, row))
            },
            move |this, result, cx| {
                match result {
                    Ok((session, row)) if !dismiss => {
                        let page = match &row.kind {
                            AttentionKind::SecretExpiring { .. } => Some(Page::Secrets),
                            AttentionKind::AccountSignIn { .. } => Some(Page::Providers),
                            AttentionKind::QuotaLow { .. } => Some(Page::Usage),
                            AttentionKind::ConnectorDown { .. } => Some(Page::Bots),
                            _ => None,
                        };
                        if let Some(page) = page {
                            cx.emit(DashboardEvent::Settings(
                                session,
                                key.clone(),
                                page,
                                row.bot_id,
                            ));
                        } else if matches!(row.kind, AttentionKind::ScheduleBlocked { .. }) {
                            cx.emit(DashboardEvent::Schedules(session));
                        } else if let Some(chat) = row.chat_id {
                            cx.emit(DashboardEvent::Open(session, chat, String::new()));
                        }
                    }
                    Ok(_) => {}
                    Err(_) => {
                        let message = if dismiss {
                            "Couldn't dismiss the notice. Try again."
                        } else {
                            "Couldn't open the notice. Try again."
                        };
                        this.need_error = Some((key, event_id, message));
                    }
                }
                cx.notify();
            },
        );
    }

    fn attention_row(
        &self,
        key: &MachineKey,
        name: &str,
        row: &AttentionRow,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let runtime = key.as_deref().unwrap_or(&self.session.runtime_id);
        let bot = self
            .sidebar
            .read(cx)
            .bots_on(runtime)
            .unwrap_or_default()
            .iter()
            .find(|bot| Some(&bot.id) == row.bot_id.as_ref());
        let title = match &row.kind {
            AttentionKind::Question { question } => self
                .listing
                .iter()
                .flat_map(|listing| listing.runs.iter().chain(&listing.finished))
                .find(|run| run.machine == runtime && run.worker.run_id == question.run_id)
                .map(|run| run.worker.name.clone())
                .or_else(|| bot.map(|bot| bot.name.clone()))
                .unwrap_or_default(),
            AttentionKind::BotAsk { bot_name, .. } => bot_name.clone(),
            AttentionKind::FailedRun { title, .. }
            | AttentionKind::ScheduleBlocked { title, .. }
            | AttentionKind::ScheduleResult { title, .. } => title.clone(),
            AttentionKind::ConnectorDown { .. } => bot
                .map(|bot| bot.name.clone())
                .unwrap_or_else(|| name.to_owned()),
            AttentionKind::SecretExpiring { name, .. } => name.clone(),
            AttentionKind::AccountSignIn { label, .. } => label.clone(),
            AttentionKind::QuotaLow { window, .. } => window.clone(),
            AttentionKind::ResetExpiring { .. } | AttentionKind::Changes { .. } => name.to_owned(),
        };
        let detail = match &row.kind {
            AttentionKind::BotAsk {
                action, command, ..
            } => command.as_ref().unwrap_or(action).clone(),
            AttentionKind::Question { question } => question
                .questions
                .iter()
                .map(|q| q.question.as_str())
                .collect::<Vec<_>>()
                .join(" · "),
            _ => String::new(),
        };
        let (action, dismiss) = match &row.kind {
            AttentionKind::Question { .. } => (Some("Answer"), false),
            AttentionKind::SecretExpiring { .. } => (Some("Replace"), false),
            AttentionKind::AccountSignIn { .. } => (Some("Sign in"), false),
            AttentionKind::QuotaLow { .. } => (Some("Usage"), false),
            AttentionKind::ResetExpiring { .. } => (Some("Ignore"), true),
            AttentionKind::ScheduleResult { .. } => (row.chat_id.map(|_| "Open"), false),
            AttentionKind::ScheduleBlocked { .. } => (Some("Fix"), false),
            _ => (None, false),
        };
        let open_title = row.chat_id.is_some()
            || matches!(
                row.kind,
                AttentionKind::ConnectorDown { .. } | AttentionKind::ScheduleBlocked { .. }
            );
        let button = |label: &'static str, suffix: &str, dismiss: bool| {
            let source = key.clone();
            let row = row.clone();
            let keyboard_source = source.clone();
            let keyboard_row = row.clone();
            need_button(
                div()
                    .id(SharedString::from(format!("{}-{suffix}", row.event_id)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.attention_action(source.clone(), row.clone(), dismiss, cx)
                    }))
                    .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            this.attention_action(
                                keyboard_source.clone(),
                                keyboard_row.clone(),
                                dismiss,
                                cx,
                            );
                            cx.stop_propagation();
                        }
                    })),
                true,
                theme,
            )
            .child(label)
        };
        let source = key.clone();
        let open_row = row.clone();
        let keyboard_source = source.clone();
        let keyboard_row = open_row.clone();
        let heading = div()
            .id(SharedString::from(format!("{}-title", row.event_id)))
            .single_line()
            .font_weight(gpui::FontWeight::MEDIUM)
            .child(title)
            .when(open_title, |heading| {
                heading
                    .cursor_pointer()
                    .hover(|style| style.underline())
                    .active(|style| style.underline())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.attention_action(source.clone(), open_row.clone(), false, cx)
                    }))
                    .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            this.attention_action(
                                keyboard_source.clone(),
                                keyboard_row.clone(),
                                false,
                                cx,
                            );
                            cx.stop_propagation();
                        }
                    }))
            });
        let heading = motion::feedback(
            heading,
            gpui::transparent_black(),
            gpui::transparent_black(),
            gpui::transparent_black(),
            open_title,
        )
        .focus_outline(theme.secondary);
        let mut actions = div().flex().items_center().gap(px(6.));
        if row.kind.informational() && !matches!(row.kind, AttentionKind::ResetExpiring { .. }) {
            actions = actions.child(button("Dismiss", "dismiss", true));
        }
        if let Some(action) = action {
            actions = actions.child(button(action, "action", dismiss));
        }
        if let Some((machine, event, message)) = &self.need_error {
            if machine == key && event == &row.event_id {
                actions = actions.child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme.danger)
                        .child(*message),
                );
            }
        }
        let host = avatar::Host::new(
            SharedString::from(format!("need-{runtime}-{}-gaze", row.event_id)),
            window,
            cx,
        );
        let actor = self.actor(
            runtime,
            row.bot_id.as_deref(),
            row.kind.band() != 4,
            false,
            cx,
        );
        motion::feedback(
            div()
                .id(SharedString::from(row.event_id.clone()))
                .relative()
                .px(px(14.))
                .py(px(10.))
                .flex()
                .items_start()
                .gap(px(12.)),
            theme.content,
            theme.hover,
            theme.hover,
            true,
        )
        .timing(Duration::from_millis(150), motion::ease)
        .child(host.layer())
        .child(actor.render(
            format!("need-{runtime}-{}-actor", row.event_id),
            28.,
            theme.muted,
            &host,
            theme,
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .line_height(px(20.))
                        .text_size(px(13.))
                        .child(heading)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .single_line()
                                .text_size(px(12.))
                                .text_color(theme.muted)
                                .child(format!("· {name}")),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .line_height(px(20.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .single_line()
                                .text_size(px(13.))
                                .text_color(theme.secondary)
                                .child(detail),
                        )
                        .child(actions),
                ),
        )
        .into_any_element()
    }

    fn question_row(
        &self,
        run: &data::Running,
        pending: &PendingQuestion,
        row: &AttentionRow,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pending = pending.clone();
        let row_id = format!("{}-{}", run.session.runtime_id, row.event_id);
        let chat = run.worker.chat_id;
        let actor_color = theme.primary;
        let session = run.session.clone();
        let chat_title = run.chat_title.clone();
        let answer = self.answer.as_ref().filter(|answer| {
            answer.pending.id == pending.id && answer.session.runtime_id == session.runtime_id
        });
        let project = [
            self.project
                .is_none()
                .then_some(run.project.as_deref())
                .flatten(),
            self.machine.is_none().then_some(run.machine_name.as_str()),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let host = avatar::Host::new(
            SharedString::from(format!("need-{row_id}-{}-gaze", pending.id)),
            window,
            cx,
        );
        let actor = self.worker_actor(run, true, cx);
        let actor_key = format!("need-{row_id}-{}-actor", pending.id);
        let card_key = row.event_id.clone();
        let card = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div().flex().items_center().gap(px(7.)).child(
                    div()
                        .text_size(px(12.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(run.worker.name.clone()),
                ),
            )
            .child(
                div().text_size(px(12.)).text_color(theme.secondary).child(
                    pending
                        .questions
                        .iter()
                        .map(|q| q.question.as_str())
                        .collect::<Vec<_>>()
                        .join("\n"),
                ),
            );
        let foot = div().flex().items_center().gap(px(6.)).child(
            div()
                .flex_1()
                .text_size(px(11.))
                .text_color(theme.muted)
                .child(project),
        );
        let card = if let Some(answer) = answer {
            card.child(foot)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(div().flex_1().min_w_0().child(answer.input.clone()))
                        .child(need_button(
                            div()
                                .id("dashboard-answer-cancel")
                                .cursor_pointer()
                                .child("Cancel")
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.answer = None;
                                    cx.notify();
                                }))
                                .on_key_down(cx.listener(
                                    |this, event: &gpui::KeyDownEvent, _, cx| {
                                        if matches!(event.keystroke.key.as_str(), "enter" | "space")
                                        {
                                            this.answer = None;
                                            cx.notify();
                                            cx.stop_propagation();
                                        }
                                    },
                                )),
                            true,
                            theme,
                        ))
                        .child(need_button(
                            div().id("dashboard-answer-send").child("Send").when(
                                !answer.sending,
                                |button| {
                                    button
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.send_answer(cx)
                                        }))
                                        .on_key_down(cx.listener(
                                            |this, event: &gpui::KeyDownEvent, _, cx| {
                                                if matches!(
                                                    event.keystroke.key.as_str(),
                                                    "enter" | "space"
                                                ) {
                                                    this.send_answer(cx);
                                                    cx.stop_propagation();
                                                }
                                            },
                                        ))
                                },
                            ),
                            !answer.sending,
                            theme,
                        )),
                )
                .when_some(answer.error, |card, error| {
                    card.child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme.danger)
                            .child(error),
                    )
                })
        } else {
            let keyboard_session = session.clone();
            let keyboard_pending = pending.clone();
            let keyboard_title = chat_title.clone();
            card.child(
                foot.child(need_button(
                    div()
                        .id(SharedString::from(format!(
                            "dashboard-answer-{}-{}",
                            session.runtime_id, pending.id
                        )))
                        .cursor_pointer()
                        .child("Answer")
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            if inline_answer(&pending.questions) {
                                this.begin_answer(session.clone(), pending.clone(), window, cx);
                            } else {
                                cx.emit(DashboardEvent::Open(
                                    session.clone(),
                                    chat,
                                    chat_title.clone(),
                                ));
                            }
                        }))
                        .on_key_down(cx.listener(
                            move |this, event: &gpui::KeyDownEvent, window, cx| {
                                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                    if inline_answer(&keyboard_pending.questions) {
                                        this.begin_answer(
                                            keyboard_session.clone(),
                                            keyboard_pending.clone(),
                                            window,
                                            cx,
                                        );
                                    } else {
                                        cx.emit(DashboardEvent::Open(
                                            keyboard_session.clone(),
                                            chat,
                                            keyboard_title.clone(),
                                        ));
                                    }
                                    cx.stop_propagation();
                                }
                            },
                        )),
                    true,
                    theme,
                )),
            )
        };
        motion::feedback(
            div()
                .id(SharedString::from(card_key))
                .relative()
                .px(px(14.))
                .py(px(10.))
                .flex()
                .items_start()
                .gap(px(12.)),
            theme.content,
            theme.hover,
            theme.hover,
            true,
        )
        .timing(Duration::from_millis(150), motion::ease)
        .child(host.layer())
        .child(actor.render(actor_key, 28., actor_color.into(), &host, theme))
        .child(card)
        .into_any_element()
    }

    fn machine_filter(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        if let Some(listing) = &self.listing {
            if let [machine] = listing.machines.as_slice() {
                return div()
                    .flex_none()
                    .px(px(9.))
                    .py(px(5.4))
                    .rounded(px(6.3))
                    .bg(theme.selected)
                    .text_size(px(10.8))
                    .text_color(theme.secondary)
                    .child(machine.name.clone())
                    .into_any_element();
            }
        }
        let machines = std::iter::once(("All", None)).chain(
            self.listing
                .iter()
                .flat_map(|l| &l.machines)
                .map(|m| (m.name.as_str(), Some(m.id.clone()))),
        );
        let mut group = div()
            .flex()
            .flex_none()
            .p(px(3.))
            .rounded(px(8.))
            .bg(theme.content);
        for (index, (label, machine)) in machines.enumerate() {
            let selected = self.machine == machine;
            group = group.child(
                div()
                    .id(("dashboard-machine", index))
                    .h(px(26.))
                    .px(px(10.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .text_size(px(12.))
                    .text_color(if selected { theme.text } else { theme.muted })
                    .when(selected, |button| button.bg(theme.selected))
                    .cursor_pointer()
                    .hover(move |s| s.bg(theme.hover))
                    .child(label.to_owned())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.machine = machine.clone();
                        cx.notify();
                    })),
            );
        }
        group.into_any_element()
    }

    fn filter(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let title = match &self.project {
            None => "All projects".to_owned(),
            Some(None) => "No project".to_owned(),
            Some(Some(title)) => title.clone(),
        };
        let button = div()
            .id("dashboard-project")
            .h(px(23.4))
            .px(px(7.2))
            .text_color(theme.secondary)
            .bg(theme.panel)
            .rounded(px(6.3))
            .border_1()
            .border_color(theme.line)
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_pointer()
            .child(title)
            .child(icons::icon(icons::CHEVRON_DOWN, px(12.), theme.secondary))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.menu = !this.menu;
                cx.notify();
            }));
        let menu = self.menu.then(|| {
            let mut list = div()
                .w(px(220.))
                .p(px(5.))
                .rounded(px(8.))
                .border_1()
                .border_color(theme.line)
                .bg(theme.raised)
                .child(
                    div()
                        .id("dashboard-all-projects")
                        .p(px(8.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.hover))
                        .child("All projects")
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.project = None;
                            this.menu = false;
                            cx.notify();
                        })),
                );
            if let Some(listing) = &self.listing {
                for (index, project) in listing
                    .projects
                    .iter()
                    .map(Some)
                    .chain(std::iter::once(None))
                    .enumerate()
                {
                    let selected = project.cloned();
                    list = list.child(
                        div()
                            .id(("dashboard-project-choice", index))
                            .p(px(8.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(theme.hover))
                            .child(project.cloned().unwrap_or_else(|| "No project".into()))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.project = Some(selected.clone());
                                this.menu = false;
                                cx.notify();
                            })),
                    );
                }
            }
            list.into_any_element()
        });
        crate::dropdown::floating(
            button,
            menu,
            crate::dropdown::Placement::Below { end: true },
            px(6.),
            cx.listener(|this, _, _, cx| {
                this.menu = false;
                cx.notify();
            }),
        )
    }
}
impl Render for Dashboard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        let runs: Vec<_> = self
            .listing
            .as_ref()
            .into_iter()
            .flat_map(|l| &l.runs)
            .filter(|run| {
                machine_matches(self.machine.as_deref(), &run.machine)
                    && project_matches(&self.project, run.project.as_deref())
            })
            .collect();
        let needs: Vec<_> = self
            .live
            .read(cx)
            .machines()
            .iter()
            .filter_map(|machine| {
                let runtime = machine.key.as_deref().unwrap_or(&self.session.runtime_id);
                machine_matches(self.machine.as_deref(), runtime).then_some(machine)
            })
            .flat_map(|machine| {
                self.live
                    .read(cx)
                    .feed(&machine.key)
                    .into_iter()
                    .flat_map(|feed| &feed.rows)
                    .filter(|row| {
                        let runtime = machine.key.as_deref().unwrap_or(&self.session.runtime_id);
                        let project = self.listing.as_ref().and_then(|listing| {
                            listing
                                .project_names
                                .get(&(runtime.to_owned(), row.project_id.clone()?))
                        });
                        match &self.project {
                            None => true,
                            Some(None) => row.project_id.is_none(),
                            Some(Some(selected)) => project == Some(selected),
                        }
                    })
                    .map(|row| (machine.key.clone(), machine.label.clone(), row.clone()))
                    .collect::<Vec<_>>()
            })
            .collect();
        let waiting = needs.len();
        let header = div()
            .flex_none()
            .h(px(47.))
            .pl(px(14.))
            .pr(px(22.))
            .flex()
            .items_center()
            .gap(px(10.8))
            .border_b_1()
            .border_color(theme.line)
            .child(
                div()
                    .id("dashboard-sidebar")
                    .size(px(29.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icons::icon(icons::PANEL, px(14.4), theme.secondary))
                    .on_click(
                        cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(DashboardEvent::Sidebar)),
                    ),
            )
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_size(px(11.7))
                    .child("Dashboard"),
            )
            .when(waiting > 0, |bar| {
                bar.child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme.secondary)
                        .child(format!("{waiting} need you")),
                )
            });
        let mut running = div()
            .rounded(px(10.8))
            .border_1()
            .border_color(theme.line)
            .bg(theme.panel)
            .overflow_hidden();
        let mut asks = div()
            .rounded(px(10.))
            .border_1()
            .border_color(theme.line)
            .bg(theme.content)
            .overflow_hidden();
        for (group_index, (label, indices)) in
            need_groups(needs.iter().map(|(_, _, row)| row.kind.band()))
                .into_iter()
                .enumerate()
        {
            let mut group = div().when(group_index > 0, |group| {
                group.border_t_1().border_color(theme.line)
            });
            if let Some(label) = label {
                group = group.child(
                    div()
                        .px(px(14.))
                        .pt(px(10.))
                        .pb(px(4.))
                        .font_family(crate::theme::MONO)
                        .text_size(px(10.))
                        .line_height(px(16.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme.muted)
                        .child(label.to_uppercase()),
                );
            }
            for (index, row_index) in indices.into_iter().enumerate() {
                let (key, name, row) = &needs[row_index];
                let runtime = key.as_deref().unwrap_or(&self.session.runtime_id);
                let run = self
                    .listing
                    .iter()
                    .flat_map(|listing| listing.runs.iter().chain(&listing.finished))
                    .find(|run| {
                        run.machine == runtime
                            && match &row.kind {
                                AttentionKind::Question { question } => {
                                    run.worker.run_id == question.run_id
                                }
                                _ => false,
                            }
                    });
                let content =
                    if let (Some(run), AttentionKind::Question { question }) = (run, &row.kind) {
                        self.question_row(run, question, row, theme, window, cx)
                    } else {
                        self.attention_row(key, name, row, theme, window, cx)
                    };
                group = group.child(
                    div()
                        .id(SharedString::from(format!("{runtime}-{}", row.event_id)))
                        .when(index > 0, |row| row.border_t_1().border_color(theme.line))
                        .child(done_flip(
                            format!("need-{runtime}-{}-flip", row.event_id).into(),
                            content,
                            theme,
                            window,
                            cx,
                        )),
                );
            }
            asks = asks.child(group);
        }
        for run in &runs {
            let chat = run.worker.chat_id;
            let session = run.session.clone();
            let stop_session = session.clone();
            let chat_title = run.chat_title.clone();
            let id = run.worker.run_id.clone();
            let row_id = format!("{}-{id}", session.runtime_id);
            let key = (session.runtime_id.clone(), id.clone());
            let can_stop = !self.stopping.contains(&key);
            let stop_error = self.stop_error(&key);
            let color = if run.worker.bot_id.is_some() {
                gpui::rgb(0xc98500)
            } else if run.worker.parent_run_id.is_some() {
                gpui::rgb(0xd95926)
            } else {
                gpui::rgb(0x3987e5)
            };
            let kind = if run.worker.bot_id.is_some() {
                "Bot"
            } else if run.worker.parent_run_id.is_some() {
                "Subagent"
            } else {
                "Chat"
            };
            let meta = [
                Some(kind),
                Some(run.worker.name.as_str()),
                run.worker.model_id.as_deref(),
                self.project
                    .is_none()
                    .then_some(run.project.as_deref())
                    .flatten(),
                self.machine.is_none().then_some(run.machine_name.as_str()),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
            let light = window.appearance() == gpui::WindowAppearance::Light;
            let actor_color = gpui::rgb(if run.worker.parent_run_id.is_some() {
                if light {
                    0x1f8f45
                } else {
                    0x008300
                }
            } else if light {
                0x2a78d6
            } else {
                0x3987e5
            });
            let host = avatar::Host::new(
                SharedString::from(format!("running-{row_id}-gaze")),
                window,
                cx,
            );
            let actor = self.worker_actor(run, false, cx);
            running = running.child(
                div()
                    .relative()
                    .child(host.layer())
                    .min_h(if stop_error.is_some() {
                        px(89.)
                    } else {
                        px(73.)
                    })
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(px(3.))
                            .bg(color),
                    )
                    .px(px(11.))
                    .pt(px(10.))
                    .pb(if stop_error.is_some() {
                        px(26.)
                    } else {
                        px(10.)
                    })
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .border_b_1()
                    .border_color(theme.line)
                    .child(actor.render(
                        format!("running-{row_id}-actor"),
                        20.,
                        actor_color.into(),
                        &host,
                        theme,
                    ))
                    .child(
                        div()
                            .id(SharedString::from(format!("dashboard-run-{row_id}")))
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .cursor_pointer()
                            .child(
                                div()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .single_line()
                                    .child(run.title.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(theme.muted)
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(div().single_line().child(meta)),
                            )
                            .when_some(
                                phase_label(run.worker.phase, run.worker.status),
                                |row, label| {
                                    row.child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(theme.secondary)
                                            .child(label),
                                    )
                                },
                            )
                            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                                cx.emit(DashboardEvent::Open(
                                    session.clone(),
                                    chat,
                                    chat_title.clone(),
                                ))
                            })),
                    )
                    .child(
                        motion::feedback(
                            div()
                                .id(SharedString::from(format!("dashboard-stop-{row_id}")))
                                .h(px(24.))
                                .px(px(6.))
                                .rounded(px(6.))
                                .flex()
                                .items_center()
                                .text_size(px(12.))
                                .when(can_stop, |button| {
                                    button.cursor_pointer().on_click(cx.listener(
                                        move |this, _: &ClickEvent, _, cx| {
                                            this.stop(stop_session.clone(), id.clone(), cx)
                                        },
                                    ))
                                }),
                            gpui::transparent_black(),
                            theme.hover,
                            theme.hover,
                            can_stop,
                        )
                        .foreground(theme.muted, theme.text, theme.text)
                        .child("Stop"),
                    )
                    .when_some(stop_error, |row, error| {
                        row.child(
                            div()
                                .absolute()
                                .right(px(11.))
                                .bottom(px(8.))
                                .text_size(px(12.))
                                .text_color(theme.danger)
                                .child(error),
                        )
                    }),
            );
        }
        if runs.is_empty() {
            running = running.child(div().p(px(16.)).text_color(theme.muted).child(
                if self.listing.is_none() {
                    "Loading…"
                } else {
                    "Nothing is running."
                },
            ));
        }
        let finished = self.done(theme, window, cx);
        let next = self
            .listing
            .iter()
            .flat_map(|l| &l.schedules)
            .filter(|item| {
                machine_matches(self.machine.as_deref(), &item.machine)
                    && project_matches(&self.project, item.project.as_deref())
                    && upcoming(&item.schedule, self.time.now)
            })
            .min_by_key(|item| item.schedule.next_at);
        let quiet = cleared_line(
            runs.len(),
            next.map(|item| {
                (
                    item.schedule.definition.name.as_str(),
                    timeline::clock(item.schedule.next_at.unwrap()),
                )
            }),
        );
        let cleared = div()
            .min_h(px(120.))
            .p(px(24.))
            .rounded(px(10.))
            .border_1()
            .border_dashed()
            .border_color(theme.line_strong)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(14.))
                    .line_height(px(21.))
                    .text_color(theme.secondary)
                    .child("Nothing needs you."),
            )
            .when(!quiet.is_empty(), |panel| {
                panel.child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(theme.muted)
                        .child(quiet),
                )
            });
        let cleared = if theme.motion {
            cleared
                .with_animation(
                    "dashboard-cleared-slide",
                    Animation::new(Duration::from_millis(220))
                        .with_easing(|p| 1. - (1. - p).powi(3)),
                    |panel, p| {
                        panel
                            .min_h(px(120. * p))
                            .py(px(24. * p))
                            .opacity(p)
                            .overflow_hidden()
                    },
                )
                .into_any_element()
        } else {
            cleared.into_any_element()
        };
        let mut machines = div().flex().flex_col().gap(px(8.));
        for machine in self.listing.iter().flat_map(|listing| &listing.machines) {
            if !machine_matches(self.machine.as_deref(), &machine.id) {
                continue;
            }
            let count = self
                .listing
                .iter()
                .flat_map(|listing| &listing.runs)
                .filter(|run| {
                    run.machine == machine.id
                        && project_matches(&self.project, run.project.as_deref())
                })
                .count();
            machines = machines.child(
                div()
                    .px(px(11.))
                    .py(px(9.))
                    .rounded(px(10.8))
                    .border_1()
                    .border_color(theme.line)
                    .bg(theme.panel)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(icons::icon(icons::MONITOR, px(13.), theme.secondary))
                            .child(machine.name.clone()),
                    )
                    .when(count > 0, |card| {
                        card.child(
                            div()
                                .mt(px(7.))
                                .text_size(px(9.9))
                                .text_color(theme.muted)
                                .child(format!("{count} running")),
                        )
                    }),
            );
        }
        let timeline = self.timeline(theme, window, cx);
        let content = div()
            .id("dashboard-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(22.))
            .pt(px(18.))
            .pb(px(40.))
            .flex()
            .flex_col()
            .gap(px(22.))
            .when(
                waiting == 0 && self.listing.as_ref().is_some_and(|l| l.history_ready),
                |body| body.child(cleared),
            )
            .when(waiting > 0, |body| {
                body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .gap(px(10.))
                                .text_size(px(14.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child("Needs you")
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_weight(gpui::FontWeight::NORMAL)
                                        .text_color(theme.muted)
                                        .child(waiting.to_string()),
                                ),
                        )
                        .child(asks),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(self.timeline_controls(theme, cx))
                    .child(timeline),
            )
            .child(
                div()
                    .flex()
                    .gap(px(22.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .child(
                                section_title("Done", theme)
                                    .text_size(px(14.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme.text),
                            )
                            .child(finished),
                    )
                    .when(self.listing.is_some() || waiting > 0, |body| {
                        body.child(
                            div()
                                .w(px(310.))
                                .flex()
                                .flex_col()
                                .gap(px(16.))
                                .when(self.time.is_today(), |side| {
                                    side.child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(8.))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_baseline()
                                                    .gap(px(8.))
                                                    .child(
                                                        section_title("Running", theme)
                                                            .text_size(px(14.))
                                                            .text_color(theme.text),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_color(theme.muted)
                                                            .child(runs.len().to_string()),
                                                    ),
                                            )
                                            .child(running),
                                    )
                                })
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(8.))
                                        .child(section_title("Machines", theme))
                                        .child(machines),
                                ),
                        )
                    }),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(10.8))
            .line_height(px(16.2))
            .text_color(theme.text)
            .child(header)
            .when(self.listing.as_ref().is_some_and(|l| l.more), |root| {
                root.child(
                    div()
                        .p(px(12.))
                        .text_color(theme.muted)
                        .child("More runs are available in their chats."),
                )
            })
            .child(content)
    }
}
struct DonePosition {
    origin: Option<gpui::Point<gpui::Pixels>>,
    x: motion::Transition,
    y: motion::Transition,
}

// Svelte's animate:flip: retain the old painted position while layout moves underneath it.
fn done_flip(
    id: SharedString,
    content: AnyElement,
    theme: Theme,
    window: &mut Window,
    cx: &mut Context<Dashboard>,
) -> AnyElement {
    let tween = |value| {
        motion::Transition::new(value, Duration::from_millis(220))
            .with_easing(|p| 1. - (1. - p).powi(3))
    };
    let state = window.use_keyed_state(id, cx, |_, _| DonePosition {
        origin: None,
        x: tween(0.),
        y: tween(0.),
    });
    let (x, y) = state.update(cx, |state, _| {
        (
            state.x.draw(0., theme.motion, window),
            state.y.draw(0., theme.motion, window),
        )
    });
    let owner = cx.entity().downgrade();
    div()
        .relative()
        .left(px(x))
        .top(px(y))
        .child(content)
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, _, cx| {
                    let origin = bounds.origin - gpui::point(px(x), px(y));
                    state.update(cx, |state, cx| {
                        if let Some(previous) = state.origin.filter(|previous| *previous != origin)
                        {
                            state.x = tween(f32::from(previous.x - origin.x) + x);
                            state.y = tween(f32::from(previous.y - origin.y) + y);
                            let _ = owner.update(cx, |_, cx| cx.notify());
                        }
                        state.origin = Some(origin);
                    });
                },
            )
            .absolute()
            .inset_0(),
        )
        .into_any_element()
}

fn phase_label(phase: RunPhase, status: RunLifecycleState) -> Option<&'static str> {
    Some(match phase {
        RunPhase::Queued => "Queued",
        RunPhase::Provider
        | RunPhase::Tool
        | RunPhase::Checks
        | RunPhase::Compaction
        | RunPhase::Settling => "Working…",
        RunPhase::Cancelling => "Stopping…",
        RunPhase::Terminal => match status {
            RunLifecycleState::Completed => "Done",
            RunLifecycleState::Failed => "Failed",
            RunLifecycleState::Cancelled | RunLifecycleState::Interrupted => "Stopped",
            RunLifecycleState::Queued
            | RunLifecycleState::Running
            | RunLifecycleState::Cancelling => return None,
        },
    })
}

fn done_groups(runs: Vec<&History>) -> Vec<(String, Vec<&History>)> {
    let mut groups: Vec<(String, Vec<&History>)> = Vec::new();
    for run in runs {
        let name = run
            .project
            .clone()
            .or_else(|| run.bot.as_ref().map(|(name, _)| name.clone()))
            .unwrap_or_else(|| "Other".into());
        if let Some((_, rows)) = groups.iter_mut().find(|(key, _)| key == &name) {
            rows.push(run);
        } else {
            groups.push((name, vec![run]));
        }
    }
    groups.sort_by_key(|(_, rows)| std::cmp::Reverse(rows.len()));
    groups
}

fn need_button(button: gpui::Stateful<gpui::Div>, enabled: bool, theme: Theme) -> motion::Feedback {
    motion::feedback(
        button
            .h(px(26.))
            .px(px(10.))
            .rounded(px(6.))
            .border_1()
            .border_color(theme.line_strong)
            .text_size(px(12.))
            .font_weight(gpui::FontWeight::MEDIUM)
            .flex()
            .items_center(),
        gpui::transparent_black(),
        theme.hover,
        theme.hover,
        enabled,
    )
    .timing(Duration::from_millis(120), motion::ease)
    .focus_outline(theme.secondary)
}

fn need_groups(bands: impl IntoIterator<Item = u8>) -> Vec<(Option<&'static str>, Vec<usize>)> {
    let labels = ["Waiting", "Broken", "Confirm", "Results", "Upkeep"];
    let mut groups: Vec<Vec<usize>> = vec![Vec::new(); labels.len()];
    for (index, band) in bands.into_iter().enumerate() {
        groups[usize::from(band)].push(index);
    }
    let headers = groups.iter().filter(|rows| !rows.is_empty()).count() > 1;
    labels
        .into_iter()
        .zip(groups)
        .filter(|(_, rows)| !rows.is_empty())
        .map(|(label, rows)| (headers.then_some(label), rows))
        .collect()
}

fn cleared_line(running: usize, next: Option<(&str, String)>) -> String {
    [
        (running > 0).then(|| format!("{running} running")),
        next.map(|(title, time)| format!("next: {title} at {time}")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

fn machine_matches(selected: Option<&str>, runtime: &str) -> bool {
    selected.is_none_or(|selected| selected == runtime)
}

fn project_matches(selected: &Option<Option<String>>, project: Option<&str>) -> bool {
    selected
        .as_ref()
        .is_none_or(|selected| selected.as_deref() == project)
}

fn inline_answer(questions: &[kanto_contracts::runs::questions::Question]) -> bool {
    questions.len() == 1
        && questions.iter().all(|question| {
            matches!(question.kind, QuestionKind::Text | QuestionKind::Number)
                || question.kind == QuestionKind::Choice && question.allow_other
        })
}

fn upcoming(schedule: &ScheduleView, now: i64) -> bool {
    !schedule.retired
        && !schedule.definition.paused
        && schedule.support_reason.is_none()
        && schedule.definition.workflow.is_none()
        && due_in_day(schedule.next_at, now)
}

fn due_in_day(at: Option<i64>, now: i64) -> bool {
    at.is_some_and(|at| at >= now && at.saturating_sub(now) < 86_400)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attention_feed_groups_in_contract_order_and_hides_a_lone_header() {
        use kanto_contracts::attention::AttentionFeed;
        let kinds = [
            serde_json::json!({"kind":"account_sign_in", "account_id":"a", "label":"Account"}),
            serde_json::json!({"kind":"schedule_result", "occurrence_id":"o", "title":"Result", "message_id":1}),
            serde_json::json!({"kind":"schedule_blocked", "schedule_id":"s", "title":"Review", "reason":""}),
            serde_json::json!({"kind":"failed_run", "run_id":"r", "title":"Review", "message":"", "settled_at":1}),
            serde_json::json!({"kind":"question", "question":{"id":"q", "chat_id":1, "run_id":"r", "tool_call_id":"t", "questions":[], "created_at":1, "answers":null, "answered_at":null, "status":"pending"}}),
        ];
        let feed = AttentionFeed {
            count: 5,
            rows: kinds
                .into_iter()
                .enumerate()
                .map(|(i, kind)| AttentionRow {
                    event_id: format!("event:{i}"),
                    kind: serde_json::from_value(kind).unwrap(),
                    bot_id: None,
                    project_id: None,
                    chat_id: None,
                    since: 1,
                    seen: false,
                })
                .collect(),
        };
        let group = |rows: &[AttentionRow]| need_groups(rows.iter().map(|row| row.kind.band()));
        assert_eq!(
            group(&feed.rows),
            vec![
                (Some("Waiting"), vec![4]),
                (Some("Broken"), vec![2, 3]),
                (Some("Results"), vec![1]),
                (Some("Upkeep"), vec![0])
            ]
        );
        assert_eq!(
            group(&[feed.rows[0].clone(), feed.rows[0].clone()]),
            vec![(None, vec![0, 1])]
        );
    }

    #[test]
    fn bot_actors_use_saved_looks_and_row_states() {
        let bot: kanto_contracts::bots::Bot = serde_json::from_value(serde_json::json!({
            "id":"reviewer", "name":"Reviewer", "icon":"bot", "avatar_seed":"saved-look",
            "instructions":"", "agent_id":"default", "provider":"", "model":"",
            "thinking_variant":"", "created_at":0
        }))
        .unwrap();
        let bots = [bot];
        let look = avatar::Look::of(&bots[0]);
        assert_eq!(
            Actor::of(Some("reviewer"), &bots, true, false),
            Actor::Bot {
                look: look.clone(),
                attention: true,
                working: false
            }
        );
        // Upkeep and running rows do not lift their eyes; only live rows work.
        assert_eq!(
            Actor::of(Some("reviewer"), &bots, false, false),
            Actor::Bot {
                look: look.clone(),
                attention: false,
                working: false
            }
        );
        assert_eq!(
            Actor::of(Some("reviewer"), &bots, false, true),
            Actor::Bot {
                look,
                attention: false,
                working: true
            }
        );
        assert_eq!(Actor::of(None, &bots, true, true), Actor::Kind);
    }

    #[test]
    fn finished_runs_group_projects_and_sort_by_size() {
        let session = Session {
            connection: kanto_client::http::HttpConnection::new("http://127.0.0.1:9", "test")
                .unwrap()
                .into(),
            runtime_id: "local".into(),
        };
        let row = |project: &str| {
            History {
            record: serde_json::from_value(serde_json::json!({"run_id":"r", "chat_id":1, "parent_run_id":null, "kind":"chat", "title":"Review", "agent_id":null, "model":null, "project_id":null, "bot_id":null, "origin":{"type":"session"}, "created_at":1, "settled_at":2, "status":"completed", "worker_count":0, "step":null, "report":null})).unwrap(),
            project: Some(project.into()), session: session.clone(), machine: "local".into(), agent: String::new(), bot: None,
        }
        };
        let runs = [row("Small"), row("Kanto"), row("Kanto")];
        let groups = done_groups(runs.iter().collect());
        assert_eq!(
            groups
                .iter()
                .map(|(name, rows)| (name.as_str(), rows.len()))
                .collect::<Vec<_>>(),
            vec![("Kanto", 2), ("Small", 1)]
        );
    }

    #[test]
    fn cleared_summary_uses_only_running_and_next_facts() {
        assert_eq!(
            cleared_line(1, Some(("Review", "09:30".into()))),
            "1 running · next: Review at 09:30"
        );
        assert_eq!(cleared_line(0, None), "");
        assert_eq!(cleared_line(2, None), "2 running");
        assert_eq!(
            cleared_line(0, Some(("Review", "09:30".into()))),
            "next: Review at 09:30"
        );
    }

    #[test]
    fn colliding_ghosts_keep_the_nearest_label_and_list_the_rest_later() {
        let ghosts = [
            ("local", 200, 80.),
            ("local", 220, 80.),
            ("local", 1100, 80.),
        ];
        let layout = timeline::ghost_layout(&ghosts, 0, 1000, 1000.);
        assert_eq!(layout.labelled, HashSet::from([0]));
        assert_eq!(layout.later, vec![1, 2]);
        assert!(!layout.later.contains(&0));
    }

    #[test]
    fn timeline_rows_and_title_placement() {
        assert_eq!(timeline::pack_rows(&[(0, 600), (300, 900)]).len(), 2);
        assert_eq!(timeline::pack_rows(&[(0, 600), (900, 1200)]).len(), 1);
        assert!(timeline::inside(96., "A long run title"));
        assert!(!timeline::inside(95., "A long run title"));
        assert!(timeline::inside(31., "A"));
    }

    #[gpui::test]
    fn visible_pushes_coalesce_without_timed_reloads(cx: &mut gpui::TestAppContext) {
        // Leave network work pending so each admitted load is counted before it finishes.
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        cx.update(|cx| cx.set_global(net::Runtime(runtime.handle().clone())));
        let session = Session {
            connection: kanto_client::http::HttpConnection::new("http://127.0.0.1:9", "test")
                .unwrap()
                .into(),
            runtime_id: "local".into(),
        };
        let live = cx.new(|cx| Live::new(session.clone(), cx));
        // Count dashboard loads, not the sidebar's independent list refreshes.
        let sidebar_live = cx.new(|cx| Live::new(session.clone(), cx));
        let sidebar = cx.new(|cx| Sidebar::new(session.clone(), sidebar_live, cx));
        let dashboard = cx.new(|cx| Dashboard::new(session, live.clone(), sidebar, cx));
        dashboard.update(cx, |dashboard, _| {
            assert!(dashboard.loading); // One load on open.
            dashboard.loading = false;
            dashboard.listing = Some(Listing {
                machines: vec![data::Machine {
                    id: "paired".into(),
                    name: "Paired".into(),
                }],
                ..Default::default()
            });
        });
        cx.run_until_parked();
        let loads = runtime.metrics().num_alive_tasks();
        cx.executor().advance_clock(Duration::from_secs(30));
        cx.run_until_parked();
        assert_eq!(
            runtime.metrics().num_alive_tasks(),
            loads,
            "no reload timer"
        );
        live.update(cx, |_, cx| {
            cx.emit(LiveEvent::Lists(Some("unrelated".into())))
        });
        cx.run_until_parked();
        assert_eq!(runtime.metrics().num_alive_tasks(), loads);
        live.update(cx, |_, cx| {
            cx.emit(LiveEvent::Lists(Some("paired".into())));
            cx.emit(LiveEvent::Lists(Some("paired".into())));
        });
        cx.run_until_parked();
        assert_eq!(runtime.metrics().num_alive_tasks(), loads + 1);
        dashboard.update(cx, |dashboard, _| {
            assert!(dashboard.loading);
            dashboard.loading = false;
            dashboard.machine = Some("paired".into());
        });
        live.update(cx, |_, cx| cx.emit(LiveEvent::Lists(None)));
        cx.run_until_parked();
        assert_eq!(runtime.metrics().num_alive_tasks(), loads + 1);
        dashboard.update(cx, |dashboard, _| dashboard.machine = None);
        live.update(cx, |_, cx| cx.emit(LiveEvent::Lists(None)));
        cx.run_until_parked();
        assert_eq!(runtime.metrics().num_alive_tasks(), loads + 2);
    }
    #[gpui::test]
    fn background_read_failure_keeps_rows_without_a_notice(cx: &mut gpui::TestAppContext) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        cx.update(|cx| cx.set_global(net::Runtime(runtime.handle().clone())));
        let session = Session {
            connection: kanto_client::http::HttpConnection::new("http://127.0.0.1:9", "test")
                .unwrap()
                .into(),
            runtime_id: "local".into(),
        };
        let live = cx.new(|cx| Live::new(session.clone(), cx));
        let sidebar = cx.new(|cx| Sidebar::new(session.clone(), live.clone(), cx));
        let dashboard = cx.new(|cx| Dashboard::new(session, live, sidebar, cx));
        dashboard.update(cx, |dashboard, _| {
            dashboard.listing = Some(Listing {
                projects: vec!["Saved".into()],
                ..Default::default()
            });
            dashboard.apply_load(Err("Read interrupted".into()));
            assert!(!dashboard.loading);
            assert!(dashboard.stop_failed.is_empty());
            assert_eq!(dashboard.listing.as_ref().unwrap().projects, ["Saved"]);
        });
    }

    type TestDashboard = (tokio::runtime::Runtime, Entity<Dashboard>);

    fn action_dashboard(cx: &mut gpui::TestAppContext) -> TestDashboard {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        cx.update(|cx| cx.set_global(net::Runtime(runtime.handle().clone())));
        let session = Session {
            connection: kanto_client::http::HttpConnection::new("http://127.0.0.1:9", "test")
                .unwrap()
                .into(),
            runtime_id: "local".into(),
        };
        let live = cx.new(|cx| Live::new(session.clone(), cx));
        let sidebar = cx.new(|cx| Sidebar::new(session.clone(), live.clone(), cx));
        let dashboard = cx.new(|cx| Dashboard::new(session, live, sidebar, cx));
        (runtime, dashboard)
    }

    #[gpui::test]
    fn rejected_stop_leaves_that_run_stoppable(cx: &mut gpui::TestAppContext) {
        let (_runtime, dashboard) = action_dashboard(cx);
        dashboard.update(cx, |dashboard, cx| {
            let key = ("local".into(), "run".into());
            dashboard.stop(dashboard.session.clone(), "run".into(), cx);
            dashboard.finish_stop(
                key.clone(),
                Err("distinctive raw stop rejection".into()),
                cx,
            );
            assert_eq!(
                dashboard.stop_error(&key),
                Some("Couldn't stop. Try again.")
            );
            assert_eq!(
                dashboard.stop_error(&("elsewhere".into(), "run".into())),
                None
            );
            dashboard.stop(dashboard.session.clone(), "run".into(), cx);
            assert!(dashboard.stopping.contains(&key));
            assert_eq!(dashboard.stop_error(&key), None);
        });
    }

    #[gpui::test]
    fn rejected_answer_leaves_the_typed_answer_in_the_form(cx: &mut gpui::TestAppContext) {
        let (_runtime, dashboard) = action_dashboard(cx);
        dashboard.update(cx, |dashboard, cx| {
            use kanto_contracts::runs::questions::QuestionStatus;
            let input = cx.new(|cx| {
                let mut input = TextInput::new(cx, "Your answer", false, false);
                input.set_text("Use the recent results", cx);
                input
            });
            dashboard.answer = Some(Answer {
                session: dashboard.session.clone(),
                pending: PendingQuestion {
                    id: "question".into(),
                    chat_id: 1,
                    run_id: "run".into(),
                    tool_call_id: "ask".into(),
                    questions: vec![],
                    created_at: 1,
                    answers: None,
                    answered_at: None,
                    status: QuestionStatus::Pending,
                },
                input: input.clone(),
                sending: true,
                error: None,
            });
            dashboard.finish_answer(&input, Err("distinctive raw answer rejection".into()), cx);
            let answer = dashboard.answer.as_ref().unwrap();
            assert_eq!(answer.error, Some("Couldn't send your answer. Try again."));
            assert_eq!(answer.input.read(cx).text(), "Use the recent results");
            assert!(!answer.sending);
        });
    }

    #[test]
    fn phases_show_plain_work_and_real_outcomes() {
        use RunLifecycleState as State;
        use RunPhase as Phase;
        for (phase, status, label) in [
            (Phase::Queued, State::Queued, "Queued"),
            (Phase::Provider, State::Running, "Working…"),
            (Phase::Tool, State::Running, "Working…"),
            (Phase::Checks, State::Running, "Working…"),
            (Phase::Compaction, State::Running, "Working…"),
            (Phase::Settling, State::Running, "Working…"),
            (Phase::Cancelling, State::Cancelling, "Stopping…"),
            (Phase::Terminal, State::Completed, "Done"),
            (Phase::Terminal, State::Failed, "Failed"),
            (Phase::Terminal, State::Cancelled, "Stopped"),
            (Phase::Terminal, State::Interrupted, "Stopped"),
        ] {
            assert_eq!(phase_label(phase, status), Some(label));
        }
    }

    #[test]
    fn inline_answers_use_the_chat_form_when_typed_answers_are_not_allowed() {
        use kanto_contracts::runs::questions::Question;
        let mut question = Question {
            question: "Which split?".into(),
            header: None,
            options: vec![],
            multi_select: false,
            kind: QuestionKind::Text,
            allow_other: true,
        };
        assert!(inline_answer(&[question.clone()]));
        question.kind = QuestionKind::Choice;
        assert!(inline_answer(&[question.clone()]));
        question.allow_other = false;
        assert!(!inline_answer(&[question.clone()]));
        question.kind = QuestionKind::Checkbox;
        assert!(!inline_answer(&[question.clone()]));
        assert!(!inline_answer(&[question.clone(), question]));
        assert!(!inline_answer(&[]));
    }

    #[test]
    fn machine_scope_includes_all_or_only_the_selected_runtime() {
        assert!(machine_matches(None, "local"));
        assert!(machine_matches(None, "remote"));
        assert!(machine_matches(Some("local"), "local"));
        assert!(!machine_matches(Some("remote"), "local"));
        assert!(!machine_matches(Some("local"), "remote"));
    }

    #[test]
    fn project_scope_distinguishes_all_and_no_project() {
        assert!(project_matches(&None, Some("Kanto")));
        assert!(project_matches(&None, None));
        assert!(project_matches(&Some(None), None));
        assert!(!project_matches(&Some(None), Some("Kanto")));
        let selected = Some(Some("Kanto".into()));
        assert!(project_matches(&selected, Some("Kanto")));
        assert!(!project_matches(&selected, Some("Research lab")));
        assert!(!project_matches(&selected, None));
    }

    #[test]
    fn up_next_includes_only_the_next_day() {
        assert!(due_in_day(Some(1_000), 1_000));
        assert!(due_in_day(Some(87_399), 1_000));
        assert!(!due_in_day(Some(87_400), 1_000));
        assert!(!due_in_day(Some(999), 1_000));
        assert!(!due_in_day(None, 1_000));
    }
}

fn section_title(title: &'static str, theme: Theme) -> gpui::Div {
    div()
        .text_size(px(10.8))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(theme.muted)
        .child(title)
}

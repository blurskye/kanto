//! The agents bar over the composer: "2 agents working  Atlas, Sol  ⌄  Ctrl X". The bar, Ctrl X
//! and the Subagents commands open the composer's background-work panel on Subagents (owner design
//! change; it replaces the bar's own menu), where a subagent opens in the chat.

use super::ChatView;
use crate::composer::{BackgroundEvent, BackgroundPanel, BackgroundTab};
use crate::{
    icons, net,
    session::Session,
    theme::{px, Theme},
};
use gpui::{
    div, prelude::*, AnyElement, ClickEvent, Context, Entity, FocusHandle, KeyDownEvent, Task,
    Window,
};
use kanto_client::connection::{ClientError, RuntimeConnection};
use kanto_contracts::{
    conversations::sessions::StoredChatSummary,
    runs::workers::{Worker, WorkerTree},
    tools::project::BackgroundJob,
};
use kanto_frontend_shared::presentation::subagent_bar::{AgentMove, BarAgent};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    time::Duration,
};

pub(super) struct SubagentBar {
    pub(super) owner: Option<i64>,
    pub(super) workers: WorkerTree,
    agents: Vec<BarAgent>,
    summaries: HashMap<i64, StoredChatSummary>,
    stopping: HashSet<String>,
    parent_waiting: Cell<bool>,
    viewing: Option<BarAgent>,
    read: Option<Task<()>>,
    /// The owner chat's running background commands, newest first. The chat waits on them like
    /// on its agents.
    commands: Vec<BackgroundJob>,
    commands_read: Option<Task<()>>,
    commands_pending: bool,
    /// The command being stopped, or empty while all of them stop.
    command_stopping: Option<String>,
    loaded: bool,
    pending: bool,
    toggle: FocusHandle,
    /// The composer's background-work panel, which the bar opens.
    panel: Option<Entity<BackgroundPanel>>,
}

impl SubagentBar {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            owner: None,
            workers: WorkerTree::default(),
            agents: Vec::new(),
            summaries: HashMap::new(),
            stopping: HashSet::new(),
            parent_waiting: Cell::new(false),
            viewing: None,
            read: None,
            commands: Vec::new(),
            commands_read: None,
            commands_pending: false,
            command_stopping: None,
            loaded: false,
            pending: false,
            toggle: cx.focus_handle(),
            panel: None,
        }
    }

    fn set_owner(&mut self, owner: i64, session: &Session, cx: &mut Context<Self>) {
        if self.owner != Some(owner) {
            self.read = None;
            self.pending = false;
            self.loaded = false;
            self.owner = Some(owner);
            self.workers = WorkerTree::default();
            self.agents.clear();
            self.summaries.clear();
            self.stopping.clear();
            self.parent_waiting.set(false);
            self.viewing = None;
            self.commands.clear();
            self.commands_read = None;
            self.commands_pending = false;
            self.command_stopping = None;
            self.refresh(owner, session, cx);
            self.refresh_commands(owner, session, cx);
        }
    }

    fn refresh_commands(&mut self, owner: i64, session: &Session, cx: &mut Context<Self>) {
        if self.commands_read.is_some() {
            self.commands_pending = true;
            return;
        }
        let connection = session.connection.clone();
        self.commands_read = Some(cx.spawn(async move |this, cx| loop {
            let connection = connection.clone();
            let Ok(read) = this.update(cx, |_, cx| {
                net::spawn(
                    cx,
                    async move { connection.background_jobs(owner, None).await },
                )
            }) else {
                return;
            };
            let result = read.await;
            let Ok(more) = this.update(cx, |bar, cx| {
                if bar.owner != Some(owner) {
                    return false;
                }
                match result {
                    Ok(jobs) => bar.set_commands(jobs, cx),
                    Err(
                        ClientError::Unauthorized
                        | ClientError::Forbidden
                        | ClientError::Incompatible,
                    ) => {
                        bar.set_commands(Vec::new(), cx);
                    }
                    // A dropped read keeps the last list; the next read replaces it.
                    Err(_) => {}
                }
                if std::mem::take(&mut bar.commands_pending) {
                    true
                } else {
                    bar.commands_read = None;
                    false
                }
            }) else {
                return;
            };
            if !more {
                return;
            }
        }));
    }

    fn set_commands(&mut self, jobs: Vec<BackgroundJob>, cx: &mut Context<Self>) {
        let mut running: Vec<_> = jobs
            .into_iter()
            .filter(|job| job.status == "running")
            .collect();
        running.sort_by_key(|job| std::cmp::Reverse(job.started_at));
        if running == self.commands {
            return;
        }
        self.commands = running;
        cx.notify();
    }

    fn refresh(&mut self, owner: i64, session: &Session, cx: &mut Context<Self>) {
        if self.owner != Some(owner) {
            return;
        }
        if self.read.is_some() {
            self.pending = true;
            return;
        }
        let connection = session.connection.clone();
        self.read = Some(cx.spawn(async move |this, cx| {
            let mut delay = Duration::from_secs(1);
            loop {
                let connection = connection.clone();
                let Ok(read) = this.update(cx, |_, cx| {
                    net::spawn(cx, async move {
                        let tree = connection.workers(owner).await?;
                        let ids: HashSet<_> = tree
                            .workers
                            .iter()
                            .filter(|worker| worker.depth == 1)
                            .map(|worker| worker.chat_id)
                            .chain([owner])
                            .collect();
                        let ids: Vec<_> = ids.into_iter().collect();
                        let mut summaries = Vec::new();
                        for ids in ids.chunks(100) {
                            if let Ok(rows) = connection.chat_summaries(ids).await {
                                summaries.extend(rows);
                            }
                        }
                        Ok::<_, kanto_client::connection::ClientError>((tree, summaries))
                    })
                }) else {
                    return;
                };
                let result = read.await;
                let Ok(retry) = this.update(cx, |bar, cx| {
                    if bar.owner != Some(owner) {
                        return None;
                    }
                    match result {
                        Ok((tree, summaries)) => {
                            bar.loaded = true;
                            bar.summaries
                                .extend(summaries.into_iter().map(|chat| (chat.id, chat)));
                            bar.update_workers(tree, cx);
                        }
                        Err(error) if !bar.loaded && !error.definitely_rejected() => {
                            return Some(delay);
                        }
                        Err(_) => {}
                    }
                    if std::mem::take(&mut bar.pending) {
                        Some(Duration::ZERO)
                    } else {
                        bar.read = None;
                        None
                    }
                }) else {
                    return;
                };
                let Some(wait) = retry else { return };
                if !wait.is_zero() {
                    cx.background_executor().timer(wait).await;
                    delay = (delay * 2).min(Duration::from_secs(30));
                } else {
                    delay = Duration::from_secs(1);
                }
            }
        }));
    }

    fn update_workers(&mut self, tree: WorkerTree, cx: &mut Context<Self>) {
        let mut seen = HashSet::new();
        self.agents = tree
            .workers
            .iter()
            .rev()
            .filter(|worker| worker.depth == 1)
            .filter(|worker| seen.insert(worker.chat_id))
            .filter(|worker| worker.status.is_active() || self.unread(worker.chat_id))
            .map(bar_agent)
            .collect();
        self.stopping.retain(|id| {
            tree.workers
                .iter()
                .any(|worker| worker.run_id == *id && worker.status.is_active())
        });
        self.workers = tree;
        if let Some(viewing) = &mut self.viewing {
            if let Some(worker) = self
                .workers
                .workers
                .iter()
                .find(|worker| worker.chat_id == viewing.chat_id)
            {
                viewing.live = worker.status.is_active();
            }
        }
        cx.notify();
    }

    fn unread(&self, id: i64) -> bool {
        self.summaries.get(&id).is_some_and(|chat| {
            chat.seen_through
                .zip(chat.last_message_id)
                .is_some_and(|(seen, last)| last > seen)
        })
    }

    fn visible(&self) -> bool {
        self.viewing.is_some() || !self.agents.is_empty() || !self.commands.is_empty()
    }

    /// The level the chat shows, at any depth: one of the owner's workers, or the owner (None).
    pub(super) fn view_chat(
        &mut self,
        chat: Option<i64>,
        name: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.viewing = chat.map(|id| {
            let worker = self
                .workers
                .workers
                .iter()
                .filter(|worker| worker.chat_id == id)
                .last();
            worker.map(bar_agent).unwrap_or_else(|| BarAgent {
                run_id: String::new(),
                chat_id: id,
                name: name.unwrap_or_default(),
                task: String::new(),
                live: false,
            })
        });
        cx.notify();
    }
}

/// The bar's line: "2 agents and 1 command running", "Waiting on 1 agent".
fn live_label(agents: usize, commands: usize, waiting: bool) -> Option<String> {
    let count = |n: usize, noun: &str| match n {
        0 => None,
        1 => Some(format!("1 {noun}")),
        n => Some(format!("{n} {noun}s")),
    };
    let what = [count(agents, "agent"), count(commands, "command")]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" and ");
    if what.is_empty() {
        None
    } else if waiting {
        Some(format!("Waiting on {what}"))
    } else if commands > 0 {
        Some(format!("{what} running"))
    } else {
        Some(format!("{what} working"))
    }
}

fn bar_agent(worker: &Worker) -> BarAgent {
    BarAgent {
        run_id: worker.run_id.clone(),
        chat_id: worker.chat_id,
        name: worker.name.clone(),
        task: worker
            .assignment
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
        live: worker.status.is_active(),
    }
}

impl ChatView {
    pub(crate) fn enable_subagent_bar(&mut self, cx: &mut Context<Self>) {
        let bar = cx.new(SubagentBar::new);
        let session = self.session.clone();
        let panel = cx.new(|cx| BackgroundPanel::new(session, cx));
        bar.update(cx, |bar, _| bar.panel = Some(panel.clone()));
        cx.observe(&bar, |chat, _, cx| {
            chat.sync_background(cx);
            chat.composer.update(cx, |_, cx| cx.notify());
            cx.notify();
        })
        .detach();
        cx.subscribe(&panel, |chat, _, event: &BackgroundEvent, cx| match event {
            BackgroundEvent::Open { chat_id, name } => {
                if !name.is_empty() {
                    chat.level_names.insert(*chat_id, name.clone());
                }
                chat.show_level(*chat_id, cx);
            }
            BackgroundEvent::StopAgent { run_id } => chat.stop_worker(run_id.clone(), cx),
            BackgroundEvent::Close => {}
        })
        .detach();
        let chat = cx.entity().downgrade();
        self.composer.update(cx, |composer, cx| {
            composer.set_background_panel(panel, cx);
            composer.set_subagent_renderer(Box::new(move |theme, join_border, window, cx| {
                chat.update(cx, |chat, cx| {
                    chat.render_subagent_bar(theme, join_border, window, cx)
                })
                .ok()
                .flatten()
            }));
        });
        self.subagent_bar = Some(bar);
    }

    /// The panel reads the bar's main chat, the level on screen and the worker tree. Another main
    /// chat closes an open panel.
    fn sync_background(&mut self, cx: &mut Context<Self>) {
        let Some(bar) = &self.subagent_bar else {
            return;
        };
        let bar = bar.read(cx);
        let (Some(main), Some(panel)) = (bar.owner, bar.panel.clone()) else {
            return;
        };
        let shown = bar.viewing.as_ref().map_or(main, |agent| agent.chat_id);
        let title = bar
            .summaries
            .get(&main)
            .map(|chat| chat.title.trim().to_owned())
            .unwrap_or_default();
        let workers = bar.workers.workers.clone();
        let moved = panel.read(cx).main().is_some_and(|was| was != main);
        let session = self.session.clone();
        panel.update(cx, |panel, cx| {
            panel.set_tree(&session, main, shown, title, &workers, cx)
        });
        if moved {
            self.composer
                .update(cx, |composer, cx| composer.close_background(cx));
        }
    }

    pub(crate) fn workers_changed(&mut self, owner: i64, cx: &mut Context<Self>) {
        if let Some(bar) = &self.subagent_bar {
            bar.update(cx, |bar, cx| bar.refresh(owner, &self.session, cx));
        }
    }

    pub(crate) fn background_changed(&mut self, chat: Option<i64>, cx: &mut Context<Self>) {
        if let Some(bar) = &self.subagent_bar {
            let panel = bar.update(cx, |bar, cx| {
                if let Some(owner) = bar.owner.filter(|owner| chat.is_none_or(|id| id == *owner)) {
                    bar.refresh_commands(owner, &self.session, cx);
                }
                bar.panel.clone()
            });
            if let Some(panel) = panel {
                panel.update(cx, |panel, cx| panel.background_changed(chat, cx));
            }
        }
    }

    pub(crate) fn refresh_subagent_bar(&mut self, cx: &mut Context<Self>) {
        if let Some(bar) = &self.subagent_bar {
            bar.update(cx, |bar, cx| {
                if let Some(owner) = bar.owner {
                    bar.read = None;
                    bar.pending = false;
                    bar.refresh(owner, &self.session, cx);
                }
            });
        }
    }

    pub(super) fn open_subagent_owner(&self, chat: i64, cx: &mut Context<Self>) {
        let Some(bar) = &self.subagent_bar else {
            return;
        };
        let owner = bar.read(cx).owner;
        if owner.and_then(|owner| self.viewing.get(&owner)).copied() != Some(chat) {
            bar.update(cx, |bar, cx| bar.set_owner(chat, &self.session, cx));
        }
    }

    /// The main chat's newest message while it is newer than what was seen of it.
    pub(super) fn bar_last_message(&self, chat: i64, cx: &gpui::App) -> Option<i64> {
        let bar = self.subagent_bar.as_ref()?.read(cx);
        let summary = bar.summaries.get(&chat)?;
        summary
            .last_message_id
            .filter(|last| summary.seen_through.is_none_or(|seen| seen < *last))
    }

    pub(super) fn bar_workers<'a>(&self, cx: &'a gpui::App) -> &'a [Worker] {
        self.subagent_bar
            .as_ref()
            .map_or(&[], |bar| bar.read(cx).workers.workers.as_slice())
    }

    /// Main chat goes back to the main chat; Next subagent opens the background-work panel on
    /// Subagents, where every subagent at any depth is (as the mock's commands do).
    pub(super) fn move_subagent(
        &mut self,
        step: AgentMove,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match step {
            AgentMove::Main => self.switch_subagent(None, window, cx),
            _ => self.open_background_work(cx),
        }
    }

    fn switch_subagent(
        &mut self,
        target: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bar) = self.subagent_bar.clone() else {
            return;
        };
        let Some(owner) = bar.read(cx).owner else {
            return;
        };
        let next = bar.update(cx, |bar, cx| {
            let selected =
                target.and_then(|id| bar.agents.iter().find(|a| a.chat_id == id).cloned());
            bar.viewing = selected;
            cx.notify();
            bar.viewing.as_ref().map(|agent| agent.chat_id)
        });
        if let Some(id) = next {
            self.viewing.insert(owner, id);
        } else {
            self.viewing.remove(&owner);
        }
        self.open(next.unwrap_or(owner), cx);
        if next.is_none() {
            bar.update(cx, |bar, cx| bar.refresh(owner, &self.session, cx));
        }
        self.focus_composer(window, cx);
    }

    /// The composer's background-work panel on Subagents.
    fn open_background_work(&mut self, cx: &mut Context<Self>) {
        self.composer.update(cx, |composer, cx| {
            composer.open_background(BackgroundTab::Subagents, cx)
        });
    }

    /// Ctrl X in the composer (with nothing selected to cut) and Show subagents open the
    /// background-work panel on Subagents.
    pub(super) fn arm_subagents(&mut self, cx: &mut Context<Self>) {
        self.open_background_work(cx);
    }

    /// Ctrl X from the transcript opens the panel too while the bar shows (the mock's window
    /// key; text fields keep it for cutting).
    pub(super) fn subagent_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(bar) = &self.subagent_bar else {
            return false;
        };
        let key = &event.keystroke;
        let mods = key.modifiers;
        if key.key != "x"
            || !mods.control
            || mods.shift
            || mods.alt
            || mods.platform
            || !bar.read(cx).visible()
            || !self.transcript_focus.contains_focused(window, cx)
            || self.composer.read(cx).background_open()
        {
            return false;
        }
        if !event.is_held {
            self.open_background_work(cx);
        }
        true
    }

    fn stop_worker(&mut self, run_id: String, cx: &mut Context<Self>) {
        let Some(bar) = self.subagent_bar.clone() else {
            return;
        };
        if !bar.update(cx, |bar, cx| {
            let pending = bar.stopping.insert(run_id.clone());
            cx.notify();
            pending
        }) {
            return;
        }
        let connection = self.session.connection.clone();
        let cancel = run_id.clone();
        let request = net::spawn(cx, async move { connection.cancel_run(&cancel).await });
        cx.spawn(async move |this, cx| {
            let result = request.await;
            let _ = this.update(cx, |this, cx| {
                bar.update(cx, |bar, cx| {
                    if result.is_err() {
                        bar.stopping.remove(&run_id);
                    }
                    if let Some(owner) = bar.owner {
                        bar.refresh(owner, &this.session, cx);
                    }
                    cx.notify();
                });
                if result.is_err() {
                    crate::toast::show("Couldn't stop the agent.", cx);
                }
            });
        })
        .detach();
    }

    /// Stops commands one after another. A failure is one quiet notice.
    fn stop_commands(&mut self, jobs: Vec<BackgroundJob>, cx: &mut Context<Self>) {
        let Some(bar) = self.subagent_bar.clone() else {
            return;
        };
        if jobs.is_empty() || bar.read(cx).command_stopping.is_some() {
            return;
        }
        let target = match jobs.as_slice() {
            [job] => job.id.clone(),
            _ => String::new(),
        };
        bar.update(cx, |bar, cx| {
            bar.command_stopping = Some(target);
            cx.notify();
        });
        let connection = self.session.connection.clone();
        let request = net::spawn(cx, async move {
            let mut failed = false;
            for job in jobs {
                failed |= connection
                    .stop_background_job(job.chat_id, &job.id)
                    .await
                    .is_err();
            }
            failed
        });
        cx.spawn(async move |this, cx| {
            let failed = request.await;
            let _ = this.update(cx, |_, cx| {
                bar.update(cx, |bar, cx| {
                    bar.command_stopping = None;
                    cx.notify();
                });
                if failed {
                    crate::toast::show(super::command_output::STOP_FAILED, cx);
                }
            });
        })
        .detach();
    }

    fn render_subagent_bar(
        &self,
        theme: Theme,
        _join_border: Option<gpui::Hsla>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(AnyElement, bool)> {
        let state = self.subagent_bar.as_ref()?.read(cx);
        if !state.visible() {
            return None;
        }
        let viewing = state.viewing.clone();
        let live = state.agents.iter().filter(|agent| agent.live).count();
        let parent = state
            .workers
            .workers
            .iter()
            .rev()
            .find(|worker| worker.depth == 0);
        let waiting = if viewing.is_none() {
            let waiting = self.running() && self.rows.iter().rev().take_while(|row| !matches!(row, super::rows::Row::User { .. }))
                .any(|row| matches!(row, super::rows::Row::Tool(tool)
                    if tool.name == "subagent_start" && tool.status.is_running()
                       && !kanto_frontend_shared::presentation::tool_views::spawned_agent(tool).background));
            state.parent_waiting.set(waiting);
            waiting
        } else {
            state.parent_waiting.get() && parent.is_some_and(|worker| worker.status.is_active())
        };
        let commands = state.commands.clone();
        let working = live > 0 || !commands.is_empty();
        // The chat waits on its commands while it is not running itself.
        let waiting = waiting || viewing.is_none() && !commands.is_empty() && !self.running();
        let label = if let Some(worker) = &viewing {
            format!("Talking to {}", worker.name)
        } else {
            live_label(live, commands.len(), waiting).unwrap_or_else(|| "Agent updates".into())
        };
        let names = state
            .agents
            .iter()
            .map(|agent| agent.name.as_str())
            .chain(commands.iter().map(|job| job.command.as_str()))
            .take(3)
            .collect::<Vec<_>>()
            .join(", ");
        let toggle = div()
            .id("subagent-switch")
            .track_focus(&state.toggle)
            .debug_selector(|| "subagent-switch".into())
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(30.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(7.))
            .rounded(px(7.))
            .hover(move |style| style.bg(theme.hover))
            .cursor_pointer()
            .child(super::transcript::agent_slot(
                working,
                "agents-working",
                theme,
            ))
            .child(div().flex_none().text_color(theme.text).child(label))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(theme.muted)
                    .child(names),
            )
            .child(icons::icon(icons::CHEVRON_DOWN, px(12.), theme.muted))
            .child(keycap("Ctrl X", theme))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.open_background_work(cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "space" | "enter") && !event.is_held {
                    cx.stop_propagation();
                    this.open_background_work(cx);
                }
            }));
        let stop_all = commands.clone();
        let header = div().flex().items_center().child(toggle).children(
            (waiting && viewing.is_none() && working).then(|| {
                div()
                    .id("subagent-wait-stop")
                    .h(px(24.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .rounded(px(5.))
                    .hover(move |style| style.bg(theme.hover))
                    .cursor_pointer()
                    .child("Stop")
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if live > 0 {
                            this.stop(cx);
                        }
                        this.stop_commands(stop_all.clone(), cx);
                    }))
            }),
        );
        let bar = div()
            .mb(px(6.))
            .flex()
            .flex_col()
            .text_size(px(12.))
            .text_color(theme.secondary)
            .child(header);
        Some((bar.into_any_element(), false))
    }
}

fn keycap(label: impl Into<gpui::SharedString>, theme: Theme) -> gpui::Div {
    div()
        .flex_none()
        .rounded(px(4.))
        .px(px(4.))
        .h(px(17.))
        .border_1()
        .border_color(theme.line)
        .bg(theme.hover)
        .text_size(px(10.))
        .line_height(px(15.))
        .text_color(theme.muted)
        .child(label.into())
}

#[gpui::test]
fn a_workers_change_for_another_chat_leaves_the_bar_alone(cx: &mut gpui::TestAppContext) {
    let bar = cx.new(SubagentBar::new);
    bar.update(cx, |bar, cx| {
        bar.owner = Some(7);
        let session = Session {
            machine: None,
            runtime_id: "test".into(),
            connection: kanto_client::http::HttpConnection::new("http://localhost:9", "test-token")
                .unwrap()
                .into(),
        };
        bar.refresh(8, &session, cx);
        assert_eq!(bar.owner, Some(7));
        assert!(bar.read.is_none() && !bar.pending);
    });
}

#[test]
fn the_bar_counts_agents_and_commands_like_the_mock() {
    assert_eq!(live_label(0, 0, false), None);
    assert_eq!(live_label(1, 0, false).as_deref(), Some("1 agent working"));
    assert_eq!(
        live_label(2, 0, true).as_deref(),
        Some("Waiting on 2 agents")
    );
    assert_eq!(
        live_label(1, 2, false).as_deref(),
        Some("1 agent and 2 commands running")
    );
    assert_eq!(
        live_label(0, 1, true).as_deref(),
        Some("Waiting on 1 command")
    );
}

#[gpui::test]
fn only_running_commands_show_newest_first(cx: &mut gpui::TestAppContext) {
    let job = |id: &str, status: &str, started_at: i64| BackgroundJob {
        id: id.into(),
        chat_id: 7,
        started_by_run_id: "run".into(),
        command: format!("pytest {id}"),
        cwd: "/work/lab".into(),
        notify: Default::default(),
        status: status.into(),
        exit_code: None,
        started_at,
        ended_at: None,
    };
    let bar = cx.new(SubagentBar::new);
    bar.update(cx, |bar, cx| {
        bar.owner = Some(7);
        assert!(!bar.visible());
        bar.set_commands(
            vec![
                job("old", "running", 1),
                job("done", "exited", 2),
                job("new", "running", 3),
            ],
            cx,
        );
        let ids: Vec<_> = bar.commands.iter().map(|job| job.id.as_str()).collect();
        assert_eq!(ids, ["new", "old"]);
        assert!(bar.visible(), "a running command shows the bar on its own");
        bar.set_commands(Vec::new(), cx);
        assert!(!bar.visible());
    });
}

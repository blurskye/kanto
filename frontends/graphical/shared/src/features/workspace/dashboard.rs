//! The wide dashboard: what needs you, the day as a timeline, what runs now and
//! what got done. The list and its counts follow the machine's event stream
//! through the shared attention state; today's runs are read again when a run
//! changes, earlier days once each as the timeline reaches them.
use crate::{
    features::attention::{
        needs::{self, Names},
        Live,
    },
    models::AppState,
    primitives::controls::{Button, Div, Section},
};
use dioxus::prelude::*;
use kanto_client::{
    connection::ClientError, connectors::ConnectorConnection,
    conversations::ConversationConnection, runs::RunHistoryConnection,
    schedules::SchedulesConnection,
};
use kanto_contracts::{
    attention::AttentionKind,
    runs::history::{RunListRequest, RunRecord, MAX_PAGE},
};
use std::collections::{BTreeMap, BTreeSet};

use super::timeline::{day_extent, day_label, merged, Ghost, TimelineView};

pub(crate) mod rows;
pub(crate) mod timeline;
pub(crate) mod today;

/// Both wide shells honor the device's saved launch view without replacing drafts.
pub(crate) fn use_startup(
    app: Signal<AppState>,
    mut dashboard: Signal<bool>,
    active: bool,
    on_load_chat: EventHandler<usize>,
) {
    let startup =
        try_consume_context::<crate::features::settings::general_preferences::GeneralPreferences>();
    let mut started = use_signal(|| false);
    use_effect(use_reactive!(|active| {
        use crate::features::settings::general_preferences::OpenWith;
        if !active || started() {
            return;
        }
        let Some(startup) = startup else {
            return;
        };
        if !(startup.ready)() {
            return;
        }
        let state = app.read();
        if state.configuration.is_none() {
            return;
        }
        // Never replace a restored chat, unsent text, uploads or an open editor.
        let untouched = state.chat.selected_chat == 0
            && state.chat.input.is_empty()
            && state.chat.attachments.is_empty()
            && state.chat.attachment_uploads == 0
            && !state.chat.conversation_pending
            && !state.chat.loading_chat
            && state.projects.editor_tabs.selected.is_none();
        let recent = state.projects.chats.first().map(|chat| chat.id);
        drop(state);
        started.set(true);
        if !untouched {
            return;
        }
        match startup.value.read().open_with {
            OpenWith::Dashboard => dashboard.set(true),
            OpenWith::LastChat => {
                if let Some(id) = recent {
                    on_load_chat.call(id);
                }
            }
            OpenWith::NewChat => {}
        };
    }));
}

/// How long Dashboard and Scheduled take to slide in or out, as in dashboard.css.
const SLIDE: std::time::Duration = std::time::Duration::from_millis(340);

/// Dashboard and Scheduled sit left of the chats and slide in, like the sidebar's
/// Bots | Projects | Chats. `children` is the chat view, which wears `kanto-main-panel
/// kanto-main-chat` when `slide` is set; without it (the phone) Scheduled simply hides and shows.
#[component]
pub(crate) fn MainTrack(
    app: Signal<AppState>,
    dashboard: Signal<bool>,
    /// The dashboard is the view on screen.
    showing: bool,
    scheduled: bool,
    /// Scheduled was opened once, so it stays mounted with its scroll position.
    schedules: bool,
    active: bool,
    slide: bool,
    reduced: bool,
    on_load_chat: EventHandler<usize>,
    children: Element,
) -> Element {
    // Keep the dashboard mounted only while shown or sliding out.
    let mut mounted = use_signal(|| false);
    let mut current = use_signal(|| showing);
    use_effect(use_reactive!(|showing| {
        current.set(showing);
        if showing {
            mounted.set(true);
        } else if *mounted.peek() {
            spawn(async move {
                futures_timer::Delay::new(SLIDE).await;
                if !*current.peek() {
                    mounted.set(false);
                }
            });
        }
    }));
    let view = if showing {
        "dashboard"
    } else if scheduled {
        "scheduled"
    } else {
        "chat"
    };
    rsx! {
        style { {include_str!("dashboard.css")} }
        Div { class: if slide { "kanto-main-track" } else { "kanto-main-views" },
            "data-view": view, "data-reduced": reduced.to_string(),
            if slide && mounted() {
                Div { class: "kanto-main-panel kanto-main-dashboard", inert: (!active || !showing).then_some(""),
                    Dashboard { app, active: active && showing,
                        on_load_chat: move |id| { dashboard.set(false); on_load_chat.call(id); },
                        on_close: move |_| dashboard.set(false) }
                }
            }
            if schedules {
                Div { class: if slide { "kanto-main-panel kanto-main-scheduled desktop-scheduled-view" } else { "desktop-scheduled-view" },
                    hidden: !slide && !scheduled, inert: (!active || !scheduled).then_some(""),
                    crate::features::schedules::SchedulesSettingsPanel { app, desktop: true, active: active && scheduled }
                }
            }
            {children}
        }
    }
}

/// What the dashboard's parts share.
#[derive(Clone, Copy)]
struct Ctx {
    app: Signal<AppState>,
    live: Live,
    on_load_chat: EventHandler<usize>,
    on_close: EventHandler<()>,
    /// One line under the title row, such as why a chat did not open.
    notice: Signal<Option<String>>,
    /// The one popover open, by row id.
    popover: Signal<Option<String>>,
}

impl Ctx {
    fn open_chat(mut self, chat_id: Option<i64>) {
        let Some(chat) = chat_id
            .and_then(|id| usize::try_from(id).ok())
            .filter(|id| *id > 0)
        else {
            return;
        };
        if crate::features::work::workers::navigation_blocked(&self.app.peek()) {
            self.notice.set(Some(
                "Send or clear your draft before opening another chat.".into(),
            ));
            return;
        }
        self.on_load_chat.call(chat);
    }
    fn open_scheduled(self) {
        let mut app = self.app;
        app.write().ui.desktop_scheduled = true;
        self.on_close.call(());
    }
}

/// Today's runs and the schedules due, as read from the machine.
#[derive(Clone, Debug, Default, PartialEq)]
struct Activity {
    runs: Vec<RunRecord>,
    /// Schedules due within a day, soonest first: the timeline's ghosts.
    ghosts: Vec<Ghost>,
    /// Group chats (more than one bot) to their bots, so their rows show the faces together.
    groups: Groups,
}

pub(crate) type Groups = std::collections::BTreeMap<i64, Vec<String>>;

/// The group, bot or agent face; a kind dot when no actor is known.
pub(crate) fn face(run: &RunRecord, groups: &Groups, size: u32, working: bool) -> Element {
    use crate::components::shared::avatar::{AgentFace, BotAvatar, BotCluster};
    if let Some(ids) = groups.get(&run.chat_id) {
        rsx! { BotCluster { ids: ids.clone(), size } }
    } else if let Some(bot) = run.bot_id.clone() {
        rsx! { BotAvatar { id: bot, size, working } }
    } else if let Some(id) = run.agent_id.clone() {
        let name = try_consume_context::<Signal<AppState>>()
            .map(|app| app.read().agent_name(&id))
            .unwrap_or_else(|| "Agent".into());
        rsx! { AgentFace { name, size, agent_id: Some(id) } }
    } else {
        rsx! { i { class: "dash-kind", "data-kind": today::kind(run.kind) } }
    }
}

/// Runs that overlap the day starting at `from`, newest first; a busy day takes a few pages.
async fn read_day_once(
    source: &crate::features::run_view::Source,
    from: i64,
    current: impl Fn() -> bool,
) -> Result<Vec<RunRecord>, ClientError> {
    if !current() {
        return Err(ClientError::StaleContext);
    }
    source.revalidate_retained().await?;
    let endpoint = source.retained_endpoint()?;
    let mut runs = Vec::new();
    let mut before = None;
    for _ in 0..5 {
        if !current() {
            return Err(ClientError::StaleContext);
        }
        let page = endpoint
            .list_runs(RunListRequest {
                from,
                to: from + 86_400,
                before,
                limit: MAX_PAGE,
            })
            .await?;
        runs.extend(page.runs);
        match page.next_before {
            Some(next) => before = Some(next),
            None => break,
        }
    }
    Ok(runs)
}

fn retain_runs(
    activity: &mut Option<Activity>,
    result: Result<Vec<RunRecord>, ClientError>,
) -> bool {
    let Ok(runs) = result else { return false };
    activity.get_or_insert_with(Activity::default).runs = runs;
    true
}

async fn read_day(
    source: &crate::features::run_view::Source,
    day: i64,
    current: impl Fn() -> bool,
) -> Result<Vec<RunRecord>, ClientError> {
    let mut result = Err(ClientError::StaleContext);
    for delay in [0, 250, 500, 1000] {
        if delay != 0 {
            futures_timer::Delay::new(std::time::Duration::from_millis(delay)).await;
        }
        result = read_day_once(source, day, &current).await;
        if !matches!(&result, Err(error) if !error.definitely_rejected()) {
            break;
        }
    }
    result
}

/// The dashboard's data, shared by the wide page and the phone: the attention
/// list, today's runs and the schedules due, earlier days as the timeline
/// reaches them, and the timeline's window. Today's runs are read again once a
/// burst of run events settles; nothing polls.
#[derive(Clone, Copy)]
pub(crate) struct Board {
    app: Signal<AppState>,
    pub(crate) live: Live,
    /// The page's clock in seconds. Ages read in minutes, so it moves every 30 s.
    now: Signal<i64>,
    pub(crate) offset: Memo<i32>,
    /// Read today's runs again, after a run was stopped.
    pub(crate) reload: Signal<u64>,
    activity: Signal<Option<(ReadOwner, i64, Activity)>>,
    day: Memo<i64>,
    visible: Signal<bool>,
    /// The timeline's window; the day row, the summary and the Done feed follow its day.
    pub(crate) view: Signal<TimelineView>,
    view_day: Memo<i64>,
    is_today: Memo<bool>,
    pub(crate) following: Memo<bool>,
    pub(crate) can_back: Memo<bool>,
    day_name: Memo<String>,
    history: Signal<BTreeMap<i64, Vec<RunRecord>>>,
    asked: Signal<BTreeSet<i64>>,
    cached_for: Signal<Option<ReadOwner>>,
    services: Resource<BTreeMap<String, String>>,
    reduced: bool,
}

type ReadOwner = (
    Option<crate::features::session::OwnerIdentity>,
    crate::features::draft::Edit,
);

fn read_owner(state: &AppState) -> ReadOwner {
    (
        state.auth.owner_identity(),
        state.chat_sessions.authority.clone(),
    )
}

pub(crate) fn use_board(app: Signal<AppState>, active: bool) -> Board {
    let mut visible = use_signal(|| active);
    use_effect(use_reactive!(|active| visible.set(active)));
    let live = crate::features::attention::use_live(app);
    let mut now = use_signal(crate::platform::clock::now_seconds);
    use_future(move || async move {
        loop {
            futures_timer::Delay::new(std::time::Duration::from_secs(30)).await;
            now.set(crate::platform::clock::now_seconds());
        }
    });
    let offset = use_memo(move || crate::platform::clock::utc_offset_minutes(now()));
    let day = use_memo(move || needs::day_start(now(), offset()));
    let owner = use_memo(move || read_owner(&app.read()));
    // Run events come in bursts while a run works; read the runs once the burst settles.
    let mut settled = use_signal(|| *live.runs.peek());
    use_effect(move || {
        let moved = (live.runs)();
        spawn(async move {
            futures_timer::Delay::new(std::time::Duration::from_millis(700)).await;
            if *live.runs.peek() == moved {
                settled.set(moved);
            }
        });
    });
    let reload = use_signal(|| 0_u64);
    let mut activity = use_signal(|| None::<(ReadOwner, i64, Activity)>);
    use_resource(move || {
        let owner = owner();
        let _ = (settled(), reload());
        let from = day();
        let active = visible();
        let source = crate::features::run_view::capture(app);
        async move {
            if !active || owner.0.is_none() {
                return;
            }
            let current = || *visible.peek() && *day.peek() == from && source.authority_current();
            let details = async {
                source.revalidate_retained().await?;
                if !current() {
                    return Err(ClientError::StaleContext);
                }
                let endpoint = source.retained_endpoint()?;
                Ok::<_, ClientError>(futures_util::join!(
                    endpoint.list_schedules(None),
                    endpoint.list_chats()
                ))
            };
            let (runs, details) = futures_util::join!(read_day(&source, from, current), details);
            if !current() || source.revalidate_retained().await.is_err() || !current() {
                return;
            }
            let mut next = activity
                .peek()
                .as_ref()
                .filter(|(key, date, _)| key == &owner && *date == from)
                .map(|(_, _, value)| value.clone());
            if !retain_runs(&mut next, runs) {
                return;
            }
            let mut next = next.unwrap();
            if let Ok((schedules, chats)) = details {
                if let Ok(chats) = chats {
                    next.groups = chats
                        .into_iter()
                        .filter(|chat| chat.bot_ids.len() > 1)
                        .map(|chat| (chat.id, chat.bot_ids))
                        .collect();
                }
                if let Ok(page) = schedules {
                    let now = crate::platform::clock::now_seconds();
                    let mut ghosts: Vec<Ghost> = page
                        .schedules
                        .into_iter()
                        .filter(|schedule| !schedule.retired && !schedule.definition.paused)
                        .filter_map(|schedule| {
                            let at = schedule
                                .next_at
                                .filter(|at| *at > now && *at - now < 86_400)?;
                            Some(Ghost {
                                id: schedule.id,
                                title: schedule.definition.name,
                                bot: schedule.definition.bot_id,
                                at: at as f64 * 1000.0,
                            })
                        })
                        .collect();
                    ghosts.sort_by(|a, b| a.at.total_cmp(&b.at));
                    next.ghosts = ghosts;
                }
            }
            activity.set(Some((owner, from, next)));
        }
    });
    let reduced = crate::features::appearance::motion_reduced();
    let view = use_signal(|| {
        let now = crate::primitives::motion::clock_ms();
        TimelineView::new(
            now,
            crate::platform::clock::utc_offset_minutes((now / 1000.0) as i64),
        )
    });
    let mut view = view;
    use_effect(move || {
        let offset = offset();
        if view.peek().offset_minutes != offset {
            view.write().offset_minutes = offset;
        }
    });
    let view_day = use_memo(move || (view.read().day() / 1000.0) as i64);
    let is_today = use_memo(move || view.read().is_today());
    let following = use_memo(move || view.read().following);
    let can_back = use_memo(move || view.read().can_step_back());
    let day_name = use_memo(move || {
        let view = view.read();
        day_label(&view, view.day())
    });
    // Earlier days, read once each as the window reaches them; a new owner reads them again.
    let mut history = use_signal(BTreeMap::<i64, Vec<RunRecord>>::new);
    let mut asked = use_signal(BTreeSet::<i64>::new);
    let mut cached_for = use_signal(|| None::<ReadOwner>);
    // A connection's service name, read only while one is down.
    let down = use_memo(move || {
        live.feed.read().as_ref().is_some_and(|feed| {
            feed.rows
                .iter()
                .any(|row| matches!(row.kind, AttentionKind::ConnectorDown { .. }))
        })
    });
    let services = use_resource(move || {
        let down = down();
        let _ = owner();
        let source = crate::features::run_view::capture(app);
        async move {
            if !down {
                return Default::default();
            }
            let Ok(endpoint) = source.retained_endpoint() else {
                return Default::default();
            };
            endpoint
                .connectors()
                .await
                .map(|views| {
                    views
                        .into_iter()
                        .map(|view| {
                            (
                                view.definition.id,
                                view.definition.draft.service.label().to_owned(),
                            )
                        })
                        .collect::<BTreeMap<_, _>>()
                })
                .unwrap_or_default()
        }
    });
    let board = Board {
        app,
        live,
        now,
        offset,
        reload,
        activity,
        day,
        visible,
        view,
        view_day,
        is_today,
        following,
        can_back,
        day_name,
        history,
        asked,
        cached_for,
        services,
        reduced,
    };
    let wanted = use_memo(move || view.read().earlier_days());
    use_effect(move || {
        let owner = owner();
        let days = wanted();
        let _ = (settled(), visible());
        if cached_for.peek().as_ref() != Some(&owner) {
            history.write().clear();
            asked.write().clear();
            cached_for.set(Some(owner.clone()));
        }
        if !*visible.peek() || owner.0.is_none() {
            return;
        }
        for day in days {
            if history.peek().contains_key(&day) || asked.peek().contains(&day) {
                continue;
            }
            asked.write().insert(day);
            let source = crate::features::run_view::capture(app);
            spawn(board.load(day, true, source, owner.clone()));
        }
    });
    board
}

impl Board {
    /// Reads one earlier day. An explicit step gets one attempt before moving;
    /// the visible window can then retry without holding up navigation.
    async fn load(
        self,
        day: i64,
        in_window: bool,
        source: crate::features::run_view::Source,
        owner: ReadOwner,
    ) {
        let mut history = self.history;
        let mut asked = self.asked;
        let start = self.view.peek().day();
        let current = || {
            *self.visible.peek()
                && source.authority_current()
                && if in_window {
                    self.view.peek().earlier_days().contains(&day)
                } else {
                    self.view.peek().day() == start
                }
        };
        let result = if in_window {
            read_day(&source, day, current).await
        } else {
            read_day_once(&source, day, current).await
        };
        if self.cached_for.peek().as_ref() == Some(&owner) {
            asked.write().remove(&day);
            if current() {
                if let Ok(runs) = result {
                    history.write().insert(day, runs);
                }
            }
        }
    }

    /// A day step opens around that day's runs, so an unread day is read first.
    pub(crate) fn step(self, steps: i32) {
        if steps < 0 && !*self.can_back.peek() {
            return;
        }
        let (target, today) = {
            let view = self.view.peek();
            (
                (view.step_target(steps) / 1000.0) as i64,
                (view.day_start(view.now) / 1000.0) as i64,
            )
        };
        let (mut asked, history, mut view, reduced) =
            (self.asked, self.history, self.view, self.reduced);
        let owner = read_owner(&self.app.peek());
        let source = crate::features::run_view::capture(self.app);
        let start = view.peek().day();
        spawn(async move {
            if *self.visible.peek()
                && self.cached_for.peek().as_ref() == Some(&owner)
                && target < today
                && !history.peek().contains_key(&target)
                && !asked.peek().contains(&target)
            {
                asked.write().insert(target);
                self.load(target, false, source, owner.clone()).await;
            }
            if !*self.visible.peek()
                || view.peek().day() != start
                || read_owner(&self.app.peek()) != owner
            {
                return;
            }
            let extent = (self.cached_for.peek().as_ref() == Some(&owner))
                .then(|| {
                    history
                        .peek()
                        .get(&target)
                        .and_then(|runs| day_extent(&view.peek(), runs, target as f64 * 1000.0))
                })
                .flatten();
            let goal = view.with_mut(|view| view.step_day(steps, extent));
            timeline::glide(view, goal, reduced);
        });
    }

    /// Back to the clock: the window glides there and follows it again.
    pub(crate) fn go_now(self) {
        let mut view = self.view;
        let goal = view.with_mut(TimelineView::go_now);
        timeline::glide(view, goal, self.reduced);
    }

    /// Everything the page draws this render, worked out once.
    pub(crate) fn snapshot(self) -> Snapshot {
        let (app, live, offset) = (self.app, self.live, (self.offset)());
        let now = (self.now)();
        let state = app.read();
        let owner = read_owner(&state);
        let activity = self.activity.read();
        let activity = activity
            .as_ref()
            .filter(|(key, day, _)| key == &owner && *day == (self.day)())
            .map(|(_, _, value)| value);
        let (runs, groups) = activity
            .map(|value| (value.runs.clone(), value.groups.clone()))
            .unwrap_or_default();
        let history_cache = self.history.read();
        let empty_history = BTreeMap::new();
        let history = if self.cached_for.read().as_ref() == Some(&owner) {
            &*history_cache
        } else {
            &empty_history
        };
        let names = Names {
            bots: state
                .bots
                .items
                .iter()
                .map(|bot| (bot.id.clone(), bot.name.clone()))
                .collect(),
            projects: state
                .projects
                .registered
                .iter()
                .map(|directory| (directory.id.clone(), directory.label.clone()))
                .chain(
                    state
                        .projects
                        .items
                        .iter()
                        .map(|project| (project.id.to_string(), project.title.clone())),
                )
                .collect(),
            agents: runs
                .iter()
                .filter_map(|run| {
                    let id = run.agent_id.as_ref()?;
                    Some((run.run_id.clone(), (id.clone(), state.agent_name(id))))
                })
                .collect(),
            chats: state
                .projects
                .chats
                .iter()
                .map(|chat| (chat.id as i64, chat.title.clone()))
                .collect(),
            accounts: state
                .auth
                .accounts
                .iter()
                .map(|account| {
                    (
                        account.id.clone(),
                        (account.provider_id.clone(), account.label.clone()),
                    )
                })
                .collect(),
            services: self.services.read().clone().unwrap_or_default(),
            groups: groups.clone(),
            now,
            offset_minutes: offset,
        };
        let machine = if state.machine_name.trim().is_empty() {
            "This machine".to_owned()
        } else {
            state.machine_name.clone()
        };
        drop(state);
        let feed = live.feed.read().clone();
        let list = feed
            .as_ref()
            .map(|feed| needs::needs(feed, &live.changes.read(), &names));
        let count = live.count();
        let ghosts = activity
            .map(|activity| activity.ghosts.clone())
            .unwrap_or_default();
        let all_runs = merged(&runs, history);
        let running = today::running(&runs);
        // The summary and the Done feed are the day in view; Running is only today's.
        let (today_view, shown_day, day_name) =
            ((self.is_today)(), (self.view_day)(), (self.day_name)());
        let shown_runs = if today_view {
            runs.clone()
        } else {
            history.get(&shown_day).cloned().unwrap_or_default()
        };
        let finished = today::finished(&shown_runs, shown_day);
        let stopped = finished.iter().filter(|run| today::stopped(run)).count();
        let failed = today::failed(&shown_runs, shown_day);
        let summary = today::summary(
            if today_view { running.len() } else { 0 },
            finished.len() - stopped,
            stopped,
            failed,
        );
        let quiet = [
            (!running.is_empty()).then(|| format!("{} running", running.len())),
            ghosts.first().map(|ghost| {
                format!(
                    "next: {} at {}",
                    ghost.title,
                    needs::clock((ghost.at / 1000.0) as i64, offset)
                )
            }),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let loaded = if today_view {
            activity.is_some()
        } else {
            history.contains_key(&shown_day)
        };
        let none = if today_view {
            "Nothing finished yet today.".to_owned()
        } else if day_name == "Yesterday" {
            "Nothing finished yesterday.".to_owned()
        } else {
            format!("Nothing finished on {day_name}.")
        };
        Snapshot {
            now,
            offset,
            list,
            count,
            groups,
            ghosts,
            all_runs,
            running,
            today_view,
            day_name,
            finished,
            stopped,
            summary,
            quiet,
            loaded,
            none,
            machine,
        }
    }
}

/// One render's worth of the dashboard.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Snapshot {
    pub(crate) now: i64,
    pub(crate) offset: i32,
    /// What needs you, in list order; `None` until the list is read.
    pub(crate) list: Option<Vec<needs::Need>>,
    /// The badge: hidden at zero and while the list is unknown.
    pub(crate) count: Option<u32>,
    pub(crate) groups: Groups,
    pub(crate) ghosts: Vec<Ghost>,
    /// Every run the timeline knows, today's and earlier days'.
    pub(crate) all_runs: Vec<RunRecord>,
    /// Today's root runs still going.
    pub(crate) running: Vec<RunRecord>,
    pub(crate) today_view: bool,
    pub(crate) day_name: String,
    /// The day in view's settled runs, failures left to Needs you.
    pub(crate) finished: Vec<RunRecord>,
    pub(crate) stopped: usize,
    pub(crate) summary: String,
    /// Under "Nothing needs you.": what runs and what is next.
    pub(crate) quiet: String,
    /// The day in view has been read.
    pub(crate) loaded: bool,
    /// What the Done feed says with nothing in it.
    pub(crate) none: String,
    /// The lane's name: the selected machine.
    pub(crate) machine: String,
}

#[component]
pub(crate) fn Dashboard(
    app: Signal<AppState>,
    #[props(default = true)] active: bool,
    on_load_chat: EventHandler<usize>,
    on_close: EventHandler<()>,
) -> Element {
    let board = use_board(app, active);
    let live = board.live;
    use_hook(move || live.reload());
    let notice = use_signal(|| None::<String>);
    let mut popover = use_signal(|| None::<String>);
    let ctx = use_context_provider(|| Ctx {
        app,
        live,
        on_load_chat,
        on_close,
        notice,
        popover,
    });
    let (mut view, following, can_back, reload) =
        (board.view, board.following, board.can_back, board.reload);
    let step = move |steps: i32| board.step(steps);
    let go_now = move || board.go_now();
    crate::features::back::use_back_handler(move || {
        if popover.peek().is_some() {
            popover.set(None);
        } else {
            on_close.call(());
        }
        true
    });

    let Snapshot {
        now,
        offset,
        list,
        count,
        groups,
        ghosts,
        all_runs,
        running,
        today_view,
        day_name,
        finished,
        stopped,
        summary,
        quiet,
        loaded,
        none,
        machine,
    } = board.snapshot();
    let collapsed = app.read().ui.desktop_sidebar_collapsed;
    rsx! {
        style { {crate::components::shared::avatar::STYLE} }
        Section { class: "dash", aria_label: "Dashboard",
            onkeydown: move |event: KeyboardEvent| {
                if event.key() != Key::Escape || event.is_composing() || !event.default_action_enabled() { return; }
                event.prevent_default(); event.stop_propagation();
                if popover.peek().is_some() { popover.set(None); } else { on_close.call(()); }
            },
            header { class: "dash-bar",
                Button { r#type: "button", class: "dash-icon",
                    aria_label: if collapsed { "Show sidebar" } else { "Hide sidebar" },
                    title: if collapsed { "Show sidebar" } else { "Hide sidebar" },
                    aria_expanded: (!collapsed).to_string(),
                    onclick: move |_| { let mut app = app; app.with_mut(|state| state.ui.desktop_sidebar_collapsed = !collapsed); },
                    Glyph { name: "sidebar" } }
                h1 { "Dashboard" }
                if let Some(count) = count { span { class: "dash-count", "{count} need you" } }
            }
            Div { class: "dash-scroll",
                Div { class: "dash-page",
                    if let Some(message) = (ctx.notice)() { p { class: "dash-notice", role: "status", "{message}" } }
                    if let Some(list) = list {
                        rows::Needs { rows: list, count: count.unwrap_or(0), now, quiet }
                    }
                    section { class: "dash-today", aria_label: "{day_name}",
                        Div { class: "dash-label dash-dayrow",
                            span { class: "dash-days", role: "group", aria_label: "Day",
                                Button { r#type: "button", class: "dash-icon", aria_label: "Earlier day",
                                    disabled: !can_back(), onclick: move |_| step(-1), Glyph { name: "right" } }
                                h2 { "{day_name}" }
                                Button { r#type: "button", class: "dash-icon", aria_label: "Later day",
                                    disabled: today_view, onclick: move |_| step(1), Glyph { name: "right" } }
                            }
                            if !summary.is_empty() { span { "{summary}" } }
                            span { class: "dash-dayrow-end",
                                if !following() {
                                    Button { r#type: "button", class: "dash-now", onclick: move |_| go_now(), i {} "Now" }
                                }
                                span { class: "dash-zoom", role: "group", aria_label: "Zoom",
                                    Button { r#type: "button", class: "dash-icon", aria_label: "Zoom out",
                                        onclick: move |_| view.with_mut(|view| view.zoom(1.5, 0.5)), Glyph { name: "minus", size: 13 } }
                                    Button { r#type: "button", class: "dash-icon", aria_label: "Zoom in",
                                        onclick: move |_| view.with_mut(|view| view.zoom(1.0 / 1.5, 0.5)), Glyph { name: "plus", size: 13 } }
                                }
                            }
                        }
                        Div { class: "dash-card dash-timeline",
                            timeline::Timeline { view, runs: all_runs, ghosts, machine, loaded, on_step: move |steps| step(steps) }
                        }
                    }
                    Div { class: if today_view { "dash-lower" } else { "dash-lower single" },
                        if !finished.is_empty() || loaded {
                            section { class: "dash-done", aria_label: "Done",
                                h2 { class: "dash-label", "Done" if !today_view { " · {day_name}" } " " if !finished.is_empty() { span { "{finished.len() - stopped}" } } }
                                if !finished.is_empty() {
                                    Done { runs: finished.clone(), offset, groups: groups.clone() }
                                } else {
                                    p { class: "dash-none", "{none}" }
                                }
                            }
                        }
                        if today_view {
                            Running { runs: running, loaded, reload, groups }
                        }
                    }
                }
            }
        }
        if popover().is_some() {
            Button { r#type: "button", class: "dash-dismiss", tabindex: "-1", aria_label: "Close", onclick: move |_| popover.set(None) }
        }
    }
}

/// Who ran a run, in plain words: the bot, else the agent.
pub(crate) fn runner(state: &AppState, run: &RunRecord) -> String {
    run.bot_id
        .as_deref()
        .map(|id| {
            state
                .bots
                .by_id(id)
                .map_or_else(|| id.to_owned(), |bot| bot.name.clone())
        })
        .or_else(|| run.agent_id.as_deref().map(|id| state.agent_name(id)))
        .unwrap_or_default()
}

/// What settled today, grouped by project, each group a card.
#[component]
fn Done(runs: Vec<RunRecord>, offset: i32, groups: Groups) -> Element {
    let ctx = use_context::<Ctx>();
    let state = ctx.app.read();
    let cards = today::groups(
        &runs,
        |id| {
            let id: usize = id.parse().ok()?;
            state
                .projects
                .items
                .iter()
                .find(|project| project.id == id)
                .map(|project| project.title.clone())
        },
        |id| {
            state
                .bots
                .by_id(id)
                .map_or_else(|| id.to_owned(), |bot| bot.name.clone())
        },
    );
    let cards: Vec<_> = cards
        .into_iter()
        .map(|group| {
            let rows: Vec<_> = group
                .rows
                .iter()
                .map(|run| (run.clone(), runner(&state, run)))
                .collect();
            (group.name.clone(), today::group_counts(&group), rows)
        })
        .collect();
    drop(state);
    rsx! {
        Div { class: "dash-done-grid",
            for (name, counts, rows) in cards {
                Div { key: "{name}", class: "dash-card dash-done-group",
                    h3 { span { "{name}" } small { "{counts}" } }
                    for (run, who) in rows {
                        crate::components::shared::avatar::AvatarHost { key: "{run.run_id}", class: "dash-done-host",
                            Button { r#type: "button", class: if today::stopped(&run) { "dash-done-row stopped" } else { "dash-done-row" },
                                "data-kind": today::kind(run.kind),
                                onclick: { let chat = run.chat_id; move |_| ctx.open_chat(Some(chat)) },
                                time { {needs::clock(run.settled_at.unwrap_or(run.created_at), offset)} }
                                {face(&run, &groups, 18, false)}
                                span { class: "dash-done-main",
                                    strong { "{run.title}" }
                                    small { {today::report(&run)} }
                                }
                                em { "{who}" }
                            }
                        }
                    }
                }
            }
        }
    }
}

pub(crate) async fn stop_run(
    source: crate::features::run_view::Source,
    reload: Signal<u64>,
    id: String,
) {
    let result = async {
        source.revalidate_retained().await?;
        kanto_client::connection::RuntimeConnection::cancel_run(source.retained_endpoint()?, &id)
            .await
    }
    .await;
    if source.authority_current() {
        publish_stop(source.app, reload, result);
    }
}

fn publish_stop(
    mut app: Signal<AppState>,
    mut reload: Signal<u64>,
    result: Result<(), ClientError>,
) {
    const MESSAGE: &str = "Couldn't stop the run. Try again.";
    if result.is_err() {
        app.write().ui.shortcut_status = Some(MESSAGE.into());
        crate::features::shortcuts::clear_shortcut_status(app);
    } else {
        if reload.try_peek().is_ok() {
            reload += 1;
        }
        if app.peek().ui.shortcut_status.as_deref() == Some(MESSAGE) {
            app.write().ui.shortcut_status = None;
        }
    }
}

/// The rail of runs still going: elapsed ticks each second; Stop asks the run to end.
#[component]
fn Running(runs: Vec<RunRecord>, loaded: bool, reload: Signal<u64>, groups: Groups) -> Element {
    let ctx = use_context::<Ctx>();
    let mut now = use_signal(crate::platform::clock::now_seconds);
    use_future(move || async move {
        loop {
            futures_timer::Delay::new(std::time::Duration::from_secs(1)).await;
            now.set(crate::platform::clock::now_seconds());
        }
    });
    let mut stopping = use_signal(|| None::<String>);
    let state = ctx.app.read();
    let rows: Vec<_> = runs
        .iter()
        .map(|run| {
            let agent = run
                .agent_id
                .as_deref()
                .map(|id| state.agent_name(id))
                .unwrap_or_default();
            (run.clone(), today::run_meta(run, &agent, now()))
        })
        .collect();
    drop(state);
    let count = rows.len();
    rsx! {
        aside { class: "dash-running", aria_labelledby: "dash-running",
            h2 { class: "dash-label", id: "dash-running", "Running " if count > 0 { span { "{count}" } } }
            for (run, meta) in rows {
                crate::components::shared::avatar::AvatarHost { key: "{run.run_id}", class: "dash-run",
                    {face(&run, &groups, 20, true)}
                    Div { class: "dash-run-main",
                        Button { r#type: "button", class: "dash-link",
                            onclick: { let chat = run.chat_id; move |_| ctx.open_chat(Some(chat)) }, "{run.title}" }
                        if let Some(step) = today::run_step(&run) { span { class: "dash-step", "{step}" } }
                        span { class: "dash-meta", "{meta}" }
                    }
                    Button { r#type: "button", class: "dash-stop", aria_label: "Stop {run.title}",
                        disabled: stopping().is_some() || run.status == kanto_contracts::runs::RunLifecycleState::Cancelling,
                        onclick: {
                            let id = run.run_id.clone();
                            move |_| {
                                if stopping.peek().is_some() { return; }
                                let source = crate::features::run_view::capture(ctx.app);
                                let id = id.clone();
                                stopping.set(Some(id.clone()));
                                spawn(async move {
                                    stop_run(source, reload, id).await;
                                    stopping.set(None);
                                });
                            }
                        },
                        "Stop" }
                }
            }
            if count == 0 && loaded { p { class: "dash-none", "Nothing running" } }
        }
    }
}

/// The dashboard's outline icons (Lucide, as the mock draws them).
#[component]
pub(crate) fn Glyph(name: &'static str, #[props(default = 14)] size: u32) -> Element {
    let shape = match name {
        "sidebar" => rsx! {
            rect { width: "18", height: "18", x: "3", y: "3", rx: "2" }
            path { d: "M9 3v18" }
        },
        "send" => rsx! {
            path { d: "M14.536 21.686a.5.5 0 0 0 .937-.024l6.5-19a.496.496 0 0 0-.635-.635l-19 6.5a.5.5 0 0 0-.024.937l7.93 3.18a2 2 0 0 1 1.112 1.11z" }
            path { d: "m21.854 2.147-10.94 10.939" }
        },
        "chat" => rsx! {
            path { d: "M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z" }
        },
        "error" => rsx! {
            circle { cx: "12", cy: "12", r: "10" }
            line { x1: "12", x2: "12", y1: "8", y2: "12" }
            line { x1: "12", x2: "12.01", y1: "16", y2: "16" }
        },
        "chevron" => rsx! { path { d: "m6 9 6 6 6-6" } },
        "right" => rsx! { path { d: "m9 18 6-6-6-6" } },
        "back" => rsx! {
            path { d: "m12 19-7-7 7-7" }
            path { d: "M19 12H5" }
        },
        "square" => rsx! { rect { width: "18", height: "18", x: "3", y: "3", rx: "2" } },
        "minus" => rsx! { path { d: "M5 12h14" } },
        "plus" => rsx! {
            path { d: "M5 12h14" }
            path { d: "M12 5v14" }
        },
        "key" => rsx! {
            path { d: "M2.586 17.414A2 2 0 0 0 2 18.828V21a1 1 0 0 0 1 1h3a1 1 0 0 0 1-1v-1a1 1 0 0 1 1-1h1a1 1 0 0 0 1-1v-1a1 1 0 0 1 1-1h.172a2 2 0 0 0 1.414-.586l.814-.814a6.5 6.5 0 1 0-4-4z" }
            circle { cx: "16.5", cy: "7.5", r: ".5", fill: "currentColor" }
        },
        _ => rsx! {},
    };
    rsx! {
        svg { class: "dash-glyph", width: "{size}", height: "{size}", view_box: "0 0 24 24",
            style: crate::components::shared::icons::OUTLINE_ICON_STYLE, "aria-hidden": "true", {shape} }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_contracts::runs::{
        history::{RunKind, RunOrigin},
        RunLifecycleState,
    };

    fn refused() -> ClientError {
        ClientError::Refused {
            status: 503,
            message: "PRIVATE-SENTINEL".into(),
        }
    }

    #[test]
    fn failed_run_read_retains_rows_and_failed_run_count() {
        let run = RunRecord {
            run_id: "one".into(),
            title: "Check the build".into(),
            chat_id: 1,
            parent_run_id: None,
            kind: RunKind::Chat,
            agent_id: None,
            model: None,
            project_id: None,
            bot_id: None,
            origin: RunOrigin::Session,
            created_at: 1,
            settled_at: Some(2),
            status: RunLifecycleState::Failed,
            worker_count: 0,
            step: None,
            report: None,
        };
        let mut activity = None;
        assert!(!retain_runs(&mut activity, Err(refused())));
        assert!(activity.is_none());
        assert!(retain_runs(&mut activity, Ok(vec![run.clone()])));
        assert!(!retain_runs(&mut activity, Err(refused())));
        let runs = activity.unwrap().runs;
        assert_eq!(runs, vec![run]);
        assert_eq!(today::failed(&runs, 0), 1);
    }

    #[test]
    fn failed_stop_uses_one_safe_toast_without_refreshing() {
        let mut dom = VirtualDom::new(|| {
            let app = use_signal(AppState::default);
            let reload = use_signal(|| 0);
            use_hook(move || {
                publish_stop(app, reload, Err(refused()));
                assert_eq!(*reload.peek(), 0);
                assert_eq!(
                    app.peek().ui.shortcut_status.as_deref(),
                    Some("Couldn't stop the run. Try again.")
                );
                publish_stop(app, reload, Ok(()));
                assert_eq!(*reload.peek(), 1);
                assert!(app.peek().ui.shortcut_status.is_none());
            });
            rsx! {}
        });
        dom.rebuild_in_place();
    }
}

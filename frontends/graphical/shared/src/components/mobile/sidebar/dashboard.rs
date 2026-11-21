//! The phone's dashboard, after the crisp mock's PhoneDashboard: what needs you
//! as three-line rows, the day on a timeline you swipe and pinch, what runs now
//! and what got done. It reads the wide dashboard's data (`use_board`), so the
//! list and its count follow the machine's event stream and nothing polls.
use crate::{
    components::{
        mobile::sheet::{use_sheet_gate, Sheet},
        shared::avatar::{AvatarHost, BotAvatar, BotCluster},
    },
    features::{
        attention::needs::{self, Act, Actor, Need},
        workspace::dashboard::{
            face,
            rows::{action_feedback, perform, Call},
            stop_run, today, use_board, Board, Glyph, Groups, Snapshot,
        },
    },
    models::AppState,
    primitives::controls::{Button, Div},
};
use dioxus::prelude::*;
use kanto_contracts::runs::{history::RunRecord, RunLifecycleState};

mod timeline;

/// Rows shown before the rest fold behind "n more".
const FOLD: usize = 4;
/// An approval longer than this is cut off on a phone row, so Allow opens its chat.

/// The list folds only when that hides two rows or more.
fn folds(len: usize) -> bool {
    len > FOLD + 1
}

/// What the dashboard's parts share.
#[derive(Clone, Copy)]
struct Ctx {
    app: Signal<AppState>,
    board: Board,
    on_load_chat: EventHandler<usize>,
    on_close: EventHandler<()>,
    /// One line under the title row, such as why a chat did not open.
    notice: Signal<Option<String>>,
    scheduled: Signal<bool>,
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
        self.on_close.call(());
    }
    fn open_scheduled(mut self) {
        self.scheduled.set(true);
    }
    fn settings(self, section: &'static str) {
        dioxus::router::navigator().push(crate::routes::AppRoute::SettingsSection {
            section: section.into(),
        });
        self.on_close.call(());
    }
}

#[component]
pub(super) fn Dashboard(
    app: Signal<AppState>,
    on_close: EventHandler<()>,
    on_load_chat: EventHandler<usize>,
    #[props(default)] marked_ask: Option<String>,
) -> Element {
    let board = use_board(app, true);
    let notice = use_signal(|| None::<String>);
    let mut scheduled = use_signal(|| false);
    use_context_provider(|| Ctx {
        app,
        board,
        on_load_chat,
        on_close,
        notice,
        scheduled,
    });
    crate::features::back::use_back_handler(move || {
        if scheduled() {
            return false;
        }
        on_close.call(());
        true
    });
    let snapshot = board.snapshot();
    let count = snapshot.count;
    rsx! {
        style { dangerous_inner_html: include_str!("dashboard.css") }
        style { dangerous_inner_html: crate::components::shared::avatar::STYLE }
        Div { class: "pd", role: "dialog", aria_modal: "true", aria_label: "Dashboard", tabindex: "-1", autofocus: true,
            onkeydown: move |event: KeyboardEvent| if event.key() == Key::Escape && !event.is_composing() && event.default_action_enabled() {
                event.prevent_default(); event.stop_propagation(); on_close.call(());
            },
            header { class: "pd-bar",
                Button { r#type: "button", class: "pd-icon", aria_label: "Back from dashboard", onclick: move |_| on_close.call(()),
                    Glyph { name: "back", size: 18 } }
                h1 { "Dashboard" }
                if let Some(count) = count { span { class: "pd-count", "{count} need you" } }
            }
            Page { snapshot, marked_ask }
        }
        // Fix on a blocked schedule opens Scheduled over the dashboard.
        if scheduled() { Scheduled { app, on_close: move |_| scheduled.set(false) } }
    }
}

/// The scrolling page under the title row.
#[component]
fn Page(snapshot: Snapshot, marked_ask: Option<String>) -> Element {
    let ctx = use_context::<Ctx>();
    let board = ctx.board;
    let Snapshot {
        now,
        offset,
        list,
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
        ..
    } = snapshot;
    rsx! {
        Div { class: "pd-scroll",
            if let Some(message) = (ctx.notice)() { p { class: "pd-notice", role: "status", "{message}" } }
            if let Some(list) = list {
                Needs { rows: list, now, quiet, marked_ask }
            }
            section { class: "pd-today", aria_label: "{day_name}",
                Div { class: "pd-dayrow",
                    span { class: "pd-days", role: "group", aria_label: "Day",
                        Button { r#type: "button", class: "pd-icon", aria_label: "Earlier day",
                            disabled: !(board.can_back)(), onclick: move |_| board.step(-1), Glyph { name: "right", size: 16 } }
                        h2 { class: "pd-title", "{day_name}" }
                        Button { r#type: "button", class: "pd-icon", aria_label: "Later day",
                            disabled: today_view, onclick: move |_| board.step(1), Glyph { name: "right", size: 16 } }
                    }
                    if !(board.following)() {
                        Button { r#type: "button", class: "pd-now", onclick: move |_| board.go_now(), i {} "Now" }
                    }
                }
                if !summary.is_empty() { p { class: "pd-summary", "{summary}" } }
                timeline::PhoneTimeline { view: board.view, runs: all_runs, ghosts, machine, groups: groups.clone(), offset, loaded }
            }
            if today_view && !running.is_empty() {
                Running { runs: running, groups: groups.clone() }
            }
            if !finished.is_empty() {
                section { class: "pd-done", aria_label: "Done",
                    h2 { class: "pd-title", "Done" if !today_view { " · {day_name}" } span { "{finished.len() - stopped}" } }
                    Done { runs: finished, offset, groups }
                }
            } else if loaded && !today_view {
                p { class: "pd-none", "{none}" }
            }
        }
    }
}

/// Needs you: three-line rows, the urgent ones first; past four the rest fold.
#[component]
fn Needs(
    rows: Vec<Need>,
    now: i64,
    quiet: String,
    #[props(default)] marked_ask: Option<String>,
) -> Element {
    let mut show_all = use_signal(|| false);
    if rows.is_empty() {
        return rsx! {
            Div { class: "pd-empty", role: "status",
                p { "Nothing needs you." }
                if !quiet.is_empty() { p { "{quiet}" } }
            }
        };
    }
    let total = rows.len();
    let below_fold = marked_ask
        .as_ref()
        .is_some_and(|id| rows.iter().skip(FOLD).any(|need| &need.id == id));
    let folded = !show_all() && !below_fold && folds(total);
    let shown = if folded { &rows[..FOLD] } else { &rows[..] };
    let groups = needs::bands(shown);
    let headers = groups.len() > 1;
    rsx! {
        section { class: "pd-needs", aria_label: "Needs you",
            for (band, rows) in groups {
                Div { key: "{band.label()}", class: "pd-group",
                    if headers { h2 { class: "pd-band", "{band.label()}" } }
                    for need in rows {
                        Row { key: "{need.id}", marked: marked_ask.as_deref() == Some(need.id.as_str()), need, now }
                    }
                }
            }
            if folds(total) && !below_fold {
                Button { r#type: "button", class: "pd-more", aria_expanded: show_all().to_string(),
                    onclick: move |_| { let open = *show_all.peek(); show_all.set(!open); },
                    if show_all() { "Show less" } else { "{total - FOLD} more" }
                    Glyph { name: "chevron", size: 14 }
                }
            }
        }
    }
}

/// One row: who and where, the thing itself, then its age and actions.
/// A refused action keeps the row and uses the app's toast.
#[component]
fn Row(need: Need, now: i64, #[props(default)] marked: bool) -> Element {
    let ctx = use_context::<Ctx>();
    let mut busy = use_signal(|| false);
    // A question's options open in a sheet; they don't fit a phone row.
    let mut asking = use_signal(|| false);
    let mut expanded = use_signal(|| false);
    let mut call = move |call: Call| {
        if *busy.peek() {
            return;
        }
        let source = crate::features::run_view::capture(ctx.app);
        let failure = call.failure();
        busy.set(true);
        spawn(async move {
            let result = perform(&source, call).await;
            busy.set(false);
            if !source.authority_current() {
                return;
            }
            action_feedback(ctx.app, &result, failure);
            if result.is_ok() {
                ctx.board.live.reload();
            }
        });
    };
    let chat = need.chat_id;
    let open = move |_: MouseEvent| ctx.open_chat(chat);
    let disabled = busy();
    // The window's attention owner retains the operation across closing and resizing.
    let live = ctx.board.live;
    let reset = live.resets.offered(live, &need.id, now);
    let reset_id = need.id.clone();
    let reduced = crate::features::appearance::motion_reduced();
    let reset_action = rsx! {
        if let Some(pending) = reset {
            Button { r#type: "button", class: "pd-btn pd-reset", disabled: disabled || pending,
                "data-reduced": reduced.to_string(),
                onclick: move |_| live.resets.redeem(live, &reset_id), "Use reset" }
        }
    };
    let actions = match need.act.clone() {
        Act::BotAsk { ask_id } => {
            let deny = ask_id.clone();
            rsx! {
                Button { r#type: "button", class: "pd-btn", disabled,
                    onclick: move |_| call(Call::BotAsk { ask_id: deny.clone(), allow: false }), "Deny" }
                if need.detail.chars().count() > 40 && !expanded() {
                    Button { r#type: "button", class: "pd-btn", disabled,
                        onclick: move |_| expanded.set(true), "Allow…" }
                } else {
                    Button { r#type: "button", class: "pd-btn", disabled,
                        onclick: move |_| call(Call::BotAsk { ask_id: ask_id.clone(), allow: true }), "Allow" }
                }
            }
        }
        Act::Choice { .. } => rsx! {
            Button { r#type: "button", class: "pd-btn", aria_haspopup: "dialog", aria_expanded: asking().to_string(), disabled,
                onclick: move |_| asking.set(true), "Answer" }
        },
        Act::Answer => rsx! {
            Button { r#type: "button", class: "pd-btn", onclick: open, "Answer" }
        },
        Act::Failed { event_id } => rsx! {
            Button { r#type: "button", class: "pd-btn", disabled, onclick: move |_| call(Call::Dismiss(event_id.clone())), "Dismiss" }
            Button { r#type: "button", class: "pd-btn", onclick: open, "Open" }
        },
        Act::Connector { connection_id } => rsx! {
            Button { r#type: "button", class: "pd-btn", disabled, onclick: move |_| call(Call::Reconnect(connection_id.clone())), "Reconnect" }
        },
        Act::Blocked { schedule_id } => rsx! {
            Button { r#type: "button", class: "pd-btn", disabled, onclick: move |_| call(Call::Pause(schedule_id.clone())), "Pause" }
            Button { r#type: "button", class: "pd-btn", onclick: move |_| ctx.open_scheduled(), "Fix" }
        },
        Act::Result { event_id } => {
            let seen = event_id.clone();
            rsx! {
                Button { r#type: "button", class: "pd-btn", disabled, onclick: move |_| call(Call::Dismiss(event_id.clone())), "Dismiss" }
                // A result is seen once it's opened.
                Button { r#type: "button", class: "pd-btn",
                    onclick: move |_| { call(Call::Dismiss(seen.clone())); ctx.open_chat(chat); }, "Open" }
            }
        }
        Act::Changes { target, merge } => {
            let discard = target.clone();
            rsx! {
                Button { r#type: "button", class: "pd-btn", disabled, onclick: move |_| call(Call::Discard(discard.clone())), "Discard" }
                if chat.is_some() { Button { r#type: "button", class: "pd-btn", onclick: open, "Review" } }
                // Only a clean worktree copy merges; the machine says why when it won't.
                if merge {
                    Button { r#type: "button", class: "pd-btn", disabled, onclick: move |_| call(Call::Merge(target.clone())), "Merge" }
                }
            }
        }
        Act::Secret => rsx! {
            Button { r#type: "button", class: "pd-btn", onclick: move |_| ctx.settings("secrets"), "Replace" }
        },
        Act::SignIn => rsx! {
            Button { r#type: "button", class: "pd-btn", onclick: move |_| ctx.settings("providers"), "Sign in" }
        },
        Act::Quota => rsx! {
            Button { r#type: "button", class: "pd-btn", onclick: move |_| ctx.settings("quota-usage"), "Usage" }
            {reset_action.clone()}
        },
        Act::Reset { event_id } => rsx! {
            Button { r#type: "button", class: "pd-btn", disabled, onclick: move |_| call(Call::Dismiss(event_id.clone())), "Ignore" }
            {reset_action}
        },
    };
    let face = match &need.actor {
        Actor::Bot(id) => {
            rsx! { BotAvatar { id: id.clone(), size: 25, attention: need.attention() } }
        }
        Actor::Group(ids) => rsx! { BotCluster { ids: ids.clone(), size: 25 } },
        Actor::Agent(Some((id, name))) => rsx! {
            crate::components::shared::avatar::AgentFace { name: name.clone(), agent_id: Some(id.clone()), size: 20 }
        },
        Actor::Agent(None) => rsx! {},
        Actor::Error => {
            rsx! { span { class: "pd-actor-icon error", Glyph { name: "error", size: 14 } } }
        }
        Actor::Key => rsx! { span { class: "pd-actor-icon", Glyph { name: "key", size: 14 } } },
        Actor::Provider(logo) => {
            rsx! { span { class: "pd-actor-icon", crate::features::provider_settings::ProviderLogo { logo_svg: *logo } } }
        }
    };
    let code = matches!(need.act, Act::BotAsk { .. });
    let sheet = match (&need.act, asking()) {
        (
            Act::Choice {
                question_id,
                options,
                other,
            },
            true,
        ) => {
            let question_id = question_id.clone();
            rsx! {
                AnswerSheet { who: need.headline.clone(), question: need.detail.clone(), options: options.clone(), other: *other,
                    on_close: move |_| asking.set(false),
                    on_answer: move |answer: String| {
                        asking.set(false);
                        call(Call::Answer { question_id: question_id.clone(), answer });
                    },
                    on_other: move |_| { asking.set(false); ctx.open_chat(chat); } }
            }
        }
        _ => rsx! {},
    };
    rsx! {
        AvatarHost { class: if marked { "pd-need pd-need-marked" } else { "pd-need" },
            span { class: "pd-actor", aria_hidden: "true", {face} }
            Div { class: "pd-need-main",
                onmounted: move |event: MountedEvent| {
                    if marked {
                        spawn(async move { let _ = event.data().scroll_to(dioxus::html::ScrollBehavior::Instant).await; });
                    }
                },
                p { class: "pd-line",
                    strong { "{need.headline}" }
                    if !need.meta.is_empty() { span { " · {need.meta}" } }
                }
                p { class: if code { "pd-detail code" } else { "pd-detail" },
                    if need.error_glyph() { Glyph { name: "error", size: 12 } }
                    if let Some((added, removed)) = need.diff {
                        span { class: "pd-diff", b { "+{added}" } " " s { "−{removed}" } }
                    }
                    span { style: if expanded() { "white-space: pre-wrap; overflow-wrap: anywhere" } else { "" }, "{need.detail}" }
                }
                Div { class: "pd-foot",
                    if need.shows_age() { time { {needs::age(need.since, now)} } }
                    span { class: "pd-actions", {actions} }
                }
            }
        }
        {sheet}
    }
}

/// A question's options as a bottom sheet; Other… opens the chat to type an answer.
#[component]
fn AnswerSheet(
    who: String,
    question: String,
    options: Vec<String>,
    other: bool,
    on_close: EventHandler<()>,
    on_answer: EventHandler<String>,
    on_other: EventHandler<()>,
) -> Element {
    let gate = use_sheet_gate();
    rsx! {
        Sheet { label: "{who} asked", gate, variant: "dashboard", on_close,
            header { class: "pd-sheet-heading", h2 { class: "pd-sheet-title", "{question}" } }
            Div { class: "pd-sheet-options",
                for option in options {
                    Button { key: "{option}", r#type: "button", class: "pd-sheet-option",
                        onclick: {
                            let option = option.clone();
                            move |_| if !gate.swallowed() { on_answer.call(option.clone()) }
                        },
                        "{option}" }
                }
                if other {
                    Button { r#type: "button", class: "pd-sheet-option",
                        onclick: move |_| if !gate.swallowed() { on_other.call(()) },
                        "Other…" Glyph { name: "chat", size: 14 } }
                }
            }
        }
    }
}

/// What runs now, today only: the elapsed time ticks each second; Stop asks it to end.
#[component]
fn Running(runs: Vec<RunRecord>, groups: Groups) -> Element {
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
        section { class: "pd-running", aria_label: "Running",
            h2 { class: "pd-title", "Running" span { "{count}" } }
            for (run, meta) in rows {
                AvatarHost { key: "{run.run_id}", class: "pd-run",
                    {face(&run, &groups, 20, true)}
                    Button { r#type: "button", class: "pd-run-main", "data-kind": today::kind(run.kind),
                        onclick: { let chat = run.chat_id; move |_| ctx.open_chat(Some(chat)) },
                        strong { "{run.title}" }
                        if let Some(step) = today::run_step(&run) { span { "{step}" } }
                        small { "{meta}" }
                    }
                    Button { r#type: "button", class: "pd-btn", aria_label: "Stop {run.title}",
                        disabled: stopping().is_some() || run.status == RunLifecycleState::Cancelling,
                        onclick: {
                            let id = run.run_id.clone();
                            move |_| {
                                if stopping.peek().is_some() { return; }
                                stopping.set(Some(id.clone()));
                                let source = crate::features::run_view::capture(ctx.app);
                                let id = id.clone();
                                spawn(async move {
                                    stop_run(source, ctx.board.reload, id).await;
                                    stopping.set(None);
                                });
                            }
                        },
                        "Stop" }
                }
            }
        }
    }
}

/// What settled on the day in view, grouped by project, latest first.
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
    drop(state);
    rsx! {
        for group in cards {
            h3 { key: "{group.name}", class: "pd-band", "{group.name} · {today::group_counts(&group)}" }
            for run in group.rows.clone() {
                AvatarHost { key: "{run.run_id}", class: "pd-done-host",
                    Button { r#type: "button", class: if today::stopped(&run) { "pd-done-row stopped" } else { "pd-done-row" },
                        "data-kind": today::kind(run.kind),
                        onclick: { let chat = run.chat_id; move |_| ctx.open_chat(Some(chat)) },
                        time { {needs::clock(run.settled_at.unwrap_or(run.created_at), offset)} }
                        {face(&run, &groups, 18, false)}
                        span { strong { "{run.title}" } small { {today::report(&run)} } }
                    }
                }
            }
        }
    }
}

#[component]
pub(super) fn Scheduled(app: Signal<AppState>, on_close: EventHandler<()>) -> Element {
    crate::features::back::use_back_handler(move || {
        on_close.call(());
        true
    });
    rsx! {
        style { dangerous_inner_html: include_str!("dashboard.css") }
        Div { class: "pd pd-scheduled", role: "dialog", aria_modal: "true", aria_label: "Scheduled", tabindex: "-1", autofocus: true,
            onkeydown: move |event: KeyboardEvent| if event.key() == Key::Escape && !event.is_composing() && event.default_action_enabled() {
                event.prevent_default(); event.stop_propagation(); on_close.call(());
            },
            header { class: "pd-bar",
                Button { r#type: "button", class: "pd-icon", aria_label: "Back", onclick: move |_| on_close.call(()),
                    Glyph { name: "back", size: 18 } }
                h1 { "Scheduled" }
            }
            Div { class: "pd-scroll", crate::features::schedules::SchedulesSettingsPanel { app } }
        }
    }
}

#[cfg(test)]
mod tests;

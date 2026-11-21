//! Real chat-tree inspection. No task creation UI and no locally invented runs.
mod conversation;
use super::state::{Scope, Stamp};
use crate::{
    components::shared::avatar::AgentFace,
    models::AppState,
    primitives::controls::{Button, Div, Input, Section},
};
use dioxus::prelude::*;
use kanto_client::connection::{ClientError, RunEvents, RuntimeConnection};
use kanto_contracts::runs::{
    workers::{Worker, WorkerTree},
    AgentEvent, AgentRunInspection, RunLifecycleState, SequencedAgentEvent,
};
use kanto_frontend_shared::conversations::run_projection::{child_run_label, UNKNOWN_CHILD_NAME};
use std::collections::VecDeque;

fn delegated(worker: &Worker) -> bool {
    worker.parent_run_id.is_some()
}
fn navigation_blocked(app: &AppState) -> bool {
    !app.chat.input.is_empty()
        || app.chat.draft_activity.composing
        || !app.chat.attachments.is_empty()
        || app.chat.attachment_uploads > 0
}
fn row_id(view: u64, run: &str) -> String {
    format!("workspace-{view}-subagent-{run}")
}
/// A phone row reads at a glance: running, done, failed or stopped.
fn phone_state(value: RunLifecycleState) -> (&'static str, &'static str) {
    match value {
        RunLifecycleState::Queued | RunLifecycleState::Running | RunLifecycleState::Cancelling => {
            ("running", "Running")
        }
        RunLifecycleState::Completed => ("done", "Done"),
        RunLifecycleState::Failed => ("failed", "Failed"),
        RunLifecycleState::Cancelled | RunLifecycleState::Interrupted => ("stopped", "Stopped"),
    }
}
fn worker_label(worker: &Worker) -> String {
    let mut label = child_run_label(Some(&worker.name), Some(&worker.assignment));
    if worker.assignment_truncated {
        label.push('…');
    }
    label
}
fn phone_purpose(worker: &Worker) -> String {
    worker
        .assignment
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or(&worker.name)
        .to_owned()
}

fn worker_duration(worker: &Worker) -> Option<String> {
    let seconds = worker.ended_at?.saturating_sub(worker.started_at?).max(0);
    Some(format!("{}:{:02}", seconds / 60, seconds % 60))
}

fn model_label(app: Signal<AppState>, worker: &Worker) -> Option<String> {
    let model = worker.model_id.as_deref()?;
    app.read()
        .model_catalogs()
        .get(worker.provider_id.as_deref()?)?
        .iter()
        .find(|item| item.id == model)
        .map(|item| item.label.clone())
}

fn back_id(view: u64) -> String {
    format!("workspace-{view}-subagents-back")
}
fn back_to_list(
    app: Signal<AppState>,
    scope: &Scope,
    view: u64,
    mut selected: Signal<Option<Worker>>,
    composing: bool,
) -> bool {
    if composing || !scope.current(&app.peek()) || super::state::blocked(&app.peek()) {
        return false;
    }
    let Some(worker) = selected.take() else {
        return false;
    };
    crate::primitives::focus::current().request(&row_id(view, &worker.run_id));
    true
}
fn status(value: RunLifecycleState) -> &'static str {
    match value {
        RunLifecycleState::Queued => "Queued",
        RunLifecycleState::Running => "Working",
        RunLifecycleState::Cancelling => "Stopping",
        RunLifecycleState::Completed => "Completed",
        RunLifecycleState::Failed => "Failed",
        RunLifecycleState::Cancelled => "Stopped",
        RunLifecycleState::Interrupted => "Interrupted",
    }
}

#[component]
pub(super) fn Subagents(
    app: Signal<AppState>,
    scope: Scope,
    view: u64,
    active: bool,
    #[props(default)] phone: bool,
    on_load_chat: EventHandler<usize>,
    #[props(default)] on_open_worker: Option<EventHandler<Worker>>,
    #[props(default = true)] can_open: bool,
) -> Element {
    let composition = consume_context::<super::Composition>();
    let mut query = use_signal(String::new);
    let mut selected = use_signal(|| None::<Worker>);
    let mut refresh = use_signal(|| 0u64);
    let mut cache = use_signal(|| None::<(Stamp, WorkerTree)>);
    let mut access_denied = use_signal(|| false);
    let shown = use_memo(use_reactive!(|active| active));
    let identity = use_memo(move || Stamp::capture(&app.read()));
    let live = crate::features::attention::use_live(app);
    let read_scope = scope.clone();
    let tree = use_resource(move || {
        let stamp = identity();
        let visible = shown();
        let _ = refresh();
        let _ = (live.runs)();
        let scope = read_scope.clone();
        let source = crate::features::run_view::capture(app);
        async move {
            if !visible || scope.chat_id <= 0 || !scope.current(&app.peek()) {
                return (stamp, None);
            }
            let result = async {
                source.revalidate().await?;
                let tree = source.endpoint()?.workers(scope.chat_id).await?;
                source.revalidate().await?;
                Ok::<_, ClientError>(tree)
            }
            .await;
            (
                stamp,
                Some(if source.current() {
                    result
                } else {
                    Err(ClientError::StaleContext)
                }),
            )
        }
    });
    use_effect(move || {
        if let Some((stamp, Some(result))) = tree.read().as_ref() {
            if !stamp.current(&app.peek()) {
                return;
            }
            match result {
                Ok(tree) => {
                    cache.set(Some((stamp.clone(), tree.clone())));
                    access_denied.set(false);
                }
                Err(ClientError::Unauthorized | ClientError::Forbidden) => {
                    cache.set(None);
                    access_denied.set(true);
                }
                Err(_) => {}
            }
        }
    });
    let back_scope = scope.clone();
    crate::features::back::use_back_handler(move || {
        *shown.peek() && back_to_list(app, &back_scope, view, selected, *composition.0.peek())
    });
    let current = tree
        .read()
        .as_ref()
        .filter(|(stamp, _)| stamp == &identity())
        .and_then(|(_, result)| result.clone());
    let denied = access_denied()
        || matches!(
            current.as_ref(),
            Some(Err(ClientError::Unauthorized | ClientError::Forbidden))
        );
    let projection = super::use_verified_source(app, active && scope.current(&app.read()));
    let cached =
        cache().filter(|(stamp, _)| !denied && projection.is_some() && stamp.current(&app.peek()));
    let fresh = cached
        .as_ref()
        .is_some_and(|(stamp, _)| stamp == &identity());
    let workers = cached
        .as_ref()
        .map(|(_, tree)| {
            tree.workers
                .iter()
                .filter(|worker| delegated(worker))
                .cloned()
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let search = query().to_lowercase();
    let matches = workers
        .iter()
        .filter(|worker| {
            format!(
                "{} {} {}",
                worker.name,
                worker.assignment,
                status(worker.status)
            )
            .to_lowercase()
            .contains(&search)
        })
        .cloned()
        .collect::<Vec<_>>();
    let detail = selected();
    let key_scope = scope.clone();
    let detail_scope = scope.clone();
    rsx! {
        Section { class: "kanto-subagents", aria_label: "Subagent activity",
            onkeydown: move |event: KeyboardEvent| {
                if active && !event.is_composing() && event.default_action_enabled() && !event.is_auto_repeating()
                    && event.key() == Key::Escape && selected.peek().is_some() {
                    event.prevent_default(); event.stop_propagation(); back_to_list(app, &key_scope, view, selected, *composition.0.peek());
                }
            },
            Div { hidden: detail.is_some(), inert: if active && detail.is_none() { None } else { Some("") },
                Div { class: "kanto-subagents-toolbar", hidden: workers.len() <= 10 && query().is_empty(),
                    Input { class: "kanto-subagent-search", aria_label: "Search subagents", placeholder: "Search names, assignments or status",
                        value: query(), oninput: move |event: FormEvent| query.set(event.value()) }
                    Button { class: "kanto-workspace-text-button", r#type: "button", onclick: move |_| refresh += 1, "Refresh" }
                }

                if scope.chat_id <= 0 {
                    p { class: "kanto-workspace-notice",
                        if phone { "Agents this chat starts appear here." } else { "No subagents yet." }
                    }
                } else {
                    if phone {
                        ul { class: "phone-work-list",
                            for worker in matches.iter().cloned() {
                                {
                                    let source = crate::features::run_view::capture(app);
                                    let item = worker.clone();
                                    let (state, label) = phone_state(worker.status);
                                    let title = phone_purpose(&worker);
                                    let duration = worker_duration(&worker);
                                    let agent = worker.name.clone();
                                    rsx! {
                                        li { key: "{worker.run_id}",
                                            Button { id: row_id(view, &worker.run_id), class: "phone-work-row", r#type: "button", "data-state": state,
                                                onclick: move |_| {
                                                    if active && source.current() {
                                                        selected.set(Some(item.clone()));
                                                        crate::primitives::focus::current().request(&back_id(view));
                                                    }
                                                },
                                                if state == "done" {
                                                    span { class: "phone-work-check", aria_hidden: "true",
                                                        svg { view_box: "0 0 24 24", path { d: "m5 12 4 4L19 6" } }
                                                    }
                                                } else {
                                                    AgentFace { name: worker.name.clone(), agent_id: worker.agent_id.clone(), size: 29 }
                                                }
                                                span { class: "phone-work-text",
                                                    span { class: "phone-work-title", "{title}" }
                                                    span { class: "phone-work-meta",
                                                        "{agent} · " span { class: "phone-work-state", "{label}" }
                                                        if let Some(duration) = duration { " · {duration}" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    } else {
                        for worker in matches.iter().cloned() {
                            {
                                let source = crate::features::run_view::capture(app);
                                let item = worker.clone();
                                let title = worker_label(&worker);
                                rsx! {
                                    Button { key: "{worker.run_id}", id: row_id(view, &worker.run_id), class: "kanto-subagent-row", r#type: "button", "data-state": worker.status.as_str(),
                                        disabled: !can_open,
                                        title: if !can_open { "Close a workspace tab to open this conversation" } else { "Open conversation" },
                                        onclick: move |_| {
                                            if active && source.current() {
                                                if let Some(open) = on_open_worker {
                                                    open.call(item.clone());
                                                } else {
                                                    selected.set(Some(item.clone()));
                                                    crate::primitives::focus::current().request(&back_id(view));
                                                }
                                            }
                                        },
                                        AgentFace { name: worker.name.clone(), agent_id: worker.agent_id.clone(), size: 20, done: worker.status == RunLifecycleState::Completed }
                                        span { class: "kanto-subagent-label",
                                            strong { "{title}" }
                                            if let Some(model) = model_label(app, &worker) {
                                                span { class: "kanto-workspace-meta", "{model}" }
                                            }
                                        }
                                        span { class: "kanto-subagent-status", if worker.status == RunLifecycleState::Completed { "Done" } else { "{status(worker.status)}" } }
                                        span { aria_hidden: "true", "›" }
                                    }
                                }
                            }
                        }
                    }
                    if workers.is_empty() && fresh && matches!(current, Some(Ok(_))) {
                        p { class: "kanto-workspace-notice",
                            "No subagents in this conversation yet."
                        }
                    } else if !workers.is_empty() && matches.is_empty() {
                        p { class: "kanto-workspace-notice", "No matching subagents." }
                    }
                    if cached.as_ref().is_some_and(|(_, tree)| tree.more) {
                        p { class: "kanto-workspace-meta", "Showing the first 256 runs." }
                    }
                }
            }
            if let Some(worker) = detail {
                Detail { key: "{worker.run_id}", app, worker, scope: scope.clone(), view, denied, active: active && !denied, on_load_chat, phone,
                    on_back: move |_| { back_to_list(app, &detail_scope, view, selected, *composition.0.peek()); } }
            }
        }
    }
}

#[derive(Clone, Default)]
struct Activity {
    cursor: i64,
    rows: VecDeque<(i64, String)>,
    child_names: VecDeque<(String, String)>,
    omitted: usize,
    error: Option<ClientError>,
    closed: bool,
}
impl Activity {
    fn accept(&mut self, event: SequencedAgentEvent) -> Result<(), ClientError> {
        if event.sequence <= self.cursor {
            return Err(ClientError::InvalidResponse);
        }
        self.cursor = event.sequence;
        if let Some(text) = self.describe(event.event) {
            self.rows.push_back((event.sequence, text));
            if self.rows.len() > 128 {
                self.rows.pop_front();
                self.omitted += 1;
            }
        }
        Ok(())
    }

    fn child_name(&self, run_id: &str) -> &str {
        self.child_names
            .iter()
            .rev()
            .find(|(id, _)| id == run_id)
            .map_or(UNKNOWN_CHILD_NAME, |(_, name)| name.as_str())
    }

    fn describe(&mut self, event: AgentEvent) -> Option<String> {
        Some(match event {
            AgentEvent::ChildRunStarted {
                run_id,
                agent_name,
                task,
                ..
            } => {
                let label = child_run_label(agent_name.as_deref(), task.as_deref());
                if let Some(name) = agent_name {
                    self.child_names.push_back((run_id, name));
                    if self.child_names.len() > 128 {
                        self.child_names.pop_front();
                    }
                }
                label
            }
            AgentEvent::ChildRunProgress {
                run_id,
                status,
                detail,
                ..
            } => {
                format!("{}: {status} · {detail}", self.child_name(&run_id))
            }
            AgentEvent::ChildRunCompleted { run_id, ok, .. } => format!(
                "Subagent {}: {}",
                self.child_name(&run_id),
                if ok {
                    "reported a successful result"
                } else {
                    "reported an unsuccessful result"
                }
            ),
            event => return describe(event),
        })
    }
}
// These are factual activity labels, not a replacement/clipped rendition of
// provider reasoning, answers or tool output. Full content stays in its chat.
fn describe(event: AgentEvent) -> Option<String> {
    Some(match event {
        AgentEvent::RunStarted { .. } => "Run started".into(),
        AgentEvent::TurnStarted { turn, attempt } => format!("Turn {turn} · attempt {attempt}"),
        AgentEvent::TurnCompleted { turn } => format!("Turn {turn} finished"),
        event @ AgentEvent::RetryScheduled { .. } => {
            return kanto_frontend_shared::conversations::run_projection::retry_activity(&event);
        }
        AgentEvent::CancellationRequested => "Stop requested".into(),
        AgentEvent::RunCancelled { message } => format!("Stopped: {message}"),
        AgentEvent::RunInterrupted { message } => format!("Interrupted: {message}"),
        AgentEvent::RunCompleted => "Execution completed".into(),
        AgentEvent::RunFailed { message, .. } | AgentEvent::Error { message } => {
            format!("Error: {message}")
        }
        AgentEvent::RuntimeSelected {
            provider_id,
            model_id,
            ..
        } => format!("Model: {provider_id} / {model_id}"),
        AgentEvent::ToolStarted { name, target, .. } => format!(
            "Tool started: {name}{}",
            target.map(|t| format!(" · {t}")).unwrap_or_default()
        ),
        AgentEvent::ToolResult {
            name, ok, outcome, ..
        } => {
            let result = match outcome {
                Some(kanto_contracts::runs::ToolOutcome::CommandExitNonzero) => {
                    "command exited nonzero"
                }
                Some(kanto_contracts::runs::ToolOutcome::BlockedByRule) => "Blocked by your rule",
                Some(kanto_contracts::runs::ToolOutcome::Failure) => "reported failure",
                Some(kanto_contracts::runs::ToolOutcome::Unknown) => "outcome unknown",
                Some(kanto_contracts::runs::ToolOutcome::Success) => "reported success",
                None if ok => "reported success",
                None => "reported failure",
            };
            format!("Tool {name}: {result}")
        }
        AgentEvent::ContextCompaction { completed } => if completed {
            "Compaction finished"
        } else {
            "Compaction started"
        }
        .into(),
        _ => return None,
    })
}

#[component]
pub(super) fn Detail(
    app: Signal<AppState>,
    worker: Worker,
    scope: Scope,
    view: u64,
    denied: bool,
    active: bool,
    on_load_chat: EventHandler<usize>,
    on_back: EventHandler<()>,
    phone: bool,
) -> Element {
    let mut refresh = use_signal(|| 0u64);
    let mut reconnect = use_signal(|| 0u64);
    let mut activity = use_signal(Activity::default);
    let mut busy = use_signal(|| None::<Stamp>);
    let mut notice = use_signal(|| None::<(String, bool)>);
    let mut access_denied = use_signal(|| false);
    let shown = use_memo(use_reactive!(|active| active));
    let identity = use_memo(move || Stamp::capture(&app.read()));
    use_effect(move || {
        let current = identity();
        if busy.peek().as_ref().is_some_and(|stamp| stamp != &current) {
            busy.set(None);
            notice.set(None);
        }
    });
    let inspect_id = worker.run_id.clone();
    let inspect_scope = scope.clone();
    let worker_chat = worker.chat_id;
    let inspection = use_resource(move || {
        let stamp = identity();
        let visible = shown();
        let _ = refresh();
        let id = inspect_id.clone();
        let scope = inspect_scope.clone();
        let source = crate::features::run_view::capture(app);
        async move {
            if !visible || !scope.current(&app.peek()) {
                return (stamp, None);
            }
            let result = async {
                source.revalidate().await?;
                let record = source.endpoint()?.inspect_run(&id).await?;
                source.revalidate().await?;
                if record.as_ref().is_some_and(|record| {
                    record.run_id != id
                        || record.chat_id != worker_chat
                        || record.parent_run_id.is_none()
                }) {
                    Err(ClientError::InvalidResponse)
                } else {
                    Ok(record)
                }
            }
            .await;
            (
                stamp,
                Some(if source.current() {
                    result
                } else {
                    Err(ClientError::StaleContext)
                }),
            )
        }
    });
    use_future(move || async move {
        loop {
            futures_timer::Delay::new(std::time::Duration::from_secs(2)).await;
            if *shown.peek() {
                refresh += 1;
            }
        }
    });
    use_effect(move || {
        if let Some((stamp, Some(result))) = inspection.read().as_ref() {
            if !stamp.current(&app.peek()) {
                return;
            }
            match result {
                Ok(Some(_)) => access_denied.set(false),
                Err(ClientError::Unauthorized | ClientError::Forbidden) | Ok(None) => {
                    access_denied.set(true)
                }
                Err(_) => {}
            }
        }
    });
    let stream_id = worker.run_id.clone();
    let stream_scope = scope.clone();
    let _stream = use_resource(move || {
        let stamp = identity();
        let visible = shown();
        let _ = reconnect();
        let id = stream_id.clone();
        let scope = stream_scope.clone();
        let source = crate::features::run_view::capture(app);
        let cursor = activity.peek().cursor;
        async move {
            if !visible || !scope.current(&app.peek()) {
                return;
            }
            activity.with_mut(|value| {
                value.error = None;
                value.closed = false;
            });
            let result = async {
                source.revalidate().await?;
                let mut events = source.endpoint()?.subscribe_run(&id, cursor).await?;
                let mut checked_at = std::time::Instant::now();
                loop {
                    let event = events.next().await?;
                    if checked_at.elapsed() >= std::time::Duration::from_secs(2) {
                        source.revalidate().await?;
                        checked_at = std::time::Instant::now();
                    }
                    if !source.current() || !stamp.current(&app.peek()) {
                        return Err(ClientError::StaleContext);
                    }
                    let Some(event) = event else {
                        activity.write().closed = true;
                        return Ok(());
                    };
                    activity.write().accept(event)?;
                }
            }
            .await;
            if source.current() && stamp.current(&app.peek()) {
                if let Err(error) = result {
                    activity.write().error = Some(error);
                }
            }
        }
    });
    let result = inspection
        .read()
        .as_ref()
        .filter(|(stamp, _)| stamp == &identity())
        .and_then(|(_, result)| result.clone());
    let denied = denied
        || access_denied()
        || matches!(
            result.as_ref(),
            Some(Err(ClientError::Unauthorized | ClientError::Forbidden)) | Some(Ok(None))
        );
    let projection = super::use_verified_source(app, active && scope.current(&app.read()));
    let exposed = projection.is_some() && !denied;
    let record: Option<AgentRunInspection> = result
        .as_ref()
        .and_then(|result| result.as_ref().ok())
        .and_then(Clone::clone);
    let can_stop = record.as_ref().is_some_and(|record| {
        matches!(
            record.status,
            RunLifecycleState::Queued | RunLifecycleState::Running
        )
    }) && busy().is_none();
    let stop_id = worker.run_id.clone();
    let log = activity();
    let navigation_scope = scope.clone();
    let stop_scope = scope.clone();
    rsx! {
        Div { class: "kanto-subagent-detail",
            Button { id: if phone { back_id(view) } else { format!("workspace-{view}-subagent-{}-back", worker.run_id) }, class: "kanto-workspace-text-button", r#type: "button", onclick: move |_| on_back.call(()), "← Subagents" }
            if exposed { Div { inert: if active { None } else { Some("") },
            if !phone && record.is_some() {
                conversation::Conversation { app, scope: scope.clone(), chat: worker_chat, active: active && exposed }
            }
            details { class: "kanto-subagent-inspection", open: phone,
            summary { hidden: phone, "Run details" }
            Div { class: "kanto-subagent-heading",
                h2 { "{worker.name}" }
                if let Some(record) = record.as_ref() { span { class: "kanto-subagent-status", "{status(record.status)}" } }
            }
            p { class: "kanto-subagent-assignment", "{worker.assignment}" }
            if worker.assignment_truncated { p { class: "kanto-workspace-meta", "Preview. Open the chat for the full request." } }
            if let Some(model) = model_label(app, &worker) { p { class: "kanto-workspace-meta", "Model · {model}" } }
            if let Some(record) = record.as_ref() {
                p { class: "kanto-workspace-meta", "Phase · {record.phase.as_str()} · attempt {record.attempt}" }
            }
            Div { class: "kanto-subagent-actions",
                Button { class: "kanto-workspace-text-button", r#type: "button", disabled: !active,
                    onclick: move |_| {
                        let source = crate::features::run_view::capture(app);
                        if !source.current() || !active || !navigation_scope.current(&app.peek()) { return; }
                        if navigation_blocked(&app.peek()) {
                            notice.set(Some(("Send or clear your draft before opening the subagent chat.".into(), true)));
                            return;
                        }
                        if worker_chat > 0 { on_load_chat.call(worker_chat as usize); }
                    }, "Open conversation" }
                if can_stop {
                    Button { class: "kanto-workspace-text-button kanto-workspace-error", r#type: "button", disabled: !active,
                        onclick: move |_| {
                            let source = crate::features::run_view::capture(app);
                            if !active || !source.current() || !stop_scope.current(&app.peek()) || busy.peek().is_some() { return; }
                            let stamp = Stamp::capture(&app.peek());
                            let id = stop_id.clone(); busy.set(Some(stamp.clone())); notice.set(None);
                            spawn(async move {
                                let result = async {
                                    source.revalidate().await?;
                                    source.endpoint()?.cancel_run(&id).await?;
                                    source.revalidate().await
                                }.await;
                                if !source.current() || !stamp.current(&app.peek()) || *busy.peek() != Some(stamp) { return; }
                                busy.set(None);
                                notice.set(Some(match result {
                                    Ok(()) => ("Stopping…".into(), false),
                                    Err(_) => ("Couldn't stop the agent. Try again.".into(), true),
                                }));
                                refresh += 1;
                            });
                        }, "Stop subtree" }
                }
            }
            if let Some((message, failed)) = notice() {
                p { class: if failed { "kanto-workspace-error" } else { "kanto-workspace-meta" }, role: if failed { "alert" } else { "status" }, "{message}" }
            }
            }
            details { class: "kanto-subagent-recorded", open: phone,
            summary { hidden: phone, "Recorded activity" }
            h3 { class: "kanto-subagent-log-heading", hidden: !phone, "Recorded activity" }
            if log.error.is_some() || log.closed {
                Button { class: "kanto-workspace-text-button", r#type: "button", onclick: move |_| reconnect += 1, "Reconnect activity" }
            }
            if log.omitted > 0 { p { class: "kanto-workspace-meta", "{log.omitted} earlier activity entries are not shown here; full received content remains in the conversation." } }
            ol { class: "kanto-subagent-events", aria_label: "Recorded run activity",
                for (sequence, text) in log.rows { li { key: "{sequence}", "{text}" } }
            }
            if log.cursor == 0 { p { class: "kanto-workspace-meta", "No activity received yet." } }
            }
            } }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(all(
        target_os = "linux",
        not(feature = "device-store"),
        any(feature = "server", not(feature = "desktop-client"))
    ))]
    mod compact {
        use super::*;
        use crate::features::{attention::Live, session};
        use kanto_contracts::events::AppEvent;
        use std::{cell::RefCell, rc::Rc};

        #[derive(Default)]
        struct Probe {
            app: Option<Signal<AppState>>,
            live: Option<Live>,
            reads: usize,
            reply: Option<Result<WorkerTree, ClientError>>,
        }
        fn fixture((owner, probe): (session::VerifiedPairedOwner, Rc<RefCell<Probe>>)) -> Element {
            use_context_provider(|| owner.clone());
            use_context_provider(|| session::Connection {
                endpoint: Ok(owner.endpoint()),
                owner: dioxus::core::current_scope_id(),
                run_observer: Default::default(),
            });
            let app = use_signal(|| {
                let mut state = AppState::default();
                state.auth.set_paired_owner(owner);
                state
            });
            crate::features::authority_retirement::fixtures::provide(app);
            let composing = use_signal(|| false);
            use_context_provider(|| crate::features::workspace::Composition(composing));
            let live = crate::features::attention::use_live(app);
            use_hook(|| {
                probe.borrow_mut().app = Some(app);
                probe.borrow_mut().live = Some(live);
            });
            let scope = Scope::capture(&app.read()).unwrap();
            rsx! { Subagents { key: "{scope.chat_id}", app, scope, view: 1, active: true, phone: true, on_load_chat: |_| {} } }
        }
        async fn mount(probe: Rc<RefCell<Probe>>) -> VirtualDom {
            use kanto_client::in_process::{InProcessBody, InProcessConnection};
            let status = session::fixtures::paired_status(&"a".repeat(32), "owner");
            let transport_probe = probe.clone();
            let endpoint = InProcessConnection::from_dispatch(move |path, _, _| {
                let reply = match path {
                    "/api/auth/status" => Ok(serde_json::to_vec(&status).unwrap()),
                    "/api/agent/workers" => {
                        let mut probe = transport_probe.borrow_mut();
                        probe.reads += 1;
                        probe
                            .reply
                            .clone()
                            .unwrap_or(Ok(WorkerTree::default()))
                            .map(|tree| serde_json::to_vec(&tree).unwrap())
                    }
                    _ => Err(ClientError::Incompatible),
                };
                Box::pin(async move { reply.map(InProcessBody::from_bytes) })
            });
            let owner = session::verify_paired_owner(session::fixtures::session(
                endpoint,
                &"a".repeat(32),
                "owner",
            ))
            .await
            .unwrap();
            let mut dom = VirtualDom::new_with_props(fixture, (owner, probe.clone()));
            dom.rebuild_in_place();
            crate::features::workspace::paired_fixtures::settle(&mut dom).await;
            dom
        }

        #[tokio::test]
        async fn compact_empty_labels_require_a_successful_existing_chat_read() {
            let probe = Rc::new(RefCell::new(Probe::default()));
            let mut dom = mount(probe.clone()).await;
            assert!(dioxus::ssr::render(&dom).contains("Agents this chat starts appear here."));
            assert_eq!(probe.borrow().reads, 0);
            probe.borrow_mut().reply = Some(Err(ClientError::Offline));
            probe.borrow().app.unwrap().write().chat.selected_chat = 7;
            crate::features::workspace::paired_fixtures::settle(&mut dom).await;
            let html = dioxus::ssr::render(&dom);
            assert!(
                !html.contains("No subagents")
                    && !html.contains("Loading subagents")
                    && !html.contains("Subagents unavailable")
            );
            probe.borrow_mut().reply = Some(Ok(WorkerTree::default()));
            probe.borrow().live.unwrap().changed(AppEvent::RunSettled {
                run_id: "root".into(),
            });
            crate::features::workspace::paired_fixtures::settle(&mut dom).await;
            let html = dioxus::ssr::render(&dom);
            assert_eq!(
                html.matches("No subagents in this conversation yet.")
                    .count(),
                1
            );
            assert!(!html.contains("Agents this chat starts appear here."));
        }

        #[tokio::test]
        async fn push_changes_refresh_the_mounted_worker_tree_without_timer_reads() {
            let probe = Rc::new(RefCell::new(Probe::default()));
            let mut dom = mount(probe.clone()).await;
            probe.borrow().app.unwrap().write().chat.selected_chat = 7;
            crate::features::workspace::paired_fixtures::settle(&mut dom).await;
            let initial = probe.borrow().reads;
            for event in [
                AppEvent::RunChanged {
                    run_id: "child".into(),
                    chat_id: 7,
                    status: RunLifecycleState::Running,
                    step: None,
                },
                AppEvent::RunSettled {
                    run_id: "child".into(),
                },
            ] {
                probe.borrow().live.unwrap().changed(event);
                crate::features::workspace::paired_fixtures::settle(&mut dom).await;
            }
            assert_eq!(probe.borrow().reads, initial + 2);
            tokio::time::sleep(std::time::Duration::from_millis(2100)).await;
            crate::features::workspace::paired_fixtures::settle(&mut dom).await;
            assert_eq!(probe.borrow().reads, initial + 2);
        }
    }
    #[test]
    fn root_assistant_is_not_a_subagent_and_unknown_completion_is_not_invented() {
        let mut worker = Worker {
            run_id: "root".into(),
            root_run_id: "root".into(),
            chat_id: 7,
            parent_run_id: None,
            depth: 0,
            agent_id: None,
            name: "Main".into(),
            bot_id: None,
            provider_id: None,
            model_id: None,
            status: RunLifecycleState::Completed,
            phase: kanto_contracts::runs::RunPhase::Terminal,
            created_at: None,
            started_at: None,
            ended_at: None,
            assignment: "hello".into(),
            assignment_truncated: false,
            error: None,
        };
        assert!(!delegated(&worker));
        worker.parent_run_id = Some("root".into());
        assert!(delegated(&worker));
        assert_eq!(
            describe(AgentEvent::Done),
            None,
            "reader EOF is not execution completion"
        );
        assert_eq!(
            describe(AgentEvent::AssistantDelta {
                text: "full answer".into()
            }),
            None
        );
        assert_eq!(
            describe(AgentEvent::ThinkingDelta {
                text: "full reasoning".into()
            }),
            None
        );
        assert_eq!(
            describe(AgentEvent::ToolResult {
                call_id: "call".into(),
                name: "command".into(),
                target: None,
                presentation_json: None,
                output: "exit 1".into(),
                ok: true,
                outcome: Some(kanto_contracts::runs::ToolOutcome::CommandExitNonzero),
                duration_ms: None,
            }),
            Some("Tool command: command exited nonzero".into())
        );
    }
    #[test]
    fn typed_tool_outcomes_override_the_legacy_success_flag() {
        use kanto_contracts::runs::ToolOutcome;
        for (outcome, ok, label) in [
            (Some(ToolOutcome::Unknown), false, "outcome unknown"),
            (Some(ToolOutcome::Unknown), true, "outcome unknown"),
            (Some(ToolOutcome::Success), false, "reported success"),
            (None, false, "reported failure"),
        ] {
            assert_eq!(
                describe(AgentEvent::ToolResult {
                    call_id: "call".into(),
                    name: "command".into(),
                    target: None,
                    presentation_json: None,
                    output: String::new(),
                    ok,
                    outcome,
                    duration_ms: None,
                }),
                Some(format!("Tool command: {label}"))
            );
        }
    }
    #[test]
    fn activity_is_bounded_and_reconnect_rejects_duplicate_sequences() {
        let mut activity = Activity::default();
        for sequence in 1..=140 {
            activity
                .accept(SequencedAgentEvent {
                    sequence,
                    event: AgentEvent::TurnCompleted {
                        turn: sequence as usize,
                    },
                })
                .unwrap();
        }
        assert_eq!(activity.rows.len(), 128);
        assert_eq!(activity.omitted, 12);
        assert_eq!(activity.rows.front().unwrap().0, 13);
        assert_eq!(activity.cursor, 140);
        assert_eq!(
            activity.accept(SequencedAgentEvent {
                sequence: 140,
                event: AgentEvent::Done
            }),
            Err(ClientError::InvalidResponse)
        );
        activity
            .accept(SequencedAgentEvent {
                sequence: 141,
                event: AgentEvent::Done,
            })
            .unwrap();
        assert_eq!(activity.cursor, 141);
        assert_eq!(activity.rows.len(), 128);
        assert_eq!(status(RunLifecycleState::Interrupted), "Interrupted");
    }
    #[test]
    fn subagent_navigation_keeps_text_ime_attachments_and_uploads() {
        let mut app = AppState::default();
        assert!(!navigation_blocked(&app));
        app.chat.input = "unsent".into();
        assert!(navigation_blocked(&app));
        app.chat.input.clear();
        app.chat.draft_activity.composition(true);
        assert!(navigation_blocked(&app));
        app.chat.draft_activity.composition(false);
        app.chat.attachment_uploads = 1;
        assert!(navigation_blocked(&app));
    }
}

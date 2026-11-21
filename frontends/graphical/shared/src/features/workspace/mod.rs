//! Retained chat-local development workspace. The shell composes it once around
//! both transcript and composer; closing a view never stops backend execution.
mod authority;
pub(crate) mod dashboard;
mod desktop;
pub(crate) use authority::use_verified_source;
pub(crate) use desktop::opens_new_tab;
mod geometry;
#[cfg(all(
    test,
    target_os = "linux",
    not(target_arch = "wasm32"),
    not(feature = "device-store"),
    any(feature = "server", not(feature = "desktop-client"))
))]
pub(crate) mod paired_fixtures;
#[cfg(all(
    test,
    target_os = "linux",
    not(target_arch = "wasm32"),
    not(feature = "device-store"),
    any(feature = "server", not(feature = "desktop-client"))
))]
mod paired_tests;
mod phone;
pub(crate) use phone::{
    shown_url, Web as PhoneWeb, WebAction as PhoneWebAction, WebMenu as PhoneWebMenu,
};
mod preferences;
#[cfg(test)]
mod retention_tests;
mod state;
mod subagents;
#[cfg(test)]
mod tests;
pub(crate) mod timeline;
mod web_tabs;
#[cfg(test)]
use crate::features::projects::editor::EditorScope;
use crate::features::{
    projects::editor::EditorStore,
    terminal::{terminal_scope, TerminalScope, TerminalStore},
};
use crate::{
    models::AppState,
    primitives::controls::{Button, Div, Section as Region},
};
use dioxus::prelude::*;
use kanto_client::connection::RuntimeConnection;
pub(crate) use state::{Scope, State, Tool};

pub(crate) fn sync_browser(
    app: &mut AppState,
    scope: &Scope,
    view: &kanto_contracts::browser::BrowserSessionView,
) -> Option<kanto_contracts::browser::BrowserCommand> {
    let entry = app.workspace.get_mut(scope)?;
    let before = entry.clone();
    entry.sync_browser(view);
    let command = entry.browser_command(view);
    if *entry != before {
        app.workspace.changed(scope);
    }
    command
}

pub(crate) fn browser_missing(app: &mut AppState, scope: &Scope, profile: &str) {
    let Some(entry) = app.workspace.get_mut(scope) else {
        return;
    };
    entry.browser_missing(profile);
    app.workspace.changed(scope);
}

pub(crate) fn browser_created(
    app: &mut AppState,
    scope: &Scope,
    page: u64,
    view: &kanto_contracts::browser::BrowserSessionView,
) {
    if let Some(entry) = app.workspace.get_mut(scope) {
        entry.browser_created(page, view);
        app.workspace.changed(scope);
    }
}

pub(crate) fn browser_closed(app: &mut AppState, scope: &Scope, profile: &str, id: u32) {
    if let Some(entry) = app.workspace.get_mut(scope) {
        entry
            .browser_closed
            .retain(|binding| binding.profile != profile || binding.tab != id);
    }
}
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

/// Signal ownership is above routing, Settings and adaptive chrome. Never copy
/// terminal sessions into preferences.
#[derive(Clone)]
struct Stores {
    editor: Signal<EditorStore>,
    terminal: Signal<TerminalStore>,
    epoch: Memo<u64>,
    next_epoch: Rc<Cell<u64>>,
}
pub(crate) fn capture_terminals() -> Option<Signal<TerminalStore>> {
    try_consume_context::<Stores>().map(|stores| stores.terminal)
}

/// Capture once in the root UI before entering asynchronous/native callbacks.
/// Missing/unreadable stores fail closed; no render-context fallback grants a
/// destructive transition and no effect-maintained optimistic bool is used.
#[derive(Clone, Copy)]
pub(crate) struct Retirement {
    app: Signal<AppState>,
    editor: Signal<EditorStore>,
    terminal: Signal<TerminalStore>,
    access: crate::features::conversations::composer::access::Store,
    memory: crate::features::memory_settings::MemoryEditor,
    media: crate::features::media_interaction::ForegroundMedia,
    workflows: crate::features::workflows::WorkflowsStore,
}
impl Retirement {
    pub(crate) fn blocked(self) -> bool {
        self.blocker().is_some()
    }
    /// What still holds this session open, in a few words for the user.
    pub(crate) fn blocker(self) -> Option<&'static str> {
        let Ok(app) = self.app.try_read() else {
            return Some("The app is busy. Try again.");
        };
        if let Some(reason) = crate::features::machines::switch_blocker(&app) {
            return Some(reason);
        }
        drop(app);
        if !self.editor.try_read().is_ok_and(|s| !s.blocks_retirement()) {
            return Some("Save or close your open files first.");
        }
        if !self
            .terminal
            .try_read()
            .is_ok_and(|s| !s.blocks_retirement())
        {
            return Some("Stop the running terminals first.");
        }
        if self.access.blocks_retirement() {
            return Some("A chat access change is still pending.");
        }
        if self.memory.blocks_retirement() {
            return Some("Save or discard your memory edits first.");
        }
        if crate::features::media_interaction::blocks_retirement(self.media) {
            return Some("Stop recording or dictation first.");
        }
        if self.workflows.blocks_retirement() {
            return Some("Save or discard your workflow edits first.");
        }
        None
    }
}
pub(crate) fn capture_retirement(app: Option<Signal<AppState>>) -> Option<Retirement> {
    let stores = try_consume_context::<Stores>()?;
    Some(Retirement {
        app: app?,
        editor: stores.editor,
        terminal: stores.terminal,
        access: try_consume_context::<crate::features::conversations::composer::access::Store>()?,
        memory: try_consume_context::<crate::features::memory_settings::MemoryEditor>()?,
        media: try_consume_context::<crate::features::media_interaction::ForegroundMedia>()?,
        workflows: try_consume_context::<crate::features::workflows::WorkflowsStore>()?,
    })
}
pub(crate) fn retirement_blocked(guard: Option<Retirement>) -> bool {
    guard.is_none_or(Retirement::blocked)
}

/// The retained editor models, shared by Editor tabs and the dock's Editor tool.
pub(crate) fn editor_store() -> Option<Signal<EditorStore>> {
    try_consume_context::<Stores>().map(|stores| stores.editor)
}

/// The retained terminal sessions, shared by Terminal tabs and the editor's bottom panel.
pub(crate) fn terminal_store() -> Option<Signal<TerminalStore>> {
    try_consume_context::<Stores>().map(|stores| stores.terminal)
}

/// A project is selected, registered and settled, so its tools can run.
pub(crate) fn project_ready(app: &AppState) -> bool {
    let registered = app
        .projects
        .selected_id
        .as_ref()
        .is_some_and(|id| app.projects.registered.iter().any(|p| &p.id == id));
    registered && !app.chat.loading_chat && app.projects.pending.is_none()
}

pub(crate) fn provide(app: Signal<AppState>) {
    // The existing ApplicationRoot calls this once before physical registration.
    // Settings consumes this SAME graph; retention is custody, not authority.
    use_context_provider(crate::features::memory_settings::MemoryEditor::new);
    // Inherits the application root's owner; isolated workspace compositions
    // install the same owner instead of omitting media from retirement checks.
    crate::features::media_interaction::provide();
    let workflows = crate::features::workflows::use_workflows_state(app);
    use_context_provider(|| workflows);
    let editor = use_signal(EditorStore::default);
    let terminal = use_signal(TerminalStore::default);
    let identity = use_memo(move || state::Stamp::capture(&app.read()));
    let counter = use_hook(|| Rc::new(Cell::new(0_u64)));
    let next_epoch = counter.clone();
    let epoch = use_memo(move || {
        let _ = identity();
        counter.set(
            counter
                .get()
                .checked_add(1)
                .expect("workspace request epoch exhausted"),
        );
        counter.get()
    });
    use_context_provider(|| Stores {
        editor,
        terminal,
        epoch,
        next_epoch,
    });
    preferences::provide(app);
}

/// Exactly one root-layer host for the editor's discard confirmation, outside
/// the Frame and mobile transform so the dialog stays out of the transcript.
#[component]
pub(crate) fn OperationHost(app: Signal<AppState>, suspended: bool, phone: bool) -> Element {
    let stores = use_context::<Stores>();
    rsx! { Div { class: "kanto-workspace-operation-root", "data-workspace-operation-host": "true",
        crate::features::projects::editor::DiscardHost { app, store: stores.editor, suspended, phone }
    } }
}

#[derive(Clone, Copy)]
struct Composition(Signal<bool>);

#[derive(Clone)]
struct Resize {
    pointer: i32,
    pane: u64,
    x: f64,
    width: f64,
    original: Option<f64>,
    scale: f64,
    scope: Scope,
    stamp: state::Stamp,
}

pub(crate) fn is_open(app: &AppState) -> bool {
    Scope::capture(app)
        .and_then(|scope| app.workspace.get(&scope))
        .is_some_and(|entry| entry.open)
}
/// Reconcile only the captured origin. An actual backend assignment plus exact
/// recorded admission is required; Auto and today's selected project are not evidence.
pub(crate) fn accepted_origin(
    app: &mut AppState,
    old: &Scope,
    binding: &crate::features::session::OwnerIdentity,
    ticket: &crate::features::draft::Edit,
    started: &kanto_contracts::runs::StartedAgentRun,
    project: &kanto_contracts::projects::ProjectSelection,
) -> bool {
    let Some(owner) = old.owner else {
        return false;
    };
    if !binding.is_valid() {
        return false;
    }
    if (crate::features::chat_sessions::active_owner(app) == Some(owner)
        && app.auth.owner_identity().as_ref() != Some(binding))
        || old.runtime_id != binding.runtime_id
        || old.principal_id != binding.principal_id
        || !crate::features::chat_sessions::state::matches_admission(
            app,
            owner,
            ticket,
            binding,
            old.chat_id,
            started,
        )
    {
        return false;
    }
    let directory = project.directory.as_ref().map(|d| d.id.clone());
    // A chat can be saved without a project. Preserve its pane in that case too,
    // but never move an explicitly pinned project to a different scope.
    if old
        .project_directory_id
        .as_ref()
        .is_some_and(|old| Some(old) != directory.as_ref())
    {
        return false;
    }
    let new = Scope {
        chat_id: started.chat_id,
        project_directory_id: directory,
        ..old.clone()
    };
    // The send acknowledgement may already have saved the chat before this
    // project snapshot arrived. Retarget that same pane, not a new one.
    let saved = Scope {
        chat_id: started.chat_id,
        ..old.clone()
    };
    let origin = if app.workspace.get(old).is_some() {
        old
    } else {
        &saved
    };
    app.workspace.accepted(origin, new)
}

pub(crate) fn toggle(mut app: Signal<AppState>) {
    let snapshot = app.peek();
    if state::blocked(&snapshot) {
        return;
    }
    let Some(scope) = Scope::capture(&snapshot) else {
        return;
    };
    drop(snapshot);
    app.write().workspace.toggle(scope);
}
pub(crate) fn next_subagent(mut app: Signal<AppState>) {
    let source = crate::features::run_view::capture(app);
    let snapshot = app.peek();
    if state::blocked(&snapshot) {
        return;
    }
    let Some(scope) = Scope::capture(&snapshot).filter(|scope| scope.chat_id > 0) else {
        return;
    };
    drop(snapshot);
    spawn(async move {
        let result = async {
            source.revalidate().await?;
            let tree = source.endpoint()?.workers(scope.chat_id).await?;
            source.revalidate().await?;
            Ok::<_, kanto_client::connection::ClientError>(tree)
        }
        .await;
        if !source.current() || !scope.current(&app.peek()) || state::blocked(&app.peek()) {
            return;
        }
        match result {
            Ok(tree) => {
                let workers: Vec<_> = tree
                    .workers
                    .into_iter()
                    .filter(|worker| worker.parent_run_id.is_some())
                    .collect();
                if workers.is_empty() {
                    return;
                }
                let current = app
                    .peek()
                    .workspace
                    .get(&scope)
                    .and_then(|entry| entry.worker.as_ref())
                    .map(|worker| worker.run_id.clone());
                let next = current
                    .and_then(|run| workers.iter().position(|worker| worker.run_id == run))
                    .map_or(0, |index| (index + 1) % workers.len());
                if app.write().workspace.add(&scope, Tool::Subagents).is_some() {
                    let pane = app
                        .peek()
                        .workspace
                        .get(&scope)
                        .map(|entry| entry.id)
                        .unwrap();
                    app.write().workspace.get_mut(&scope).unwrap().worker =
                        Some(workers[next].clone());
                    crate::primitives::focus::request(&format!(
                        "workspace-{pane}-worker-{}",
                        workers[next].run_id
                    ));
                }
            }
            Err(error) => {
                app.write().ui.shortcut_status = Some(format!("Subagents unavailable: {error}"))
            }
        }
    });
}

/// Opens the Subagents panel on an agent a transcript row started: its run
/// when the call returned one, otherwise the one worker with that agent and
/// task. Without a single match the panel shows its list.
pub(crate) fn open_subagent(
    mut app: Signal<AppState>,
    run: Option<String>,
    agent: String,
    task: String,
) {
    let source = crate::features::run_view::capture(app);
    let snapshot = app.peek();
    if state::blocked(&snapshot) {
        return;
    }
    let Some(scope) = Scope::capture(&snapshot).filter(|scope| scope.chat_id > 0) else {
        return;
    };
    let open = snapshot
        .workspace
        .get(&scope)
        .is_some_and(|entry| entry.open);
    drop(snapshot);
    if !open {
        app.write().workspace.toggle(scope.clone());
    }
    if app.write().workspace.add(&scope, Tool::Subagents).is_none() {
        return;
    }
    spawn(async move {
        let result = async {
            source.revalidate().await?;
            let tree = source.endpoint()?.workers(scope.chat_id).await?;
            source.revalidate().await?;
            Ok::<_, kanto_client::connection::ClientError>(tree)
        }
        .await;
        if !source.current() || !scope.current(&app.peek()) || state::blocked(&app.peek()) {
            return;
        }
        let Ok(tree) = result else {
            return;
        };
        let matches: Vec<_> = tree
            .workers
            .into_iter()
            .filter(|worker| worker.parent_run_id.is_some())
            .filter(|worker| match &run {
                Some(run) => worker.run_id == *run,
                None => {
                    worker.agent_id.as_deref() == Some(agent.as_str())
                        && (worker.assignment == task
                            || (worker.assignment_truncated
                                && task.starts_with(&worker.assignment)))
                }
            })
            .collect();
        let [worker] = matches.as_slice() else {
            return;
        };
        let Some(pane) = app.peek().workspace.get(&scope).map(|entry| entry.id) else {
            return;
        };
        if let Some(entry) = app.write().workspace.get_mut(&scope) {
            entry.worker = Some(worker.clone());
        }
        crate::primitives::focus::request(&format!("workspace-{pane}-worker-{}", worker.run_id));
    });
}

pub(crate) fn main_chat(mut app: Signal<AppState>) {
    let scope = Scope::capture(&app.peek());
    if let Some(scope) = scope {
        if let Some(entry) = app.write().workspace.get_mut(&scope) {
            entry.worker = None;
        }
    }
    crate::features::projects::editor::show_chat(app);
    crate::primitives::focus::request("Message Kanto Bot");
}

fn select_worker(
    mut app: Signal<AppState>,
    scope: &Scope,
    worker: Option<kanto_contracts::runs::workers::Worker>,
) {
    if !scope.current(&app.peek()) || state::blocked(&app.peek()) {
        return;
    }
    if let Some(entry) = app.write().workspace.get_mut(scope) {
        entry.worker = worker;
    }
}

pub(crate) fn focus_address(mut app: Signal<AppState>) {
    let state = app.peek();
    if state::blocked(&state) {
        return;
    }
    let Some(scope) = Scope::capture(&state) else {
        return;
    };
    drop(state);
    let browser = app.peek().workspace.get(&scope).and_then(|entry| {
        entry
            .tabs
            .iter()
            .find(|tab| tab.tool == Some(Tool::Browser))
            .map(|tab| tab.id)
    });
    if let Some(tab) = browser {
        app.write().workspace.select(&scope, tab);
    } else {
        app.write().workspace.add(&scope, Tool::Browser);
    }
    crate::primitives::focus::request("Search or enter address");
}

/// Shell shortcuts act on the focused panel using the same guards as its strip.
pub(crate) fn new_tab(mut app: Signal<AppState>) {
    let state = app.peek();
    if state::blocked(&state) {
        return;
    }
    let Some(scope) = Scope::capture(&state) else {
        return;
    };
    drop(state);
    app.write().workspace.launcher(&scope);
    focus_active_tab(app, &scope);
}
pub(crate) fn move_tab(mut app: Signal<AppState>, previous: bool) {
    let state = app.peek();
    if state::blocked(&state) {
        return;
    }
    let Some(scope) = Scope::capture(&state) else {
        return;
    };
    let Some(entry) = state.workspace.get(&scope).filter(|entry| entry.open) else {
        return;
    };
    let Some(index) = entry.tabs.iter().position(|tab| tab.id == entry.active) else {
        return;
    };
    let next = if previous {
        (index + entry.tabs.len() - 1) % entry.tabs.len()
    } else {
        (index + 1) % entry.tabs.len()
    };
    let tab = entry.tabs[next].id;
    drop(state);
    app.write().workspace.select(&scope, tab);
    focus_active_tab(app, &scope);
}
pub(crate) fn close_active_tab(app: Signal<AppState>) {
    let state = app.peek();
    if state::blocked(&state) {
        return;
    }
    let Some(scope) = Scope::capture(&state) else {
        return;
    };
    let Some(entry) = state.workspace.get(&scope).filter(|entry| entry.open) else {
        return;
    };
    let (pane, tab) = (entry.id, entry.active);
    let Some(stores) = try_consume_context::<Stores>() else {
        return;
    };
    let context = Contexts::capture(&state, *stores.epoch.peek());
    drop(state);
    close_tab(app, &stores, &context, &scope, pane, tab);
}
fn focus_active_tab(app: Signal<AppState>, scope: &Scope) {
    if let Some(entry) = app.peek().workspace.get(scope) {
        crate::primitives::focus::request(&tab_id(entry.id, entry.active));
    }
}

fn trigger_id(id: u64) -> String {
    format!("kanto-workspace-trigger-{id}")
}
fn pane_id(id: u64) -> String {
    format!("kanto-workspace-pane-{id}")
}
fn divider_id(id: u64) -> String {
    format!("kanto-workspace-divider-{id}")
}
fn close(mut app: Signal<AppState>, scope: &Scope) -> bool {
    let snapshot = app.peek();
    if !scope.current(&snapshot) || state::blocked(&snapshot) {
        return false;
    }
    let Some(id) = snapshot.workspace.get(scope).map(|entry| entry.id) else {
        return false;
    };
    drop(snapshot);
    app.write().workspace.close(scope);
    // The existing focus owner checks retained-branch inertness and invalidates
    // pending callbacks on composition/navigation; no DOM query or app script.
    crate::primitives::focus::current().request(&trigger_id(id));
    true
}

#[component]
pub(crate) fn Toggle(
    app: Signal<AppState>,
    #[props(default)] side_panel: bool,
    #[props(default)] phone: bool,
    #[props(default)] on_toggle: Option<EventHandler<()>>,
) -> Element {
    let snapshot = app.read();
    let scope = Scope::capture(&snapshot);
    let open = is_open(&snapshot);
    let id = scope
        .as_ref()
        .map(|scope| snapshot.workspace.id(scope))
        .unwrap_or(0);
    let disabled = scope.is_none() || state::blocked(&snapshot);
    rsx! {
        Button {
            id: trigger_id(id), r#type: "button", class: "kanto-workspace-toggle",
            aria_label: if phone { if open { "Close tools" } else { "Open tools" } } else { match (side_panel, open) { (true, true) => "Close workspace sidebar", (true, false) => "Open workspace sidebar", (false, true) => "Close workspace", (false, false) => "Open workspace" } },
            title: if phone { "Tools" } else { match (side_panel, open) { (true, true) => "Close workspace sidebar", (true, false) => "Open workspace sidebar", (false, true) => "Close workspace", (false, false) => "Open workspace" } },
            aria_expanded: open.to_string(), aria_controls: pane_id(id), disabled,
            onclick: move |_| {
                if let Some(action) = on_toggle { action.call(()); } else { toggle(app); }
            },
            if side_panel {
                // Lucide `panel-right`, drawn by the wide layout's icon rules.
                svg { style: crate::components::shared::icons::OUTLINE_ICON_STYLE, width: "14", height: "14", view_box: "0 0 24 24",
                    rect { x: "3", y: "3", width: "18", height: "18", rx: "2" }
                    path { d: "M15 3v18" }
                }
            } else {
                svg { style: crate::components::shared::icons::OUTLINE_ICON_STYLE,
                    width: "18", height: "18", fill: "none", stroke: "currentColor", stroke_width: "1.8", view_box: "0 0 24 24",
                    rect { x: "3", y: "4", width: "18", height: "16", rx: "2" }
                    path { d: "M15 4v16" }
                }
            }
        }
    }
}

/// Mount below global app tabs, never in their strip. `children` includes the
/// chat header, transcript AND composer. No open/close branch replaces it.
#[component]
pub(crate) fn Frame(
    mut app: Signal<AppState>,
    on_load_chat: EventHandler<usize>,
    #[props(default)] phone: bool,
    #[props(default)] suspended: bool,
    /// The wide layout's side panel button: the panel's top-right corner while
    /// closed, the end of the pane header while open.
    #[props(default)]
    corner: bool,
    children: Element,
) -> Element {
    let mut total = use_signal(|| 0.0_f64);
    let mut drag = use_signal(|| None::<Resize>);
    let mut composing = use_signal(|| false);
    let preference_status = try_consume_context::<preferences::Status>();
    let identity = use_memo(move || state::Stamp::capture(&app.read()));
    let appearance = try_consume_context::<crate::features::appearance::Appearance>();
    let reduced = appearance.is_some_and(|a| a.value().reduce_motion(*a.system.read()));
    let scale = appearance.map(|a| (a.scale)()).unwrap_or(1.0);
    let snapshot = app.read();
    let scope = Scope::capture(&snapshot);
    let entry = scope
        .as_ref()
        .and_then(|scope| snapshot.workspace.get(scope));
    let open = entry.is_some_and(|entry| entry.open);
    let narrow = phone || (total() > 0.0 && total() < geometry::SPLIT_MIN);
    let width = geometry::preferred(entry.and_then(|entry| entry.width), total());
    let id = entry.map(|entry| entry.id).unwrap_or(0);
    let entries = snapshot.workspace.entries.clone();
    let blocked = state::blocked(&snapshot) || suspended;
    drop(snapshot);
    use_effect(use_reactive!(|open, narrow, blocked, scale, suspended| {
        let _ = identity();
        if suspended {
            composing.set(false);
        }
        if !open
            || narrow
            || blocked
            || composing()
            || drag
                .peek()
                .as_ref()
                .is_some_and(|resize| !resize.stamp.current(&app.peek()) || resize.scale != scale)
        {
            cancel_resize(app, drag);
        }
    }));
    // A root dialog can open without mutating AppState (model forms). Watch
    // only while a divider owns a pointer; don't leave its hit layer above a new
    // focus/IME/Settings owner until the next pointer movement.
    let _interruptions = use_resource(use_reactive!(|open, narrow, blocked, scale| {
        let resizing = drag().is_some();
        async move {
            if !resizing {
                return;
            }
            loop {
                futures_timer::Delay::new(std::time::Duration::from_millis(32)).await;
                let Some(resize) = drag.try_peek().ok().and_then(|r| r.clone()) else {
                    return;
                };
                if !open
                    || narrow
                    || blocked
                    || composing()
                    || crate::primitives::focus::modal_open()
                    || !resize.stamp.current(&app.peek())
                    || resize.scale != scale
                {
                    cancel_resize(app, drag);
                    return;
                }
            }
        }
    }));
    crate::features::back::use_back_handler(move || {
        let snapshot = app.peek();
        let scope = Scope::capture(&snapshot);
        let open = is_open(&snapshot);
        drop(snapshot);
        !suspended && !composing() && open && scope.as_ref().is_some_and(|scope| close(app, scope))
    });
    let start_scope = scope.clone();
    let root_style = format!("--workspace-pane-width:{width}px;");
    rsx! {
        // Static component-owned stylesheet is present in SSR and hydration.
        style { dangerous_inner_html: concat!(include_str!("workspace.css"), include_str!("desktop.css")) }
        Div {
            class: "kanto-chat-workbench", style: root_style,
            "data-open": open.to_string(), "data-narrow": narrow.to_string(),
            "data-phone": phone.to_string(), "data-reduced": reduced.to_string(),
            "data-resizing": drag().is_some().to_string(),
            oncompositionstart: move |_| { composing.set(true); cancel_resize(app, drag); },
            oncompositionend: move |_| composing.set(false),
            onresize: move |event: ResizeEvent| {
                if let Ok(size) = event.data().get_border_box_size() {
                    if size.width.is_finite() && (size.width - *total.peek()).abs() > 0.5 { total.set(size.width); }
                }
            },
            onpointermove: move |event: PointerEvent| {
                let Some(resize) = drag.peek().clone() else { return; };
                if resize.pointer != event.pointer_id() { return; }
                if !open || narrow || blocked || composing() || crate::primitives::focus::modal_open() || !resize.stamp.current(&app.peek()) || resize.scale != scale { cancel_resize(app, drag); return; }
                event.prevent_default(); event.stop_propagation();
                let next = geometry::clamp(resize.width + (resize.x - event.client_coordinates().x) / scale, total());
                if let Some(entry) = app.write().workspace.get_mut(&resize.scope) { entry.width = Some(next); }
            },
            onpointerup: move |event: PointerEvent| {
                if drag.peek().as_ref().is_some_and(|resize| resize.pointer == event.pointer_id()) {
                    if let Some(resize) = drag.take() {
                        if resize.stamp.current(&app.peek()) && !blocked && !composing() && !crate::primitives::focus::modal_open() {
                            let width = app.peek().workspace.get(&resize.scope).and_then(|entry| entry.width);
                            app.write().workspace.commit_width(&resize.scope, width);
                        } else { restore_resize(app, &resize); }
                    }
                }
            },
            onpointercancel: move |_| cancel_resize(app, drag),
            Div { class: "kanto-workbench-conversation",
                inert: if open && narrow { Some("") } else { None },
                aria_hidden: (open && narrow).to_string(),
                {children}
                if corner && !open { Div { class: "kanto-workbench-corner", Toggle { app, side_panel: true } } }
            }
            Div {
                id: divider_id(id), class: "kanto-workbench-separator", role: "separator",
                aria_hidden: (!open || narrow).to_string(),
                aria_label: "Resize chat workspace", aria_orientation: "vertical", aria_controls: pane_id(id),
                aria_valuemin: geometry::bounds(total()).0.to_string(),
                aria_valuemax: geometry::bounds(total()).1.to_string(), aria_valuenow: width.round().to_string(),
                aria_valuetext: format!("{} pixels for workspace", width.round()),
                tabindex: if open && !narrow { "0" } else { "-1" },
                inert: if !open || narrow { Some("") } else { None },
                onpointerdown: move |event: PointerEvent| {
                    if !open || narrow || blocked || composing() || crate::primitives::focus::modal_open() || !event.is_primary()
                        || event.trigger_button() != Some(dioxus::html::input_data::MouseButton::Primary) { return; }
                    let Some(scope) = start_scope.clone() else { return; };
                    if !scope.current(&app.peek()) { return; }
                    event.prevent_default(); event.stop_propagation();
                    crate::primitives::focus::current().request(&divider_id(id));
                    let original = app.peek().workspace.get(&scope).and_then(|entry| entry.width);
                    drag.set(Some(Resize { pointer: event.pointer_id(), pane: id, x: event.client_coordinates().x,
                        width, original, scale, scope, stamp: state::Stamp::capture(&app.peek()) }));
                },
                onkeydown: move |event: KeyboardEvent| {
                    if event.is_composing() || composing() || blocked || !open || narrow
                        || event.modifiers().intersects(Modifiers::CONTROL | Modifiers::META | Modifiers::ALT) { return; }
                    let Some(scope) = Scope::capture(&app.peek()) else { return; };
                    if event.key() == Key::Escape {
                        event.prevent_default(); event.stop_propagation();
                        if drag.peek().is_some() { cancel_resize(app, drag); }
                        else { close(app, &scope); }
                    } else if let Some(next) = geometry::key(&event.key(), width, total(), event.modifiers().contains(Modifiers::SHIFT)) {
                        event.prevent_default(); event.stop_propagation();
                        app.write().workspace.commit_width(&scope, Some(next));
                    }
                },
            }
            Div { class: "kanto-workbench-panes", inert: if open { None } else { Some("") }, aria_hidden: (!open).to_string(),
                for entry in entries {
                    Pane { key: "{entry.id}", app, entry: entry.clone(),
                        active: open && scope.as_ref() == Some(&entry.scope) && !blocked,
                        visible: scope.as_ref() == Some(&entry.scope), narrow, phone, on_load_chat,
                        toggle: corner && open && scope.as_ref() == Some(&entry.scope),
                        preference_error: preference_status.and_then(|status| status.0.read().clone()) }
                }
            }
            if drag().is_some() {
                // A window-sized owned hit layer keeps the drag across the
                // divider without application JS/pointer-capture shims.
                Div { class: "kanto-workbench-resize-capture", aria_hidden: "true",
                    onpointerleave: move |_| cancel_resize(app, drag),
                }
            }
        }
    }
}

fn restore_resize(mut app: Signal<AppState>, resize: &Resize) {
    // Restore the original entry only; cancellation after A→B must never set B's
    // width. Numeric pane identity survives admission; request stamps do not.
    if let Some(entry) = app
        .write()
        .workspace
        .entries
        .iter_mut()
        .find(|entry| entry.id == resize.pane)
    {
        entry.width = resize.original;
    }
}
fn cancel_resize(app: Signal<AppState>, mut drag: Signal<Option<Resize>>) {
    if drag.peek().is_none() {
        return;
    }
    if let Some(resize) = drag.take() {
        restore_resize(app, &resize);
    }
}

#[derive(Clone, Default, PartialEq)]
struct Contexts {
    /// A project is selected and settled; the launcher's Editor button needs it.
    project: bool,
    terminal: Option<TerminalScope>,
}
impl Contexts {
    fn capture(app: &AppState, epoch: u64) -> Self {
        Self {
            project: project_ready(app),
            terminal: terminal_scope(app, 0).map(|scope| TerminalScope { epoch, ..scope }),
        }
    }
    /// The one plain reason the launcher's project tools are off, if any.
    fn launch_note(&self, tool: Tool) -> Option<&'static str> {
        match tool {
            Tool::Terminal | Tool::Editor if !self.project => Some("Open a project"),
            Tool::Terminal if self.terminal.is_none() => Some("Start this chat"),
            _ => None,
        }
    }
    fn available(&self, tool: Tool) -> bool {
        match tool {
            Tool::Terminal => self.terminal.is_some(),
            Tool::Editor => self.project,
            Tool::Subagents | Tool::Browser | Tool::Workflows | Tool::Media => true,
        }
    }
    /// Each Terminal tab has its own shell.
    fn terminal(&self, tab: u64) -> Option<TerminalScope> {
        let scope = self.terminal.clone()?;
        Some(TerminalScope { tab, ..scope })
    }
}

/// The phone Editor is its own screen; it keeps the tools panel's bottom bar.
#[component]
pub(crate) fn PhoneEditorBar(app: Signal<AppState>) -> Element {
    let state = app.read();
    let entry = Scope::capture(&state)
        .and_then(|scope| state.workspace.get(&scope))
        .cloned();
    let context = Contexts::capture(&state, 0);
    drop(state);
    rsx! { if let Some(entry) = entry { phone::Bar { app, entry, active: true, context, busy: Vec::new(), composing: false, editor: true } } }
}

fn tab_id(pane: u64, tab: u64) -> String {
    format!("workspace-{pane}-{tab}-tab")
}
fn panel_id(pane: u64, tab: u64) -> String {
    format!("workspace-{pane}-{tab}-panel")
}
/// Close a tab, drop its stopped terminal or its editor view and focus the
/// tab shown instead. A running shell keeps its tab: nothing else could stop it.
fn close_tab(
    mut app: Signal<AppState>,
    stores: &Stores,
    context: &Contexts,
    scope: &Scope,
    pane: u64,
    tab: u64,
) {
    let mut terminal = stores.terminal;
    let shell = context.terminal(tab);
    if shell
        .as_ref()
        .is_some_and(|shell| terminal.peek().busy(shell))
    {
        return;
    }
    let Some(removed) = app.write().workspace.close_tab(scope, tab) else {
        return;
    };
    if let (Some(Tool::Terminal), Some(shell)) = (removed.tool, shell) {
        terminal.write().forget(&shell);
    }
    let next = app.peek().workspace.get(scope).map(|entry| entry.active);
    if let Some(next) = next {
        crate::primitives::focus::current().request(&tab_id(pane, next));
    }
}

#[component]
fn Pane(
    app: Signal<AppState>,
    entry: state::Entry,
    active: bool,
    visible: bool,
    narrow: bool,
    phone: bool,
    on_load_chat: EventHandler<usize>,
    preference_error: Option<String>,
    /// Ends the header with the side panel button (see `Frame::corner`).
    #[props(default)]
    toggle: bool,
) -> Element {
    let stores = use_context::<Stores>();
    let pane = entry.id;
    // The Terminal tab on screen is the selected one, when the dock shows a terminal.
    let shown = (entry.tool() == Some(Tool::Terminal)).then_some(entry.active);
    let source_epoch = stores.epoch;
    let counter = stores.next_epoch.clone();
    // A Settings or slot A→B→A interruption, or another terminal tab, changes
    // the terminal request epoch even if all target labels return. Old drivers
    // cannot publish new input ACKs.
    let terminal_epoch = use_memo(use_reactive!(|active, visible, shown| {
        let _ = source_epoch();
        let _ = (active, visible, shown);
        counter.set(
            counter
                .get()
                .checked_add(1)
                .expect("workspace request epoch exhausted"),
        );
        counter.get()
    }));
    let retained = use_hook(|| Rc::new(RefCell::new(Contexts::default())));
    let current = visible && entry.scope.current(&app.read());
    let fresh = if current {
        Contexts::capture(&app.read(), terminal_epoch())
    } else {
        Contexts::default()
    };
    if current {
        let mut retained = retained.borrow_mut();
        if fresh.terminal.is_some() {
            retained.terminal = fresh.terminal.clone();
        }
    }
    // A temporary reload/pending selection must not replace native input nodes
    // with an unavailable branch. Keep the previous context mounted, but only
    // fresh captured availability may activate its operations/readers.
    let context = retained.borrow().clone();
    // The terminal store changes on every poll; re-render only when a tab's
    // shell starts or stops.
    let terminal_tabs: Vec<u64> = entry
        .tabs
        .iter()
        .filter(|tab| tab.tool == Some(Tool::Terminal))
        .map(|tab| tab.id)
        .collect();
    let shells = context.terminal.clone();
    let terminals = stores.terminal;
    let busy = use_memo(use_reactive!(|shells, terminal_tabs| {
        let store = terminals.read();
        terminal_tabs
            .into_iter()
            .filter(|tab| {
                shells.as_ref().is_some_and(|shell| {
                    store.busy(&TerminalScope {
                        tab: *tab,
                        ..shell.clone()
                    })
                })
            })
            .collect::<Vec<u64>>()
    }));
    let mut composing = use_signal(|| false);
    let mut terminal_controls = use_signal(|| false);
    let mut worker_tabs = use_signal(Vec::<kanto_contracts::runs::workers::Worker>::new);
    let mut new_menu = use_signal(|| false);
    let selected_worker = entry.worker.as_ref().map(|worker| worker.run_id.clone());
    let requested_worker = entry.worker.clone();
    use_effect(use_reactive!(|requested_worker| {
        if let Some(worker) = requested_worker {
            if !worker_tabs
                .peek()
                .iter()
                .any(|tab| tab.run_id == worker.run_id)
            {
                worker_tabs.write().push(worker);
            }
        }
    }));
    use_context_provider(|| Composition(composing));
    // The browser on screen lends the phone's bottom bar Back and Forward.
    phone::use_web();
    use_effect(use_reactive!(|active| {
        if !active {
            composing.set(false);
        }
    }));
    crate::features::back::use_back_handler(move || active && *composing.peek());
    let scope = entry.scope.clone();
    let back_scope = scope.clone();
    let escape_scope = scope.clone();
    let new_scope = scope.clone();
    let ids: Vec<u64> = entry.tabs.iter().map(|tab| tab.id).collect();
    let lone = entry.tabs.len() == 1;
    let full =
        entry.tabs.len() >= state::MAX_TABS && entry.tabs.iter().all(|tab| tab.tool.is_some());
    let can_add = active && !full && entry.tabs.len() + worker_tabs().len() < state::MAX_TABS;
    // The desktop New tab page takes its letters wherever the pane has focus.
    let new_page = !phone && selected_worker.is_none() && entry.tool().is_none();
    let shortcut_scope = scope.clone();
    rsx! {
        Region { id: pane_id(pane), class: "kanto-workbench-pane",
            "data-reader-active": active.to_string(),
            hidden: !visible, inert: if active { None } else { Some("") }, aria_label: "Chat workspace",
            // A click on empty space focuses the pane, so its keys work there too.
            tabindex: "-1",
            oncompositionstart: move |_| composing.set(true), oncompositionend: move |_| composing.set(false),
            onkeydown: move |event: KeyboardEvent| {
                if !active || composing() || event.is_composing() || !event.default_action_enabled() { return; }
                if event.key() == Key::Escape && !event.is_auto_repeating() {
                    // Editors/terminal/inspection own their inner Escape first.
                    event.prevent_default(); event.stop_propagation(); close(app, &escape_scope);
                } else if !phone && desktop::opens_new_tab(&event) {
                    event.prevent_default(); event.stop_propagation();
                    if can_add { new_menu.set(true); }
                } else if new_page {
                    desktop::open_shortcut(app, &shortcut_scope, pane, &event);
                }
            },
            if phone { phone::Top { entry: entry.clone(), on_terminal_controls: move |_| terminal_controls.toggle() } }
            Div { class: "kanto-workbench-header", hidden: phone,
                if narrow { Button { class: "kanto-workbench-back", r#type: "button",
                    disabled: composing(), onclick: move |_| { close(app, &back_scope); }, "← Back to chat" } }
                Div { class: "kanto-workbench-strip",
                    Div { class: "kanto-workbench-tabs", role: "tablist", aria_label: "Workspace",
                        for tab in entry.tabs.iter().filter(|tab| phone || matches!(tab.tool, Some(Tool::Browser | Tool::Terminal | Tool::Editor | Tool::Subagents))).cloned() {
                            {
                                let id = tab.id;
                                let selected = entry.active == id && selected_worker.is_none();
                                let label = tab.label();
                                let running = busy.read().contains(&id);
                                let (select_scope, keys_scope, close_scope) = (scope.clone(), scope.clone(), scope.clone());
                                let mute_scope = scope.clone();
                                let (keys_stores, close_stores) = (stores.clone(), stores.clone());
                                let (keys_context, close_context) = (context.clone(), context.clone());
                                let ids = ids.clone();
                                // The lone New tab page is the empty state; it has nothing to close to.
                                let closable = !(lone && tab.tool.is_none());
                                rsx! {
                                    Div { key: "{id}", class: "kanto-workbench-tab", role: "presentation", "data-selected": selected.to_string(),
                                        Button { id: tab_id(pane, id), role: "tab", r#type: "button",
                                            aria_selected: selected.to_string(), aria_controls: if !phone && tab.tool == Some(Tool::Browser) { format!("workspace-{pane}-browser-panel") } else { panel_id(pane, id) }, title: "{label}",
                                            tabindex: if selected { "0" } else { "-1" }, disabled: composing(),
                                            onkeydown: move |event: KeyboardEvent| {
                                                if !active || composing() || event.is_composing() || !keys_scope.current(&app.peek()) { return; }
                                                if event.key() == Key::Delete {
                                                    if closable && !running {
                                                        event.prevent_default(); event.stop_propagation();
                                                        close_tab(app, &keys_stores, &keys_context, &keys_scope, pane, id);
                                                    }
                                                    return;
                                                }
                                                let index = ids.iter().position(|tab| *tab == id).unwrap_or(0);
                                                let worker = if !phone && event.key() == Key::End {
                                                    worker_tabs.peek().last().cloned()
                                                } else if !phone && event.key() == Key::ArrowRight && index + 1 == ids.len() {
                                                    worker_tabs.peek().first().cloned()
                                                } else { None };
                                                if let Some(worker) = worker {
                                                    event.prevent_default(); event.stop_propagation();
                                                    select_worker(app, &keys_scope, Some(worker.clone()));
                                                    crate::primitives::focus::current().request(&format!("workspace-{pane}-worker-{}", worker.run_id));
                                                    return;
                                                }
                                                let next = match event.key() {
                                                    Key::ArrowRight => ids.get((index + 1).min(ids.len() - 1)),
                                                    Key::ArrowLeft => ids.get(index.saturating_sub(1)),
                                                    Key::Home => ids.first(), Key::End => ids.last(), _ => None,
                                                };
                                                if let Some(next) = next.copied() {
                                                    event.prevent_default(); event.stop_propagation();
                                                    let mut app = app; app.write().workspace.select(&keys_scope, next);
                                                    crate::primitives::focus::current().request(&tab_id(pane, next));
                                                }
                                            },
                                            onclick: move |_| {
                                                if !active || composing() || !select_scope.current(&app.peek()) { return; }
                                                let mut app = app;
                                                app.write().workspace.select(&select_scope, id);
                                            },
                                            if !phone {
                                                if let Some(tool) = tab.tool { desktop::TabIcon { tool, icon: tab.browser.icon.clone() } }
                                            }
                                            span { "{label}" }
                                        }
                                        if tab.browser.audible || tab.browser.muted {
                                            Button { class: "kanto-workbench-tab-close", r#type: "button",
                                                aria_label: if tab.browser.muted { "Unmute page" } else { "Mute page" },
                                                title: if tab.browser.muted { "Unmute page" } else { "Mute page" },
                                                aria_pressed: tab.browser.muted.to_string(), disabled: composing(),
                                                onclick: move |event: MouseEvent| {
                                                    event.stop_propagation();
                                                    if !active || composing() || !mute_scope.current(&app.peek()) { return; }
                                                    let mut app = app;
                                                    if let Some(page) = app.write().workspace.get_mut(&mute_scope).and_then(|entry| entry.tabs.iter_mut().find(|tab| tab.id == id)) {
                                                        page.browser.mute_requested = Some(!page.browser.muted);
                                                    };
                                                },
                                                crate::components::shared::icons::IconSpeaker { muted: tab.browser.muted }
                                            }
                                        }
                                        if closable {
                                            Button { class: "kanto-workbench-tab-close", r#type: "button", tabindex: "-1",
                                                aria_label: format!("Close {label} tab"),
                                                title: if running { "Stop the shell to close this tab" } else { "Close tab" },
                                                disabled: running || composing(),
                                                onclick: move |_| {
                                                    if !active || composing() || !close_scope.current(&app.peek()) { return; }
                                                    close_tab(app, &close_stores, &close_context, &close_scope, pane, id);
                                                },
                                                crate::components::shared::icons::IconClose {}
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if !phone {
                            for worker in worker_tabs() {
                                {
                                    let run = worker.run_id.clone();
                                    let close_run = run.clone();
                                    let key_run = run.clone();
                                    let base_ids = ids.clone();
                                    let selected = selected_worker.as_deref() == Some(run.as_str());
                                    let worker_scope = scope.clone();
                                    let worker_key_scope = scope.clone();
                                    let worker_close_scope = scope.clone();
                                    rsx! {
                                        Div { key: "worker-{run}", class: "kanto-workbench-tab", role: "presentation", "data-selected": selected.to_string(),
                                            Button { id: "workspace-{pane}-worker-{run}", role: "tab", r#type: "button",
                                                aria_selected: selected.to_string(), aria_controls: "workspace-{pane}-worker-panel-{run}",
                                                tabindex: if selected { "0" } else { "-1" }, disabled: composing(),
                                                onkeydown: move |event: KeyboardEvent| {
                                                    if !active || composing() || event.is_composing() || !worker_key_scope.current(&app.peek()) { return; }
                                                    let tabs = worker_tabs();
                                                    let index = tabs.iter().position(|worker| worker.run_id == key_run).unwrap_or(0);
                                                    let base = if event.key() == Key::Home { base_ids.first().copied() }
                                                        else if event.key() == Key::ArrowLeft && index == 0 { base_ids.last().copied() }
                                                        else { None };
                                                    if let Some(id) = base {
                                                        event.prevent_default(); event.stop_propagation();
                                                        let mut app = app; app.write().workspace.select(&worker_key_scope, id);
                                                        crate::primitives::focus::current().request(&tab_id(pane, id));
                                                        return;
                                                    }
                                                    if event.key() == Key::Delete {
                                                        event.prevent_default(); event.stop_propagation();
                                                        worker_tabs.write().retain(|worker| worker.run_id != key_run);
                                                        select_worker(app, &worker_key_scope, None);
                                                        crate::primitives::focus::current().request(&tab_id(pane, entry.active));
                                                        return;
                                                    }
                                                    let next = match event.key() {
                                                        Key::ArrowLeft => Some(index.saturating_sub(1)),
                                                        Key::ArrowRight => Some((index + 1).min(tabs.len() - 1)),
                                                        Key::End => Some(tabs.len() - 1),
                                                        _ => None,
                                                    };
                                                    if let Some(next) = next {
                                                        event.prevent_default(); event.stop_propagation();
                                                        select_worker(app, &worker_key_scope, Some(tabs[next].clone()));
                                                        crate::primitives::focus::current().request(&format!("workspace-{pane}-worker-{}", tabs[next].run_id));
                                                    }
                                                },
                                                onclick: move |_| {
                                                    if active && !composing() && worker_scope.current(&app.peek()) { select_worker(app, &worker_scope, worker_tabs.peek().iter().find(|worker| worker.run_id == run).cloned()); }
                                                },
                                                desktop::ToolIcon { tool: Tool::Subagents }
                                                span { "{worker.name}" }
                                            }
                                            Button { class: "kanto-workbench-tab-close", r#type: "button", tabindex: "-1", aria_label: "Close {worker.name} tab", disabled: composing(),
                                                onclick: move |_| {
                                                    if !active || composing() || !worker_close_scope.current(&app.peek()) { return; }
                                                    worker_tabs.write().retain(|worker| worker.run_id != close_run);
                                                    if app.peek().workspace.get(&worker_close_scope).and_then(|entry| entry.worker.as_ref()).is_some_and(|worker| worker.run_id == close_run) {
                                                        select_worker(app, &worker_close_scope, None);
                                                        crate::primitives::focus::current().request(&tab_id(pane, entry.active));
                                                    }
                                                }, crate::components::shared::icons::IconClose {}
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if !phone {
                        desktop::NewTab { app, scope: scope.clone(), pane, enabled: can_add, composing: composing(), expanded: new_menu, on_pick: { let scope = scope.clone(); move |_| select_worker(app, &scope, None) } }
                    } else {
                    Button { class: "kanto-workbench-new-tab", r#type: "button", aria_label: "New tab", title: "New tab",
                        disabled: !active || composing() || full,
                        onclick: move |_| {
                            if !active || composing() || !new_scope.current(&app.peek()) { return; }
                            let mut app = app;
                            app.write().workspace.launcher(&new_scope);
                            let next = app.peek().workspace.get(&new_scope).map(|entry| entry.active);
                            if let Some(next) = next {
                                crate::primitives::focus::current().request(&tab_id(pane, next));
                            }
                        },
                        "+"
                    }
                    }
                }
                if !phone && selected_worker.is_none() && entry.tool() == Some(Tool::Terminal) {
                    Div { class: "kanto-workspace-access", title: "This shell has full access to its host computer",
                        svg { width: "13", height: "13", view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "1.65", "aria-hidden": "true",
                            path { d: "M12 3 4 6v6c0 5 8 9 8 9s8-4 8-9V6l-8-3Z" }
                            path { d: "M12 8v4m0 4h.01" }
                        }
                        "Unrestricted"
                    }
                }
                if toggle { Div { class: "kanto-workbench-header-end", Toggle { app, side_panel: true } } }
            }
            if let Some(error) = preference_error { p { class: "kanto-workspace-error", role: "status", "{error}" } }
            for tab in entry.tabs.iter().filter(|tab| tab.tool != Some(Tool::Terminal) && (phone || tab.tool != Some(Tool::Browser))).cloned() {
                {
                    let reading = active && entry.active == tab.id && (phone || selected_worker.is_none());
                    rsx! {
                        Div { key: "{tab.id}", class: "kanto-workbench-section", role: "tabpanel",
                            id: panel_id(pane, tab.id), aria_labelledby: tab_id(pane, tab.id),
                            hidden: entry.active != tab.id || (!phone && selected_worker.is_some()), "data-reader-active": reading.to_string(),
                            inert: if reading { None } else { Some("") },
                            if tab.visited {
                                match tab.tool {
                                    Some(Tool::Subagents) => rsx! {
                                        subagents::Subagents { app, scope: scope.clone(), view: pane, active: reading, phone, on_load_chat,
                                            can_open: entry.tabs.len() + worker_tabs().len() < state::MAX_TABS,
                                            on_open_worker: { let scope = scope.clone(); move |worker: kanto_contracts::runs::workers::Worker| {
                                                if !active || composing() || !scope.current(&app.peek()) { return; }
                                                let run = worker.run_id.clone();
                                                if !worker_tabs.peek().iter().any(|tab| tab.run_id == run) { worker_tabs.write().push(worker.clone()); }
                                                select_worker(app, &scope, Some(worker));
                                                crate::primitives::focus::current().request(&format!("workspace-{pane}-worker-{run}"));
                                            } }
                                        }
                                    },
                                    Some(Tool::Browser) => rsx! {
                                        crate::features::browser::BrowserPane { app, scope: scope.clone(), pane, tab: tab.id, active: reading, phone, desktop: !phone }
                                    },
                                    Some(Tool::Editor) => rsx! {
                                        crate::features::projects::editor::EditorPane { app,
                                            scope: crate::features::projects::editor::EditorScope::capture(&app.read()),
                                            store: stores.editor, active: reading, phone, desktop: !phone }
                                    },
                                    Some(Tool::Workflows) if phone => { let workflow_scope = scope.clone(); rsx! {
                                        crate::features::workflows::WorkflowsPane { app, active: reading,
                                            on_open_chat: move |chat_id: i64| {
                                                if !reading || !workflow_scope.current(&app.peek())
                                                    || crate::features::work::workers::navigation_blocked(&app.peek()) { return; }
                                                if let Ok(chat_id) = usize::try_from(chat_id) {
                                                    on_load_chat.call(chat_id);
                                                }
                                            }
                                        }
                                    } },
                                    Some(Tool::Media) if phone => rsx! {
                                        crate::features::media_work::MediaWorkPane { app }
                                    },
                                    // The New tab page.
                                    _ => rsx! {
                                        if phone {
                                            phone::Surfaces { app, scope: scope.clone(), context: fresh.clone(), active: reading, composing: composing() }
                                        } else {
                                            desktop::Surfaces { app, scope: scope.clone(), pane, enabled: reading, composing: composing(), menu: false, on_pick: |_| {} }
                                        }
                                    },
                                }
                            }
                        }
                    }
                }
            }
            if !phone {
                for worker in worker_tabs() {
                    {
                        let run = worker.run_id.clone();
                        let selected = selected_worker.as_deref() == Some(run.as_str());
                        rsx! {
                            Div { key: "worker-{run}", class: "kanto-workbench-section kanto-workspace-worker", role: "tabpanel",
                                id: "workspace-{pane}-worker-panel-{run}", aria_labelledby: "workspace-{pane}-worker-{run}",
                                hidden: !selected, inert: if active && selected { None } else { Some("") },
                                subagents::Detail { app, worker, scope: scope.clone(), view: pane, denied: false,
                                    active: active && selected, phone: false, on_load_chat,
                                    on_back: { let scope = scope.clone(); move |_| { select_worker(app, &scope, None); crate::primitives::focus::current().request(&tab_id(pane, entry.active)); } }
                                }
                            }
                        }
                    }
                }
            }
            // One desktop viewer shares the runtime session across workspace pages.
            if !phone && entry.keeps_browser() {
                Div { class: "kanto-workbench-section", role: "tabpanel",
                    id: "workspace-{pane}-browser-panel", aria_labelledby: tab_id(pane, entry.active),
                    hidden: entry.tool() != Some(Tool::Browser) || selected_worker.is_some(),
                    inert: if active && entry.tool() == Some(Tool::Browser) && selected_worker.is_none() { None } else { Some("") },
                    crate::features::browser::BrowserPane { app, scope: scope.clone(), pane, tab: entry.active, active: active && entry.tool() == Some(Tool::Browser) && selected_worker.is_none(), desktop: true }
                }
            }
            // One mounted terminal per Terminal tab. Only the selected one is on
            // screen; hiding or closing a view never starts or stops a shell.
            for tab in entry.tabs.iter().filter(|tab| tab.tool == Some(Tool::Terminal)).cloned() {
                {
                    let on_screen = shown == Some(tab.id) && (phone || selected_worker.is_none());
                    let reading = active && on_screen && fresh.terminal.is_some();
                    rsx! {
                        Div { key: "{tab.id}", class: "kanto-workspace-terminal-slot", role: "tabpanel",
                            id: panel_id(pane, tab.id), aria_labelledby: tab_id(pane, tab.id),
                            "data-reader-active": reading.to_string(),
                            hidden: !on_screen, inert: if active && on_screen { None } else { Some("") },
                            if tab.visited {
                                if let Some(scope) = context.terminal(tab.id) {
                                    crate::features::terminal::TerminalPane { app, scope, store: stores.terminal, active: reading, phone, phone_controls: terminal_controls(), desktop: !phone }
                                } else {
                                    p { class: "kanto-workspace-notice", "Open a project and send a message to use the terminal." }
                                }
                            }
                        }
                    }
                }
            }
            if phone {
                phone::Bar { app, entry: entry.clone(), active, context: fresh.clone(), busy: busy(), composing: composing() }
            }
        }
    }
}

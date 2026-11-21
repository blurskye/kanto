//! Retained Rust-owned project editor. The OS text receiver is not the model.
use kanto_frontend_shared::editor as buffer;
mod controller;
mod custody;
mod discard;
mod explorer;
mod history;
mod input;
mod language;
mod layout;
mod link;
#[cfg(all(
    test,
    target_os = "linux",
    not(target_arch = "wasm32"),
    not(feature = "device-store"),
    any(feature = "server", not(feature = "desktop-client"))
))]
mod paired_tests;
mod projection;
mod quick_open;
mod store;
mod surface;
mod tabs;
#[cfg(test)]
mod tests;
pub(crate) use discard::DiscardHost;
pub(crate) use link::{parse as parse_link, EditorLink};
pub(crate) use store::{EditorScope, EditorStore};
pub(crate) use tabs::EditorTabs;

use crate::{
    models::AppState,
    primitives::controls::{Button, Div},
};
use dioxus::prelude::*;
use explorer::Row;
use kanto_client::projects::git::GitConnection;
use kanto_contracts::projects::git::{
    context::GitHeadState, GitQuery, GitQueryRequest, GitQueryResult, GitScope,
};

/// The project editor: an activity bar, the Explorer tree, file tabs and the
/// text surface. Keep `store` above workspace tabs/Settings. Hidden panes do not reload buffers.
#[component]
pub(crate) fn EditorPane(
    app: Signal<AppState>,
    scope: Option<EditorScope>,
    mut store: Signal<EditorStore>,
    active: bool,
    #[props(default)] phone: bool,
    #[props(default)] desktop: bool,
) -> Element {
    let mut explorer_open = use_signal(|| false);
    // Authority loss may temporarily remove the caller's current context. Keep
    // the SAME native receiver below; only fresh scope + verification can
    // expose it. This retained address is custody, never read/effect authority.
    let retained = use_hook(|| std::rc::Rc::new(std::cell::RefCell::new(None::<EditorScope>)));
    // The Explorer width is remembered per viewer and loads once this editor mounts.
    let mut side_width = use_signal(|| {
        if desktop {
            220.0
        } else {
            layout::DEFAULT_WIDTH
        }
    });
    let mut resize = use_signal(|| None::<Resize>);
    // The bottom panel is closed until the viewer opens it with Ctrl+J or a problem count.
    let panel = use_signal(|| None::<PanelTab>);
    let mut tree_open = use_signal(|| true);
    let mut go_to_file = use_signal(|| false);
    use_future(move || async move {
        if let Some(width) = layout::load().await {
            if let Ok(mut current) = side_width.try_write() {
                *current = width;
            }
        }
    });
    if let Some(scope) = &scope {
        *retained.borrow_mut() = Some(scope.clone());
    }
    let verified = crate::features::workspace::use_verified_source(
        app,
        active && scope.as_ref().is_some_and(|s| s.current(&app.read())),
    );
    let fresh = scope.is_some();
    let Some(scope) = scope.or_else(|| retained.borrow().clone()) else {
        return rsx! { Div { class: "p-4 text-sm text-kanto-muted", role: "status", "Choose a project to open files." } };
    };
    // Keep the actual receiver/model mounted while private projections are
    // unverified. Neither a cached label nor a hidden DOM node is read authority.
    let exposed = fresh && verified.is_some() && scope.current(&app.read());
    let current = active && exposed;
    let snapshot = store.read();
    let workspace = snapshot.view(&scope);
    let selected = workspace.and_then(|w| w.selected);
    let error = workspace.filter(|_| exposed).and_then(|w| w.error.clone());
    let pending = workspace.is_some_and(|w| w.pending_open.is_some());
    let tabs: Vec<(usize, String, String, bool)> = snapshot
        .documents
        .iter()
        .enumerate()
        .filter(|(_, d)| d.resource == scope.resource() && !d.closed)
        .map(|(i, d)| {
            let path = if exposed {
                d.buffer.target.path.clone()
            } else {
                String::new()
            };
            (i, file_name(&path), path, exposed && d.buffer.dirty())
        })
        .collect();
    let selected_path = selected
        .filter(|_| exposed)
        .map(|i| snapshot.documents[i].buffer.target.path.clone());
    drop(snapshot);
    let (min, max, width) = (layout::MIN_WIDTH, layout::MAX_WIDTH, side_width());
    rsx! {
        style { dangerous_inner_html: include_str!("editor/editor.css") }
        Div { class: "kanto-source-editor", "data-phone": phone.to_string(), "data-explorer": explorer_open().to_string(), "inert": (!current).then_some("true"), aria_label: "Project editor",
            "data-desktop": desktop.to_string(), "data-tree": tree_open().to_string(),
            if phone { style { dangerous_inner_html: include_str!("editor/phone.css") } }
            if !exposed { p { role: "status", "Editor contents are hidden until you sign in again. Your text and Undo history were kept." } }
            if scope.checkout_id.is_some() {
                p { class: "kanto-editor-error", role: "status", "Files aren't available for this checkout." }
            }
            Div { class: "kanto-ide",
                onpointermove: move |event: PointerEvent| {
                    if let Some(drag) = resize() {
                        let delta = event.client_coordinates().x - drag.start_x;
                        side_width.set(layout::clamp(drag.start_width + if desktop { -delta } else { delta }));
                    }
                },
                onpointerup: move |_| end_resize(resize, side_width),
                onpointercancel: move |_| end_resize(resize, side_width),
                onpointerleave: move |_| end_resize(resize, side_width),
                // Ctrl/Cmd+S saves the selected file wherever focus is in the editor.
                // The text receiver handles it first and stops it there.
                onkeydown: { let scope = scope.clone(); move |event: KeyboardEvent| {
                    let modifiers = event.modifiers();
                    let save = modifiers.intersects(Modifiers::CONTROL | Modifiers::META)
                        && !modifiers.contains(Modifiers::ALT)
                        && !event.is_composing()
                        && matches!(event.key(), Key::Character(ref key) if key.eq_ignore_ascii_case("s"));
                    if let (true, Some(index)) = (save, selected) {
                        event.prevent_default();
                        controller::save(app, store, scope.clone(), index);
                    }
                    let toggle = modifiers.contains(Modifiers::CONTROL)
                        && !modifiers.contains(Modifiers::ALT)
                        && !event.is_composing()
                        && matches!(event.key(), Key::Character(ref key) if key.eq_ignore_ascii_case("j"));
                    if toggle {
                        event.prevent_default();
                        let mut panel = panel;
                        let next = if panel.peek().is_some() { None } else { Some(if desktop { PanelTab::Terminal } else { PanelTab::Problems }) };
                        panel.set(next);
                    }
                    if desktop && modifiers.intersects(Modifiers::CONTROL | Modifiers::META)
                        && !modifiers.contains(Modifiers::ALT) && !event.is_composing()
                        && matches!(event.key(), Key::Character(ref key) if key.eq_ignore_ascii_case("p")) {
                        event.prevent_default(); event.stop_propagation();
                        go_to_file.set(true);
                    }
                } },
                Div { class: "kanto-ide-activity", aria_label: "Activity bar",
                    Button { r#type: "button", class: "kanto-ide-activity-item", aria_label: "Explorer", title: "Explorer", aria_pressed: "true",
                        crate::components::shared::icons::MatchIcon { name: "folder" } }
                    Button { r#type: "button", class: "kanto-ide-activity-item", aria_label: "Search", title: "Search", disabled: true,
                        crate::components::shared::icons::MatchIcon { name: "search" } }
                    Button { r#type: "button", class: "kanto-ide-activity-item", aria_label: "Problems", title: "Problems", disabled: !current,
                        onclick: move |_| { let mut panel = panel; panel.set(Some(PanelTab::Problems)); },
                        crate::components::shared::icons::MatchIcon { name: "alert" } }
                }
                ExplorerPane { app, store, scope: scope.clone(), exposed, active: current, selected: selected_path.clone(), width, desktop, go_to_file }
                Div { class: "kanto-ide-splitter", role: "separator", aria_orientation: "vertical", aria_label: "Resize Explorer",
                    aria_valuemin: "{min}", aria_valuemax: "{max}", aria_valuenow: "{width}", tabindex: "0",
                    onpointerdown: move |event: PointerEvent| {
                        event.prevent_default();
                        resize.set(Some(Resize { start_x: event.client_coordinates().x, start_width: side_width() }));
                    },
                    onkeydown: move |event: KeyboardEvent| {
                        let step = match event.key() {
                            Key::ArrowLeft => if desktop { 16.0 } else { -16.0 },
                            Key::ArrowRight => if desktop { -16.0 } else { 16.0 },
                            _ => return,
                        };
                        event.prevent_default();
                        let next = layout::clamp(side_width() + step);
                        side_width.set(next);
                        spawn(layout::save(next));
                    },
                }
                Div { class: "kanto-ide-main",
                    if let Some(error) = error { p { class: "kanto-editor-error", role: "alert", "{error}" } }
                    Div { class: "kanto-editor-file-tabs", role: "tablist", aria_label: "Open files",
                        if phone {
                            Button { class: "phone-editor-explorer", aria_label: "Explorer", title: "Explorer", aria_pressed: explorer_open(), onclick: move |_| explorer_open.toggle(),
                                svg { width: "16", height: "16", view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "1.5", "aria-hidden": "true",
                                    rect { x: "3", y: "3", width: "18", height: "18", rx: "2" }
                                    path { d: "M15 3v18" }
                                }
                            }
                        }
                        for (index, label, path, dirty) in tabs {
                            Div { key: "{index}", class: match (selected == Some(index), dirty) { (true, true) => "kanto-editor-file selected dirty", (true, false) => "kanto-editor-file selected", (false, true) => "kanto-editor-file dirty", (false, false) => "kanto-editor-file" }, role: "presentation",
                                Button { id: file_tab_id(&scope, index), r#type: "button", role: "tab", class: "kanto-editor-file-tab",
                                    aria_selected: (selected == Some(index)).to_string(), title: "{path}", disabled: !current,
                                    onclick: { let scope = scope.clone(); move |_| controller::select(app, store, &scope, index) },
                                    if phone {
                                        svg { class: "phone-editor-file-icon", width: "14", height: "14", view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "1.5", "aria-hidden": "true",
                                            path { d: "M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8zM14 2v6h6m-10 4-3 3 3 3m4-6 3 3-3 3" }
                                        }
                                    } else if desktop { crate::components::shared::icons::MatchIcon { name: "file" } }
                                    span { class: "kanto-editor-file-name", "{label}" }
                                }
                                if dirty { span { class: "kanto-editor-dirty", aria_label: "Unsaved", "●" } }
                                Button { r#type: "button", class: "kanto-editor-close", aria_label: "Close {label}", title: "Close", disabled: !current,
                                    onclick: { let scope = scope.clone(); move |_| controller::request_close(app, store, scope.clone(), index) },
                                    "×" }
                            }
                        }
                        if desktop {
                            Button { r#type: "button", class: "kanto-editor-files-toggle", aria_label: "Toggle Explorer", title: "Toggle Explorer",
                                aria_pressed: tree_open().to_string(), disabled: !current,
                                onclick: move |_| tree_open.toggle(),
                                crate::components::shared::icons::IconPanel {} }
                        }
                    }
                    if let Some(index) = selected {
                        surface::EditorSurface { key: "{index}", app, store, scope: scope.clone(), index, active: current, exposed }
                    } else if desktop {
                        Div { class: "kanto-editor-empty",
                            p { "No file open" }
                            small { "Pick a file, or press Ctrl+P to search." }
                            Button { r#type: "button", class: "kanto-editor-history-refresh", disabled: !current, onclick: move |_| go_to_file.set(true), "Go to file…" }
                        }
                    } else {
                        p { class: "p-4 text-sm text-kanto-muted", "Choose a file in Explorer. Edits stay local until Save." }
                    }
                    if desktop && exposed && go_to_file() {
                        quick_open::QuickOpen { app, store, scope: scope.clone(), selected, active: current, on_close: move |_| go_to_file.set(false) }
                    }
                    if exposed && panel().is_some() {
                        BottomPanel { app, store, scope: scope.clone(), index: selected, panel, active: current, desktop, phone }
                    }
                }
            }
            StatusBar { app, store, index: selected, exposed, scope: scope.clone(), panel, phone, desktop, path: selected_path.unwrap_or_default() }
            if desktop {
                Button { r#type: "button", class: "kanto-editor-terminal-toggle", title: "Toggle terminal", aria_expanded: (panel() == Some(PanelTab::Terminal)).to_string(),
                    disabled: !current,
                    onclick: move |_| { let mut panel = panel; let next = if panel() == Some(PanelTab::Terminal) { None } else { Some(PanelTab::Terminal) }; panel.set(next); },
                    svg { width: "14", height: "14", view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "1.65", "aria-hidden": "true", path { d: "m4 5 7 7-7 7m9 0h7" } }
                    "Terminal"
                }
            }
        }
    }
}

/// The tabs of the panel under the editor.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PanelTab {
    Problems,
    Terminal,
}

/// The panel under the open file: the Problems the server reported for it, and a terminal.
#[component]
fn BottomPanel(
    app: Signal<AppState>,
    store: Signal<EditorStore>,
    scope: EditorScope,
    index: Option<usize>,
    panel: Signal<Option<PanelTab>>,
    active: bool,
    desktop: bool,
    phone: bool,
) -> Element {
    let Some(tab) = panel() else {
        return rsx! {};
    };
    let problems = index
        .and_then(|i| {
            store
                .read()
                .documents
                .get(i)
                .map(|d| d.language.diagnostics.len())
        })
        .unwrap_or(0);
    rsx! {
        Div { class: "kanto-editor-panel", aria_label: "Panel",
            Div { class: "kanto-editor-panel-tabs", role: "tablist",
                Button { r#type: "button", role: "tab", class: "kanto-editor-panel-tab", aria_selected: (tab == PanelTab::Problems).to_string(),
                    onclick: move |_| { let mut panel = panel; panel.set(Some(PanelTab::Problems)); },
                    "Problems"
                    span { class: "kanto-editor-panel-count", "{problems}" }
                }
                Button { r#type: "button", role: "tab", class: "kanto-editor-panel-tab", aria_selected: (tab == PanelTab::Terminal).to_string(),
                    onclick: move |_| { let mut panel = panel; panel.set(Some(PanelTab::Terminal)); },
                    "Terminal"
                }
                Button { r#type: "button", class: "kanto-editor-panel-close", aria_label: "Close panel", title: "Close panel",
                    onclick: move |_| { let mut panel = panel; panel.set(None); }, "×" }
            }
            {match (tab, index) {
                (PanelTab::Problems, Some(index)) => rsx! { language::ProblemsList { app, store, scope: scope.clone(), index } },
                (PanelTab::Problems, None) => rsx! { p { class: "kanto-editor-problems-empty", role: "status", "Choose a file to see its problems." } },
                (PanelTab::Terminal, _) => rsx! { PanelTerminal { app, scope: scope.clone(), active, desktop, phone } },
            }}
        }
    }
}

/// The status bar under the editor: the caret, the file's language and its problem count.
#[component]
fn StatusBar(
    app: Signal<AppState>,
    store: Signal<EditorStore>,
    index: Option<usize>,
    exposed: bool,
    scope: EditorScope,
    panel: Signal<Option<PanelTab>>,
    phone: bool,
    desktop: bool,
    path: String,
) -> Element {
    let branch = use_signal(|| None::<String>);
    use_effect(use_reactive((&exposed, &scope), move |(exposed, scope)| {
        if exposed && !desktop {
            load_branch(app, branch, scope);
        }
    }));
    let shown = index.filter(|_| exposed).and_then(|i| {
        let state = store.read();
        state.documents.get(i).map(|d| {
            let (line, column) = d.buffer.position(d.buffer.selections()[0].head);
            (
                line + 1,
                column + 1,
                d.buffer.selections().len(),
                d.buffer.dirty(),
                language_name(buffer::language_id(&d.buffer.target.path)),
                d.language.diagnostics.len(),
            )
        })
    });
    if phone {
        let path = index
            .filter(|_| exposed)
            .and_then(|i| {
                store
                    .read()
                    .documents
                    .get(i)
                    .map(|d| d.buffer.target.path.clone())
            })
            .unwrap_or_default();
        let language = shown.as_ref().map(|s| s.4.as_str()).unwrap_or("");
        return rsx! { Div { class: "phone-editor-statusbar",
            span { title: path.clone(), "{path}" }
            span { "{language}" }
            if let Some((line, column, ..)) = &shown { span { "Ln {line}, Col {column}" } }
        } };
    }
    let Some((line, column, cursors, dirty, language, problems)) = shown else {
        return rsx! {
            Div { class: "kanto-editor-statusbar", role: "status",
                Div { if let Some(name) = branch() { span { "Branch {name}" } } }
            }
        };
    };
    let noun = if problems == 1 { "problem" } else { "problems" };
    rsx! {
        Div { class: "kanto-editor-statusbar", role: "status",
            Div {
                if desktop { span { class: "kanto-editor-status-path", "{path}" } }
                else if let Some(name) = branch() { span { "Branch {name}" } }
                if !desktop { span { "Ln {line}, Col {column}" } }
                if cursors > 1 { span { "{cursors} cursors" } }
                if dirty { span { "Unsaved" } }
            }
            Div {
                if desktop { span { "Ln {line}, Col {column}" } }
                span { "{language}" }
                Button { r#type: "button", class: "kanto-editor-statusbar-problems", aria_label: "Problems: {problems}",
                    onclick: move |_| { let mut panel = panel; panel.set(Some(PanelTab::Problems)); },
                    "{problems} {noun}" }
            }
        }
    }
}

/// The tab id of the editor panel's terminal. Dock Terminal tabs have ids of their own, so this
/// one is a terminal of its own.
const PANEL_TERMINAL_TAB: u64 = u64::MAX;

/// The panel's terminal for the chat on screen, once a project is ready and the chat is saved.
#[component]
fn PanelTerminal(
    app: Signal<AppState>,
    scope: EditorScope,
    active: bool,
    desktop: bool,
    phone: bool,
) -> Element {
    let terminal = crate::features::terminal::terminal_scope(&app.read(), PANEL_TERMINAL_TAB).map(
        |terminal| crate::features::terminal::TerminalScope {
            // The composition epoch moves with the chat and project, as the editor's does.
            epoch: scope.chat_epoch,
            ..terminal
        },
    );
    match (crate::features::workspace::terminal_store(), terminal) {
        (Some(store), Some(terminal)) => rsx! {
            crate::features::terminal::TerminalPane { app, scope: terminal, store, active, desktop, phone, phone_controls: phone }
        },
        _ => rsx! { UnavailableTerminal {} },
    }
}

/// Shown where no terminal can run: no project is ready, or the chat is not saved yet.
#[component]
fn UnavailableTerminal() -> Element {
    rsx! { p { class: "kanto-editor-problems-empty", role: "status", "Open a project and save this chat to use the terminal." } }
}

/// The name a language is shown with, such as Rust for rust.
fn language_name(language_id: &str) -> String {
    let mut chars = language_id.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// The branch the project's folder is on, for the status bar. The status bar reads it when it shows.
fn load_branch(app: Signal<AppState>, mut branch: Signal<Option<String>>, scope: EditorScope) {
    let source = crate::features::run_view::capture(app);
    spawn(async move {
        let result = async {
            source.revalidate().await?;
            let request = GitQueryRequest {
                scope: GitScope {
                    runtime_id: scope.binding.runtime_id.clone(),
                    project_directory_id: scope.project_directory_id.clone(),
                    chat_id: None,
                },
                query: GitQuery::Context,
                expected_state: None,
            };
            source.endpoint()?.git_query(request).await
        }
        .await;
        if !source.current() || !scope.current(&app.peek()) {
            return;
        }
        if let Ok(GitQueryResult::Context(context)) = result {
            branch.set(branch_of(&context.head));
        }
    });
}

/// The branch the head names, or what the head is when it is not on a branch.
pub(crate) fn branch_of(head: &GitHeadState) -> Option<String> {
    match head {
        GitHeadState::Attached { reference, .. } | GitHeadState::Unborn { reference } => Some(
            reference
                .strip_prefix("refs/heads/")
                .unwrap_or(reference.as_str())
                .to_owned(),
        ),
        GitHeadState::Detached { object_id } => Some(format!(
            "detached {}",
            object_id.get(..7).unwrap_or(object_id.as_str())
        )),
        GitHeadState::Unavailable => None,
    }
}

/// The Explorer side panel. The root folder loads once per visible editor; other
/// folders load when they are expanded.
#[component]
fn ExplorerPane(
    app: Signal<AppState>,
    store: Signal<EditorStore>,
    scope: EditorScope,
    exposed: bool,
    active: bool,
    selected: Option<String>,
    width: f64,
    desktop: bool,
    mut go_to_file: Signal<bool>,
) -> Element {
    let branch = use_signal(|| None::<String>);
    let mut history_open = use_signal(|| false);
    use_effect(use_reactive((&exposed, &scope), move |(exposed, scope)| {
        if desktop && exposed {
            load_branch(app, branch, scope);
        }
    }));
    let project = app
        .read()
        .projects
        .registered
        .iter()
        .find(|p| p.id == scope.project_directory_id)
        .map(|p| p.label.clone())
        .unwrap_or_default();
    let (rows, wanted) = {
        let snapshot = store.read();
        let workspace = snapshot.view(&scope);
        if exposed {
            (
                workspace
                    .map(|w| explorer::rows(&w.explorer))
                    .unwrap_or_default(),
                // Without a workspace record yet, the project root is what the tree needs first.
                workspace
                    .map(|w| w.explorer.wanted_loads())
                    .unwrap_or_else(|| vec![String::new()]),
            )
        } else {
            (Vec::new(), Vec::new())
        }
    };
    // Visible folders without a listing load now. A reply that arrived after a chat
    // switch leaves its folder unloaded, so this asks again when the tree is shown.
    use_effect(use_reactive(
        (&active, &wanted, &scope),
        move |(active, wanted, scope)| {
            if active {
                for path in wanted {
                    explorer::list(app, store, scope.clone(), path, None);
                }
            }
        },
    ));
    let rows: Vec<(String, Row)> = rows
        .into_iter()
        .map(|row| (format!("{row:?}"), row))
        .collect();
    rsx! {
        Div { class: "kanto-ide-side", style: "width:{width}px", aria_label: "Explorer",
            if desktop {
                Div { class: "kanto-ide-side-title", role: "group", aria_label: "Explorer view",
                    Button { r#type: "button", aria_pressed: history_open().to_string(), disabled: !active,
                        onclick: move |_| history_open.set(true), "History" }
                    Button { r#type: "button", aria_pressed: (!history_open()).to_string(), disabled: !active,
                        onclick: move |_| history_open.set(false), "Explorer" }
                }
            } else { span { class: "kanto-ide-side-title", "Explorer" } }
            if desktop && history_open() {
                history::History { app, scope: scope.clone(), active: active && exposed }
            }
            if desktop && !history_open() {
                Div { class: "kanto-editor-tree-tools",
                    Button { r#type: "button", class: "kanto-editor-tree-icon", aria_label: "Collapse folders", title: "Collapse folders", disabled: !active,
                        onclick: { let scope = scope.clone(); move |_| {
                            if scope.current(&app.peek()) { store.write().workspace(&scope).explorer.collapse_all(); }
                        } },
                        svg { width: "15", height: "15", view_box: "0 0 24 24", style: crate::components::shared::icons::OUTLINE_ICON_STYLE, "aria-hidden": "true",
                            path { d: "m3 3 3 3-3 3m0 6 3 3-3 3M10 6h11M10 12h11M10 18h11" }
                        }
                    }
                    Button { r#type: "button", class: "kanto-editor-tree-icon", aria_label: "Go to file", title: "Go to file (Ctrl+P)", aria_keyshortcuts: "Control+P Meta+P", disabled: !active,
                        onclick: move |_| go_to_file.toggle(),
                        crate::components::shared::icons::MatchIcon { name: "search" }
                    }
                    if let Some(name) = branch().filter(|_| exposed) {
                        span { class: "kanto-editor-tree-branch", title: "Branch {name}. Worktree switching isn't available for the editor yet.",
                            svg { width: "13", height: "13", view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "1.65", "aria-hidden": "true",
                                circle { cx: "6", cy: "5", r: "3" } circle { cx: "6", cy: "19", r: "3" } circle { cx: "18", cy: "6", r: "3" }
                                path { d: "M6 8v8m12-7a9 9 0 0 1-9 9" }
                            }
                            span { "{name}" }
                        }
                    }
                }
                Div { class: "kanto-editor-tree-context",
                    strong { crate::components::shared::icons::MatchIcon { name: "folder" } "{project}" }
                }
            }
            Div { class: "kanto-ide-tree", aria_label: "Project files", hidden: desktop && history_open(),
                for (key, row) in rows {
                    TreeRow { key: "{key}", app, store, scope: scope.clone(), row, selected: selected.clone(), active }
                }
            }
        }
    }
}

#[component]
fn TreeRow(
    app: Signal<AppState>,
    store: Signal<EditorStore>,
    scope: EditorScope,
    row: Row,
    selected: Option<String>,
    active: bool,
) -> Element {
    match row {
        Row::Folder {
            path,
            name,
            depth,
            expanded,
        } => rsx! {
            Button { r#type: "button", class: "kanto-ide-row", style: "--depth:{depth}", aria_expanded: expanded.to_string(), disabled: !active,
                onclick: { let scope = scope.clone(); move |_| explorer::toggle(app, store, scope.clone(), path.clone()) },
                span { class: "kanto-ide-caret", aria_hidden: "true", if expanded { "▾" } else { "▸" } }
                crate::components::shared::icons::MatchIcon { name: "folder" }
                span { class: "kanto-ide-name", "{name}" }
            }
        },
        Row::File { path, name, depth } => {
            let is_selected = selected.as_deref() == Some(path.as_str());
            rsx! {
                Button { r#type: "button", class: if is_selected { "kanto-ide-row selected" } else { "kanto-ide-row" },
                    style: "--depth:{depth}", title: "{path}", aria_current: is_selected.then_some("true"), disabled: !active,
                    onclick: { let scope = scope.clone(); move |_| { controller::open_path(app, store, scope.clone(), path.clone()); } },
                    crate::components::shared::icons::MatchIcon { name: "file" }
                    span { class: "kanto-ide-name", "{name}" }
                }
            }
        }
        Row::Plain { name, depth, .. } => rsx! {
            Div { class: "kanto-ide-row kanto-ide-plain", style: "--depth:{depth}",
                span { class: "kanto-ide-name", "{name}" }
            }
        },
        Row::Note { text, depth, .. } => rsx! {
            Div { class: "kanto-ide-note", style: "--depth:{depth}", "{text}" }
        },
        Row::Retry { path, depth } => rsx! {
            Div { class: "kanto-ide-note", style: "--depth:{depth}",
                Button { r#type: "button", class: "kanto-button kanto-ide-action", disabled: !active,
                    onclick: { let scope = scope.clone(); move |_| explorer::list(app, store, scope.clone(), path.clone(), None) },
                    "Try again" }
            }
        },
        Row::More { path, depth, busy } => rsx! {
            Div { class: "kanto-ide-note", style: "--depth:{depth}",
                Button { r#type: "button", class: "kanto-button kanto-ide-action", disabled: !active || busy,
                    onclick: { let scope = scope.clone(); move |_| explorer::list_next(app, store, scope.clone(), path.clone()) },
                    if busy { "Loading…" } else { "Show more" } }
            }
        },
    }
}

fn file_tab_id(scope: &EditorScope, index: usize) -> String {
    format!(
        "editor-file-{}-{}-{index}",
        scope.retained_owner.unwrap_or(0),
        scope.view
    )
}

fn file_name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or_default().to_owned()
}

/// The Editor tab on screen, if any. Its chat must be the active one.
pub(crate) fn showing(state: &AppState) -> Option<u64> {
    let active = crate::features::chat_sessions::active_owner(state);
    state.projects.editor_tabs.visible(active).map(|tab| tab.id)
}

/// A tab's scope. Only its own chat and the selected project qualify.
fn tab_scope(state: &AppState, id: u64) -> Option<EditorScope> {
    let tab = state.projects.editor_tabs.tab(id)?;
    let scope = EditorScope::capture(state)?;
    (scope.project_directory_id == tab.project && scope.retained_owner == Some(tab.owner))
        .then_some(EditorScope { view: id, ..scope })
}

/// The pointer drag that resizes the Explorer. Releasing the pointer saves the width.
#[derive(Clone, Copy)]
struct Resize {
    start_x: f64,
    start_width: f64,
}

/// Ends a drag and remembers the width the viewer chose.
fn end_resize(mut resize: Signal<Option<Resize>>, width: Signal<f64>) {
    if resize.peek().is_some() {
        resize.set(None);
        spawn(layout::save(*width.peek()));
    }
}

/// Opens the selected project's Editor tab. The launcher's Editor button uses this.
pub(crate) fn open_selected_project(app: Signal<AppState>) {
    let project = app.peek().projects.selected_id.clone();
    if let Some(project) = project {
        open_link(
            app,
            EditorLink {
                project,
                path: String::new(),
            },
        );
    }
}

/// The project picker's value for a registered project: `p:<record>` when it is saved.
fn project_value(state: &AppState, id: &str) -> Option<String> {
    let directory = state.projects.registered.iter().find(|d| d.id == id)?;
    Some(match directory.record_id {
        Some(record) if record > 0 => format!("p:{record}"),
        _ => format!("d:{id}"),
    })
}

/// A chat link opens its project's Editor tab in the chat strip, with the file.
/// Another project is selected first, as the project picker would do. The file
/// opens once that selection settles.
pub(crate) fn open_link(mut app: Signal<AppState>, link: EditorLink) {
    let (owner, label, value, selected, blocked) = {
        let state = app.peek();
        let label = state
            .projects
            .registered
            .iter()
            .find(|d| d.id == link.project)
            .map_or_else(|| link.project.clone(), |d| d.label.clone());
        (
            crate::features::chat_sessions::active_owner(&state),
            label,
            project_value(&state, &link.project),
            state.projects.selected_id.as_deref() == Some(link.project.as_str()),
            crate::features::projects::controller::blocker(&state),
        )
    };
    let Some(owner) = owner else {
        app.write().chat.submission_notice = Some("Open a chat to see its project files.".into());
        return;
    };
    if !selected {
        match (value, blocked) {
            (_, Some(reason)) => {
                app.write().chat.submission_notice = Some(reason.into());
                return;
            }
            (None, None) => {
                app.write().chat.submission_notice =
                    Some("That project isn't on this machine.".into());
                return;
            }
            (Some(value), None) => {
                crate::features::projects::controller::select_value(app, value, || {});
            }
        }
    }
    app.write().projects.editor_tabs.open(owner, &link, label);
}

/// A chat tab or a sidebar chat takes the main area back from an Editor tab.
pub(crate) fn show_chat(mut app: Signal<AppState>) {
    if app.peek().projects.editor_tabs.selected.is_some() {
        app.write().projects.editor_tabs.show_chat();
    }
}

/// Shows an Editor tab. Its chat becomes the active one first.
pub(crate) fn select_tab(mut app: Signal<AppState>, id: u64) {
    let Some(owner) = app.peek().projects.editor_tabs.tab(id).map(|tab| tab.owner) else {
        return;
    };
    let active = crate::features::chat_sessions::active_owner(&app.peek());
    if active != Some(owner) {
        crate::features::chat_sessions::select(app, owner);
    }
    app.write().projects.editor_tabs.select(id);
}

/// Closes an Editor tab. Its files stay in the store with their unsaved edits.
pub(crate) fn close_tab(mut app: Signal<AppState>, id: u64) {
    app.write().projects.editor_tabs.close(id);
    forget_views(&[id]);
}

/// Closing a chat drops its Editor tabs.
pub(crate) fn forget_owner(
    mut app: Signal<AppState>,
    owner: crate::features::chat_sessions::EditorOwner,
) {
    let removed = app.write().projects.editor_tabs.remove_owner(owner);
    forget_views(&removed);
}

fn forget_views(views: &[u64]) {
    if views.is_empty() {
        return;
    }
    let Some(mut store) = crate::features::workspace::editor_store() else {
        return;
    };
    let mut state = store.write();
    for view in views {
        state.forget_tab(*view);
    }
}

/// The main view of a selected Editor tab. File models stay in the editor store,
/// so switching tabs or chats keeps unsaved text and Undo.
#[component]
pub(crate) fn EditorTabView(
    app: Signal<AppState>,
    tab: u64,
    #[props(default)] phone: bool,
) -> Element {
    let (label, scope, ready, pending) = {
        let state = app.read();
        let label = state
            .projects
            .editor_tabs
            .tab(tab)
            .map(|t| t.label.clone())
            .unwrap_or_default();
        let scope = tab_scope(&state, tab);
        let ready = scope.as_ref().is_some_and(|scope| scope.current(&state));
        let pending = state
            .projects
            .editor_tabs
            .tab(tab)
            .and_then(|t| t.pending_path.clone());
        (label, scope, ready, pending)
    };
    let store = crate::features::workspace::editor_store();
    let status = if app.peek().projects.pending.is_some() {
        format!("Opening {label}…")
    } else {
        format!("Choose {label} to open its files.")
    };
    // Another open may still be running. Its end re-runs the effect for a queued file.
    let opening = match (store, scope.as_ref()) {
        (Some(store), Some(scope)) => store
            .read()
            .view(scope)
            .is_some_and(|w| w.pending_open.is_some()),
        _ => false,
    };
    // A link's file opens once its project is the selected one, then leaves the queue.
    use_effect(use_reactive(
        (&ready, &pending, &opening),
        move |(ready, pending, opening)| {
            let Some(path) = pending.filter(|_| ready && !opening) else {
                return;
            };
            let Some(scope) = tab_scope(&app.peek(), tab).filter(|s| s.current(&app.peek())) else {
                return;
            };
            let Some(store) = store else {
                return;
            };
            if controller::open_path(app, store, scope, path) {
                app.write().projects.editor_tabs.take_pending(tab);
            }
        },
    ));
    rsx! {
        style { dangerous_inner_html: include_str!("editor/editor.css") }
        Div { class: "kanto-ide-tab", aria_label: "Editor",
            if let (Some(scope), Some(store)) = (scope, store) {
                EditorPane { app, scope: Some(scope), store, active: true, phone, desktop: !phone }
            } else {
                p { class: "p-4 text-sm text-kanto-muted", role: "status", "{status}" }
            }
            // The chat strip owns tab switching on desktop. A phone has no strip: the
            // tools panel's bottom bar leads back to the chat and the other tools.
            if phone {
                crate::features::workspace::PhoneEditorBar { app }
            }
        }
    }
}

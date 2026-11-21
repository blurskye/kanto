//! One project catalog and selection across composer, sidebar and compact views.
mod controller;
pub(crate) mod editor;
pub(crate) mod state;
pub(crate) mod worktrees;
use super::draft::Edit;
use crate::features::conversations::composer::{RuntimePicker, RuntimePickerOption};
use crate::features::provider_catalog::state::RuntimePickerView;
use crate::models::AppState;
use crate::models::ModalView;
use crate::primitives::controls::{Button, Div, Input};
pub(crate) use controller::{
    apply_chat_snapshot, blocker, catalog, directory_locked, key, open_catalog,
    refresh_chat_project, restore_chat_directory, select_value, selected_label, selected_record,
    selected_value, selection_ready,
};
use controller::{submit, Intent};
use dioxus::prelude::*;
use kanto_contracts::projects::ProjectTarget;

const NO_PROJECT: &str = "No project";

pub(crate) fn options(state: &AppState) -> Vec<RuntimePickerOption> {
    let mut rows = vec![RuntimePickerOption {
        value: String::new(),
        label: "Auto".into(),
        detail: "A private working folder for this chat".into(),
        notice: None,
    }];
    rows.extend(catalog(state).iter().map(|row| {
        RuntimePickerOption {
            value: key(row),
            label: row.title.clone(),
            detail: row
                .location
                .clone()
                .unwrap_or_else(|| "Directory required".into()),
            notice: None,
        }
    }));
    rows
}

/// Shows a path under a home folder as `~/…`. The frontend has no home path from the
/// backend, so it reads the usual home roots.
fn home_relative(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("/root/") {
        return format!("~/{rest}");
    }
    for root in ["/home/", "/Users/"] {
        if let Some((user, rest)) = path
            .strip_prefix(root)
            .and_then(|tail| tail.split_once('/'))
        {
            if !user.is_empty() {
                return format!("~/{rest}");
            }
        }
    }
    path.to_owned()
}

#[component]
pub(crate) fn ProjectPicker(
    mut app: Signal<AppState>,
    #[props(default = true)] trigger: bool,
) -> Element {
    let mut open = use_signal(|| false);
    let mut view = use_signal(Edit::default);
    use_effect(move || {
        if app.read().chat.loading_chat {
            if *open.peek() {
                open.set(false);
                view.set(Edit::default());
            }
            return;
        }
        if app.read().runtime.picker == Some(RuntimePickerView::Project) {
            view.set(Edit::default());
            open.set(true);
            app.write().runtime.picker = None;
        }
    });
    let wide = crate::routes::use_wide_layout();
    let snapshot = app.read();
    // The wide strip never says Auto: a chat without a project shows "No project".
    let label = if wide && selected_value(&snapshot).is_empty() {
        NO_PROJECT.to_owned()
    } else {
        selected_label(&snapshot)
    };
    let mut choices = options(&snapshot);
    if wide {
        for row in &mut choices {
            if row.value.is_empty() {
                // The mock's first row: no hint, just who decides.
                row.label = "Let the agent pick".into();
                row.detail.clear();
            } else {
                row.detail = home_relative(&row.detail);
            }
        }
    }
    let busy = snapshot.projects.pending.is_some();
    let attached = !snapshot.chat.attachments.is_empty() || snapshot.chat.attachment_uploads > 0;
    let locked = directory_locked(&snapshot);
    let request = move |intent| {
        let expected = view.peek().clone();
        select_value(app, intent, move || {
            // A dismissed/reopened menu or newer/equal/composing path edit is
            // not the form that issued this request. Never close that new view.
            if view.try_peek().is_ok_and(|current| *current == expected) {
                if let Ok(mut value) = open.try_write() {
                    *value = false;
                }
            }
        });
    };
    rsx! {
        RuntimePicker {
            kind: RuntimePickerView::Project, label, aria_label: "Choose project",
            open: open(), disabled: snapshot.chat.loading_chat, selection_disabled: locked,
            options: choices, selected_value: selected_value(&snapshot),
            trigger,
            on_toggle: move |_| { view.set(Edit::default()); open.toggle(); },
            on_close: move |_| { view.set(Edit::default()); open.set(false); },
            on_select: move |id: String| {
                if directory_locked(&app.peek()) { return; }
                request(id);
            },
            reports: snapshot.projects.error.iter().cloned().collect::<Vec<_>>(),
            refreshing: busy,
            footer: rsx! {
                Div { class: "composer-project-actions border-t border-kanto-border pt-1",
                    // The wide popup has no explanation footers; its rows say enough.
                    if !wide && snapshot.chat.selected_chat>0 { p {class:"px-2 py-1 text-xs text-kanto-muted","Choosing a project moves this chat."} }
                    if !wide && attached { p { class: "px-2 py-1 text-xs text-kanto-muted", "Remove attachments before switching directories." } }
                    if !wide && catalog(&snapshot).is_empty() { NoProjects { on_create: move |_| open_create(app) } }
                    Button { r#type: "button", class: "composer-project-action", onclick: move |_| {
                        view.set(Edit::default());
                        open.set(false);
                        app.with_mut(|state| {
                            state.projects.directory_activity.composition(false);
                            state.ui.active_modal = Some(ModalView::OpenDirectory);
                        });
                    },
                        if wide { crate::components::shared::icons::IconPlus {} }
                        if wide { "Open folder…" } else { "Open directory…" }
                    }
                }
            },
        }
    }
}

fn open_directory(mut app: Signal<AppState>, mounted: Signal<()>) {
    let state = app.peek();
    let creating = state.ui.active_modal == Some(ModalView::CreateProject);
    if (!creating && state.ui.active_modal != Some(ModalView::OpenDirectory))
        || mounted.try_peek().is_err()
        || directory_locked(&state)
        || state.projects.directory_activity.composing
        || state.projects.directory_path.trim().is_empty()
        || state.projects.directory_path.trim().len() > 4096
        || (creating
            && (state.projects.directory_title.trim().is_empty()
                || state.projects.directory_title.trim().len() > 256))
    {
        return;
    }
    let path = state.projects.directory_path.clone();
    let target = if creating {
        ProjectTarget::Create {
            title: state.projects.directory_title.clone(),
            path,
        }
    } else {
        ProjectTarget::Directory(path)
    };
    let edit = state.projects.directory_activity.edit.clone();
    drop(state);
    submit(app, Intent::Open(target), move || {
        if mounted.try_peek().is_ok() {
            app.with_mut(|state| finish_directory(state, &edit));
        }
    });
}

fn finish_directory(state: &mut AppState, edit: &Edit) {
    if matches!(
        state.ui.active_modal,
        Some(ModalView::OpenDirectory | ModalView::CreateProject)
    ) && state.projects.directory_activity.accepts(edit)
    {
        state.projects.directory_path.clear();
        state.projects.directory_title.clear();
        state.projects.directory_activity.edited();
        state.ui.active_modal = None;
    }
}

/// Rendered by the root modal layer, outside composer clipping/animation.
#[component]
pub(crate) fn OpenDirectoryModal(mut app: Signal<AppState>, on_close: EventHandler<()>) -> Element {
    let mounted = use_signal(|| ());
    let state = app.read();
    let busy = state.projects.pending.is_some();
    let creating = state.ui.active_modal == Some(ModalView::CreateProject);
    let heading = if creating {
        "Create project"
    } else {
        "Open directory"
    };
    let disabled = directory_locked(&state)
        || state.projects.directory_activity.composing
        || state.projects.directory_path.trim().is_empty()
        || state.projects.directory_path.trim().len() > 4096
        || (creating
            && (state.projects.directory_title.trim().is_empty()
                || state.projects.directory_title.trim().len() > 256));
    let action = "kanto-button";
    rsx! {
        Div {
            class: "kanto-dialog project-dialog",
            role: "dialog", aria_label: heading, aria_modal: "true", aria_busy: busy.to_string(),
            onclick: move |event: MouseEvent| event.stop_propagation(),
            h2 { class: "kanto-dialog-title", "{heading}" }
            p { class: "mb-3 mt-1 text-xs text-kanto-muted", "Folder on the selected machine" }
            if creating && state.projects.directory_title.trim().len() > 256 {
                p { role: "alert", class: "text-xs text-kanto-danger", "Project name must be 1–256 bytes." }
            }
            if state.projects.directory_path.trim().len() > 4096 {
                p { role: "alert", class: "text-xs text-kanto-danger", "Project directory exceeds 4096 bytes." }
            }

            if creating {
                Input {
                    class: "kanto-field mb-2",
                    autofocus: true, aria_label: "Project name", placeholder: "Project name", value: "{state.projects.directory_title}",
                    oninput: move |event: FormEvent| app.with_mut(|state| { state.projects.directory_title = event.value(); state.projects.directory_activity.edited(); }),
                    oncompositionstart: move |_| app.write().projects.directory_activity.composition(true),
                    oncompositionend: move |_| app.write().projects.directory_activity.composition(false),
                }
            }
            Input {
                class: "kanto-field",
                aria_label: "Project directory", placeholder: "/absolute/directory", autofocus: !creating,
                value: "{state.projects.directory_path}",
                oninput: move |event: FormEvent| app.with_mut(|state| {
                    state.projects.directory_path = event.value();
                    state.projects.directory_activity.edited();
                }),
                oncompositionstart: move |_| app.write().projects.directory_activity.composition(true),
                oncompositionend: move |_| app.write().projects.directory_activity.composition(false),
                onkeydown: move |event: KeyboardEvent| if super::draft::submit_key(&event) {
                    event.prevent_default();
                    event.stop_propagation();
                    open_directory(app, mounted);
                },
            }
            if !state.chat.attachments.is_empty() || state.chat.attachment_uploads > 0 {
                p { class: "mt-3 text-sm text-kanto-muted", "Remove attachments before switching directories." }
            }
            if let Some(error) = &state.projects.error {
                p { class: "mt-3 text-sm text-kanto-danger", role: "alert", "{error}" }
            }
            Div { class: "kanto-dialog-actions",
                Button { r#type: "button", class: "{action} text-kanto-muted hover:bg-kanto-hover", title: "Refresh folders", disabled: busy,
                    onclick: move |_| submit(app, Intent::Refresh, || {}), "Refresh" }
                Button { r#type: "button", class: "{action} hover:bg-kanto-hover", onclick: move |_| on_close.call(()), "Cancel" }
                Button { r#type: "button", class: "{action} min-w-20 bg-kanto-primary text-kanto-canvas hover:opacity-90",
                    disabled, onclick: move |_| open_directory(app, mounted), if creating { "Create project" } else { "Open" } }
            }
        }
    }
}

/// Opens the create-project form for callers without a sidebar handler.
pub(crate) fn open_create(mut app: Signal<AppState>) {
    app.with_mut(|state| {
        state.projects.directory_activity.composition(false);
        state.ui.active_modal = Some(ModalView::CreateProject);
    });
}

/// The empty project list: one plain sentence and the action that fills it.
#[component]
pub(crate) fn NoProjects(on_create: EventHandler<()>) -> Element {
    rsx! {
        Div { class: "flex flex-col items-start gap-2 px-2 py-3 text-xs text-kanto-muted",
            p { class: "m-0", "No projects yet. Create one to group chats that share a folder." }
            Button { r#type: "button", class: "kanto-button", onclick: move |_| on_create.call(()), "Create project" }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::session::Connection;
    use kanto_client::connection::ClientError;

    #[test]
    fn empty_wide_picker_keeps_choices_and_folder_action_without_creation_help() {
        fn fixture() -> Element {
            let app = use_signal(|| {
                let mut state = AppState::default();
                state.runtime.picker = Some(RuntimePickerView::Project);
                state
            });
            rsx! { ProjectPicker { app } }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        for _ in 0..3 {
            dom.render_immediate_to_vec();
        }
        let html = dioxus::ssr::render(&dom);
        assert!(html.contains("Let the agent pick"));
        assert!(html.contains("Open folder…"));
        assert_eq!(html.matches("composer-project-actions").count(), 1);
        assert!(!html.contains("<p ") && !html.contains("<p>"));
        assert!(!html.contains("Create project"));
        assert!(!html.contains("kanto-button"));
    }

    #[test]
    fn create_project_uses_compact_form_and_keeps_validation() {
        fn fixture() -> Element {
            let app = use_signal(|| {
                let mut state = AppState::default();
                state.ui.active_modal = Some(ModalView::CreateProject);
                state
            });
            rsx! { OpenDirectoryModal { app, on_close: |_| {} } }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(html.contains("kanto-dialog project-dialog"));
        assert!(html.contains("aria-label=\"Create project\""));
        assert_eq!(html.matches("class=\"kanto-field").count(), 2);
        assert!(html.contains("aria-label=\"Project name\""));
        assert!(html.contains("aria-label=\"Project directory\""));
        assert!(html.contains("Folder on the selected machine"));
        assert!(html.contains("disabled"));
        assert!(!html.contains("Refresh directories"));
    }

    #[test]
    fn a_closed_directory_form_cannot_dispatch_work() {
        fn fixture() -> Element {
            let app = use_signal(|| {
                let mut state = AppState::default();
                state.projects.directory_path = "/retained".into();
                state
            });
            let mounted = use_signal(|| ());
            use_context_provider(|| Connection {
                endpoint: Err(ClientError::Unauthorized),
                owner: dioxus::core::current_scope_id(),
                run_observer: Default::default(),
            });
            use_hook(move || {
                open_directory(app, mounted);
                assert!(app.peek().projects.pending.is_none());
                assert_eq!(app.peek().projects.directory_path, "/retained");
            });
            rsx! {}
        }
        VirtualDom::new(fixture).rebuild_in_place();
    }

    #[test]
    fn directory_form_is_rendered_by_the_root_modal_layer() {
        fn fixture() -> Element {
            let app = use_signal(|| {
                let mut state = AppState::default();
                state.ui.active_modal = Some(ModalView::OpenDirectory);
                state
            });
            rsx! {
                crate::components::shared::modals::ModalLayer {
                    app, on_open_modal: |_| {}, on_close: |_| {}, on_load_chat: |_| {},
                }
            }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(html.contains("kanto-search-overlay fixed inset-0"));
        assert!(!html.contains("backdrop-filter"));
        assert!(html
            .split('>')
            .any(|tag| tag.contains("role=\"dialog\"")
                && tag.contains("aria-label=\"Open directory\"")));
        assert!(html.contains("aria-label=\"Project directory\""));
        assert!(html.contains("Folder on the selected machine"));
        assert!(!html.contains("<details"));
    }

    #[test]
    fn directory_ack_only_closes_its_unchanged_open_form() {
        for case in [
            "unchanged",
            "edited",
            "equal",
            "composing",
            "closed",
            "reopened",
        ] {
            let mut state = AppState::default();
            state.ui.active_modal = Some(ModalView::OpenDirectory);
            state.projects.directory_path = "/submitted".into();
            let edit = state.projects.directory_activity.edit.clone();
            match case {
                "edited" => {
                    state.projects.directory_path = "/newer".into();
                    state.projects.directory_activity.edited();
                }
                "equal" => state.projects.directory_activity.edited(),
                "composing" => state.projects.directory_activity.composition(true),
                "closed" => state.ui.active_modal = None,
                "reopened" => state.projects.directory_activity.composition(false),
                _ => {}
            }
            let before = state.clone();
            finish_directory(&mut state, &edit);
            if case == "unchanged" {
                assert!(state.projects.directory_path.is_empty());
                assert!(state.ui.active_modal.is_none());
            } else {
                assert!(state == before, "Late acknowledgment changed {case} form");
            }
        }
    }

    #[test]
    fn directory_selection_is_locked_for_uploads_and_composition() {
        let mut state = AppState::default();
        assert!(!directory_locked(&state));
        state.chat.attachment_uploads = 1;
        assert!(directory_locked(&state));
        state.chat.attachment_uploads = 0;
        state.chat.draft_activity.composition(true);
        assert!(directory_locked(&state));
        state.chat.draft_activity.composition(false);
        state.projects.pending = Some(Edit::default());
        assert!(directory_locked(&state));
        state.projects.pending = None;
        state.chat.loading_chat = true;
        assert!(directory_locked(&state));
    }

    #[test]
    fn composer_and_sidebar_share_saved_projects_and_directory_identity() {
        let mut state = AppState::default();
        state
            .projects
            .items
            .push(crate::features::projects::state::SidebarItem {
                id: 7,
                title: "d".into(),
                location: Some("~/dev".into()),
                directory_id: None,
            });
        assert_eq!(catalog(&state)[0].title, "d");
        assert_eq!(options(&state)[1].label, "d");
        assert_eq!(options(&state)[1].value, key(&catalog(&state)[0]));
        state.chat.pinned_project_id = Some(7);
        assert_eq!(selected_label(&state), "d");
        assert!(
            !selection_ready(&state),
            "A label must not silently use another directory"
        );
        state
            .projects
            .registered
            .push(kanto_contracts::projects::ProjectDirectory {
                id: "directory-id".into(),
                label: "dev".into(),
                path: "/projects/dev".into(),
                record_id: Some(7),
            });
        restore_chat_directory(&mut state);
        assert_eq!(state.projects.selected_id.as_deref(), Some("directory-id"));
        assert_eq!(selected_label(&state), "d");
        assert!(selection_ready(&state));
        assert_eq!(
            catalog(&state).len(),
            1,
            "Linked directory is not a second project"
        );
        state.projects.items.clear();
        assert_eq!(selected_label(&state), "Unavailable project");
        assert_eq!(state.chat.pinned_project_id, Some(7));
    }

    #[test]
    fn backend_auto_choice_updates_the_label_without_overriding_a_pending_user_choice() {
        let mut state = AppState::default();
        state.chat.selected_chat = 7;
        let selection = kanto_contracts::projects::ProjectSelection {
            record: Some(kanto_contracts::conversations::sessions::StoredProject {
                id: 9,
                title: "Chosen".into(),
                location: Some("/chosen".into()),
            }),
            directory: Some(kanto_contracts::projects::ProjectDirectory {
                id: "grant".into(),
                label: "chosen".into(),
                path: "/chosen".into(),
                record_id: Some(9),
            }),
        };
        apply_chat_snapshot(&mut state, selection.clone());
        assert_eq!(selected_label(&state), "Chosen");
        assert!(selection_ready(&state));
        assert_eq!(state.chat.pinned_project_id, Some(9));
        state.projects.pending = Some(Edit::default());
        apply_chat_snapshot(
            &mut state,
            kanto_contracts::projects::ProjectSelection {
                record: None,
                directory: None,
            },
        );
        assert_eq!(selected_label(&state), "Chosen");
    }

    #[test]
    fn home_paths_read_as_tilde() {
        assert_eq!(
            super::home_relative("/home/ana/projects/kanto"),
            "~/projects/kanto"
        );
        assert_eq!(super::home_relative("/Users/ana/work"), "~/work");
        assert_eq!(super::home_relative("/root/lab"), "~/lab");
        assert_eq!(super::home_relative("/home/ana"), "/home/ana");
        assert_eq!(super::home_relative("/srv/data"), "/srv/data");
        assert_eq!(
            super::home_relative("Directory required"),
            "Directory required"
        );
    }

    #[test]
    fn default_directory_does_not_double_as_a_project_pin() {
        let state = AppState::default();
        let choices = options(&state);
        assert_eq!(choices.len(), 1);
        assert!(choices[0].value.is_empty());
        assert_eq!(choices[0].label, "Auto");
        assert!(choices[0].detail.contains("private working folder"));
    }
}

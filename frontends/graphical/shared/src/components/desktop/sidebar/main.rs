//! The wide sidebar: New chat, Search and Scheduled; a Bots | Projects | Chats
//! switcher over three sliding views; and a footer with the machine row,
//! Dashboard and Settings. Sizes and colours follow the design mock in
//! `sidebar.css`. Lists load on open and at the existing refresh points.
use crate::components::shared::sidebar::browse::{PageStatus, PagedChatList, ProjectPreview};
use crate::components::shared::sidebar::tabs::{
    panel_inert, SidebarTabs, SidebarTrack, PANEL_CLASS,
};
use crate::components::shared::sidebar::{DropArea, OrganizationStatus, ReorderList, WideRows};
use crate::features::conversations::browse::use_pages;
use crate::features::conversations::organize::Target;
use crate::features::projects::state::SidebarItem;
use crate::models::AppState;
use crate::models::ModalView;
use crate::models::SidebarMode;
use crate::primitives::controls::{Aside, Button, Div, Nav};
use dioxus::prelude::*;
use icons::Icon;
use kanto_contracts::conversations::browse::ChatGroup;
use kanto_frontend_shared::commands::shortcuts::ShortcutAction;

mod bots;
mod footer;
pub(crate) mod icons;
#[cfg(test)]
mod tests;

/// The key a shortcut is bound to, as the sidebar shows it.
fn shortcut(action: ShortcutAction) -> Option<String> {
    crate::features::shortcuts::effective()
        .label(action, crate::platform::input::shortcut_platform())
}

/// Unix seconds, ticking every 30 s so relative times stay current.
fn use_clock() -> Signal<i64> {
    let mut now = use_signal(crate::platform::clock::now_seconds);
    use_future(move || async move {
        loop {
            futures_timer::Delay::new(std::time::Duration::from_secs(30)).await;
            now.set(crate::platform::clock::now_seconds());
        }
    });
    now
}

#[component]
pub(crate) fn Sidebar(
    app: Signal<AppState>,
    active_modal: Option<ModalView>,
    projects: Vec<SidebarItem>,
    selected_chat: usize,
    selected_project: String,
    on_new_chat: EventHandler<()>,
    on_load_chat: EventHandler<usize>,
    on_open_modal: EventHandler<ModalView>,
    /// The main view's Dashboard switch; the narrow window has none.
    #[props(default)]
    dashboard: Option<Signal<bool>>,
) -> Element {
    let organizer = crate::features::conversations::organize::provide();
    let mut browsed = use_signal(|| None::<String>);
    let mut app = app;
    let connection = try_consume_context::<crate::features::session::Connection>();
    crate::features::bots::use_bots(app, connection.clone(), true);
    let now = use_clock();
    let attention = crate::features::attention::use_feed(app);
    use_context_provider(|| WideRows { now, attention });
    let mode = app.read().ui.sidebar_mode;
    let scheduled = app.read().ui.desktop_scheduled;
    let browsing = browsed().and_then(|key| {
        projects
            .iter()
            .find(|p| crate::features::projects::key(p) == key)
            .cloned()
    });
    let project_open = browsing.is_some();
    rsx! {
        style { dangerous_inner_html: include_str!("../shell.css") }
        style { dangerous_inner_html: include_str!("sidebar.css") }
        style { dangerous_inner_html: crate::components::shared::avatar::STYLE }
        Aside { id: "desktop-sidebar", tabindex: "0", aria_label: "Workspace navigation", class: "desktop-navigation",
            style: format!("width:{}px", crate::components::desktop::SIDEBAR_WIDTH),
            "data-sidebar-dragging": organizer.dragging().to_string(),
            Div { class: "sidebar-body",
                Nav { class: "sidebar-nav", aria_label: "Primary navigation",
                    Button { class: "nav-row new-chat", r#type: "button",
                        onclick: move |_| { app.write().ui.desktop_scheduled = false; on_new_chat.call(()); },
                        Icon { name: "edit" } "New chat"
                    }
                    Button { class: "nav-row", r#type: "button", onclick: move |_| on_open_modal.call(ModalView::Search),
                        Icon { name: "search" } "Search"
                        if let Some(keys) = shortcut(ShortcutAction::SearchChats) { kbd { "{keys}" } }
                    }
                    Button { class: if scheduled { "nav-row active" } else { "nav-row" }, r#type: "button", aria_pressed: scheduled.to_string(),
                        onclick: move |_| {
                            let open = !app.peek().ui.desktop_scheduled;
                            if open { if let Some(mut dashboard) = dashboard { dashboard.set(false); } }
                            app.write().ui.desktop_scheduled = open;
                        },
                        Icon { name: "calendar" } "Scheduled"
                    }
                }
                SidebarTabs { mode, desktop: true, on_select: move |next: SidebarMode| app.write().ui.sidebar_mode = next }
                OrganizationStatus {}
                SidebarTrack { mode,
                    Div { class: PANEL_CLASS, id: "sidebar-Bots", role: "tabpanel", aria_labelledby: "sidebar-tab-Bots", inert: panel_inert(mode, SidebarMode::Bots),
                        Div { class: "sidebar-pane-scroll",
                            bots::BotsPane { app, now, selected_chat, on_load_chat }
                        }
                    }
                    Div { class: PANEL_CLASS, id: "sidebar-Projects", role: "tabpanel", aria_labelledby: "sidebar-tab-Projects", inert: panel_inert(mode, SidebarMode::Projects),
                        // The overview and an opened project keep their own scroll positions.
                        crate::components::shared::sidebar::browse::RetainedList { class: "sidebar-project-page", hidden: project_open,
                            Div { class: "sidebar-pane-scroll", role: "region", aria_label: "Projects", tabindex: "0",
                                for project in projects.iter().cloned() {
                                    ProjectRow {
                                        key: "{crate::features::projects::key(&project)}",
                                        selected: selected_project == crate::features::projects::key(&project),
                                        on_open: { let key = crate::features::projects::key(&project); move |_| browsed.set(Some(key.clone())) },
                                        project, selected_chat, on_load_chat,
                                    }
                                }
                                Button { class: "nav-row sidebar-pane-action", r#type: "button", aria_label: "Create project",
                                    onclick: move |_| on_open_modal.call(ModalView::CreateProject),
                                    Icon { name: "plus" } "New project"
                                }
                                Button { class: "nav-row sidebar-pane-action", r#type: "button", aria_label: "Search projects",
                                    onclick: move |_| on_open_modal.call(ModalView::Projects),
                                    Icon { name: "search" } "Find a project"
                                    if let Some(keys) = shortcut(ShortcutAction::SearchProjects) { kbd { "{keys}" } }
                                }
                                RecentChats { selected_chat, on_load_chat }
                            }
                        }
                        if let Some(project) = browsing {
                            Div { key: "{project.id}", class: "sidebar-project-page", "data-project-id": "{project.id}",
                                Div { class: "sidebar-pane-heading sidebar-project-heading",
                                    Button { class: "sidebar-back", r#type: "button", aria_label: "All projects", title: "All projects",
                                        onclick: move |_| browsed.set(None),
                                        Icon { name: "back" } "Projects"
                                    }
                                    span { class: "sidebar-crumb-sep", aria_hidden: "true", "/" }
                                    DropArea { target: Target::Project(Some(project.id)), class: "sidebar-crumb",
                                        span { class: "ellipsis", title: "{project.title}", "{project.title}" }
                                    }
                                    if let Some(item) = project.directory_id.clone() {
                                    Button { class: "sidebar-project-settings", r#type: "button", aria_label: "Project settings",
                                        onclick: move |_| {
                                            dioxus::router::navigator().push(crate::routes::AppRoute::SettingsDetail {
                                                section: "projects".into(), item: item.clone(),
                                            });
                                        },
                                        Icon { name: "settings" }
                                    }
                                    }
                                }
                                if project.id > 0 {
                                    PagedChatList { group: ChatGroup::Project(project.id as i64), label: format!("Chats in {}", project.title),
                                        selected_chat, on_load_chat, empty_note: Some("No chats in this project yet.".to_owned()) }
                                }
                            }
                        }
                    }
                    Div { class: PANEL_CLASS, id: "sidebar-Chats", role: "tabpanel", aria_labelledby: "sidebar-tab-Chats", inert: panel_inert(mode, SidebarMode::Chats),
                        PagedChatList { group: ChatGroup::All, label: "Chats", selected_chat, on_load_chat }
                    }
                }
                footer::Footer { app, attention, dashboard, on_open_modal }
            }
        }
    }
}

/// One project in the overview: its 36px row, then its two newest chats.
#[component]
fn ProjectRow(
    project: SidebarItem,
    selected: bool,
    selected_chat: usize,
    on_open: EventHandler<()>,
    on_load_chat: EventHandler<usize>,
) -> Element {
    rsx! {
        Div { class: "project-branch", role: "group", aria_label: "Project {project.title}", "data-project-id": "{project.id}",
            Div { class: "project-branch-row",
                DropArea { target: Target::Project(Some(project.id)), class: "project-branch-drop",
                    Button { class: if selected { "project-branch-heading selected" } else { "project-branch-heading" }, r#type: "button",
                        title: "{project.title}", onclick: move |_| on_open.call(()),
                        Icon { name: "folder" }
                        span { class: "ellipsis", "{project.title}" }
                    }
                }
            }
            if project.id > 0 {
                ProjectPreview { project_id: project.id, selected_chat, on_load_chat }
            }
        }
    }
}

/// Chats outside any project, under the project list; nothing when there are none.
#[component]
fn RecentChats(selected_chat: usize, on_load_chat: EventHandler<usize>) -> Element {
    let pager = use_pages(ChatGroup::Unassigned, String::new(), Some(40));
    let state = pager.snapshot(&ChatGroup::Unassigned, "");
    rsx! {
        Div { onmounted: move |event| pager.mount(event),
            if !state.rows.is_empty() {
                Div { class: "sidebar-recent-label", "Recent chats" }
                Div { class: "sidebar-chat-list", role: "group", aria_label: "Recent chats",
                    ReorderList { rows: state.rows, selected_chat, on_load_chat, group: None, revision: state.revision }
                }
            }
            PageStatus { pager }
        }
    }
}

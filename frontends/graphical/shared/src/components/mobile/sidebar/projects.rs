//! The drawer's Projects list: up to four projects, each a bold name beside a
//! folder with its two newest chats stepped in under it, then New project and
//! Find a project. Tapping a project opens its page over the lists.
use crate::components::desktop::sidebar::icons::Icon;
use crate::components::shared::sidebar::browse::{LoadingRows, ProjectPreview};
use crate::components::shared::sidebar::{DragScroll, DropArea};
use crate::features::conversations::organize::Target;
use crate::features::projects::state::SidebarItem;
use crate::primitives::controls::{Button, Div};
use dioxus::prelude::*;

/// The overview shows this many projects; Find a project lists every one.
const SHOWN: usize = 4;

#[component]
pub(super) fn ProjectsPane(
    projects: Vec<SidebarItem>,
    loading: bool,
    selected_chat: usize,
    on_load_chat: EventHandler<usize>,
    on_open: EventHandler<SidebarItem>,
    on_create: EventHandler<()>,
    on_find: EventHandler<()>,
) -> Element {
    rsx! {
        DragScroll { class: "sidebar-pane-scroll", role: "region", aria_label: "Projects",
            if loading && projects.is_empty() { LoadingRows {} }
            for project in projects.into_iter().take(SHOWN) {
                ProjectRow {
                    key: "{crate::features::projects::key(&project)}",
                    on_open: { let project = project.clone(); move |_| on_open.call(project.clone()) },
                    project, selected_chat, on_load_chat,
                }
            }
            Button { class: "nav-row sidebar-pane-action", r#type: "button", aria_label: "Create project",
                onclick: move |_| on_create.call(()),
                Icon { name: "plus" } "New project"
            }
            Button { class: "nav-row sidebar-pane-action", r#type: "button", aria_label: "Search projects",
                onclick: move |_| on_find.call(()),
                Icon { name: "search" } "Find a project"
            }
        }
    }
}

/// One project: its row, then its two newest chats. A registered directory
/// without a project id has no chats to page.
#[component]
fn ProjectRow(
    project: SidebarItem,
    selected_chat: usize,
    on_open: EventHandler<()>,
    on_load_chat: EventHandler<usize>,
) -> Element {
    rsx! {
        Div { class: "project-branch", role: "group", aria_label: "Project {project.title}", "data-project-id": "{project.id}",
            DropArea { target: Target::Project(Some(project.id)),
                Button { class: "project-branch-heading", r#type: "button", title: "{project.title}",
                    onclick: move |_| on_open.call(()),
                    Icon { name: "folder" }
                    span { class: "ellipsis", "{project.title}" }
                }
            }
            if project.id > 0 {
                ProjectPreview { project_id: project.id, selected_chat, on_load_chat }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: usize, title: &str) -> SidebarItem {
        SidebarItem {
            directory_id: (id == 0).then(|| "directory".into()),
            id,
            title: title.into(),
            location: None,
        }
    }

    fn render(projects: Vec<SidebarItem>, loading: bool) -> String {
        fn fixture(props: (Vec<SidebarItem>, bool)) -> Element {
            use_context_provider(|| Signal::new(crate::models::AppState::default()));
            rsx! { ProjectsPane {
                projects: props.0, loading: props.1, selected_chat: 0, on_load_chat: |_| {},
                on_open: |_| {}, on_create: |_| {}, on_find: |_| {},
            } }
        }
        let mut dom = VirtualDom::new_with_props(fixture, (projects, loading));
        dom.rebuild_in_place();
        dioxus::ssr::render(&dom)
    }

    #[test]
    fn overview_shows_four_projects_then_the_quiet_actions() {
        let projects = (1..=6)
            .map(|id| item(id, &format!("Project {id}")))
            .collect();
        let html = render(projects, false);
        assert_eq!(html.matches("class=\"project-branch\"").count(), 4);
        assert!(!html.contains("Project 5") && !html.contains("Project 6"));
        let create = html.find("aria-label=\"Create project\"").unwrap();
        let find = html.find("aria-label=\"Search projects\"").unwrap();
        assert!(html.find("Project 4").unwrap() < create && create < find);
        assert!(html.contains("New project") && html.contains("Find a project"));
        for absent in ["Show all", "No projects"] {
            assert!(!html.contains(absent), "{absent}");
        }
    }

    #[test]
    fn a_registered_directory_mounts_no_chat_pager() {
        let html = render(vec![item(0, "Registered directory")], false);
        assert!(html.contains("Project Registered directory"));
        assert!(!html.contains("sidebar-reorder-list"), "{html}");
        assert!(!html.contains("Loading navigation"), "{html}");
    }

    #[test]
    fn loading_shows_placeholder_rows_until_projects_arrive() {
        assert!(render(vec![], true).contains("Loading navigation"));
        assert!(!render(vec![], false).contains("Loading navigation"));
    }
}

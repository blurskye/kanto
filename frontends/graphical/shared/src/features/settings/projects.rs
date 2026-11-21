//! Settings › Projects on the wide layout: this machine's projects. Each opens as
//! its own page (`Projects / kanto`) with its folder, the bots that may use it and
//! the other pages that hold something for it.
use super::kit::{use_detail, DetailPage, SkCard, SkPage, SkRow, SkSection, SkSeg};
use crate::features::{run_view, settings_services::RequestOwner};
use crate::models::AppState;
use crate::primitives::controls::{Button, Input};
use dioxus::prelude::*;
use kanto_client::{
    connection::ClientError, projects::ProjectConnection, skills::SkillsConnection,
};
use kanto_contracts::bots::{Bot, BotProjects, CopyMethod, GrantMode};
use kanto_contracts::projects::{
    ProjectDirectory, RenameProject, SaveProjectBotCopyMethod, SavedProjectIdentity,
};
use kanto_contracts::skills::{SkillListingScope, SkillScope};

/// Pages a project's page links to.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum ProjectLink {
    Secrets,
    Hooks,
    Skills,
    Schedules,
    /// A bot's own page, by its id.
    Bot,
}

#[component]
pub(crate) fn DesktopProjectsPanel(app: Signal<AppState>, active: bool) -> Element {
    let detail = use_detail();
    let connection = try_consume_context::<crate::features::session::Connection>();
    crate::features::bots::use_bots(app, connection, active);
    let navigator = use_navigator();
    rsx! {
        ProjectsView { app, item: detail.item().filter(|_| active),
            on_open: move |id: String| detail.open(id),
            on_link: move |(link, id): (ProjectLink, String)| open_link(app, navigator, link, id) }
    }
}

fn open_link(
    mut app: Signal<AppState>,
    navigator: dioxus::router::Navigator,
    link: ProjectLink,
    id: String,
) {
    use crate::routes::AppRoute;
    let section = match link {
        ProjectLink::Schedules => {
            app.write().ui.desktop_scheduled = true;
            navigator.push(AppRoute::Chat {});
            return;
        }
        ProjectLink::Bot => {
            navigator.push(AppRoute::SettingsDetail {
                section: "bots".into(),
                item: id,
            });
            return;
        }
        ProjectLink::Secrets => "secrets",
        ProjectLink::Hooks => "hooks",
        ProjectLink::Skills => "skills",
    };
    navigator.push(AppRoute::SettingsSection {
        section: section.into(),
    });
}

/// The list and, when one is open, the project's page over it.
#[component]
pub(super) fn ProjectsView(
    app: Signal<AppState>,
    item: Option<String>,
    on_open: EventHandler<String>,
    on_link: EventHandler<(ProjectLink, String)>,
) -> Element {
    let state = app.read();
    let projects = state
        .projects
        .registered
        .iter()
        .cloned()
        .map(|project| {
            let title = project
                .record_id
                .and_then(|id| {
                    state
                        .projects
                        .items
                        .iter()
                        .find(|item| item.id == id as usize)
                })
                .map(|record| record.title.clone())
                .unwrap_or_else(|| project.label.clone());
            (project, title)
        })
        .collect::<Vec<_>>();
    let open = item.and_then(|id| {
        projects
            .iter()
            .find(|(project, _)| project.id == id)
            .cloned()
    });
    let bots = open
        .as_ref()
        .map(|(project, _)| with_access(&state.bots.items, &project.id))
        .unwrap_or_default();
    drop(state);
    rsx! {
        style { dangerous_inner_html: super::MACHINE_DATA_STYLE }
        SkPage { label: "Projects",
            SkSection { title: "Projects",
                div { class: "sk-card",
                    for (project, title) in projects {
                        SkRow { key: "{project.id}", title, meta: project.path.clone(), icon: "folder",
                            onclick: { let id = project.id.clone(); move |_| on_open.call(id.clone()) } }
                    }
                    if app.read().projects.registered.is_empty() { div { class: "sk-empty", "No projects" } }
                }
            }
        }
        if let Some((project, title)) = open {
            ProjectPage { key: "{project.id}", app, project, title, bots, on_link }
        }
    }
}

/// Bots that may use the project, and whether they work in it live or on a copy.
pub(super) fn with_access(bots: &[Bot], project: &str) -> Vec<(Bot, GrantMode)> {
    bots.iter()
        .filter_map(|bot| {
            let mode = match &bot.projects {
                BotProjects::All { copy } => Some(if *copy {
                    GrantMode::Copy
                } else {
                    GrantMode::Live
                }),
                BotProjects::Some(grants) => grants
                    .iter()
                    .find(|grant| grant.project_id == project)
                    .map(|grant| grant.mode),
            };
            mode.map(|mode| (bot.clone(), mode))
        })
        .collect()
}

#[component]
fn ProjectPage(
    mut app: Signal<AppState>,
    project: ProjectDirectory,
    title: String,
    bots: Vec<(Bot, GrantMode)>,
    on_link: EventHandler<(ProjectLink, String)>,
) -> Element {
    let owner = use_hook(move || RequestOwner::runtime(run_view::capture(app)));
    let identity = project.record_id.map(|project_id| SavedProjectIdentity {
        project_id,
        directory_id: project.id.clone(),
    });
    let initial = title.clone();
    let mut name = use_signal(move || initial);
    let mut pending = use_signal(|| false);
    let mut error = use_signal(|| None::<&'static str>);
    let mut copy = use_signal(|| None::<Option<CopyMethod>>);
    let mut copy_pending = use_signal(|| false);
    let mut copy_error = use_signal(|| false);
    let mut skills = use_signal(|| None::<usize>);
    let reader = owner.clone();
    let project_id = project.id.clone();
    let copy_id = identity.clone();
    use_effect(move || {
        let owner = reader.clone();
        let id = project_id.clone();
        let copy_id = copy_id.clone();
        spawn(async move {
            if owner.revalidate().await.is_err() {
                return;
            }
            let Ok(endpoint) = owner.endpoint() else {
                return;
            };
            if let Some(identity) = copy_id {
                if let Ok(saved) = endpoint.project_bot_copy_method(identity).await {
                    if owner.current() {
                        copy.set(Some(saved.method));
                    }
                }
            }
            let mut request = SkillListingScope::Project(id).first_page();
            let mut count = 0;
            loop {
                let Ok(page) = endpoint.list_skills(request.clone()).await else {
                    return;
                };
                if !owner.current() {
                    return;
                }
                count += page
                    .entries
                    .iter()
                    .filter(|skill| skill.target.scope == SkillScope::Project)
                    .count();
                let Some(cursor) = page.next_cursor else {
                    break;
                };
                if request.cursor.as_ref() == Some(&cursor) {
                    return;
                }
                request.cursor = Some(cursor);
            }
            skills.set(Some(count));
        });
    });
    let saved_name = title.clone();
    let can_edit = identity.is_some() && owner.current();
    let dirty = name().trim() != saved_name;
    let copy_owner = owner.clone();
    let save_id = identity.clone();
    let save = move |_| {
        let Some(project) = save_id.clone() else {
            return;
        };
        let title = name.peek().trim().to_owned();
        if pending() || title.is_empty() || title == saved_name {
            return;
        }
        let request = RenameProject {
            project,
            title,
            expected_title: saved_name.clone(),
        };
        let owner = owner.clone();
        pending.set(true);
        error.set(None);
        spawn(async move {
            let result = async {
                owner.revalidate().await?;
                owner.endpoint()?.rename_project(request).await
            }
            .await;
            if !owner.current() {
                return;
            }
            pending.set(false);
            match result {
                Ok(selection) => {
                    if let Some(record) = selection.record {
                        name.set(record.title.clone());
                        let mut state = app.write();
                        if let Some(item) = state
                            .projects
                            .items
                            .iter_mut()
                            .find(|item| item.id == record.id as usize)
                        {
                            item.title = record.title;
                        } else {
                            state.projects.items.push(
                                crate::features::projects::state::sidebar_project_from_store(
                                    record,
                                ),
                            );
                        }
                    }
                }
                Err(e) if e.definitely_rejected() || matches!(e, ClientError::Conflict) => {
                    error.set(Some("Couldn't save the name. Try again."))
                }
                Err(_) => error.set(Some("Couldn't confirm the new name.")),
            }
        });
    };
    let label = title.clone();
    let default_method = app.read().preferences.bots.copy_method;
    let id = project.id.clone();
    let link = move |link: ProjectLink| {
        let id = id.clone();
        EventHandler::new(move |_| on_link.call((link, id.clone())))
    };
    rsx! {
        DetailPage { title: title.clone(),
            footer: can_edit.then(|| rsx! {
                span { class: "grow" }
                if let Some(message) = error() { p { class: "sk-alert", role: "alert", "{message}" } }
                Button { r#type: "button", class: "sk-btn", disabled: pending(), onclick: move |_| { name.set(label.clone()); error.set(None); }, "Cancel" }
                Button { r#type: "button", class: "sk-btn primary", disabled: pending() || !dirty || name().trim().is_empty(), onclick: save,
                    if pending() { "Saving…" } else { "Save" } }
            }),
            SkSection { title: "Project",
                SkCard {
                    SkRow { title: "Name", end: rsx! {
                        if can_edit {
                            Input { class: "sk-input", aria_label: "Name", value: name(), disabled: pending(), maxlength: "256",
                                oninput: move |event: FormEvent| { name.set(event.value()); error.set(None); } }
                        } else { span { class: "sk-value", "{title}" } }
                    } }
                    SkRow { title: "Folder", end: rsx! { span { class: "sk-value mono", title: project.path.clone(), "{project.path}" } } }
                }
            }
            if let (Some(identity), Some(method)) = (identity, copy()) {
                SkSection { title: "Bot copies",
                    SkCard {
                        SkRow { title: "Copies made as", meta: format!("Bot default: {}", copy_label(default_method)),
                            end: rsx! { SkSeg { label: "Copies made as", labels: vec!["Use bot default", "Git worktree", "Plain copy"],
                                selected: Some(match method { None => 0, Some(CopyMethod::Worktree) => 1, Some(CopyMethod::PlainCopy) => 2 }),
                                disabled: copy_pending() || !can_edit,
                                on_change: move |index| {
                                    let method = match index { 1 => Some(CopyMethod::Worktree), 2 => Some(CopyMethod::PlainCopy), _ => None };
                                    if copy_pending() { return; }
                                    let request = SaveProjectBotCopyMethod { project: identity.clone(), expected_method: copy().flatten(), method };
                                    let owner = copy_owner.clone();
                                    copy_pending.set(true);
                                    copy_error.set(false);
                                    spawn(async move {
                                        let result = async {
                                            owner.revalidate().await?;
                                            owner.endpoint()?.save_project_bot_copy_method(request).await
                                        }.await;
                                        if !owner.current() { return; }
                                        copy_pending.set(false);
                                        match result {
                                            Ok(saved) => copy.set(Some(saved.method)),
                                            Err(_) => copy_error.set(true),
                                        }
                                    });
                                } } }
                        }
                        if copy_error() { p { class: "sk-alert", role: "alert", "Couldn't confirm how copies are made." } }
                    }
                }
            }
            SkSection { title: "Bots with access",
                div { class: "sk-card",
                    for (bot, mode) in bots.iter().cloned() {
                        SkRow { key: "{bot.id}", title: bot.name.clone(), icon: "bot",
                            onclick: { let bot = bot.id.clone(); move |_| on_link.call((ProjectLink::Bot, bot.clone())) },
                            end: rsx! { span { class: "sk-chip", if mode == GrantMode::Live { "Live" } else { "Copy" } } } }
                    }
                    if bots.is_empty() { div { class: "sk-empty", "No bots" } }
                }
            }
            SkSection { title: "Also for this project",
                SkCard {
                    SkRow { title: "Secrets", icon: "key", onclick: link(ProjectLink::Secrets) }
                    SkRow { title: "Hooks", icon: "bolt", onclick: link(ProjectLink::Hooks) }
                    SkRow { title: "Skills", meta: skills().map(|n| if n == 1 { "1 skill".to_owned() } else { format!("{n} skills") }).unwrap_or_default(), icon: "book", onclick: link(ProjectLink::Skills) }
                    SkRow { title: "Schedules", icon: "calendar", onclick: link(ProjectLink::Schedules) }
                }
            }
        }
    }
}

fn copy_label(method: CopyMethod) -> &'static str {
    match method {
        CopyMethod::Worktree => "Git worktree",
        CopyMethod::PlainCopy => "Plain copy",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_contracts::bots::ProjectGrant;

    fn project(id: &str, label: &str, path: &str) -> ProjectDirectory {
        ProjectDirectory {
            id: id.into(),
            label: label.into(),
            path: path.into(),
            record_id: None,
        }
    }

    fn bot(id: &str, name: &str, projects: BotProjects) -> Bot {
        Bot {
            id: id.into(),
            name: name.into(),
            icon: String::new(),
            avatar_seed: String::new(),
            instructions: String::new(),
            agent_id: String::new(),
            model_selection: None,
            provider: String::new(),
            model: String::new(),
            thinking_variant: String::new(),
            engine: Default::default(),
            ask_first: Default::default(),
            secrets: Vec::new(),
            projects,
            revision: 0,
            created_at: 0,
        }
    }

    fn render(item: Option<String>) -> String {
        fn scene(item: Option<String>) -> Element {
            let app = use_signal(|| {
                let mut s = AppState::default();
                s.projects.registered = vec![
                    project("p-kanto", "kanto", "/home/me/dev/kanto"),
                    project("p-site", "website", "/home/me/dev/site"),
                ];
                s.bots.items = vec![
                    bot(
                        "b-live",
                        "Reviewer",
                        BotProjects::Some(vec![ProjectGrant {
                            project_id: "p-kanto".into(),
                            mode: GrantMode::Live,
                        }]),
                    ),
                    bot("b-all", "Janitor", BotProjects::All { copy: true }),
                    bot("b-none", "Elsewhere", BotProjects::Some(vec![])),
                ];
                s
            });
            rsx! { ProjectsView { app, item, on_open: |_| {}, on_link: |_| {} } }
        }
        let mut dom = VirtualDom::new_with_props(scene, item);
        dom.rebuild_in_place();
        dioxus::ssr::render(&dom)
    }

    #[test]
    fn projects_list_rows_show_name_and_folder() {
        let html = render(None);
        for text in [
            "kanto",
            "/home/me/dev/kanto",
            "website",
            "/home/me/dev/site",
        ] {
            assert!(html.contains(text), "missing {text}: {html}");
        }
        assert!(!html.contains("Bots with access"), "{html}");
        assert!(!html.contains("<select"), "{html}");
    }

    #[test]
    fn projects_detail_shows_folder_bots_with_access_and_links() {
        let html = render(Some("p-kanto".into()));
        for text in [
            "Bots with access",
            "Reviewer",
            "Live",
            "Janitor",
            "Copy",
            "Also for this project",
            "Secrets",
            "Hooks",
            "Skills",
            "Schedules",
        ] {
            assert!(html.contains(text), "missing {text}: {html}");
        }
        assert!(!html.contains("Elsewhere"), "{html}");
        // An unknown id shows the list only.
        assert!(!render(Some("gone".into())).contains("Bots with access"));
    }

    #[test]
    fn projects_detail_route_parses_as_a_project_page() {
        use super::super::catalog::DesktopPage;
        let mut nav = super::super::Navigation::new("", false);
        nav.route("projects", true, false, Some("p-kanto".into()));
        assert_eq!(nav.page, DesktopPage::Projects);
        assert_eq!(nav.item.as_deref(), Some("p-kanto"));
        match "/settings/projects/p-kanto".parse::<crate::routes::AppRoute>() {
            Ok(crate::routes::AppRoute::SettingsDetail { section, item }) => {
                assert_eq!((section.as_str(), item.as_str()), ("projects", "p-kanto"))
            }
            _ => panic!("/settings/projects/p-kanto did not parse as a project page"),
        }
    }
}

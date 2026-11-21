//! The Skills page: what is installed (globally, in this project, or both), and
//! installing from a git URL or a folder after a preview.
use super::scope_label;
use crate::features::settings::kit::SkSwitch;
use crate::{
    features::{
        dialogs::ConfirmSettingsActionDialog,
        run_view, session,
        settings::{catalog::SettingsScope, ownership::PanelOwner},
    },
    models::AppState,
    primitives::controls::{Button, Div, Input, Section},
};
use dioxus::prelude::*;
use kanto_client::{connection::ClientError, skills::SkillsConnection};
use kanto_contracts::skills::*;

#[derive(Clone)]
pub(super) enum Change {
    Enable(SetSkillEnabled),
    Install(InstallSkill),
    Update(SkillTarget),
    Remove(SkillTarget),
    Transfer(TransferSkill),
}

pub(super) async fn apply(endpoint: &session::Endpoint, change: Change) -> Result<(), ClientError> {
    match change {
        Change::Enable(request) => endpoint.set_skill_enabled(request).await,
        Change::Install(request) => endpoint.install_skill(request).await,
        Change::Update(target) => endpoint.update_skill(target).await,
        Change::Remove(target) => endpoint.remove_skill(target).await,
        Change::Transfer(request) => endpoint.transfer_skill(request).await,
    }
}

fn badge(skill: &SkillView) -> &'static str {
    let personal = skill.copies.iter().any(|c| c.scope == SkillScope::Personal);
    let project = skill.copies.iter().any(|c| c.scope == SkillScope::Project);
    match (personal, project) {
        (true, true) => "Both",
        (false, true) => scope_label(SkillScope::Project),
        _ => scope_label(SkillScope::Personal),
    }
}

fn other(scope: SkillScope) -> SkillScope {
    match scope {
        SkillScope::Personal => SkillScope::Project,
        SkillScope::Project => SkillScope::Personal,
    }
}

#[component]
pub(crate) fn SkillsSettingsPanel(
    app: Signal<AppState>,
    #[props(default = true)] active: bool,
) -> Element {
    session::provide();
    let mut skills = use_signal(|| None::<Vec<SkillView>>);
    let mut previews = use_signal(|| None::<(String, Vec<SkillPreview>)>);
    let mut source_text = use_signal(String::new);
    let mut error = use_signal(|| None::<String>);
    let mut notice = use_signal(|| None::<String>);
    let mut pending = use_signal(|| false);
    let mut refresh = use_signal(|| 0u64);
    let mut removing = use_signal(|| None::<SkillTarget>);
    let mut install_menu = use_signal(|| None::<String>);
    let project = use_memo(move || app.read().projects.selected_id.clone());
    let project_label = use_memo(move || {
        let state = app.read();
        let id = state.projects.selected_id.as_ref()?;
        state
            .projects
            .registered
            .iter()
            .find(|directory| &directory.id == id)
            .map(|directory| directory.label.clone())
    });

    use_effect(use_reactive!(|active| {
        let _ = refresh();
        let project = project();
        if !active {
            return;
        }
        let source = run_view::capture(app);
        let owner = PanelOwner::capture(app, SettingsScope::Project);
        spawn(async move {
            let result = match source.owner_endpoint() {
                Ok(endpoint) => {
                    let scope =
                        project.map_or(SkillListingScope::Personal, SkillListingScope::Project);
                    endpoint
                        .list_skills(scope.first_page())
                        .await
                        .map(SkillListingPage::into_skill_views)
                }
                Err(error) => Err(error),
            };
            if !owner.current(&app.peek(), SettingsScope::Project) {
                return;
            }
            match result {
                Ok(list) => {
                    skills.set(Some(list));
                    error.set(None);
                }
                Err(e) => {
                    skills.set(None);
                    error.set(Some(e.to_string()));
                }
            }
        });
    }));

    let mut run = move |change: Change, done: &'static str| {
        if pending() {
            return;
        }
        let source = run_view::capture(app);
        let owner = PanelOwner::capture(app, SettingsScope::Project);
        pending.set(true);
        error.set(None);
        notice.set(None);
        spawn(async move {
            let result = match source.endpoint() {
                Ok(endpoint) => apply(endpoint, change).await,
                Err(e) => Err(e),
            };
            pending.set(false);
            if !owner.current(&app.peek(), SettingsScope::Project) {
                return;
            }
            match result {
                Ok(()) => {
                    notice.set(Some(done.to_owned()));
                    refresh += 1;
                }
                Err(e) => error.set(Some(e.to_string())),
            }
        });
    };

    let mut preview = move || {
        let text = source_text().trim().to_owned();
        if text.is_empty() || pending() {
            return;
        }
        let source = run_view::capture(app);
        let owner = PanelOwner::capture(app, SettingsScope::Project);
        pending.set(true);
        error.set(None);
        notice.set(None);
        previews.set(None);
        spawn(async move {
            let result = match source.endpoint() {
                Ok(endpoint) => {
                    endpoint
                        .preview_skills(SkillSource {
                            source: text.clone(),
                        })
                        .await
                }
                Err(e) => Err(e),
            };
            pending.set(false);
            if !owner.current(&app.peek(), SettingsScope::Project) {
                return;
            }
            match result {
                Ok(found) => previews.set(Some((text, found))),
                Err(e) => error.set(Some(e.to_string())),
            }
        });
    };

    let busy = pending();
    let project_id = project();
    let has_project = project_id.is_some();
    let target = move |name: &str, scope: SkillScope| SkillTarget {
        name: name.to_owned(),
        scope,
        project_directory_id: project(),
    };

    rsx! {
        Section { class: "grid gap-4", aria_label: "Skills", inert: if active { None } else { Some("") }, aria_hidden: (!active).to_string(),
            if let Some(label) = project_label() {
                p { class: "m-0 text-xs text-kanto-secondary", "Project: {label}" }
            } else {
                p { class: "m-0 text-xs text-kanto-muted", "No project is open, so only your own skills are shown. Open a project to see and install its skills." }
            }
            if let Some(message) = error() { p { role: "alert", class: "m-0 text-xs text-kanto-danger", "{message}" } }
            if let Some(message) = notice() { p { role: "status", class: "m-0 text-xs text-kanto-secondary", "{message}" } }

            h3 { class: "m-0 text-sm font-semibold", "Installed" }
            if let Some(list) = skills() {
                if list.is_empty() { p { class: "m-0 text-xs text-kanto-muted", "No skills are installed yet." } }
                for skill in list {
                    Div { key: "{skill.name}", class: "kanto-setting-row border-b border-kanto-border max-[620px]:items-start",
                        Div { class: "min-w-0 flex-1",
                            Div { class: "flex flex-wrap items-center gap-2 text-[13px] font-medium text-kanto-primary",
                                span { "{skill.name}" }
                                span { class: "rounded border border-kanto-border px-1.5 text-[10px] font-normal text-kanto-secondary", {badge(&skill)} }
                            }
                            Div { class: "mt-0.5 max-w-[64ch] text-[11px] leading-[1.45] text-kanto-muted", "{skill.description}" }
                            if skill.copies.len() > 1 {
                                Div { class: "mt-0.5 text-[11px] text-kanto-muted", "Both places have this skill. The project copy is the one agents use." }
                            }
                            for copy in skill.copies.clone() {
                                details { key: "{copy.path}", class: "mt-1 text-[11px]",
                                    summary { class: "cursor-pointer text-kanto-secondary", {scope_label(copy.scope)} " copy" }
                                    Div { class: "break-all py-1 text-kanto-muted", "{copy.path}" }
                                    Div { class: "flex flex-wrap gap-2 py-1",
                                        if copy.updatable {
                                            Button { class: "kanto-button", disabled: busy,
                                                onclick: { let t = target(&skill.name, copy.scope); move |_| run(Change::Update(t.clone()), "Updated.") },
                                                "Update"
                                            }
                                        }
                                        if !skill.copies.iter().any(|c| c.scope == other(copy.scope)) && (copy.scope == SkillScope::Project || has_project) {
                                            Button { class: "kanto-button", disabled: busy,
                                                onclick: { let name = skill.name.clone(); let scope = copy.scope; move |_| run(Change::Transfer(TransferSkill { name: name.clone(), from: scope, to: other(scope), project_directory_id: project(), remove_original: false }), "Copied.") },
                                                "Copy to " {scope_label(other(copy.scope))}
                                            }
                                            Button { class: "kanto-button", disabled: busy,
                                                onclick: { let name = skill.name.clone(); let scope = copy.scope; move |_| run(Change::Transfer(TransferSkill { name: name.clone(), from: scope, to: other(scope), project_directory_id: project(), remove_original: true }), "Moved.") },
                                                "Move to " {scope_label(other(copy.scope))}
                                            }
                                        }
                                        Button { class: "kanto-button text-kanto-danger", disabled: busy,
                                            onclick: { let t = target(&skill.name, copy.scope); move |_| removing.set(Some(t.clone())) },
                                            "Remove…"
                                        }
                                    }
                                }
                            }
                        }
                        SkSwitch { label: format!("Enable {}", skill.name), value: skill.enabled, disabled: busy,
                            on_change: { let name = skill.name.clone(); move |enabled| run(Change::Enable(SetSkillEnabled { name: name.clone(), enabled }), "Saved.") } }
                    }
                }
            }

            h3 { class: "m-0 mt-2 text-sm font-semibold", "Install a skill" }
            p { class: "m-0 text-xs text-kanto-muted", "Paste a git URL or the full path of a folder on this machine, then preview what it contains." }
            Div { class: "flex flex-wrap gap-2",
                Input { class: "kanto-input min-w-0 flex-1", aria_label: "Skill source", placeholder: "https://github.com/owner/skills.git or /path/to/folder", value: source_text(), disabled: busy,
                    oninput: move |e: FormEvent| source_text.set(e.value()),
                    onkeydown: move |e: KeyboardEvent| if e.key() == Key::Enter { preview() } }
                Button { class: "kanto-button", disabled: busy || source_text().trim().is_empty(), onclick: move |_| preview(), "Preview" }
            }
            if let Some((origin, found)) = previews() {
                for item in found {
                    Section { key: "{item.name}", class: "grid gap-2 rounded-lg border border-kanto-border p-3", aria_label: "Preview of {item.name}",
                        Div { class: "text-[13px] font-medium text-kanto-primary", "{item.name}" }
                        Div { class: "text-xs text-kanto-secondary", "{item.description}" }
                        if item.has_scripts {
                            p { class: "m-0 text-[11px] text-kanto-warning", "Includes scripts or other non-text files. Installing only copies them; an agent runs them only when a chat lets it." }
                        }
                        details {
                            summary { class: "cursor-pointer text-[11px] text-kanto-secondary", "{item.total_files} files and instructions" }
                            if item.total_files > item.files.len() {
                                p { class: "text-[11px] text-kanto-warning", "Showing the first {item.files.len()} files; installation copies all {item.total_files}." }
                            }
                            ul { class: "m-0 list-none p-0 text-[11px] text-kanto-muted",
                                for file in item.files.iter() { li { key: "{file.path}", "{file.path} · {file.bytes} bytes" } }
                            }
                            pre { class: "m-0 mt-2 max-h-60 overflow-auto whitespace-pre-wrap text-[11px] text-kanto-secondary", "{item.instructions}" }
                        }
                        Div { class: "relative flex items-center gap-px",
                            Button { class: "kanto-button rounded-r-none", disabled: busy,
                                onclick: { let (origin, name) = (origin.clone(), item.name.clone()); move |_| {
                                    previews.set(None);
                                    let (scope, project_directory_id, done) = if has_project { (SkillScope::Project, project(), "Installed in this project.") } else { (SkillScope::Personal, None, "Installed globally.") };
                                    run(Change::Install(InstallSkill { source: origin.clone(), name: name.clone(), scope, project_directory_id }), done)
                                } },
                                if has_project { "Install in this project" } else { "Install globally" }
                            }
                            Button { class: "kanto-button rounded-l-none", disabled: busy, aria_label: "More install choices", aria_haspopup: "menu", aria_expanded: install_menu().as_deref() == Some(item.name.as_str()),
                                onclick: { let name = item.name.clone(); move |_| install_menu.set(if install_menu().as_deref() == Some(name.as_str()) { None } else { Some(name.clone()) }) },
                                "▾"
                            }
                            if install_menu().as_deref() == Some(item.name.as_str()) {
                                Div { role: "menu", class: "absolute left-0 top-full z-10 mt-1 grid min-w-64 gap-1 rounded-lg border border-kanto-border bg-kanto-raised p-1",
                                    Button { role: "menuitem", class: "kanto-button text-left", disabled: busy,
                                        onclick: { let (origin, name) = (origin.clone(), item.name.clone()); move |_| { install_menu.set(None); previews.set(None); run(Change::Install(InstallSkill { source: origin.clone(), name: name.clone(), scope: SkillScope::Personal, project_directory_id: None }), "Installed globally.") } },
                                        {scope_label(SkillScope::Personal)}
                                    }
                                    Button { role: "menuitem", class: "kanto-button text-left", disabled: busy || !has_project,
                                        onclick: { let (origin, name) = (origin.clone(), item.name.clone()); move |_| { install_menu.set(None); previews.set(None); run(Change::Install(InstallSkill { source: origin.clone(), name: name.clone(), scope: SkillScope::Project, project_directory_id: project() }), "Installed in this project.") } },
                                        if has_project { "This project, shared through git" } else { "This project (open a project first)" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            crate::primitives::motion::Presented { open: removing().is_some(),
            if let Some(t) = removing() {
                ConfirmSettingsActionDialog {
                    title: format!("Remove {}?", t.name),
                    description: format!("Deletes the {} copy's folder. Other copies stay. This cannot be undone.", scope_label(t.scope).to_lowercase()),
                    action: "Remove".to_owned(),
                    on_cancel: move |_| removing.set(None),
                    on_confirm: move |_| { run(Change::Remove(t.clone()), "Removed."); removing.set(None); },
                }
            }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(scopes: &[SkillScope]) -> SkillView {
        SkillView {
            name: "x".into(),
            description: String::new(),
            enabled: true,
            copies: scopes
                .iter()
                .map(|scope| SkillCopy {
                    scope: *scope,
                    path: "/x".into(),
                    updatable: false,
                })
                .collect(),
        }
    }

    #[test]
    fn badges_say_where_a_skill_lives() {
        assert_eq!(badge(&view(&[SkillScope::Personal])), "Personal");
        assert_eq!(badge(&view(&[SkillScope::Project])), "This project");
        assert_eq!(
            badge(&view(&[SkillScope::Project, SkillScope::Personal])),
            "Both"
        );
        assert_eq!(other(SkillScope::Personal), SkillScope::Project);
    }

    fn page() -> Element {
        let app = use_signal(AppState::default);
        let owner = dioxus::core::current_scope_id();
        use_context_provider(|| session::Connection {
            endpoint: Err(ClientError::Offline),
            owner,
            run_observer: Default::default(),
        });
        rsx! { SkillsSettingsPanel { app } }
    }

    #[test]
    fn page_explains_install_sources_and_the_missing_project() {
        let mut dom = VirtualDom::new(page);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(html.contains("Install a skill"), "{html}");
        assert!(html.contains("git URL"), "{html}");
        assert!(html.contains("Open a project"), "{html}");
        assert!(!html.contains("Install globally"), "{html}");
    }
}

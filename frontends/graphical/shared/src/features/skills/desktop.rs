//! Wide Skills page: personal skills, then each project's, with a switch each.
//! A skill opens as its own page (`settings/skills/<name>`) listing its copies,
//! each with Update, Copy or move, and Remove. Install reads a git URL or a
//! folder first and shows what it holds.
use super::scope_label as skill_scope_label;
use super::settings::{apply, Change};
use crate::{
    components::shared::dropdown::{Dropdown, DropdownOption},
    features::{
        dialogs::ConfirmSettingsActionDialog,
        run_view, session,
        settings::{
            catalog::SettingsScope,
            kit::{
                use_detail, DetailPage, MenuButton, MenuItem, MoreMenu, SkCard, SkIcon, SkRow,
                SkSwitch,
            },
            ownership::PanelOwner,
        },
        settings_controls::SettingsModal,
    },
    models::AppState,
    primitives::controls::{Button, Div, Input},
};
use dioxus::prelude::*;
use kanto_client::{connection::ClientError, skills::SkillsConnection};
use kanto_contracts::skills::*;

/// One skill folder: personal (`project` is None) or in one project.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Folder {
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) project: Option<String>,
    pub(crate) path: String,
    pub(crate) updatable: bool,
}

/// Every skill folder on the machine, and the names switched off.
#[derive(Clone, PartialEq, Default, Debug)]
pub(crate) struct Listing {
    pub(crate) folders: Vec<Folder>,
    pub(crate) disabled: Vec<String>,
}

impl Listing {
    /// Adds only the requested place's copies, since
    /// a project's listing repeats the personal ones.
    pub(crate) fn add(&mut self, views: Vec<SkillView>, project: Option<&str>) {
        for view in views {
            if !view.enabled && !self.disabled.contains(&view.name) {
                self.disabled.push(view.name.clone());
            }
            let wanted = if project.is_some() {
                SkillScope::Project
            } else {
                SkillScope::Personal
            };
            for copy in view.copies.into_iter().filter(|copy| copy.scope == wanted) {
                self.folders.push(Folder {
                    name: view.name.clone(),
                    description: view.description.clone(),
                    project: project.map(str::to_owned),
                    path: copy.path,
                    updatable: copy.updatable,
                });
            }
        }
        self.folders.sort_by(|a, b| a.name.cmp(&b.name));
    }
    fn enabled(&self, name: &str) -> bool {
        !self.disabled.iter().any(|entry| entry == name)
    }
    fn has(&self, name: &str, place: &Option<String>) -> bool {
        self.folders
            .iter()
            .any(|folder| folder.name == name && &folder.project == place)
    }
    /// A project copy wins over a personal one with the same name.
    pub(crate) fn overrides_personal(&self, folder: &Folder) -> bool {
        folder.project.is_some() && self.has(&folder.name, &None)
    }
    /// Copies move between personal and one project, never project to project.
    pub(crate) fn targets(
        &self,
        folder: &Folder,
        projects: &[(String, String)],
    ) -> Vec<DropdownOption> {
        if folder.project.is_some() {
            return if self.has(&folder.name, &None) {
                vec![]
            } else {
                vec![option("", skill_scope_label(SkillScope::Personal))]
            };
        }
        projects
            .iter()
            .filter(|(id, _)| !self.has(&folder.name, &Some(id.clone())))
            .map(|(id, label)| option(id, label))
            .collect()
    }
    fn description(&self, name: &str) -> String {
        let copies = || self.folders.iter().filter(|folder| folder.name == name);
        copies()
            .find(|folder| folder.project.is_none())
            .or_else(|| copies().next())
            .map(|folder| folder.description.clone())
            .unwrap_or_default()
    }
}

fn option(value: &str, label: &str) -> DropdownOption {
    DropdownOption {
        value: value.to_owned(),
        label: label.to_owned(),
    }
}

/// A dropdown value: "" is personal, anything else a project id.
fn place(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_owned())
}

fn place_label(project: &Option<String>, projects: &[(String, String)]) -> String {
    match project {
        None => skill_scope_label(SkillScope::Personal).to_owned(),
        Some(id) => projects
            .iter()
            .find(|(entry, _)| entry == id)
            .map(|(_, label)| label.clone())
            .unwrap_or_else(|| id.clone()),
    }
}

fn scope(project: &Option<String>) -> SkillScope {
    if project.is_some() {
        SkillScope::Project
    } else {
        SkillScope::Personal
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Source {
    Git,
    Folder,
}

/// What a typed source looks like: an https or ssh git URL, or a full path.
pub(crate) fn source_kind(text: &str) -> Option<Source> {
    let text = text.trim();
    if ["https://", "ssh://", "git@"]
        .iter()
        .any(|start| text.starts_with(start))
    {
        return (!text.contains(char::is_whitespace)).then_some(Source::Git);
    }
    let bytes = text.as_bytes();
    let drive = bytes.len() > 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    (text.starts_with('/') || drive).then_some(Source::Folder)
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    let kb = bytes as f64 / 1024.0;
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..10240 => format!("{kb:.1} KB"),
        10240..1048576 => format!("{kb:.0} KB"),
        _ => format!("{:.1} MB", kb / 1024.0),
    }
}

async fn load(endpoint: &session::Endpoint, projects: Vec<String>) -> Result<Listing, ClientError> {
    let mut listing = Listing::default();
    let personal = endpoint
        .list_skills(SkillListingScope::Personal.first_page())
        .await?;
    listing.add(personal.into_skill_views(), None);
    for id in projects {
        let page = endpoint
            .list_skills(SkillListingScope::Project(id.clone()).first_page())
            .await?;
        listing.add(page.into_skill_views(), Some(&id));
    }
    Ok(listing)
}

/// Sends one change; on success reloads the list and runs `done`.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Ops {
    app: Signal<AppState>,
    pending: Signal<bool>,
    error: Signal<Option<String>>,
    refresh: Signal<u64>,
}
impl Ops {
    fn run(self, change: Change, done: impl FnOnce() + 'static) {
        let Self {
            app,
            mut pending,
            mut error,
            mut refresh,
        } = self;
        if *pending.peek() {
            return;
        }
        let source = run_view::capture(app);
        let owner = PanelOwner::capture(app, SettingsScope::Machine);
        pending.set(true);
        error.set(None);
        spawn(async move {
            let result = match source.endpoint() {
                Ok(endpoint) => apply(endpoint, change).await,
                Err(e) => Err(e),
            };
            pending.set(false);
            if !owner.current(&app.peek(), SettingsScope::Machine) {
                return;
            }
            match result {
                Ok(()) => {
                    done();
                    refresh += 1;
                }
                Err(e) => error.set(Some(e.to_string())),
            }
        });
    }
    fn busy(&self) -> bool {
        (self.pending)()
    }
}

fn projects_of(app: Signal<AppState>) -> Vec<(String, String)> {
    app.read()
        .projects
        .registered
        .iter()
        .map(|project| (project.id.clone(), project.label.clone()))
        .collect()
}

#[component]
pub(crate) fn DesktopSkills(app: Signal<AppState>, active: bool) -> Element {
    session::provide();
    let mut listing = use_signal(|| None::<Result<Listing, String>>);
    let refresh = use_signal(|| 0u64);
    let ids = use_memo(move || {
        app.read()
            .projects
            .registered
            .iter()
            .map(|project| project.id.clone())
            .collect::<Vec<_>>()
    });
    use_effect(use_reactive!(|active| {
        let _ = refresh();
        let ids = ids();
        if !active {
            return;
        }
        let source = run_view::capture(app);
        let owner = PanelOwner::capture(app, SettingsScope::Machine);
        spawn(async move {
            let result = match source.endpoint() {
                Ok(endpoint) => load(endpoint, ids).await,
                Err(e) => Err(e),
            };
            if owner.current(&app.peek(), SettingsScope::Machine) {
                listing.set(Some(result.map_err(|e| e.to_string())));
            }
        });
    }));
    let detail = use_detail();
    rsx! {
        style { dangerous_inner_html: crate::features::permissions_settings::TOOLS_CSS }
        SkillsView { app, listing, refresh, item: detail.item(),
            on_open: move |name: String| detail.open(name),
            on_close: move |_| detail.close() }
    }
}

/// The list, or one skill's page when `item` names it.
#[component]
pub(crate) fn SkillsView(
    app: Signal<AppState>,
    listing: Signal<Option<Result<Listing, String>>>,
    refresh: Signal<u64>,
    item: Option<String>,
    on_open: EventHandler<String>,
    on_close: EventHandler<()>,
) -> Element {
    let pending = use_signal(|| false);
    let error = use_signal(|| None::<String>);
    let ops = Ops {
        app,
        pending,
        error,
        refresh,
    };
    let mut filter = use_signal(String::new);
    let mut installing = use_signal(|| None::<Source>);
    let projects = projects_of(app);
    let mut refresh = refresh;
    let state = listing();
    let list = match state {
        None => {
            return rsx! { section { class: "sk-page", aria_label: "Skills", div { class: "sk-empty", "Loading…" } } }
        }
        Some(Err(message)) => {
            return rsx! {
                section { class: "sk-page", aria_label: "Skills",
                    p { class: "sk-alert", role: "alert", "Couldn't load skills. {message}" }
                    div { Button { r#type: "button", class: "sk-btn", onclick: move |_| refresh += 1, "Reload" } }
                }
            }
        }
        Some(Ok(list)) => list,
    };
    let alert = error().map(|message| rsx! { p { class: "sk-alert", role: "alert", "{message}" } });
    if let Some(name) = item {
        return rsx! { SkillDetail { key: "{name}", name, listing: list, projects, ops, error: error(), on_close } };
    }
    let chosen = filter();
    let mut groups = vec![(
        None::<String>,
        skill_scope_label(SkillScope::Personal).to_owned(),
    )];
    groups.extend(
        projects
            .iter()
            .filter(|(id, _)| chosen.is_empty() || *id == chosen)
            .map(|(id, label)| (Some(id.clone()), label.clone())),
    );
    let groups: Vec<_> = groups
        .into_iter()
        .map(|(project, label)| {
            let rows: Vec<Folder> = list
                .folders
                .iter()
                .filter(|folder| folder.project == project)
                .cloned()
                .collect();
            (project, label, rows)
        })
        .filter(|(project, _, rows)| project.is_none() || !rows.is_empty() || !chosen.is_empty())
        .collect();
    let mut filters = vec![option("", "All projects")];
    filters.extend(projects.iter().map(|(id, label)| option(id, label)));
    let busy = ops.busy();
    rsx! {
        section { class: "sk-page", aria_label: "Skills",
            {alert}
            for (index, (project, label, rows)) in groups.into_iter().enumerate() {
                section { key: "{project:?}", aria_label: label.clone(),
                    Div { class: "sk-section-head",
                        h2 { "{label}" }
                        if index == 0 {
                            div { class: "sk-toolbar",
                                div { class: "sks-filter",
                                    Dropdown { aria_label: "Show skills for", value: chosen.clone(), options: filters.clone(), on_change: move |value: String| filter.set(value) }
                                }
                                MenuButton { label: "Install",
                                    items: vec![
                                        MenuItem { value: "git".into(), label: "From git URL…".into(), icon: None },
                                        MenuItem { value: "folder".into(), label: "From folder…".into(), icon: None },
                                    ],
                                    on_pick: move |value: String| installing.set(Some(if value == "git" { Source::Git } else { Source::Folder })) }
                            }
                        }
                    }
                    SkCard {
                        if rows.is_empty() { div { class: "sk-empty", "No skills" } }
                        for folder in rows {
                            SkRow { key: "{folder.path}", title: folder.name.clone(), meta: folder.description.clone(),
                                onclick: { let name = folder.name.clone(); move |_| on_open.call(name.clone()) },
                                end: rsx! {
                                    if list.overrides_personal(&folder) { span { class: "sk-chip", "Overrides global" } }
                                    SkSwitch { label: format!("Turn {} on or off", folder.name), value: list.enabled(&folder.name), disabled: busy,
                                        on_change: { let name = folder.name.clone(); move |enabled: bool| ops.run(Change::Enable(SetSkillEnabled { name: name.clone(), enabled }), || {}) } }
                                } }
                        }
                    }
                }
            }
        }
        if let Some(kind) = installing() {
            SkillInstall { kind, to: chosen.clone(), listing: list.clone(), projects: projects.clone(), ops, on_close: move |_| installing.set(None) }
        }
    }
}

#[derive(Clone, PartialEq)]
struct Moving {
    folder: Folder,
    to: String,
    remove: bool,
}

/// `Skills / <name>`: the skill's switch, then each copy.
#[component]
fn SkillDetail(
    name: String,
    listing: Listing,
    projects: Vec<(String, String)>,
    ops: Ops,
    error: Option<String>,
    on_close: EventHandler<()>,
) -> Element {
    let mut moving = use_signal(|| None::<Moving>);
    let mut removing = use_signal(|| None::<Folder>);
    let mut updated = use_signal(Vec::<String>::new);
    let mut copies: Vec<Folder> = listing
        .folders
        .iter()
        .filter(|folder| folder.name == name)
        .cloned()
        .collect();
    copies.sort_by_key(|folder| {
        (
            folder.project.is_some(),
            place_label(&folder.project, &projects),
        )
    });
    if copies.is_empty() {
        return rsx! {
            DetailPage { title: name.clone(),
                div { class: "sk-empty", "This skill is no longer installed." }
            }
        };
    }
    let busy = ops.busy();
    let description = listing.description(&name);
    let count = copies.len();
    rsx! {
        DetailPage { title: name.clone(),
            if let Some(message) = error { p { class: "sk-alert", role: "alert", "{message}" } }
            section { aria_label: "Skill",
                SkCard {
                    SkRow { title: name.clone(), meta: description,
                        end: rsx! {
                            SkSwitch { label: format!("Turn {name} on or off"), value: listing.enabled(&name), disabled: busy,
                                on_change: { let name = name.clone(); move |enabled: bool| ops.run(Change::Enable(SetSkillEnabled { name: name.clone(), enabled }), || {}) } }
                        } }
                }
            }
            section { aria_label: "Copies",
                Div { class: "sk-section-head", h2 { "Copies" } }
                SkCard {
                    for folder in copies {
                        {
                            let label = place_label(&folder.project, &projects);
                            let targets = listing.targets(&folder, &projects);
                            let movable = !targets.is_empty();
                            let done = updated.read().contains(&folder.path);
                            let target = SkillTarget { name: name.clone(), scope: scope(&folder.project), project_directory_id: folder.project.clone() };
                            rsx! {
                                SkRow { key: "{folder.path}", title: label.clone(), meta: folder.path.clone(),
                                    icon: Some(if folder.project.is_none() { "users" } else { "folder" }.to_owned()),
                                    end: rsx! {
                                        if listing.overrides_personal(&folder) { span { class: "sk-chip", "Overrides global" } }
                                        if folder.updatable {
                                            Button { r#type: "button", class: "sk-btn", disabled: busy || done,
                                                onclick: { let path = folder.path.clone(); move |_| {
                                                    let path = path.clone();
                                                    ops.run(Change::Update(target.clone()), move || updated.write().push(path));
                                                } },
                                                if done { "Up to date" } else { "Update" }
                                            }
                                        }
                                        MoreMenu { label: format!("More for the {label} copy"), disabled: busy,
                                            items: vec![
                                                MenuItem { value: "move".into(), label: "Copy or move…".into(), icon: Some("copy".into()) },
                                                MenuItem { value: "remove".into(), label: "Remove".into(), icon: Some("trash".into()) },
                                            ],
                                            danger: "remove".to_owned(),
                                            off: if movable { vec![] } else { vec!["move".to_owned()] },
                                            on_pick: { let folder = folder.clone(); move |value: String| {
                                                if value == "remove" {
                                                    removing.set(Some(folder.clone()));
                                                } else if let Some(first) = targets.first() {
                                                    moving.set(Some(Moving { folder: folder.clone(), to: first.value.clone(), remove: false }));
                                                }
                                            } } }
                                    } }
                            }
                        }
                    }
                }
            }
        }
        if let Some(m) = moving() {
            {
                let targets = listing.targets(&m.folder, &projects);
                let verb = if m.remove { "Move" } else { "Copy" };
                let from = place_label(&m.folder.project, &projects);
                let request = {
                    let m = m.clone();
                    // Personal → project names the project; project → personal names where it came from.
                    let project = m.folder.project.clone().or_else(|| place(&m.to));
                    TransferSkill { name: name.clone(), from: scope(&m.folder.project), to: scope(&place(&m.to)), project_directory_id: project, remove_original: m.remove }
                };
                rsx! {
                    SettingsModal { title: format!("{verb} {name}"), open: true, on_close: move |_| if !busy { moving.set(None) },
                        footer: rsx! {
                            span { class: "settings-modal-grow" }
                            Button { r#type: "button", class: "sk-btn", disabled: busy, onclick: move |_| moving.set(None), "Cancel" }
                            Button { r#type: "button", class: "sk-btn primary", disabled: busy || targets.is_empty(),
                                onclick: move |_| ops.run(Change::Transfer(request.clone()), move || moving.set(None)), "{verb}" }
                        },
                        div { class: "sk-form",
                            label { class: "sk-field", span { "From" } Input { class: "sk-input", aria_label: "From", disabled: true, value: from } }
                            div { class: "sk-field", span { "To" }
                                Dropdown { aria_label: "To", value: m.to.clone(), options: targets.clone(),
                                    on_change: move |value: String| moving.with_mut(|m| if let Some(m) = m { m.to = value }) }
                            }
                            div { class: "sk-field", span { "Original" }
                                crate::features::settings::kit::SkSeg { label: "Original", labels: vec!["Keep", "Remove"], selected: Some(usize::from(m.remove)),
                                    on_change: move |index: usize| moving.with_mut(|m| if let Some(m) = m { m.remove = index == 1 }) }
                            }
                        }
                    }
                }
            }
        }
        crate::primitives::motion::Presented { open: removing().is_some(),
            if let Some(folder) = removing() {
                ConfirmSettingsActionDialog {
                    title: format!("Remove {name}?"),
                    description: format!("Deletes the {} copy.", place_label(&folder.project, &projects)),
                    action: "Remove".to_owned(),
                    on_cancel: move |_| removing.set(None),
                    on_confirm: {
                        let target = SkillTarget { name: name.clone(), scope: scope(&folder.project), project_directory_id: folder.project.clone() };
                        move |_| {
                            removing.set(None);
                            // Removing the last copy leaves nothing to show.
                            ops.run(Change::Remove(target.clone()), move || if count == 1 { on_close.call(()) });
                        }
                    },
                }
            }
        }
    }
}

/// Install from a git URL or a folder: preview what the source holds, pick one, install.
#[component]
fn SkillInstall(
    kind: Source,
    to: String,
    listing: Listing,
    projects: Vec<(String, String)>,
    ops: Ops,
    on_close: EventHandler<()>,
) -> Element {
    let mut source = use_signal(String::new);
    let mut found = use_signal(|| None::<(String, Vec<SkillPreview>)>);
    let mut picked = use_signal(String::new);
    let mut error = use_signal(|| None::<String>);
    let mut reading = use_signal(|| false);
    let mut to = use_signal(move || to);
    let git = kind == Source::Git;
    let field = if git { "Git URL" } else { "Folder" };
    let app = ops.app;
    let mut preview = move || {
        let text = source.peek().trim().to_owned();
        if text.is_empty() || *reading.peek() {
            return;
        }
        found.set(None);
        if source_kind(&text) != Some(kind) {
            error.set(Some(
                if git {
                    "Use an https or ssh git URL."
                } else {
                    "Use a full folder path."
                }
                .to_owned(),
            ));
            return;
        }
        error.set(None);
        reading.set(true);
        let endpoint = run_view::capture(app);
        let owner = PanelOwner::capture(app, SettingsScope::Machine);
        spawn(async move {
            let result = match endpoint.endpoint() {
                Ok(endpoint) => {
                    endpoint
                        .preview_skills(SkillSource {
                            source: text.clone(),
                        })
                        .await
                }
                Err(e) => Err(e),
            };
            reading.set(false);
            if !owner.current(&app.peek(), SettingsScope::Machine) {
                return;
            }
            match result {
                Ok(items) => {
                    picked.set(
                        items
                            .first()
                            .map(|item| item.name.clone())
                            .unwrap_or_default(),
                    );
                    found.set(Some((text, items)));
                }
                Err(e) => error.set(Some(e.to_string())),
            }
        });
    };
    let mut places = vec![option("", skill_scope_label(SkillScope::Personal))];
    places.extend(projects.iter().map(|(id, label)| option(id, label)));
    let target = place(&to());
    let installed = |name: &str| listing.has(name, &target);
    let found_now = found();
    let chosen = found_now
        .as_ref()
        .and_then(|(_, items)| items.iter().find(|item| item.name == picked()).cloned());
    let blocked = chosen.as_ref().is_none_or(|item| installed(&item.name)) || ops.busy();
    let install = {
        let chosen = chosen.clone();
        let origin = found_now
            .as_ref()
            .map(|(origin, _)| origin.clone())
            .unwrap_or_default();
        let target = target.clone();
        move |_: MouseEvent| {
            let Some(item) = chosen.clone() else { return };
            ops.run(
                Change::Install(InstallSkill {
                    source: origin.clone(),
                    name: item.name,
                    scope: scope(&target),
                    project_directory_id: target.clone(),
                }),
                move || on_close.call(()),
            );
        }
    };
    rsx! {
        SettingsModal { title: if git { "Install from git URL" } else { "Install from folder" }, open: true, large: true, on_close: move |_| on_close.call(()),
            footer: rsx! {
                if found_now.is_some() {
                    div { class: "ski-to", span { "Install to" }
                        Dropdown { aria_label: "Install to", value: to(), options: places, on_change: move |value: String| to.set(value) }
                    }
                }
                span { class: "settings-modal-grow" }
                Button { r#type: "button", class: "sk-btn", onclick: move |_| on_close.call(()), "Cancel" }
                Button { r#type: "button", class: "sk-btn primary", disabled: blocked, onclick: install, "Install" }
            },
            div { class: "sk-form",
                div { class: "sk-field", span { "{field}" }
                    div { class: "sk-toolbar",
                        Input { class: "sk-input mono", aria_label: field, value: source(),
                            placeholder: if git { "https://github.com/owner/skills.git" } else { "/home/you/skills/my-skill" },
                            oninput: move |event: FormEvent| { source.set(event.value()); found.set(None); error.set(None); },
                            onkeydown: move |event: KeyboardEvent| if event.key() == Key::Enter { preview() } }
                        Button { r#type: "button", class: "sk-btn", disabled: source().trim().is_empty() || reading(), onclick: move |_| preview(),
                            if reading() { "Reading…" } else { "Preview" } }
                    }
                }
                if let Some(message) = error() { p { class: "sk-alert", role: "alert", "{message}" } }
                if let Some((_, items)) = found_now {
                    div { class: "sk-field",
                        span { {if items.len() == 1 { "Skill".to_owned() } else { format!("{} skills", items.len()) }} }
                        SkCard {
                            if items.is_empty() { div { class: "sk-empty", "No skills found" } }
                            for item in items {
                                SkRow { key: "{item.name}", title: item.name.clone(), meta: item.description.clone(),
                                    onclick: { let name = item.name.clone(); move |_| picked.set(name.clone()) },
                                    end: rsx! {
                                        if item.has_scripts { span { class: "sk-chip warn", "Has scripts" } }
                                        if installed(&item.name) { span { class: "sk-chip", "Installed" } }
                                        span { class: if picked() == item.name { "ski-pick on" } else { "ski-pick" },
                                            if picked() == item.name { SkIcon { name: "check", size: 15 } } }
                                    } }
                            }
                        }
                    }
                    if let Some(item) = chosen {
                        div { class: "sk-field", span { "Files · {item.total_files}" }
                            div { class: "sk-card ski-files",
                                for file in item.files.iter() {
                                    div { key: "{file.path}", class: "ski-file", span { class: "mono", "{file.path}" } small { {format_bytes(file.bytes)} } }
                                }
                                if item.total_files > item.files.len() {
                                    div { class: "ski-file ski-more", "{item.total_files - item.files.len()} more" }
                                }
                            }
                        }
                        div { class: "sk-field", span { "SKILL.md" } pre { class: "sk-code ski-instructions", "{item.instructions}" } }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(name: &str, enabled: bool, copies: &[(SkillScope, &str)]) -> SkillView {
        SkillView {
            name: name.into(),
            description: format!("{name} help"),
            enabled,
            copies: copies
                .iter()
                .map(|(scope, path)| SkillCopy {
                    scope: *scope,
                    path: (*path).into(),
                    updatable: true,
                })
                .collect(),
        }
    }

    fn sample() -> Listing {
        let mut listing = Listing::default();
        listing.add(
            vec![view(
                "pdf",
                true,
                &[(SkillScope::Personal, "/home/u/skills/pdf")],
            )],
            None,
        );
        // A project's listing repeats personal copies; only its own are kept.
        listing.add(
            vec![
                view(
                    "pdf",
                    true,
                    &[
                        (SkillScope::Project, "/p/.agents/skills/pdf"),
                        (SkillScope::Personal, "/home/u/skills/pdf"),
                    ],
                ),
                view(
                    "deploy",
                    false,
                    &[(SkillScope::Project, "/p/.agents/skills/deploy")],
                ),
            ],
            Some("p1"),
        );
        listing
    }

    fn render(item: Option<String>) -> String {
        fn scene(item: Option<String>) -> Element {
            let owner = dioxus::core::current_scope_id();
            use_context_provider(|| session::Connection {
                endpoint: Err(ClientError::Offline),
                owner,
                run_observer: Default::default(),
            });
            let app = use_signal(|| {
                let mut state = AppState::default();
                state.projects.registered = vec![kanto_contracts::projects::ProjectDirectory {
                    id: "p1".into(),
                    label: "Kanto".into(),
                    path: "/p".into(),
                    record_id: None,
                }];
                state
            });
            let listing = use_signal(|| Some(Ok(sample())));
            let refresh = use_signal(|| 0u64);
            rsx! { SkillsView { app, listing, refresh, item, on_open: move |_| {}, on_close: move |_| {} } }
        }
        let mut dom = VirtualDom::new_with_props(scene, item);
        dom.rebuild_in_place();
        dioxus::ssr::render(&dom)
    }

    #[test]
    fn listing_keeps_each_place_once_and_reads_switches_and_overrides() {
        let listing = sample();
        assert_eq!(listing.folders.len(), 3);
        assert!(!listing.enabled("deploy") && listing.enabled("pdf"));
        let project_pdf = listing
            .folders
            .iter()
            .find(|f| f.name == "pdf" && f.project.is_some())
            .unwrap();
        assert!(listing.overrides_personal(project_pdf));
        let projects = vec![
            ("p1".to_owned(), "Kanto".to_owned()),
            ("p2".to_owned(), "Site".to_owned()),
        ];
        // Both places already hold pdf: nothing to copy to except the other project.
        let personal_pdf = listing
            .folders
            .iter()
            .find(|f| f.name == "pdf" && f.project.is_none())
            .unwrap();
        let to: Vec<_> = listing
            .targets(personal_pdf, &projects)
            .into_iter()
            .map(|o| o.value)
            .collect();
        assert_eq!(to, vec!["p2".to_owned()]);
        assert!(listing.targets(project_pdf, &projects).is_empty());
        let deploy = listing.folders.iter().find(|f| f.name == "deploy").unwrap();
        assert_eq!(listing.targets(deploy, &projects)[0].label, "Personal");
    }

    #[test]
    fn sources_are_git_urls_or_full_paths() {
        assert_eq!(
            source_kind("https://github.com/anthropics/skills.git"),
            Some(Source::Git)
        );
        assert_eq!(source_kind("git@github.com:o/s.git"), Some(Source::Git));
        assert_eq!(source_kind("/home/me/skills/x"), Some(Source::Folder));
        assert_eq!(source_kind("C:\\skills\\x"), Some(Source::Folder));
        assert_eq!(source_kind("skills/x"), None);
        assert_eq!(format_bytes(900), "900 B");
        assert_eq!(format_bytes(9412), "9.2 KB");
        assert_eq!(format_bytes(168402), "164 KB");
    }

    #[test]
    fn skills_page_groups_personal_then_projects_with_switches() {
        let html = render(None);
        for text in [
            "Personal",
            "Kanto",
            "Show skills for",
            "Install",
            "pdf",
            "deploy",
            "Overrides global",
            "Turn deploy on or off",
        ] {
            assert!(html.contains(text), "missing {text}: {html}");
        }
        assert!(
            html.find("Personal").unwrap() < html.find("Kanto").unwrap(),
            "{html}"
        );
        assert!(!html.contains("<select"), "{html}");
        assert!(!html.contains("Loading"), "{html}");
    }

    #[test]
    fn a_skill_opens_as_its_own_page_listing_each_copy() {
        let html = render(Some("pdf".into()));
        for text in [
            "Copies",
            "/home/u/skills/pdf",
            "/p/.agents/skills/pdf",
            "Update",
            "More for the Kanto copy",
            "Turn pdf on or off",
        ] {
            assert!(html.contains(text), "missing {text}: {html}");
        }
        // The list is not drawn under the skill's page.
        assert!(!html.contains("Show skills for"), "{html}");
        assert!(render(Some("gone".into())).contains("This skill is no longer installed."));
    }

    #[test]
    fn skill_detail_route_opens_the_skills_page_with_the_item() {
        match "/settings/skills/pdf".parse::<crate::routes::AppRoute>() {
            Ok(crate::routes::AppRoute::SettingsDetail { section, item }) => {
                assert_eq!((section.as_str(), item.as_str()), ("skills", "pdf"));
            }
            _ => panic!("skill detail did not parse"),
        }
        let mut nav = crate::features::settings::Navigation::new("skills", true);
        nav.route("skills", true, false, Some("pdf".into()));
        assert_eq!(
            nav.page,
            crate::features::settings::catalog::DesktopPage::Skills
        );
        assert_eq!(nav.item.as_deref(), Some("pdf"));
    }
}

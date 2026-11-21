//! Skills in the terminal: the installed list, and install from a git URL or a
//! folder after a preview. Nothing is edited here, so the only thing that can
//! be unfinished is a request the machine has not answered yet.
use super::{
    request::{Action as PanelAction, Reply, Request},
    ResourceBlockers,
};
use crate::connection::Session;
use crate::tui::{editor::Editor, events::RequestOwner};
use crossterm::event::{Event, KeyCode, KeyModifiers};
use kanto_client::{
    connection::ClientError, projects::ProjectConnection, skills::SkillsConnection,
};
use kanto_contracts::projects::ProjectDirectory;
use kanto_contracts::skills::*;
use kanto_frontend_shared::presentation::skills::skill_scope_label;

mod mount;
mod render;
#[cfg(test)]
mod tests;
pub(super) use render::draw;
#[cfg(test)]
pub(super) use tests::dump_scene;

#[derive(Default)]
pub(in crate::tui) struct Owner {
    pub(super) visible: bool,
    project: Option<String>,
    projects: Vec<ProjectDirectory>,
    pending: Option<Pending>,
    loaded: bool,
    reread_before_change: bool,
    skills: Vec<SkillView>,
    all_projects: Vec<(String, Vec<SkillView>)>,
    selected: usize,
    mode: Mode,
    status: String,
}
#[derive(Default)]
enum Mode {
    #[default]
    List,
    Filter {
        index: usize,
    },
    Detail {
        scope: SkillScope,
    },
    /// Typing the git URL or folder to install from.
    Source(Editor),
    /// The skills found in a source and the chosen install destination.
    Choose {
        source: String,
        found: Vec<SkillPreview>,
        index: usize,
        destination: Option<String>,
    },
    Confirm(Operation),
}
type Pending = Request<Operation>;
type Action = PanelAction<Operation>;
#[derive(Clone)]
pub(in crate::tui) enum Operation {
    Load(Option<String>),
    Preview(String),
    Enable(SetSkillEnabled),
    Install(InstallSkill),
    Update(SkillTarget),
    Remove(SkillTarget),
    Transfer(TransferSkill),
}
pub(in crate::tui) type Job = Request<Operation>;
pub(in crate::tui) type Outcome = Reply<Data>;
pub(in crate::tui) enum Data {
    List(Vec<ProjectDirectory>, Vec<SkillView>),
    All(
        Vec<ProjectDirectory>,
        Vec<SkillView>,
        Vec<(String, Vec<SkillView>)>,
    ),
    Previews(String, Vec<SkillPreview>),
    Changed(&'static str),
}
impl Operation {
    fn read(&self) -> bool {
        matches!(self, Self::Load(_) | Self::Preview(_))
    }

    fn failure(&self) -> &'static str {
        match self {
            Self::Load(_) => "",
            Self::Preview(_) => "Couldn't open that source. Try again.",
            _ => "Couldn't change the skill. Try again.",
        }
    }
}
async fn list_all(
    connection: &impl SkillsConnection,
    scope: SkillListingScope,
) -> Result<Vec<SkillView>, ClientError> {
    let mut request = scope.first_page();
    let mut entries = Vec::new();
    loop {
        let page = connection.list_skills(request.clone()).await?;
        entries.extend(page.entries);
        match page.next_cursor {
            Some(cursor) => request.cursor = Some(cursor),
            None => {
                return Ok(SkillListingPage {
                    entries,
                    next_cursor: None,
                }
                .into_skill_views())
            }
        }
    }
}
impl Job {
    async fn read_or_change(&self) -> Result<Data, ClientError> {
        let connection = self.owner.session.connection();
        match self.operation.clone() {
            Operation::Load(project) => {
                let projects = connection.projects().await?;
                if let Some(project) = project {
                    if !projects.iter().any(|p| p.id == project) {
                        return Err(ClientError::Forbidden);
                    }
                    let skills = list_all(connection, SkillListingScope::Project(project)).await?;
                    Ok(Data::List(projects, skills))
                } else {
                    let personal = list_all(connection, SkillListingScope::Personal).await?;
                    let mut groups = Vec::with_capacity(projects.len());
                    for project in &projects {
                        let skills =
                            list_all(connection, SkillListingScope::Project(project.id.clone()))
                                .await?;
                        groups.push((project.id.clone(), skills));
                    }
                    Ok(Data::All(projects, personal, groups))
                }
            }
            Operation::Preview(source) => connection
                .preview_skills(SkillSource {
                    source: source.clone(),
                })
                .await
                .map(|found| Data::Previews(source, found)),
            Operation::Enable(request) => connection
                .set_skill_enabled(request)
                .await
                .map(|()| Data::Changed("Saved.")),
            Operation::Install(request) => connection
                .install_skill(request)
                .await
                .map(|()| Data::Changed("Installed.")),
            Operation::Update(target) => connection
                .update_skill(target)
                .await
                .map(|()| Data::Changed("Updated.")),
            Operation::Remove(target) => connection
                .remove_skill(target)
                .await
                .map(|()| Data::Changed("Removed.")),
            Operation::Transfer(request) => connection
                .transfer_skill(request)
                .await
                .map(|()| Data::Changed("Done.")),
        }
    }
    async fn execute(self) -> Outcome {
        let mut result = self.read_or_change().await;
        if matches!(self.operation, Operation::Load(_))
            && result.as_ref().is_err_and(|error| !super::refused(error))
        {
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            result = self.read_or_change().await;
        }
        Outcome {
            owner: self.owner,
            result,
        }
    }
}
fn other(scope: SkillScope) -> SkillScope {
    match scope {
        SkillScope::Personal => SkillScope::Project,
        SkillScope::Project => SkillScope::Personal,
    }
}
impl Owner {
    pub(in crate::tui) fn blockers(&self) -> ResourceBlockers {
        ResourceBlockers {
            dirty: false,
            live: false,
            pending_effect: self
                .pending
                .as_ref()
                .is_some_and(|pending| !pending.operation.read()),
        }
    }
    pub(super) fn search_on_slash(&self) -> bool {
        matches!(self.mode, Mode::List | Mode::Detail { .. })
    }

    pub(super) fn find(&mut self, query: &str) {
        if !query.is_empty() && matches!(self.mode, Mode::List) {
            if let Some(row) = self.rows().iter().position(|(skill, _, _)| {
                skill.name.to_lowercase().contains(query)
                    || skill.description.to_lowercase().contains(query)
            }) {
                self.selected = row;
                self.status.clear();
            }
        }
    }

    pub(super) fn shows_saved(&self) -> bool {
        self.loaded
            && matches!(self.mode, Mode::List | Mode::Detail { .. })
            && self.status.is_empty()
            && !self.blockers().pending_effect
    }

    pub(super) fn chrome(&self) -> (usize, usize) {
        let count = match &self.mode {
            Mode::Source(_) => 1,
            Mode::Choose { found, .. } => found.len(),
            Mode::Filter { .. } => self.projects.len() + 1,
            Mode::Detail { .. } => self
                .selected_skill()
                .map_or(0, |skill| skill.copies.len() + 1),
            _ => self.rows().len() + 1,
        };
        (count, 0)
    }

    fn filter_label(&self) -> &str {
        self.project
            .as_deref()
            .map_or("All projects", |project| self.project_label(project))
    }
    fn project(&self) -> Option<String> {
        self.project.clone()
    }
    fn begin(&mut self, owner: RequestOwner, operation: Operation) -> Result<Job, ClientError> {
        if self.pending.is_some() || (self.reread_before_change && !operation.read()) {
            return Err(ClientError::StaleContext);
        }
        self.pending = Some(Pending {
            owner: owner.clone(),
            operation: operation.clone(),
        });
        if !matches!(operation, Operation::Load(_)) {
            self.status.clear();
        }
        Ok(Job { owner, operation })
    }
    /// A read is valid only for the navigation that asked for it.
    pub(in crate::tui) fn invalidate_read(&mut self, session: &Session, selection: u64) {
        let expired = self
            .pending
            .as_ref()
            .is_some_and(|pending| pending.operation.read() && pending.expired(session, selection));
        if expired {
            self.pending = None;
        }
    }
    /// Returns true when the list should be read again.
    fn accept(&mut self, outcome: Outcome) -> bool {
        let Some(pending) = self.pending.take_if(|p| p.matches(&outcome.owner)) else {
            return false;
        };
        match outcome.result {
            Ok(Data::List(projects, skills)) => {
                let Operation::Load(project) = pending.operation else {
                    return false;
                };
                self.install_list(project, projects, skills, Vec::new());
            }
            Ok(Data::All(projects, personal, groups)) => {
                self.install_list(None, projects, personal, groups);
            }
            Ok(Data::Previews(source, found)) => {
                self.status = String::new();
                self.mode = Mode::Choose {
                    source,
                    found,
                    index: 0,
                    destination: None,
                };
            }
            Ok(Data::Changed(_)) => {
                self.status.clear();
                self.mode = Mode::List;
                return true;
            }
            Err(_) if matches!(pending.operation, Operation::Load(_)) => {}
            Err(error) if !pending.operation.read() && !super::refused(&error) => {
                self.reread_before_change = true;
                return true;
            }
            Err(_) => self.status = pending.operation.failure().into(),
        }
        false
    }
    fn install_list(
        &mut self,
        project: Option<String>,
        projects: Vec<ProjectDirectory>,
        skills: Vec<SkillView>,
        groups: Vec<(String, Vec<SkillView>)>,
    ) {
        if self.project != project {
            self.selected = 0;
        }
        self.loaded = true;
        self.reread_before_change = false;
        self.project = project;
        self.projects = projects;
        self.skills = skills;
        self.all_projects = groups;
        self.selected = self.selected.min(self.rows().len().saturating_sub(1));
    }

    fn project_label(&self, project: &str) -> &str {
        self.projects
            .iter()
            .find(|p| p.id == project)
            .map_or("", |p| p.label.as_str())
    }

    fn place_label(&self, scope: SkillScope) -> &str {
        match scope {
            SkillScope::Personal => skill_scope_label(scope),
            SkillScope::Project => self
                .action_project()
                .map_or("", |id| self.project_label(id)),
        }
    }

    // A project's listing includes the personal copies for that project; display them
    // only once. Retain those views so a project's detail still has both copies.
    fn rows(&self) -> Vec<(&SkillView, SkillScope, Option<&str>)> {
        let project = self.project.as_deref();
        let mut rows = Vec::new();
        for scope in [SkillScope::Personal, SkillScope::Project] {
            rows.extend(
                self.skills
                    .iter()
                    .filter(|skill| skill.copies.iter().any(|copy| copy.scope == scope))
                    .map(|skill| (skill, scope, project)),
            );
        }
        for (project, skills) in &self.all_projects {
            rows.extend(
                skills
                    .iter()
                    .filter(|skill| {
                        skill
                            .copies
                            .iter()
                            .any(|copy| copy.scope == SkillScope::Project)
                    })
                    .map(|skill| (skill, SkillScope::Project, Some(project.as_str()))),
            );
        }
        rows
    }

    fn selected_skill(&self) -> Option<&SkillView> {
        self.rows().get(self.selected).map(|(skill, _, _)| *skill)
    }

    fn action_project(&self) -> Option<&str> {
        self.project
            .as_deref()
            .or_else(|| self.rows().get(self.selected)?.2)
    }
    /// The copy agents use: the project copy when there is one.
    fn winning_scope(skill: &SkillView) -> SkillScope {
        if skill.copies.iter().any(|c| c.scope == SkillScope::Project) {
            SkillScope::Project
        } else {
            SkillScope::Personal
        }
    }
    fn target(&self, skill: &SkillView, scope: SkillScope) -> SkillTarget {
        SkillTarget {
            name: skill.name.clone(),
            scope,
            project_directory_id: self.action_project().map(str::to_owned),
        }
    }
    fn input(&mut self, event: &Event) -> Option<Action> {
        let Event::Key(key) = event else {
            if let (Event::Paste(text), Mode::Source(editor)) = (event, &mut self.mode) {
                if editor.text().len() + text.len() <= 4096 {
                    editor.insert(text);
                }
            }
            return None;
        };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == KeyCode::Char('q') {
            return Some(Action::Quit);
        }
        if self.pending.is_some() {
            return (key.code == KeyCode::Esc).then(|| {
                self.visible = false;
                Action::Closed
            });
        }
        if key.code == KeyCode::F(5) {
            return Some(Action::Request(Operation::Load(self.project())));
        }
        if matches!(key.code, KeyCode::Up | KeyCode::Down | KeyCode::Esc)
            && !matches!(self.mode, Mode::Confirm(_))
        {
            self.status.clear();
        }
        match &mut self.mode {
            Mode::Confirm(_) => {
                let Mode::Confirm(operation) = std::mem::take(&mut self.mode) else {
                    return None;
                };
                match key.code {
                    KeyCode::Char('y') => return Some(Action::Request(operation)),
                    KeyCode::Char('n') | KeyCode::Esc => self.status.clear(),
                    _ => self.mode = Mode::Confirm(operation),
                }
                None
            }
            Mode::Source(editor) => {
                self.status.clear();
                match key.code {
                    KeyCode::Esc => self.mode = Mode::List,
                    KeyCode::Enter if !editor.text().trim().is_empty() => {
                        return Some(Action::Request(Operation::Preview(
                            editor.text().trim().to_owned(),
                        )))
                    }
                    KeyCode::Char('u') if ctrl => editor.clear(),
                    _ => super::input::edit_key(editor, key, 4096),
                }
                None
            }
            Mode::Choose {
                source,
                found,
                index,
                destination,
            } => {
                match key.code {
                    KeyCode::Esc => {
                        self.mode = Mode::List;
                        return None;
                    }
                    KeyCode::Up => {
                        *index = index.saturating_sub(1);
                        return None;
                    }
                    KeyCode::Down => {
                        *index = (*index + 1).min(found.len().saturating_sub(1));
                        return None;
                    }
                    KeyCode::Char('g') if key.modifiers.is_empty() => {
                        *destination = None;
                        self.status.clear();
                        return None;
                    }
                    KeyCode::Left | KeyCode::Right => {
                        let count = self.projects.len() + 1;
                        let current = self
                            .projects
                            .iter()
                            .position(|project| Some(&project.id) == destination.as_ref())
                            .map_or(0, |index| index + 1);
                        let step = if key.code == KeyCode::Left {
                            count - 1
                        } else {
                            1
                        };
                        let next = (current + step) % count;
                        *destination = next.checked_sub(1).map(|i| self.projects[i].id.clone());
                        self.status.clear();
                        return None;
                    }
                    KeyCode::Enter => {}
                    _ => return None,
                }
                let project_directory_id = destination
                    .as_ref()
                    .filter(|id| self.projects.iter().any(|project| &project.id == *id))
                    .cloned();
                let request = InstallSkill {
                    source: source.clone(),
                    name: found.get(*index)?.name.clone(),
                    scope: if project_directory_id.is_some() {
                        SkillScope::Project
                    } else {
                        SkillScope::Personal
                    },
                    project_directory_id,
                };
                Some(Action::Request(Operation::Install(request)))
            }
            Mode::Filter { index } => {
                match key.code {
                    KeyCode::Up => *index = index.saturating_sub(1),
                    KeyCode::Down => *index = (*index + 1).min(self.projects.len()),
                    KeyCode::Esc => self.mode = Mode::List,
                    KeyCode::Enter => {
                        let project = index.checked_sub(1).map(|i| self.projects[i].id.clone());
                        self.mode = Mode::List;
                        return Some(Action::Request(Operation::Load(project)));
                    }
                    _ => {}
                }
                None
            }
            Mode::Detail { scope } => {
                match key.code {
                    KeyCode::Esc => self.mode = Mode::List,
                    KeyCode::Up | KeyCode::Down => {
                        let next = other(*scope);
                        if self
                            .selected_skill()?
                            .copies
                            .iter()
                            .any(|c| c.scope == next)
                        {
                            self.mode = Mode::Detail { scope: next };
                        }
                    }
                    _ => return self.list_key(key.code),
                }
                None
            }
            Mode::List => self.list_key(key.code),
        }
    }
    fn list_key(&mut self, code: KeyCode) -> Option<Action> {
        match code {
            KeyCode::Esc => {
                self.visible = false;
                return Some(Action::Closed);
            }
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down => {
                self.selected = (self.selected + 1).min(self.rows().len().saturating_sub(1))
            }
            KeyCode::Char('f') => {
                let index = self
                    .projects
                    .iter()
                    .position(|p| Some(&p.id) == self.project.as_ref())
                    .map_or(0, |i| i + 1);
                self.mode = Mode::Filter { index };
            }
            KeyCode::Enter => {
                self.mode = Mode::Detail {
                    scope: Self::winning_scope(self.selected_skill()?),
                };
            }
            KeyCode::Char('i') => {
                self.mode = Mode::Source(Editor::default());
                self.status = String::new();
            }
            KeyCode::Char(key @ ('e' | 'u' | 'm' | 'c' | 'd')) => {
                let skill = self.selected_skill()?.clone();
                let scope = match self.mode {
                    Mode::Detail { scope } => scope,
                    _ => Self::winning_scope(&skill),
                };
                let operation = match key {
                    'e' => Operation::Enable(SetSkillEnabled {
                        name: skill.name.clone(),
                        enabled: !skill.enabled,
                    }),
                    'u' => {
                        if !skill.copies.iter().any(|c| c.scope == scope && c.updatable) {
                            self.status = "That copy was not installed from a source.".into();
                            return None;
                        }
                        Operation::Update(self.target(&skill, scope))
                    }
                    'd' => {
                        self.status = format!(
                            "Remove the {} copy of {}?",
                            self.place_label(scope),
                            skill.name
                        );
                        self.mode = Mode::Confirm(Operation::Remove(self.target(&skill, scope)));
                        return None;
                    }
                    _ => {
                        let to = other(scope);
                        if skill.copies.iter().any(|c| c.scope == to) {
                            self.status = "Both places already have this skill.".into();
                            return None;
                        }
                        if to == SkillScope::Project && self.action_project().is_none() {
                            self.status = "Open a project first.".into();
                            return None;
                        }
                        Operation::Transfer(TransferSkill {
                            name: skill.name.clone(),
                            from: scope,
                            to,
                            project_directory_id: self.action_project().map(str::to_owned),
                            remove_original: key == 'm',
                        })
                    }
                };
                return Some(Action::Request(operation));
            }
            _ => {}
        }
        None
    }
}

//! Retained MCP settings using the terminal's normal text editors and authenticated client.
use super::{
    request::{Action as PanelAction, Reply, Request},
    ResourceBlockers,
};
use crate::connection::Session;
use crate::tui::{editor::Editor, events::RequestOwner};
use crossterm::event::{Event, KeyCode, KeyModifiers};
use kanto_client::{
    connection::ClientError, mcp_settings::McpSettingsConnection, secrets::SecretsConnection,
};
use kanto_contracts::{
    mcp_settings::*,
    secrets::{SecretRef, SecretState, SecretView},
};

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
    origin: Option<RequestOwner>,
    pending: Option<Pending>,
    loaded: bool,
    reread_before_change: bool,
    page: Vec<McpServerView>,
    secrets: Vec<SecretView>,
    next_after: Option<String>,
    view: Option<McpServerView>,
    local: bool,
    form: bool,
    server: usize,
    fields: [Editor; 8],
    baseline: [String; 8],
    selected: usize,
    confirm: Option<Operation>,
    confirm_cancel: bool,
    status: String,
}
type Pending = Request<Operation>;
type Action = PanelAction<Operation>;
#[derive(Clone)]
pub(in crate::tui) enum Operation {
    Load(Option<String>),
    Save(SaveMcpServer),
    Configure(ConfigureMcpServer),
    Discover(DiscoverMcpTools),
    Remove(McpRef),
}
pub(in crate::tui) type Job = Request<Operation>;
pub(in crate::tui) type Outcome = Reply<Data>;
pub(in crate::tui) enum Data {
    Page(McpPage, Vec<SecretView>),
    Server(McpServerView),
    Removed,
}
impl Operation {
    fn read(&self) -> bool {
        matches!(self, Self::Load(_))
    }

    fn failure(&self) -> &'static str {
        match self {
            Self::Load(_) => "",
            Self::Save(_) => "Couldn't save. Try again.",
            Self::Configure(_) => "Couldn't change the server. Try again.",
            Self::Remove(_) => "Couldn't remove the server. Try again.",
            Self::Discover(_) => "Couldn't find tools. Try again.",
        }
    }
}
impl Job {
    async fn read_or_change(&self) -> Result<Data, ClientError> {
        let connection = self.owner.session.connection();
        match self.operation.clone() {
            Operation::Load(after) => {
                let page = connection.list_mcp_settings(after).await?;
                let mut projects = vec![None];
                projects.extend(
                    self.owner
                        .session
                        .context()
                        .project_directory_id
                        .clone()
                        .map(Some),
                );
                for server in &page.items {
                    if let McpTransport::Stdio { project_id, .. } = &server.definition.transport {
                        let project = Some(project_id.clone());
                        if !project_id.is_empty() && !projects.contains(&project) {
                            projects.push(project);
                        }
                    }
                }
                let mut secrets = Vec::new();
                for project in projects {
                    let mut next = None;
                    while let Ok(list) = connection.list_secrets(project.clone(), next).await {
                        secrets.extend(list.items);
                        next = list.next_after;
                        if next.is_none() {
                            break;
                        }
                    }
                }
                Ok(Data::Page(page, secrets))
            }
            Operation::Save(request) => connection
                .save_mcp_settings(request)
                .await
                .map(Data::Server),
            Operation::Configure(request) => connection
                .configure_mcp_settings(request)
                .await
                .map(Data::Server),
            Operation::Discover(request) => connection
                .discover_mcp_settings(request)
                .await
                .map(Data::Server),
            Operation::Remove(reference) => connection
                .remove_mcp_settings(reference)
                .await
                .map(|()| Data::Removed),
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
impl Owner {
    pub(super) fn search_on_slash(&self) -> bool {
        !self.form || (self.selected == 0 && self.view.is_some() && self.confirm.is_none())
    }

    pub(super) fn find(&mut self, query: &str) {
        if query.is_empty() || self.confirm.is_some() || self.pending.is_some() {
            return;
        }
        if self.form {
            if let Some(index) = self.form_fields().iter().copied().find(|&i| {
                render::field_label(i, self.local)
                    .to_lowercase()
                    .contains(query)
            }) {
                self.selected = index;
                self.status.clear();
            }
        } else if let Some(index) = self
            .page
            .iter()
            .position(|server| server.definition.label.to_lowercase().contains(query))
        {
            self.server = index;
        }
    }

    pub(super) fn shows_saved(&self) -> bool {
        self.loaded
            && (!self.form || self.view.is_some())
            && self.confirm.is_none()
            && self.status.is_empty()
            && !self.blockers().pending_effect
    }

    pub(super) fn chrome(&self) -> (usize, usize) {
        if self.form {
            (
                self.form_fields().len(),
                self.fields
                    .iter()
                    .zip(&self.baseline)
                    .filter(|(field, base)| field.text() != *base)
                    .count(),
            )
        } else {
            (self.page.len(), 0)
        }
    }
    fn form_fields(&self) -> &'static [usize] {
        if self.local {
            &[0, 1, 2, 3, 4, 5, 7]
        } else {
            &[0, 1, 2, 6, 7]
        }
    }

    fn secret_name(&self, reference: &SecretRef) -> &str {
        self.secrets
            .iter()
            .find(|secret| secret.reference.id == reference.id)
            .map_or("Saved secret", |secret| secret.definition.name.as_str())
    }

    fn named_secret(&self, name: &str, project: &str) -> Option<SecretRef> {
        let in_place = |place: Option<&str>| {
            let mut matches = self.secrets.iter().filter(|secret| {
                secret.state == SecretState::Configured
                    && secret.definition.name == name
                    && secret.definition.project_id.as_deref() == place
            });
            let secret = matches.next()?;
            matches.next().is_none().then(|| secret.reference.clone())
        };
        (!project.is_empty())
            .then(|| in_place(Some(project)))
            .flatten()
            .or_else(|| in_place(None))
    }

    fn environment(&self, text: &str, project: &str) -> Option<Vec<McpEnvironmentRef>> {
        let saved = self
            .view
            .as_ref()
            .and_then(|view| match &view.definition.transport {
                McpTransport::Stdio { environment, .. } => Some(environment.as_slice()),
                _ => None,
            })
            .unwrap_or_default();
        shlex::split(text)?
            .iter()
            .map(|entry| {
                let (name, secret) = entry.split_once('=')?;
                let reference = saved
                    .iter()
                    .find(|slot| slot.name == name && self.secret_name(&slot.secret) == secret)
                    .map(|slot| slot.secret.clone())
                    .or_else(|| self.named_secret(secret, project))?;
                Some(McpEnvironmentRef {
                    name: name.to_owned(),
                    secret: reference,
                })
            })
            .collect()
    }

    fn raw(&self) -> [String; 8] {
        std::array::from_fn(|i| self.fields[i].text().to_owned())
    }
    fn dirty(&self) -> bool {
        self.raw() != self.baseline
    }
    fn definition_dirty(&self) -> bool {
        self.raw()[..7] != self.baseline[..7]
    }
    pub(in crate::tui) fn blockers(&self) -> ResourceBlockers {
        ResourceBlockers {
            dirty: self.dirty(),
            live: false,
            // A read only fills the form, so an expired one must not block navigation or close.
            pending_effect: self
                .pending
                .as_ref()
                .is_some_and(|pending| !pending.operation.read()),
        }
    }
    fn install(&mut self, view: Option<McpServerView>, local: bool) {
        self.local = local;
        self.form = true;
        let mut values = [
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
        ];
        if let Some(view) = &view {
            values[0] = view.definition.id.clone();
            values[1] = view.definition.label.clone();
            values[7] = words(view.granted_tools.iter().map(String::as_str));
            match &view.definition.transport {
                McpTransport::Stdio {
                    executable,
                    arguments,
                    environment,
                    project_id,
                } => {
                    self.local = true;
                    values[2] = executable.clone();
                    values[3] = words(arguments.iter().map(String::as_str));
                    values[4] =
                        words(environment.iter().map(|slot| {
                            format!("{}={}", slot.name, self.secret_name(&slot.secret))
                        }));
                    values[5] = project_id.clone();
                }
                McpTransport::StreamableHttp { endpoint, bearer } => {
                    self.local = false;
                    values[2] = endpoint.clone();
                    values[6] = bearer
                        .as_ref()
                        .map(|secret| self.secret_name(secret).to_owned())
                        .unwrap_or_default();
                }
            }
        }
        for (editor, value) in self.fields.iter_mut().zip(&values) {
            editor.set(value);
        }
        self.baseline = values;
        if let Some(index) = view.as_ref().and_then(|view| {
            self.page
                .iter()
                .position(|server| server.reference.id == view.reference.id)
        }) {
            self.server = index;
        }
        self.view = view;
        self.selected = 0;
        self.confirm = None;
    }
    fn save(&self) -> Result<SaveMcpServer, String> {
        let fields = self.raw();
        let transport = if self.local {
            McpTransport::Stdio {
                executable: fields[2].clone(),
                arguments: shlex::split(&fields[3]).ok_or("Check the arguments.")?,
                environment: self
                    .environment(&fields[4], &fields[5])
                    .ok_or("Check the secret names.")?,
                project_id: fields[5].clone(),
            }
        } else {
            McpTransport::StreamableHttp {
                endpoint: fields[2].clone(),
                bearer: if fields[6].is_empty() {
                    None
                } else {
                    let previous =
                        self.view
                            .as_ref()
                            .and_then(|view| match &view.definition.transport {
                                McpTransport::StreamableHttp { bearer, .. } => bearer.as_ref(),
                                _ => None,
                            });
                    Some(
                        previous
                            .filter(|secret| self.secret_name(secret) == fields[6])
                            .cloned()
                            .or_else(|| self.named_secret(&fields[6], ""))
                            .ok_or("Check the sign-in details.")?,
                    )
                },
            }
        };
        Ok(SaveMcpServer {
            expected_revision: self.view.as_ref().map(|v| v.reference.revision),
            definition: McpDefinition {
                id: self
                    .view
                    .as_ref()
                    .map_or_else(|| fields[0].clone(), |view| view.reference.id.clone()),
                label: fields[1].clone(),
                transport,
            },
        })
    }
    fn begin(&mut self, owner: RequestOwner, operation: Operation) -> Result<Job, ClientError> {
        if self.pending.is_some()
            || (self.reread_before_change && !operation.read())
            || self.origin.as_ref().is_some_and(|origin| {
                origin.session.context() != owner.session.context()
                    || origin
                        .session
                        .reply(Ok(()))
                        .into_current(&owner.session)
                        .is_err()
            })
        {
            return Err(ClientError::StaleContext);
        }
        self.origin.get_or_insert_with(|| owner.clone());
        self.pending = Some(Pending {
            owner: owner.clone(),
            operation: operation.clone(),
        });
        if !operation.read() {
            self.status.clear();
        }
        Ok(Job { owner, operation })
    }
    /// A read is valid only for the navigation that issued it. Once that navigation is gone, its reply is
    /// refused by the registry, so clear the read here or the form stays blocked. Effects are kept.
    pub(in crate::tui) fn invalidate_read(&mut self, session: &Session, selection: u64) {
        let expired = self
            .pending
            .as_ref()
            .is_some_and(|pending| pending.operation.read() && pending.expired(session, selection));
        if expired {
            self.pending = None;
        }
    }
    fn accept(&mut self, outcome: Outcome) -> bool {
        let Some(pending) = self.pending.take_if(|p| p.matches(&outcome.owner)) else {
            return false;
        };
        match outcome.result {
            Ok(Data::Page(page, secrets)) => {
                let dirty = self.dirty();
                // Keep the names used by the active draft; changing the catalog must not change its meaning.
                if !dirty {
                    for secret in secrets {
                        self.secrets
                            .retain(|current| current.reference.id != secret.reference.id);
                        self.secrets.push(secret);
                    }
                }
                self.loaded = true;
                if matches!(pending.operation, Operation::Load(None)) {
                    self.reread_before_change = false;
                }
                self.page = page.items;
                self.next_after = page.next_after;
                self.server = self.server.min(self.page.len().saturating_sub(1));
                if self.form && !dirty {
                    let view = self
                        .view
                        .as_ref()
                        .and_then(|old| {
                            self.page
                                .iter()
                                .find(|v| v.reference.id == old.reference.id)
                        })
                        .or_else(|| self.page.first())
                        .cloned();
                    self.install(view, true);
                }
            }
            Ok(Data::Server(view)) => {
                if let Some(saved) = self
                    .page
                    .iter_mut()
                    .find(|v| v.reference.id == view.reference.id)
                {
                    *saved = view.clone();
                } else {
                    self.page.push(view.clone());
                }
                // Inputs are frozen during a request; this acknowledgement cannot erase newer edits.
                self.install(Some(view), self.local);
                self.status.clear();
            }
            Ok(Data::Removed) => {
                if let Some(view) = &self.view {
                    self.page.retain(|v| v.reference.id != view.reference.id);
                }
                self.install(None, true);
                self.form = false;
                self.server = self.server.min(self.page.len().saturating_sub(1));
                self.status.clear();
            }
            Err(error) if !pending.operation.read() => {
                self.status = pending.operation.failure().into();
                if !super::refused(&error) {
                    self.reread_before_change = true;
                    return true;
                }
            }
            Err(_) => {}
        }
        false
    }
    fn input(&mut self, event: &Event) -> Option<Action> {
        if let Event::Key(key) = event {
            let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
            if ctrl && key.code == KeyCode::Char('q') {
                return Some(Action::Quit);
            }
            if let Some(operation) = self.confirm.take() {
                match key.code {
                    KeyCode::Char('y') => return Some(Action::Request(operation)),
                    KeyCode::Enter if !self.confirm_cancel => {
                        return Some(Action::Request(operation))
                    }
                    KeyCode::Enter => self.status.clear(),
                    KeyCode::Tab | KeyCode::BackTab | KeyCode::Left | KeyCode::Right => {
                        self.confirm_cancel = !self.confirm_cancel;
                        self.confirm = Some(operation);
                    }
                    KeyCode::Esc | KeyCode::Char('n') => self.status.clear(),
                    _ => self.confirm = Some(operation),
                }
                return None;
            }
            if key.code == KeyCode::Esc {
                if self.form && !self.dirty() && self.pending.is_none() {
                    self.form = false;
                    self.status.clear();
                    return None;
                }
                self.visible = false;
                return Some(Action::Closed);
            }
            if self.pending.is_some() {
                return None;
            }
            if key.code == KeyCode::F(5) {
                return Some(Action::Request(Operation::Load(None)));
            }
            if key.code == KeyCode::F(6) && !self.dirty() {
                return self
                    .next_after
                    .clone()
                    .map(|after| Action::Request(Operation::Load(Some(after))));
            }
            if !self.form {
                match key.code {
                    KeyCode::Up => self.server = self.server.saturating_sub(1),
                    KeyCode::Down => {
                        self.server = (self.server + 1).min(self.page.len().saturating_sub(1))
                    }
                    KeyCode::Enter => {
                        if let Some(view) = self.page.get(self.server).cloned() {
                            self.install(Some(view), true);
                        }
                    }
                    KeyCode::Char('n' | 'h') if ctrl => {
                        self.install(None, key.code == KeyCode::Char('n'))
                    }
                    KeyCode::Char('r') if key.modifiers.is_empty() => self.install(None, false),
                    _ => {}
                }
                return None;
            }
            if matches!(
                key.code,
                KeyCode::Tab | KeyCode::BackTab | KeyCode::Up | KeyCode::Down
            ) {
                self.status.clear();
            }
            if ctrl {
                match key.code {
                    KeyCode::Char('s') => match self.save() {
                        Ok(request) => return Some(Action::Request(Operation::Save(request))),
                        Err(error) => self.status = error,
                    },
                    KeyCode::Char('d') => {
                        let view = self
                            .view
                            .as_ref()
                            .and_then(|old| {
                                self.page
                                    .iter()
                                    .find(|v| v.reference.id == old.reference.id)
                            })
                            .cloned();
                        self.install(view, self.local);
                    }
                    KeyCode::Char('n' | 'h') if !self.dirty() => {
                        self.install(None, key.code == KeyCode::Char('n'))
                    }
                    KeyCode::Up | KeyCode::Down if !self.dirty() && !self.page.is_empty() => {
                        let index = self
                            .view
                            .as_ref()
                            .and_then(|v| {
                                self.page
                                    .iter()
                                    .position(|row| row.reference.id == v.reference.id)
                            })
                            .unwrap_or(0);
                        let index = if key.code == KeyCode::Up {
                            index.saturating_sub(1)
                        } else {
                            (index + 1).min(self.page.len() - 1)
                        };
                        self.install(Some(self.page[index].clone()), self.local);
                    }
                    KeyCode::Char('e' | 'g' | 'l' | 'r') => {
                        if self.definition_dirty()
                            || (self.dirty() && matches!(key.code, KeyCode::Char('l' | 'r')))
                        {
                            self.status = "Save or discard edits first.".into();
                            return None;
                        }
                        let view = self.view.as_ref()?;
                        let operation = match key.code {
                            KeyCode::Char('e' | 'g') => {
                                let granted_tools = match shlex::split(self.fields[7].text()) {
                                    Some(tools) => tools,
                                    None => {
                                        self.status = "Check the tool names.".into();
                                        return None;
                                    }
                                };
                                Operation::Configure(ConfigureMcpServer {
                                    reference: view.reference.clone(),
                                    enabled: if key.code == KeyCode::Char('e') {
                                        !view.enabled
                                    } else {
                                        view.enabled
                                    },
                                    granted_tools,
                                })
                            }
                            KeyCode::Char('l') => Operation::Discover(DiscoverMcpTools {
                                reference: view.reference.clone(),
                                operation_id: format!(
                                    "mcp-{}-{}",
                                    std::process::id(),
                                    std::time::SystemTime::now()
                                        .duration_since(std::time::UNIX_EPOCH)
                                        .unwrap_or_default()
                                        .as_nanos()
                                ),
                            }),
                            _ => Operation::Remove(view.reference.clone()),
                        };
                        self.confirm = Some(operation);
                        self.confirm_cancel = false;
                        self.status.clear();
                    }
                    _ => {}
                }
                if matches!(
                    key.code,
                    KeyCode::Char('s' | 'd' | 'n' | 'h' | 'e' | 'g' | 'l' | 'r')
                        | KeyCode::Up
                        | KeyCode::Down
                ) {
                    return None;
                }
            }
            if matches!(
                key.code,
                KeyCode::Tab | KeyCode::BackTab | KeyCode::Up | KeyCode::Down
            ) {
                let fields = self.form_fields();
                let index = fields
                    .iter()
                    .position(|&field| field == self.selected)
                    .unwrap_or(0);
                let step = if matches!(key.code, KeyCode::Tab | KeyCode::Down) {
                    1
                } else {
                    fields.len() - 1
                };
                self.selected = fields[(index + step) % fields.len()];
                return None;
            }
        }
        if !self.form
            || self.pending.is_some()
            || self.confirm.is_some()
            || (self.selected == 0 && self.view.is_some())
        {
            return None;
        }
        let editor = &mut self.fields[self.selected];
        match event {
            Event::Paste(text) if editor.text().len() + text.len() <= 64 * 1024 => {
                editor.insert(text)
            }
            Event::Key(key) => super::input::edit_key(editor, key, 64 * 1024),
            _ => {}
        }
        None
    }
}

fn words(values: impl IntoIterator<Item = impl AsRef<str>>) -> String {
    values
        .into_iter()
        .map(|word| {
            shlex::try_quote(word.as_ref())
                .map(|word| word.into_owned())
                .unwrap_or_else(|_| word.as_ref().to_owned())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

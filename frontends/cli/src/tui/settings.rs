//! Retained terminal-native model settings. No canonical storage/provider calls.
pub(in crate::tui) mod context;
mod draft;
pub(in crate::tui) mod hub;
mod input;
pub(in crate::tui) mod mcp;
pub(in crate::tui) mod memory;
mod mount;
mod render;
mod request;
#[cfg(test)]
pub(in crate::tui) mod root_tests;
pub(in crate::tui) mod skills;
#[cfg(test)]
mod tests;

use super::{editor::Editor, events::RequestOwner, palette::ModelPin, sessions::ResourceBlockers};
use draft::{Draft, Field};
use kanto_client::{connection::ClientError, model_settings::ModelSettingsConnection};
use kanto_contracts::providers::model_settings::*;
pub(super) use mount::{current_pin, resources, NO_MODEL_STATUS};
pub(super) use render::draw;

/// Shown after a save hit a newer revision and the screen reloaded it.
pub(in crate::tui) const SETTINGS_CHANGED_ELSEWHERE: &str =
    "Settings changed elsewhere. Reloaded; try again.";

const SAVE_NOT_CONFIRMED: &str = "The save was not confirmed. Your edits were kept.";

#[derive(Default)]
pub(super) struct SettingsOwner {
    form: Option<Form>,
    visible: bool,
    hub: hub::Owner,
    context: context::Owner,
    mcp: mcp::Owner,
    memory: memory::Owner,
    skills: skills::Owner,
}
struct Form {
    origin: Ticket,
    view: Option<ModelSettingsView>,
    load: Option<Ticket>,
    drafts: [Draft; 2],
    baseline: [Draft; 2],
    scope: SettingsScope,
    query: String,
    selected: usize,
    editing: Option<FieldEdit>,
    pending: Option<PendingSave>,
    /// Request of a lost write that a read just settled; the root retires its ledger entry.
    settled: Option<RequestOwner>,
    status: String,
    error: Option<String>,
    close_guard: bool,
}
struct FieldEdit {
    field: Field,
    editor: Editor,
    original: String,
}
struct PendingSave {
    ticket: Ticket,
    request: SaveModelSettings,
    unknown: bool,
}
impl PendingSave {
    /// Exactly the state this write produces, so a read can prove it was applied.
    fn applied_by(&self, view: &ModelSettingsView) -> bool {
        let request = &self.request;
        request.expected_revision.checked_add(1) == Some(view.revision)
            && match request.scope {
                SettingsScope::ModelDefault => {
                    view.model_default == request.settings.clone().unwrap_or_default()
                }
                SettingsScope::Chat => view.chat_override == request.settings,
            }
    }
}
#[derive(Clone)]
pub(super) struct Ticket {
    pub(super) owner: RequestOwner,
    target: ModelSettingsTarget,
}
impl Ticket {
    fn matches(&self, other: &Self) -> bool {
        self.target == other.target && matches_request(&self.owner, &other.owner)
    }
}

fn same_source(origin: &RequestOwner, owner: &RequestOwner) -> bool {
    origin.tab == owner.tab
        && origin.source_chat == owner.source_chat
        && origin.session.context() == owner.session.context()
        && origin
            .session
            .reply(Ok(()))
            .into_current(&owner.session)
            .is_ok()
}

fn matches_request(expected: &RequestOwner, received: &RequestOwner) -> bool {
    same_source(expected, received)
        && expected.is_current(
            received.tab,
            &received.session,
            received.selection_generation,
            received.request_generation,
        )
}
pub(super) enum Operation {
    Load,
    Save(SaveModelSettings),
}
pub(super) struct Job {
    pub(super) ticket: Ticket,
    operation: Operation,
}
pub(super) struct Outcome {
    pub(super) ticket: Ticket,
    saving: bool,
    result: Result<ModelSettingsView, ClientError>,
}
impl Job {
    pub(super) async fn execute(self) -> Outcome {
        let connection = self.ticket.owner.session.connection();
        let saving = matches!(&self.operation, Operation::Save(_));
        let result = match self.operation {
            Operation::Load => {
                let mut result = connection
                    .load_model_settings(self.ticket.target.clone())
                    .await;
                for attempt in 1..=2 {
                    if result.is_ok() || result.as_ref().is_err_and(refused) {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(250 * attempt)).await;
                    result = connection
                        .load_model_settings(self.ticket.target.clone())
                        .await;
                }
                result
            }
            Operation::Save(request) => connection.save_model_settings(request).await,
        };
        Outcome {
            ticket: self.ticket,
            saving,
            result,
        }
    }
}
impl Form {
    fn index(&self) -> usize {
        usize::from(self.scope == SettingsScope::Chat)
    }
    fn draft(&self) -> &Draft {
        &self.drafts[self.index()]
    }
    fn draft_mut(&mut self) -> &mut Draft {
        let index = self.index();
        &mut self.drafts[index]
    }
    fn dirty(&self) -> bool {
        self.drafts != self.baseline
            || self
                .editing
                .as_ref()
                .is_some_and(|edit| edit.editor.text() != edit.original)
    }
    fn fields(&self) -> Vec<Field> {
        self.view.as_ref().map_or_else(Vec::new, |view| {
            draft::fields(&view.capabilities, self.draft())
                .into_iter()
                .filter(|field| {
                    field
                        .label()
                        .to_lowercase()
                        .contains(&self.query.to_lowercase())
                })
                .collect()
        })
    }
    fn selected_field(&self) -> Option<Field> {
        self.fields().get(self.selected).copied()
    }
    fn matches_selection(&self, pin: Option<&ModelPin>, chat: i64) -> bool {
        pin.is_some_and(|pin| target(pin, chat) == self.origin.target)
    }
    /// Update saved values without replacing the other scope's unsaved draft.
    fn saved(&mut self, scope: SettingsScope, view: ModelSettingsView) {
        let saved_index = usize::from(scope == SettingsScope::Chat);
        let fresh = drafts(&view);
        for (index, value) in fresh.iter().enumerate() {
            if index == saved_index || self.drafts[index] == self.baseline[index] {
                self.drafts[index] = value.clone();
            }
        }
        self.baseline = fresh;
        self.view = Some(view);
        self.error = None;
        self.status = "Saved · applies to new runs".into();
    }
    fn matches_origin(&self, owner: &RequestOwner, pin: Option<&ModelPin>) -> bool {
        owner.tab == self.origin.owner.tab
            && self.matches_selection(pin, owner.source_chat)
            && owner.session.context() == self.origin.owner.session.context()
            && self
                .origin
                .owner
                .session
                .reply(Ok(()))
                .into_current(&owner.session)
                .is_ok()
    }
}
fn target(pin: &ModelPin, chat: i64) -> ModelSettingsTarget {
    ModelSettingsTarget {
        provider_id: pin.provider_id.clone(),
        account_id: pin.account_id.clone(),
        model_id: pin.model_id.clone(),
        catalog_revision: pin.catalog_revision,
        chat_id: (chat > 0).then_some(chat),
    }
}
fn drafts(view: &ModelSettingsView) -> [Draft; 2] {
    [
        Draft::from_settings(&view.model_default, false),
        Draft::from_settings(
            view.chat_override.as_ref().unwrap_or(&view.model_default),
            view.chat_override.is_none(),
        ),
    ]
}
fn refused(error: &ClientError) -> bool {
    // A transport/invalid acknowledgement/5xx does NOT establish rollback.
    matches!(
        error,
        ClientError::Unauthorized
            | ClientError::Forbidden
            | ClientError::Conflict
            | ClientError::InvalidRequest
            | ClientError::Refused { .. }
            | ClientError::Incompatible
            | ClientError::Rejected(400 | 401 | 403 | 404 | 405 | 409 | 422 | 428)
    )
}
impl SettingsOwner {
    pub(super) fn visible(&self) -> bool {
        self.visible
            || self.hub.visible
            || self.context.visible
            || self.mcp.visible
            || self.memory.visible
            || self.skills.visible
    }
    pub(super) fn blockers(&self) -> ResourceBlockers {
        let hub = self.hub.blockers();
        let context = self.context.blockers();
        let mcp = self.mcp.blockers();
        let memory = self.memory.blockers();
        let skills = self.skills.blockers();
        ResourceBlockers {
            dirty: self.form.as_ref().is_some_and(Form::dirty)
                || hub.dirty
                || context.dirty
                || mcp.dirty
                || memory.dirty,
            live: false,
            pending_effect: self
                .form
                .as_ref()
                .is_some_and(|form| form.pending.is_some())
                || hub.pending_effect
                || context.pending_effect
                || mcp.pending_effect
                || memory.pending_effect
                || skills.pending_effect,
        }
    }
    /// Hands the root the request of a lost write that a read just settled.
    fn take_settled(&mut self) -> Option<RequestOwner> {
        self.form.as_mut()?.settled.take()
    }
    /// Shows the one panel that still holds unsaved or unconfirmed work.
    pub(super) fn retained(&mut self) {
        let held = |blockers: ResourceBlockers| blockers.dirty || blockers.pending_effect;
        let (hub, mcp, memory, context, skills) = (
            held(self.hub.blockers()),
            held(self.mcp.blockers()),
            held(self.memory.blockers()),
            held(self.context.blockers()),
            held(self.skills.blockers()),
        );
        self.hub.visible = hub;
        self.mcp.visible = !hub && mcp;
        self.memory.visible = !hub && !mcp && memory;
        self.context.visible = !hub && !mcp && !memory && context;
        self.skills.visible = !hub && !mcp && !memory && !context && skills;
        self.visible = !hub && !mcp && !memory && !context && !skills;
    }
    pub(super) fn hide_all(&mut self) {
        self.visible = false;
        self.hub.hide();
        self.context.visible = false;
        self.mcp.visible = false;
        self.memory.visible = false;
        self.skills.visible = false;
    }
    pub(super) fn selection_changed(&mut self) {
        if let Some(form) = &mut self.form {
            // Keep pending saves, but reject reads from before a selection change.
            form.load = None;
            form.status = "Model or account changed; your edits are kept. Reopen or press F5 to review before saving.".into();
        }
    }
    pub(super) fn begin(&mut self, owner: RequestOwner, pin: ModelPin) -> Result<Job, ClientError> {
        if self.blockers().dirty || self.blockers().pending_effect {
            self.visible = true;
            return Err(ClientError::Conflict);
        }
        if pin.provider_id.is_empty()
            || pin.account_id.is_empty()
            || pin.model_id.is_empty()
            || pin.catalog_revision < 1
        {
            return Err(ClientError::InvalidRequest);
        }
        if self
            .form
            .as_ref()
            .is_some_and(|form| form.matches_origin(&owner, Some(&pin)))
        {
            self.visible = true;
            return self.begin_reload(owner, Some(&pin));
        }
        let ticket = Ticket {
            target: target(&pin, owner.source_chat),
            owner,
        };
        let empty = [Draft::empty(), Draft::empty()];
        self.form = Some(Form {
            origin: ticket.clone(),
            view: None,
            load: Some(ticket.clone()),
            drafts: empty.clone(),
            baseline: empty,
            scope: if ticket.target.chat_id.is_some() {
                SettingsScope::Chat
            } else {
                SettingsScope::ModelDefault
            },
            query: String::new(),
            selected: 0,
            editing: None,
            pending: None,
            settled: None,
            status: String::new(),
            error: None,
            close_guard: false,
        });
        self.visible = true;
        self.context.visible = false;
        self.mcp.visible = false;
        self.memory.visible = false;
        self.skills.visible = false;
        Ok(Job {
            ticket,
            operation: Operation::Load,
        })
    }
    pub(super) fn invalidate_load(
        &mut self,
        session: &crate::connection::Session,
        selection: u64,
        pin: Option<&ModelPin>,
        chat: i64,
    ) {
        let Some(form) = &mut self.form else {
            return;
        };
        if form.load.as_ref().is_some_and(|load| {
            !load.owner.is_current(
                load.owner.tab,
                session,
                selection,
                load.owner.request_generation,
            ) || !form.matches_selection(pin, chat)
        }) {
            form.load = None;
            form.status = "Selection changed; F5 reloads".into();
        }
    }
    pub(super) fn begin_reload(
        &mut self,
        owner: RequestOwner,
        pin: Option<&ModelPin>,
    ) -> Result<Job, ClientError> {
        let form = self.form.as_mut().ok_or(ClientError::InvalidRequest)?;
        // Catalog refreshes must not prevent inspecting an issued write.
        let mut current = pin.map(|pin| target(pin, owner.source_chat));
        if let Some(current) = &mut current {
            current.catalog_revision = form.origin.target.catalog_revision;
        }
        let same_target = current.as_ref() == Some(&form.origin.target);
        if form
            .pending
            .as_ref()
            .is_some_and(|pending| !pending.unknown)
            || form.load.is_some()
            || !same_target
            || !same_source(&form.origin.owner, &owner)
        {
            return Err(ClientError::StaleContext);
        }
        form.origin.target = target(pin.unwrap(), owner.source_chat);
        let ticket = Ticket {
            owner,
            ..form.origin.clone()
        };
        form.load = Some(ticket.clone());
        form.status.clear();
        Ok(Job {
            ticket,
            operation: Operation::Load,
        })
    }
    pub(super) fn begin_save(
        &mut self,
        owner: RequestOwner,
        pin: Option<&ModelPin>,
    ) -> Result<Job, ClientError> {
        let form = self.form.as_mut().ok_or(ClientError::InvalidRequest)?;
        if form.pending.is_some()
            || form.load.is_some()
            || form.editing.is_some()
            || !form.matches_origin(&owner, pin)
        {
            return Err(ClientError::StaleContext);
        }
        let view = form.view.as_ref().ok_or(ClientError::InvalidRequest)?;
        let settings = match form.draft().settings(&view.capabilities) {
            Ok(value) => value,
            Err(error) => {
                form.error = Some(error);
                return Err(ClientError::InvalidRequest);
            }
        };
        let request = SaveModelSettings {
            target: form.origin.target.clone(),
            expected_revision: view.revision,
            scope: form.scope,
            settings,
        };
        let ticket = Ticket {
            owner,
            ..form.origin.clone()
        };
        form.pending = Some(PendingSave {
            ticket: ticket.clone(),
            request: request.clone(),
            unknown: false,
        });
        form.error = None;
        form.status = "Saving…".into();
        form.close_guard = false;
        Ok(Job {
            ticket,
            operation: Operation::Save(request),
        })
    }
    /// Keep an unconfirmed save until a read resolves it; never resend it.
    pub(super) fn accept(&mut self, outcome: Outcome, pin: Option<&ModelPin>, chat: i64) -> bool {
        let Some(form) = &mut self.form else {
            return false;
        };
        let expected = if outcome.saving {
            form.pending.as_ref().map(|pending| &pending.ticket)
        } else {
            form.load.as_ref()
        };
        if expected.is_none_or(|expected| !expected.matches(&outcome.ticket)) {
            return false;
        }
        if !outcome.saving && !form.matches_selection(pin, chat) {
            form.load = None;
            return true;
        }
        let result = outcome.result.and_then(|view| {
            if view.target != outcome.ticket.target
                || view.revision < 0
                || form
                    .view
                    .as_ref()
                    .is_some_and(|known| view.revision < known.revision)
                || (outcome.saving
                    && form
                        .pending
                        .as_ref()
                        .is_none_or(|pending| !pending.applied_by(&view)))
            {
                Err(ClientError::InvalidResponse)
            } else {
                Ok(view)
            }
        });
        if outcome.saving {
            match result {
                Ok(view) => {
                    let pending = form.pending.take().unwrap();
                    form.saved(pending.request.scope, view);
                    true
                }
                Err(error) if refused(&error) => {
                    form.pending = None;
                    form.error = Some(SAVE_NOT_CONFIRMED.into());
                    form.status.clear();
                    true
                }
                Err(_) => {
                    form.pending.as_mut().unwrap().unknown = true;
                    form.status.clear();
                    form.error = Some(SAVE_NOT_CONFIRMED.into());
                    false
                }
            }
        } else {
            form.load = None;
            match result {
                Ok(view) => {
                    // An unchanged read cannot rule out a delayed write. Only a
                    // newer CAS revision prevents that original write committing later.
                    let lost = form.pending.take_if(|pending| {
                        pending.unknown && view.revision > pending.request.expected_revision
                    });
                    match lost.as_ref().filter(|pending| pending.applied_by(&view)) {
                        Some(pending) => form.saved(pending.request.scope, view),
                        None => {
                            let fresh = drafts(&view);
                            for (index, value) in fresh.iter().enumerate() {
                                if form.drafts[index] == form.baseline[index] {
                                    form.drafts[index] = value.clone();
                                }
                            }
                            form.baseline = fresh;
                            form.view = Some(view);
                            if form.pending.is_none() {
                                form.error = None;
                            }
                            form.status = if form.pending.is_some() {
                                ""
                            } else if lost.is_some() {
                                "Settings changed; review your retained edits"
                            } else {
                                "Empty fields use the model's defaults"
                            }
                            .into();
                        }
                    }
                    form.settled = lost.map(|pending| pending.ticket.owner);
                }
                Err(_) => form.status.clear(),
            }
            true
        }
    }
}

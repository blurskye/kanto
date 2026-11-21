//! Drafts and pending requests survive navigation, separately for each signed-in owner.
use crate::models::AppState;
use dioxus::prelude::*;
use kanto_client::connection::ClientError;
use kanto_contracts::{
    runs::RunLifecycleState,
    tasks::TaskLimits,
    workflows::{
        Definition, Reference, SaveWorkflow, StartWorkflow, WorkflowRunView, WorkflowView,
    },
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OwnerKey {
    pub runtime_id: String,
    pub principal_id: String,
}

pub(crate) fn owner_key(state: &AppState) -> Option<OwnerKey> {
    state.auth.owner_identity().map(|identity| OwnerKey {
        runtime_id: identity.runtime_id,
        principal_id: identity.principal_id,
    })
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Panel {
    pub app: Signal<AppState>,
    pub listing: Signal<Listing>,
    pub drafts: Signal<Vec<Editing>>,
    pub runs: Signal<Vec<Run>>,
    pub run_listing: Signal<super::discovery::Listing>,
    pub unresolved: Signal<Vec<Unresolved>>,
    pub opening: Signal<Option<Opening>>,
    pub switches: Signal<u64>,
    pub tickets: Signal<u64>,
    pub detail: Signal<bool>,
    pub confirm: Signal<Option<Confirm>>,
    pub notice: Signal<Option<String>>,
    pub seen_owner: Signal<Option<OwnerKey>>,
}

impl Panel {
    pub(crate) fn begin_switch(self) -> u64 {
        let mut switches = self.switches;
        let key = *switches.peek() + 1;
        switches.set(key);
        key
    }

    pub(crate) fn is_current_switch(self, key: u64) -> bool {
        *self.switches.peek() == key
    }

    pub(crate) fn next_ticket(self) -> u64 {
        let mut tickets = self.tickets;
        let ticket = *tickets.peek() + 1;
        tickets.set(ticket);
        ticket
    }

    pub(crate) fn signed_in(self) -> Option<OwnerKey> {
        owner_key(&self.app.read())
    }

    pub(crate) fn editing(self) -> Option<Editing> {
        let owner = self.signed_in()?;
        self.drafts
            .read()
            .iter()
            .find(|editing| editing.owner == owner)
            .cloned()
    }

    pub(crate) fn editing_now(self) -> Option<Editing> {
        let owner = owner_key(&self.app.peek())?;
        self.drafts
            .peek()
            .iter()
            .find(|editing| editing.owner == owner)
            .cloned()
    }

    pub(crate) fn opening(self) -> Option<Opening> {
        self.opening.read().clone()
    }
    pub(crate) fn detail(self) -> bool {
        *self.detail.read()
    }
    pub(crate) fn notice(self) -> Option<String> {
        self.notice.read().clone()
    }
    pub(crate) fn confirm(self) -> Option<Confirm> {
        self.confirm.read().clone()
    }

    pub(crate) fn put_draft(self, editing: Editing) {
        self.update_drafts(|drafts| {
            drafts.retain(|draft| draft.owner != editing.owner);
            drafts.push(editing);
        });
    }

    pub(crate) fn drop_draft(self) {
        if let Some(owner) = owner_key(&self.app.peek()) {
            self.update_drafts(|drafts| drafts.retain(|draft| draft.owner != owner));
        }
    }

    pub(crate) fn update_drafts(self, apply: impl FnOnce(&mut Vec<Editing>)) {
        let mut signal = self.drafts;
        signal.with_mut(apply);
    }
    pub(crate) fn update_listing(self, apply: impl FnOnce(&mut Listing)) {
        let mut signal = self.listing;
        signal.with_mut(apply);
    }
    pub(crate) fn update_runs(self, apply: impl FnOnce(&mut Vec<Run>)) {
        let mut signal = self.runs;
        signal.with_mut(apply);
    }
    pub(crate) fn update_unresolved(self, apply: impl FnOnce(&mut Vec<Unresolved>)) {
        let mut signal = self.unresolved;
        signal.with_mut(apply);
    }
    pub(crate) fn set_opening(self, value: Option<Opening>) {
        let mut signal = self.opening;
        signal.set(value);
    }
    pub(crate) fn set_detail(self, value: bool) {
        let mut signal = self.detail;
        signal.set(value);
    }
    pub(crate) fn set_confirm(self, value: Option<Confirm>) {
        let mut signal = self.confirm;
        signal.set(value);
    }
    pub(crate) fn set_notice(self, value: Option<String>) {
        let mut signal = self.notice;
        signal.set(value);
    }

    pub(crate) fn blocks_retirement(self) -> bool {
        let (Ok(app), Ok(drafts), Ok(unresolved)) = (
            self.app.try_peek(),
            self.drafts.try_peek(),
            self.unresolved.try_peek(),
        ) else {
            return true;
        };
        let Some(owner) = owner_key(&app) else {
            return false;
        };
        drafts
            .iter()
            .any(|editing| editing.owner == owner && editing.draft.has_unsaved_input())
            || unresolved.iter().any(|entry| entry.owner == owner)
    }
}

#[derive(Clone)]
pub(crate) struct Editing {
    pub key: u64,
    pub owner: OwnerKey,
    pub draft: Draft,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SyncState {
    Idle,
    Pending,
    Conflict,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Draft {
    pub saved: Option<WorkflowView>,
    pub id: Option<String>,
    pub editable: bool,
    pub buffer: Definition,
    pub sync: SyncState,
    pub run: RunForm,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RunForm {
    pub args: String,
    pub objective: String,
    pub criteria: String,
    pub model_attempts: String,
    pub tool_operations: String,
    pub parallel_workers: String,
    pub elapsed_seconds: String,
    pub notice: RunNotice,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum RunNotice {
    #[default]
    None,
    Invalid(String),
    Started,
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RunControl {
    Pause(bool),
    Stop,
}

#[derive(Clone)]
pub(crate) struct Run {
    pub run_id: String,
    pub chat_id: i64,
    pub title: String,
    pub owner: OwnerKey,
    pub view: Option<WorkflowRunView>,
    pub summary: Option<kanto_contracts::workflows::WorkflowRunSummary>,
    pub busy: bool,
    pub notice: Option<String>,
}

impl Run {
    pub(crate) fn status(&self) -> Option<&RunLifecycleState> {
        self.view
            .as_ref()
            .map(|view| &view.status)
            .or_else(|| self.summary.as_ref().map(|summary| &summary.status))
    }

    pub(crate) fn paused(&self) -> bool {
        self.view
            .as_ref()
            .map(|view| view.paused)
            .or_else(|| self.summary.as_ref().map(|summary| summary.paused))
            .unwrap_or(false)
    }

    pub(crate) fn reference(&self) -> Option<&Reference> {
        self.view
            .as_ref()
            .map(|view| &view.reference)
            .or_else(|| self.summary.as_ref().map(|summary| &summary.reference))
    }

    pub(crate) fn is_live(&self) -> bool {
        self.status().is_none_or(|status| status.is_active())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Opening {
    Loading,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Request {
    Save(SaveWorkflow),
    Start(StartWorkflow),
    Retire(Reference),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Settle {
    Sending,
    Unconfirmed,
}

#[derive(Clone)]
pub(crate) struct Unresolved {
    pub ticket: u64,
    pub owner: OwnerKey,
    pub title: String,
    pub request: Request,
    pub state: Settle,
    // A refusal on a later retry cannot disprove an earlier lost reply.
    pub may_have_committed: bool,
}

impl Unresolved {
    pub(crate) fn failed(&mut self, error: &ClientError, sent: bool) -> bool {
        if self.may_have_committed || (sent && is_unconfirmed(error)) {
            self.state = Settle::Unconfirmed;
            self.may_have_committed = true;
        }
        self.may_have_committed
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum ListStatus {
    #[default]
    Idle,
    Loading,
    Ready,
    Failed(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Listing {
    pub owner: Option<OwnerKey>,
    pub items: Vec<WorkflowView>,
    pub next_after: Option<String>,
    pub status: ListStatus,
    pub generation: u64,
}

impl Listing {
    pub(crate) fn begin_load(&mut self, owner: OwnerKey) {
        if self.owner.as_ref() != Some(&owner) {
            self.items.clear();
            self.next_after = None;
        }
        self.generation += 1;
        self.owner = Some(owner);
        self.status = ListStatus::Loading;
    }
}

#[derive(Clone, PartialEq)]
pub(crate) enum Replacement {
    New,
    Listed(WorkflowView),
    Revision(Reference),
    Latest(String),
}

#[derive(Clone, PartialEq)]
pub(crate) enum Confirm {
    Replace(Replacement),
    Close,
    Revert,
    Retire,
}

pub(crate) fn confirm_copy(confirm: &Confirm) -> (String, String, String) {
    let (title, description, action) = match confirm {
        Confirm::Replace(_) => (
            "Discard unsaved changes?",
            "The script or run inputs on screen have changes that were not saved. They are lost if you continue.",
            "Discard changes",
        ),
        Confirm::Close => ("Close without saving?", "Unsaved changes in this script are lost.", "Close"),
        Confirm::Revert => ("Revert to the saved script?", "Unsaved changes are replaced by the last saved text.", "Revert"),
        Confirm::Retire => (
            "Retire this version?",
            "Retired versions stay readable, but no new runs can start from them. Runs already started keep going.",
            "Retire",
        ),
    };
    (title.into(), description.into(), action.into())
}

impl Draft {
    pub(crate) fn new() -> Self {
        Self {
            saved: None,
            id: None,
            editable: true,
            buffer: empty_definition(),
            sync: SyncState::Idle,
            run: RunForm::opened(),
        }
    }

    pub(crate) fn saved(view: &WorkflowView, editable: bool) -> Self {
        Self {
            saved: Some(view.clone()),
            id: Some(view.reference.id.clone()),
            editable,
            buffer: view.definition.clone(),
            sync: SyncState::Idle,
            run: RunForm::opened(),
        }
    }

    pub(crate) fn reference(&self) -> Option<&Reference> {
        self.saved.as_ref().map(|view| &view.reference)
    }
    pub(crate) fn workflow_id(&self) -> Option<String> {
        self.id.clone()
    }
    pub(crate) fn editable(&self) -> bool {
        self.editable && !self.retired()
    }
    pub(crate) fn retired(&self) -> bool {
        self.saved.as_ref().is_some_and(|view| view.retired)
    }
    pub(crate) fn dirty(&self) -> bool {
        self.buffer
            != self
                .saved
                .as_ref()
                .map(|view| view.definition.clone())
                .unwrap_or_else(empty_definition)
    }
    pub(crate) fn has_unsaved_input(&self) -> bool {
        self.dirty() || self.run.typed()
    }
    pub(crate) fn expected_revision(&self) -> i64 {
        self.reference().map_or(0, |reference| reference.revision)
    }
    pub(crate) fn can_save(&self) -> bool {
        self.editable()
            && self.dirty()
            && !matches!(self.sync, SyncState::Pending | SyncState::Conflict)
            && definition_error(&self.buffer).is_none()
    }
    pub(crate) fn can_run(&self) -> bool {
        self.reference().is_some() && !self.retired() && !self.dirty()
    }

    pub(crate) fn revert(&mut self) {
        self.buffer = self
            .saved
            .as_ref()
            .map(|view| view.definition.clone())
            .unwrap_or_else(empty_definition);
        self.sync = SyncState::Idle;
    }

    pub(crate) fn saved_as(&mut self, view: &WorkflowView) {
        self.saved = Some(view.clone());
        self.id = Some(view.reference.id.clone());
        self.editable = true;
        self.revert();
    }

    pub(crate) fn retired_as(&mut self) {
        if let Some(saved) = &mut self.saved {
            saved.retired = true;
        }
        self.sync = SyncState::Idle;
    }

    pub(crate) fn set_new_id(&mut self, id: String) {
        self.id = Some(id);
    }
    pub(crate) fn sync_failed(&mut self, error: &ClientError) {
        self.sync = match error {
            ClientError::Conflict => SyncState::Conflict,
            _ => SyncState::Failed(error.to_string()),
        };
    }
    pub(crate) fn start_refused(&mut self, error: &ClientError, held: bool) {
        self.run.notice = RunNotice::Failed(if held {
            format!("{error}. The result is not confirmed. Retry sends the same request.")
        } else {
            error.to_string()
        });
    }
}

impl RunForm {
    pub(crate) fn opened() -> Self {
        Self {
            args: "{}".into(),
            ..Self::default()
        }
    }
    pub(crate) fn typed(&self) -> bool {
        self.args != "{}"
            || [
                &self.objective,
                &self.criteria,
                &self.model_attempts,
                &self.tool_operations,
                &self.parallel_workers,
                &self.elapsed_seconds,
            ]
            .iter()
            .any(|value| !value.trim().is_empty())
    }
}

pub(crate) fn find_entry<'a>(
    entries: &'a [Unresolved],
    owner: &OwnerKey,
    matches: impl Fn(&Unresolved) -> bool,
) -> Option<&'a Unresolved> {
    entries
        .iter()
        .find(|entry| entry.owner == *owner && matches(entry))
}

pub(crate) fn listed_for<'a>(listing: &'a Listing, owner: Option<&OwnerKey>) -> &'a [WorkflowView] {
    if owner.is_some() && listing.owner.as_ref() == owner {
        &listing.items
    } else {
        &[]
    }
}

pub(crate) fn upsert_accepted_run(runs: &mut Vec<Run>, run: Run) {
    if !runs
        .iter()
        .any(|existing| existing.owner == run.owner && existing.run_id == run.run_id)
    {
        runs.insert(0, run);
    }
}

pub(crate) fn due_polls(runs: &[Run], owner: Option<&OwnerKey>) -> Vec<(String, OwnerKey)> {
    runs.iter()
        .filter(|run| owner == Some(&run.owner) && !run.busy && run.is_live())
        .map(|run| (run.run_id.clone(), run.owner.clone()))
        .collect()
}

pub(crate) fn empty_definition() -> Definition {
    Definition {
        title: String::new(),
        description: String::new(),
        code: String::new(),
    }
}

pub(crate) fn definition_error(definition: &Definition) -> Option<&'static str> {
    if definition.title.trim().is_empty() || definition.title.len() > 256 {
        Some("Give the workflow a title of up to 256 bytes.")
    } else if definition.description.len() > 8192 {
        Some("Keep the description under 8192 bytes.")
    } else if definition.code.trim().is_empty()
        || definition.code.len() > 128 * 1024
        || definition.code.contains('\0')
    {
        Some("Write a JavaScript script of up to 128 KiB, without NUL characters.")
    } else {
        None
    }
}

pub(crate) fn parse_args(text: &str) -> Result<serde_json::Value, String> {
    if text.len() > 64 * 1024 {
        return Err("Arguments are larger than 64 KiB.".into());
    }
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(value) if value.is_object() => Ok(value),
        _ => Err("Arguments must be one JSON object, such as {}.".into()),
    }
}

pub(crate) fn parse_limits(
    model_attempts: &str,
    tool_operations: &str,
    parallel_workers: &str,
    elapsed_seconds: &str,
) -> Result<TaskLimits, String> {
    let whole = |text: &str| {
        text.trim()
            .parse::<u32>()
            .map_err(|_| "Enter every limit as a whole number.".to_owned())
    };
    let limits = TaskLimits {
        model_attempts: whole(model_attempts)?,
        tool_calls: whole(tool_operations)?,
        parallel_workers: parallel_workers
            .trim()
            .parse::<u16>()
            .map_err(|_| "Choose a parallel worker limit from 0 to 65535.".to_owned())?,
        elapsed_seconds: whole(elapsed_seconds)?,
    };
    if limits.model_attempts == 0 || limits.elapsed_seconds == 0 {
        return Err("Model attempts and elapsed seconds must be above zero.".into());
    }
    Ok(limits)
}

pub(crate) fn validate_run_text(objective: &str, criteria: &[String]) -> Result<(), String> {
    if objective.trim().is_empty() || objective.len() > 8192 {
        return Err("Write an objective of 1–8192 bytes.".into());
    }
    if criteria.len() > 32 || criteria.iter().any(|line| line.len() > 4096) {
        return Err("Use at most 32 acceptance criteria, each up to 4096 bytes.".into());
    }
    Ok(())
}

pub(crate) fn parse_criteria(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

pub(crate) fn is_unconfirmed(error: &ClientError) -> bool {
    match error {
        ClientError::Offline | ClientError::InvalidResponse | ClientError::ResponseTooLarge => true,
        ClientError::Rejected(status) => *status >= 500,
        _ => false,
    }
}

pub(crate) fn status_label(status: &RunLifecycleState) -> &'static str {
    match status {
        RunLifecycleState::Queued => "Queued",
        RunLifecycleState::Running => "Running",
        RunLifecycleState::Cancelling => "Stopping",
        RunLifecycleState::Completed => "Completed",
        RunLifecycleState::Failed => "Failed",
        RunLifecycleState::Cancelled => "Cancelled",
        RunLifecycleState::Interrupted => "Interrupted",
    }
}

//! Immutable mutation custody is separate from mutable mounted drafts. No Debug
//! or serialization of owner/request captures (record content is private).
use super::*;
use crate::features::draft::Edit;

#[derive(Clone)]
pub(super) struct SettingsFlight {
    pub id: Edit,
    pub owner: RequestOwner,
    pub request: MemorySettingsSnapshot,
    pub edit: u64,
}
#[derive(Clone)]
pub(super) struct SettingsDraft {
    pub base: MemorySettingsSnapshot,
    pub value: MemorySettings,
    pub budget: String,
    /// Name of the pool alias picked in this session; saved settings only hold ids.
    pub agent_model_label: Option<String>,
    pub edit: u64,
    pub composing: bool,
    pub pending: bool,
    pub flight: Option<SettingsFlight>,
    pub original: Option<OriginalOperation>,
    pub receipt: Option<MemoryOperationStatus>,
    pub checking: bool,
}
impl SettingsDraft {
    pub(super) fn new(base: MemorySettingsSnapshot) -> Self {
        Self {
            value: base.settings.clone(),
            budget: base.settings.context_budget_tokens.to_string(),
            base,
            agent_model_label: None,
            edit: 0,
            composing: false,
            pending: false,
            flight: None,
            original: None,
            receipt: None,
            checking: false,
        }
    }
    pub(super) fn edited(&mut self) {
        self.edit = self
            .edit
            .checked_add(1)
            .expect("memory Settings generation exhausted");
    }
    /// The budget only applies while memory is on, so it is hidden, and ignored
    /// here, when the mode is Off.
    pub(super) fn budget_shown(&self) -> bool {
        self.value.mode.enabled()
    }
    pub(super) fn dirty(&self) -> bool {
        self.value != self.base.settings
            || (self.budget_shown()
                && self.budget != self.base.settings.context_budget_tokens.to_string())
    }
    pub(super) fn numbers_valid(&self) -> bool {
        !self.budget_shown() || budget_tokens(&self.budget).is_some()
    }
    pub(super) fn request(&self) -> Option<MemorySettingsSnapshot> {
        if self.pending
            || self.composing
            || !self.dirty()
            || !self.numbers_valid()
            || (self
                .value
                .embedding_descriptor
                .as_deref()
                .is_some_and(|id| id.starts_with("provider-"))
                && self.value.provider_embedding.is_none())
        {
            return None;
        }
        let mut settings = self.value.clone();
        settings.context_budget_tokens = if self.budget_shown() {
            budget_tokens(&self.budget)?
        } else {
            self.base.settings.context_budget_tokens
        };
        Some(MemorySettingsSnapshot {
            revision: self.base.revision,
            settings,
        })
    }
    pub(super) fn owns(&self, flight: &SettingsFlight) -> bool {
        self.flight.as_ref().is_some_and(|f| f.id == flight.id)
    }
    pub(super) fn current(&self, flight: &SettingsFlight) -> bool {
        self.owns(flight)
            && self.pending
            && self.edit == flight.edit
            && !self.composing
            && self.base.revision == flight.request.revision
    }
    /// A confirmed save becomes the new base. What was typed or composed since
    /// the save started stays exactly as it is.
    pub(super) fn accept(&mut self, saved: MemorySettingsSnapshot) {
        // The budget editor is `budget`, not this scalar; keep only the metadata in sync.
        self.value.context_budget_tokens = saved.settings.context_budget_tokens;
        self.base = saved;
    }
}
/// Immutable reference/text/source; retention is custody, NEVER effect authority.
#[derive(Clone)]
pub(super) struct OriginalOperation {
    pub source: run_view::Source,
    pub submitted: SubmitMemoryOperation,
}

#[derive(Clone)]
pub(super) struct SettingsReview {
    pub saved: MemorySettingsSnapshot,
    pub owner: RequestOwner,
    pub edit: u64,
    pub revision: i64,
    pub operation: Option<Edit>,
    pub generation: u64,
}
impl SettingsReview {
    pub(super) fn current(&self, draft: &SettingsDraft, generation: u64) -> bool {
        self.owner.current()
            && self.generation == generation
            && self.edit == draft.edit
            && !draft.composing
            && self.revision == draft.base.revision
            && self.operation == draft.flight.as_ref().map(|f| f.id.clone())
    }
}
#[derive(Clone)]
pub(super) struct EmbeddingIntent {
    pub owner: RequestOwner,
    pub operation: String,
    pub revision: i64,
    pub descriptor: String,
    pub edit: u64,
}
impl EmbeddingIntent {
    pub(super) fn accepts(&self, value: &kanto_contracts::memory::EmbeddingInitialization) -> bool {
        value.operation_id == self.operation && value.descriptor_id == self.descriptor
    }
}

#[derive(Clone)]
pub(super) struct ScopedOwner(pub RequestOwner);
#[derive(Clone)]
pub(super) struct RecordFlight {
    pub identity: Edit,
    pub owner: RequestOwner,
    pub request: RecordRequest,
    pub edit: u64,
}
#[derive(Clone)]
pub(super) enum RecordRequest {
    Correct(UpdateMemoryRequest),
    Delete {
        chat: i64,
        id: String,
        version: u64,
        mutation: String,
    },
}
impl RecordRequest {
    pub(super) fn id(&self) -> &str {
        match self {
            Self::Correct(r) => &r.id,
            Self::Delete { id, .. } => id,
        }
    }
    pub(super) fn version(&self) -> u64 {
        match self {
            Self::Correct(r) => r.expected_version,
            Self::Delete { version, .. } => *version,
        }
    }
}
#[derive(Clone)]
pub(super) struct RecordEditor {
    pub base: StoredMemory,
    pub title: String,
    pub folder: String,
    pub kind: MemoryKind,
    pub when: String,
    pub content: String,
    pub composing: bool,
    pub edit: u64,
    pub flight: Option<RecordFlight>,
    pub original: Option<OriginalOperation>,
    pub receipt: Option<MemoryOperationStatus>,
    pub checking: bool,
    pub settled_deletion_edit: Option<u64>,
}
impl RecordEditor {
    pub(super) fn new(base: StoredMemory) -> Self {
        Self {
            title: base.title.clone(),
            folder: base.folder.clone(),
            kind: base.kind,
            when: base.when.clone().unwrap_or_default(),
            content: base.content.clone(),
            base,
            composing: false,
            edit: 0,
            flight: None,
            original: None,
            receipt: None,
            checking: false,
            settled_deletion_edit: None,
        }
    }
    pub(super) fn edited(&mut self) {
        self.edit = self
            .edit
            .checked_add(1)
            .expect("memory record Edit exhausted");
    }
    /// Puts every editable field back to the saved version.
    pub(super) fn discard(&mut self) {
        self.title = self.base.title.clone();
        self.folder = self.base.folder.clone();
        self.kind = self.base.kind;
        self.when = self.base.when.clone().unwrap_or_default();
        self.content = self.base.content.clone();
        self.edited();
    }
    /// A row with no edits follows a newer saved version.
    pub(super) fn follow(&mut self, saved: &StoredMemory) {
        if !self.dirty() {
            self.rebase(saved);
        }
    }
    /// Moves onto a newer saved version of the same memory. Fields the user has
    /// not edited take the newer values, so a save cannot undo someone else's
    /// change; fields they have edited keep their edit.
    pub(super) fn rebase(&mut self, saved: &StoredMemory) {
        if self.flight.is_some()
            || self.composing
            || self.base.id != saved.id
            || saved.version <= self.base.version
        {
            return;
        }
        if self.title == self.base.title {
            self.title = saved.title.clone();
        }
        if !self.fields().folder_changed(&self.base) {
            self.folder = saved.folder.clone();
        }
        if self.kind == self.base.kind {
            self.kind = saved.kind;
        }
        if !self.fields().when_changed(&self.base) {
            self.when = saved.when.clone().unwrap_or_default();
        }
        if self.content == self.base.content {
            self.content = saved.content.clone();
        }
        self.base = saved.clone();
        self.edited();
    }
    /// The edited fields, as the shared rules read them.
    fn fields(&self) -> RecordFields<'_> {
        RecordFields {
            title: &self.title,
            folder: &self.folder,
            kind: self.kind,
            when: &self.when,
            content: &self.content,
        }
    }
    pub(super) fn dirty(&self) -> bool {
        if self.settled_deletion_edit==Some(self.edit) && self.receipt.as_ref().is_some_and(|r|
            matches!(&r.outcome,MemoryOperationOutcome::ConfirmedMemory(m) if m.id==self.base.id && m.version==self.base.version && m.lifecycle==kanto_contracts::memory::MemoryLifecycle::Deleted)) {return false;}
        self.fields().changed(&self.base)
    }
    /// What is wrong with the edited fields, in words the user can act on.
    pub(super) fn problem(&self) -> Option<&'static str> {
        self.fields().problem()
    }
    /// The edited fields as one full replacement of the saved version.
    pub(super) fn correction(&self, chat_id: i64, mutation_id: String) -> UpdateMemoryRequest {
        self.fields().correction(&self.base, chat_id, mutation_id)
    }
    /// The saved version with only the pin flipped; unsaved edits are not part of it.
    pub(super) fn pin_toggle(&self, chat_id: i64, mutation_id: String) -> UpdateMemoryRequest {
        pin_toggle(&self.base, chat_id, mutation_id)
    }
    pub(super) fn owns(&self, flight: &RecordFlight) -> bool {
        self.flight
            .as_ref()
            .is_some_and(|f| f.identity == flight.identity)
    }
    pub(super) fn current(&self, flight: &RecordFlight) -> bool {
        self.owns(flight)
            && !self.composing
            && self.edit == flight.edit
            && self.base.id == flight.request.id()
            && self.base.version == flight.request.version()
    }
}
// Search/page refresh changes visibility, not the lifetime of record editors.
#[derive(Clone)]
pub(super) struct RetainedRecord {
    pub observed: StoredMemory,
    pub editor: Signal<RecordEditor>,
}
#[derive(Clone, Default)]
pub(super) struct RecordPages {
    pub query: String,
    pub page: Option<MemoryPage>,
    pub retained: Vec<RetainedRecord>,
}
impl RecordPages {
    pub(super) fn can_append(&self, query: &str) -> bool {
        self.query == query && self.page.as_ref().is_some_and(|page| page.more)
    }
    pub(super) fn publish(&mut self, next: MemoryPage, append: bool, owner: ScopeId) {
        for memory in &next.records {
            match self
                .retained
                .iter_mut()
                .find(|m| m.observed.id == memory.id)
            {
                Some(old) if memory.version > old.observed.version => {
                    old.observed = memory.clone();
                    old.editor.with_mut(|e| e.follow(memory));
                }
                None => self.retained.push(RetainedRecord {
                    observed: memory.clone(),
                    editor: Signal::new_in_scope(RecordEditor::new(memory.clone()), owner),
                }),
                _ => {}
            }
        }
        if append {
            if let Some(page) = &mut self.page {
                page.records.extend(next.records);
                page.more = next.more;
            }
        } else {
            self.page = Some(next);
        }
    }
}
#[derive(Clone)]
pub(super) struct ExportPage {
    pub owner: RequestOwner,
    pub generation: u64,
    pub text: String,
    pub after: Option<String>,
    pub more: bool,
}

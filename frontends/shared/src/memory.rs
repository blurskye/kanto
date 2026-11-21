//! Plain-language names, limits and edit rules for memory, shared by both clients.

pub mod file;
pub mod result;

use kanto_contracts::{
    memory::{
        MemoryKind, MemoryMode, MemoryScope, MemorySettings, StoredMemory, UpdateMemoryRequest,
    },
    providers::pools::ModelSelection,
};

/// The modes in the order the picker lists them.
pub const MODES: [MemoryMode; 4] = [
    MemoryMode::Off,
    MemoryMode::File,
    MemoryMode::Direct,
    MemoryMode::Agent,
];

/// The kinds in the order the record editor lists them.
pub const KINDS: [MemoryKind; 4] = [
    MemoryKind::Fact,
    MemoryKind::Preference,
    MemoryKind::Lesson,
    MemoryKind::Decision,
];

/// The memory budgets the memory service accepts, in tokens.
pub const BUDGET_TOKENS: std::ops::RangeInclusive<u32> = 256..=8192;

/// What the memory agent's model is called when none is chosen.
pub const SAME_AS_CHAT: &str = "Same as the chat";

pub const fn mode_label(mode: MemoryMode) -> &'static str {
    match mode {
        MemoryMode::Off => "Off",
        MemoryMode::File => "Memory file only",
        MemoryMode::Direct => "Main agent handles memory",
        MemoryMode::Agent => "Dedicated memory agent",
    }
}

pub const fn mode_help(mode: MemoryMode) -> &'static str {
    match mode {
        MemoryMode::Off => "Nothing is saved or remembered.",
        MemoryMode::File => "One memory file that every chat reads. The main agent can edit it.",
        MemoryMode::Direct => "The main agent saves and searches memories itself.",
        MemoryMode::Agent => "A separate agent saves and searches memories for the main agent.",
    }
}

pub const fn scope_label(scope: MemoryScope) -> &'static str {
    match scope {
        MemoryScope::Session => "This chat",
        MemoryScope::Project => "This project",
        MemoryScope::User => "All my chats",
    }
}

/// A typed memory budget, or None when it is not a number the service accepts.
pub fn budget_tokens(text: &str) -> Option<u32> {
    text.parse()
        .ok()
        .filter(|tokens| BUDGET_TOKENS.contains(tokens))
}

/// The memory agent's model in words. Saved settings only hold ids, so a model
/// picked in this session passes the name it was picked by.
pub fn agent_model_name(settings: &MemorySettings, label: Option<&str>) -> String {
    match &settings.agent_model {
        None => SAME_AS_CHAT.into(),
        Some(ModelSelection::PoolAlias { .. }) => label.unwrap_or("Saved pool alias").into(),
        Some(ModelSelection::Direct { model_id, .. }) => label.unwrap_or(model_id).into(),
    }
}

/// Kind, scope, folder and pin on one line, the way both clients list a memory.
pub fn meta(memory: &StoredMemory) -> String {
    let mut parts = vec![memory.kind.label(), scope_label(memory.scope)];
    if !memory.folder.is_empty() {
        parts.push(&memory.folder);
    }
    if memory.pinned {
        parts.push("Pinned");
    }
    parts.join(" · ")
}

/// The saved version with only the pin flipped; unsaved edits are not part of it.
pub fn pin_toggle(base: &StoredMemory, chat_id: i64, mutation_id: String) -> UpdateMemoryRequest {
    UpdateMemoryRequest {
        chat_id,
        id: base.id.clone(),
        expected_version: base.version,
        title: base.title.clone(),
        folder: base.folder.clone(),
        kind: base.kind,
        when: base.when.clone(),
        content: base.content.clone(),
        pinned: !base.pinned,
        mutation_id,
        provenance: Some("user correction".into()),
    }
}

/// The editable parts of one memory as typed, borrowed from whichever editor
/// holds them.
#[derive(Clone, Copy)]
pub struct RecordFields<'a> {
    pub title: &'a str,
    pub folder: &'a str,
    pub kind: MemoryKind,
    pub when: &'a str,
    pub content: &'a str,
}

impl RecordFields<'_> {
    /// Folder and when are saved trimmed (and the folder lowercase), so they
    /// are compared that way.
    pub fn folder_changed(&self, base: &StoredMemory) -> bool {
        canonical_folder(self.folder)
            .as_deref()
            .unwrap_or(self.folder)
            != base.folder
    }

    pub fn when_changed(&self, base: &StoredMemory) -> bool {
        self.when.trim() != base.when.as_deref().unwrap_or_default()
    }

    pub fn changed(&self, base: &StoredMemory) -> bool {
        self.title != base.title
            || self.folder_changed(base)
            || self.kind != base.kind
            || self.when_changed(base)
            || self.content != base.content
    }

    /// What is wrong with the edited fields, in words the user can act on.
    pub fn problem(&self) -> Option<&'static str> {
        if self.title.trim().is_empty() {
            Some("Add a title.")
        } else if self.title.len() > 160 {
            Some("Make the title shorter.")
        } else if self.content.trim().is_empty() {
            Some("Add the memory text.")
        } else if self.content.len() > 16 * 1024 {
            Some("Make the memory text shorter.")
        } else if canonical_folder(self.folder).is_none() {
            Some("Use letters, numbers, - and _ in up to four folders, like personal/health.")
        } else if self.when.trim().len() > 300 {
            Some("Make the note on when it applies shorter.")
        } else {
            None
        }
    }

    /// The edited fields as one full replacement of the saved version.
    pub fn correction(
        &self,
        base: &StoredMemory,
        chat_id: i64,
        mutation_id: String,
    ) -> UpdateMemoryRequest {
        UpdateMemoryRequest {
            chat_id,
            id: base.id.clone(),
            expected_version: base.version,
            title: self.title.to_owned(),
            folder: canonical_folder(self.folder).unwrap_or_else(|| self.folder.to_owned()),
            kind: self.kind,
            when: Some(self.when.trim().to_owned()).filter(|when| !when.is_empty()),
            content: self.content.to_owned(),
            pinned: base.pinned,
            mutation_id,
            provenance: Some("user correction".into()),
        }
    }
}

/// The folder as the memory store keeps it: trimmed, lowercase, up to four
/// segments of letters, digits, `-` and `_`. Empty is the top level.
fn canonical_folder(text: &str) -> Option<String> {
    let folder = text.trim().to_ascii_lowercase();
    let valid = folder.is_empty()
        || (folder.len() <= 120
            && folder.split('/').count() <= 4
            && folder.split('/').all(|segment| {
                !segment.is_empty()
                    && segment.chars().all(|c| {
                        c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_'
                    })
            }));
    valid.then_some(folder)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_contracts::memory::MemoryLifecycle;

    fn stored() -> StoredMemory {
        StoredMemory {
            id: "record".into(),
            version: 7,
            scope: MemoryScope::User,
            scope_id: 0,
            owner_id: "owner".into(),
            title: "Coffee".into(),
            folder: "personal".into(),
            kind: MemoryKind::Preference,
            when: Some("mornings".into()),
            content: "Black, no sugar".into(),
            pinned: false,
            lifecycle: MemoryLifecycle::Active,
            provenance: "explicit".into(),
            sources: vec![],
            desired_embedding_space: None,
            updated_at: "now".into(),
        }
    }

    fn typed(base: &StoredMemory) -> RecordFields<'_> {
        RecordFields {
            title: &base.title,
            folder: &base.folder,
            kind: base.kind,
            when: base.when.as_deref().unwrap_or_default(),
            content: &base.content,
        }
    }

    #[test]
    fn modes_and_scopes_use_plain_names() {
        assert_eq!(
            MODES.map(mode_label),
            [
                "Off",
                "Memory file only",
                "Main agent handles memory",
                "Dedicated memory agent"
            ]
        );
        assert_eq!(
            [
                MemoryScope::Session,
                MemoryScope::Project,
                MemoryScope::User
            ]
            .map(scope_label),
            ["This chat", "This project", "All my chats"]
        );
        assert_eq!(
            KINDS.map(MemoryKind::label),
            ["Fact", "Preference", "Lesson", "Decision"]
        );
    }

    #[test]
    fn budget_must_be_a_whole_number_in_range() {
        assert_eq!(budget_tokens("2000"), Some(2000));
        assert_eq!(budget_tokens("256"), Some(256));
        assert_eq!(budget_tokens("8192"), Some(8192));
        for bad in ["", "255", "8193", "-1", "20.5", "lots"] {
            assert_eq!(budget_tokens(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_direct_model_is_named_by_its_label_or_model() {
        let mut settings = MemorySettings::default();
        assert_eq!(agent_model_name(&settings, None), "Same as the chat");
        settings.agent_model = Some(ModelSelection::Direct {
            provider_id: "provider".into(),
            account_id: "account".into(),
            model_id: "model-1".into(),
            protocol: kanto_contracts::providers::catalog::ModelProtocol::AnthropicMessages,
        });
        assert_eq!(agent_model_name(&settings, None), "model-1");
        assert_eq!(agent_model_name(&settings, Some("Model One")), "Model One");
    }

    #[test]
    fn meta_lists_kind_scope_folder_and_pin() {
        let mut memory = stored();
        assert_eq!(meta(&memory), "Preference · All my chats · personal");
        memory.folder.clear();
        memory.pinned = true;
        assert_eq!(meta(&memory), "Preference · All my chats · Pinned");
    }

    #[test]
    fn pin_toggle_changes_only_the_pin() {
        let base = stored();
        let request = pin_toggle(&base, 9, "mutation".into());
        assert_eq!(request.chat_id, 9);
        assert_eq!(request.expected_version, 7);
        assert!(request.pinned);
        assert_eq!(
            (
                request.title,
                request.folder,
                request.kind,
                request.when,
                request.content
            ),
            (base.title, base.folder, base.kind, base.when, base.content)
        );
    }

    #[test]
    fn correction_sends_normalized_folder_and_blank_when_as_none() {
        let base = StoredMemory {
            folder: String::new(),
            pinned: true,
            ..stored()
        };
        let mut fields = typed(&base);
        fields.folder = "  Work/Deploy ";
        fields.when = "  ";
        assert!(fields.problem().is_none());
        assert!(fields.changed(&base));
        let request = fields.correction(&base, 4, "mutation".into());
        assert_eq!(request.folder, "work/deploy");
        assert_eq!(request.when, None);
        assert!(request.pinned);
        assert_eq!(request.expected_version, 7);
        fields.folder = "no spaces/allowed";
        assert!(fields.problem().is_some());
    }

    #[test]
    fn an_edit_the_store_normalized_is_not_a_change() {
        let base = StoredMemory {
            folder: "work/deploy".into(),
            when: Some("at the end of the sprint".into()),
            ..stored()
        };
        let mut fields = typed(&base);
        fields.folder = "  Work/Deploy ";
        fields.when = "  at the end of the sprint ";
        assert!(!fields.changed(&base));
        fields.title = "";
        assert_eq!(fields.problem(), Some("Add a title."));
    }
}

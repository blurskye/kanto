use super::*;
use kanto_contracts::memory::{MemoryLifecycle, MemoryScope};

fn snapshot(mode: MemoryMode) -> MemorySettingsSnapshot {
    MemorySettingsSnapshot {
        revision: 1,
        settings: MemorySettings {
            mode,
            ..MemorySettings::default()
        },
    }
}
#[test]
fn invalid_budget_draft_is_retained_and_cannot_be_published_as_old_value() {
    let base = snapshot(MemoryMode::Direct);
    let mut draft = SettingsDraft::new(base.clone());
    draft.budget.clear();
    draft.edited();
    assert!(draft.dirty());
    assert!(draft.request().is_none());
    let mut acknowledged = base;
    acknowledged.revision = 2;
    draft.accept(acknowledged);
    assert_eq!(draft.budget, "");
    draft.budget = "1024".into();
    assert_eq!(
        draft.request().unwrap().settings.context_budget_tokens,
        1024
    );
}
#[test]
fn saved_settings_do_not_consume_later_edits_or_composition() {
    let mut draft = SettingsDraft::new(snapshot(MemoryMode::Off));
    draft.value.mode = MemoryMode::Direct;
    draft.edited();
    let request = draft.request().unwrap();
    draft.budget = "512".into();
    draft.edited();
    draft.composing = true;
    draft.accept(MemorySettingsSnapshot {
        revision: 2,
        ..request
    });
    assert_eq!(draft.base.settings.mode, MemoryMode::Direct);
    assert_eq!(draft.budget, "512");
    assert!(draft.composing);
}
#[test]
fn budget_only_applies_while_memory_is_on() {
    let mut draft = SettingsDraft::new(snapshot(MemoryMode::Off));
    draft.budget = "not a number".into();
    draft.edited();
    assert!(!draft.dirty());
    assert!(draft.numbers_valid());
    draft.value.mode = MemoryMode::File;
    assert!(draft.dirty());
    assert!(!draft.numbers_valid());
    assert!(draft.request().is_none());
    draft.budget = "4096".into();
    assert_eq!(
        draft.request().unwrap().settings.context_budget_tokens,
        4096
    );
}
fn stored_memory() -> StoredMemory {
    StoredMemory {
        id: "record".into(),
        version: 3,
        scope: MemoryScope::Project,
        scope_id: 4,
        owner_id: String::new(),
        title: "Deploy".into(),
        folder: "work".into(),
        kind: MemoryKind::Lesson,
        when: Some("on release day".into()),
        content: "Run the checks".into(),
        pinned: false,
        lifecycle: MemoryLifecycle::Active,
        provenance: "explicit".into(),
        sources: vec![],
        desired_embedding_space: None,
        updated_at: "now".into(),
    }
}
#[test]
fn keeping_an_edit_on_a_newer_version_keeps_the_other_changes() {
    let mut editor = RecordEditor::new(stored_memory());
    editor.content = "My wording".into();
    let newer = StoredMemory {
        version: 4,
        folder: "work/release".into(),
        when: None,
        kind: MemoryKind::Decision,
        content: "Their wording".into(),
        ..stored_memory()
    };
    editor.rebase(&newer);
    assert_eq!(editor.base, newer);
    let request = editor.correction(4, "mutation".into());
    assert_eq!(request.expected_version, 4);
    assert_eq!(request.folder, "work/release");
    assert_eq!(request.when, None);
    assert_eq!(request.kind, MemoryKind::Decision);
    assert_eq!(request.content, "My wording");
}
#[test]
fn a_saved_correction_leaves_the_row_clean_when_the_store_normalized_it() {
    let mut editor = RecordEditor::new(stored_memory());
    editor.folder = "  Work/Deploy ".into();
    editor.when = "  at the end of the sprint ".into();
    assert!(editor.dirty());
    editor.base = StoredMemory {
        version: 4,
        folder: "work/deploy".into(),
        when: Some("at the end of the sprint".into()),
        ..stored_memory()
    };
    assert!(!editor.dirty());
    assert_eq!(editor.folder, "  Work/Deploy ");
}
#[test]
fn pagination_belongs_to_the_executed_search_not_the_search_input() {
    let records = RecordPages {
        query: "old query".into(),
        page: Some(MemoryPage {
            records: vec![stored_memory()],
            more: true,
        }),
        ..Default::default()
    };
    assert!(records.can_append("old query"));
    assert!(!records.can_append("new query"));
    assert_eq!(records.page.unwrap().records[0].id, "record");
}
#[test]
fn search_visibility_retains_higher_record_version_without_losing_keyed_editors() {
    let memory = StoredMemory {
        id: "record".into(),
        version: 3,
        scope: MemoryScope::Session,
        scope_id: 1,
        owner_id: String::new(),
        title: "原\r\n".into(),
        folder: "personal/health".into(),
        kind: MemoryKind::Decision,
        when: Some("when it rains".into()),
        content: "e\u{301}\r\n\r▎\n".into(),
        pinned: true,
        lifecycle: MemoryLifecycle::Active,
        provenance: "explicit".into(),
        sources: vec![],
        desired_embedding_space: None,
        updated_at: "now".into(),
    };
    let mut dom = VirtualDom::new_with_props(record_pages, (memory,));
    dom.rebuild_in_place();
}
fn record_pages((memory,): (StoredMemory,)) -> Element {
    use_hook(move || {
        let mut records = RecordPages::default();
        let owner = dioxus::core::current_scope_id();
        records.publish(
            MemoryPage {
                records: vec![memory.clone()],
                more: false,
            },
            false,
            owner,
        );
        let mut retained = records.retained[0].editor;
        retained.write().content = "exact newer\r\n\r▎\n".into();
        retained.write().edited();
        retained.write().composing = true;
        records.publish(
            MemoryPage {
                records: vec![],
                more: false,
            },
            false,
            owner,
        );
        assert_eq!(records.retained[0].observed, memory);
        let mut lower = memory.clone();
        lower.version = 2;
        lower.content = "older".into();
        records.publish(
            MemoryPage {
                records: vec![lower],
                more: false,
            },
            false,
            owner,
        );
        assert_eq!(records.retained[0].observed, memory);
        let mut higher = memory.clone();
        higher.version = 4;
        higher.content = "newer on the server".into();
        records.publish(
            MemoryPage {
                records: vec![higher.clone()],
                more: false,
            },
            false,
            owner,
        );
        assert_eq!(records.retained[0].observed, higher);
        assert_eq!(retained.peek().base, memory);
        assert!(records.retained[0].editor == retained);
        assert_eq!(
            retained.peek().content.as_bytes(),
            b"exact newer\r\n\r\xe2\x96\x8e\n"
        );
        assert!(retained.peek().composing);
        let mut other = memory.clone();
        other.id = "clean".into();
        other.version = 1;
        records.publish(
            MemoryPage {
                records: vec![other.clone()],
                more: false,
            },
            false,
            owner,
        );
        let clean = records.retained[1].editor;
        other.version = 2;
        other.title = "Renamed elsewhere".into();
        records.publish(
            MemoryPage {
                records: vec![other.clone()],
                more: false,
            },
            false,
            owner,
        );
        assert_eq!(clean.peek().base, other);
        assert_eq!(clean.peek().title, "Renamed elsewhere");
        assert!(!clean.peek().dirty());
    });
    rsx! {}
}
#[test]
fn pin_toggle_changes_only_the_pin_and_ignores_unsaved_edits() {
    let base = StoredMemory {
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
    };
    let mut editor = RecordEditor::new(base.clone());
    editor.title = "Unsaved title".into();
    editor.folder = "other".into();
    let request = editor.pin_toggle(9, "mutation".into());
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
    let mut editor = RecordEditor::new(StoredMemory {
        id: "record".into(),
        version: 2,
        scope: MemoryScope::Project,
        scope_id: 4,
        owner_id: String::new(),
        title: "Deploy".into(),
        folder: String::new(),
        kind: MemoryKind::Lesson,
        when: Some("old".into()),
        content: "Run the checks".into(),
        pinned: true,
        lifecycle: MemoryLifecycle::Active,
        provenance: "explicit".into(),
        sources: vec![],
        desired_embedding_space: None,
        updated_at: "now".into(),
    });
    editor.folder = "  Work/Deploy ".into();
    editor.when = "  ".into();
    assert!(editor.problem().is_none());
    let request = editor.correction(4, "mutation".into());
    assert_eq!(request.folder, "work/deploy");
    assert_eq!(request.when, None);
    assert!(request.pinned);
    assert_eq!(request.expected_version, 2);
    editor.folder = "no spaces/allowed".into();
    assert!(editor.problem().is_some());
}

#[test]
fn provider_selection_requires_separate_explicit_consent_and_preserves_exact_request() {
    let mut draft = SettingsDraft::new(snapshot(MemoryMode::Direct));
    draft.value.embedding_descriptor = Some("provider-owned-space".into());
    draft.edited();
    assert!(draft.request().is_none());
    let binding = kanto_contracts::memory::ProviderEmbeddingConsent {
        provider_id: "openai".into(),
        account_id: "my-account".into(),
        model_id: "text-embedding-3-small".into(),
        protocol: kanto_contracts::providers::catalog::ModelProtocol::OpenAiCompatible,
        dimensions: 1536,
        consented_revision: draft.base.revision + 1,
    };
    draft.value.provider_embedding = Some(binding.clone());
    draft.edited();
    assert_eq!(
        draft.request().unwrap().settings.provider_embedding,
        Some(binding)
    );
}

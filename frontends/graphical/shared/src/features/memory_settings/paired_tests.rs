//! Genuine issued pair + registered original root.
use super::records::{export_page, mutate_record};
use super::*;
use crate::features::settings_services::paired_tests::{
    mount, mount_panel, pump, Transport, EXACT,
};
use kanto_client::connection::ClientError;
use kanto_contracts::memory::{MemoryLifecycle, MemoryScope};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
fn settings() -> MemorySettingsSnapshot {
    MemorySettingsSnapshot {
        revision: 4,
        settings: MemorySettings {
            mode: MemoryMode::Direct,
            ..MemorySettings::default()
        },
    }
}
fn memory() -> StoredMemory {
    StoredMemory {
        id: "record-a".into(),
        version: 2,
        scope: MemoryScope::Session,
        scope_id: 1,
        owner_id: String::new(),
        title: EXACT.into(),
        folder: "personal/health".into(),
        kind: MemoryKind::Decision,
        when: Some("when it rains".into()),
        content: EXACT.into(),
        pinned: false,
        lifecycle: MemoryLifecycle::Active,
        provenance: "explicit user".into(),
        sources: vec![],
        desired_embedding_space: None,
        updated_at: "now".into(),
    }
}
fn transport() -> Transport {
    Transport::new(|path, body| match path {
        "/api/settings/context/memory/load" => Ok(serde_json::to_vec(&settings()).unwrap()),
        "/api/embeddings/descriptors" => {
            Ok(serde_json::to_vec(&Vec::<EmbeddingDescriptor>::new()).unwrap())
        }
        "/api/settings/context/memory/inspect" => Ok(serde_json::to_vec(&MemoryPage {
            records: vec![memory()],
            more: false,
        })
        .unwrap()),
        SUBMIT => {
            let submitted: SubmitMemoryOperation =
                serde_json::from_value(body["submitted"].clone()).unwrap();
            let outcome = match &submitted.intent {
                MemoryOperationIntent::Settings(r) => {
                    let mut value = r.value.clone();
                    value.revision += 1;
                    MemoryOperationOutcome::ConfirmedSettings(value)
                }
                MemoryOperationIntent::Correct(r) => {
                    let mut saved = memory();
                    saved.version = r.expected_version + 1;
                    saved.title = r.title.clone();
                    saved.folder = r.folder.clone();
                    saved.kind = r.kind;
                    saved.when = r.when.clone();
                    saved.content = r.content.clone();
                    saved.pinned = r.pinned;
                    MemoryOperationOutcome::ConfirmedMemory(saved)
                }
                MemoryOperationIntent::Delete(r) => {
                    assert!(r.confirmed);
                    let mut saved = memory();
                    saved.version = r.expected_version + 1;
                    saved.content.clear();
                    saved.lifecycle = MemoryLifecycle::Deleted;
                    MemoryOperationOutcome::ConfirmedMemory(saved)
                }
                _ => panic!("no other memory effect"),
            };
            Ok(serde_json::to_vec(&MemoryOperationStatus {
                reference: submitted.reference,
                expected_revision: Some(submitted.intent.expected_revision()),
                outcome,
            })
            .unwrap())
        }
        _ => panic!("unexpected effect: {path}"),
    })
}
fn panel(_: Signal<AppState>) -> Element {
    rsx! {MemorySettingsPanel {chat_id:1, compact: true}}
}
fn panel_without_chat(mut app: Signal<AppState>) -> Element {
    // The panel captures the selected chat when it first renders.
    use_hook(move || app.write().chat.selected_chat = 0);
    rsx! {MemorySettingsPanel {chat_id:0, compact: true}}
}
fn private_calls(transport: &Transport) -> Vec<String> {
    transport
        .calls
        .borrow()
        .iter()
        .filter(|p| p.as_str() != "/api/auth/status")
        .cloned()
        .collect()
}
#[tokio::test]
async fn actual_composed_memory_panel_validates_each_read_and_never_enables_downloads_or_infers() {
    let t = transport();
    let (mut dom, probe) = mount_panel(t.owner().await, Some(panel));
    pump(&mut dom);
    assert_eq!(
        private_calls(&t),
        [
            "/api/settings/context/memory/load",
            "/api/embeddings/descriptors",
            "/api/settings/context/memory/inspect"
        ]
    );
    for call in t
        .calls
        .borrow()
        .windows(3)
        .filter(|w| w[1] != "/api/auth/status")
    {
        assert_eq!(call[0], "/api/auth/status");
        assert_eq!(call[2], "/api/auth/status");
    }
    let app = probe.borrow().app.unwrap();
    assert!(app.peek().auth.binding.is_none());
}
#[tokio::test]
async fn failed_fresh_memory_read_proof_stops_publication_and_next_private_request() {
    let t = transport();
    let release = t.delay("/api/settings/context/memory/load");
    let (mut dom, _) = mount_panel(t.owner().await, Some(panel));
    pump(&mut dom);
    t.status.borrow_mut().authenticated = false;
    release.send(()).unwrap();
    pump(&mut dom);
    assert_eq!(private_calls(&t), ["/api/settings/context/memory/load"]);
    let html = dioxus::ssr::render(&dom);
    assert!(!html.contains("role=\"alert\""));
    assert!(!html.contains("Save memory settings"));
}
#[tokio::test]
async fn settings_positive_exact_cas_and_lost_ack_or_edit_aba_retain_original_request() {
    for stale in [0, 1, 2, 3, 4] {
        let t = transport();
        let (mut dom, probe) = mount(t.owner().await);
        let mut app = probe.borrow().app.unwrap();
        let owner = RequestOwner::runtime(probe.borrow().source.clone().unwrap());
        assert_eq!(owner.revalidate().await, Ok(()));
        let (mut draft, error) = dom.in_scope(ScopeId::APP, || {
            (
                Signal::new(Some(SettingsDraft::new(settings()))),
                Signal::new(None::<String>),
            )
        });
        draft.write().as_mut().unwrap().budget = "1024".into();
        draft.write().as_mut().unwrap().edited();
        app.write().chat.input = EXACT.into();
        app.write().chat.draft_activity.composition(true);
        let release = t.delay(SUBMIT);
        dom.in_scope(ScopeId::APP, || save_settings(draft, error, owner));
        pump(&mut dom);
        let original = draft.peek().as_ref().unwrap().flight.clone().unwrap();
        let original_pair = app
            .peek()
            .auth
            .owner_identity()
            .unwrap()
            .paired()
            .unwrap()
            .clone();
        match stale {
            1 => {
                t.status.borrow_mut().authenticated = false;
            }
            2 => {
                app.write().runtime.selection_epoch = Default::default();
                app.write().runtime.selection_epoch = Default::default();
            }
            3 => {
                draft.with_mut(|d| {
                    let d = d.as_mut().unwrap();
                    d.budget = "512".into();
                    d.edited();
                    d.budget = "1024".into();
                    d.edited();
                    d.composing = true;
                });
            }
            4 => {
                let replacement = t.owner().await;
                app.with_mut(|s| {
                    s.auth.set_paired_owner(replacement);
                    crate::features::chat_sessions::state::synchronize(s);
                });
                app.with_mut(|s| {
                    s.auth.set_paired_owner(original_pair);
                    crate::features::chat_sessions::state::synchronize(s);
                });
            }
            _ => {}
        }
        release.send(()).unwrap();
        pump(&mut dom);
        let d = draft.peek();
        let d = d.as_ref().unwrap();
        if stale == 0 {
            assert!(!d.pending && d.flight.is_none());
            assert_eq!(d.base.revision, 5);
            assert_eq!(d.base.settings.mode, MemoryMode::Direct);
        } else {
            assert!(d.pending);
            assert!(d.owns(&original));
            assert_eq!(d.base.revision, 4);
            assert_eq!(d.flight.as_ref().unwrap().request, original.request);
            assert!(d.request().is_none());
        }
        assert_eq!(app.peek().chat.input.as_bytes(), EXACT.as_bytes());
        assert!(app.peek().chat.draft_activity.composing);
        assert_eq!(private_calls(&t).len(), 1);
    }
}
#[tokio::test]
async fn original_edit_change_during_fresh_preflight_prevents_dispatch_without_releasing_replacement(
) {
    let t = transport();
    let (mut dom, probe) = mount(t.owner().await);
    let owner = RequestOwner::runtime(probe.borrow().source.clone().unwrap());
    let (mut draft, error) = dom.in_scope(ScopeId::APP, || {
        (
            Signal::new(Some(SettingsDraft::new(settings()))),
            Signal::new(None::<String>),
        )
    });
    draft.write().as_mut().unwrap().budget = "1024".into();
    draft.write().as_mut().unwrap().edited();
    let release = t.delay("/api/auth/status");
    dom.in_scope(ScopeId::APP, || save_settings(draft, error, owner));
    pump(&mut dom);
    draft.with_mut(|d| {
        let d = d.as_mut().unwrap();
        d.budget = "512".into();
        d.edited();
    });
    release.send(()).unwrap();
    pump(&mut dom);
    assert!(private_calls(&t).is_empty());
    assert!(!draft.peek().as_ref().unwrap().pending);
    assert_eq!(draft.peek().as_ref().unwrap().budget, "512");
}
#[tokio::test]
async fn scoped_record_correction_and_deletion_positive_or_project_aba_keep_exact_frozen_identity()
{
    for deletion in [false, true] {
        for stale in [false, true] {
            let t = transport();
            let (mut dom, probe) = mount(t.owner().await);
            let mut app = probe.borrow().app.unwrap();
            let owner = RequestOwner::view(probe.borrow().source.clone().unwrap());
            assert_eq!(owner.revalidate().await, Ok(()));
            let (mut editor, mut records, generation, error) = dom.in_scope(ScopeId::APP, || {
                (
                    Signal::new(RecordEditor::new(memory())),
                    Signal::new(RecordPages::default()),
                    Signal::new(0u64),
                    Signal::new(None::<String>),
                )
            });
            let scope = records.origin_scope();
            dom.in_scope(ScopeId::APP, || {
                records.write().publish(
                    MemoryPage {
                        records: vec![memory()],
                        more: false,
                    },
                    false,
                    scope,
                )
            });
            editor.write().content = format!("{EXACT}new\r");
            editor.write().edited();
            let d = editor.peek().clone();
            let request = if deletion {
                RecordRequest::Delete {
                    chat: 1,
                    id: d.base.id.clone(),
                    version: d.base.version,
                    mutation: "original-delete".into(),
                }
            } else {
                RecordRequest::Correct(UpdateMemoryRequest {
                    chat_id: 1,
                    id: d.base.id.clone(),
                    expected_version: d.base.version,
                    title: d.title.clone(),
                    folder: d.folder.clone(),
                    kind: d.base.kind,
                    when: None,
                    content: d.content.clone(),
                    pinned: d.base.pinned,
                    mutation_id: "original-correct".into(),
                    provenance: None,
                })
            };
            let flight = RecordFlight {
                identity: Default::default(),
                owner,
                request,
                edit: d.edit,
            };
            let release = t.delay(SUBMIT);
            dom.in_scope(ScopeId::APP, || {
                mutate_record(editor, flight.clone(), records, generation, error)
            });
            pump(&mut dom);
            if stale {
                app.with_mut(|s| {
                    s.projects.selected_id = Some("project-b".into());
                    s.ui.project_selection_view = Default::default();
                });
                app.with_mut(|s| {
                    s.projects.selected_id = Some("project-a".into());
                    s.ui.project_selection_view = Default::default();
                });
                editor.write().content = EXACT.into();
                editor.write().edited();
                editor.write().composing = true;
            }
            release.send(()).unwrap();
            pump(&mut dom);
            if stale {
                assert!(editor.peek().owns(&flight));
                assert_eq!(editor.peek().base.version, 2);
                assert_eq!(editor.peek().content.as_bytes(), EXACT.as_bytes());
                assert!(editor.peek().composing);
                assert_eq!(records.peek().page.as_ref().unwrap().records.len(), 1);
            } else {
                assert!(editor.peek().flight.is_none());
                assert_eq!(editor.peek().base.version, 3);
                assert_eq!(
                    records.peek().page.as_ref().unwrap().records.len(),
                    if deletion { 0 } else { 1 }
                );
            }
            assert_eq!(private_calls(&t).len(), 1);
        }
    }
}
#[tokio::test]
async fn export_exact_json_and_scoped_query_cursor_are_fenced_before_and_after_failure() {
    let encoded = serde_json::to_string_pretty(&MemoryPage {
        records: vec![memory()],
        more: false,
    })
    .unwrap();
    let expected = encoded.clone();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    let t = Transport::new(move |path, body| {
        assert_eq!(path, "/api/settings/context/memory/export");
        sink.borrow_mut().push(body);
        Ok(serde_json::to_vec(&encoded).unwrap())
    });
    let (mut dom, probe) = mount(t.owner().await);
    let owner = RequestOwner::view(probe.borrow().source.clone().unwrap());
    let (page, generation, error) = dom.in_scope(ScopeId::APP, || {
        (
            Signal::new(None::<ExportPage>),
            Signal::new(0u64),
            Signal::new(None::<String>),
        )
    });
    dom.in_scope(ScopeId::APP, || {
        export_page(
            owner.clone(),
            1,
            Some("literal\r\n▎".into()),
            page,
            generation,
            error,
        )
    });
    pump(&mut dom);
    assert_eq!(
        page.peek().as_ref().unwrap().text.as_bytes(),
        expected.as_bytes()
    );
    assert_eq!(seen.borrow()[0]["after"], "literal\r\n▎");
    let release = t.delay("/api/settings/context/memory/export");
    dom.in_scope(ScopeId::APP, || {
        export_page(owner, 1, None, page, generation, error)
    });
    pump(&mut dom);
    t.status.borrow_mut().authenticated = false;
    release.send(()).unwrap();
    pump(&mut dom);
    assert_eq!(
        page.peek().as_ref().unwrap().text.as_bytes(),
        expected.as_bytes()
    );
    assert_eq!(t.calls.borrow().last().unwrap(), "/api/auth/status");
    let source = probe.borrow().source.clone().unwrap();
    assert!(
        requests::records(&RequestOwner::view(source), || true, 1, String::new(), None)
            .await
            .is_err()
    );
}
#[tokio::test]
async fn embedding_unknown_is_inspected_by_original_id_without_regenerating_or_replaying_download()
{
    use kanto_contracts::memory::{EmbeddingInitialization, EmbeddingInitializationState};
    let t = Transport::new(|path, body| match path {
        "/api/settings/context/memory/embedding-status" => {
            assert_eq!(body["operation_id"], "original-init");
            Ok(serde_json::to_vec(&EmbeddingInitialization {
                operation_id: "original-init".into(),
                descriptor_id: "saved-descriptor".into(),
                state: EmbeddingInitializationState::Completed,
            })
            .unwrap())
        }
        _ => panic!("unexpected effect: {path}"),
    });
    let (mut dom, probe) = mount(t.owner().await);
    let owner = RequestOwner::runtime(probe.borrow().source.clone().unwrap());
    let (intent, state, generation, error) = dom.in_scope(ScopeId::APP, || {
        (
            Signal::new(Some(EmbeddingIntent {
                owner,
                operation: "original-init".into(),
                revision: 4,
                descriptor: "saved-descriptor".into(),
                edit: 0,
            })),
            Signal::new(None::<EmbeddingInitialization>),
            Signal::new(0u64),
            Signal::new(None::<String>),
        )
    });
    dom.in_scope(ScopeId::APP, || {
        check_embedding(intent, state, generation, error)
    });
    pump(&mut dom);
    assert_eq!(
        state.peek().as_ref().unwrap().state,
        EmbeddingInitializationState::Completed
    );
    assert_eq!(intent.peek().as_ref().unwrap().operation, "original-init");
    assert_eq!(
        private_calls(&t),
        ["/api/settings/context/memory/embedding-status"]
    );
}
#[tokio::test]
async fn typed_error_is_freshly_validated_and_retired_original_root_cannot_dispatch() {
    let t = Transport::new(|_, _| Err(ClientError::Offline));
    let (dom, probe) = mount(t.owner().await);
    let source = probe.borrow().source.clone().unwrap();
    let owner = RequestOwner::runtime(source.clone());
    assert!(matches!(
        requests::settings(&owner, || true).await,
        Err(ClientError::Offline)
    ));
    assert_eq!(t.calls.borrow().last().unwrap(), "/api/auth/status");
    let relay = probe.borrow().relay.clone().unwrap();
    dom.in_scope(ScopeId::APP, || relay.retire(&relay.capture()).unwrap());
    let count = t.calls.borrow().len();
    assert!(requests::settings(&owner, || true).await.is_err());
    let fresh = dom.in_scope(ScopeId::APP, || {
        RequestOwner::runtime(run_view::capture(source.app))
    });
    assert!(requests::settings(&fresh, || true).await.is_err());
    assert_eq!(t.calls.borrow().len(), count);
}
#[tokio::test]
async fn initialization_revision_refusal_releases_the_pending_intent_and_keeps_the_draft() {
    let t = Transport::new(|path, _| match path {
        "/api/settings/context/memory/initialize-embedding" => Err(ClientError::Conflict),
        _ => panic!("unexpected effect: {path}"),
    });
    let (mut dom, probe) = mount(t.owner().await);
    let owner = RequestOwner::runtime(probe.borrow().source.clone().unwrap());
    let mut base = settings();
    base.settings.embedding_descriptor = Some("saved-descriptor".into());
    let (draft, intent, state, generation, error) = dom.in_scope(ScopeId::APP, || {
        (
            Signal::new(Some(SettingsDraft::new(base.clone()))),
            Signal::new(None),
            Signal::new(None),
            Signal::new(0),
            Signal::new(None),
        )
    });
    dom.in_scope(ScopeId::APP, || {
        initialize_embedding(draft, intent, state, generation, error, owner)
    });
    pump(&mut dom);
    assert!(intent.peek().is_none());
    assert!(state.peek().is_none());
    assert_eq!(draft.peek().as_ref().unwrap().base, base);
    assert!(error
        .peek()
        .as_ref()
        .unwrap()
        .contains("Review saved version"));
}

#[tokio::test]
async fn original_initialization_unknown_retains_id_and_inspects_without_replaying_or_replacing_newer_draft(
) {
    use kanto_contracts::memory::{EmbeddingInitialization, EmbeddingInitializationState};
    let operation = Rc::new(RefCell::new(None::<String>));
    let stored = operation.clone();
    let t = Transport::new(move |path, body| match path {
        "/api/settings/context/memory/initialize-embedding" => {
            assert!(stored.borrow().is_none());
            *stored.borrow_mut() = Some(body["operation_id"].as_str().unwrap().into());
            Err(ClientError::Offline)
        }
        "/api/settings/context/memory/embedding-status" => {
            assert_eq!(body["operation_id"].as_str(), stored.borrow().as_deref());
            Ok(serde_json::to_vec(&EmbeddingInitialization {
                operation_id: stored.borrow().clone().unwrap(),
                descriptor_id: "saved-descriptor".into(),
                state: EmbeddingInitializationState::Completed,
            })
            .unwrap())
        }
        _ => panic!("unexpected effect: {path}"),
    });
    let (mut dom, probe) = mount(t.owner().await);
    let owner = RequestOwner::runtime(probe.borrow().source.clone().unwrap());
    let mut base = settings();
    base.settings.embedding_descriptor = Some("saved-descriptor".into());
    let (mut draft, intent, state, generation, error) = dom.in_scope(ScopeId::APP, || {
        (
            Signal::new(Some(SettingsDraft::new(base))),
            Signal::new(None::<EmbeddingIntent>),
            Signal::new(None::<EmbeddingInitialization>),
            Signal::new(0u64),
            Signal::new(None::<String>),
        )
    });
    dom.in_scope(ScopeId::APP, || {
        initialize_embedding(draft, intent, state, generation, error, owner.clone())
    });
    pump(&mut dom);
    let original = intent.peek().clone().unwrap();
    assert!(state.peek().is_none());
    assert_eq!(original.operation, operation.borrow().clone().unwrap());
    draft.with_mut(|d| {
        let d = d.as_mut().unwrap();
        d.budget = EXACT.into();
        d.edited();
        d.composing = true;
        d.value.embedding_descriptor = Some("newer-unsaved-descriptor".into());
    });
    dom.in_scope(ScopeId::APP, || {
        initialize_embedding(draft, intent, state, generation, error, owner)
    });
    pump(&mut dom);
    dom.in_scope(ScopeId::APP, || {
        check_embedding(intent, state, generation, error)
    });
    pump(&mut dom);
    assert_eq!(
        intent.peek().as_ref().unwrap().operation,
        original.operation
    );
    assert_eq!(
        state.peek().as_ref().unwrap().state,
        EmbeddingInitializationState::Completed
    );
    assert_eq!(
        draft.peek().as_ref().unwrap().budget.as_bytes(),
        EXACT.as_bytes()
    );
    assert!(draft.peek().as_ref().unwrap().composing);
    assert_eq!(
        private_calls(&t),
        [
            "/api/settings/context/memory/initialize-embedding",
            "/api/settings/context/memory/embedding-status"
        ]
    );
}
#[tokio::test]
async fn generic_memory_conflict_is_unknown_not_receipt_of_a_refused_post_commit_readback() {
    let t = Transport::new(|_, _| Err(ClientError::Conflict));
    let (mut dom, probe) = mount(t.owner().await);
    let owner = RequestOwner::runtime(probe.borrow().source.clone().unwrap());
    let (mut draft, error) = dom.in_scope(ScopeId::APP, || {
        (
            Signal::new(Some(SettingsDraft::new(settings()))),
            Signal::new(None::<String>),
        )
    });
    draft.write().as_mut().unwrap().budget = "1024".into();
    draft.write().as_mut().unwrap().edited();
    dom.in_scope(ScopeId::APP, || save_settings(draft, error, owner));
    pump(&mut dom);
    assert!(
        draft.peek().as_ref().unwrap().pending && draft.peek().as_ref().unwrap().flight.is_some()
    );
    assert_eq!(private_calls(&t).len(), 1);
}
fn retained_panel(mut app: Signal<AppState>) -> Element {
    let editor = use_context_provider(MemoryEditor::new);
    let owner = use_hook(move || RequestOwner::runtime(run_view::capture(app)));
    let control = app.read().chat.input.clone();
    use_effect(move || {
        let control = app.read().chat.input.clone();
        if control == "save-retained" && editor.draft.peek().as_ref().is_some_and(|d| !d.pending) {
            let mut draft = editor.draft;
            draft.with_mut(|d| {
                let d = d.as_mut().unwrap();
                d.budget = "1024".into();
                d.edited();
            });
            save_settings(draft, editor.error, owner.clone());
        }
    });
    rsx! {if control!="hide-child"{MemorySettingsPanel {chat_id:1, compact: true}}}
}
#[tokio::test]
async fn root_supplied_same_memory_graph_retains_unknown_across_child_disposal_and_reopen_without_replay(
) {
    let t = transport();
    let (mut dom, probe) = mount_panel(t.owner().await, Some(retained_panel));
    pump(&mut dom);
    let mut app = probe.borrow().app.unwrap();
    let release = t.delay(SUBMIT);
    app.write().chat.input = "save-retained".into();
    pump(&mut dom);
    assert_eq!(
        private_calls(&t)
            .iter()
            .filter(|p| p.as_str() == SUBMIT)
            .count(),
        1
    );
    app.write().chat.input = "hide-child".into();
    pump(&mut dom);
    t.status.borrow_mut().authenticated = false;
    release.send(()).unwrap();
    pump(&mut dom);
    t.status.borrow_mut().authenticated = true;
    app.write().chat.input = "reopen-child".into();
    pump(&mut dom);
    let html = dioxus::ssr::render(&dom);
    assert!(html.contains("Save memory settings"));
    assert!(html.contains("1024"));
    assert!(html.contains("Check or retry save"));
    assert_eq!(
        private_calls(&t)
            .iter()
            .filter(|p| p.as_str() == SUBMIT)
            .count(),
        1
    );
}

fn file_transport(
    text: &'static str,
    save: impl Fn(serde_json::Value) -> Result<Vec<u8>, ClientError> + 'static,
) -> Transport {
    Transport::new(move |path, body| match path {
        "/api/settings/context/memory/load" => Ok(serde_json::to_vec(&MemorySettingsSnapshot {
            revision: 4,
            settings: MemorySettings {
                mode: MemoryMode::File,
                ..MemorySettings::default()
            },
        })
        .unwrap()),
        "/api/embeddings/descriptors" => {
            Ok(serde_json::to_vec(&Vec::<EmbeddingDescriptor>::new()).unwrap())
        }
        "/api/settings/context/memory/file/load" => Ok(serde_json::to_vec(text).unwrap()),
        "/api/settings/context/memory/file/save" => save(body),
        _ => panic!("unexpected effect: {path}"),
    })
}
#[tokio::test]
async fn file_mode_shows_the_memory_file_editor_and_no_memory_list() {
    let t = file_transport("Likes tea.\n", |_| panic!("nothing is saved"));
    let (mut dom, _) = mount_panel(t.owner().await, Some(panel));
    pump(&mut dom);
    assert_eq!(
        private_calls(&t),
        [
            "/api/settings/context/memory/load",
            "/api/embeddings/descriptors",
            "/api/settings/context/memory/file/load"
        ]
    );
    let html = dioxus::ssr::render(&dom);
    assert!(html.contains("Likes tea."));
    assert!(html.contains("Save file"));
    assert!(html.contains("Memory budget (tokens)"));
    assert!(!html.contains("Saved memories"));
    assert!(!html.contains("Search memories"));
    assert!(!html.contains("Embeddings"));
}
#[tokio::test]
async fn mode_picker_lists_the_four_modes_in_order_and_hides_the_agent_model() {
    let t = transport();
    let (mut dom, _) = mount_panel(t.owner().await, Some(panel));
    pump(&mut dom);
    let html = dioxus::ssr::render(&dom);
    let mut from = 0;
    for label in [
        "Off",
        "Memory file only",
        "Main agent handles memory",
        "Dedicated memory agent",
    ] {
        let at = html[from..]
            .find(&format!(">{label}</option>"))
            .unwrap_or_else(|| panic!("{label} is missing or out of order"));
        from += at;
    }
    assert!(!html.contains("Agent model"));
    assert!(html.contains("Memory budget (tokens)"));
    assert!(html.contains("Saved memories"));
}

#[tokio::test]
async fn off_mode_keeps_saved_memories_accessible_without_enabling_memory() {
    let html = page_for(MemorySettings::default()).await;
    assert!(html.contains("Off until you turn it on"));
    assert!(html.contains("Tokens per lookup"));
    assert!(html.contains("Saved memories"));
    assert!(html.contains("Search memories"));
    let toggle = html.split("aria-label=\"Enable memory\"").nth(1).unwrap();
    let toggle = toggle.split('>').next().unwrap();
    assert!(!toggle.contains("checked"), "{toggle}");
}

#[tokio::test]
async fn memory_off_does_not_request_record_apis_that_require_memory_to_be_on() {
    let t = Transport::new(move |path, _| match path {
        "/api/settings/context/memory/load" => Ok(serde_json::to_vec(&MemorySettingsSnapshot {
            revision: 4,
            settings: MemorySettings::default(),
        })
        .unwrap()),
        "/api/embeddings/descriptors" => {
            Ok(serde_json::to_vec(&Vec::<EmbeddingDescriptor>::new()).unwrap())
        }
        "/api/provider/pools/list" => Err(ClientError::Offline),
        _ => panic!("unexpected effect while memory is off: {path}"),
    });
    let (mut dom, _) = mount_panel(t.owner().await, Some(panel));
    pump(&mut dom);
    let calls = private_calls(&t);
    assert!(calls.contains(&"/api/settings/context/memory/load".to_string()));
    assert!(!calls.contains(&"/api/settings/context/memory/inspect".to_string()));
    assert!(!calls.contains(&"/api/settings/context/memory/index".to_string()));
    let html = dioxus::ssr::render(&dom);
    assert!(html.contains("Turn on memory to browse"));
    assert!(!html.contains("Memories could not be loaded"));
}

#[tokio::test]
async fn failed_record_page_keeps_the_search_and_old_records_until_recovery() {
    let first = std::cell::Cell::new(true);
    let t = Transport::new(move |path, body| {
        assert_eq!(path, "/api/settings/context/memory/inspect");
        assert_eq!(body["after"], "record-a");
        if first.replace(false) {
            return Err(ClientError::Offline);
        }
        let mut next = memory();
        next.id = "record-b".into();
        Ok(serde_json::to_vec(&MemoryPage {
            records: vec![next],
            more: false,
        })
        .unwrap())
    });
    let (mut dom, probe) = mount(t.owner().await);
    let owner = RequestOwner::view(probe.borrow().source.clone().unwrap());
    let records = dom.in_scope(ScopeId::APP, || {
        let records = Signal::new(RecordPages {
            query: "find".into(),
            page: Some(MemoryPage {
                records: vec![memory()],
                more: true,
            }),
            ..RecordPages::default()
        });
        super::records::search_records(
            owner,
            1,
            Signal::new("find".into()),
            Signal::new(0),
            records,
            Signal::new(0),
            true,
        );
        records
    });
    pump(&mut dom);
    assert!(records.peek().can_append("find"));
    assert_eq!(
        records.peek().page.as_ref().unwrap().records,
        vec![memory()]
    );
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    pump(&mut dom);
    let resolved = records.peek();
    assert_eq!(resolved.query, "find");
    assert_eq!(resolved.page.as_ref().unwrap().records[1].id, "record-b");
    assert!(!resolved.can_append("find"));
}

/// The saved settings with an empty memory list, for a page that only reads.
async fn page_for(settings: MemorySettings) -> String {
    let t = Transport::new(move |path, _| match path {
        "/api/settings/context/memory/load" => Ok(serde_json::to_vec(&MemorySettingsSnapshot {
            revision: 4,
            settings: settings.clone(),
        })
        .unwrap()),
        "/api/embeddings/descriptors" => {
            Ok(serde_json::to_vec(&Vec::<EmbeddingDescriptor>::new()).unwrap())
        }
        "/api/settings/context/memory/inspect" => Ok(serde_json::to_vec(&MemoryPage {
            records: vec![],
            more: false,
        })
        .unwrap()),
        "/api/provider/pools/list" => Err(ClientError::Offline),
        _ => panic!("unexpected effect: {path}"),
    });
    let (mut dom, _) = mount_panel(t.owner().await, Some(panel));
    pump(&mut dom);
    dioxus::ssr::render(&dom)
}
#[tokio::test]
async fn agent_mode_has_one_model_control_that_starts_as_the_chats_model() {
    let html = page_for(MemorySettings {
        mode: MemoryMode::Agent,
        ..MemorySettings::default()
    })
    .await;
    assert!(html.contains("Agent model"));
    assert!(html.contains("Same as the chat"));
    assert!(!html.contains("Choose a model"));
}
#[tokio::test]
async fn index_progress_stays_quiet_even_when_an_embedding_model_is_saved() {
    let off = page_for(MemorySettings {
        mode: MemoryMode::Direct,
        ..MemorySettings::default()
    })
    .await;
    assert!(off.contains("Export"));
    assert!(!off.contains("Refresh index status"));
    assert!(!off.contains("Indexing:"));
    let on = page_for(MemorySettings {
        mode: MemoryMode::Direct,
        embedding_descriptor: Some("space".into()),
        ..MemorySettings::default()
    })
    .await;
    assert!(on.contains("Export"));
    assert!(!on.contains("Refresh index status"));
    assert!(!on.contains("Indexing:"));
}
#[tokio::test]
async fn file_save_sends_loaded_and_typed_text_and_a_conflict_keeps_the_typed_text() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    let conflict = Rc::new(Cell::new(false));
    let refuse = conflict.clone();
    let t = file_transport("loaded\n", move |body| {
        sink.borrow_mut().push(body);
        if refuse.get() {
            Err(ClientError::Conflict)
        } else {
            Ok(b"null".to_vec())
        }
    });
    let (mut dom, probe) = mount(t.owner().await);
    let owner = RequestOwner::runtime(probe.borrow().source.clone().unwrap());
    let mut draft = dom.in_scope(ScopeId::APP, || {
        Signal::new(Some(FileDraft::new("loaded\n".into())))
    });
    draft.with_mut(|f| f.as_mut().unwrap().text = EXACT.into());
    dom.in_scope(ScopeId::APP, || file::save_file(draft, owner.clone()));
    pump(&mut dom);
    assert_eq!(seen.borrow()[0]["expected"], "loaded\n");
    assert_eq!(seen.borrow()[0]["text"], EXACT);
    {
        let f = draft.peek();
        let f = f.as_ref().unwrap();
        assert_eq!(f.loaded.as_bytes(), EXACT.as_bytes());
        assert!(!f.dirty() && f.state == FileState::Ready);
    }
    conflict.set(true);
    let newer = format!("{EXACT}more");
    draft.with_mut(|f| f.as_mut().unwrap().text = newer.clone());
    dom.in_scope(ScopeId::APP, || file::save_file(draft, owner));
    pump(&mut dom);
    assert_eq!(seen.borrow()[1]["expected"], EXACT);
    let f = draft.peek();
    let f = f.as_ref().unwrap();
    assert_eq!(f.text, newer);
    assert_eq!(f.loaded.as_bytes(), EXACT.as_bytes());
    assert!(f.state == FileState::Changed);
}
#[tokio::test]
async fn reloading_the_file_never_replaces_unsaved_text() {
    let t = file_transport("changed elsewhere\n", |_| panic!("nothing is saved"));
    let (mut dom, probe) = mount(t.owner().await);
    let owner = RequestOwner::runtime(probe.borrow().source.clone().unwrap());
    let (mut draft, reading, error) = dom.in_scope(ScopeId::APP, || {
        (
            Signal::new(Some(FileDraft::new("loaded\n".into()))),
            Signal::new(false),
            Signal::new(None::<String>),
        )
    });
    draft.with_mut(|f| f.as_mut().unwrap().text = "my edit\n".into());
    dom.in_scope(ScopeId::APP, || {
        file::reload_file(draft, reading, error, owner)
    });
    pump(&mut dom);
    let f = draft.peek();
    let f = f.as_ref().unwrap();
    assert_eq!(f.text, "my edit\n");
    assert_eq!(f.incoming.as_deref(), Some("changed elsewhere\n"));
    assert_eq!(
        private_calls(&t),
        ["/api/settings/context/memory/file/load"]
    );
    assert!(!*reading.peek());
}
#[tokio::test]
async fn only_one_file_read_runs_at_a_time() {
    let t = file_transport("newest\n", |_| panic!("nothing is saved"));
    let (mut dom, probe) = mount(t.owner().await);
    let owner = RequestOwner::runtime(probe.borrow().source.clone().unwrap());
    let (draft, reading, error) = dom.in_scope(ScopeId::APP, || {
        (
            Signal::new(Some(FileDraft::new("loaded\n".into()))),
            Signal::new(false),
            Signal::new(None::<String>),
        )
    });
    let release = t.delay("/api/settings/context/memory/file/load");
    dom.in_scope(ScopeId::APP, || {
        file::reload_file(draft, reading, error, owner.clone())
    });
    pump(&mut dom);
    assert!(*reading.peek());
    dom.in_scope(ScopeId::APP, || {
        file::reload_file(draft, reading, error, owner)
    });
    pump(&mut dom);
    assert_eq!(
        private_calls(&t),
        ["/api/settings/context/memory/file/load"]
    );
    release.send(()).unwrap();
    pump(&mut dom);
    assert!(!*reading.peek());
    assert_eq!(draft.peek().as_ref().unwrap().text, "newest\n");
    assert_eq!(
        private_calls(&t),
        ["/api/settings/context/memory/file/load"]
    );
}
#[tokio::test]
async fn the_memory_file_loads_even_when_the_embedding_models_cannot_be_listed() {
    let t = Transport::new(|path, _| match path {
        "/api/settings/context/memory/load" => Ok(serde_json::to_vec(&MemorySettingsSnapshot {
            revision: 4,
            settings: MemorySettings {
                mode: MemoryMode::File,
                ..MemorySettings::default()
            },
        })
        .unwrap()),
        "/api/embeddings/descriptors" => Err(ClientError::Offline),
        "/api/settings/context/memory/file/load" => Ok(serde_json::to_vec("Likes tea.\n").unwrap()),
        _ => panic!("unexpected effect: {path}"),
    });
    let (mut dom, _) = mount_panel(t.owner().await, Some(panel));
    pump(&mut dom);
    assert_eq!(
        private_calls(&t),
        [
            "/api/settings/context/memory/load",
            "/api/embeddings/descriptors",
            "/api/settings/context/memory/file/load"
        ]
    );
    let html = dioxus::ssr::render(&dom);
    assert!(html.contains("Likes tea."));
    assert!(!html.contains("role=\"alert\""));
}
fn file_panel(app: Signal<AppState>) -> Element {
    let editor = use_context_provider(MemoryEditor::new);
    use_effect(move || {
        if app.read().chat.input == "leave-file" {
            let (mut draft, mut file) = (editor.draft, editor.file);
            draft.with_mut(|d| {
                if let Some(d) = d {
                    d.value.mode = MemoryMode::Off;
                    d.edited();
                }
            });
            file.with_mut(|f| {
                if let Some(f) = f {
                    f.text = "my edit".into();
                }
            });
        }
    });
    rsx! {MemorySettingsPanel {chat_id:1, compact: true}}
}
#[tokio::test]
async fn unsaved_file_text_stops_the_mode_being_saved_away_from_file() {
    let t = file_transport("loaded\n", |_| panic!("nothing is saved"));
    let (mut dom, probe) = mount_panel(t.owner().await, Some(file_panel));
    pump(&mut dom);
    let mut app = probe.borrow().app.unwrap();
    let help = "Save or reload the memory file before changing the mode.";
    assert!(!dioxus::ssr::render(&dom).contains(help));
    app.write().chat.input = "leave-file".into();
    pump(&mut dom);
    assert!(dioxus::ssr::render(&dom).contains(help));
}
#[tokio::test]
async fn pinning_saves_the_stored_fields_with_only_the_pin_changed_and_keeps_edits() {
    let t = transport();
    let (mut dom, probe) = mount(t.owner().await);
    let owner = RequestOwner::view(probe.borrow().source.clone().unwrap());
    let (mut editor, mut records, generation, error) = dom.in_scope(ScopeId::APP, || {
        (
            Signal::new(RecordEditor::new(memory())),
            Signal::new(RecordPages::default()),
            Signal::new(0u64),
            Signal::new(None::<String>),
        )
    });
    let scope = records.origin_scope();
    dom.in_scope(ScopeId::APP, || {
        records.write().publish(
            MemoryPage {
                records: vec![memory()],
                more: false,
            },
            false,
            scope,
        )
    });
    editor.write().title = "unsaved title".into();
    editor.write().edited();
    let d = editor.peek().clone();
    let flight = RecordFlight {
        identity: Default::default(),
        owner,
        request: RecordRequest::Correct(d.pin_toggle(1, "pin-record".into())),
        edit: d.edit,
    };
    dom.in_scope(ScopeId::APP, || {
        mutate_record(editor, flight, records, generation, error)
    });
    pump(&mut dom);
    let e = editor.peek();
    assert!(e.flight.is_none() && e.base.pinned && e.base.version == 3);
    assert_eq!(e.title, "unsaved title");
    let page = records.peek();
    let saved = &page.page.as_ref().unwrap().records[0];
    assert!(saved.pinned);
    assert_eq!(saved.title.as_bytes(), EXACT.as_bytes());
    assert_eq!(saved.folder, "personal/health");
    assert_eq!(saved.when.as_deref(), Some("when it rains"));
    assert_eq!(private_calls(&t), [SUBMIT]);
}
#[tokio::test]
async fn memory_settings_without_a_chat_lists_my_memories_read_only() {
    let t = transport();
    let (mut dom, _) = mount_panel(t.owner().await, Some(panel_without_chat));
    pump(&mut dom);
    assert!(private_calls(&t).contains(&"/api/settings/context/memory/inspect".to_string()));
    let html = dioxus::ssr::render(&dom);
    assert!(html.contains("Saved memories"));
    assert!(html.contains(EXACT));
    assert!(html.contains(
        "Project and chat memories are listed when Settings is opened from a saved chat"
    ));
    assert!(!html.contains("Open the saved chat or project"));
    assert!(!html.contains("Delete "));
    assert!(!html.contains(">Pin<"));
}

fn desktop_panel(app: Signal<AppState>) -> Element {
    let editor = use_context_provider(MemoryEditor::new);
    use_effect(move || {
        if app.read().chat.input == "edit-desktop" {
            let mut draft = editor.draft;
            draft.with_mut(|d| {
                if let Some(d) = d.as_mut().filter(|d| d.budget != "1024") {
                    d.budget = "1024".into();
                    d.edited();
                }
            });
        }
    });
    rsx! {MemorySettingsPanel {chat_id:1}}
}
#[tokio::test]
async fn memory_settings_desktop_rows_save_each_change_once() {
    let t = transport();
    let (mut dom, probe) = mount_panel(t.owner().await, Some(desktop_panel));
    pump(&mut dom);
    let html = dioxus::ssr::render(&dom);
    for label in [
        "Enable memory",
        "Mode",
        "Main agent handles memory",
        "Memory size",
        "Embeddings",
        "Saved memories",
        "Search memories",
        "All memories",
    ] {
        assert!(html.contains(label), "missing {label}");
    }
    assert!(!html.contains("<select"));
    assert!(!html.contains("Save memory settings"));
    let submits = |t: &Transport| {
        private_calls(t)
            .iter()
            .filter(|p| p.as_str() == SUBMIT)
            .count()
    };
    assert_eq!(submits(&t), 0);
    let mut app = probe.borrow().app.unwrap();
    app.write().chat.input = "edit-desktop".into();
    pump(&mut dom);
    pump(&mut dom);
    assert_eq!(submits(&t), 1);
}

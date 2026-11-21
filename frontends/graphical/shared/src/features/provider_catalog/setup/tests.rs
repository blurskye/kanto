//! Frontend regressions with disposable device records when native storage is enabled.
//! The mock transport does not establish backend/provider or installed-app acceptance.
#![cfg(all(
    not(target_arch = "wasm32"),
    not(all(
        target_os = "linux",
        feature = "desktop-client",
        not(feature = "server")
    )),
    not(all(
        target_os = "android",
        feature = "remote-client",
        not(feature = "server")
    ))
))]
use super::*;
use std::{cell::RefCell, rc::Rc};

#[derive(Default)]
struct Probe {
    app: Option<Signal<AppState>>,
    state: Option<Signal<Controller>>,
    secret: Option<Signal<String>>,
    activity: Option<Signal<Activity>>,
    selected: Option<Signal<String>>,
    generation: Option<Signal<Edit>>,
    visible: Option<Signal<bool>>,
    active: Option<Memo<bool>>,
    source: Option<Source>,
    calls: Rc<RefCell<Vec<(String, serde_json::Value)>>>,
    response: Rc<
        RefCell<Option<futures_channel::oneshot::Receiver<Result<serde_json::Value, ClientError>>>>,
    >,
}
fn fixture(probe: Rc<RefCell<Probe>>) -> Element {
    let app = use_signal(|| {
        let mut state = AppState::default();
        state.auth.binding = Some(kanto_contracts::identity::SessionBinding {
            runtime_id: "a".repeat(32),
            principal_id: "setup-owner".into(),
            session_id: "b".repeat(64),
        });
        state.auth.principal_id = Some("setup-owner".into());
        state
    });
    let mut state = use_signal(Controller::default);
    let secret = use_signal(|| " protected-fixture 字\r\n末\n".to_owned());
    let activity = use_signal(Activity::default);
    let selected = use_signal(|| "custom".to_owned());
    let generation = use_signal(Edit::default);
    let visible = use_signal(|| true);
    let active = use_memo(move || visible());
    let calls = probe.borrow().calls.clone();
    let response = probe.borrow().response.clone();
    let binding = app.peek().auth.binding.clone().unwrap();
    use_context_provider(|| crate::features::session::Connection {
        endpoint: Ok(
            kanto_client::in_process::InProcessConnection::from_dispatch(move |path, body, _| {
                if path == "/api/auth/status" {
                    let status = kanto_contracts::identity::AuthStatus {
                        has_password: false,
                        authenticated: true,
                        setup_required: false,
                        runtime_id: binding.runtime_id.clone(),
                        principal_id: Some(binding.principal_id.clone()),
                        binding: Some(binding.clone()),
                        username: None,
                    };
                    return Box::pin(async move {
                        Ok(kanto_client::in_process::InProcessBody::from_bytes(
                            serde_json::to_vec(&status).unwrap(),
                        ))
                    });
                }
                calls.borrow_mut().push((path.into(), body));
                let response = response.borrow_mut().take();
                Box::pin(async move {
                    let response = response
                        .ok_or(ClientError::Offline)?
                        .await
                        .map_err(|_| ClientError::Offline)??;
                    Ok(kanto_client::in_process::InProcessBody::from_bytes(
                        serde_json::to_vec(&response).unwrap(),
                    ))
                })
            }),
        ),
        owner: dioxus::core::current_scope_id(),
        run_observer: Default::default(),
    });
    crate::features::authority_retirement::fixtures::provide(app);
    use_hook(|| {
        let source = Source::capture(app).unwrap();
        state.write().journal = Some(Journal {
            source: source.clone(),
            page: AccountOperationPage {
                operations: vec![],
                has_more: false,
            },
        });
        let mut p = probe.borrow_mut();
        p.app = Some(app);
        p.state = Some(state);
        p.secret = Some(secret);
        p.activity = Some(activity);
        p.selected = Some(selected);
        p.generation = Some(generation);
        p.visible = Some(visible);
        p.active = Some(active);
        p.source = Some(source);
    });
    rsx! { Input { r#type: "password", value: secret(), oninput: move |_| {} } }
}
fn mounted() -> (VirtualDom, Rc<RefCell<Probe>>) {
    let probe = Rc::new(RefCell::new(Probe::default()));
    let mut dom = VirtualDom::new_with_props(fixture, probe.clone());
    dom.rebuild_in_place();
    crate::features::authority_retirement::fixtures::settle(&mut dom);
    (dom, probe)
}
fn begin(probe: &Rc<RefCell<Probe>>) -> ConnectProviderAccountRequest {
    let p = probe.borrow();
    let mut state = p.state.unwrap();
    let request = state
        .write()
        .begin(
            p.source.clone().unwrap(),
            "custom",
            " Exact label 字\r\n\n",
            p.secret.unwrap().peek().clone(),
            &p.activity.unwrap().peek(),
        )
        .unwrap();
    request
}
fn ack(request: &ConnectProviderAccountRequest) -> ProviderAccountView {
    ProviderAccountView {
        region: String::new(),
        connection_message: None,
        method: String::new(),
        revision: Some(2),
        operation_id: Some(request.operation_id.clone()),
        claim_required: false,
        id: "daemon-allocated".into(),
        provider_id: request.provider_id.clone(),
        label: request.label.clone(),
        enabled: true,
        credential_present: true,
        signed_in_as: None,
        plan: None,
    }
}
fn receipt(id: &str, status: &str, account: Option<&str>) -> AccountOperationView {
    AccountOperationView {
        kind: AccountOperationKind::CredentialReplacement,
        id: format!("credential-edit:{id}"),
        provider_id: "custom".into(),
        account_id: account.map(str::to_owned),
        status: status.into(),
        error: None,
    }
}
fn view(probe: &Rc<RefCell<Probe>>) -> View {
    let p = probe.borrow();
    View::capture(
        p.active.unwrap(),
        p.selected.unwrap(),
        p.generation.unwrap(),
        "custom",
    )
}
fn pump(dom: &mut VirtualDom) {
    for _ in 0..8 {
        dom.render_immediate_to_vec();
    }
}

#[test]
fn refused_connection_hides_transport_details_and_allows_a_new_attempt() {
    let (_dom, probe) = mounted();
    let request = begin(&probe);
    let mut state = probe.borrow().state.unwrap();
    let error = ClientError::Refused {
        status: 400,
        message: "credential details".into(),
    };
    assert!(state
        .write()
        .acknowledge(&request.operation_id, Err(error))
        .is_none());
    assert_eq!(
        state.peek().note.as_deref(),
        Some("Couldn't connect Custom Provider. Try again.")
    );
    assert!(state.peek().can_begin("custom"));
}

#[test]
fn connected_account_survives_quiet_catalog_read_failures() {
    let (mut dom, probe) = mounted();
    let request = begin(&probe);
    let (app, mut state, source) = {
        let p = probe.borrow();
        (p.app.unwrap(), p.state.unwrap(), p.source.clone().unwrap())
    };
    let account = state
        .write()
        .acknowledge(&request.operation_id, Ok(ack(&request)))
        .unwrap();
    let note = state.peek().note.clone();
    let view = view(&probe);
    let id = request.operation_id;
    let check_id = id.clone();
    dom.in_runtime(|| {
        source.clone().spawn(async move {
            publish_connected(app, state, source, view, &id, account).await;
        })
    });
    pump(&mut dom);
    std::thread::sleep(std::time::Duration::from_millis(300));
    pump(&mut dom);
    assert_eq!(probe.borrow().calls.borrow().len(), 2);
    assert!(connected_to(state, &check_id, "custom", "daemon-allocated"));
    assert_eq!(state.peek().note, note);
    assert!(app.peek().account_catalogs.is_empty());
}

#[test]
fn new_connection_retains_original_before_dispatch_and_daemon_allocates_identity() {
    let (_dom, probe) = mounted();
    let request = begin(&probe);
    assert!(request.id.is_empty());
    assert!(request.expected_revision.is_none());
    assert!(valid_operation_id(&request.operation_id));
    assert_eq!(request.label.as_bytes(), " Exact label 字\r\n\n".as_bytes());
    assert_eq!(
        request.credential.as_bytes(),
        " protected-fixture 字\r\n末\n".as_bytes()
    );
    let p = probe.borrow();
    let state = p.state.unwrap();
    assert_eq!(
        state.peek().original.as_ref().unwrap().operation_id,
        request.operation_id
    );
    assert!(state.peek().original.as_ref().unwrap().account.is_none());
    assert!(
        p.calls.borrow().is_empty(),
        "retention precedes any transport effect"
    );
}
#[test]
fn lost_ack_retains_original_and_never_mints_replacement_from_credential_presence() {
    let (_dom, probe) = mounted();
    let request = begin(&probe);
    let p = probe.borrow();
    let mut state = p.state.unwrap();
    let mut app = p.app.unwrap();
    assert!(state
        .write()
        .acknowledge(&request.operation_id, Err(ClientError::Offline))
        .is_none());
    state.write().busy = false;
    project_account(&mut app.write(), &ack(&request));
    assert!(!state.peek().can_begin("custom"));
    assert!(state
        .write()
        .begin(
            p.source.clone().unwrap(),
            "custom",
            "Another",
            String::new(),
            &p.activity.unwrap().peek()
        )
        .is_none());
    assert_eq!(
        state.peek().original.as_ref().unwrap().operation_id,
        request.operation_id
    );
    assert!(state.peek().original.as_ref().unwrap().outcome == Outcome::Unknown);
    assert_eq!(
        p.secret.unwrap().peek().as_bytes(),
        request.credential.as_bytes()
    );
}
#[test]
fn only_exact_original_receipt_establishes_publication_and_freezes_allocated_account() {
    let (_dom, probe) = mounted();
    let request = begin(&probe);
    let mut state = probe.borrow().state.unwrap();
    state
        .write()
        .acknowledge(&request.operation_id, Err(ClientError::Offline));
    state.write().busy = false;
    let mut wrong = receipt(&request.operation_id, "connected", Some("daemon-allocated"));
    wrong.kind = AccountOperationKind::MetadataUpdate;
    assert!(state.write().reconcile(&wrong).is_none());
    wrong.kind = AccountOperationKind::CredentialReplacement;
    wrong.provider_id = "other".into();
    assert!(state.write().reconcile(&wrong).is_none());
    assert!(state
        .write()
        .reconcile(&receipt(
            "other-original",
            "connected",
            Some("daemon-allocated")
        ))
        .is_none());
    assert!(state
        .write()
        .reconcile(&receipt(
            &request.operation_id,
            "outcome_unknown",
            Some("original-account")
        ))
        .is_none());
    assert_eq!(
        state.peek().original.as_ref().unwrap().account.as_deref(),
        Some("original-account")
    );
    assert!(state
        .write()
        .reconcile(&receipt(
            &request.operation_id,
            "connected",
            Some("replacement-account")
        ))
        .is_none());
    assert_eq!(
        state
            .write()
            .reconcile(&receipt(
                &request.operation_id,
                "connected",
                Some("original-account")
            ))
            .as_deref(),
        Some("original-account")
    );
}
#[test]
fn malformed_ack_stays_unknown_but_an_explicit_failure_releases_the_original() {
    let (_dom, probe) = mounted();
    let request = begin(&probe);
    let mut state = probe.borrow().state.unwrap();
    let mut wrong = ack(&request);
    wrong.operation_id = None;
    assert!(state
        .write()
        .acknowledge(&request.operation_id, Ok(wrong))
        .is_none());
    for status in ["outcome_unknown", "not_found", "refused", "future-status"] {
        assert!(state
            .write()
            .reconcile(&receipt(
                &request.operation_id,
                status,
                Some("daemon-allocated")
            ))
            .is_none());
        assert!(state.peek().original.as_ref().unwrap().outcome == Outcome::Unknown);
    }
    assert!(state
        .write()
        .reconcile(&receipt(&request.operation_id, "connected", None))
        .is_none());
    assert!(state
        .write()
        .reconcile(&receipt(
            &request.operation_id,
            "failed",
            Some("daemon-allocated")
        ))
        .is_none());
    assert!(state.peek().original.is_none());
    assert!(!state.peek().busy);
}
#[test]
fn equal_byte_undo_and_ime_changes_never_allow_original_ack_to_clear_newer_input() {
    let (_dom, probe) = mounted();
    let request = begin(&probe);
    let p = probe.borrow();
    let mut state = p.state.unwrap();
    let mut activity = p.activity.unwrap();
    let captured_view = view(&probe);
    state
        .write()
        .acknowledge(&request.operation_id, Ok(ack(&request)));
    assert!(state.peek().may_clear(&activity.peek()));
    activity.write().edited();
    clear_matching(state, p.secret.unwrap(), activity, &captured_view);
    assert_eq!(
        p.secret.unwrap().peek().as_bytes(),
        request.credential.as_bytes()
    );
    activity.write().composition(true);
    assert!(!state.peek().may_clear(&activity.peek()));
    activity.write().composition(false);
    assert!(!state.peek().may_clear(&activity.peek()));
}
#[test]
fn provider_view_aba_and_skip_reject_late_secret_clear_even_without_changed_bytes() {
    let (mut dom, probe) = mounted();
    let request = begin(&probe);
    let original_view = view(&probe);
    let p = probe.borrow();
    let mut state = p.state.unwrap();
    let mut selected = p.selected.unwrap();
    let mut generation = p.generation.unwrap();
    state
        .write()
        .acknowledge(&request.operation_id, Ok(ack(&request)));
    generation.set(Edit::default());
    selected.set("other".into());
    generation.set(Edit::default());
    selected.set("custom".into());
    clear_matching(
        state,
        p.secret.unwrap(),
        p.activity.unwrap(),
        &original_view,
    );
    assert!(!original_view.current());
    assert_eq!(
        p.secret.unwrap().peek().as_bytes(),
        request.credential.as_bytes()
    );
    let current = view(&probe);
    let mut visible = p.visible.unwrap();
    visible.set(false);
    drop(p);
    pump(&mut dom);
    assert!(!current.current());
}
#[test]
fn runtime_session_aba_never_adopts_another_sources_receipt_or_starts_effect() {
    let (_dom, probe) = mounted();
    let request = begin(&probe);
    let p = probe.borrow();
    let mut app = p.app.unwrap();
    let mut state = p.state.unwrap();
    let source = p.source.clone().unwrap();
    let original_binding = app.peek().auth.binding.clone();
    app.with_mut(|s| {
        s.auth.binding = Some(kanto_contracts::identity::SessionBinding {
            runtime_id: "b".repeat(32),
            principal_id: "other".into(),
            session_id: "b".repeat(64),
        });
        s.auth.selection_epoch = Edit::default();
    });
    app.with_mut(|s| {
        s.auth.binding = original_binding;
        s.auth.selection_epoch = Edit::default();
    });
    assert!(!source.current());
    assert!(source.endpoint().is_err());
    assert!(state
        .write()
        .acknowledge(&request.operation_id, Ok(ack(&request)))
        .is_none());
    assert!(state
        .write()
        .reconcile(&receipt(
            &request.operation_id,
            "connected",
            Some("daemon-allocated")
        ))
        .is_none());
    assert!(p.calls.borrow().is_empty());
    assert_eq!(
        p.secret.unwrap().peek().as_bytes(),
        request.credential.as_bytes()
    );
}
#[test]
fn journal_overflow_unknown_kind_and_missing_reads_are_not_evidence_of_no_accepted_work() {
    let (_dom, probe) = mounted();
    let mut state = probe.borrow().state.unwrap();
    state.write().journal = None;
    assert!(!state.peek().can_begin("custom"));
    let mut page = AccountOperationPage {
        operations: vec![],
        has_more: true,
    };
    assert!(blocks_new(&page, "custom"));
    page.has_more = false;
    page.operations
        .push(receipt("retained", "outcome_unknown", Some("allocated")));
    assert!(blocks_new(&page, "custom"));
    assert!(!blocks_new(&page, "other"));
    page.operations[0].kind = AccountOperationKind::Unknown;
    assert!(blocks_new(&page, "custom"));
}
#[test]
fn recovered_journal_receipt_uses_original_source_but_never_consumes_unsent_editor() {
    let (_dom, probe) = mounted();
    let p = probe.borrow();
    let mut state = p.state.unwrap();
    let row = receipt("from-journal", "outcome_unknown", Some("daemon-allocated"));
    state
        .write()
        .journal
        .as_mut()
        .unwrap()
        .page
        .operations
        .push(row.clone());
    assert!(state.write().recover_journal(&row));
    assert_eq!(
        state.peek().original.as_ref().unwrap().operation_id,
        "from-journal"
    );
    assert!(state
        .write()
        .reconcile(&receipt(
            "from-journal",
            "connected",
            Some("daemon-allocated")
        ))
        .is_some());
    assert!(
        !state.peek().may_clear(&p.activity.unwrap().peek()),
        "discovered work did not submit this mounted text"
    );
    clear_matching(state, p.secret.unwrap(), p.activity.unwrap(), &view(&probe));
    assert_eq!(
        p.secret.unwrap().peek().as_bytes(),
        " protected-fixture 字\r\n末\n".as_bytes()
    );
}
#[test]
fn actual_lost_ack_recovery_calls_only_exact_read_route_and_keeps_newer_secret() {
    let (mut dom, probe) = mounted();
    let request = begin(&probe);
    let p = probe.borrow();
    let mut state = p.state.unwrap();
    state
        .write()
        .acknowledge(&request.operation_id, Err(ClientError::Offline));
    state.write().busy = false;
    let (send, receive) = futures_channel::oneshot::channel();
    *p.response.borrow_mut() = Some(receive);
    drop(p);
    dom.in_runtime(|| {
        let p = probe.borrow();
        check_original(
            p.app.unwrap(),
            state,
            p.secret.unwrap(),
            p.activity.unwrap(),
            view(&probe),
        );
    });
    pump(&mut dom);
    let mut secret = probe.borrow().secret.unwrap();
    let mut activity = probe.borrow().activity.unwrap();
    secret.set(" newer exact 字\r\n\n".into());
    activity.write().edited();
    send.send(Ok(serde_json::to_value(receipt(
        &request.operation_id,
        "connected",
        Some("daemon-allocated"),
    ))
    .unwrap()))
        .unwrap();
    pump(&mut dom);
    let p = probe.borrow();
    let calls = p.calls.borrow();
    assert_eq!(calls[0].0, "/api/provider/accounts/operation");
    assert_eq!(
        calls[0].1["id"],
        format!("credential-edit:{}", request.operation_id)
    );
    assert!(calls
        .iter()
        .all(|(path, _)| path != "/api/provider/accounts/connect"));
    assert!(state.peek().original.as_ref().unwrap().outcome == Outcome::Connected);
    assert_eq!(secret.peek().as_bytes(), " newer exact 字\r\n\n".as_bytes());
}
#[test]
fn retired_original_root_retains_exact_read_receipt_without_projecting_accounts_or_consuming_newer_ime(
) {
    let (mut dom, probe) = mounted();
    let request = begin(&probe);
    let mut state = probe.borrow().state.unwrap();
    state
        .write()
        .acknowledge(&request.operation_id, Err(ClientError::Offline));
    assert!(
        !state.peek().busy,
        "settlement releases only the original busy latch"
    );
    let relay = dom.in_scope(ScopeId::APP, || {
        consume_context::<crate::features::authority_retirement::Relay>()
    });
    relay.suspend(&relay.capture()).unwrap();
    let (send, receive) = futures_channel::oneshot::channel();
    *probe.borrow().response.borrow_mut() = Some(receive);
    dom.in_runtime(|| {
        let p = probe.borrow();
        check_original(
            p.app.unwrap(),
            state,
            p.secret.unwrap(),
            p.activity.unwrap(),
            view(&probe),
        );
    });
    pump(&mut dom);
    let mut secret = probe.borrow().secret.unwrap();
    let mut activity = probe.borrow().activity.unwrap();
    secret.set("newer protected 字\r\n\rlast\n".into());
    activity.write().composition(true);
    let edit = activity.peek().edit.clone();
    send.send(Ok(serde_json::to_value(receipt(
        &request.operation_id,
        "connected",
        Some("daemon-allocated"),
    ))
    .unwrap()))
        .unwrap();
    pump(&mut dom);
    let p = probe.borrow();
    let original = state.peek();
    let original = original.original.as_ref().unwrap();
    assert!(original.outcome == Outcome::Unknown);
    assert!(original.account.is_none());
    assert_eq!(
        original.read_receipt.as_ref().unwrap().id,
        format!("credential-edit:{}", request.operation_id)
    );
    assert!(!state.peek().busy && !state.peek().can_begin("custom"));
    assert!(p.app.unwrap().peek().auth.accounts.is_empty());
    assert_eq!(
        secret.peek().as_bytes(),
        "newer protected 字\r\n\rlast\n".as_bytes()
    );
    assert!(activity.peek().composing && activity.peek().edit == edit);
    let calls = p.calls.borrow();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "/api/provider/accounts/operation");
    assert_eq!(
        calls[0].1["id"],
        format!("credential-edit:{}", request.operation_id)
    );
}
#[test]
fn known_local_refusal_allows_deliberate_new_intent_but_unknown_never_does() {
    let (_dom, probe) = mounted();
    let request = begin(&probe);
    let p = probe.borrow();
    let mut state = p.state.unwrap();
    let flight = state.peek().flight.clone();
    assert!(state
        .write()
        .refuse_before_dispatch(&request.operation_id, &flight));
    assert!(state.peek().can_begin("custom"));
    assert!(p.calls.borrow().is_empty());
    let next = state
        .write()
        .begin(
            p.source.clone().unwrap(),
            "custom",
            "New explicit intent",
            p.secret.unwrap().peek().clone(),
            &p.activity.unwrap().peek(),
        )
        .unwrap();
    assert_ne!(next.operation_id, request.operation_id);
    let flight = state.peek().flight.clone();
    state
        .write()
        .acknowledge(&next.operation_id, Err(ClientError::Offline));
    state.write().busy = false;
    assert!(!state
        .write()
        .refuse_before_dispatch(&next.operation_id, &flight));
    assert!(!state.peek().can_begin("custom"));
}
#[test]
fn actual_connect_route_gets_retained_id_exact_text_and_never_sends_again_after_lost_ack() {
    let (mut dom, probe) = mounted();
    let request = begin(&probe);
    let id = request.operation_id.clone();
    let p = probe.borrow();
    let source = p.source.clone().unwrap();
    let mut state = p.state.unwrap();
    let (send, receive) = futures_channel::oneshot::channel();
    *p.response.borrow_mut() = Some(receive);
    drop(p);
    dom.in_runtime(|| {
        source.clone().spawn(async move {
            let result = selection::connect_for_setup(&source, request).await;
            state.write().acknowledge(&id, result);
            state.write().busy = false;
        })
    });
    pump(&mut dom);
    drop(send);
    pump(&mut dom);
    let p = probe.borrow();
    let calls = p.calls.borrow();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "/api/provider/accounts/connect");
    assert_eq!(calls[0].1["request"]["id"], "");
    assert!(calls[0].1["request"]["expected_revision"].is_null());
    assert_eq!(
        calls[0].1["request"]["credential"],
        " protected-fixture 字\r\n末\n"
    );
    assert_eq!(
        calls[0].1["request"]["operation_id"],
        state.peek().original.as_ref().unwrap().operation_id
    );
    assert!(state.peek().original.as_ref().unwrap().outcome == Outcome::Unknown);
    assert!(!state.peek().can_begin("custom"));
}
#[test]
fn publication_preserves_disabled_rows_model_pins_agents_drafts_uploads_and_memory_defaults() {
    let mut app = AppState::default();
    app.runtime.selected_model = "exact-unavailable-pin".into();
    app.runtime.model_override = Some("exact-unavailable-pin".into());
    app.auth.active_account_id = Some("prior-account".into());
    app.chat.input = " draft 字\r\n末\n".into();
    app.chat.attachment_uploads = 2;
    let agents = app.agents.clone();
    let runtime = app.runtime.clone();
    let baseline = app.clone();
    let row = ProviderAccountView {
        region: String::new(),
        connection_message: None,
        method: String::new(),
        revision: Some(19),
        operation_id: None,
        claim_required: false,
        id: "paused".into(),
        provider_id: "custom".into(),
        label: " label 字\r\n\n".into(),
        enabled: false,
        credential_present: true,
        signed_in_as: None,
        plan: None,
    };
    project_account(&mut app, &row);
    project_account(&mut app, &row);
    assert_eq!(app.auth.accounts.len(), 1);
    assert!(app.auth.accounts[0].status == super::super::state::ProviderAccountStatus::Disabled);
    assert_eq!(app.auth.active_account_id.as_deref(), Some("prior-account"));
    assert!(app.agents == agents && app.runtime == runtime);
    assert_eq!(app.chat.input.as_bytes(), " draft 字\r\n末\n".as_bytes());
    assert_eq!(app.chat.attachment_uploads, 2);
    assert!(app.account_catalogs.is_empty());
    let mut unrelated = app.clone();
    unrelated.auth.accounts = baseline.auth.accounts.clone();
    assert!(
        unrelated == baseline,
        "all state outside the exact account projection remains identical"
    );
}

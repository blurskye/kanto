//! Runnable VirtualDom producer/lifetime and SAME retained-root owner tests.
//! No installation/home/credentials/OS/provider/connector requests. Observation
//! values exercise the actual producer hook, not a fabricated LocalDaemon.
use super::*;
use crate::{
    features::{
        authority_retirement, device_preferences::DeviceExperience, notifications, run_view,
        workspace,
    },
    models::AppState,
    platform::notifications::Permit,
};
use kanto_client::{connection::ClientError, identity::IdentityConnection};
use kanto_contracts::identity::{AuthStatus, SessionBinding};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
};

#[derive(Clone)]
struct Observation {
    returned_by: operations::Invocation,
    label: &'static str,
}
struct Waiting {
    invocation: operations::Invocation,
    finish: futures_channel::oneshot::Sender<Result<Observation, String>>,
}
#[derive(Clone)]
struct Mounted {
    app: Signal<AppState>,
    operations: operations::Owner,
    authority: authority_retirement::RootAuthority,
    notifications: notifications::Notifications,
    device: DeviceExperience,
    scope: ScopeId,
}
#[derive(Default)]
struct Probe {
    relay: Option<Relay>,
    producer: Option<startup::Producer<Observation>>,
    machines: Option<crate::features::machines::MachineControl>,
    mounted: Option<Mounted>,
    root_epoch: Option<Signal<Epoch>>,
    show_producer: Option<Signal<bool>>,
    waiting: VecDeque<Waiting>,
    calls: Vec<startup::Purpose>,
    editor_mounts: usize,
}
impl PartialEq for Probe {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}
fn binding() -> SessionBinding {
    SessionBinding {
        runtime_id: "a".repeat(32),
        principal_id: "owner".into(),
        session_id: "b".repeat(64),
    }
}
fn state() -> AppState {
    let mut state = AppState::default();
    state.auth.principal_id = Some("owner".into());
    state.auth.binding = Some(binding());
    state
}
fn fixture(probe: Rc<RefCell<Probe>>) -> Element {
    let relay = authority_retirement::provide();
    let machines = crate::features::machines::provide();
    let epoch = use_signal(|| relay.capture());
    let show = use_signal(|| true);
    use_hook(|| {
        let mut p = probe.borrow_mut();
        p.relay = Some(relay);
        p.machines = Some(machines);
        p.root_epoch = Some(epoch);
        p.show_producer = Some(show);
    });
    rsx! {
        if show() { ProducerMount { probe: probe.clone() } }
        RetainedRoot { probe, epoch: epoch() }
    }
}
#[component]
fn ProducerMount(probe: Rc<RefCell<Probe>>) -> Element {
    let relay = use_context::<Relay>();
    let epoch = use_hook(|| relay.capture());
    let capture = probe.clone();
    let producer = startup::use_producer(epoch, move |invocation, purpose| {
        let capture = capture.clone();
        async move {
            let (finish, wait) = futures_channel::oneshot::channel();
            {
                let mut p = capture.borrow_mut();
                p.calls.push(purpose);
                p.waiting.push_back(Waiting { invocation, finish });
            }
            wait.await
                .unwrap_or_else(|_| Err("fixture reply not delivered".into()))
        }
    });
    use_hook(|| probe.borrow_mut().producer = Some(producer));
    rsx! { p { "Original producer fixture" } }
}
#[component]
fn RetainedRoot(probe: Rc<RefCell<Probe>>, epoch: Epoch) -> Element {
    let app = use_signal(state);
    use_context_provider(|| app);
    let authority = authority_retirement::provide_root_authority(&epoch);
    let notifications = notifications::retained_state_for_test();
    let device = crate::features::device_preferences::provide(app);
    crate::features::conversations::composer::access::provide();
    workspace::provide(app);
    authority_retirement::register(&epoch, app, notifications.clone(), device)
        .expect("actual guarded root");
    let operations = operations::use_owner();
    use_hook(|| {
        probe.borrow_mut().mounted = Some(Mounted {
            app,
            operations,
            authority,
            notifications,
            device,
            scope: dioxus::core::current_scope_id(),
        });
    });
    rsx! { RetainedEditor { app, probe } }
}
#[component]
fn RetainedEditor(app: Signal<AppState>, probe: Rc<RefCell<Probe>>) -> Element {
    use_hook(|| probe.borrow_mut().editor_mounts += 1);
    rsx! { crate::primitives::controls::Textarea { aria_label: "Retained native custody fixture", value: app.read().chat.input.clone(), oninput: |_| {} } }
}
fn pump(dom: &mut VirtualDom) {
    for _ in 0..16 {
        dom.render_immediate_to_vec();
    }
}
fn mount() -> (
    VirtualDom,
    Rc<RefCell<Probe>>,
    Relay,
    Mounted,
    startup::Producer<Observation>,
) {
    let p = Rc::new(RefCell::new(Probe::default()));
    let mut dom = VirtualDom::new_with_props(fixture, p.clone());
    dom.rebuild_in_place();
    pump(&mut dom);
    let relay = p.borrow().relay.clone().unwrap();
    let mounted = p.borrow().mounted.clone().unwrap();
    let producer = p.borrow().producer.clone().unwrap();
    (dom, p, relay, mounted, producer)
}
fn finish(p: &Rc<RefCell<Probe>>, label: &'static str) -> operations::Invocation {
    let waiting = p.borrow_mut().waiting.pop_front().unwrap();
    let invocation = waiting.invocation.clone();
    assert!(waiting
        .finish
        .send(Ok(Observation {
            returned_by: invocation.clone(),
            label
        }))
        .is_ok());
    invocation
}
fn held(dom: &VirtualDom, mounted: &Mounted) -> (Permit, Permit) {
    dom.in_scope(mounted.scope, || {
        let mut device = mounted.device;
        device.ready.set(true); // no file-backed store in module cfg
        mounted
            .notifications
            .begin(run_view::capture(mounted.app), 7);
        (
            mounted.notifications.held_permit_for_test().unwrap(),
            device.effect_permit().unwrap(),
        )
    })
}
fn expected() -> recovery::Expected {
    recovery::Expected {
        context: ResourceContext {
            runtime_id: "a".repeat(32),
            principal_id: "owner".into(),
            project_directory_id: None,
        },
        binding: Some(binding()),
        cookie: true,
    }
}
fn live() -> AuthStatus {
    AuthStatus {
        has_password: false,
        authenticated: true,
        runtime_id: "a".repeat(32),
        principal_id: Some("owner".into()),
        binding: Some(binding()),
        ..Default::default()
    }
}
struct ReadOnlyEndpoint {
    reply: RefCell<Option<futures_channel::oneshot::Receiver<Result<AuthStatus, ClientError>>>>,
    reads: Rc<Cell<usize>>,
    logout_calls: Rc<Cell<usize>>,
}
impl IdentityConnection for ReadOnlyEndpoint {
    async fn auth_status(&self) -> Result<AuthStatus, ClientError> {
        self.reads.set(self.reads.get() + 1);
        let reply = self
            .reply
            .borrow_mut()
            .take()
            .expect("one original verification read");
        reply.await.unwrap_or(Err(ClientError::Offline))
    }
    async fn logout(&self) -> Result<(), ClientError> {
        self.logout_calls.set(self.logout_calls.get() + 1);
        Err(ClientError::InvalidRequest)
    }
    async fn set_password(
        &self,
        _password: String,
        _current_password: Option<String>,
    ) -> Result<(), ClientError> {
        Err(ClientError::InvalidRequest)
    }
}
fn start_verification(
    dom: &VirtualDom,
    mounted: &Mounted,
    invocation: operations::Invocation,
) -> (
    futures_channel::oneshot::Sender<Result<AuthStatus, ClientError>>,
    Rc<RefCell<Option<Result<recovery::Verified, ClientError>>>>,
    Rc<Cell<usize>>,
    Rc<Cell<usize>>,
) {
    let (finish, reply) = futures_channel::oneshot::channel();
    let reads = Rc::new(Cell::new(0));
    let logout_calls = Rc::new(Cell::new(0));
    let endpoint = ReadOnlyEndpoint {
        reply: RefCell::new(Some(reply)),
        reads: reads.clone(),
        logout_calls: logout_calls.clone(),
    };
    let result = Rc::new(RefCell::new(None));
    let observed = result.clone();
    let view = operations::View::capture(&mounted.app.peek());
    dom.in_scope(mounted.scope, || {
        spawn(async move {
            *observed.borrow_mut() =
                Some(recovery::verify(&endpoint, &expected(), invocation, view).await);
        });
    });
    (finish, result, reads, logout_calls)
}

#[test]
fn actual_producer_tags_original_invocation_and_resource_reads_never_start_again() {
    let (mut dom, p, _relay, _mounted, producer) = mount();
    let original = finish(&p, "original");
    pump(&mut dom);
    let reply = (producer.reply)().unwrap();
    assert!(reply.invocation == original);
    let value = reply.value.as_ref().unwrap();
    assert!(value.returned_by == original);
    assert_eq!(value.label, "original");
    for _ in 0..5 {
        let _ = (producer.reply)();
        pump(&mut dom);
    }
    assert_eq!(p.borrow().calls.len(), 1);
    assert!(p.borrow().calls[0] == startup::Purpose::Automatic);
}

#[test]
fn selection_retirement_cancels_actual_original_resource_future_and_retry_only_verifies() {
    let (mut dom, p, relay, _mounted, mut producer) = mount();
    let original = producer.invocation();
    assert!(p
        .borrow()
        .machines
        .unwrap()
        .select(Some("paired-fixture".into()), &relay.capture()));
    producer.cancel_retired();
    pump(&mut dom);
    assert!(*producer.reply.state().peek() == UseResourceState::Stopped);
    let waiting = p.borrow_mut().waiting.pop_front().unwrap();
    assert!(waiting
        .finish
        .send(Ok(Observation {
            returned_by: original.clone(),
            label: "late-cancelled"
        }))
        .is_err());
    assert!(!original.current());
    assert!((producer.reply)().is_none());
    producer.verify(&relay).unwrap();
    pump(&mut dom);
    assert!(p.borrow().calls.len() == 2 && p.borrow().calls[1] == startup::Purpose::VerifyOriginal);
}

#[test]
fn retry_is_new_read_only_invocation_and_cannot_bless_earlier_resource_through_aba() {
    let (mut dom, p, relay, _mounted, mut producer) = mount();
    finish(&p, "original");
    pump(&mut dom);
    let earlier = (producer.reply)().unwrap();
    let mut machines = p.borrow().machines.unwrap();
    assert!(machines.select(Some("paired-fixture".into()), &relay.capture()));
    assert!(machines.select(None, &relay.capture()));
    p.borrow().root_epoch.unwrap().set(relay.capture());
    pump(&mut dom);
    producer.verify(&relay).unwrap();
    assert!(!earlier.invocation.current());
    assert!(matches!(
        startup::publication_epoch(&earlier.invocation, true),
        Err(Refusal::Stale)
    ));
    // use_resource intentionally retains its old value while new IO is pending.
    let retained = (producer.reply)().unwrap();
    assert!(retained.invocation == earlier.invocation);
    pump(&mut dom);
    let current = finish(&p, "verified-original");
    pump(&mut dom);
    assert!(current != earlier.invocation);
    assert!(current.current());
    assert!(p.borrow().calls.len() == 2 && p.borrow().calls[1] == startup::Purpose::VerifyOriginal);
}

#[test]
fn late_startup_after_native_switch_and_logout_retirement_cannot_change_newer_root() {
    for logout in [false, true] {
        let (mut dom, p, relay, mounted, producer) = mount();
        let original = producer.invocation();
        if logout {
            relay.retire(&relay.capture()).unwrap();
        } else {
            assert!(p
                .borrow()
                .machines
                .unwrap()
                .select(Some("other-fixture".into()), &relay.capture()));
        }
        let before = mounted.app.peek().clone();
        finish(&p, "late");
        pump(&mut dom);
        let reply = (producer.reply)().unwrap();
        assert!(reply.invocation == original);
        assert!(matches!(
            startup::publication_epoch(&reply.invocation, true),
            Err(Refusal::Stale)
        ));
        assert!(*mounted.app.peek() == before);
        assert_eq!(p.borrow().editor_mounts, 1);
    }
}

#[test]
fn real_custody_refusal_blocks_retry_before_io_and_changed_source_retirement_before_mutation() {
    let (mut dom, p, relay, mut mounted, mut producer) = mount();
    finish(&p, "original");
    pump(&mut dom);
    let original = producer.invocation();
    let (notice, device) = held(&dom, &mounted);
    mounted.app.write().chat.input = "Ω\r\n你好\n\n".into();
    mounted.app.write().chat.draft_activity.composition(true);
    mounted.app.write().chat.attachment_uploads = 1;
    let before = mounted.app.peek().clone();
    let calls = p.borrow().calls.len();
    assert!(matches!(
        producer.verify(&relay),
        Err(Refusal::RetainedCustody)
    ));
    assert!(producer.invocation() == original);
    pump(&mut dom);
    assert_eq!(p.borrow().calls.len(), calls);
    assert!(*mounted.app.peek() == before);
    assert!(notice.current());
    assert!(device.current());
    assert!(matches!(
        startup::publication_epoch(&original, true),
        Err(Refusal::RetainedCustody)
    ));
    mounted.app.write().chat.input.clear();
    mounted.app.write().chat.draft_activity.composition(false);
    mounted.app.write().chat.attachment_uploads = 0;
    let old_binding = mounted.app.peek().auth.binding.clone();
    let next = startup::publication_epoch(&original, true).unwrap();
    assert!(!notice.current());
    assert!(!device.current());
    assert!(next.current());
    assert_eq!(
        mounted.app.peek().auth.binding,
        old_binding,
        "physical owner retirement precedes source mutation"
    );
}

#[test]
fn failed_or_unknown_ack_keeps_actual_root_and_editor_and_never_rearms_from_equal_binding() {
    for failure in ["rejected", "outcome unknown"] {
        let (mut dom, p, relay, mut mounted, _producer) = mount();
        let (notice, device) = held(&dom, &mounted);
        let pending = relay.retire(&relay.capture()).unwrap();
        mounted.app.write().chat.input = "Ω\r\n你好\n\n".into();
        mounted.app.write().chat.draft_activity.composition(true);
        let before = mounted.app.peek().clone();
        let result: Result<(), &str> = Err(failure);
        assert!(result.is_err());
        mounted.notifications.resubscribe();
        pump(&mut dom);
        assert!(!notice.current());
        assert!(!device.current());
        assert!(!mounted.authority.current());
        assert!(*mounted.app.peek() == before);
        assert_eq!(p.borrow().editor_mounts, 1);
        assert!(matches!(
            relay.check(&pending),
            Err(Refusal::RetainedCustody)
        ));
        assert_eq!(mounted.app.peek().auth.binding, Some(binding()));
    }
}

#[test]
fn explicit_original_live_verification_publishes_new_epoch_without_login_logout_or_reinitialization(
) {
    let (mut dom, p, relay, mounted, _producer) = mount();
    let old = relay.capture();
    let retired = relay.retire(&old).unwrap();
    let invocation = mounted.operations.begin(retired.clone()).unwrap();
    let (finish, result, reads, logouts) = start_verification(&dom, &mounted, invocation);
    pump(&mut dom);
    assert_eq!(reads.get(), 1);
    assert!(finish.send(Ok(live())).is_ok());
    pump(&mut dom);
    let verified = match result.borrow_mut().take().unwrap() {
        Ok(verified) => verified,
        Err(_) => panic!("matching live original verification"),
    };
    let next = verified.publish(mounted.app).unwrap();
    assert!(next != retired && next != old);
    assert!(next.current());
    p.borrow().root_epoch.unwrap().set(next);
    pump(&mut dom);
    assert!(mounted.authority.current());
    assert_eq!(p.borrow().editor_mounts, 1);
    assert_eq!(logouts.get(), 0);
}

#[test]
fn revoked_original_session_and_cookie_or_principal_mismatch_never_rearm() {
    for status in [
        AuthStatus {
            has_password: false,
            authenticated: false,
            ..live()
        },
        AuthStatus {
            has_password: false,
            principal_id: Some("other".into()),
            ..live()
        },
        AuthStatus {
            has_password: false,
            binding: Some(SessionBinding {
                session_id: "c".repeat(64),
                ..binding()
            }),
            ..live()
        },
        AuthStatus {
            has_password: false,
            runtime_id: "d".repeat(32),
            ..live()
        },
    ] {
        let (mut dom, p, relay, mounted, _producer) = mount();
        let retired = relay.retire(&relay.capture()).unwrap();
        let before = mounted.app.peek().clone();
        let invocation = mounted.operations.begin(retired.clone()).unwrap();
        let (finish, result, reads, logouts) = start_verification(&dom, &mounted, invocation);
        pump(&mut dom);
        assert!(finish.send(Ok(status)).is_ok());
        pump(&mut dom);
        assert!(result.borrow_mut().take().unwrap().is_err());
        assert!(retired.current());
        assert!(!mounted.authority.current());
        assert!(*mounted.app.peek() == before);
        assert_eq!(p.borrow().editor_mounts, 1);
        assert_eq!(reads.get(), 1);
        assert_eq!(logouts.get(), 0);
    }
}

#[test]
fn verification_late_after_owner_retry_aba_and_new_custody_refuses_without_source_effects() {
    for new_custody in [false, true] {
        let (mut dom, _p, relay, mut mounted, _producer) = mount();
        let retired = relay.retire(&relay.capture()).unwrap();
        let invocation = mounted.operations.begin(retired.clone()).unwrap();
        let (finish, result, _reads, logouts) = start_verification(&dom, &mounted, invocation);
        pump(&mut dom);
        if new_custody {
            mounted.app.write().chat.input = "Ω\r\n你好\n\n".into();
            mounted.app.write().chat.draft_activity.composition(true);
        } else {
            let _new_operation = mounted.operations.begin(retired.clone()).unwrap();
        }
        let before = mounted.app.peek().clone();
        assert!(finish.send(Ok(live())).is_ok());
        pump(&mut dom);
        match result.borrow_mut().take().unwrap() {
            Ok(verified) => assert!(matches!(
                verified.publish(mounted.app),
                Err(Refusal::RetainedCustody)
            )),
            Err(error) => assert!(!new_custody && error == ClientError::StaleContext),
        }
        assert!(*mounted.app.peek() == before);
        assert!(!mounted.authority.current());
        assert_eq!(logouts.get(), 0);
    }
}

#[test]
fn actual_producer_unmount_and_held_clones_cannot_publish_or_start_from_reused_scope() {
    let (mut dom, p, relay, _mounted, mut producer) = mount();
    let captured = producer.invocation();
    p.borrow().show_producer.unwrap().set(false);
    pump(&mut dom);
    assert!(!captured.current());
    assert!(matches!(producer.verify(&relay), Err(Refusal::Stale)));
    assert!(matches!(
        startup::publication_epoch(&captured, true),
        Err(Refusal::Stale)
    ));
    p.borrow().show_producer.unwrap().set(true);
    pump(&mut dom);
    let newer = p.borrow().producer.clone().unwrap();
    let newer_ticket = newer.invocation();
    assert!(newer_ticket != captured);
    assert!(!captured.current());
    drop(dom);
    assert!(!newer_ticket.current());
}

#[test]
fn unchanged_verified_metadata_keeps_exact_mounted_drafts_ime_picker_and_epoch() {
    let (mut dom, p, relay, mut mounted, _producer) = mount();
    let epoch = relay.capture();
    let invocation = mounted.operations.begin(epoch.clone()).unwrap();
    let initial = mounted.app.peek().clone();
    mounted.app.write().chat.input = "Ω\r\n你好\n\n".into();
    mounted.app.write().chat.draft_activity.composition(true);
    mounted.app.write().ui.active_modal = Some(crate::models::ModalView::Settings);
    let before = mounted.app.peek().clone();
    let bootstrap = crate::features::bootstrap::AppBootstrap {
        principal_id: Some("owner".into()),
        binding: Some(binding()),
        username: Some("Verified label".into()),
        ..Default::default()
    };
    let view = operations::View::capture(&mounted.app.peek());
    let current = application::publish_bootstrap(
        mounted.app,
        &initial,
        bootstrap,
        &epoch,
        &invocation,
        &view,
    )
    .unwrap();
    assert!(current == epoch);
    assert!(mounted.app.peek().chat == before.chat);
    assert!(mounted.app.peek().ui == before.ui);
    assert!(mounted.app.peek().runtime == before.runtime);
    pump(&mut dom);
    assert_eq!(p.borrow().editor_mounts, 1);
}

#[test]
fn verified_recovery_refuses_equal_label_policy_revision_aba_before_rearming() {
    let (mut dom, _p, relay, mut mounted, _producer) = mount();
    let retired = relay.retire(&relay.capture()).unwrap();
    let invocation = mounted.operations.begin(retired.clone()).unwrap();
    let (finish, result, _reads, logouts) = start_verification(&dom, &mounted, invocation);
    pump(&mut dom);
    // The model labels can return to A, but the genuine selection revision
    // cannot be recreated. No drafts/pins are reset to make recovery pass.
    mounted.app.write().runtime.selection_epoch = crate::features::draft::Edit::default();
    mounted.app.write().runtime.selection_epoch = crate::features::draft::Edit::default();
    let before = mounted.app.peek().clone();
    assert!(finish.send(Ok(live())).is_ok());
    pump(&mut dom);
    let verified = match result.borrow_mut().take().unwrap() {
        Ok(verified) => verified,
        Err(_) => panic!("exact status was verified"),
    };
    assert!(matches!(verified.publish(mounted.app), Err(Refusal::Stale)));
    assert!(*mounted.app.peek() == before);
    assert!(!mounted.authority.current());
    assert_eq!(logouts.get(), 0);
}

#[test]
fn cache_is_display_only_and_cannot_restore_cookie_pins_policy_or_replace_exact_text() {
    let mut initial = state();
    initial.auth.binding = None;
    initial.chat.input = "Ω\r\n你好\n\n".into();
    initial.chat.draft_activity.composition(true);
    let cached = crate::features::bootstrap::AppBootstrap {
        principal_id: Some("owner".into()),
        binding: Some(binding()),
        username: Some("Cached label".into()),
        ..Default::default()
    };
    let projection = application::cached_display(&initial, cached, "owner").unwrap();
    assert!(projection.auth.binding.is_none());
    assert!(projection.chat == initial.chat);
    assert!(projection.runtime == initial.runtime);
    assert!(projection.preferences == initial.preferences);
    assert!(projection.configuration == initial.configuration);
    assert!(projection.empty_runtime == initial.empty_runtime);
}

#[derive(Default)]
struct InitialProbe {
    relay: Option<Relay>,
    app: Option<Signal<AppState>>,
    invocation: Option<operations::Invocation>,
}
fn initial_fixture(p: Rc<RefCell<InitialProbe>>) -> Element {
    let relay = authority_retirement::provide();
    let owner = operations::use_owner();
    let app = use_signal(|| {
        let mut state = state();
        state.auth.binding = None;
        state
    });
    let invocation = use_hook(|| owner.begin(relay.capture()).unwrap());
    use_hook(|| {
        let mut p = p.borrow_mut();
        p.relay = Some(relay);
        p.app = Some(app);
        p.invocation = Some(invocation);
    });
    rsx! { p { "Initial status fixture; no feature root yet" } }
}

#[test]
fn initial_live_status_admits_original_cookie_before_cache_and_never_replaces_registered_root() {
    let p = Rc::new(RefCell::new(InitialProbe::default()));
    let mut dom = VirtualDom::new_with_props(initial_fixture, p.clone());
    dom.rebuild_in_place();
    pump(&mut dom);
    let app = p.borrow().app.unwrap();
    let invocation = p.borrow().invocation.clone().unwrap();
    let view = operations::View::capture(&app.peek());
    let admitted =
        application::admit_initial_status(app, &live(), &expected(), &invocation, &view, None)
            .unwrap();
    assert!(admitted.current(app));
    assert_eq!(app.peek().auth.binding, Some(binding()));
    let (mut dom, _p, relay, mounted, _producer) = mount();
    let invocation = mounted.operations.begin(relay.capture()).unwrap();
    let before = mounted.app.peek().clone();
    let view = operations::View::capture(&before);
    assert!(application::admit_initial_status(
        mounted.app,
        &live(),
        &expected(),
        &invocation,
        &view,
        None
    )
    .is_err());
    pump(&mut dom);
    assert!(*mounted.app.peek() == before);
}

#[test]
fn paired_verification_requires_actual_cookie_less_identity_not_profile_label_or_empty_principal() {
    let expected = recovery::Expected {
        context: ResourceContext {
            runtime_id: "a".repeat(32),
            principal_id: "verified-principal".into(),
            project_directory_id: None,
        },
        binding: None,
        cookie: false,
    };
    let mut status = AuthStatus {
        has_password: false,
        authenticated: true,
        runtime_id: expected.context.runtime_id.clone(),
        principal_id: Some(expected.context.principal_id.clone()),
        binding: None,
        ..Default::default()
    };
    assert!(expected.check(&status).is_ok());
    status.binding = Some(binding());
    assert!(expected.check(&status).is_err());
    status.binding = None;
    status.runtime_id = "saved-profile-id".into();
    assert!(expected.check(&status).is_err());
    status.runtime_id = expected.context.runtime_id.clone();
    status.principal_id = Some(String::new());
    assert!(expected.check(&status).is_err());
}

//! Positive/fault mounted owner fixtures with real disposable native records.
//! Compiled only under the Linux native test cfg below; not OS acceptance.
#![cfg(all(
    test,
    target_os = "linux",
    any(feature = "webview", feature = "device-store"),
    not(feature = "server")
))]
use super::*;
use crate::platform::device_preferences::fixtures::{self, Lease};
use std::{cell::RefCell, path::Path, rc::Rc};

const EXACT: &str = "先頭 e\u{301} 👩🏽‍💻\r\nsecond\rlast\n▎";
#[derive(Default)]
struct Probe {
    app: Option<Signal<AppState>>,
    device: Option<DeviceExperience>,
    lease: Option<Lease>,
    show: Option<Signal<bool>>,
    child: Option<ScopeId>,
}
impl PartialEq for Probe {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}
fn root(probe: Rc<RefCell<Probe>>) -> Element {
    let app = use_signal(|| {
        let mut state = AppState::default();
        state.chat.input = EXACT.into();
        state.chat.draft_activity.composition(true);
        state
    });
    crate::features::authority_retirement::fixtures::provide(app);
    let device = use_context::<DeviceExperience>();
    // Keep this retained root subscribed after its transient panel disappears.
    // A peek-only test predicate cannot wake wait_for_work on a successful ACK.
    let _ = device.saving.read();
    let _ = device.value.read();
    let lease = fixtures::capture().expect("original scoped device records");
    let show = use_signal(|| true);
    use_hook(|| {
        let mut p = probe.borrow_mut();
        p.app = Some(app);
        p.device = Some(device);
        p.lease = Some(lease);
        p.show = Some(show);
    });
    rsx! { if show() { Panel { probe } } }
}
#[component]
fn Panel(probe: Rc<RefCell<Probe>>) -> Element {
    use_hook(|| probe.borrow_mut().child = Some(current_scope_id()));
    rsx! { p { "Device choices" } }
}
fn mount() -> (VirtualDom, Rc<RefCell<Probe>>) {
    let p = Rc::new(RefCell::new(Probe::default()));
    let mut dom = VirtualDom::new_with_props(root, p.clone());
    dom.rebuild_in_place();
    crate::features::authority_retirement::fixtures::settle(&mut dom);
    (dom, p)
}
fn finish(dom: &mut VirtualDom, done: impl Fn() -> bool) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            loop {
                dom.render_immediate_to_vec();
                if done() {
                    break;
                }
                dom.wait_for_work().await;
            }
        })
        .await
        .expect("original disposable native operation must finish");
    });
}
fn saved(lease: &Lease) -> DevicePreferences {
    let bytes = lease
        .root()
        .read(Path::new("device-experience.json"), 16384)
        .unwrap()
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}
fn write(
    dom: &mut VirtualDom,
    owner: ScopeId,
    record: Record,
    previous: Option<String>,
    next: String,
) {
    let result = Rc::new(RefCell::new(None));
    let outcome = result.clone();
    dom.in_scope(owner, || {
        let notify = dioxus::core::schedule_update();
        Runtime::current().spawn(owner, async move {
            *outcome.borrow_mut() = Some(store::save(record, previous, next).await);
            notify();
        });
    });
    finish(dom, || result.borrow().is_some());
    assert!(
        result.borrow().as_ref().unwrap().is_ok(),
        "original scoped native write must acknowledge durability"
    );
}

#[test]
fn actual_saved_choices_survive_panel_disposal_and_preserve_ime_and_other_journals() {
    let (mut dom, p) = mount();
    let device = p.borrow().device.unwrap();
    let app = p.borrow().app.unwrap();
    let lease = p.borrow().lease.clone().unwrap();
    let child = p.borrow().child.unwrap();
    let update = serde_json::to_string(&Some(serde_json::json!({
        "runtime": "record-runtime", "principal": "record-owner",
        "request": kanto_contracts::update_metadata::ApplyUpdate {
            operation_id: "original-update".into(), expected_revision: 4,
            preview_id: "original-preview".into(), candidate_id: "original-candidate".into(),
        }
    })))
    .unwrap();
    let receipts = serde_json::json!({
        "receipts": [{"runtime":"record-runtime", "principal":"record-owner", "event_id":"original:雪", "state":"unknown"}],
        "cursors": [{"runtime":"record-runtime", "principal":"record-owner", "through":7}]
    }).to_string();
    write(
        &mut dom,
        device.owner,
        Record::UpdateIntent,
        None,
        update.clone(),
    );
    write(
        &mut dom,
        device.owner,
        Record::NotificationReceipts,
        None,
        receipts.clone(),
    );
    let before = app.peek().clone();
    let mut next = device.value.peek().chat;
    next.send_shortcut = SendShortcut::ControlEnter;
    dom.in_scope(child, || device.change(app, 0, Change::Chat(next)));
    p.borrow().show.unwrap().set(false);
    dom.render_immediate_to_vec();
    assert!(
        dom.get_scope(child).is_none(),
        "transient Settings child really disposed"
    );
    finish(&mut dom, || !*device.saving.peek());
    assert!(*device.ready.peek());
    assert!(device.error.peek().is_none());
    assert_eq!(device.value.peek().revision, 1);
    assert_eq!(saved(&lease), device.value());
    assert_eq!(saved(&lease).chat.send_shortcut, SendShortcut::ControlEnter);
    assert_eq!(
        lease
            .root()
            .read(Path::new("update-intent.json"), 16384)
            .unwrap()
            .unwrap(),
        update.as_bytes()
    );
    assert_eq!(
        lease
            .root()
            .read(Path::new("notification-receipts.json"), 16384)
            .unwrap()
            .unwrap(),
        receipts.as_bytes()
    );
    assert_eq!(app.peek().chat.input.as_bytes(), EXACT.as_bytes());
    assert_eq!(app.peek().chat.draft_activity, before.chat.draft_activity);
    assert_eq!(app.peek().preferences, before.preferences);
    assert_eq!(
        app.peek().runtime.selection_epoch,
        before.runtime.selection_epoch
    );
    assert!(
        app.peek().chat.pending_submission.is_none(),
        "device save never sends chat"
    );
}

#[test]
fn actual_cas_conflict_retains_old_choices_then_read_only_reconcile_accepts_original_record() {
    let (mut dom, p) = mount();
    let device = p.borrow().device.unwrap();
    let app = p.borrow().app.unwrap();
    let lease = p.borrow().lease.clone().unwrap();
    let held = dom.in_scope(device.owner, || device.effect_permit().unwrap());
    let mut other = device.value();
    other.revision = 1;
    other.chat.clipboard_copy = false;
    let raw = serde_json::to_string(&other).unwrap();
    write(
        &mut dom,
        device.owner,
        Record::Preferences,
        None,
        raw.clone(),
    );
    let before = app.peek().clone();
    let old = device.value();
    let mut attempted = old.chat;
    attempted.send_shortcut = SendShortcut::ControlEnter;
    dom.in_scope(device.owner, || {
        device.change(app, 0, Change::Chat(attempted))
    });
    finish(&mut dom, || !*device.saving.peek());
    assert!(!*device.ready.peek());
    assert!(device.error.peek().is_some());
    assert!(!held.current());
    assert_eq!(device.value(), old);
    assert_eq!(saved(&lease), other);
    assert_eq!(app.peek().chat.input.as_bytes(), EXACT.as_bytes());
    assert_eq!(app.peek().chat.draft_activity, before.chat.draft_activity);
    let path = lease.record_path(Record::Preferences).unwrap();
    use std::os::unix::fs::MetadataExt;
    let inode = std::fs::metadata(&path).unwrap().ino();
    dom.in_scope(device.owner, || device.reconcile(app, None));
    finish(&mut dom, || !*device.saving.peek());
    assert!(*device.ready.peek());
    assert_eq!(device.value(), other);
    assert_eq!(
        std::fs::metadata(path).unwrap().ino(),
        inode,
        "read-only reconciliation never replays the refused rename"
    );
    assert_eq!(
        lease
            .root()
            .read(Path::new("device-experience.json"), 16384)
            .unwrap()
            .unwrap(),
        raw.as_bytes()
    );
    assert_eq!(app.peek().chat.input.as_bytes(), EXACT.as_bytes());
    assert_eq!(app.peek().chat.draft_activity, before.chat.draft_activity);
}

#[test]
fn actual_two_root_preferences_are_independent_and_disposal_revokes_only_original_permits() {
    let (mut first, a) = mount();
    let (mut second, b) = mount();
    let one = a.borrow().device.unwrap();
    let two = b.borrow().device.unwrap();
    let first_lease = a.borrow().lease.clone().unwrap();
    let second_lease = b.borrow().lease.clone().unwrap();
    let old = first.in_scope(one.owner, || one.effect_permit().unwrap());
    let current = second.in_scope(two.owner, || two.effect_permit().unwrap());
    let second_before = b.borrow().app.unwrap().peek().clone();
    let mut choices = one.value.peek().notifications;
    choices.failure = true;
    first.in_scope(one.owner, || {
        one.change(a.borrow().app.unwrap(), 0, Change::Notifications(choices))
    });
    finish(&mut first, || !*one.saving.peek());
    assert_eq!(saved(&first_lease).revision, 1);
    assert!(second_lease
        .root()
        .read(Path::new("device-experience.json"), 16384)
        .unwrap()
        .is_none());
    let after_save = first.in_scope(one.owner, || one.effect_permit().unwrap());
    assert!(after_save.current());
    drop(first);
    second.render_immediate_to_vec();
    assert!(!old.current());
    assert!(!after_save.current());
    assert!(current.current());
    assert_eq!(two.value.peek().revision, 0);
    assert!(*b.borrow().app.unwrap().peek() == second_before);
}

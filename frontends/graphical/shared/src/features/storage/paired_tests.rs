//! Local index configuration through a registered runtime/session pair.
use super::*;
use crate::features::settings_services::paired_tests::{mount, pump, Transport};
use std::{cell::RefCell, rc::Rc};

fn settings() -> InfrastructureSettings {
    super::tests::fixture()
}
fn transport() -> Transport {
    Transport::new(|path, body| match path {
        "/api/infrastructure/settings" => Ok(serde_json::to_vec(&settings()).unwrap()),
        "/api/infrastructure/settings/save" => {
            let request: SaveInfrastructureRequest =
                serde_json::from_value(body["request"].clone()).unwrap();
            assert_eq!(request.storage_path, "/machine/blobs");
            assert_eq!(request.vector_kind, "edge");
            let mut value = settings();
            value.revision = request.expected_revision + 1;
            value.vector_kind = request.vector_kind;
            Ok(serde_json::to_vec(&value).unwrap())
        }
        _ => panic!("unexpected effect: {path}"),
    })
}
fn editor(dom: &VirtualDom, source: run_view::Source) -> Signal<StorageEditor> {
    dom.in_scope(ScopeId::APP, || {
        let mut e = StorageEditor::default();
        e.owner = Some(RequestOwner::runtime(source));
        Signal::new(e)
    })
}
fn count(t: &Transport, path: &str) -> usize {
    t.calls
        .borrow()
        .iter()
        .filter(|p| p.as_str() == path)
        .count()
}
fn choose_local(e: &mut StorageEditor) {
    e.edit(|s| s.vector_kind = "edge".into());
}

#[tokio::test]
async fn original_storage_read_and_local_save_revalidate_the_session() {
    let t = transport();
    let (mut dom, probe) = mount(t.owner().await);
    let source = probe.borrow().source.clone().unwrap();
    let mut e = editor(&dom, source);
    dom.in_scope(ScopeId::APP, || load(e));
    pump(&mut dom);
    assert!(e.peek().settings.is_some());
    assert!(e.peek().read.is_none());
    e.with_mut(choose_local);
    let request = e.peek().request().unwrap();
    dom.in_scope(ScopeId::APP, || submit(e, request));
    pump(&mut dom);
    assert!(!e.peek().pending);
    assert!(e.peek().flight.is_none());
    assert_eq!(e.peek().settings.as_ref().unwrap().revision, 2);
    assert_eq!(e.peek().settings.as_ref().unwrap().vector_kind, "edge");
    for call in t
        .calls
        .borrow()
        .windows(3)
        .filter(|w| w[1] != "/api/auth/status")
    {
        assert_eq!(call[0], "/api/auth/status");
        assert_eq!(call[2], "/api/auth/status");
    }
}
#[tokio::test]
async fn stale_save_after_possible_mutation_retains_pending_intent_and_newer_edit_aba() {
    for stale in [0, 1, 2] {
        let t = transport();
        let (mut dom, probe) = mount(t.owner().await);
        let mut app = probe.borrow().app.unwrap();
        let mut e = editor(&dom, probe.borrow().source.clone().unwrap());
        e.write().loaded(settings());
        e.with_mut(choose_local);
        let request = e.peek().request().unwrap();
        let path = "/api/infrastructure/settings/save";
        let release = t.delay(path);
        dom.in_scope(ScopeId::APP, || submit(e, request));
        pump(&mut dom);
        let original = e.peek().flight.clone().unwrap();
        match stale {
            0 => t.status.borrow_mut().authenticated = false,
            1 => {
                app.write().runtime.selection_epoch = Default::default();
                app.write().runtime.selection_epoch = Default::default();
            }
            _ => e.with_mut(|e| {
                e.edit(|s| s.vector_kind = "changed".into());
                choose_local(e);
                e.activity.composition(true);
            }),
        }
        release.send(()).unwrap();
        pump(&mut dom);
        assert!(e.peek().pending && e.peek().uncertain && e.peek().owns(&original));
        assert_eq!(e.peek().settings.as_ref().unwrap().revision, 1);
        assert_eq!(e.peek().settings.as_ref().unwrap().vector_kind, "edge");
        assert!(e.peek().request().is_none());
        let error = e.peek().error.clone();
        e.write().discard();
        assert!(e.peek().owns(&original));
        assert_eq!(e.peek().error, error);
        assert_eq!(count(&t, path), 1);
    }
}
#[tokio::test]
async fn metadata_review_after_unknown_does_not_confirm_the_save_or_enable_replay() {
    let t = Transport::new(|path, _| match path {
        "/api/infrastructure/settings/save" => Err(ClientError::Offline),
        "/api/infrastructure/settings" => {
            let mut value = settings();
            value.revision = 2;
            Ok(serde_json::to_vec(&value).unwrap())
        }
        _ => panic!("unexpected effect: {path}"),
    });
    let (mut dom, probe) = mount(t.owner().await);
    let mut e = editor(&dom, probe.borrow().source.clone().unwrap());
    e.write().loaded(settings());
    e.with_mut(choose_local);
    let request = e.peek().request().unwrap();
    dom.in_scope(ScopeId::APP, || submit(e, request));
    pump(&mut dom);
    let original = e.peek().flight.clone().unwrap();
    assert!(e.peek().pending && e.peek().uncertain);
    dom.in_scope(ScopeId::APP, || load(e));
    pump(&mut dom);
    assert!(e.peek().pending && e.peek().uncertain && e.peek().owns(&original));
    assert_eq!(e.peek().baseline.as_ref().unwrap().revision, 2);
    assert_eq!(e.peek().settings.as_ref().unwrap().revision, 1);
    assert_eq!(e.peek().settings.as_ref().unwrap().vector_kind, "edge");
    assert!(e.peek().request().is_none());
    assert_eq!(count(&t, "/api/infrastructure/settings/save"), 1);
}
#[tokio::test]
async fn stale_load_cannot_overwrite_newer_draft() {
    let t = transport();
    let (mut dom, probe) = mount(t.owner().await);
    let mut e = editor(&dom, probe.borrow().source.clone().unwrap());
    e.write().loaded(settings());
    let release = t.delay("/api/infrastructure/settings");
    dom.in_scope(ScopeId::APP, || load(e));
    pump(&mut dom);
    e.with_mut(|e| {
        e.edit(|s| s.vector_kind = "changed".into());
        choose_local(e);
        e.activity.composition(true);
    });
    release.send(()).unwrap();
    pump(&mut dom);
    assert_eq!(e.peek().settings.as_ref().unwrap().vector_kind, "edge");
    assert!(e.peek().activity.composing);
    assert_eq!(
        e.peek().baseline.as_ref().unwrap().vector_kind,
        "unsupported"
    );
}
#[tokio::test]
async fn pre_dispatch_refusal_does_not_release_a_replacement_flight() {
    let t = transport();
    let (mut dom, probe) = mount(t.owner().await);
    let mut e = editor(&dom, probe.borrow().source.clone().unwrap());
    e.write().loaded(settings());
    e.with_mut(choose_local);
    let request = e.peek().request().unwrap();
    let release = t.delay("/api/auth/status");
    dom.in_scope(ScopeId::APP, || submit(e, request));
    pump(&mut dom);
    let original = e.peek().flight.clone().unwrap();
    let mut replacement = original.clone();
    replacement.id = Default::default();
    e.write().flight = Some(replacement.clone());
    release.send(()).unwrap();
    pump(&mut dom);
    assert!(e.peek().pending && e.peek().owns(&replacement));
    assert!(!e.peek().owns(&original));
    assert_eq!(count(&t, "/api/infrastructure/settings/save"), 0);
    assert_eq!(e.peek().settings.as_ref().unwrap().vector_kind, "edge");
}
#[tokio::test]
async fn partial_write_conflict_and_retired_root_do_not_enable_replay() {
    let t = Transport::new(|_, _| Err(ClientError::Conflict));
    let (mut dom, probe) = mount(t.owner().await);
    let mut e = editor(&dom, probe.borrow().source.clone().unwrap());
    e.write().loaded(settings());
    e.with_mut(choose_local);
    let request = e.peek().request().unwrap();
    dom.in_scope(ScopeId::APP, || submit(e, request));
    pump(&mut dom);
    assert!(e.peek().pending && e.peek().uncertain);
    let relay = probe.borrow().relay.clone().unwrap();
    dom.in_scope(ScopeId::APP, || relay.retire(&relay.capture()).unwrap());
    let count = t.calls.borrow().len();
    dom.in_scope(ScopeId::APP, || load(e));
    pump(&mut dom);
    assert_eq!(t.calls.borrow().len(), count);
    assert!(e.peek().pending && e.peek().flight.is_some());
}
#[tokio::test]
async fn lower_or_newer_revision_reads_do_not_replace_the_retained_choice() {
    let values = Rc::new(RefCell::new(settings()));
    let read = values.clone();
    let t = Transport::new(move |path, _| {
        assert_eq!(path, "/api/infrastructure/settings");
        Ok(serde_json::to_vec(&*read.borrow()).unwrap())
    });
    let (mut dom, probe) = mount(t.owner().await);
    let mut e = editor(&dom, probe.borrow().source.clone().unwrap());
    let mut base = settings();
    base.revision = 3;
    e.write().loaded(base);
    e.with_mut(choose_local);
    dom.in_scope(ScopeId::APP, || load(e));
    pump(&mut dom);
    assert_eq!(e.peek().baseline.as_ref().unwrap().revision, 3);
    assert_eq!(e.peek().settings.as_ref().unwrap().vector_kind, "edge");
    values.borrow_mut().revision = 4;
    dom.in_scope(ScopeId::APP, || load(e));
    pump(&mut dom);
    assert_eq!(e.peek().baseline.as_ref().unwrap().revision, 4);
    assert_eq!(e.peek().settings.as_ref().unwrap().vector_kind, "edge");
}

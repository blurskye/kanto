//! Context/lifecycle seams without an installation or updater effect.
//! Native journal fixture uses actual disposable record load/save.
use super::*;
use std::{cell::RefCell, rc::Rc};
#[derive(Default)]
struct Probe {
    owner: Option<Updates>,
    app: Option<Signal<AppState>>,
    show: Option<Signal<bool>>,
}
fn binding(user: &str) -> kanto_contracts::identity::SessionBinding {
    kanto_contracts::identity::SessionBinding {
        runtime_id: "a".repeat(32),
        principal_id: user.into(),
        session_id: "b".repeat(64),
    }
}
fn root(p: Rc<RefCell<Probe>>) -> Element {
    let app = use_signal(|| {
        let mut s = AppState::default();
        s.auth.binding = Some(binding("alice"));
        s.chat.input = "Ω\r\n你好\n\n".into();
        s
    });
    crate::features::authority_retirement::fixtures::provide(app);
    let owner = use_update_state(None);
    let show = use_signal(|| true);
    use_hook(|| {
        let mut p = p.borrow_mut();
        p.owner = Some(owner);
        p.app = Some(app);
        p.show = Some(show);
    });
    rsx! { if show() { p { "Transient About page" } } }
}
fn mount() -> (VirtualDom, Rc<RefCell<Probe>>) {
    let p = Rc::new(RefCell::new(Probe::default()));
    let mut dom = VirtualDom::new_with_props(root, p.clone());
    dom.rebuild_in_place();
    crate::features::authority_retirement::fixtures::settle(&mut dom);
    (dom, p)
}
#[test]
fn captured_metadata_responses_reject_runtime_principal_session_and_request_aba() {
    let (dom, p) = mount();
    let owner = p.borrow().owner.unwrap();
    let mut app = p.borrow().app.unwrap();
    dom.in_scope(owner.owner, || {
        let source = capture(app);
        let epoch = owner.start(source.clone()).unwrap();
        assert!(owner.accepts(&source, &epoch));
        app.write()
            .runtime
            .set_model_override("provider", "b".into());
        app.write()
            .runtime
            .set_model_override("provider", "a".into());
        assert!(!owner.accepts(&source, &epoch));
        let mut owner = owner;
        owner.invalidate();
        let current = capture(app);
        let new = owner.start(current.clone()).unwrap();
        assert!(owner.accepts(&current, &new));
        assert!(!owner.accepts(&current, &epoch));
        app.write().auth.binding = Some(binding("bob"));
        app.write().auth.binding = Some(binding("alice"));
        app.write().auth.selection_epoch = Edit::default();
        assert!(!owner.accepts(&current, &new));
        assert_eq!(app.peek().chat.input, "Ω\r\n你好\n\n");
    });
}
#[test]
fn a_new_read_retires_only_the_stale_flight_and_preserves_unknown_intent_bytes() {
    let (dom, p) = mount();
    let mut owner = p.borrow().owner.unwrap();
    let mut app = p.borrow().app.unwrap();
    dom.in_scope(owner.owner, || {
        let intent = RetainedIntent {
            runtime: "a".repeat(32),
            principal: "alice".into(),
            request: ApplyUpdate {
                operation_id: "original".into(),
                expected_revision: 4,
                preview_id: "preview".into(),
                candidate_id: "candidate".into(),
            },
        };
        let raw = "retained original bytes\r\n\n".to_owned();
        owner.retained.set(Some(intent.clone()));
        owner.raw.set(Some(raw.clone()));
        let old = capture(app);
        let old_epoch = owner.start(old.clone()).unwrap();
        app.write().runtime.selection_epoch = Edit::default();
        app.write().runtime.selection_epoch = Edit::default();
        let current = capture(app);
        let current_epoch = owner.start(current.clone()).unwrap();
        assert!(owner.accepts(&current, &current_epoch));
        assert!(!owner.accepts(&old, &old_epoch));
        assert!(*owner.pending.peek());
        assert_eq!(owner.raw.peek().as_ref(), Some(&raw));
        assert_eq!(
            owner.retained.peek().as_ref().unwrap().request,
            intent.request
        );
        assert_eq!(app.peek().chat.input, "Ω\r\n你好\n\n");
    });
}
#[test]
fn update_settlement_accepts_only_the_original_reference_and_real_installed_metadata() {
    for outcome in [
        UpdateOutcome::Accepted {
            operation_id: "other".into(),
        },
        UpdateOutcome::Unknown {
            operation_id: "other".into(),
        },
        UpdateOutcome::Blocked {
            operation_id: "other".into(),
            reason: "not ours".into(),
        },
    ] {
        assert!(!matches_outcome(&outcome, "original"));
    }
    assert!(matches_outcome(
        &UpdateOutcome::Unknown {
            operation_id: "original".into()
        },
        "original"
    ));
    assert!(!matches_outcome(
        &UpdateOutcome::Unknown {
            operation_id: String::new()
        },
        ""
    ));
    let mut installed = InstalledBuild {
        version: "1".into(),
        build_id: "build".into(),
        source_revision: "source".into(),
        target: "linux".into(),
        installed_at: None,
    };
    assert!(!matches_outcome(
        &UpdateOutcome::Applied {
            operation_id: "other".into(),
            installed: installed.clone()
        },
        "original"
    ));
    assert!(matches_outcome(
        &UpdateOutcome::Applied {
            operation_id: "original".into(),
            installed: installed.clone()
        },
        "original"
    ));
    installed.build_id.clear();
    assert!(!matches_outcome(
        &UpdateOutcome::Applied {
            operation_id: "original".into(),
            installed
        },
        "original"
    ));
}
#[test]
fn retained_unknown_intent_is_scoped_and_blocks_reapply_without_mutating_drafts() {
    let (dom, p) = mount();
    let mut owner = p.borrow().owner.unwrap();
    let mut app = p.borrow().app.unwrap();
    dom.in_scope(owner.owner, || {
        owner.retained.set(Some(RetainedIntent {
            runtime: "a".repeat(32),
            principal: "alice".into(),
            request: ApplyUpdate {
                operation_id: "one".into(),
                expected_revision: 4,
                preview_id: "preview".into(),
                candidate_id: "candidate".into(),
            },
        }));
        owner.source.set(Some(capture(app)));
        owner.ready.set(true);
        assert!(owner.has_current_intent(app));
        owner.apply(app);
        assert!(!*owner.pending.peek());
        app.write().auth.binding = Some(binding("bob"));
        assert!(!owner.has_current_intent(app));
        assert_eq!(app.peek().chat.input, "Ω\r\n你好\n\n");
        assert_eq!(
            owner.retained.peek().as_ref().unwrap().request.operation_id,
            "one"
        );
    });
}
#[test]
fn request_owner_outlives_transient_about_page_but_not_root() {
    let (mut dom, p) = mount();
    let mut owner = p.borrow().owner.unwrap();
    let app = p.borrow().app.unwrap();
    let (finish, wait) = futures_channel::oneshot::channel::<()>();
    dom.in_scope(owner.owner, || {
        let source = capture(app);
        let epoch = owner.start(source.clone()).unwrap();
        Runtime::current().spawn(owner.owner, async move {
            wait.await.unwrap();
            if owner.accepts(&source, &epoch) {
                owner.pending.set(false);
            }
        });
    });
    dom.render_immediate_to_vec();
    p.borrow().show.unwrap().set(false);
    dom.render_immediate_to_vec();
    finish.send(()).unwrap();
    dom.render_immediate_to_vec();
    assert!(!*owner.pending.peek());
    let (finish, wait) = futures_channel::oneshot::channel::<()>();
    dom.in_scope(owner.owner, || {
        Runtime::current().spawn(owner.owner, async move {
            let _ = wait.await;
        });
    });
    dom.render_immediate_to_vec();
    drop(dom);
    assert!(finish.send(()).is_err());
}

#[cfg(all(
    target_os = "linux",
    any(feature = "webview", feature = "device-store"),
    not(feature = "server")
))]
mod native_records {
    use super::*;
    use crate::platform::device_preferences::fixtures::{DisposableRecords, Lease};
    use std::{cell::Cell, os::unix::fs::MetadataExt, path::Path};

    fn saved_root((lease, raw, saved): (Lease, String, Rc<Cell<bool>>)) -> Element {
        use_context_provider(|| lease);
        use_future(move || {
            let raw = raw.clone();
            let saved = saved.clone();
            let notify = dioxus::core::schedule_update();
            async move {
                store::save(Record::UpdateIntent, None, raw)
                    .await
                    .expect("original native journal writer");
                saved.set(true);
                notify();
            }
        });
        rsx! {}
    }
    fn loaded_root((lease, p): (Lease, Rc<RefCell<Probe>>)) -> Element {
        use_context_provider(|| lease);
        let app = use_signal(|| {
            let mut s = AppState::default();
            s.chat.input = "雪 e\u{301}\r\nsecond\rlast\n▎".into();
            s.chat.draft_activity.composition(true);
            s
        });
        // Original production update owner reads the journal. Its stored owner
        // labels are NOT authentication and no install endpoint is provided.
        let owner = super::super::provide(app, None);
        let _ = owner.ready.read();
        let _ = owner.error.read();
        use_hook(|| {
            let mut p = p.borrow_mut();
            p.owner = Some(owner);
            p.app = Some(app);
        });
        rsx! {}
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
            .expect("original disposable journal IO must finish");
        });
    }
    #[test]
    fn original_unknown_update_journal_loads_after_restart_without_replay_or_draft_mutation() {
        let records = DisposableRecords::new();
        let lease = records.lease();
        let intent = RetainedIntent {
            runtime: "historical-runtime".into(),
            principal: "historical-owner".into(),
            request: ApplyUpdate {
                operation_id: "original-unknown".into(),
                expected_revision: 4,
                preview_id: "original-preview".into(),
                candidate_id: "original-candidate".into(),
            },
        };
        let raw = format!("{}\r\n", serde_json::to_string(&Some(&intent)).unwrap());
        let saved = Rc::new(Cell::new(false));
        let mut dom =
            VirtualDom::new_with_props(saved_root, (lease.clone(), raw.clone(), saved.clone()));
        dom.rebuild_in_place();
        finish(&mut dom, || saved.get());
        drop(dom);
        let path = lease.record_path(Record::UpdateIntent).unwrap();
        let inode = std::fs::metadata(&path).unwrap().ino();
        for _ in 0..2 {
            let p = Rc::new(RefCell::new(Probe::default()));
            let mut dom = VirtualDom::new_with_props(loaded_root, (lease.clone(), p.clone()));
            dom.rebuild_in_place();
            let updates = p.borrow().owner.unwrap();
            let app = p.borrow().app.unwrap();
            finish(&mut dom, || *updates.ready.peek());
            assert!(updates.error.peek().is_none());
            assert_eq!(updates.raw.peek().as_ref(), Some(&raw));
            assert_eq!(
                updates.retained.peek().as_ref().unwrap().request,
                intent.request
            );
            assert!(
                updates.outcome.peek().is_none(),
                "a durable Unknown intent is not installation success"
            );
            assert!(
                !*updates.pending.peek() && !*updates.intent_pending.peek(),
                "restart never reapplies the original update"
            );
            assert_eq!(
                app.peek().chat.input.as_bytes(),
                "雪 e\u{301}\r\nsecond\rlast\n▎".as_bytes()
            );
            assert!(app.peek().chat.draft_activity.composing);
            drop(dom);
            assert_eq!(
                std::fs::metadata(&path).unwrap().ino(),
                inode,
                "load never renames/replays original intent"
            );
            assert_eq!(
                lease
                    .root()
                    .read(Path::new("update-intent.json"), 16384)
                    .unwrap()
                    .unwrap(),
                raw.as_bytes()
            );
        }
    }
}

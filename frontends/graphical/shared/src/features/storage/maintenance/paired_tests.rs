//! SAME root/pair and actual maintenance reducers; no physical/backend proof.
use super::*;
use crate::features::settings_services::paired_tests::{mount, pump, Transport, EXACT};
fn usage() -> StorageUsageView {
    let unknown = ByteMeasurement {
        bytes: None,
        observed_at: 7,
        complete: false,
        explanation: "fixture measurement unavailable".into(),
    };
    StorageUsageView {
        sqlite: unknown.clone(),
        wal: unknown.clone(),
        shared_memory: unknown.clone(),
        local_files: unknown.clone(),
        saved_bytes: unknown.clone(),
        memory_index_bytes: unknown,
        attachment_stored_bytes: 12,
        attachment_count: 1,
        saved_count: 1,
        retention: RetentionPolicy {
            revision: 2,
            usage_cache_days: 90,
        },
        preservation: vec!["Saved and drafts retained".into()],
    }
}
fn preview() -> CleanupPreview {
    CleanupPreview {
        id: "original-preview".into(),
        revision: 3,
        retention_revision: 2,
        expires_at: 100,
        candidate_rows: 1,
        candidate_bytes: 12,
        more_available: false,
        preservation: vec![],
    }
}
fn transport() -> Transport {
    Transport::new(|path, body| match path {
        "/api/data-maintenance/usage" => Ok(serde_json::to_vec(&usage()).unwrap()),
        "/api/data-maintenance/retention/save" => {
            let request: SaveRetentionRequest =
                serde_json::from_value(body["request"].clone()).unwrap();
            Ok(serde_json::to_vec(&RetentionPolicy {
                revision: request.expected_revision + 1,
                usage_cache_days: request.usage_cache_days,
            })
            .unwrap())
        }
        "/api/data-maintenance/cleanup/preview" => Ok(serde_json::to_vec(&preview()).unwrap()),
        "/api/data-maintenance/cleanup/apply" | "/api/data-maintenance/cleanup/cancel" => {
            assert_eq!(body["request"]["preview_id"], "original-preview");
            Ok(serde_json::to_vec(&CleanupResult {
                preview_id: "original-preview".into(),
                outcome: if path.ends_with("apply") {
                    MaintenanceOutcome::Applied
                } else {
                    MaintenanceOutcome::Cancelled
                },
                deleted_rows: if path.ends_with("apply") { 1 } else { 0 },
                deleted_payload_bytes: if path.ends_with("apply") { 12 } else { 0 },
            })
            .unwrap())
        }
        _ => panic!("unexpected effect: {path}"),
    })
}
fn editor(dom: &VirtualDom) -> Signal<MaintenanceEditor> {
    dom.in_scope(ScopeId::APP, || Signal::new(MaintenanceEditor::default()))
}
#[tokio::test]
async fn positive_usage_retention_preview_and_apply_match_original_revisions_and_current_pair() {
    let t = transport();
    let (mut dom, probe) = mount(t.owner().await);
    let owner = RequestOwner::runtime(probe.borrow().source.clone().unwrap());
    let mut e = editor(&dom);
    dom.in_scope(ScopeId::APP, || refresh(e, owner.clone()));
    pump(&mut dom);
    assert_eq!(e.peek().usage.as_ref().unwrap().retention.revision, 2);
    assert!(measured(&e.peek().usage.as_ref().unwrap().sqlite).starts_with("Not measured"));
    dom.in_scope(ScopeId::APP, || {
        submit(
            e,
            owner.clone(),
            Intent::Preview(CleanupPreviewRequest {
                expected_retention_revision: 2,
                max_rows: MAX_CLEANUP_ROWS,
            }),
        )
    });
    pump(&mut dom);
    assert!(e.peek().flight.is_none());
    assert_eq!(e.peek().preview.as_ref().unwrap().id, "original-preview");
    dom.in_scope(ScopeId::APP, || {
        submit(
            e,
            owner.clone(),
            Intent::Apply(ApplyCleanupRequest {
                preview_id: "original-preview".into(),
                expected_revision: 3,
            }),
        )
    });
    pump(&mut dom);
    assert_eq!(
        e.peek().result.as_ref().unwrap().outcome,
        MaintenanceOutcome::Applied
    );
    assert!(e.peek().preview.is_none() && e.peek().flight.is_none());
    e.with_mut(|e| {
        e.days = "30".into();
        e.dirty = true;
        e.activity.edited();
    });
    dom.in_scope(ScopeId::APP, || {
        submit(
            e,
            owner,
            Intent::Retention(SaveRetentionRequest {
                expected_revision: 2,
                usage_cache_days: 30,
            }),
        )
    });
    pump(&mut dom);
    assert_eq!(
        e.peek().usage.as_ref().unwrap().retention,
        RetentionPolicy {
            revision: 3,
            usage_cache_days: 30
        }
    );
    assert!(!e.peek().dirty && e.peek().flight.is_none());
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
async fn unknown_apply_cancel_or_retention_retains_original_preview_and_exact_edit_aba() {
    for action in [0, 1, 2] {
        for stale in [0, 1] {
            let t = transport();
            let (mut dom, probe) = mount(t.owner().await);
            let mut app = probe.borrow().app.unwrap();
            let owner = RequestOwner::runtime(probe.borrow().source.clone().unwrap());
            assert_eq!(owner.revalidate().await, Ok(()));
            let mut e = editor(&dom);
            e.with_mut(|e| {
                e.usage = Some(usage());
                e.preview = Some(preview());
                e.days = EXACT.into();
                e.dirty = true;
                e.activity.edited();
            });
            let (path, intent) = match action {
                0 => (
                    "/api/data-maintenance/cleanup/apply",
                    Intent::Apply(ApplyCleanupRequest {
                        preview_id: "original-preview".into(),
                        expected_revision: 3,
                    }),
                ),
                1 => (
                    "/api/data-maintenance/cleanup/cancel",
                    Intent::Cancel(ApplyCleanupRequest {
                        preview_id: "original-preview".into(),
                        expected_revision: 3,
                    }),
                ),
                _ => (
                    "/api/data-maintenance/retention/save",
                    Intent::Retention(SaveRetentionRequest {
                        expected_revision: 2,
                        usage_cache_days: 30,
                    }),
                ),
            };
            let release = t.delay(path);
            dom.in_scope(ScopeId::APP, || submit(e, owner.clone(), intent));
            pump(&mut dom);
            let original = e.peek().flight.clone().unwrap();
            match stale {
                0 => {
                    t.status.borrow_mut().authenticated = false;
                }
                1 => {
                    app.write().runtime.selection_epoch = Default::default();
                    app.write().runtime.selection_epoch = Default::default();
                }
                _ => e.with_mut(|e| {
                    e.days = "new".into();
                    e.activity.edited();
                    e.days = EXACT.into();
                    e.activity.composition(true);
                }),
            }
            release.send(()).unwrap();
            pump(&mut dom);
            assert!(e.peek().owns(&original));
            assert_eq!(e.peek().preview.as_ref().unwrap().id, "original-preview");
            assert!(e.peek().result.is_none());
            assert_eq!(e.peek().days.as_bytes(), EXACT.as_bytes());
            assert_eq!(e.peek().usage.as_ref().unwrap().retention.revision, 2);
            dom.in_scope(ScopeId::APP, || refresh(e, owner));
            pump(&mut dom);
            assert!(e.peek().owns(&original));
            assert_eq!(
                t.calls
                    .borrow()
                    .iter()
                    .filter(|p| p.as_str() == path)
                    .count(),
                1
            );
        }
    }
}
#[tokio::test]
async fn retention_completion_preserves_newer_input_and_releases_the_request() {
    let t = transport();
    let (mut dom, probe) = mount(t.owner().await);
    let owner = RequestOwner::runtime(probe.borrow().source.clone().unwrap());
    let mut e = editor(&dom);
    e.write().usage = Some(usage());
    let release = t.delay("/api/data-maintenance/retention/save");
    dom.in_scope(ScopeId::APP, || {
        submit(
            e,
            owner,
            Intent::Retention(SaveRetentionRequest {
                expected_revision: 2,
                usage_cache_days: 30,
            }),
        )
    });
    pump(&mut dom);
    e.with_mut(|e| {
        e.days = "45".into();
        e.dirty = true;
        e.activity.edited();
    });
    release.send(()).unwrap();
    pump(&mut dom);
    assert!(e.peek().flight.is_none());
    assert!(e.peek().dirty);
    assert_eq!(e.peek().days, "45");
    assert_eq!(e.peek().usage.as_ref().unwrap().retention.revision, 3);
}

#[tokio::test]
async fn expired_or_busy_preview_refusals_release_the_request() {
    for status in [410, 429] {
        let t = Transport::new(move |path, _| {
            assert_eq!(path, "/api/data-maintenance/cleanup/apply");
            Err(ClientError::Rejected(status))
        });
        let (mut dom, probe) = mount(t.owner().await);
        let owner = RequestOwner::runtime(probe.borrow().source.clone().unwrap());
        let mut e = editor(&dom);
        e.with_mut(|e| {
            e.usage = Some(usage());
            e.preview = Some(preview());
            e.days = EXACT.into();
            e.dirty = true;
        });
        dom.in_scope(ScopeId::APP, || {
            submit(
                e,
                owner,
                Intent::Apply(ApplyCleanupRequest {
                    preview_id: "original-preview".into(),
                    expected_revision: 3,
                }),
            )
        });
        pump(&mut dom);
        assert!(e.peek().flight.is_none());
        assert!(e.peek().dirty);
        assert_eq!(e.peek().days, EXACT);
    }
}

#[tokio::test]
async fn failed_reply_still_freshly_validates_and_metadata_does_not_settle_unknown() {
    let t = Transport::new(|path, _| match path {
        "/api/data-maintenance/retention/save" => Err(ClientError::Offline),
        "/api/data-maintenance/usage" => Ok(serde_json::to_vec(&usage()).unwrap()),
        _ => panic!("unexpected effect: {path}"),
    });
    let (mut dom, probe) = mount(t.owner().await);
    let owner = RequestOwner::runtime(probe.borrow().source.clone().unwrap());
    let mut e = editor(&dom);
    e.write().usage = Some(usage());
    dom.in_scope(ScopeId::APP, || {
        submit(
            e,
            owner.clone(),
            Intent::Retention(SaveRetentionRequest {
                expected_revision: 2,
                usage_cache_days: 30,
            }),
        )
    });
    pump(&mut dom);
    let original = e.peek().flight.clone().unwrap();
    assert_eq!(t.calls.borrow().last().unwrap(), "/api/auth/status");
    dom.in_scope(ScopeId::APP, || refresh(e, owner));
    pump(&mut dom);
    assert!(e.peek().owns(&original));
    assert_eq!(
        e.peek().usage.as_ref().unwrap().retention.usage_cache_days,
        90
    );
}
#[tokio::test]
async fn original_preflight_edit_or_replacement_operation_prevents_dispatch_and_settles_only_its_token(
) {
    let t = transport();
    let (mut dom, probe) = mount(t.owner().await);
    let owner = RequestOwner::runtime(probe.borrow().source.clone().unwrap());
    let mut e = editor(&dom);
    e.write().usage = Some(usage());
    let release = t.delay("/api/auth/status");
    dom.in_scope(ScopeId::APP, || {
        submit(
            e,
            owner,
            Intent::Retention(SaveRetentionRequest {
                expected_revision: 2,
                usage_cache_days: 30,
            }),
        )
    });
    pump(&mut dom);
    let mut replacement = e.peek().flight.clone().unwrap();
    replacement.id = Default::default();
    e.write().flight = Some(replacement.clone());
    release.send(()).unwrap();
    pump(&mut dom);
    assert!(e.peek().owns(&replacement));
    assert!(!t
        .calls
        .borrow()
        .iter()
        .any(|p| p == "/api/data-maintenance/retention/save"));
}
#[tokio::test]
async fn registered_root_retirement_cannot_be_rearmed_by_new_maintenance_read_or_same_labels() {
    let t = transport();
    let (mut dom, probe) = mount(t.owner().await);
    let owner = RequestOwner::runtime(probe.borrow().source.clone().unwrap());
    let e = editor(&dom);
    dom.in_scope(ScopeId::APP, || refresh(e, owner.clone()));
    pump(&mut dom);
    assert!(e.peek().usage.is_some());
    let relay = probe.borrow().relay.clone().unwrap();
    dom.in_scope(ScopeId::APP, || relay.retire(&relay.capture()).unwrap());
    let count = t.calls.borrow().len();
    dom.in_scope(ScopeId::APP, || refresh(e, owner));
    pump(&mut dom);
    assert_eq!(t.calls.borrow().len(), count);
    assert!(e.peek().usage.is_some());
}

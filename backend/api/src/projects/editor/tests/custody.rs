//! Registered real save requests, with captured runtime and exact live proof.
use super::*;
use kanto_runtime::projects::{
    effect::{Probe, Stage},
    Directory,
};
use std::{sync::Arc, time::Duration};

struct Release(Arc<Probe>);
impl Drop for Release {
    fn drop(&mut self) {
        self.0.release();
    }
}
async fn reached(probe: &Probe) {
    tokio::time::timeout(Duration::from_secs(5), probe.reached())
        .await
        .expect("registered save reached the actual wait");
}
fn bytes(root: &Root) -> String {
    std::fs::read_to_string(root.0.join("project/file")).unwrap()
}

#[tokio::test]
async fn registered_valid_editor_save_is_refused_after_runtime_gate_closes() {
    let (root, _store, app, resources, token, target) = fixture().await;
    let file = opened(&app, &token, &target).await;
    resources.handles.lifecycle.request_stop();
    let save = SaveFile {
        target,
        expected_revision: file.revision,
        content: "must not publish".into(),
    };
    let response = app
        .oneshot(request(
            "/api/projects/editor/save",
            Some(&token),
            json!({"request": save}),
        ))
        .await
        .unwrap();
    assert!(!response.status().is_success());
    assert_eq!(bytes(&root), "original 日本\r\n");
    assert_eq!(resources.handles.lifecycle.outstanding(), 0);
    assert!(resources.shutdown_owned_work(Duration::ZERO).await.clean());
}

#[derive(Clone, Copy, Debug)]
enum Revoke {
    Session,
    Device,
    Principal,
    Grant,
    FrozenRoot,
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn queued_registered_editor_save_rechecks_exact_session_device_role_grant_and_root_after_all_waits(
) {
    for stage in [Stage::CapacityWait, Stage::LeaseWait] {
        for revoke in [
            Revoke::Session,
            Revoke::Device,
            Revoke::Principal,
            Revoke::Grant,
            Revoke::FrozenRoot,
        ] {
            let (root, store, app, resources, token, target) = fixture().await;
            let file = opened(&app, &token, &target).await;
            let now = crate::auth::http::now().unwrap();
            let owner = store
                .identity()
                .authenticate(&token, now)
                .await
                .unwrap()
                .unwrap();
            let proof = if matches!(revoke, Revoke::Device) {
                let endpoint = "a".repeat(64);
                store
                    .machines()
                    .create_pairing_invitation(
                        &owner,
                        "invite_AAAAAAAAAAAAAAAAAAAA",
                        &kanto_runtime::machines::secret_hash(&[1; 32]),
                        now + 60,
                        now,
                    )
                    .await
                    .unwrap();
                store
                    .machines()
                    .pair_device(
                        "invite_AAAAAAAAAAAAAAAAAAAA",
                        &[1; 32],
                        &endpoint,
                        "device_AAAAAAAAAAAAAAAAAAAA",
                        "Phone",
                        &[3; 32],
                        now,
                    )
                    .await
                    .unwrap();
                Some(
                    store
                        .machines()
                        .authenticate_device_authority(
                            &endpoint,
                            "device_AAAAAAAAAAAAAAAAAAAA",
                            &[3; 32],
                            now,
                        )
                        .await
                        .unwrap(),
                )
            } else {
                None
            };
            let project = Projects::new(store.database.clone())
                .open_frozen("owner", &target.project_directory_id)
                .await
                .unwrap();
            let capacity = if stage == Stage::CapacityWait {
                Some(
                    resources
                        .handles
                        .lifecycle
                        .hold_file_effect_capacity()
                        .await,
                )
            } else {
                None
            };
            let lease = if stage == Stage::LeaseWait {
                Some(project.mutation_lease().unwrap())
            } else {
                None
            };
            let probe = Probe::new(stage);
            let release = Release(Arc::clone(&probe));
            resources
                .handles
                .lifecycle
                .install_file_effect_probe(Arc::clone(&probe));
            let save = SaveFile {
                target,
                expected_revision: file.revision,
                content: "must not publish".into(),
            };
            let mut call = request(
                "/api/projects/editor/save",
                if proof.is_some() { None } else { Some(&token) },
                json!({"request": save}),
            );
            if let Some(proof) = proof {
                call.extensions_mut()
                    .insert(crate::auth::http::VerifiedDevice::from_device(proof));
            }
            let job = tokio::spawn(async move { app.oneshot(call).await.unwrap() });
            reached(&probe).await;
            match revoke {
                Revoke::Session => {
                    store.identity().revoke_session(&token).await.unwrap();
                    // A different valid session for this same principal cannot
                    // repair the revoked exact session captured by the save.
                    store.identity().issue_session("owner", now).await.unwrap();
                }
                Revoke::Device => {
                    assert!(store
                        .machines()
                        .revoke_device(&owner, "device_AAAAAAAAAAAAAAAAAAAA", now)
                        .await
                        .unwrap());
                }
                Revoke::Principal => {
                    sqlx::query("update users set enabled=false where id='owner'")
                        .execute(store.database.sqlite_pool().unwrap())
                        .await
                        .unwrap();
                }
                Revoke::Grant => {
                    sqlx::query("delete from workspaces where principal_id='owner'")
                        .execute(store.database.sqlite_pool().unwrap())
                        .await
                        .unwrap();
                }
                Revoke::FrozenRoot => {
                    std::fs::rename(root.0.join("project"), root.0.join("original-project"))
                        .unwrap();
                    std::fs::create_dir(root.0.join("project")).unwrap();
                    std::fs::write(root.0.join("project/file"), "different inode").unwrap();
                }
            }
            drop(capacity);
            drop(lease);
            drop(release);
            let response = tokio::time::timeout(Duration::from_secs(5), job)
                .await
                .unwrap()
                .unwrap();
            assert!(!response.status().is_success(), "{stage:?}/{revoke:?}");
            if matches!(revoke, Revoke::FrozenRoot) {
                assert_eq!(
                    std::fs::read_to_string(root.0.join("original-project/file")).unwrap(),
                    "original 日本\r\n"
                );
                assert_eq!(
                    bytes(&root),
                    "different inode",
                    "never retarget the captured Directory"
                );
            } else {
                assert_eq!(bytes(&root), "original 日本\r\n");
            }
            assert_eq!(resources.handles.lifecycle.outstanding(), 0);
            assert!(resources.shutdown_owned_work(Duration::ZERO).await.clean());
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn registered_save_physical_owner_outlives_aborted_http_waiter_and_shutdown_reports_unjoined()
{
    let (root, _store, app, resources, token, target) = fixture().await;
    let file = opened(&app, &token, &target).await;
    let probe = Probe::new(Stage::Begun);
    let release = Release(Arc::clone(&probe));
    resources
        .handles
        .lifecycle
        .install_file_effect_probe(Arc::clone(&probe));
    let save = SaveFile {
        target,
        expected_revision: file.revision,
        content: "physically settled".into(),
    };
    let call = request(
        "/api/projects/editor/save",
        Some(&token),
        json!({"request": save}),
    );
    let job = tokio::spawn(async move { app.oneshot(call).await.unwrap() });
    reached(&probe).await;
    job.abort();
    assert!(job.await.unwrap_err().is_cancelled());
    assert_eq!(resources.handles.lifecycle.outstanding(), 1);
    let report = resources.shutdown_owned_work(Duration::ZERO).await;
    assert!(
        !report.clean(),
        "the physical closure is still held: {report:?}"
    );
    assert_eq!(report.unjoined, 1);
    assert_eq!(report.effects_aborted, 1);
    assert!(!report.admission_quiesced);
    assert_eq!(bytes(&root), "original 日本\r\n");
    drop(release);
    let observed = resources.shutdown_owned_work(Duration::from_secs(5)).await;
    assert_eq!(observed.unjoined, 0);
    assert!(observed.admission_quiesced);
    assert_eq!(
        bytes(&root),
        "physically settled",
        "begun writes settle instead of vanishing with the waiter"
    );
    let (dev, ino) = Directory::identity(root.0.join("project").to_str().unwrap()).unwrap();
    let directory = Directory::open(root.0.join("project").to_str().unwrap(), &dev, &ino).unwrap();
    assert!(
        directory.mutation_lease().is_ok(),
        "physical completion releases the directory lease"
    );
}

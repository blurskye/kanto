//! Actual registered auth/router, issued sessions and protected HttpState root.
//! The fixture mounts the real routes and caller predicate over a canonically migrated store.
use super::*;
use dioxus::server::axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use kanto_runtime::{
    identity::caller::AuthenticatedCaller, resources::RuntimeResources,
    storage::installed::DurableStore,
};
use std::{path::PathBuf, time::Duration};
use tower::ServiceExt;
struct Fixture {
    root: PathBuf,
    resources: RuntimeResources,
    caller: AuthenticatedCaller,
    token: String,
    state: crate::auth::http::HttpState,
}
impl Fixture {
    async fn new() -> Self {
        use std::os::unix::fs::DirBuilderExt;
        let root =
            std::env::temp_dir().join(format!("kanto-memory-ingress-{}", uuid::Uuid::new_v4()));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&root)
            .unwrap();
        let store = DurableStore::connect_at(
            &format!("sqlite://{}", root.join("fixture.sqlite3").display()),
            &root,
        )
        .await
        .unwrap();
        let phc = store
            .identity()
            .hash_password("disposable original memory password")
            .await
            .unwrap();
        store
            .identity()
            .create_initial_admin("owner", "Owner", &phc, now())
            .await
            .unwrap();
        let resources = RuntimeResources::from_store(store.clone(), &root).unwrap();
        let token = store
            .identity()
            .issue_session("owner", now())
            .await
            .unwrap()
            .token;
        let caller = AuthenticatedCaller::from_session(resources.clone(), token.clone())
            .await
            .unwrap();
        let state =
            crate::auth::http::HttpState::new(&store, root.clone(), "https://kanto.test").unwrap();
        Self {
            root,
            resources,
            caller,
            token,
            state,
        }
    }
    fn app(&self) -> Router {
        crate::host::router(
            crate::host::headless_frontend(),
            self.resources.clone(),
            self.state.clone(),
        )
    }
    async fn request(&self) -> SubmitMemoryOperation {
        let s = kanto_runtime::memory::service::MemoryService::for_principal(
            &self.resources.store.database,
            &self.resources.data_dir,
            &self.resources.credential_store,
            self.caller.principal(),
            None,
        )
        .await
        .unwrap()
        .settings_snapshot()
        .await
        .unwrap();
        let intent = MemoryOperationIntent::Settings(SaveMemorySettings {
            operation_id: format!("original:{}", uuid::Uuid::new_v4()),
            value: s,
        });
        let reference = kanto_runtime::memory::service::original::reference(
            self.state.runtime_id.clone(),
            &intent,
        )
        .unwrap();
        SubmitMemoryOperation { reference, intent }
    }
    fn wire(&self, path: &str, body: serde_json::Value, token: &str) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri(path)
            .header("host", "kanto.test")
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {token}"))
            .body(Body::from(body.to_string()))
            .unwrap()
    }
    async fn close(self) {
        assert!(self
            .resources
            .shutdown_owned_work(Duration::from_secs(3))
            .await
            .clean());
        drop(self.caller);
        drop(self.resources);
        std::fs::remove_dir_all(self.root).unwrap();
    }
}
fn now() -> i64 {
    kanto_runtime::storage::unix_timestamp().unwrap() as i64
}
async fn decode(response: dioxus::server::axum::response::Response) -> MemoryOperationStatus {
    assert_eq!(response.status(), StatusCode::OK);
    serde_json::from_slice(&to_bytes(response.into_body(), 131072).await.unwrap()).unwrap()
}
async fn injected<T>(f: &Fixture, caller: bool, future: impl std::future::Future<Output = T>) -> T {
    let (mut parts, ()) = dioxus::fullstack::http::Request::builder()
        .body(())
        .unwrap()
        .into_parts();
    parts.extensions.insert(f.resources.clone());
    parts.extensions.insert(f.caller.principal().clone());
    parts.extensions.insert(f.state.clone());
    if caller {
        parts.extensions.insert(f.caller.clone());
    }
    dioxus::fullstack::FullstackContext::new(parts)
        .scope(future)
        .await
}
#[tokio::test]
async fn actual_authenticated_submit_lost_ack_and_fresh_session_status_have_same_original_receipt()
{
    let f = Fixture::new().await;
    let request = f.request().await;
    let response = f
        .app()
        .oneshot(f.wire(SUBMIT, serde_json::json!({"submitted":request}), &f.token))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    // Lose the actual HTTP acknowledgement without decoding its body. Recovery
    // uses a fresh authenticated status read, never a mutating resubmission.
    drop(response);
    f.resources
        .store
        .identity()
        .revoke_session(&f.token)
        .await
        .unwrap();
    let fresh = f
        .resources
        .store
        .identity()
        .issue_session("owner", now())
        .await
        .unwrap();
    let observed = decode(
        f.app()
            .oneshot(f.wire(
                STATUS,
                serde_json::json!({"reference":request.reference}),
                &fresh.token,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert!(observed.matches(&request));
    let MemoryOperationOutcome::ConfirmedSettings(saved) = &observed.outcome else {
        panic!("the lost response must still have a committed result")
    };
    let MemoryOperationIntent::Settings(original) = &request.intent else {
        unreachable!()
    };
    assert_eq!(saved.settings, original.value.settings);
    assert_eq!(saved.revision, original.value.revision + 1);
    let again = decode(
        f.app()
            .oneshot(f.wire(
                STATUS,
                serde_json::json!({"reference":request.reference}),
                &fresh.token,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert!(again == observed);
    assert_eq!(
        f.app()
            .oneshot(f.wire(
                STATUS,
                serde_json::json!({"reference":request.reference}),
                &f.token
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    f.close().await;
}
#[tokio::test]
async fn bare_principal_and_foreign_runtime_or_inherited_caller_cannot_mutate() {
    let f = Fixture::new().await;
    let submitted = f.request().await;
    assert!(
        injected(&f, false, submit_memory_operation(submitted.clone()))
            .await
            .is_err()
    );
    let mut foreign = submitted.clone();
    foreign.reference.runtime_id = "0".repeat(32);
    assert!(injected(&f, true, submit_memory_operation(foreign))
        .await
        .is_err());
    let mut forged = f.wire(
        SUBMIT,
        serde_json::json!({"submitted":submitted}),
        "invalid-session",
    );
    forged.extensions_mut().insert(f.caller.clone());
    forged.extensions_mut().insert(f.caller.principal().clone());
    assert_eq!(
        f.app().oneshot(forged).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    let positive = injected(&f, true, submit_memory_operation(submitted.clone()))
        .await
        .unwrap();
    assert!(positive.matches(&submitted));
    f.close().await;
}
#[tokio::test]
async fn retired_memory_mutation_routes_are_not_registered() {
    let f = Fixture::new().await;
    for path in [
        "/api/settings/context/memory/save",
        "/api/settings/context/memory/correct",
        "/api/settings/context/memory/delete",
    ] {
        let response = f
            .app()
            .oneshot(f.wire(path, serde_json::json!({}), &f.token))
            .await
            .unwrap();
        assert!(
            matches!(
                response.status(),
                StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED
            ),
            "{path}: {}",
            response.status()
        );
    }
    f.close().await;
}

#[tokio::test]
async fn memory_file_routes_load_and_save_only_in_file_mode_and_refuse_stale_text() {
    use kanto_contracts::memory::{MemoryMode, MemorySettings};
    let f = Fixture::new().await;
    let set_mode = |mode: MemoryMode| {
        let f = &f;
        async move {
            let service = kanto_runtime::memory::service::MemoryService::for_principal(
                &f.resources.store.database,
                &f.resources.data_dir,
                &f.resources.credential_store,
                f.caller.principal(),
                None,
            )
            .await
            .unwrap();
            let revision = service.settings_snapshot().await.unwrap().revision;
            service
                .save_settings_snapshot(kanto_contracts::memory::MemorySettingsSnapshot {
                    revision,
                    settings: MemorySettings {
                        mode,
                        ..Default::default()
                    },
                })
                .await
                .unwrap();
        }
    };
    const LOAD: &str = "/api/settings/context/memory/file/load";
    const SAVE: &str = "/api/settings/context/memory/file/save";

    set_mode(MemoryMode::Direct).await;
    let refused = f
        .app()
        .oneshot(f.wire(LOAD, serde_json::json!({}), &f.token))
        .await
        .unwrap();
    assert_ne!(
        refused.status(),
        StatusCode::OK,
        "the file is read only in File mode"
    );

    set_mode(MemoryMode::File).await;
    let saved = f
        .app()
        .oneshot(f.wire(
            SAVE,
            serde_json::json!({"expected": "", "text": "- Likes tea\n"}),
            &f.token,
        ))
        .await
        .unwrap();
    assert_eq!(saved.status(), StatusCode::OK);
    let loaded = f
        .app()
        .oneshot(f.wire(LOAD, serde_json::json!({}), &f.token))
        .await
        .unwrap();
    assert_eq!(loaded.status(), StatusCode::OK);
    let text: String =
        serde_json::from_slice(&to_bytes(loaded.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(text, "- Likes tea\n");

    // An editor buffer loaded before the save must not overwrite the newer text.
    let stale = f
        .app()
        .oneshot(f.wire(
            SAVE,
            serde_json::json!({"expected": "", "text": "- Overwrites\n"}),
            &f.token,
        ))
        .await
        .unwrap();
    assert_ne!(stale.status(), StatusCode::OK);
    f.close().await;
}

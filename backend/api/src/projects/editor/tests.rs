//! Registered ingress with an owned installation/project and no listener/provider.
use super::*;
use crate::{auth::http::HttpState, host, resources::RuntimeResources};
use dioxus::server::axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use kanto_runtime::{projects::Projects, storage::installed::DurableStore};
use serde_json::json;
use tower::ServiceExt;

mod custody;

struct Root(std::path::PathBuf);
impl Drop for Root {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn fixture() -> (
    Root,
    DurableStore,
    Router,
    RuntimeResources,
    String,
    FileTarget,
) {
    let root =
        Root(std::env::temp_dir().join(format!("kanto-editor-ingress-{}", uuid::Uuid::new_v4())));
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir(&root.0).unwrap();
    std::fs::set_permissions(&root.0, std::fs::Permissions::from_mode(0o700)).unwrap();
    let project = root.0.join("project");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("file"), "original 日本\r\n").unwrap();
    let store = DurableStore::connect("sqlite::memory:").await.unwrap();
    store.migrate().await.unwrap();
    store
        .identity()
        .create_initial_admin("owner", "Owner", "unused-fixture-hash", 1)
        .await
        .unwrap();
    let now = crate::auth::http::now().unwrap();
    let session = store.identity().issue_session("owner", now).await.unwrap();
    let owner = store
        .identity()
        .authenticate(&session.token, now)
        .await
        .unwrap()
        .unwrap();
    let grant = Projects::new(store.database.clone())
        .register(&owner, project.to_str().unwrap())
        .await
        .unwrap();
    let resources =
        RuntimeResources::from_store(store.clone(), &root.0.join("installation")).unwrap();
    let state = HttpState::new(&store, resources.data_dir.clone(), "https://editor.test").unwrap();
    let router = host::router(host::headless_frontend(), resources.clone(), state);
    (
        root,
        store,
        router,
        resources,
        session.token,
        FileTarget {
            project_directory_id: grant.id,
            path: "file".into(),
        },
    )
}
fn request(path: &str, token: Option<&str>, body: serde_json::Value) -> Request<Body> {
    let mut builder = Request::builder()
        .method("POST")
        .uri(path)
        .header("host", "editor.test")
        .header("content-type", "application/json");
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    builder.body(Body::from(body.to_string())).unwrap()
}
async fn opened(app: &Router, token: &str, target: &FileTarget) -> FileSnapshot {
    let response = app
        .clone()
        .oneshot(request(
            "/api/projects/editor/open",
            Some(token),
            json!({"target": target}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await.unwrap()).unwrap()
}

#[tokio::test]
async fn editor_routes_preserve_revision_conflicts_empty_files_and_absence() {
    let (root, _store, app, _resources, token, target) = fixture().await;
    let file = opened(&app, &token, &target).await;
    assert_eq!(file.content, "original 日本\r\n");
    std::fs::write(root.0.join("project/file"), "external").unwrap();
    let mut save = SaveFile {
        target: target.clone(),
        expected_revision: file.revision,
        content: "mine".into(),
    };
    let response = app
        .clone()
        .oneshot(request(
            "/api/projects/editor/save",
            Some(&token),
            json!({"request": save}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let result: SaveOutcome =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert!(matches!(result, SaveOutcome::Conflict { .. }));
    assert_eq!(
        std::fs::read_to_string(root.0.join("project/file")).unwrap(),
        "external"
    );
    save.expected_revision = opened(&app, &token, &target).await.revision;
    save.content.clear();
    let response = app
        .clone()
        .oneshot(request(
            "/api/projects/editor/save",
            Some(&token),
            json!({"request": save}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let result: SaveOutcome =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert!(matches!(result, SaveOutcome::Saved { file } if file.content.is_empty()));
    let empty = opened(&app, &token, &target).await;
    assert!(empty.content.is_empty());
    std::fs::remove_file(root.0.join("project/file")).unwrap();
    save.expected_revision = empty.revision;
    for (path, body) in [
        ("/api/projects/editor/open", json!({"target": target})),
        ("/api/projects/editor/save", json!({"request": save})),
    ] {
        assert!(!app
            .clone()
            .oneshot(request(path, Some(&token), body))
            .await
            .unwrap()
            .status()
            .is_success());
    }
    assert!(!root.0.join("project/file").exists());
}

#[tokio::test]
async fn legacy_registered_writer_refuses_without_publishing_or_creating_files() {
    let (root, _store, app, _resources, token, target) = fixture().await;
    for path in ["file", "legacy-new-file"] {
        let response = app.clone().oneshot(request("/api/workspace/write-file", Some(&token), json!({
            "project_directory_id": target.project_directory_id, "path": path, "content": "must not publish",
        }))).await.unwrap();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = to_bytes(response.into_body(), 4096).await.unwrap();
        let error = std::str::from_utf8(&body).unwrap();
        assert!(
            error.contains("Unrevisioned writes are unsupported"),
            "registered legacy refusal must execute: {error}"
        );
        assert!(error.contains("/api/projects/editor/save"));
        assert_eq!(
            std::fs::read_to_string(root.0.join("project/file")).unwrap(),
            "original 日本\r\n"
        );
        assert!(!root.0.join("project/legacy-new-file").exists());
    }
    assert_eq!(
        std::fs::read_dir(root.0.join("project")).unwrap().count(),
        1,
        "no publication temp or compatibility write"
    );
}

#[tokio::test]
async fn editor_routes_reject_missing_forged_foreign_and_revoked_authority() {
    let (root, store, app, _resources, token, target) = fixture().await;
    let file = opened(&app, &token, &target).await;
    let save = SaveFile {
        target: target.clone(),
        expected_revision: file.revision,
        content: "forged".into(),
    };
    let pool = store.database.sqlite_pool().unwrap();
    sqlx::query("insert into users(id,username,role,enabled,created_at,updated_at) values('other','other','admin',true,1,1),('member','member','member',true,1,1)").execute(pool).await.unwrap();
    let now = crate::auth::http::now().unwrap();
    let other = store.identity().issue_session("other", now).await.unwrap();
    let member = store.identity().issue_session("member", now).await.unwrap();
    for (path, body) in [
        ("/api/projects/editor/open", json!({"target": target})),
        ("/api/projects/editor/save", json!({"request": save})),
    ] {
        for (credential, status) in [
            (None, StatusCode::UNAUTHORIZED),
            (Some(other.token.as_str()), StatusCode::FORBIDDEN),
            (Some(member.token.as_str()), StatusCode::FORBIDDEN),
        ] {
            let mut forged = request(path, credential, body.clone());
            forged
                .headers_mut()
                .insert("x-kanto-device-id", "owner".parse().unwrap());
            assert_eq!(app.clone().oneshot(forged).await.unwrap().status(), status);
        }
    }
    store.identity().revoke_session(&token).await.unwrap();
    assert_eq!(
        app.oneshot(request(
            "/api/projects/editor/save",
            Some(&token),
            json!({"request": save})
        ))
        .await
        .unwrap()
        .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        std::fs::read_to_string(root.0.join("project/file")).unwrap(),
        "original 日本\r\n"
    );
}

#[tokio::test]
async fn principal_only_in_process_read_does_not_mint_editor_save_continuation() {
    let (root, store, app, _resources, token, target) = fixture().await;
    let owner = store
        .identity()
        .authenticate(&token, crate::auth::http::now().unwrap())
        .await
        .unwrap()
        .unwrap();
    let call = request(
        "/api/projects/editor/open",
        Some(&token),
        json!({"target": target}),
    );
    let response = app.clone().oneshot(call).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let snapshot: FileSnapshot =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(snapshot.target, target);
    assert_eq!(snapshot.content, "original 日本\r\n");
    let mut call = request(
        "/api/projects/editor/save",
        None,
        json!({"request": SaveFile {
            target, expected_revision: snapshot.revision, content: "in-process saved".into(),
        }}),
    );
    call.extensions_mut().insert(owner);
    let response = app.oneshot(call).await.unwrap();
    assert!(
        !response.status().is_success(),
        "principal-only composition cannot mint live save authority"
    );
    assert_eq!(
        std::fs::read_to_string(root.0.join("project/file")).unwrap(),
        "original 日本\r\n"
    );
}

#[cfg(feature = "iroh")]
#[tokio::test]
async fn device_rpc_calls_real_editor_and_access_routes_without_http_credentials() {
    use crate::{application_rpc::ApplicationRpc, machines::MachineIngress};
    use futures_util::StreamExt;
    use kanto_iroh_transport::{
        application::{ApplicationRequest, ApplicationService},
        ControlRequest, SecretKey, PROTOCOL_VERSION,
    };
    use std::sync::{Arc, OnceLock};
    let (root, store, app, _resources, token, target) = fixture().await;
    let now = crate::auth::http::now().unwrap();
    let owner = store
        .identity()
        .authenticate(&token, now)
        .await
        .unwrap()
        .unwrap();
    let peer = SecretKey::from_bytes(&[5; 32]).public();
    let id = "device_AAAAAAAAAAAAAAAAAAAA";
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
            &peer.to_string(),
            id,
            "Phone",
            &[3; 32],
            now,
        )
        .await
        .unwrap();
    let rpc = ApplicationRpc::new(
        app,
        MachineIngress {
            service: store.machines().clone(),
            endpoint: Arc::new(OnceLock::new()),
        },
        "https://editor.test",
    )
    .unwrap();
    let call = |path: &str, body: serde_json::Value| ApplicationRequest {
        auth: ControlRequest {
            protocol_version: PROTOCOL_VERSION,
            device_id: id.into(),
            device_secret: [3; 32],
        },
        method: "POST".into(),
        path: path.into(),
        content_type: "application/json".into(),
        body: body.to_string().into_bytes(),
    };
    let mut response = rpc
        .handle(
            peer,
            call("/api/projects/editor/open", json!({"target": target})),
        )
        .await;
    assert_eq!(response.head.status, 200);
    let mut bytes = Vec::new();
    while let Some(chunk) = response.body.next().await {
        bytes.extend(chunk.unwrap());
    }
    let file: FileSnapshot = serde_json::from_slice(&bytes).unwrap();
    let save = SaveFile {
        target: target.clone(),
        expected_revision: file.revision,
        content: "remote saved".into(),
    };
    let response = rpc
        .handle(
            peer,
            call("/api/projects/editor/save", json!({"request": save})),
        )
        .await;
    assert_eq!(response.head.status, 200);
    assert_eq!(
        std::fs::read_to_string(root.0.join("project/file")).unwrap(),
        "remote saved"
    );
    let chat_id = store.create_chat("Remote choice").await.unwrap();
    let selection = kanto_contracts::conversations::sessions::ChatRuntimeSelection {
        chat_id,
        model_selection: None,
        agent_id: "agent".into(),
        provider_id: "fixture-provider".into(),
        model_id: "fixture-model".into(),
        thinking_variant: kanto_contracts::providers::ThinkingVariant::High,
        access_scope: None,
        worktree: None,
    };
    kanto_runtime::conversations::service::save_chat_runtime(&store.database, &selection)
        .await
        .unwrap();
    assert_eq!(
        rpc.handle(
            peer,
            call(
                "/api/conversations/access",
                json!({"request": {"chat_id": chat_id, "access_scope": "read_only"}})
            )
        )
        .await
        .head
        .status,
        200
    );
    let actual = kanto_runtime::conversations::service::load_chat_runtime(&store.database, chat_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(actual.model_id, selection.model_id);
    assert_eq!(
        actual.access_scope,
        Some(kanto_contracts::runs::access::AccessScope::ReadOnly)
    );
    store
        .machines()
        .revoke_device(&owner, id, now)
        .await
        .unwrap();
    for (path, body) in [
        ("/api/projects/editor/open", json!({"target": target})),
        ("/api/projects/editor/save", json!({"request": save})),
        (
            "/api/conversations/access",
            json!({"request": {"chat_id": chat_id, "access_scope": "full_access"}}),
        ),
    ] {
        assert_eq!(rpc.handle(peer, call(path, body)).await.head.status, 403);
    }
    assert_eq!(
        std::fs::read_to_string(root.0.join("project/file")).unwrap(),
        "remote saved"
    );
}

#[tokio::test]
async fn editor_rejects_cross_runtime_expectations_without_touching_the_file() {
    let (root, _store, app, _resources, token, target) = fixture().await;
    let file = opened(&app, &token, &target).await;
    let mut wrong = request(
        "/api/projects/editor/save",
        Some(&token),
        json!({"request": SaveFile {
            target, expected_revision: file.revision, content: "wrong runtime".into(),
        }}),
    );
    wrong
        .headers_mut()
        .insert("x-kanto-runtime", "another-runtime".parse().unwrap());
    assert_eq!(
        app.oneshot(wrong).await.unwrap().status(),
        StatusCode::PRECONDITION_FAILED
    );
    assert_eq!(
        std::fs::read_to_string(root.0.join("project/file")).unwrap(),
        "original 日本\r\n"
    );
}

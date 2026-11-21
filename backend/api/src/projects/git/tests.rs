use super::*;

fn private_root(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir(path).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
}

#[tokio::test]
async fn git_authority_requires_the_current_revocable_session_not_request_labels() {
    let root = std::env::temp_dir().join(format!("kanto-git-api-{}", uuid::Uuid::new_v4()));
    private_root(&root);
    let store = kanto_runtime::storage::installed::DurableStore::connect("sqlite::memory:")
        .await
        .unwrap();
    store.migrate().await.unwrap();
    let identity = store.identity();
    identity
        .create_initial_admin("owner", "Owner", "unused-test-hash", 1)
        .await
        .unwrap();
    let now = crate::auth::http::now().unwrap();
    let session = identity.issue_session("owner", now).await.unwrap();
    let owner = identity
        .authenticate(&session.token, now)
        .await
        .unwrap()
        .unwrap();
    let state = HttpState::new(&store, root.clone(), "http://localhost:3000").unwrap();
    assert!(
        authority(state.clone(), HeaderMap::new(), owner.clone(), None)()
            .await
            .is_err()
    );
    let mut headers = HeaderMap::new();
    headers.insert(
        "authorization",
        format!("Bearer {}", session.token).parse().unwrap(),
    );
    let guard = authority(state, headers, owner, None);
    guard().await.unwrap();
    identity.revoke_session(&session.token).await.unwrap();
    assert!(
        guard().await.is_err(),
        "the same captured principal does not survive session revocation"
    );
    drop(guard);
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn git_device_guard_rechecks_exact_proof_revocation_and_current_principal() {
    let root = std::env::temp_dir().join(format!("kanto-git-device-{}", uuid::Uuid::new_v4()));
    private_root(&root);
    let store = kanto_runtime::storage::installed::DurableStore::connect("sqlite::memory:")
        .await
        .unwrap();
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
    let machines = store.machines();
    let endpoint = "a".repeat(64);
    let other_endpoint = "b".repeat(64);
    let own = "device_AAAAAAAAAAAAAAAAAAAA";
    let other = "device_BBBBBBBBBBBBBBBBBBBB";
    for (id, peer) in [(own, &endpoint), (other, &other_endpoint)] {
        let invitation = format!("invite_{id}");
        machines
            .create_pairing_invitation(
                &owner,
                &invitation,
                &kanto_runtime::machines::secret_hash(&[1; 32]),
                now + 60,
                now,
            )
            .await
            .unwrap();
        machines
            .pair_device(&invitation, &[1; 32], peer, id, "Phone", &[3; 32], now)
            .await
            .unwrap();
    }
    assert!(machines
        .authenticate_device_authority(&endpoint, own, &[4; 32], now)
        .await
        .is_err());
    assert!(machines
        .authenticate_device_authority(&other_endpoint, own, &[3; 32], now)
        .await
        .is_err());
    assert!(machines
        .authenticate_device_authority(&endpoint, other, &[3; 32], now)
        .await
        .is_err());
    assert!(machines
        .authenticate_device_authority(&endpoint, "missing", &[3; 32], now)
        .await
        .is_err());
    let state = HttpState::new(&store, root.clone(), "https://git.test").unwrap();
    // A principal without a live session does not become a device auth bypass.
    assert!(
        authority(state.clone(), HeaderMap::new(), owner.clone(), None)()
            .await
            .is_err()
    );
    let proof = machines
        .authenticate_device_authority(&endpoint, own, &[3; 32], now)
        .await
        .unwrap();
    let verified = VerifiedDevice::from_device(proof);
    let guard = authority(
        state.clone(),
        HeaderMap::new(),
        owner.clone(),
        Some(verified.clone()),
    );
    guard().await.unwrap();
    machines.revoke_device(&owner, other, now).await.unwrap();
    guard().await.unwrap(); // Revocation of a different device cannot change captured identity.
    let pool = store.database.sqlite_pool().unwrap();
    sqlx::query("insert into users(id,username,role,enabled,created_at,updated_at) values('other','other','admin',true,1,1)").execute(pool).await.unwrap();
    let other_session = store.identity().issue_session("other", now).await.unwrap();
    let other_principal = store
        .identity()
        .authenticate(&other_session.token, now)
        .await
        .unwrap()
        .unwrap();
    assert!(
        authority(
            state.clone(),
            HeaderMap::new(),
            other_principal,
            Some(verified)
        )()
        .await
        .is_err(),
        "device proof cannot change principals"
    );
    sqlx::query("update iroh_devices set auth_secret_hash=$1 where id=$2")
        .bind(kanto_runtime::machines::secret_hash(&[4; 32]))
        .bind(own)
        .execute(pool)
        .await
        .unwrap();
    assert!(
        guard().await.is_err(),
        "a changed device proof invalidates captured authority"
    );
    sqlx::query("update iroh_devices set auth_secret_hash=$1 where id=$2")
        .bind(kanto_runtime::machines::secret_hash(&[3; 32]))
        .bind(own)
        .execute(pool)
        .await
        .unwrap();
    guard().await.unwrap();
    sqlx::query("update users set role='member' where id='owner'")
        .execute(pool)
        .await
        .unwrap();
    assert!(guard().await.is_err());
    sqlx::query("update users set role='admin',enabled=false where id='owner'")
        .execute(pool)
        .await
        .unwrap();
    assert!(guard().await.is_err());
    sqlx::query("update users set enabled=true where id='owner'")
        .execute(pool)
        .await
        .unwrap();
    guard().await.unwrap();
    machines.revoke_device(&owner, own, now).await.unwrap();
    assert!(
        guard().await.is_err(),
        "the same captured device principal cannot survive revocation"
    );
    assert!(machines
        .authenticate_device_authority(&endpoint, own, &[3; 32], now)
        .await
        .is_err());
    drop(guard);
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(feature = "iroh")]
#[tokio::test]
async fn application_rpc_installs_only_actual_peer_bound_continuation_authority() {
    use crate::{
        application_rpc::ApplicationRpc, machines::MachineIngress, resources::RuntimeResources,
    };
    use dioxus::server::axum::{
        body::Body,
        http::{Request, StatusCode},
        routing::post,
        Router,
    };
    use kanto_iroh_transport::{
        application::{ApplicationRequest, ApplicationService},
        ControlRequest, SecretKey, PROTOCOL_VERSION,
    };
    use std::sync::{Arc, Mutex, OnceLock};
    use tower::ServiceExt;
    type Captured = Arc<Mutex<Option<ContinuationAuthority>>>;
    async fn capture(
        Extension(principal): Extension<Principal>,
        Extension(state): Extension<HttpState>,
        device: Option<Extension<VerifiedDevice>>,
        headers: HeaderMap,
        Extension(captured): Extension<Captured>,
    ) -> StatusCode {
        let proof = ContinuationAuthority::capture(state, headers, principal, device.map(|d| d.0));
        if proof.revalidate().await.is_err() {
            return StatusCode::FORBIDDEN;
        }
        *captured.lock().unwrap() = Some(proof);
        StatusCode::OK
    }
    let root = std::env::temp_dir().join(format!("kanto-rpc-git-{}", uuid::Uuid::new_v4()));
    private_root(&root);
    let store = kanto_runtime::storage::installed::DurableStore::connect("sqlite::memory:")
        .await
        .unwrap();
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
    let peer = SecretKey::from_bytes(&[5; 32]).public();
    let foreign = SecretKey::from_bytes(&[6; 32]).public();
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
    let resources = RuntimeResources::from_store(store.clone(), &root).unwrap();
    let state = HttpState::new(&store, root.clone(), "https://git.test").unwrap();
    let captured: Captured = Arc::new(Mutex::new(None));
    let services = Router::new()
        .route("/api/test/git-continuation", post(capture))
        .layer(Extension(captured.clone()));
    let app =
        crate::host::router_with(crate::host::headless_frontend(), resources, state, services);
    let forged = Request::builder()
        .method("POST")
        .uri("/api/test/git-continuation")
        .header("host", "git.test")
        .header("content-type", "application/json")
        .header("x-kanto-device-id", id)
        .header("x-kanto-principal", "owner")
        .body(Body::from(
            "{\"device_id\":\"device_AAAAAAAAAAAAAAAAAAAA\",\"principal\":\"owner\"}",
        ))
        .unwrap();
    assert_eq!(
        app.clone().oneshot(forged).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    assert!(captured.lock().unwrap().is_none());
    let rpc = ApplicationRpc::new(
        app,
        MachineIngress {
            service: store.machines().clone(),
            endpoint: Arc::new(OnceLock::new()),
        },
        "https://git.test",
    )
    .unwrap();
    let request = || ApplicationRequest {
        auth: ControlRequest {
            protocol_version: PROTOCOL_VERSION,
            device_id: id.into(),
            device_secret: [3; 32],
        },
        method: "POST".into(),
        path: "/api/test/git-continuation".into(),
        content_type: "application/json".into(),
        body: b"{}".to_vec(),
    };
    assert_eq!(rpc.handle(foreign, request()).await.head.status, 403);
    let mut bad = request();
    bad.auth.device_secret = [4; 32];
    assert_eq!(rpc.handle(peer, bad).await.head.status, 403);
    assert_eq!(rpc.handle(peer, request()).await.head.status, 200);
    let continuation = captured.lock().unwrap().clone().unwrap();
    continuation.revalidate().await.unwrap();
    store
        .machines()
        .revoke_device(&owner, id, now)
        .await
        .unwrap();
    assert!(continuation.revalidate().await.is_err());
    assert_eq!(rpc.handle(peer, request()).await.head.status, 403);
    drop(rpc);
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_folder_without_a_repository_is_a_bad_request() {
    let error = git_error(anyhow::Error::new(
        kanto_runtime::execution::git::workbench::NotARepository,
    ));
    match error {
        ServerFnError::ServerError { message, code, .. } => {
            assert_eq!(code, 400);
            assert_eq!(message, "This folder is not a Git repository.");
        }
        other => panic!("expected a server error, got {other:?}"),
    }
}

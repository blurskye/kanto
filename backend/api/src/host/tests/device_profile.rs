//! Real registered routes and Iroh ingress, with disposable pairing proofs.
use super::*;
use crate::{application_rpc::ApplicationRpc, machines::MachineIngress};
use kanto_iroh_transport::{
    application::{ApplicationRequest, ApplicationService},
    ControlRequest, SecretKey, PROTOCOL_VERSION,
};
use std::sync::{Arc, OnceLock};

#[tokio::test]
async fn malformed_pairing_ticket_keeps_its_actionable_validation_message() {
    let (_root, store, app) = app().await;
    let session = store
        .identity()
        .issue_session("owner", crate::auth::http::now().unwrap())
        .await
        .unwrap();
    let response = app
        .oneshot(request(
            "/api/iroh/ticket/inspect",
            "POST",
            Some(&session.token),
            r#"{"ticket":"not a ticket"}"#,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let bytes = to_bytes(response.into_body(), 8192).await.unwrap();
    let refusal = kanto_client::service::refusal_from_bytes(400, &bytes);
    assert!(
        refusal.to_string().contains("isn't a pairing ticket"),
        "{refusal}"
    );
}

#[tokio::test]
async fn only_verified_device_can_rename_itself_without_changing_pairing() {
    let (_root, store, app) = app().await;
    let now = crate::auth::http::now().unwrap();
    let session = store.identity().issue_session("owner", now).await.unwrap();
    let owner = store
        .identity()
        .authenticate(&session.token, now)
        .await
        .unwrap()
        .unwrap();
    let peer = SecretKey::from_bytes(&[5; 32]).public();
    let victim_peer = SecretKey::from_bytes(&[6; 32]).public();
    let own = "device_AAAAAAAAAAAAAAAAAAAA";
    let victim = "device_BBBBBBBBBBBBBBBBBBBB";
    for (id, endpoint, name) in [(own, peer, "Phone"), (victim, victim_peer, "Other phone")] {
        let invite = format!("invite_{id}");
        store
            .machines()
            .create_pairing_invitation(
                &owner,
                &invite,
                &kanto_runtime::machines::secret_hash(&[1; 32]),
                now + 60,
                now,
            )
            .await
            .unwrap();
        store
            .machines()
            .pair_device(
                &invite,
                &[1; 32],
                &endpoint.to_string(),
                id,
                name,
                &[3; 32],
                now,
            )
            .await
            .unwrap();
    }
    let ingress = MachineIngress {
        service: store.machines().clone(),
        endpoint: Arc::new(OnceLock::new()),
    };
    let app = app.layer(Extension(ingress.clone()));
    let body = format!(r#"{{"expected":"Phone","name":"My phone","device_id":"{victim}"}}"#);
    // Even an authenticated owner cannot manufacture a device proof using JSON/headers.
    let mut forged = request(
        "/api/machines/device/name/save",
        "POST",
        Some(&session.token),
        &body,
    );
    forged
        .headers_mut()
        .insert("x-kanto-device-id", own.parse().unwrap());
    let response = app.clone().oneshot(forged).await.unwrap();
    assert!(!response.status().is_success());
    assert_eq!(
        store.machines().device_name(&owner, own).await.unwrap(),
        "Phone"
    );
    let rpc = ApplicationRpc::new(app, ingress, "https://kanto.test").unwrap();
    let request = || ApplicationRequest {
        auth: ControlRequest {
            protocol_version: PROTOCOL_VERSION,
            device_id: own.into(),
            device_secret: [3; 32],
        },
        method: "POST".into(),
        path: "/api/machines/device/name/save".into(),
        content_type: "application/json".into(),
        body: body.clone().into_bytes(),
    };
    let before = store.machines().iroh_device(own).await.unwrap().unwrap();
    let response = rpc.handle(peer, request()).await;
    assert_eq!(response.head.status, 200);
    assert_eq!(
        store.machines().device_name(&owner, own).await.unwrap(),
        "My phone"
    );
    assert_eq!(
        store.machines().device_name(&owner, victim).await.unwrap(),
        "Other phone"
    );
    let after = store.machines().iroh_device(own).await.unwrap().unwrap();
    assert_eq!(before.auth_secret_hash, after.auth_secret_hash);
    assert_eq!(before.endpoint_id, after.endpoint_id);
    assert_ne!(
        rpc.handle(peer, request()).await.head.status,
        200,
        "stale expectation"
    );
    assert_eq!(
        rpc.handle(victim_peer, request()).await.head.status,
        403,
        "foreign endpoint"
    );
    store
        .machines()
        .revoke_device(&owner, own, now)
        .await
        .unwrap();
    assert_eq!(
        rpc.handle(peer, request()).await.head.status,
        403,
        "revoked proof"
    );
}

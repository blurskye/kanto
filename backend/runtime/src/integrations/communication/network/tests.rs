//! Disposable last-boundary probes: stopped, rebound or owner A-B-A connector authority must be
//! refused before any HTTP dial or socket frame.
use super::*;
struct Current(Arc<crate::resources::RuntimeLifecycle>);
impl HttpDispatchGuard for Current {
    fn authorize(&self) -> AdmissionFuture<'_, ()> {
        Box::pin(async {
            anyhow::ensure!(
                !self.0.is_stopping(),
                "Fixture lifecycle stopped; no dispatch."
            );
            Ok(())
        })
    }
}
pub(crate) async fn disposable_transport(
    client: reqwest::Client,
    lifecycle: Arc<crate::resources::RuntimeLifecycle>,
) -> ConnectorTransport {
    CapturedConnectorHttp(client, None)
        .capture("fixture", "fixture", Arc::new(Current(lifecycle)))
        .await
        .unwrap()
}
#[tokio::test]
async fn retained_settings_connector_stop_denies_last_http_and_socket_boundary() {
    let root = std::env::temp_dir().join(format!("kanto-connector-net-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    let store = crate::storage::installed::DurableStore::connect_at("sqlite::memory:", &root)
        .await
        .unwrap();
    store
        .identity()
        .create_initial_admin("owner", "owner", "unused fixture hash", 1)
        .await
        .unwrap();
    let custody =
        crate::credentials::CredentialCustody::open(&root, store.provider_operations.clone())
            .unwrap();
    let owner = SettingsConnectorHttp::new(NetworkSettings::new(store.database.clone(), custody));
    let now = super::super::now().unwrap();
    let session = store.identity().issue_session("owner", now).await.unwrap();
    let principal = store
        .identity()
        .authenticate(&session.token, now)
        .await
        .unwrap()
        .unwrap();
    owner
        .settings
        .save(
            &principal,
            kanto_contracts::network_settings::SaveNetworkSettingsRequest {
                expected_revision: 0,
                configuration: kanto_contracts::network_settings::NetworkConfiguration {
                    default_egress: kanto_contracts::network_settings::EgressBinding::Direct,
                    proxies: vec![],
                    overrides: vec![],
                },
            },
            now,
        )
        .await
        .unwrap();
    let lifecycle = crate::resources::RuntimeLifecycle::new_shared();
    let capture = owner
        .capture(
            "owner",
            "fixture-connection",
            Arc::new(Current(lifecycle.clone())),
        )
        .await
        .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let request = capture
        .post(format!("http://{}", listener.local_addr().unwrap()))
        .bearer_auth("fixture-secret");
    lifecycle.request_stop();
    let error = request.send().await.unwrap_err().to_string();
    assert!(!error.contains("fixture-secret"));
    assert!(capture.websocket_headers(Default::default()).await.is_err());
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(30), listener.accept())
            .await
            .is_err()
    );
    std::fs::remove_dir_all(root).unwrap();
}

async fn runtime_fixture() -> (ConnectorRuntime, db::ConnectionRecord, std::path::PathBuf) {
    let database = db::delegation::tests::fixture().await;
    let root = std::env::temp_dir().join(format!("kanto-transport-guard-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    let custody =
        crate::credentials::CredentialCustody::open(&root, Arc::new(tokio::sync::Mutex::new(())))
            .unwrap();
    let runtime = ConnectorRuntime::new(
        database,
        custody,
        crate::resources::RuntimeLifecycle::new_shared(),
        Arc::new(CapturedConnectorHttp(
            reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap(),
            None,
        )),
        Arc::new(super::super::UnavailableAdmission),
    );
    let mut tx = runtime.database.transaction().await.unwrap();
    let record = db::get(&mut tx, "owner", "connection")
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    (runtime, record, root)
}
#[tokio::test]
async fn actual_binding_guard_rejects_owner_aba_after_capture_without_dial_or_frame() {
    let (runtime, record, root) = runtime_fixture().await;
    let guard = CurrentConnector::capture(&runtime, &record, Some(1), None, None)
        .await
        .unwrap();
    let transport = runtime
        .http
        .capture("owner", "connection", guard.clone())
        .await
        .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let request = transport
        .post(format!("http://{}", listener.local_addr().unwrap()))
        .bearer_auth("protected-loopback-only");
    // Real epoch triggers, not an always-success callback or current role alone.
    for role in ["user", "admin"] {
        db::transport::fixture_role(&runtime.database, role).await;
    }
    assert!(guard.authorize().await.is_err());
    assert!(request.send().await.is_err());
    assert!(transport.socket_effect().await.is_err());
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(30), listener.accept())
            .await
            .is_err()
    );
    std::fs::remove_dir_all(root).unwrap();
}
#[tokio::test]
async fn actual_binding_guard_rejects_disconnect_rebind_and_retained_session_stop() {
    let (runtime, record, root) = runtime_fixture().await;
    let (stop, receiver) = tokio::sync::watch::channel(false);
    let guard = CurrentConnector::capture(&runtime, &record, Some(1), Some(receiver), None)
        .await
        .unwrap();
    let binding_guard = CurrentConnector::capture(&runtime, &record, Some(1), None, None)
        .await
        .unwrap();
    guard.authorize_after_transport().await.unwrap();
    stop.send_replace(true);
    assert!(guard.authorize_after_transport().await.is_err());
    assert!(guard.authorize().await.is_err());
    stop.send_replace(false);
    assert!(guard.authorize().await.is_err()); // Observed stop cannot revive.
                                               // Even a fresh guard for an old durable binding cannot cross rebind A-B-A.
    let mut tx = runtime.database.write_transaction().await.unwrap();
    db::switch(
        &mut tx,
        "owner",
        &kanto_contracts::connectors::SwitchConnector {
            bot_id: "bot".into(),
            expected_binding_revision: 1,
            expected_connection_id: Some("connection".into()),
            connection_id: None,
            expected_connection_revision: None,
        },
        1,
    )
    .await
    .unwrap();
    db::switch(
        &mut tx,
        "owner",
        &kanto_contracts::connectors::SwitchConnector {
            bot_id: "bot".into(),
            expected_binding_revision: 2,
            expected_connection_id: None,
            connection_id: Some("connection".into()),
            expected_connection_revision: Some(1),
        },
        1,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert!(binding_guard.authorize_after_transport().await.is_err());
    assert!(binding_guard.authorize().await.is_err());
    assert!(guard.authorize().await.is_err());
    std::fs::remove_dir_all(root).unwrap();
}

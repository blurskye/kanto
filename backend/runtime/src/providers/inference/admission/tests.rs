//! Actual authenticated disposable admission; owned loopback metadata only.
use super::*;
use kanto_contracts::providers::{
    accounts::ConnectProviderAccountRequest,
    wire::{ChatMessage, ChatRole},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
struct Fixture {
    resources: RuntimeResources,
    caller: AuthenticatedCaller,
    token: String,
    root: std::path::PathBuf,
}
impl Fixture {
    async fn new() -> Self {
        let root =
            std::env::temp_dir().join(format!("kanto-single-provider-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let store = crate::storage::installed::DurableStore::connect_at("sqlite::memory:", &root)
            .await
            .unwrap();
        store
            .identity()
            .create_initial_admin("owner", "owner", "fixture", 1)
            .await
            .unwrap();
        let resources = RuntimeResources::from_store(store.clone(), &root).unwrap();
        let now = crate::storage::unix_timestamp().unwrap() as i64;
        let session = store.identity().issue_session("owner", now).await.unwrap();
        let token = session.token.clone();
        let caller = AuthenticatedCaller::from_session(resources.clone(), session.token)
            .await
            .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let peer = tokio::spawn(async move {
            let (mut socket, _) =
                tokio::time::timeout(std::time::Duration::from_secs(5), listener.accept())
                    .await
                    .unwrap()
                    .unwrap();
            let mut bytes = [0; 8192];
            let n = socket.read(&mut bytes).await.unwrap();
            assert!(std::str::from_utf8(&bytes[..n])
                .unwrap()
                .starts_with("GET /models HTTP/1.1"));
            let body = r#"{"data":[{"id":"fixture","limit":{"context":1000,"input":1000,"output":100},"modalities":{"input":["text"],"output":["text"]},"reasoning":false}]}"#;
            socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
        });
        crate::providers::accounts::service::connect_account(&store.database,&resources.credentials,"owner",&ConnectProviderAccountRequest { region: String::new(),
        method: String::new(),
            operation_id:"fixture-connect".into(),expected_revision:None,
            id:"account".into(),provider_id:"custom".into(),label:"Owned fixture".into(),
            credential:serde_json::json!({"api_key":"fixture-only","models_url":format!("{address}/models"),"inference_url":format!("{address}/chat/completions"),"protocol":"openai_compatible"}).to_string(),
        },&caller).await.unwrap();
        peer.await.unwrap();
        Self {
            resources,
            caller,
            token,
            root,
        }
    }
    fn request(&self) -> ChatRequest {
        ChatRequest {
            model_settings: Default::default(),
            cache_key: None,
            realtime_call: None,
            realtime_text_only: false,
            provider_id: "custom".into(),
            model_id: "fixture".into(),
            account_id: Some("account".into()),
            api_key: String::new(),
            messages: vec![ChatMessage::text(ChatRole::User, "Ω\r\n你好🙂\n\n")],
            thinking_variant: None,
            speed_variant: None,
            tools: vec![],
            tool_choice: Default::default(),
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn genuine_intent_duplicate_unknown_and_current_cancel_are_not_replayed() {
    let fixture = Fixture::new().await;
    let request = fixture.request();
    let (accepted, _slot) = accept(&fixture.resources, &fixture.caller, "one", 120, &request)
        .await
        .unwrap();
    assert!(
        accept(&fixture.resources, &fixture.caller, "one", 120, &request)
            .await
            .is_err()
    );
    let mut changed = request.clone();
    changed.messages[0].content.push('!');
    assert!(
        accept(&fixture.resources, &fixture.caller, "one", 120, &changed)
            .await
            .is_err()
    );
    accepted.authorize().await.unwrap();
    accepted
        .record(&ChatStreamEvent::ThinkingDelta {
            text: "Ω\r\n你好🙂\n\n".into(),
        })
        .await
        .unwrap();
    accepted.settle(false).await.unwrap();
    assert!(accepted.authorize().await.is_err());
    // The unknown outcome keeps its usage and no-replay record but no longer holds the
    // account slot, so a different operation is admitted.
    let (other, _other_slot) = accept(
        &fixture.resources,
        &fixture.caller,
        "different-operation",
        120,
        &request,
    )
    .await
    .unwrap();
    other.settle(false).await.unwrap();
    accepted.cancel().await.unwrap();
    assert!(accepted.authorize().await.is_err());
}
#[tokio::test]
async fn original_login_and_same_id_runtime_aba_cannot_revive_capture() {
    let fixture = Fixture::new().await;
    let request = fixture.request();
    let (accepted, _slot) = accept(
        &fixture.resources,
        &fixture.caller,
        "captured",
        120,
        &request,
    )
    .await
    .unwrap();
    fixture
        .resources
        .store
        .identity()
        .revoke_session(&fixture.token)
        .await
        .unwrap();
    let now = crate::storage::unix_timestamp().unwrap() as i64;
    let next = fixture
        .resources
        .store
        .identity()
        .issue_session("owner", now)
        .await
        .unwrap();
    let fresh = AuthenticatedCaller::from_session(fixture.resources.clone(), next.token)
        .await
        .unwrap();
    fresh.verify().await.unwrap();
    assert!(accepted.authorize().await.is_err());
    let other = RuntimeResources::from_store_and_credential_store(
        fixture.resources.store.clone(),
        fixture.resources.credential_store.clone(),
        &fixture.root,
    )
    .unwrap();
    assert!(accept(&other, &fresh, "different-runtime", 120, &request)
        .await
        .is_err());
    accepted.settle(false).await.unwrap();
    assert!(
        accept(&fixture.resources, &fresh, "captured", 120, &request)
            .await
            .is_err(),
        "new login never replays old intent"
    );
}
#[tokio::test]
async fn inline_secrets_private_replay_and_unbounded_intent_are_refused_before_admission() {
    let fixture = Fixture::new().await;
    let mut request = fixture.request();
    assert!(accept(
        &fixture.resources,
        &fixture.caller,
        "no-deadline",
        0,
        &request
    )
    .await
    .is_err());
    request.api_key = "private-fixture".into();
    assert!(
        accept(&fixture.resources, &fixture.caller, "inline", 120, &request)
            .await
            .is_err()
    );
    request.api_key.clear();
    request.cache_key = Some("caller-opaque-scope".into());
    assert!(
        accept(&fixture.resources, &fixture.caller, "opaque", 120, &request)
            .await
            .is_err()
    );
    fixture.resources.handles.lifecycle.request_stop();
    request.cache_key = None;
    assert!(accept(
        &fixture.resources,
        &fixture.caller,
        "stopped",
        120,
        &request
    )
    .await
    .is_err());
}

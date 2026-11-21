//! Original production stream -> real upgrade GET404 -> original guarded POST.
//! Disposable canonical catalog/protected custody fixtures, not live support.
use super::*;
use crate::{
    configuration::network::{HttpDispatchEffect, HttpDispatchGuard},
    providers::inference::{admission, attempt::AttemptCancelled, client},
    storage::db::queries::providers::inference::tests as evidence,
};
use kanto_contracts::providers::wire::{ChatMessage, ChatRequest, ChatRole};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const TEXT: &str = "Ω\r\n你好🙂\n\n";
pub(super) async fn setup(endpoint: &str) -> (SessionFixture, ChatRequest) {
    let fixture = SessionFixture::open(endpoint).await;
    // Genuine scoped/custodied catalog fixture for the registered OpenAI
    // adapter. No adapter flag or fabricated authenticate/success callback.
    let database = &fixture.resources.store.database;
    let (_, observation) = crate::providers::accounts::observation::account_observation(
        database,
        "owner",
        "custom",
        "session-account",
    )
    .await
    .unwrap();
    let account = crate::providers::accounts::ProviderAccount {
        region: String::new(),
        method: String::new(),
        id: "openai-session".into(),
        provider_id: "openai".into(),
        label: "Disposable Responses transport".into(),
        enabled: true,
        credential_present: true,
    };
    crate::credentials::service::upsert_account(
        database,
        &fixture.resources.credentials,
        &account,
        Some("fixture-only"),
        crate::storage::unix_timestamp().unwrap() as i64,
    )
    .await
    .unwrap();
    crate::storage::db::queries::providers::claim_account_scope(database, "owner", &account.id)
        .await
        .unwrap();
    crate::storage::db::queries::providers::publish_account_observation(
        database,
        "owner",
        &account.id,
        &serde_json::to_string(&observation).unwrap(),
        0,
        true,
    )
    .await
    .unwrap();
    let request = ChatRequest {
        provider_id: "openai".into(),
        account_id: Some(account.id),
        model_id: "fixture".into(),
        model_settings: Default::default(),
        api_key: String::new(),
        cache_key: None,
        realtime_call: None,
        realtime_text_only: false,
        messages: vec![ChatMessage::text(ChatRole::User, TEXT)],
        thinking_variant: None,
        speed_variant: None,
        tools: vec![],
        tool_choice: Default::default(),
    };
    (fixture, request)
}
async fn http_request(socket: &mut tokio::net::TcpStream) -> (String, Vec<u8>) {
    let mut bytes = Vec::new();
    let mut chunk = [0; 2048];
    let boundary = loop {
        let n = socket.read(&mut chunk).await.unwrap();
        assert!(n > 0);
        bytes.extend_from_slice(&chunk[..n]);
        assert!(bytes.len() < 1024 * 1024);
        if let Some(index) = bytes.windows(4).position(|p| p == b"\r\n\r\n") {
            break index + 4;
        }
    };
    let head = std::str::from_utf8(&bytes[..boundary]).unwrap().to_owned();
    let length = head
        .lines()
        .find_map(|line| {
            line.split_once(':')
                .filter(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                .map(|(_, value)| value.trim().parse::<usize>().unwrap())
        })
        .unwrap_or(0);
    while bytes.len() < boundary + length {
        let n = socket.read(&mut chunk).await.unwrap();
        assert!(n > 0);
        bytes.extend_from_slice(&chunk[..n]);
        assert!(bytes.len() < 1024 * 1024);
    }
    (
        head.lines().next().unwrap().to_owned(),
        bytes[boundary..boundary + length].to_vec(),
    )
}
async fn refuse_upgrade(listener: &tokio::net::TcpListener) {
    let (mut socket, _) = listener.accept().await.unwrap();
    let (line, body) = http_request(&mut socket).await;
    assert_eq!(line, "GET /responses HTTP/1.1");
    assert!(body.is_empty());
    socket
        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
}
async fn run(
    fixture: &SessionFixture,
    request: ChatRequest,
    accepted: admission::AcceptedOperation,
    pool: Arc<Pool>,
    control: Arc<client::OperationControl>,
) -> anyhow::Result<Vec<ChatStreamEvent>> {
    let (tx, mut rx) = tokio::sync::mpsc::channel(client::STREAM_QUEUE);
    let mut transport_request = request;
    // Backend-created cache scope only, no caller-provided opaque continuation.
    transport_request.cache_key = Some("owned-loopback-conversation".into());
    // The transport waits whenever the bounded queue is full, so the reader
    // runs while it produces; draining only after it returned would stall it
    // at the first event past the queue.
    let (streamed, events) = tokio::join!(
        client::stream_chat_inner(
            &fixture.resources.store.database,
            &fixture.resources.credentials,
            &pool,
            &fixture.resources.store.provider_operations,
            transport_request,
            "owner",
            Some(accepted.catalog_revision()),
            &control,
            tx,
            Arc::new(accepted.clone()),
        ),
        async move {
            let mut events = vec![];
            while let Some(event) = rx.recv().await {
                if !matches!(event, ChatStreamEvent::NativeReplay { .. }) {
                    accepted.record(&event).await?;
                }
                events.push(event);
            }
            anyhow::Ok(events)
        }
    );
    streamed?;
    events
}
#[tokio::test]
async fn get404_then_one_original_post_keeps_one_accepted_identity_and_debit() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/responses", listener.local_addr().unwrap());
    let peer = tokio::spawn(async move {
        refuse_upgrade(&listener).await;
        let (mut socket, _) = listener.accept().await.unwrap();
        let (line, bytes) = http_request(&mut socket).await;
        assert_eq!(line, "POST /responses HTTP/1.1");
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert!(body.get("previous_response_id").is_none());
        assert!(body.to_string().contains("你好🙂"));
        let output = json!({"type":"message","id":"msg_loopback","role":"assistant","status":"completed",
            "content":[{"type":"output_text","text":TEXT}]});
        let body = [json!({"type":"response.output_text.delta","delta":TEXT}),
            json!({"type":"response.output_item.done","output_index":0,"item":output}),
            json!({"type":"response.completed","response":{"id":"resp_loopback","output":[output]}})]
            .into_iter().map(|event| format!("data: {event}\n\n")).collect::<String>();
        socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(200), listener.accept())
                .await
                .is_err(),
            "never a second POST"
        );
    });
    let (fixture, request) = setup(&endpoint).await;
    let (accepted, _slot) = admission::accept(
        &fixture.resources,
        &fixture.caller,
        "one-post",
        120,
        &request,
    )
    .await
    .unwrap();
    let events = run(
        &fixture,
        request.clone(),
        accepted.clone(),
        Arc::new(Pool::default()),
        client::OperationControl::new(),
    )
    .await
    .unwrap();
    let text = events
        .iter()
        .filter_map(|event| match event {
            ChatStreamEvent::Delta { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<String>();
    assert_eq!(text.as_bytes(), TEXT.as_bytes());
    assert!(events.iter().any(|event| matches!(
        event,
        ChatStreamEvent::Finish {
            reason: FinishReason::Stop
        }
    )));
    assert!(events
        .iter()
        .any(|event| matches!(event, ChatStreamEvent::Done)));
    accepted.settle(true).await.unwrap();
    let row = evidence::evidence(&fixture.resources.store.database, accepted.operation_id()).await;
    assert_eq!(
        (
            row.operations,
            row.attempts,
            row.active,
            row.tokens,
            row.state.as_str()
        ),
        (1, 1, 0, 101000, "completed")
    );
    assert!(row.events > 0);
    assert!(admission::accept(
        &fixture.resources,
        &fixture.caller,
        "one-post",
        120,
        &request
    )
    .await
    .is_err());
    peer.await.unwrap();
}
#[tokio::test]
async fn a_response_longer_than_the_reader_queue_is_read_while_it_streams() {
    const EVENTS: usize = client::STREAM_QUEUE + 4;
    let text = (0..EVENTS).map(|n| format!("{n};")).collect::<String>();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/responses", listener.local_addr().unwrap());
    let output = json!({"type":"message","role":"assistant","status":"completed",
        "content":[{"type":"output_text","text":text}]});
    let body = (0..EVENTS)
        .map(|n| json!({"type":"response.output_text.delta","delta":format!("{n};")}))
        .chain([
            json!({"type":"response.completed","response":{"id":"resp_long","output":[output]}}),
        ])
        .map(|event| format!("data: {event}\n\n"))
        .collect::<String>();
    let peer = tokio::spawn(async move {
        refuse_upgrade(&listener).await;
        let (mut socket, _) = listener.accept().await.unwrap();
        let (line, _) = http_request(&mut socket).await;
        assert_eq!(line, "POST /responses HTTP/1.1");
        socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
    });
    let (fixture, request) = setup(&endpoint).await;
    let (accepted, _slot) = admission::accept(
        &fixture.resources,
        &fixture.caller,
        "long-response",
        120,
        &request,
    )
    .await
    .unwrap();
    let events = tokio::time::timeout(
        Duration::from_secs(30),
        run(
            &fixture,
            request,
            accepted.clone(),
            Arc::new(Pool::default()),
            client::OperationControl::new(),
        ),
    )
    .await
    .expect("a response longer than the queue must not wait on its own reader")
    .unwrap();
    let streamed = events
        .iter()
        .filter_map(|event| match event {
            ChatStreamEvent::Delta { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<String>();
    assert_eq!(streamed, text, "every event arrives once, in order");
    assert!(events
        .iter()
        .any(|event| matches!(event, ChatStreamEvent::Done)));
    accepted.settle(true).await.unwrap();
    peer.await.unwrap();
}
#[tokio::test]
async fn cancelling_with_a_full_reader_queue_still_delivers_the_event_already_received() {
    const SENT: usize = 8;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/responses", listener.local_addr().unwrap());
    let (sent, all_sent) = tokio::sync::oneshot::channel();
    let peer = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
        assert_eq!(receive(&mut socket).await["type"], "response.create");
        for n in 0..SENT {
            if n == 2 {
                // The client answers it when it reads on past it, that is, when
                // the third event is the next thing it takes off the socket.
                socket
                    .send(Message::Ping(Default::default()))
                    .await
                    .unwrap();
            }
            let delta = json!({"type":"response.output_text.delta","delta":format!("d{n};")});
            socket
                .send(Message::Text(delta.to_string().into()))
                .await
                .unwrap();
        }
        let mut sent = Some(sent);
        // The cancelled attempt drops its socket.
        let _ = tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(Ok(frame)) = socket.next().await {
                if matches!(frame, Message::Pong(_)) {
                    if let Some(sent) = sent.take() {
                        let _ = sent.send(());
                    }
                }
            }
        })
        .await
        .unwrap();
    });
    let (fixture, request) = setup(&endpoint).await;
    let (accepted, _slot) = admission::accept(
        &fixture.resources,
        &fixture.caller,
        "cancelled-full-queue",
        120,
        &request,
    )
    .await
    .unwrap();
    let mut transport_request = request;
    transport_request.cache_key = Some("owned-loopback-conversation".into());
    let (tx, mut rx) = tokio::sync::mpsc::channel(2);
    let probe = tx.clone();
    let control = client::OperationControl::new();
    let pool = Pool::default();
    let streaming = client::stream_chat_inner(
        &fixture.resources.store.database,
        &fixture.resources.credentials,
        &pool,
        &fixture.resources.store.provider_operations,
        transport_request,
        "owner",
        Some(accepted.catalog_revision()),
        &control,
        tx,
        Arc::new(accepted.clone()),
    );
    let reader = async {
        // The queue fills with two events; the transport then reads the third
        // and waits for room to forward it. Nothing reads the queue until the
        // attempt is cancelled.
        let _ = tokio::time::timeout(Duration::from_secs(5), all_sent).await;
        while probe.capacity() > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        drop(probe);
        control.cancel();
        let mut text = String::new();
        while let Some(event) = rx.recv().await {
            if let ChatStreamEvent::Delta { text: delta } = event {
                text.push_str(&delta);
            }
        }
        text
    };
    let (outcome, text) = tokio::join!(streaming, reader);
    assert!(outcome
        .unwrap_err()
        .downcast_ref::<AttemptCancelled>()
        .is_some());
    assert_eq!(
        text, "d0;d1;d2;",
        "the two queued events and the one the transport already held, and nothing it had not read"
    );
    accepted.settle(false).await.unwrap();
    peer.await.unwrap();
}
#[tokio::test]
async fn explicit_saved_output_bound_reaches_original_body_without_catalog_or_default_changes() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/responses", listener.local_addr().unwrap());
    let peer = tokio::spawn(async move {
        refuse_upgrade(&listener).await;
        let (mut socket, _) = listener.accept().await.unwrap();
        let (line, bytes) = http_request(&mut socket).await;
        assert_eq!(line, "POST /responses HTTP/1.1");
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["max_output_tokens"], 37);
        let output = json!({"type":"message","role":"assistant","status":"completed",
            "content":[{"type":"output_text","text":TEXT}]});
        let body = format!(
            "data: {}\n\ndata: {}\n\n",
            json!({"type":"response.output_text.delta","delta":TEXT}),
            json!({"type":"response.completed","response":{"id":"resp_bound","output":[output]}})
        );
        socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
    });
    let (fixture, mut request) = setup(&endpoint).await;
    request.model_settings.max_output_tokens = Some(37);
    let (accepted, _slot) = admission::accept(
        &fixture.resources,
        &fixture.caller,
        "saved-bound",
        120,
        &request,
    )
    .await
    .unwrap();
    let events = run(
        &fixture,
        request,
        accepted.clone(),
        Arc::new(Pool::default()),
        client::OperationControl::new(),
    )
    .await
    .unwrap();
    assert!(events.iter().any(|event| matches!(
        event,
        ChatStreamEvent::Finish {
            reason: FinishReason::Stop
        }
    )));
    assert!(events
        .iter()
        .any(|event| matches!(event, ChatStreamEvent::Done)));
    accepted.settle(true).await.unwrap();
    let row = evidence::evidence(&fixture.resources.store.database, accepted.operation_id()).await;
    assert_eq!(
        (row.operations, row.attempts, row.tokens, row.state.as_str()),
        (1, 1, 100037, "completed")
    );
    let (_, catalog) = crate::providers::accounts::observation::account_observation(
        &fixture.resources.store.database,
        "owner",
        "openai",
        "openai-session",
    )
    .await
    .unwrap();
    assert_eq!(
        catalog.models[0].capabilities.context_window.value(),
        Some(&100000)
    );
    assert_eq!(
        catalog.models[0].capabilities.max_output_tokens.value(),
        Some(&1000)
    );
    peer.await.unwrap();
}
#[tokio::test]
async fn unknown_context_and_output_limits_route_and_send_explicit_wire_cap() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/responses", listener.local_addr().unwrap());
    let peer = tokio::spawn(async move {
        refuse_upgrade(&listener).await;
        let (mut socket, _) = listener.accept().await.unwrap();
        let (line, bytes) = http_request(&mut socket).await;
        assert_eq!(line, "POST /responses HTTP/1.1");
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["max_output_tokens"], 37);
        let output = json!({"type":"message","role":"assistant","status":"completed",
            "content":[{"type":"output_text","text":TEXT}]});
        let body = format!(
            "data: {}\n\ndata: {}\n\n",
            json!({"type":"response.output_text.delta","delta":TEXT}),
            json!({"type":"response.completed","response":{"id":"resp_unknown","output":[output]}})
        );
        socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
    });
    let (fixture, mut request) = setup(&endpoint).await;
    let database = &fixture.resources.store.database;
    let (_, mut observation) = crate::providers::accounts::observation::account_observation(
        database,
        "owner",
        "openai",
        "openai-session",
    )
    .await
    .unwrap();
    observation.models[0].capabilities = Default::default();
    crate::providers::accounts::scoped::publish_account_observation(
        database,
        "owner",
        "openai",
        "openai-session",
        &observation,
    )
    .await
    .unwrap();
    request.model_settings.max_output_tokens = Some(37);
    let (accepted, _slot) = admission::accept(
        &fixture.resources,
        &fixture.caller,
        "unknown-limits",
        120,
        &request,
    )
    .await
    .unwrap();
    let events = run(
        &fixture,
        request,
        accepted.clone(),
        Arc::new(Pool::default()),
        client::OperationControl::new(),
    )
    .await
    .unwrap();
    assert!(events
        .iter()
        .any(|event| matches!(event, ChatStreamEvent::Done)));
    accepted.settle(true).await.unwrap();
    peer.await.unwrap();
}

#[derive(Clone, Copy)]
enum Revoke {
    Session,
    AccountAba,
    CapacityAba,
    Cancel,
    RuntimeStop,
    Egress,
}
#[tokio::test]
async fn every_original_guard_is_current_after_probe_and_before_http_fallback() {
    for revoke in [
        Revoke::Session,
        Revoke::AccountAba,
        Revoke::CapacityAba,
        Revoke::Cancel,
        Revoke::RuntimeStop,
        Revoke::Egress,
    ] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/responses", listener.local_addr().unwrap());
        let (finish, finished) = tokio::sync::oneshot::channel();
        let (probe_received, probe_reached) = tokio::sync::oneshot::channel();
        let (refuse, refusal) = tokio::sync::oneshot::channel();
        let peer = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let (line, body) = http_request(&mut socket).await;
            assert_eq!(line, "GET /responses HTTP/1.1");
            assert!(body.is_empty());
            probe_received.send(()).unwrap();
            refusal.await.unwrap();
            socket
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await
                .unwrap();
            tokio::select! { _ = finished => {}, _ = listener.accept() => panic!("revoked fallback sent another request") }
        });
        let (fixture, request) = setup(&endpoint).await;
        let (accepted, _slot) = admission::accept(
            &fixture.resources,
            &fixture.caller,
            "revoked-fallback",
            120,
            &request,
        )
        .await
        .unwrap();
        let pool = Arc::new(Pool::default());
        let control = client::OperationControl::new();
        let running = run(&fixture, request, accepted.clone(), pool, control.clone());
        tokio::pin!(running);
        tokio::select! { reached = probe_reached => reached.unwrap(), _ = &mut running => panic!("must reach the real upgrade GET before revocation") }
        let before =
            evidence::evidence(&fixture.resources.store.database, accepted.operation_id()).await;
        assert_eq!(
            (
                before.operations,
                before.attempts,
                before.active,
                before.state.as_str()
            ),
            (1, 1, 1, "accepted")
        );
        let db = &fixture.resources.store.database;
        match revoke {
            Revoke::Session => {
                fixture
                    .resources
                    .store
                    .identity()
                    .revoke_session(&fixture.token)
                    .await
                    .unwrap();
            }
            Revoke::AccountAba => {
                evidence::account_enabled(db, "openai-session", false).await;
                evidence::account_enabled(db, "openai-session", true).await;
            }
            Revoke::CapacityAba => {
                evidence::capacity_revision(db, "openai-session", true).await;
                evidence::capacity_revision(db, "openai-session", false).await;
            }
            Revoke::Cancel => {
                accepted.cancel().await.unwrap();
                control.cancel();
            }
            Revoke::RuntimeStop => fixture.resources.handles.lifecycle.request_stop(),
            Revoke::Egress => {
                let owner = crate::configuration::network::NetworkSettings::new(
                    db.clone(),
                    fixture.resources.credentials.clone(),
                );
                owner
                    .save(
                        fixture.caller.principal(),
                        kanto_contracts::network_settings::SaveNetworkSettingsRequest {
                            expected_revision: 1,
                            configuration:
                                kanto_contracts::network_settings::NetworkConfiguration::default(),
                        },
                        crate::storage::unix_timestamp().unwrap() as i64,
                    )
                    .await
                    .unwrap();
            }
        }
        refuse.send(()).unwrap();
        assert!(running.await.is_err());
        accepted.settle(false).await.unwrap();
        let after = evidence::evidence(db, accepted.operation_id()).await;
        assert_eq!(
            (
                after.operations,
                after.attempts,
                after.active,
                after.tokens,
                after.state.as_str()
            ),
            (1, 1, 0, 0, "not_sent")
        );
        finish.send(()).unwrap();
        peer.await.unwrap();
    }
}
#[tokio::test]
async fn actual_create_frame_close_is_unknown_without_http_replay() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/responses", listener.local_addr().unwrap());
    let peer = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
        assert_eq!(receive(&mut socket).await["type"], "response.create");
        socket.close(None).await.unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(200), listener.accept())
                .await
                .is_err()
        );
    });
    let (fixture, request) = setup(&endpoint).await;
    let (accepted, _slot) = admission::accept(
        &fixture.resources,
        &fixture.caller,
        "ambiguous-create",
        120,
        &request,
    )
    .await
    .unwrap();
    let error = run(
        &fixture,
        request.clone(),
        accepted.clone(),
        Arc::new(Pool::default()),
        client::OperationControl::new(),
    )
    .await
    .unwrap_err();
    assert!(error.downcast_ref::<SessionFailure>().is_some());
    accepted.settle(false).await.unwrap();
    accepted.settle(true).await.unwrap();
    let row = evidence::evidence(&fixture.resources.store.database, accepted.operation_id()).await;
    assert_eq!(
        (
            row.operations,
            row.attempts,
            row.active,
            row.tokens,
            row.state.as_str()
        ),
        (1, 1, 0, 101000, "unknown")
    );
    assert!(accepted
        .authorize_effect(HttpDispatchEffect::TransportProbe)
        .await
        .is_err());
    // The unknown create no longer holds the account slot, so a new operation is
    // admitted. The original stays unsent: the probe above is still refused.
    let (retry, _retry_slot) = admission::accept(
        &fixture.resources,
        &fixture.caller,
        "new-paid-retry",
        120,
        &request,
    )
    .await
    .unwrap();
    retry.settle(false).await.unwrap();
    peer.await.unwrap();
}

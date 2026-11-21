//! Runtime permission/provenance and concrete wire fixtures. All custody roots and HTTP
//! peers are disposable and local to a test.
use super::*;
use adapters::{discord, slack, telegram, Metadata, SendOutcome};
use inbound::VerifiedMessage;
use serde_json::json;

fn telegram_metadata() -> Metadata {
    Metadata {
        identity: "1234".into(),
        user_id: "1234".into(),
        app_id: None,
        username: Some("fixture_bot".into()),
        scopes: vec![],
        explanation: String::new(),
    }
}
fn discord_metadata() -> Metadata {
    Metadata {
        identity: "999".into(),
        user_id: "999".into(),
        app_id: None,
        username: None,
        scopes: vec![],
        explanation: String::new(),
    }
}
fn slack_metadata() -> Metadata {
    Metadata {
        identity: "T1:U_BOT".into(),
        user_id: "U_BOT".into(),
        app_id: Some("A1".into()),
        username: None,
        scopes: vec!["app_mentions:read".into(), "channels:history".into()],
        explanation: String::new(),
    }
}
fn destination() -> ExternalDestination {
    ExternalDestination {
        source_id: "-100".into(),
        conversation_id: "-100".into(),
        thread_id: None,
        direct: false,
    }
}
fn message(event: &str, sender: &str) -> VerifiedMessage {
    VerifiedMessage {
        event_id: event.into(),
        sender_id: sender.into(),
        destination: destination(),
        text: "你好\r\n👩‍💻\n".into(),
        mentioned: true,
    }
}
struct Fixture {
    root: std::path::PathBuf,
    runtime: ConnectorRuntime,
    principal: Principal,
    view: ConnectorView,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

async fn record(f: &Fixture) -> db::ConnectionRecord {
    let mut tx = f.runtime.database.transaction().await.unwrap();
    let c = db::get(&mut tx, "owner", &f.view.definition.id)
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    c
}

#[test]
fn telegram_wire_preserves_unicode_utf16_mentions_and_rejects_bots_edits() {
    let update = json!({"update_id":5,"message":{"from":{"id":42,"is_bot":false},"chat":{"id":-100,"type":"group"},"text":"👩‍💻 @fixture_bot\r\n保持\n","entities":[{"type":"mention","offset":6,"length":12}]}});
    let parsed = telegram::parse(&update, &telegram_metadata()).unwrap();
    assert!(parsed.mentioned);
    assert_eq!(parsed.text, "👩‍💻 @fixture_bot\r\n保持\n");
    assert!(telegram::parse(
        &json!({"update_id":6,"edited_message":update["message"]}),
        &telegram_metadata()
    )
    .is_none());
    let mut bot = update;
    bot["message"]["from"]["is_bot"] = json!(true);
    assert!(telegram::parse(&bot, &telegram_metadata()).is_none());
}
#[test]
fn discord_gateway_message_fixture_rejects_webhooks_and_keeps_exact_thread_binding() {
    let value = json!({"id":"12","channel_id":"200","guild_id":"100","author":{"id":"42","bot":false},"content":"<@999> 保持\r\n","mentions":[{"id":"999"}]});
    let parsed = discord::parse(&value, &discord_metadata(), Some("150")).unwrap();
    assert!(parsed.mentioned);
    assert_eq!(parsed.destination.thread_id.as_deref(), Some("200"));
    assert_eq!(parsed.destination.conversation_id, "150");
    let mut webhook = value;
    webhook["webhook_id"] = json!("w");
    assert!(discord::parse(&webhook, &discord_metadata(), None).is_none());
}
#[test]
fn discord_role_overwrite_member_deny_beats_role_allow_without_kanto_expansion() {
    let roles = vec![
        json!({"id":"guild","permissions":"3072"}),
        json!({"id":"role","permissions":"0"}),
    ];
    let member = json!({"roles":["role"]});
    let channel = json!({"permission_overwrites":[{"id":"guild","type":0,"deny":"2048","allow":"0"},{"id":"role","type":0,"deny":"0","allow":"2048"},{"id":"bot","type":1,"deny":"2048","allow":"0"}]});
    let permission = discord::permissions("guild", "bot", &roles, &member, &channel);
    assert_eq!(permission & 2048, 0);
    assert_eq!(permission & 1024, 1024);
}
#[test]
fn slack_socket_event_fixture_dedupes_message_mention_and_rejects_foreign_app_workspace() {
    let mut value = json!({"type":"events_api","envelope_id":"env-1","payload":{"team_id":"T1","api_app_id":"A1","event_id":"Ev1","event":{"type":"app_mention","user":"U42","channel":"C1","ts":"123.0001","text":"<@U_BOT> 保持\r\n"}}});
    let mention = slack::parse(&value, &slack_metadata()).unwrap();
    value["payload"]["event"]["type"] = json!("message");
    value["payload"]["event"]["channel_type"] = json!("channel");
    value["payload"]["event_id"] = json!("Ev2");
    let message = slack::parse(&value, &slack_metadata()).unwrap();
    assert_eq!(message.event_id, mention.event_id);
    value["payload"]["api_app_id"] = json!("A_foreign");
    assert!(slack::parse(&value, &slack_metadata()).is_none());
    value["payload"]["api_app_id"] = json!("A1");
    value["payload"]["team_id"] = json!("T_foreign");
    assert!(slack::parse(&value, &slack_metadata()).is_none());
}
#[tokio::test]
async fn wire_rate_limit_is_retryable_and_a_later_success_is_confirmed() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let peer = std::thread::spawn(move || {
        for response in [
            "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 1\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
            "HTTP/1.1 200 OK\r\nContent-Length: 37\r\nConnection: close\r\n\r\n{\"ok\":true,\"result\":{\"message_id\":7}}",
        ] {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 8192];
            let _ = stream.read(&mut request).unwrap();
            stream.write_all(response.as_bytes()).unwrap();
        }
    });
    let http = network::tests::disposable_transport(
        reqwest::Client::builder().no_proxy().build().unwrap(),
        crate::resources::RuntimeLifecycle::new_shared(),
    )
    .await;
    let send = || {
        adapters::send_request(
            http.post(format!("http://{address}/fixture"))
                .body("same-message"),
            ConnectorService::Telegram,
        )
    };
    assert!(matches!(send().await, SendOutcome::RateLimited(1)));
    assert!(matches!(send().await, SendOutcome::Sent(id) if id == "7"));
    peer.join().unwrap();
}

#[tokio::test]
async fn wire_lost_ack_or_invalid_success_is_unknown_not_a_retry() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let peer = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0; 8192];
        let _ = stream.read(&mut request);
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\nConnection: close\r\n\r\n{")
            .unwrap();
    });
    let lifecycle = crate::resources::RuntimeLifecycle::new_shared();
    let http = network::tests::disposable_transport(
        reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap(),
        lifecycle,
    )
    .await;
    let result = adapters::send_request(
        http.post(format!("http://{address}/fixture"))
            .body("fixture-only"),
        ConnectorService::Telegram,
    )
    .await;
    assert!(matches!(result, SendOutcome::Unknown));
    peer.join().unwrap();
}
#[test]
fn unsupported_attachment_and_direct_pin_substitution_cannot_be_authorized_by_access_editor() {
    let mut draft = ConnectorDraft {
        service: ConnectorService::Discord,
        label: "test".into(),
        bot_id: "bot".into(),
        access: Default::default(),
    };
    draft.access.actions.push(ConnectorAction::Attachments);
    assert!(validate_draft(&draft).is_err());
    draft.access.actions.clear();
    draft.access.response_mode = ResponseMode::AllPermitted;
    assert!(validate_draft(&draft).is_err());
}

pub struct UnavailableAdmission;
impl ConnectorAdmission for UnavailableAdmission {
    fn support(&self) -> Result<(), &'static str> {
        Err("External sender-scoped normal work admission is not installed. Existing admission requires administrator authority; connector input must not inherit it.")
    }
    fn admit<'a>(&'a self, _: &'a str) -> AdmissionFuture<'a, AdmissionOutcome> {
        Box::pin(async { anyhow::bail!("External sender-scoped admission is unavailable.") })
    }
    fn reconcile<'a>(&'a self, _: &'a str) -> AdmissionFuture<'a, Option<AdmissionOutcome>> {
        Box::pin(async { Ok(None) })
    }
}

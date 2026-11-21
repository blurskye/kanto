//! Concrete protocol adapters, pinned HTTP/WebSocket dependencies. No SDK hides
//! retries, credentials, or transport ownership. No adapter fetches message history.
pub(crate) mod discord;
pub(crate) mod slack;
pub(crate) mod telegram;
use super::{inbound::VerifiedMessage, *};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::{protocol::WebSocketConfig, Message};

/// Deliberately not Debug/Serialize; upstream request builders/errors never log.
pub(crate) struct Credentials {
    pub bot: String,
    pub app: Option<String>,
}
pub(crate) struct Metadata {
    pub identity: String,
    pub user_id: String,
    pub app_id: Option<String>,
    pub username: Option<String>,
    pub scopes: Vec<String>,
    pub explanation: String,
}
pub(crate) enum SendOutcome {
    Sent(String),
    Rejected,
    RateLimited(u64),
    Unknown,
}
pub(crate) type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
const MAX_WIRE: usize = 1024 * 1024;

pub(crate) async fn json_response(mut response: reqwest::Response) -> anyhow::Result<Value> {
    let mut bytes = vec![];
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| anyhow::anyhow!("Connector response transport failed."))?
    {
        anyhow::ensure!(
            chunk.len() <= MAX_WIRE.saturating_sub(bytes.len()),
            "Connector response exceeds bounded wire size."
        );
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| anyhow::anyhow!("Connector returned an invalid protocol response."))
}
#[derive(Debug)]
pub(crate) enum CheckError {
    Rejected,
    RetryAfter(u64),
    Transient,
}
impl std::fmt::Display for CheckError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Rejected => "Platform rejected credentials or destination permissions; check credentials, membership and scopes, then reconnect.",
            Self::RetryAfter(_) => "Platform rate limited metadata checks; the message is queued for retry.",
            Self::Transient => "Platform metadata is temporarily unavailable; the message is queued for retry.",
        })
    }
}
impl std::error::Error for CheckError {}

fn retry_delay(response: &reqwest::Response) -> Option<u64> {
    response
        .headers()
        .get("retry-after")?
        .to_str()
        .ok()?
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|v| v.ceil().clamp(1.0, 86400.0) as u64)
}

pub(crate) async fn metadata_request(
    request: ConnectorRequest,
) -> anyhow::Result<(Value, Vec<String>)> {
    let response = request
        .timeout(std::time::Duration::from_secs(20))
        .send()
        .await
        .map_err(|_| CheckError::Transient)?;
    if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err(CheckError::RetryAfter(retry_delay(&response).unwrap_or(30)).into());
    }
    if response.status().is_client_error() {
        return Err(CheckError::Rejected.into());
    }
    anyhow::ensure!(response.status().is_success(), CheckError::Transient);
    let scopes = response
        .headers()
        .get("x-oauth-scopes")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|s| {
            !s.is_empty()
                && s.len() < 128
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_:.-".contains(&b))
        })
        .map(str::to_owned)
        .take(64)
        .collect();
    let value = json_response(response)
        .await
        .map_err(|_| CheckError::Transient)?;
    // Slack uses HTTP 200 for API errors; Telegram normally uses 4xx, but
    // can also return an error envelope through a successful HTTP response.
    if value["ok"] == false {
        let error = match (value["error"].as_str(), value["error_code"].as_i64()) {
            (Some("ratelimited"), _) | (_, Some(429)) => CheckError::RetryAfter(
                value["parameters"]["retry_after"]
                    .as_u64()
                    .unwrap_or(30)
                    .clamp(1, 86400),
            ),
            (
                Some(
                    "invalid_auth" | "not_authed" | "token_revoked" | "account_inactive"
                    | "missing_scope" | "not_in_channel" | "channel_not_found" | "is_archived"
                    | "restricted_action",
                ),
                _,
            )
            | (_, Some(400 | 401 | 403 | 404)) => CheckError::Rejected,
            _ => CheckError::Transient,
        };
        return Err(error.into());
    }
    Ok((value, scopes))
}
pub(crate) async fn send_request(
    request: ConnectorRequest,
    service: ConnectorService,
) -> SendOutcome {
    let response = match request
        .timeout(std::time::Duration::from_secs(20))
        .send()
        .await
    {
        Ok(response) => response,
        Err(_) => return SendOutcome::Unknown,
    };
    let status = response.status();
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        let header = response
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<f64>().ok());
        let body = json_response(response).await.ok();
        let seconds = header
            .or_else(|| {
                body.as_ref().and_then(|v| {
                    v["retry_after"]
                        .as_f64()
                        .or_else(|| v["parameters"]["retry_after"].as_f64())
                })
            })
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(30.0);
        return SendOutcome::RateLimited(seconds.ceil().clamp(1.0, 300.0) as u64);
    }
    // Only actual 4xx response rejection proves no message accepted. 5xx/EOF/
    // timeout/invalid success remain unknown, not a generic transient retry.
    if status.is_client_error() {
        return SendOutcome::Rejected;
    }
    if !status.is_success() {
        return SendOutcome::Unknown;
    }
    let value = match json_response(response).await {
        Ok(value) => value,
        Err(_) => return SendOutcome::Unknown,
    };
    match service {
        ConnectorService::Discord => value["id"]
            .as_str()
            .map(|s| SendOutcome::Sent(s.into()))
            .unwrap_or(SendOutcome::Unknown),
        ConnectorService::Telegram if value["ok"] == false => SendOutcome::Rejected,
        ConnectorService::Telegram => value["result"]["message_id"]
            .as_i64()
            .map(|s| SendOutcome::Sent(s.to_string()))
            .unwrap_or(SendOutcome::Unknown),
        ConnectorService::Slack if value["ok"] == false => SendOutcome::Rejected,
        ConnectorService::Slack => value["ts"]
            .as_str()
            .map(|s| SendOutcome::Sent(s.into()))
            .unwrap_or(SendOutcome::Unknown),
    }
}
pub(crate) fn id(value: &Value, key: &str) -> anyhow::Result<String> {
    value[key]
        .as_str()
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 128
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        })
        .map(str::to_owned)
        .ok_or_else(|| anyhow::anyhow!("Platform response omitted a valid resource identity."))
}
pub(crate) async fn socket(
    http: &ConnectorTransport,
    url: &str,
    slack: bool,
) -> anyhow::Result<Socket> {
    // Resume/socket URLs are issued by official metadata, but still constrained
    // before connection. Never expose URL query tickets or underlying errors.
    let url =
        url::Url::parse(url).map_err(|_| anyhow::anyhow!("Platform WebSocket URL is invalid."))?;
    let host = url.host_str().unwrap_or("");
    let official = if slack {
        host.ends_with(".slack.com")
    } else {
        host == "gateway.discord.gg" || host.ends_with(".discord.gg")
    };
    anyhow::ensure!(
        url.scheme() == "wss"
            && official
            && url.username().is_empty()
            && url.password().is_none()
            && url.port().is_none_or(|p| p == 443),
        "Platform WebSocket origin is not authorized."
    );
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_WIRE))
        .max_frame_size(Some(MAX_WIRE));
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let mut request = url
        .as_str()
        .into_client_request()
        .map_err(|_| anyhow::anyhow!("Platform WebSocket request is invalid."))?;
    let headers = http.websocket_headers(request.headers().clone()).await?;
    *request.headers_mut() = headers;
    let (stream, _) = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        tokio_tungstenite::connect_async_with_config(request, Some(config), false),
    )
    .await
    .map_err(|_| anyhow::anyhow!("Platform WebSocket connection timed out."))?
    .map_err(|_| anyhow::anyhow!("Platform WebSocket connection failed."))?;
    Ok(stream)
}
pub(crate) async fn socket_next(
    http: &ConnectorTransport,
    socket: &mut Socket,
) -> anyhow::Result<Option<Message>> {
    // tungstenite may flush queued protocol control frames while polling. Gate
    // every polling entry, then recheck after the actual receive wait before
    // handing untrusted data to event/ACK owners.
    http.socket_effect().await?;
    let frame = socket
        .next()
        .await
        .transpose()
        .map_err(|_| anyhow::anyhow!("Platform WebSocket receive failed."))?;
    http.socket_effect().await?;
    Ok(frame)
}
pub(crate) async fn socket_json(
    http: &ConnectorTransport,
    socket: &mut Socket,
    value: Value,
) -> anyhow::Result<()> {
    http.socket_effect().await?;
    socket
        .send(Message::Text(value.to_string().into()))
        .await
        .map_err(|_| anyhow::anyhow!("Platform WebSocket write failed."))
}
pub(crate) fn wire(message: Message) -> anyhow::Result<Option<Value>> {
    match message {
        Message::Text(text) => {
            anyhow::ensure!(text.len() <= MAX_WIRE, "Platform frame exceeds its limit.");
            Ok(Some(serde_json::from_str(&text).map_err(|_| {
                anyhow::anyhow!("Platform frame is invalid.")
            })?))
        }
        Message::Close(_) => anyhow::bail!("Platform closed the connection."),
        Message::Binary(_) => {
            anyhow::bail!("Compressed/binary connector frames were not negotiated.")
        }
        _ => Ok(None),
    }
}
pub(crate) async fn credential_check(
    http: &ConnectorTransport,
    service: ConnectorService,
    credentials: &Credentials,
) -> anyhow::Result<Metadata> {
    match service {
        ConnectorService::Discord => discord::check(http, credentials).await,
        ConnectorService::Telegram => telegram::check(http, credentials).await,
        ConnectorService::Slack => slack::check(http, credentials).await,
    }
}
pub(crate) async fn permit_send(
    http: &ConnectorTransport,
    service: ConnectorService,
    credentials: &Credentials,
    metadata: &Metadata,
    destination: &ExternalDestination,
) -> anyhow::Result<()> {
    match service {
        ConnectorService::Discord => {
            discord::permit(http, credentials, metadata, destination).await
        }
        ConnectorService::Telegram => {
            telegram::permit(http, credentials, metadata, destination).await
        }
        ConnectorService::Slack => slack::permit(http, credentials, metadata, destination).await,
    }
}
pub(crate) async fn send(
    http: &ConnectorTransport,
    service: ConnectorService,
    credentials: &Credentials,
    destination: &ExternalDestination,
    text: &str,
    operation: &str,
) -> SendOutcome {
    match service {
        ConnectorService::Discord => {
            discord::send(http, credentials, destination, text, operation).await
        }
        ConnectorService::Telegram => telegram::send(http, credentials, destination, text).await,
        ConnectorService::Slack => {
            slack::send(http, credentials, destination, text, operation).await
        }
    }
}
pub(crate) async fn listen(
    runtime: &ConnectorRuntime,
    http: &ConnectorTransport,
    record: &db::ConnectionRecord,
    binding_revision: i64,
    stop: tokio::sync::watch::Receiver<bool>,
) -> anyhow::Result<()> {
    let credentials = runtime.resolve(record).await?;
    let metadata = credential_check(&http, record.definition.draft.service, &credentials).await?;
    anyhow::ensure!(
        record.identity.as_ref() == Some(&metadata.identity),
        "Platform identity changed; check and bind again."
    );
    match record.definition.draft.service {
        ConnectorService::Discord => {
            discord::listen(
                runtime,
                &http,
                record,
                binding_revision,
                &credentials,
                &metadata,
                stop,
            )
            .await
        }
        ConnectorService::Telegram => {
            telegram::listen(
                runtime,
                &http,
                record,
                binding_revision,
                &credentials,
                &metadata,
                stop,
            )
            .await
        }
        ConnectorService::Slack => {
            slack::listen(
                runtime,
                &http,
                record,
                binding_revision,
                &credentials,
                &metadata,
                stop,
            )
            .await
        }
    }
}

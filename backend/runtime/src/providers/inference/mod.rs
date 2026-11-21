//! Provider inference transports: HTTP requests, streaming clients and websocket
//! sessions. Provider adapters own request/response lowering.
pub use crate::providers;
pub use crate::providers::adapter::PreparedRequest;
pub use crate::providers::{
    ChatContentPart, ChatMessage, ChatRequest, ChatResponse, ChatRole, ChatStreamEvent,
    FinishReason, ToolCall, ToolChoice, ToolDefinition,
};
use futures_util::StreamExt as _;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use std::time::{Duration, Instant};

/// Maximum wait for HTTP response headers; not a total generation deadline.
pub const PROVIDER_TTFT_TIMEOUT: Duration = Duration::from_secs(300);
pub const PROVIDER_STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(300);

pub(crate) mod errors;
pub use kanto_contracts::providers::ProviderFailureReason;

pub mod admission;
pub(crate) mod attempt;
pub mod client;
pub mod compaction;
pub mod direct;
pub mod framing;
pub(crate) mod network;
pub mod session;

pub async fn response_json_or_text(
    response: reqwest::Response,
) -> anyhow::Result<serde_json::Value> {
    const MAX_ERROR_DETAIL_BYTES: usize = 32 * 1024;

    let mut chunks = response.bytes_stream();
    let mut bytes = Vec::new();
    while let Some(chunk) = tokio::time::timeout(PROVIDER_STREAM_IDLE_TIMEOUT, chunks.next())
        .await
        .map_err(|_| anyhow::anyhow!("provider response body timed out"))?
    {
        let chunk = chunk?;
        anyhow::ensure!(
            bytes.len().saturating_add(chunk.len()) <= 4 * 1024 * 1024,
            "Provider response exceeds 4 MiB."
        );
        bytes.extend_from_slice(&chunk);
    }
    if let Ok(raw) = serde_json::from_slice::<serde_json::Value>(&bytes) {
        return Ok(raw);
    }
    let end = bytes.len().min(MAX_ERROR_DETAIL_BYTES);
    let detail = String::from_utf8_lossy(&bytes[..end]).trim().to_owned();
    Ok(serde_json::json!({
        "message": if detail.is_empty() {
            "provider returned a non-JSON response"
        } else {
            detail.as_str()
        }
    }))
}

pub fn remaining_ttft(deadline: Instant) -> anyhow::Result<Duration> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        anyhow::bail!("provider produced no model output within the 2-minute TTFT timeout")
    }
    Ok(remaining)
}

pub fn meaningful_stream_event(event: &ChatStreamEvent) -> bool {
    match event {
        ChatStreamEvent::Delta { text } | ChatStreamEvent::ThinkingDelta { text } => {
            !text.is_empty()
        }
        ChatStreamEvent::ToolCallStart { .. }
        | ChatStreamEvent::ToolCallArgumentsDelta { .. }
        | ChatStreamEvent::ToolCall { .. }
        | ChatStreamEvent::Error { .. } => true,
        ChatStreamEvent::NativeReplay { .. }
        | ChatStreamEvent::Usage { .. }
        | ChatStreamEvent::Finish { .. }
        | ChatStreamEvent::Done => false,
    }
}

pub fn headers_from_pairs(pairs: Vec<providers::HeaderPair>) -> anyhow::Result<HeaderMap> {
    let mut headers = HeaderMap::new();
    for pair in pairs {
        headers.insert(
            HeaderName::from_bytes(pair.name.as_bytes())?,
            HeaderValue::from_str(&pair.value)?,
        );
    }
    Ok(headers)
}

#[derive(Clone, Debug)]
pub struct ProviderHttpError {
    pub message: String,
    pub retryable: bool,
    /// A definite HTTP rejection before any model output, not an interrupted stream.
    pub context_too_long: bool,
    pub reason: ProviderFailureReason,
    pub status: Option<u16>,
    pub retry_after: Option<Duration>,
    pub(crate) authentication_rejected: bool,
}

impl std::fmt::Display for ProviderHttpError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ProviderHttpError {}

/// The provider's own error message, cut to two lines and 300 characters,
/// with anything that looks like a credential replaced. Only the usual
/// message fields are read; the rest of the body is never shown.
pub(crate) fn provider_error_detail(raw: &serde_json::Value) -> Option<String> {
    provider_error_detail_for_request(raw, &[])
}

pub(crate) fn provider_error_detail_for_request(
    raw: &serde_json::Value,
    headers: &[providers::HeaderPair],
) -> Option<String> {
    const MAX_CHARS: usize = 300;
    let text = [
        raw.pointer("/error/message"),
        raw.get("error"),
        raw.get("message"),
        raw.get("Message"),
        raw.get("detail"),
        raw.get("error_description"),
        raw.pointer("/errors/0/message"),
    ]
    .into_iter()
    .flatten()
    .filter_map(serde_json::Value::as_str)
    .find(|text| !text.trim().is_empty())?;
    // Remove exact request secrets before truncating or applying heuristic
    // cleanup. Opaque passwords need not resemble a recognizable API token.
    let mut text = text.to_owned();
    for header in headers.iter().filter(|header| {
        let name = header.name.to_ascii_lowercase();
        name.contains("auth") || name.contains("key") || name.contains("token") || name == "cookie"
    }) {
        if !header.value.is_empty() {
            text = text.replace(&header.value, "[redacted]");
            if let Some((_, secret)) = header.value.split_once(' ') {
                if !secret.is_empty() {
                    text = text.replace(secret, "[redacted]");
                }
            }
        }
    }
    // An HTML error page says nothing useful in two lines.
    if text.trim_start().starts_with('<') {
        return None;
    }
    let lines = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(2)
        .collect::<Vec<_>>();
    let detail = redact_credentials(&lines.join(" "));
    if detail.is_empty() {
        return None;
    }
    if detail.chars().count() <= MAX_CHARS {
        return Some(detail);
    }
    let cut = detail.chars().take(MAX_CHARS).collect::<String>();
    Some(format!("{}…", cut.trim_end()))
}

/// Apply the HTTP error policy before a streamed error reaches any consumer
/// or durable run history. Use the actual request headers for opaque secrets.
pub(crate) fn public_stream_event(
    event: providers::wire::ChatStreamEvent,
    headers: &[providers::HeaderPair],
) -> providers::wire::ChatStreamEvent {
    use providers::wire::ChatStreamEvent;
    match event {
        ChatStreamEvent::Error { message, retryable } => ChatStreamEvent::Error {
            message: provider_error_detail_for_request(
                &serde_json::json!({"message": message}),
                headers,
            )
            .unwrap_or_else(|| "Couldn't finish.".into()),
            retryable,
        },
        event => event,
    }
}

/// Error bodies can echo keys, tokens or auth headers back.
fn redact_credentials(text: &str) -> String {
    const MARKERS: [&str; 6] = ["auth", "key", "token", "secret", "password", "cookie"];
    let named = |name: &str| {
        let name = name.to_ascii_lowercase();
        MARKERS.iter().any(|marker| name.contains(marker))
    };
    let mut redact_next = false;
    text.split_whitespace()
        .map(|word| {
            let bare = word.trim_matches(|c: char| !c.is_ascii_alphanumeric());
            if bare.eq_ignore_ascii_case("bearer")
                || bare.eq_ignore_ascii_case("basic")
                || (word.ends_with(':') && named(word))
            {
                redact_next = true;
                return word.to_owned();
            }
            if redact_next && matches!(word, "=" | ":") {
                return word.to_owned();
            }
            if std::mem::take(&mut redact_next) {
                return "[redacted]".to_owned();
            }
            if let Some(split) = word.find(['=', ':']) {
                if split + 1 < word.len() && named(&word[..split]) {
                    return format!("{}[redacted]", &word[..=split]);
                }
            }
            if looks_like_credential(word) {
                "[redacted]".to_owned()
            } else {
                word.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn looks_like_credential(word: &str) -> bool {
    const PREFIXES: [&str; 9] = [
        "sk-",
        "sk_",
        "ghp_",
        "gho_",
        "ghs_",
        "github_pat_",
        "xox",
        "AIza",
        "eyJ",
    ];
    let bare = word.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    if bare.len() >= 12 && PREFIXES.iter().any(|prefix| bare.starts_with(prefix)) {
        return true;
    }
    // Long unbroken runs with digits are keys, hashes or token bundles;
    // model names and ordinary words break up well before 20 characters.
    word.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=' | '_')))
        .any(|run| run.len() >= 20 && run.bytes().any(|byte| byte.is_ascii_digit()))
}

pub fn provider_error_retryable(error: &anyhow::Error) -> bool {
    if error.downcast_ref::<session::SessionFailure>().is_some() {
        return false;
    }
    if let Some(error) = error.downcast_ref::<ProviderHttpError>() {
        return error.retryable;
    }
    if error.chain().any(|source| {
        source
            .downcast_ref::<reqwest::Error>()
            .is_some_and(|error| error.is_timeout() || error.is_connect())
    }) {
        return true;
    }
    matches!(
        error.to_string().as_str(),
        "provider did not start a response within 2 minutes"
            | "provider produced no model output within the 2-minute TTFT timeout"
    )
}

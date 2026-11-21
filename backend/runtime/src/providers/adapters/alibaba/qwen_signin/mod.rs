//! Qwen Code OAuth adapter. It uses Qwen's PKCE device flow. Qwen Portal does
//! not expose an account model-list API, so discovery reads Qwen Code's official
//! remotely maintained `QWEN_OAUTH_MODELS` source instead of bundling aliases.
pub(super) use super::*;

use super::{
    protocols::{body_for_model, normalize_response, ProtocolStreamParser},
    ChatResponse, HeaderPair, Model, PreparedRequest, Provider, ProviderAdapter,
    ProviderCapability, ProviderStreamParser, ToolDefinition,
};

use super::{ModelProtocol, ThinkingVariant};
use serde_json::Value;

use super::{
    discovery::read_bounded_json, quota, AuthenticatedRequest, OAuthConnection,
    OAuthDeviceAuthorization, ProviderFuture, ProviderRemoteState,
};
use base64::Engine as _;
use rand::Rng as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::Instant;

const CLIENT_ID: &str = "f0304373b74a44d2b584a3fb70ca9e56";
const DEVICE_ENDPOINT: &str = "https://chat.qwen.ai/api/v1/oauth2/device/code";
const TOKEN_ENDPOINT: &str = "https://chat.qwen.ai/api/v1/oauth2/token";
const MODEL_SOURCE: &str =
    "https://raw.githubusercontent.com/QwenLM/qwen-code/main/packages/core/src/models/constants.ts";

pub use kanto_contracts::providers::inventory::ALIBABA as CONFIG;
pub static ADAPTER: QwenOAuthAdapter = QwenOAuthAdapter;

pub struct QwenOAuthAdapter;
impl ProviderAdapter for QwenOAuthAdapter {
    fn connection_method(&self) -> &'static str {
        "qwen_signin"
    }

    fn spec(&self) -> &'static Provider {
        &CONFIG
    }

    fn capabilities(&self) -> &'static [ProviderCapability] {
        &[
            ProviderCapability::ModelCatalog,
            ProviderCapability::ToolCalling,
            ProviderCapability::Reasoning,
            ProviderCapability::Vision,
        ]
    }

    fn output_limit_field(&self, model: &Model) -> Option<&'static str> {
        crate::providers::model_settings::protocol_output_field(self.spec().id, model.protocol)
    }

    fn prepare_request(
        &self,
        model: &Model,
        request: &super::ChatRequest,
        stream: bool,
    ) -> anyhow::Result<PreparedRequest> {
        Ok(PreparedRequest {
            endpoint: model.endpoint.clone(),
            body: body_for_model(model, request, self.connection_method(), stream)?,
        })
    }

    fn auth_headers(&self, _model: &Model, token: &str) -> anyhow::Result<Vec<HeaderPair>> {
        Ok(qwen_headers(token))
    }

    fn parse_response(
        &self,
        model: &Model,
        raw: &Value,
        tools: &[ToolDefinition],
    ) -> anyhow::Result<ChatResponse> {
        normalize_response(model.protocol, raw, tools).map_err(|error| {
            anyhow::anyhow!("{error}: {}", "Qwen returned an unsupported response")
        })
    }

    fn stream_parser(
        &self,
        model: &Model,
        tools: Vec<ToolDefinition>,
    ) -> Box<dyn ProviderStreamParser> {
        Box::new(ProtocolStreamParser::new(model.protocol, tools))
    }

    fn start_oauth<'a>(
        &'a self,
        client: &'a crate::providers::data::AdapterClient,
        enterprise_domain: Option<&'a str>,
    ) -> ProviderFuture<'a, OAuthDeviceAuthorization> {
        Box::pin(async move {
            if enterprise_domain.is_some_and(|domain| !domain.trim().is_empty()) {
                anyhow::bail!("Qwen OAuth does not support a custom domain")
            }
            let verifier = random_base64url(32);
            let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
                .encode(Sha256::digest(verifier.as_bytes()));
            let response = client
                .post(DEVICE_ENDPOINT)
                .header("accept", "application/json")
                .header("x-request-id", random_hex(16))
                .form(&[
                    ("client_id", CLIENT_ID),
                    ("scope", "openid profile email model.completion"),
                    ("code_challenge", challenge.as_str()),
                    ("code_challenge_method", "S256"),
                ])
                .send()
                .await?;
            let status = response.status();
            let raw = read_bounded_json(response).await?;
            if !status.is_success() {
                anyhow::bail!("Qwen device authorization returned HTTP {status}")
            }
            let state = DeviceState {
                device_code: required_string(&raw, "device_code")?,
                verifier,
            };
            Ok(OAuthDeviceAuthorization {
                verification_uri: required_string(&raw, "verification_uri")?,
                user_code: required_string(&raw, "user_code")?,
                expires_in_seconds: raw.get("expires_in").and_then(Value::as_u64).unwrap_or(900),
                poll_interval_seconds: raw
                    .get("interval")
                    .and_then(Value::as_u64)
                    .unwrap_or(5)
                    .max(1),
                state: serde_json::to_string(&state)?,
                enterprise_domain: None,
            })
        })
    }

    fn finish_oauth<'a>(
        &'a self,
        client: &'a super::data::AdapterClient,
        authorization: OAuthDeviceAuthorization,
    ) -> ProviderFuture<'a, OAuthConnection> {
        Box::pin(async move {
            let state: DeviceState = serde_json::from_str(&authorization.state)?;
            let deadline = Instant::now() + Duration::from_secs(authorization.expires_in_seconds);
            let mut interval = authorization.poll_interval_seconds.max(1);
            let credential = loop {
                wait_for_token_poll(deadline, interval).await?;
                let response = client
                    .post(TOKEN_ENDPOINT)
                    .header("accept", "application/json")
                    .form(&[
                        ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                        ("client_id", CLIENT_ID),
                        ("device_code", state.device_code.as_str()),
                        ("code_verifier", state.verifier.as_str()),
                    ])
                    .send()
                    .await?;
                let status = response.status();
                let raw = read_bounded_json(response).await?;
                match raw.get("error").and_then(Value::as_str) {
                    Some("authorization_pending" | "slow_down") => {
                        interval = next_poll_interval(interval, &raw);
                        continue;
                    }
                    Some(error) => anyhow::bail!("Qwen device authorization failed: {error}"),
                    None if status.is_success() => break credential_from_response(&raw, None)?,
                    None => anyhow::bail!("Qwen token endpoint returned HTTP {status}"),
                }
            };
            connect_credential(client, credential).await
        })
    }

    fn refresh_remote<'a>(
        &'a self,
        client: &'a super::data::AdapterClient,
        stored_credential: &'a str,
        _region: &'a str,
    ) -> ProviderFuture<'a, ProviderRemoteState> {
        Box::pin(async move {
            let (credential, rotated) = fresh_credential(client, stored_credential).await?;
            let mut remote = discover_remote(client, &credential).await?;
            if rotated {
                remote.updated_credential = Some(serde_json::to_string(&credential)?);
            }
            Ok(remote)
        })
    }

    fn authenticate<'a>(
        &'a self,
        client: &'a super::data::AdapterClient,
        _model: &'a Model,
        prepared: PreparedRequest,
        stored_credential: &'a str,
    ) -> ProviderFuture<'a, AuthenticatedRequest> {
        Box::pin(async move {
            let (credential, rotated) = fresh_credential(client, stored_credential).await?;
            Ok(AuthenticatedRequest {
                endpoint: prepared.endpoint,
                body: prepared.body,
                headers: qwen_headers(&credential.access_token),
                updated_credential: rotated
                    .then(|| serde_json::to_string(&credential))
                    .transpose()?,
            })
        })
    }
}

async fn connect_credential(
    client: &crate::providers::data::AdapterClient,
    credential: StoredCredential,
) -> anyhow::Result<OAuthConnection> {
    let credential_json = serde_json::to_string(&credential)?;
    client.token_received(credential_json.clone()).await?;
    let remote = discover_remote(client, &credential).await?;
    Ok(OAuthConnection {
        credential: credential_json,
        account_label: "Qwen Subscription".to_owned(),
        remote,
    })
}

async fn wait_for_token_poll(deadline: Instant, interval: u64) -> anyhow::Result<()> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    tokio::time::sleep(Duration::from_secs(interval).min(remaining)).await;
    anyhow::ensure!(
        Instant::now() < deadline,
        "Qwen device authorization expired"
    );
    Ok(())
}

fn next_poll_interval(interval: u64, raw: &Value) -> u64 {
    let interval = if raw["error"].as_str() == Some("slow_down") {
        interval.saturating_add(5)
    } else {
        interval
    };
    interval.max(raw["interval"].as_u64().unwrap_or(0))
}

fn qwen_headers(token: &str) -> Vec<HeaderPair> {
    [
        ("content-type", "application/json".to_owned()),
        ("authorization", format!("Bearer {token}")),
        ("user-agent", "QwenCode/0.14.1 (kanto)".to_owned()),
        ("x-dashscope-cachecontrol", "enable".to_owned()),
        (
            "x-dashscope-useragent",
            "QwenCode/0.14.1 (kanto)".to_owned(),
        ),
        ("x-dashscope-authtype", "qwen-oauth".to_owned()),
    ]
    .into_iter()
    .map(|(name, value)| HeaderPair {
        name: name.to_owned(),
        value,
    })
    .collect()
}

#[derive(Serialize, Deserialize)]
struct DeviceState {
    device_code: String,
    verifier: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct StoredCredential {
    kind: String,
    access_token: String,
    refresh_token: String,
    expires_at: i64,
    resource_url: String,
}

async fn fresh_credential(
    client: &crate::providers::data::AdapterClient,
    stored: &str,
) -> anyhow::Result<(StoredCredential, bool)> {
    let credential: StoredCredential = serde_json::from_str(stored)
        .map_err(|_| anyhow::anyhow!("Qwen credential is not a valid OAuth bundle"))?;
    if credential.expires_at > unix_time() + 300 {
        return Ok((credential, false));
    }
    let response = client
        .post(TOKEN_ENDPOINT)
        .current()
        .header("accept", "application/json")
        .form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", credential.refresh_token.as_str()),
            ("client_id", CLIENT_ID),
        ])
        .send()
        .await?;
    let status = response.status();
    let raw = read_bounded_json(response).await?;
    if !status.is_success() {
        anyhow::bail!("Qwen token refresh returned HTTP {status}")
    }
    let refreshed = credential_from_response(&raw, Some(&credential))?;
    // The rotated refresh token is saved before discovery, which can still fail. The
    // flag says whether the caller must still persist it.
    let saved = client
        .token_received(serde_json::to_string(&refreshed)?)
        .await?;
    Ok((refreshed, !saved))
}

fn credential_from_response(
    raw: &Value,
    previous: Option<&StoredCredential>,
) -> anyhow::Result<StoredCredential> {
    Ok(StoredCredential {
        kind: "alibaba".to_owned(),
        access_token: required_string(raw, "access_token")?,
        refresh_token: raw
            .get("refresh_token")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| previous.map(|value| value.refresh_token.clone()))
            .unwrap_or_default(),
        expires_at: unix_time().saturating_add(
            raw.get("expires_in")
                .and_then(Value::as_i64)
                .unwrap_or(3600),
        ),
        resource_url: raw
            .get("resource_url")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| previous.map(|value| value.resource_url.clone()))
            .unwrap_or_else(|| "portal.qwen.ai".to_owned()),
    })
}

async fn discover_remote(
    client: &crate::providers::data::AdapterClient,
    credential: &StoredCredential,
) -> anyhow::Result<ProviderRemoteState> {
    let base = resource_base(&credential.resource_url)?;
    let source = client.get(MODEL_SOURCE).send().await?;
    if !source.status().is_success() {
        anyhow::bail!(
            "Qwen official model source returned HTTP {}",
            source.status()
        )
    }
    const MAX_SOURCE_BYTES: usize = 2 * 1024 * 1024;
    let bytes = crate::providers::discovery::read_bounded_bytes(source, MAX_SOURCE_BYTES).await?;
    let text = std::str::from_utf8(&bytes)?;
    Ok(ProviderRemoteState {
        models: parse_official_model_source(text, &format!("{base}/chat/completions"))?,
        subscription_quota: quota::Status::Unavailable,
        payg: super::payg::Status::Unavailable,
        account_label: None,
        updated_credential: None,
    })
}

fn resource_base(resource: &str) -> anyhow::Result<String> {
    let raw = if resource.contains("://") {
        resource.to_owned()
    } else {
        format!("https://{resource}")
    };
    let url = url::Url::parse(&raw)?;
    if url.scheme() != "https" || url.host_str().is_none() {
        anyhow::bail!("Qwen returned an unsafe resource URL")
    }
    let path = url.path().trim_end_matches('/');
    Ok(if path.ends_with("/v1") {
        raw.trim_end_matches('/').to_owned()
    } else {
        format!("{}/v1", raw.trim_end_matches('/'))
    })
}

fn parse_official_model_source(source: &str, endpoint: &str) -> anyhow::Result<Vec<Model>> {
    let marker = "export const QWEN_OAUTH_MODELS";
    let body = source
        .split_once(marker)
        .and_then(|(_, tail)| tail.split_once("];"))
        .map(|(body, _)| body)
        .ok_or_else(|| anyhow::anyhow!("Qwen official source omitted QWEN_OAUTH_MODELS"))?;
    let mut models = Vec::new();
    for object in body.split("},") {
        let id = extract_ts_string(object, "id");
        let Some(id) = id else { continue };
        let name = extract_ts_string(object, "name").unwrap_or_else(|| id.clone());
        models.push(Model {
            name,
            id,
            endpoint: endpoint.to_owned(),
            protocol: ModelProtocol::OpenAiCompatible,
            thinking_variants: vec![ThinkingVariant::Default],
            supports_forced_tool_choice: false,
            operations: vec![
                kanto_contracts::providers::operations::ProviderOperation::Conversation,
            ],
            capabilities: Default::default(),
            metadata: serde_json::json!({"source": MODEL_SOURCE}),
        });
    }
    if models.is_empty() {
        anyhow::bail!("Qwen official source returned no OAuth models")
    }
    Ok(models)
}

fn extract_ts_string(object: &str, key: &str) -> Option<String> {
    let after = object.split_once(&format!("{key}:"))?.1.trim_start();
    let quote = after.chars().next()?;
    if !matches!(quote, '\'' | '"') {
        return None;
    }
    Some(after[1..].split_once(quote)?.0.to_owned())
}

fn random_base64url(bytes: usize) -> String {
    let mut value = vec![0; bytes];
    rand::rng().fill_bytes(&mut value);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(value)
}

fn random_hex(bytes: usize) -> String {
    let mut value = vec![0; bytes];
    rand::rng().fill_bytes(&mut value);
    value.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn required_string(raw: &Value, key: &str) -> anyhow::Result<String> {
    raw.get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_owned)
        .ok_or_else(|| anyhow::anyhow!("Qwen response omitted {key}"))
}

fn unix_time() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn initial_tokens_survive_discovery_failure() {
        let db = crate::storage::db::Database::connect("sqlite::memory:")
            .await
            .unwrap();
        let saved = std::sync::Arc::new(std::sync::Mutex::new(None));
        let received = saved.clone();
        let client = crate::providers::data::AdapterClient::new(db, &ADAPTER).with_token_received(
            move |token| {
                *received.lock().unwrap() = Some(token);
                Box::pin(async { Ok(()) })
            },
        );
        let credential = credential_from_response(
            &serde_json::json!({"access_token":"new-access", "refresh_token":"new-refresh", "expires_in":3600}), None,
        ).unwrap();
        assert!(connect_credential(&client, credential).await.is_err());
        let credential: StoredCredential =
            serde_json::from_str(saved.lock().unwrap().as_ref().unwrap()).unwrap();
        assert_eq!(credential.access_token, "new-access");
        assert_eq!(credential.refresh_token, "new-refresh");
    }

    #[tokio::test(start_paused = true)]
    async fn slow_down_increases_later_polling_gaps_and_expiry_stops_polling() {
        let start = Instant::now();
        let deadline = start + Duration::from_secs(60);
        let mut interval = 5;
        let mut gaps = Vec::new();
        for raw in [
            serde_json::json!({"error":"authorization_pending"}),
            serde_json::json!({"error":"slow_down"}),
            serde_json::json!({"error":"authorization_pending"}),
            serde_json::json!({"error":"slow_down","interval":20}),
            serde_json::json!({"error":"authorization_pending"}),
        ] {
            let before = Instant::now();
            wait_for_token_poll(deadline, interval).await.unwrap();
            gaps.push(Instant::now().duration_since(before).as_secs());
            interval = next_poll_interval(interval, &raw);
        }
        assert_eq!(gaps, [5, 5, 10, 10, 20]);
        assert!(wait_for_token_poll(deadline, interval).await.is_err());
        assert_eq!(
            Instant::now().duration_since(start),
            Duration::from_secs(60)
        );
    }

    #[test]
    fn parses_remote_official_catalog_source() {
        let source = "export const QWEN_OAUTH_MODELS = [{ id: 'future', name: 'Future' },];";
        let models =
            parse_official_model_source(source, "https://portal.test/v1/chat/completions").unwrap();
        assert_eq!(models[0].id, "future");
    }
}

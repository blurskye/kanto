//! GitHub Copilot adapter with device OAuth, credential exchange, live catalog
//! discovery, and live account quota discovery.
//!
//! A GitHub OAuth token is the durable credential. Before each inference call it
//! is exchanged for the short-lived Copilot token returned by
//! `copilot_internal/v2/token`; the token's `proxy-ep` selects the account's
//! actual Individual/Business/Enterprise API host. Setup also reads `/models`
//! and `copilot_internal/user` instead of inventing static rate-limit numbers.

mod quota;

use super::ThinkingVariant;
use super::{
    protocols::{body_for_model, normalize_response, ProtocolStreamParser},
    ChatResponse, HeaderPair, Model, ModelProtocol, PreparedRequest, Provider, ProviderAdapter,
    ProviderCapability, ProviderStreamParser, ToolDefinition,
};
use serde_json::{json, Value};

use super::{
    api_key::{enrich_model_metadata, ModelMetadataSource},
    discovery::capabilities_from_metadata,
    quota as quota_contract, AuthenticatedRequest, OAuthConnection, OAuthDeviceAuthorization,
    ProviderFuture, ProviderRemoteState,
};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

const DEFAULT_BASE_URL: &str = "https://api.individual.githubcopilot.com";

pub use kanto_contracts::providers::inventory::GITHUB_COPILOT as CONFIG;

pub struct GitHubCopilotAdapter(&'static Provider);
pub static ADAPTER: GitHubCopilotAdapter = GitHubCopilotAdapter(&CONFIG);
static ADAPTERS: [&'static dyn ProviderAdapter; 1] = [&ADAPTER];

pub(crate) fn adapters() -> &'static [&'static dyn ProviderAdapter] {
    &ADAPTERS
}

impl ProviderAdapter for GitHubCopilotAdapter {
    fn spec(&self) -> &'static Provider {
        self.0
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

    fn auth_headers(&self, model: &Model, token: &str) -> anyhow::Result<Vec<HeaderPair>> {
        if token.trim().is_empty() {
            anyhow::bail!("GitHub Copilot credential is empty")
        }
        let mut headers = vec![
            header("accept", "application/json"),
            header("content-type", "application/json"),
            header("authorization", format!("Bearer {token}")),
            header("user-agent", "GitHubCopilotChat/0.35.0"),
            header("editor-version", "vscode/1.107.0"),
            header("editor-plugin-version", "copilot-chat/0.35.0"),
            header("copilot-integration-id", "vscode-chat"),
            header("x-github-api-version", "2026-06-01"),
            header("openai-intent", "conversation-edits"),
        ];
        if model.protocol == ModelProtocol::AnthropicMessages {
            headers.push(header("anthropic-version", "2023-06-01"));
        }
        Ok(headers)
    }

    fn parse_response(
        &self,
        model: &Model,
        raw: &Value,
        tools: &[ToolDefinition],
    ) -> anyhow::Result<ChatResponse> {
        normalize_response(model.protocol, raw, tools).map_err(|error| {
            anyhow::anyhow!(
                "{error}: {}",
                "GitHub Copilot returned an unsupported response"
            )
        })
    }

    fn stream_parser(
        &self,
        model: &Model,
        tools: Vec<ToolDefinition>,
    ) -> Box<dyn ProviderStreamParser> {
        Box::new(ProtocolStreamParser::new(model.protocol, tools))
    }

    fn public_error(&self, status: u16) -> String {
        match status {
            401 => "GitHub Copilot rejected the credential; reconnect the account.".to_owned(),
            403 => "GitHub Copilot denied this model or account policy.".to_owned(),
            429 => "GitHub Copilot rate limit or account quota is exhausted.".to_owned(),
            _ => format!("GitHub Copilot request failed with status {status}."),
        }
    }

    fn start_oauth<'a>(
        &'a self,
        client: &'a crate::providers::data::AdapterClient,
        enterprise_domain: Option<&'a str>,
    ) -> ProviderFuture<'a, OAuthDeviceAuthorization> {
        Box::pin(start_device_flow(client, enterprise_domain))
    }

    fn finish_oauth<'a>(
        &'a self,
        client: &'a super::data::AdapterClient,
        authorization: OAuthDeviceAuthorization,
    ) -> ProviderFuture<'a, OAuthConnection> {
        Box::pin(complete_device_flow(client, authorization))
    }

    fn refresh_remote<'a>(
        &'a self,
        client: &'a super::data::AdapterClient,
        stored_credential: &'a str,
        _region: &'a str,
    ) -> ProviderFuture<'a, ProviderRemoteState> {
        Box::pin(async move { refresh_remote_state(client, stored_credential).await })
    }

    fn authenticate<'a>(
        &'a self,
        client: &'a super::data::AdapterClient,
        model: &'a Model,
        prepared: PreparedRequest,
        stored_credential: &'a str,
    ) -> ProviderFuture<'a, AuthenticatedRequest> {
        Box::pin(async move {
            let (token, base_url) = inference_token(client, stored_credential).await?;
            let mut headers = self.auth_headers(model, &token)?;
            headers.push(header("x-initiator", initiator_from_body(&prepared.body)));
            if body_has_vision_input(&prepared.body) {
                headers.push(header("copilot-vision-request", "true"));
            }
            Ok(AuthenticatedRequest {
                endpoint: endpoint_for(&base_url, model.protocol),
                body: prepared.body,
                headers,
                updated_credential: None,
            })
        })
    }
}

fn header(name: impl Into<String>, value: impl Into<String>) -> HeaderPair {
    HeaderPair {
        name: name.into(),
        value: value.into(),
    }
}

fn body_has_vision_input(value: &Value) -> bool {
    match value {
        Value::Array(values) => values.iter().any(body_has_vision_input),
        Value::Object(object) => {
            matches!(
                object.get("type").and_then(Value::as_str),
                Some("image" | "image_url" | "input_image")
            ) || object.contains_key("inlineData")
                || object.values().any(body_has_vision_input)
        }
        _ => false,
    }
}

fn initiator_from_body(body: &Value) -> &'static str {
    let messages = body
        .get("messages")
        .or_else(|| body.get("input"))
        .and_then(Value::as_array);
    let last = messages.and_then(|messages| messages.last());
    let role = last
        .and_then(|message| message.get("role"))
        .and_then(Value::as_str);
    let tool_result_only = last
        .and_then(|message| message.get("content"))
        .and_then(Value::as_array)
        .is_some_and(|parts| {
            !parts.is_empty() && parts.iter().all(|part| part["type"] == "tool_result")
        });
    if role == Some("user") && !tool_result_only {
        "user"
    } else {
        "agent"
    }
}

fn endpoint_for(base_url: &str, protocol: ModelProtocol) -> String {
    let base = base_url.trim_end_matches('/');
    match protocol {
        ModelProtocol::ClaudeAgentSdk => "claude-agent-sdk://session".into(),
        ModelProtocol::OpenAiCompatible | ModelProtocol::AlibabaChatCompletions => {
            format!("{base}/chat/completions")
        }
        ModelProtocol::OpenAiResponses => format!("{base}/responses"),
        ModelProtocol::AnthropicMessages => format!("{base}/v1/messages"),
        ModelProtocol::RadiusMessages => format!("{base}/messages"),
    }
}

const CLIENT_ID: &str = "Iv1.b507a08c87ecfe98";
const MAX_DISCOVERY_BYTES: usize = 4 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct StoredOAuthCredential {
    kind: String,
    github_token: String,
    enterprise_domain: Option<String>,
}

#[derive(Deserialize)]
struct CopilotTokenResponse {
    token: String,
    expires_at: u64,
    #[serde(default)]
    endpoints: Option<CopilotEndpoints>,
}

#[derive(Debug, Deserialize)]
struct CopilotEndpoints {
    api: Option<String>,
}

async fn start_device_flow(
    client: &crate::providers::data::AdapterClient,
    enterprise_domain: Option<&str>,
) -> anyhow::Result<OAuthDeviceAuthorization> {
    let domain = normalize_domain(enterprise_domain)?.unwrap_or_else(|| "github.com".to_owned());
    let response = client
        .post(format!("https://{domain}/login/device/code"))
        .header("accept", "application/json")
        .header("user-agent", "GitHubCopilotChat/0.35.0")
        .form(&[("client_id", CLIENT_ID), ("scope", "read:user")])
        .send()
        .await?;
    let status = response.status();
    let raw = read_json(response).await?;
    if !status.is_success() {
        anyhow::bail!("GitHub device authorization returned HTTP {status}; upstream body withheld")
    }
    let device_code = required_string(&raw, "device_code")?;
    let verification_uri = required_string(&raw, "verification_uri")?;
    let parsed_uri = reqwest::Url::parse(&verification_uri)?;
    if !matches!(parsed_uri.scheme(), "https" | "http") {
        anyhow::bail!("GitHub returned an unsafe device verification URL")
    }
    Ok(OAuthDeviceAuthorization {
        verification_uri,
        user_code: required_string(&raw, "user_code")?,
        expires_in_seconds: raw.get("expires_in").and_then(Value::as_u64).unwrap_or(900),
        poll_interval_seconds: raw
            .get("interval")
            .and_then(Value::as_u64)
            .unwrap_or(5)
            .max(1),
        state: device_code,
        enterprise_domain: (domain != "github.com").then_some(domain),
    })
}

async fn complete_device_flow(
    client: &crate::providers::data::AdapterClient,
    authorization: OAuthDeviceAuthorization,
) -> anyhow::Result<OAuthConnection> {
    let domain = authorization
        .enterprise_domain
        .as_deref()
        .unwrap_or("github.com")
        .to_owned();
    let deadline = Instant::now() + Duration::from_secs(authorization.expires_in_seconds);
    let mut interval = authorization.poll_interval_seconds;
    let github_token = loop {
        if Instant::now() >= deadline {
            anyhow::bail!("GitHub device authorization expired")
        }
        tokio::time::sleep(Duration::from_secs(interval)).await;
        let response = client
            .post(format!("https://{domain}/login/oauth/access_token"))
            .header("accept", "application/json")
            .header("user-agent", "GitHubCopilotChat/0.35.0")
            .form(&[
                ("client_id", CLIENT_ID),
                ("device_code", authorization.state.as_str()),
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ])
            .send()
            .await?;
        let status = response.status();
        let raw = read_json(response).await?;
        if !status.is_success() {
            anyhow::bail!(
                "GitHub device token endpoint returned HTTP {status}; upstream body withheld"
            )
        }
        if let Some(token) = raw.get("access_token").and_then(Value::as_str) {
            break token.to_owned();
        }
        match raw.get("error").and_then(Value::as_str) {
            Some("authorization_pending") => continue,
            Some("slow_down") => {
                interval = raw
                    .get("interval")
                    .and_then(Value::as_u64)
                    .unwrap_or(interval + 5)
                    .max(interval + 1);
            }
            Some(_) => {
                anyhow::bail!("GitHub device authorization failed; upstream description withheld")
            }
            None => anyhow::bail!("GitHub device token response had no token or OAuth error"),
        }
    };

    let stored = serde_json::to_string(&StoredOAuthCredential {
        kind: "github_copilot_oauth".to_owned(),
        github_token: github_token.clone(),
        enterprise_domain: authorization.enterprise_domain,
    })?;
    let remote = refresh_remote_state(client, &stored).await?;
    let account_label = remote
        .account_label
        .as_deref()
        .map(|login| format!("GitHub Copilot ({login})"))
        .unwrap_or_else(|| "GitHub Copilot".to_owned());
    Ok(OAuthConnection {
        credential: stored,
        account_label,
        remote,
    })
}

async fn inference_token(
    client: &crate::providers::data::AdapterClient,
    stored_credential: &str,
) -> anyhow::Result<(String, String)> {
    match serde_json::from_str::<StoredOAuthCredential>(stored_credential) {
        Ok(stored) if stored.kind == "github_copilot_oauth" => {
            let token = exchange_copilot_token(
                client,
                &stored.github_token,
                stored.enterprise_domain.as_deref(),
            )
            .await?;
            let base_url = token
                .endpoints
                .as_ref()
                .and_then(|endpoints| endpoints.api.as_deref())
                .and_then(valid_copilot_api_endpoint)
                .unwrap_or_else(|| {
                    base_url_from_token(&token.token, stored.enterprise_domain.as_deref())
                });
            Ok((token.token, base_url))
        }
        _ => Ok((
            stored_credential.to_owned(),
            base_url_from_token(stored_credential, None),
        )),
    }
}

async fn refresh_remote_state(
    client: &crate::providers::data::AdapterClient,
    stored_credential: &str,
) -> anyhow::Result<ProviderRemoteState> {
    let stored = serde_json::from_str::<StoredOAuthCredential>(stored_credential).ok();
    let (copilot_token, base_url) = inference_token(client, stored_credential).await?;
    let models = discover_models(client, &copilot_token, &base_url).await?;
    let (subscription_quota, account_label) = if let Some(stored) = stored {
        match fetch_quota(
            client,
            &stored.github_token,
            stored.enterprise_domain.as_deref(),
        )
        .await
        {
            Ok((snapshot, account_label)) => {
                (quota_contract::Status::Available(snapshot), account_label)
            }
            // Quota is advisory. Token and model discovery already succeeded, so a
            // failed or unusable quota read must not fail the whole refresh.
            Err(error) => {
                tracing::warn!(%error, "GitHub Copilot quota could not be read.");
                (quota_contract::Status::Unavailable, None)
            }
        }
    } else {
        (quota_contract::Status::Unavailable, None)
    };
    Ok(ProviderRemoteState {
        models,
        subscription_quota,
        payg: super::payg::Status::Unavailable,
        account_label,
        updated_credential: None,
    })
}

async fn exchange_copilot_token(
    client: &crate::providers::data::AdapterClient,
    github_token: &str,
    enterprise_domain: Option<&str>,
) -> anyhow::Result<CopilotTokenResponse> {
    let domain = enterprise_domain.unwrap_or("github.com");
    let response = client
        .get(format!("https://api.{domain}/copilot_internal/v2/token"))
        .header("accept", "application/json")
        .header("authorization", format!("Bearer {github_token}"))
        .header("user-agent", "GitHubCopilotChat/0.35.0")
        .header("editor-version", "vscode/1.107.0")
        .header("editor-plugin-version", "copilot-chat/0.35.0")
        .header("copilot-integration-id", "vscode-chat")
        .send()
        .await?;
    let status = response.status();
    let raw = read_json(response).await?;
    if !status.is_success() {
        anyhow::bail!("GitHub Copilot token exchange returned HTTP {status}")
    }
    let parsed: CopilotTokenResponse = serde_json::from_value(raw)?;
    if parsed.token.is_empty() || parsed.expires_at == 0 {
        anyhow::bail!("GitHub Copilot token exchange returned invalid fields")
    }
    Ok(parsed)
}

async fn discover_models(
    client: &crate::providers::data::AdapterClient,
    copilot_token: &str,
    base_url: &str,
) -> anyhow::Result<Vec<Model>> {
    let response = client
        .get(format!("{}/models", base_url.trim_end_matches('/')))
        .headers(copilot_headers(copilot_token)?)
        .send()
        .await?;
    let status = response.status();
    let raw = read_json(response).await?;
    if !status.is_success() {
        anyhow::bail!("GitHub Copilot model discovery returned HTTP {status}")
    }
    let mut models = parse_discovered_models(&raw)?;
    enrich_model_metadata(
        client,
        &mut models,
        ModelMetadataSource::new("https://models.dev/api.json", "github-copilot"),
    )
    .await;
    Ok(models)
}

fn parse_discovered_models(raw: &Value) -> anyhow::Result<Vec<Model>> {
    let data = raw
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("GitHub Copilot model response has no data array"))?;
    let mut discovered = Vec::new();
    for item in data {
        let Some(id) = item.get("id").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        if id.is_empty()
            || item.get("model_picker_enabled").and_then(Value::as_bool) == Some(false)
            || item.pointer("/policy/state").and_then(Value::as_str) == Some("disabled")
        {
            continue;
        }
        let Some(protocol) = copilot_protocol(item) else {
            // An unknown wire protocol is not safe to execute. It is not replaced
            // with a guessed model-family mapping.
            continue;
        };
        let mut metadata = item.clone();
        if let Some(limits) = item.pointer("/capabilities/limits") {
            metadata["limit"] = json!({
                "context": limits["max_context_window_tokens"],
                "input": limits["max_prompt_tokens"],
                "output": limits["max_output_tokens"],
            });
        }
        if let Some(tools) = item
            .pointer("/capabilities/supports/tool_calls")
            .and_then(Value::as_bool)
        {
            metadata["tool_call"] = json!(tools);
        }
        if let Some(modalities) = item.pointer("/capabilities/modalities") {
            metadata["modalities"] = modalities.clone();
        } else if item.pointer("/capabilities/type").and_then(Value::as_str) == Some("chat") {
            let vision = item
                .pointer("/capabilities/supports/vision")
                .and_then(Value::as_bool);
            metadata["modalities"] = json!({
                "input": if vision == Some(true) { vec!["text", "image"] } else { vec!["text"] },
                "output": ["text"],
            });
        }
        let capabilities = capabilities_from_metadata(&metadata, protocol);
        let thinking_variants = capabilities
            .reasoning
            .value()
            .map(|reasoning| {
                let mut variants = vec![ThinkingVariant::Default];
                variants.extend(reasoning.variants.iter().copied());
                variants
            })
            .unwrap_or_else(|| vec![ThinkingVariant::Default]);
        discovered.push(Model {
            id: id.to_owned(),
            name: item
                .get("name")
                .and_then(Value::as_str)
                .filter(|name| !name.trim().is_empty())
                .unwrap_or(id)
                .to_owned(),
            endpoint: endpoint_for(DEFAULT_BASE_URL, protocol),
            protocol,
            thinking_variants,
            supports_forced_tool_choice: item
                .pointer("/capabilities/supports/forced_tool_choice")
                .and_then(Value::as_bool)
                .or_else(|| {
                    item.pointer("/capabilities/supports/tool_choice")
                        .and_then(Value::as_bool)
                })
                .unwrap_or(false),
            operations: vec![super::ProviderOperation::Conversation],
            capabilities,
            metadata,
        });
    }
    if discovered.is_empty() {
        anyhow::bail!("GitHub Copilot advertised no enabled model with a supported endpoint")
    }
    Ok(discovered)
}

fn copilot_protocol(item: &Value) -> Option<ModelProtocol> {
    let endpoints = item.get("supported_endpoints")?.as_array()?;
    if endpoints
        .iter()
        .filter_map(Value::as_str)
        .any(|endpoint| endpoint.ends_with("/responses"))
    {
        Some(ModelProtocol::OpenAiResponses)
    } else if endpoints
        .iter()
        .filter_map(Value::as_str)
        .any(|endpoint| endpoint.ends_with("/messages"))
    {
        Some(ModelProtocol::AnthropicMessages)
    } else if endpoints
        .iter()
        .filter_map(Value::as_str)
        .any(|endpoint| endpoint.ends_with("/chat/completions"))
    {
        Some(ModelProtocol::OpenAiCompatible)
    } else {
        None
    }
}

async fn fetch_quota(
    client: &crate::providers::data::AdapterClient,
    github_token: &str,
    enterprise_domain: Option<&str>,
) -> anyhow::Result<(quota_contract::Snapshot, Option<String>)> {
    let domain = enterprise_domain.unwrap_or("github.com");
    let response = client
        .get(format!("https://api.{domain}/copilot_internal/user"))
        .header("accept", "application/json")
        .header("authorization", format!("Bearer {github_token}"))
        .header("user-agent", "GitHubCopilotChat/0.35.0")
        .send()
        .await?;
    let status = response.status();
    let raw = read_json(response).await?;
    if !status.is_success() {
        anyhow::bail!("GitHub Copilot quota discovery returned HTTP {status}")
    }
    Ok((quota::parse(&raw)?, quota::account_label(&raw)))
}

fn copilot_headers(token: &str) -> anyhow::Result<reqwest::header::HeaderMap> {
    use reqwest::header::{HeaderMap, HeaderValue};
    let mut headers = HeaderMap::new();
    headers.insert("accept", HeaderValue::from_static("application/json"));
    headers.insert(
        "authorization",
        HeaderValue::from_str(&format!("Bearer {token}"))?,
    );
    headers.insert(
        "user-agent",
        HeaderValue::from_static("GitHubCopilotChat/0.35.0"),
    );
    headers.insert("editor-version", HeaderValue::from_static("vscode/1.107.0"));
    headers.insert(
        "editor-plugin-version",
        HeaderValue::from_static("copilot-chat/0.35.0"),
    );
    headers.insert(
        "copilot-integration-id",
        HeaderValue::from_static("vscode-chat"),
    );
    headers.insert(
        "x-github-api-version",
        HeaderValue::from_static("2026-06-01"),
    );
    Ok(headers)
}

fn valid_copilot_api_endpoint(endpoint: &str) -> Option<String> {
    let url = reqwest::Url::parse(endpoint).ok()?;
    if url.scheme() != "https"
        || url.username() != ""
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.host_str().is_none()
    {
        return None;
    }
    Some(endpoint.trim_end_matches('/').to_owned())
}

fn base_url_from_token(token: &str, enterprise_domain: Option<&str>) -> String {
    token
        .split(';')
        .find_map(|part| part.strip_prefix("proxy-ep="))
        .filter(|host| !host.is_empty())
        .map(|host| format!("https://{}", host.replacen("proxy.", "api.", 1)))
        .or_else(|| enterprise_domain.map(|domain| format!("https://copilot-api.{domain}")))
        .unwrap_or_else(|| DEFAULT_BASE_URL.to_owned())
}

fn normalize_domain(input: Option<&str>) -> anyhow::Result<Option<String>> {
    let Some(input) = input.map(str::trim).filter(|input| !input.is_empty()) else {
        return Ok(None);
    };
    let url = reqwest::Url::parse(if input.contains("://") {
        input
    } else {
        // The temporary String must live through parsing.
        return normalize_domain_owned(format!("https://{input}"));
    })?;
    validate_domain_url(url)
}

fn normalize_domain_owned(input: String) -> anyhow::Result<Option<String>> {
    validate_domain_url(reqwest::Url::parse(&input)?)
}

fn validate_domain_url(url: reqwest::Url) -> anyhow::Result<Option<String>> {
    if url.scheme() != "https"
        || url.username() != ""
        || url.password().is_some()
        || url.port().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        anyhow::bail!("GitHub Enterprise must be an HTTPS hostname without a path or port")
    }
    Ok(Some(
        url.host_str()
            .ok_or_else(|| anyhow::anyhow!("GitHub Enterprise hostname is missing"))?
            .to_owned(),
    ))
}

async fn read_json(response: reqwest::Response) -> anyhow::Result<Value> {
    let bytes =
        crate::providers::discovery::read_bounded_bytes(response, MAX_DISCOVERY_BYTES).await?;
    Ok(serde_json::from_slice(&bytes)?)
}

fn required_string(raw: &Value, key: &str) -> anyhow::Result<String> {
    raw.get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| anyhow::anyhow!("GitHub response omitted {key}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{ChatMessage, ChatRequest, ChatRole, ToolChoice};
    use serde_json::json;

    fn request(model: &str) -> ChatRequest {
        ChatRequest {
            model_settings: Default::default(),
            cache_key: None,
            realtime_call: None,
            realtime_text_only: false,
            provider_id: CONFIG.id.to_owned(),
            model_id: model.to_owned(),
            account_id: None,
            api_key: String::new(),
            messages: vec![ChatMessage::text(ChatRole::User, "Say hi")],
            thinking_variant: None,
            speed_variant: None,
            tools: Vec::new(),
            tool_choice: ToolChoice::Auto,
        }
    }

    fn discovered_responses_model() -> Model {
        Model {
            name: "Remote Codex".to_owned(),
            id: "remote-codex".to_owned(),
            endpoint: endpoint_for(DEFAULT_BASE_URL, ModelProtocol::OpenAiResponses),
            protocol: ModelProtocol::OpenAiResponses,
            thinking_variants: vec![ThinkingVariant::Default],
            supports_forced_tool_choice: true,
            operations: vec![
                kanto_contracts::providers::operations::ProviderOperation::Conversation,
            ],
            capabilities: Default::default(),
            metadata: Value::Null,
        }
    }

    #[test]
    fn tool_continuations_are_agent_initiated_for_every_wire_family() {
        for key in ["messages", "input"] {
            assert_eq!(
                initiator_from_body(&json!({key:[{"role":"user","content":"hello"}]})),
                "user"
            );
        }
        for body in [
            json!({"messages":[{"role":"tool","content":"result"}]}),
            json!({"input":[{"type":"function_call_output","call_id":"c","output":"result"}]}),
            json!({"messages":[{"role":"user","content":[{"type":"tool_result","tool_use_id":"c","content":"result"}]}]}),
        ] {
            assert_eq!(initiator_from_body(&body), "agent");
        }
    }

    #[test]
    fn detects_dynamic_copilot_vision_headers_from_native_payloads() {
        assert!(body_has_vision_input(&json!({
            "input":[{"role":"user","content":[{"type":"input_image","image_url":"data:image/png;base64,aQ=="}]}]
        })));
        assert!(!body_has_vision_input(&json!({
            "input":[{"role":"user","content":"hello"}]
        })));
    }

    #[test]
    fn is_a_native_http_adapter() {
        let model = discovered_responses_model();
        let prepared = ADAPTER
            .prepare_request(&model, &request(&model.id), true)
            .unwrap();
        assert_eq!(prepared.endpoint, format!("{DEFAULT_BASE_URL}/responses"));
        assert_eq!(prepared.body["model"], "remote-codex");
        assert_eq!(prepared.body["stream"], true);
        assert_eq!(
            ADAPTER.auth_headers(&model, "copilot-token").unwrap()[2].name,
            "authorization"
        );
    }

    #[test]
    fn parses_responses_text_and_tools() {
        let raw = json!({"output":[
            {"type":"message","content":[{"type":"output_text","text":"done"}]},
            {"type":"function_call","call_id":"call_1","name":"read_file","arguments":"{\"path\":\"a\"}"}
        ]});
        let response = ADAPTER
            .parse_response(&discovered_responses_model(), &raw, &[])
            .unwrap();
        assert_eq!(response.text, "done");
        assert_eq!(response.tool_calls[0].name, "read_file");
        assert_eq!(response.tool_calls[0].arguments["path"], "a");
    }

    #[test]
    fn accepts_future_models_from_advertised_endpoints_without_an_allowlist() {
        let raw = json!({"data":[
            {"id":"future-response-model","name":"Future Model","model_picker_enabled":true,"policy":{"state":"enabled"},"supported_endpoints":["/responses"],"capabilities":{"type":"chat","limits":{"max_context_window_tokens":128000,"max_prompt_tokens":120000,"max_output_tokens":8000},"supports":{"tool_calls":true,"reasoning":true,"vision":true}}},
            {"id":"policy-disabled","model_picker_enabled":true,"policy":{"state":"disabled"},"supported_endpoints":["/chat/completions"]},
            {"id":"unknown-wire-model","model_picker_enabled":true,"supported_endpoints":["/future/protocol"]}
        ]});
        let models = parse_discovered_models(&raw).unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "future-response-model");
        assert_eq!(models[0].protocol, ModelProtocol::OpenAiResponses);
        assert_eq!(models[0].name, "Future Model");
        assert_eq!(models[0].capabilities.context_window.value(), Some(&128000));
        assert_eq!(
            models[0].capabilities.max_input_tokens.value(),
            Some(&120000)
        );
        assert_eq!(
            models[0].capabilities.max_output_tokens.value(),
            Some(&8000)
        );
        assert_eq!(
            models[0].capabilities.input_modalities.value().unwrap(),
            &["text", "image"]
        );
        assert_eq!(models[0].metadata["tool_call"], true);
    }

    #[test]
    fn reads_proxy_host_and_normalizes_quota() {
        assert_eq!(
            base_url_from_token(
                "tid=x;proxy-ep=proxy.business.githubcopilot.com;exp=1",
                None
            ),
            "https://api.business.githubcopilot.com"
        );
        assert_eq!(
            valid_copilot_api_endpoint("https://api.enterprise.githubcopilot.com/"),
            Some("https://api.enterprise.githubcopilot.com".to_owned())
        );
        assert!(valid_copilot_api_endpoint("http://localhost:9000").is_none());
        let quota = quota::parse(&json!({
            "login":"octocat",
            "copilot_plan":"individual",
            "secret":"drop-me",
            "quota_reset_date_utc":"2026-07-01T00:00:00Z",
            "quota_snapshots":{"premium_interactions":{"entitlement":300,"remaining":212,"unlimited":false,"internal":"drop-me"}}
        }))
        .unwrap();
        assert_eq!(
            quota::account_label(&json!({"login":"octocat"})).as_deref(),
            Some("octocat")
        );
        assert_eq!(quota.windows[0].remaining, Some(212.0));
    }
}

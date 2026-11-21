//! Google Vertex adapter with account/project-scoped publisher model discovery.
//! Credential JSON: `{ "access_token": "...", "project_id": "...", "location": "us-central1" }`.
pub(super) use super::*;

use super::{
    google, ChatResponse, HeaderPair, Model, PreparedRequest, Provider, ProviderAdapter,
    ProviderCapability, ProviderStreamParser, ToolDefinition,
};
use serde_json::Value;

use super::{
    api_key::{enrich_model_metadata, ModelMetadataSource},
    discovery::{capabilities_from_metadata, read_bounded_json},
    ProviderFuture, ProviderRemoteState, ThinkingVariant,
};

pub use kanto_contracts::providers::inventory::GOOGLE as CONFIG;
pub static ADAPTER: VertexAdapter = VertexAdapter;

pub struct VertexAdapter;
impl ProviderAdapter for VertexAdapter {
    fn connection_method(&self) -> &'static str {
        "vertex"
    }

    fn spec(&self) -> &'static Provider {
        &CONFIG
    }

    fn capabilities(&self) -> &'static [ProviderCapability] {
        &[
            ProviderCapability::ModelCatalog,
            ProviderCapability::ToolCalling,
            ProviderCapability::Vision,
        ]
    }

    fn output_limit_field(&self, model: &Model) -> Option<&'static str> {
        google::ADAPTER.output_limit_field(model)
    }

    fn prepare_request(
        &self,
        model: &Model,
        request: &super::ChatRequest,
        stream: bool,
    ) -> anyhow::Result<PreparedRequest> {
        google::ADAPTER.prepare_request(model, request, stream)
    }

    fn auth_headers(&self, _model: &Model, credential: &str) -> anyhow::Result<Vec<HeaderPair>> {
        let config = parse_credential(credential)?;
        Ok(vec![
            header("content-type", "application/json"),
            header("authorization", format!("Bearer {}", config.access_token)),
        ])
    }

    fn parse_response(
        &self,
        model: &Model,
        raw: &Value,
        tools: &[ToolDefinition],
    ) -> anyhow::Result<ChatResponse> {
        google::ADAPTER.parse_response(model, raw, tools)
    }

    fn stream_parser(
        &self,
        model: &Model,
        tools: Vec<ToolDefinition>,
    ) -> Box<dyn ProviderStreamParser> {
        google::ADAPTER.stream_parser(model, tools)
    }

    fn refresh_remote<'a>(
        &'a self,
        client: &'a super::data::AdapterClient,
        stored_credential: &'a str,
        _region: &'a str,
    ) -> ProviderFuture<'a, ProviderRemoteState> {
        Box::pin(async move {
            let config = parse_credential(stored_credential)?;
            let base = config.api_base();
            let response = client
                .get(format!("{base}/v1/publishers/google/models"))
                .header("accept", "application/json")
                .header("authorization", format!("Bearer {}", config.access_token))
                .send()
                .await?;
            let status = response.status();
            let raw = read_bounded_json(response).await?;
            if !status.is_success() {
                anyhow::bail!("Google Vertex model discovery returned HTTP {status}")
            }
            let mut models = parse_models(&raw, &config)?;
            enrich_model_metadata(
                client,
                &mut models,
                ModelMetadataSource::new("https://models.dev/api.json", "google-vertex"),
            )
            .await;
            for model in &mut models {
                google::configure_model(model);
            }
            Ok(ProviderRemoteState {
                models,
                subscription_quota: super::quota::Status::Unavailable,
                payg: super::payg::Status::Unavailable,
                account_label: None,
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

struct VertexCredential {
    access_token: String,
    project_id: String,
    location: String,
    endpoint: Option<String>,
}

impl VertexCredential {
    fn api_base(&self) -> String {
        self.endpoint
            .clone()
            .unwrap_or_else(|| format!("https://{}-aiplatform.googleapis.com", self.location))
            .trim_end_matches('/')
            .to_owned()
    }
}

fn parse_credential(value: &str) -> anyhow::Result<VertexCredential> {
    let raw: Value = serde_json::from_str(value)
        .map_err(|_| anyhow::anyhow!("Vertex credential must be JSON"))?;
    let required = |key: &str| {
        raw.get(key)
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(str::to_owned)
            .ok_or_else(|| anyhow::anyhow!("Vertex credential omitted {key}"))
    };
    let optional = |key: &str| {
        raw.get(key)
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(str::to_owned)
    };
    let credential = VertexCredential {
        access_token: required("access_token")?,
        project_id: required("project_id")?,
        location: required("location")?,
        endpoint: optional("endpoint"),
    };
    let url = url::Url::parse(&credential.api_base())?;
    if url.scheme() != "https" || url.host_str().is_none() {
        anyhow::bail!("Vertex endpoint is unsafe")
    }
    Ok(credential)
}

fn parse_models(raw: &Value, config: &VertexCredential) -> anyhow::Result<Vec<Model>> {
    let entries = raw
        .get("publisherModels")
        .or_else(|| raw.get("models"))
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("Vertex catalog omitted publisherModels"))?;
    let models =
        entries
            .iter()
            .filter_map(|entry| {
                let resource = entry.get("name")?.as_str()?;
                let id = resource.rsplit("/models/").next()?.trim();
                if id.is_empty() {
                    return None;
                }
                Some(Model {
                    name: entry
                        .get("displayName")
                        .and_then(Value::as_str)
                        .unwrap_or(id)
                        .to_owned(),
                    id: id.to_owned(),
                    endpoint: format!(
                    "{}/v1/projects/{}/locations/{}/publishers/google/models/{id}:generateContent",
                    config.api_base(), config.project_id, config.location
                ),
                    protocol: super::ModelProtocol::OpenAiCompatible,
                    thinking_variants: vec![ThinkingVariant::Default],
                    supports_forced_tool_choice: false,
                    operations: vec![
                        kanto_contracts::providers::operations::ProviderOperation::Conversation,
                    ],
                    capabilities: capabilities_from_metadata(
                        entry,
                        super::ModelProtocol::OpenAiCompatible,
                    ),
                    metadata: entry.clone(),
                })
            })
            .collect::<Vec<_>>();
    if models.is_empty() {
        anyhow::bail!("Vertex catalog returned no usable models")
    }
    Ok(models)
}

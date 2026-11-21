//! Google Gemini API-key adapter using the Generative Language REST protocol.
//! The authenticated `models.list` response is the sole model catalog.
pub(super) use crate::providers::adapters::*;

pub mod antigravity_signin;
pub mod gemini_signin;
pub mod vertex;

use super::{
    api_key::{enrich_model_metadata, ModelMetadataSource},
    discovery::{capabilities_from_metadata, read_bounded_json},
    quota, ModelProtocol, ProviderFuture, ProviderRemoteState, ThinkingVariant,
};
use super::{
    protocols::{reasoning_effort, validate_tool_name},
    ChatContentPart, ChatRequest, ChatResponse, ChatRole, HeaderPair, Model, ModelCatalog,
    PreparedRequest, Provider, ProviderAdapter, ProviderCapability, ProviderStreamParser,
    ReasoningWireFormat, ToolCall, ToolDefinition,
};
use serde_json::{json, Value};

mod omni;
pub(super) mod replay;
pub(super) mod stream;
use stream::GeminiStreamParser;
mod thinking;
mod video;
use thinking::configure_model;

pub use kanto_contracts::providers::inventory::GOOGLE as CONFIG;
pub static ADAPTER: GeminiAdapter = GeminiAdapter;
static ADAPTERS: [&'static dyn ProviderAdapter; 4] = [
    &ADAPTER,
    &vertex::ADAPTER,
    &antigravity_signin::ADAPTER,
    &gemini_signin::ADAPTER,
];
pub(crate) fn adapters() -> &'static [&'static dyn ProviderAdapter] {
    &ADAPTERS
}

pub struct GeminiAdapter;

// Gemini ignores scalar const constraints even in parametersJsonSchema.
fn tool_schema(schema: &Value) -> Value {
    let mut schema = schema.clone();
    match &mut schema {
        Value::Array(items) => {
            for item in items {
                *item = tool_schema(item);
            }
        }
        Value::Object(fields) => {
            for (key, value) in fields.iter_mut() {
                match key.as_str() {
                    "properties" | "patternProperties" | "$defs" | "definitions"
                    | "dependentSchemas" => {
                        if let Some(entries) = value.as_object_mut() {
                            for child in entries.values_mut() {
                                *child = tool_schema(child);
                            }
                        }
                    }
                    "items"
                    | "prefixItems"
                    | "additionalItems"
                    | "additionalProperties"
                    | "unevaluatedProperties"
                    | "unevaluatedItems"
                    | "contains"
                    | "allOf"
                    | "anyOf"
                    | "oneOf"
                    | "not"
                    | "if"
                    | "then"
                    | "else"
                    | "propertyNames"
                    | "contentSchema" => *value = tool_schema(value),
                    _ => {}
                }
            }
            if !fields.contains_key("enum")
                && fields
                    .get("const")
                    .is_some_and(|value| value.is_string() || value.is_number())
            {
                let value = fields.remove("const").unwrap();
                fields.insert("enum".into(), json!([value]));
            }
        }
        _ => {}
    }
    schema
}

fn gemini_content_parts(parts: &[ChatContentPart]) -> Vec<Value> {
    parts
        .iter()
        .map(|part| match part {
            ChatContentPart::VoiceInput { duration_ms, .. } => json!({"text":format!("Voice message ({} ms); audio was not sent to this provider.",duration_ms)}),
            ChatContentPart::Text { text } => json!({"text":text}),
            ChatContentPart::Image { media_type, data } => json!({
                "inlineData":{"mimeType":media_type, "data":data}
            }),
            ChatContentPart::ImageUrl { url } => json!({"fileData":{"fileUri":url}}),
        })
        .collect()
}

impl ProviderAdapter for GeminiAdapter {
    fn spec(&self) -> &'static Provider {
        &CONFIG
    }

    fn submit_video<'a>(
        &'a self,
        call: crate::providers::adapter::MediaCall<'a>,
        prompt: &'a str,
        options: &'a kanto_contracts::media_settings::VideoOptions,
        reference: Option<(&'a str, &'a [u8])>,
    ) -> crate::providers::adapter::MediaFuture<
        'a,
        crate::providers::operations::media::video::VideoJob,
    > {
        video::submit(self, call, prompt, options, reference)
    }

    fn poll_video<'a>(
        &'a self,
        call: crate::providers::adapter::MediaCall<'a>,
        job: &'a crate::providers::operations::media::video::VideoJob,
    ) -> crate::providers::adapter::MediaFuture<
        'a,
        crate::providers::operations::media::video::VideoPoll,
    > {
        video::poll(self, call, job)
    }

    fn download_video<'a>(
        &'a self,
        call: crate::providers::adapter::MediaCall<'a>,
        file: &'a crate::providers::operations::media::video::VideoFile,
    ) -> crate::providers::adapter::MediaFuture<'a, crate::providers::operations::media::OutputFile>
    {
        video::download(self, call, file)
    }

    fn capabilities(&self) -> &'static [ProviderCapability] {
        &[
            ProviderCapability::ModelCatalog,
            ProviderCapability::ToolCalling,
            ProviderCapability::Vision,
        ]
    }

    fn output_limit_field(&self, _model: &Model) -> Option<&'static str> {
        Some("maxOutputTokens")
    }

    fn prepare_request(
        &self,
        model: &Model,
        request: &ChatRequest,
        stream: bool,
    ) -> anyhow::Result<PreparedRequest> {
        for tool in &request.tools {
            validate_tool_name(&tool.name)?;
        }
        for message in &request.messages {
            for call in &message.tool_calls {
                validate_tool_name(&call.name)?;
            }
            if let Some(name) = message.tool_name.as_deref() {
                validate_tool_name(name)?;
            }
        }
        let reasoning = reasoning_effort(model, request)?;
        if let super::ToolChoice::Tool(name) = &request.tool_choice {
            validate_tool_name(name)?;
            anyhow::ensure!(
                request.tools.iter().any(|tool| tool.name == *name),
                "Selected tool is not declared."
            );
        }
        if request.tool_choice != super::ToolChoice::Auto {
            anyhow::ensure!(
                model.supports_forced_tool_choice && !request.tools.is_empty(),
                "Selected model does not support this tool choice."
            );
        }
        let endpoint = if stream {
            format!(
                "{}?alt=sse",
                model
                    .endpoint
                    .strip_suffix(":generateContent")
                    .map(|base| format!("{base}:streamGenerateContent"))
                    .ok_or_else(|| anyhow::anyhow!("invalid Gemini model endpoint"))?
            )
        } else {
            model.endpoint.clone()
        };
        let contents = request
            .messages
            .iter()
            .filter(|message| message.role != ChatRole::System)
            .map(|message| -> anyhow::Result<Value> {
                if let Some(parts) = replay::parts(message, request, model)? {
                    return Ok(json!({"role":"model", "parts":parts}));
                }
                if message.role == ChatRole::Tool {
                    let name = message.tool_name.as_deref().unwrap_or("tool");
                    let mut parts = vec![json!({"functionResponse": {
                        "id": message.tool_call_id,
                        "name": name.to_owned(),
                        "response": {"output": message.content},
                    }})];
                    parts.extend(gemini_content_parts(&message.content_parts));
                    return Ok(json!({"role":"user", "parts":parts}));
                }
                let mut parts = Vec::new();
                if !message.content.is_empty() {
                    parts.push(json!({"text": message.content}));
                }
                parts.extend(gemini_content_parts(&message.content_parts));
                parts.extend(message.tool_calls.iter().map(|call| {
                    json!({"functionCall": {
                        "id": call.id,
                        "name": call.name.clone(),
                        "args": call.arguments,
                    }})
                }));
                Ok(json!({
                    "role": if message.role == ChatRole::Assistant { "model" } else { "user" },
                    "parts": parts,
                }))
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        let system = request
            .messages
            .iter()
            .filter(|message| message.role == ChatRole::System)
            .map(|message| message.content.as_str())
            .collect::<Vec<_>>()
            .join("\n\n");
        let mut body = json!({"contents": contents});
        if let Some((wire_format, effort)) = reasoning {
            let config = match wire_format {
                ReasoningWireFormat::GeminiThinkingLevel => {
                    anyhow::ensure!(
                        effort != "none" && effort != "max",
                        "Selected thinking level is not supported."
                    );
                    json!({"includeThoughts": true, "thinkingLevel": effort})
                }
                ReasoningWireFormat::GeminiThinkingBudget => {
                    let budget = thinking::budget(model, effort)?;
                    json!({"includeThoughts": budget != 0, "thinkingBudget": budget})
                }
                _ => anyhow::bail!("Gemini model advertised an incompatible reasoning transport"),
            };
            body["generationConfig"] = json!({"thinkingConfig": config});
        }
        if !system.is_empty() {
            body["systemInstruction"] = json!({"parts": [{"text": system}]});
        }
        if !request.tools.is_empty() {
            body["tools"] = json!([{"functionDeclarations": request.tools.iter().map(|tool| json!({"name": tool.name.clone(), "description": tool.description, "parametersJsonSchema": tool_schema(&tool.parameters)})).collect::<Vec<_>>() }]);
            body["toolConfig"] = json!({"functionCallingConfig": match &request.tool_choice {
                super::ToolChoice::Auto => json!({"mode":"AUTO"}),
                super::ToolChoice::Required => json!({"mode":"ANY"}),
                super::ToolChoice::Tool(name) => json!({"mode":"ANY", "allowedFunctionNames":[name]}),
            }});
        }
        crate::providers::model_settings::apply(
            &request.provider_id,
            self.connection_method(),
            model,
            &request.model_settings,
            &mut body,
        )?;
        crate::providers::model_settings::fit_output_limit(
            &request.provider_id,
            self.connection_method(),
            model,
            &mut body,
        )?;
        Ok(PreparedRequest { endpoint, body })
    }

    fn auth_headers(&self, _: &Model, api_key: &str) -> anyhow::Result<Vec<HeaderPair>> {
        Ok(vec![
            HeaderPair {
                name: "x-goog-api-key".into(),
                value: api_key.into(),
            },
            HeaderPair {
                name: "content-type".into(),
                value: "application/json".into(),
            },
        ])
    }

    fn refresh_remote<'a>(
        &'a self,
        client: &'a super::data::AdapterClient,
        stored_credential: &'a str,
        _region: &'a str,
    ) -> ProviderFuture<'a, ProviderRemoteState> {
        Box::pin(async move {
            let ModelCatalog::Google { models_endpoint } = CONFIG.default_method().catalog else {
                unreachable!()
            };
            let mut entries = Vec::new();
            let mut next: Option<String> = None;
            let mut tokens = std::collections::BTreeSet::new();
            loop {
                let mut url = url::Url::parse(models_endpoint)?;
                if let Some(token) = &next {
                    url.query_pairs_mut().append_pair("pageToken", token);
                }
                let response = client
                    .get(url)
                    .header("accept", "application/json")
                    .header("x-goog-api-key", stored_credential)
                    .send()
                    .await?;
                let raw = crate::providers::discovery::read_catalog_response(
                    response,
                    models_endpoint,
                    &[stored_credential],
                )
                .await?;
                next = append_catalog_page(&mut entries, raw)?;
                let Some(token) = &next else { break };
                anyhow::ensure!(
                    tokens.len() < 100 && tokens.insert(token.clone()),
                    "Google model catalog repeated a page token or exceeded the page limit"
                );
            }
            let mut models = entries
                .iter()
                .filter_map(|entry| {
                    let resource_name = entry.get("name")?.as_str()?.trim();
                    let id = resource_name.strip_prefix("models/")?.trim();
                    if id.is_empty() {
                        return None;
                    }
                    let name = entry
                        .get("displayName")
                        .and_then(Value::as_str)
                        .filter(|name| !name.trim().is_empty())
                        .unwrap_or(id);
                    // The exact Omni id is offered for video whatever its listed methods say,
                    // because it is only here at all when models.list returned it. Its
                    // requests are interactions, not generateContent or predict calls.
                    if id == omni::MODEL_ID {
                        return Some(Model {
                            name: name.to_owned(),
                            id: id.to_owned(),
                            endpoint: omni::ENDPOINT.into(),
                            protocol: ModelProtocol::OpenAiCompatible,
                            thinking_variants: vec![],
                            supports_forced_tool_choice: false,
                            operations: vec![kanto_contracts::providers::operations::ProviderOperation::VideoGeneration],
                            capabilities: capabilities_from_metadata(entry, ModelProtocol::OpenAiCompatible),
                            metadata: entry.clone(),
                        });
                    }
                    let methods = entry
                        .get("supportedGenerationMethods")
                        .and_then(Value::as_array)?
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>();
                    // A verified Veo model declares the long-running predict method and is
                    // offered for video only. Its jobs are polled, not chat-streamed.
                    if methods.contains(&"predictLongRunning") && video::is_verified_model(id) {
                        return Some(Model {
                            name: name.to_owned(),
                            id: id.to_owned(),
                            endpoint: format!(
                                "https://generativelanguage.googleapis.com/v1beta/{resource_name}:predictLongRunning"
                            ),
                            protocol: ModelProtocol::OpenAiCompatible,
                            thinking_variants: vec![],
                            supports_forced_tool_choice: false,
                            operations: vec![kanto_contracts::providers::operations::ProviderOperation::VideoGeneration],
                            capabilities: capabilities_from_metadata(entry, ModelProtocol::OpenAiCompatible),
                            metadata: entry.clone(),
                        });
                    }
                    if !methods.contains(&"generateContent") {
                        return None;
                    }
                    Some(Model {
                        name: name.to_owned(),
                        id: id.to_owned(),
                        endpoint: format!(
                            "https://generativelanguage.googleapis.com/v1beta/{resource_name}:generateContent"
                        ),
                        // Request lowering and parsing remain adapter-owned.
                        protocol: ModelProtocol::OpenAiCompatible,
                        thinking_variants: vec![ThinkingVariant::Default],
                        supports_forced_tool_choice: false,
                        operations: vec![kanto_contracts::providers::operations::ProviderOperation::Conversation],
                        capabilities: capabilities_from_metadata(entry, ModelProtocol::OpenAiCompatible),
                        metadata: entry.clone(),
                    })
                })
                .collect::<Vec<_>>();
            if models.is_empty() {
                anyhow::bail!("Google model catalog returned no generateContent models")
            }
            enrich_model_metadata(
                client,
                &mut models,
                ModelMetadataSource::new("https://models.dev/api.json", "google"),
            )
            .await;
            for model in &mut models {
                if model
                    .operations
                    .contains(&super::ProviderOperation::Conversation)
                {
                    configure_model(model);
                }
            }
            Ok(ProviderRemoteState {
                models,
                subscription_quota: quota::Status::Unavailable,
                payg: super::payg::Status::Unavailable,
                account_label: None,
                updated_credential: None,
            })
        })
    }

    fn parse_response(
        &self,
        _: &Model,
        raw: &Value,
        _tools: &[ToolDefinition],
    ) -> anyhow::Result<ChatResponse> {
        let parts = raw
            .pointer("/candidates/0/content/parts")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow::anyhow!("Gemini response did not contain candidate parts"))?;
        let text = parts
            .iter()
            .filter(|part| part.get("thought").and_then(Value::as_bool) != Some(true))
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect::<String>();
        let tool_calls: Vec<ToolCall> = parts
            .iter()
            .filter_map(|part| part.get("functionCall"))
            .filter_map(|call| {
                Some(ToolCall {
                    id: call
                        .get("id")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("gemini-call-{:032x}", rand::random::<u128>())),
                    name: call.get("name")?.as_str()?.to_owned(),
                    arguments: call.get("args").cloned().unwrap_or(Value::Null),
                })
            })
            .collect();
        if text.is_empty() && tool_calls.is_empty() {
            anyhow::bail!("Gemini response did not contain text or tool calls")
        }
        let reasoning = parts
            .iter()
            .filter(|part| part.get("thought").and_then(Value::as_bool) == Some(true))
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect();
        let usage =
            raw.get("usageMetadata")
                .map(|usage| kanto_contracts::providers::wire::ChatUsage {
                    input_tokens: usage.get("promptTokenCount").and_then(Value::as_u64),
                    output_tokens: gemini_output_tokens(usage),
                    cache_read_tokens: usage.get("cachedContentTokenCount").and_then(Value::as_u64),
                    cache_write_tokens: None,
                });
        let finish_reason = raw
            .pointer("/candidates/0/finishReason")
            .and_then(Value::as_str)
            .map(gemini_finish_reason);
        Ok(ChatResponse {
            text,
            tool_calls,
            reasoning,
            usage,
            finish_reason,
        })
    }

    fn stream_parser(&self, _: &Model, _: Vec<ToolDefinition>) -> Box<dyn ProviderStreamParser> {
        Box::new(GeminiStreamParser::default())
    }
}

/// The Gemini Generative Language `candidates[].finishReason` mapping shared by
/// the API-key, Code Assist and Antigravity stream parsers. Only an actual
/// upstream finish reason may conclude a turn; EOF and transport sentinels do
/// not. Unknown or future reasons are preserved as `Other` instead of being
/// reported as a normal `Stop` completion.
pub(crate) fn gemini_finish_reason(reason: &str) -> super::FinishReason {
    match reason {
        "STOP" => super::FinishReason::Stop,
        "MAX_TOKENS" => super::FinishReason::Length,
        "SAFETY" | "BLOCKLIST" | "PROHIBITED_CONTENT" => super::FinishReason::ContentFilter,
        other => super::FinishReason::Other(other.to_owned()),
    }
}

/// Gemini reports thinking tokens beside `candidatesTokenCount`, which leaves them
/// out, so billed output is the sum. A missing candidate count stays unknown.
pub(crate) fn gemini_output_tokens(usage: &Value) -> Option<u64> {
    let candidates = usage.get("candidatesTokenCount").and_then(Value::as_u64)?;
    let thoughts = usage
        .get("thoughtsTokenCount")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    Some(candidates.saturating_add(thoughts))
}

fn append_catalog_page(entries: &mut Vec<Value>, raw: Value) -> anyhow::Result<Option<String>> {
    let page = raw
        .get("models")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("Google model catalog has no models array"))?;
    entries.extend(page.iter().cloned());
    anyhow::ensure!(
        entries.len() <= 4096 && serde_json::to_vec(&entries)?.len() <= 4 * 1024 * 1024,
        "Google model catalog exceeds the supported bound"
    );
    let mut ids = std::collections::BTreeSet::new();
    anyhow::ensure!(
        entries
            .iter()
            .filter_map(|entry| entry["name"].as_str())
            .all(|id| ids.insert(id)),
        "Google model catalog contains duplicate model IDs"
    );
    Ok(raw
        .get("nextPageToken")
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty())
        .map(str::to_owned))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::ChatStreamEvent;

    #[test]
    fn catalog_pages_retain_later_models_and_reject_duplicates() {
        let mut entries = Vec::new();
        let next = append_catalog_page(&mut entries, json!({"models":[{"name":"models/embedding","supportedGenerationMethods":["embedContent"]}], "nextPageToken":"second page"})).unwrap();
        assert_eq!(next.as_deref(), Some("second page"));
        let mut url = url::Url::parse("https://example.com/models").unwrap();
        url.query_pairs_mut()
            .append_pair("pageToken", next.as_ref().unwrap());
        assert_eq!(url.query_pairs().next().unwrap().1, "second page");
        assert!(append_catalog_page(&mut entries, json!({"models":[{"name":"models/later-chat","supportedGenerationMethods":["generateContent"]}]})).unwrap().is_none());
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[1]["name"], "models/later-chat");
        assert!(append_catalog_page(
            &mut entries,
            json!({"models":[{"name":"models/later-chat"}]})
        )
        .is_err());
    }

    use crate::providers::protocols::MAX_STREAM_LINE_BYTES;
    use crate::providers::{
        CapabilityStatus, FinishReason, ModelCapabilities, ModelProtocol, ReasoningCapabilities,
        ThinkingVariant, ToolChoice,
    };

    #[test]
    fn pv2b_schemas_use_json_schema_without_changing_local_validation() {
        let model = discovery::model_from_metadata(
            &json!({}),
            "gemini-test",
            "Gemini",
            "https://test:generateContent",
            ModelProtocol::OpenAiCompatible,
        );
        let request: ChatRequest = serde_json::from_value(json!({"provider_id":"google","model_id":model.id,"messages":[],"tools":[{"name":"read","description":"Read","parameters":{"type":"object","additionalProperties":false,"properties":{"kind":{"const":"file"},"value":{"type":["string","null"]},"default":{"default":{"const":"untouched"}}}}}]})).unwrap();
        let original = request.tools[0].parameters.clone();
        let body = ADAPTER
            .prepare_request(&model, &request, false)
            .unwrap()
            .body;
        let declaration = &body["tools"][0]["functionDeclarations"][0];
        assert!(declaration.get("parameters").is_none());
        let schema = &declaration["parametersJsonSchema"];
        assert_eq!(schema["properties"]["kind"], json!({"enum":["file"]}));
        assert_eq!(
            schema["properties"]["value"]["type"],
            json!(["string", "null"])
        );
        assert_eq!(
            schema["properties"]["default"]["default"]["const"],
            "untouched"
        );
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(request.tools[0].parameters, original);
    }

    #[test]
    fn pv2b_gemini_lowers_required_and_named_tool_choices() {
        let mut model = discovery::model_from_metadata(
            &json!({}),
            "gemini-test",
            "Gemini",
            "https://test:generateContent",
            ModelProtocol::OpenAiCompatible,
        );
        model.supports_forced_tool_choice = true;
        let mut request: ChatRequest = serde_json::from_value(json!({"provider_id":"google","model_id":model.id,"messages":[],"tools":[{"name":"read","description":"Read","parameters":{"type":"object"}}]})).unwrap();
        for (choice, config) in [
            (ToolChoice::Auto, json!({"mode":"AUTO"})),
            (ToolChoice::Required, json!({"mode":"ANY"})),
            (
                ToolChoice::Tool("read".into()),
                json!({"mode":"ANY","allowedFunctionNames":["read"]}),
            ),
        ] {
            request.tool_choice = choice;
            let body = ADAPTER
                .prepare_request(&model, &request, false)
                .unwrap()
                .body;
            assert_eq!(body["toolConfig"]["functionCallingConfig"], config);
        }
    }

    #[test]
    fn pv2b_gemini_rejects_unhonorable_tool_choices() {
        let mut model = discovery::model_from_metadata(
            &json!({}),
            "gemini-test",
            "Gemini",
            "https://test:generateContent",
            ModelProtocol::OpenAiCompatible,
        );
        let mut request: ChatRequest = serde_json::from_value(json!({"provider_id":"google","model_id":model.id,"messages":[],"tool_choice":"required"})).unwrap();
        assert!(ADAPTER.prepare_request(&model, &request, false).is_err());
        model.supports_forced_tool_choice = true;
        assert!(ADAPTER.prepare_request(&model, &request, false).is_err());
        request.tool_choice = ToolChoice::Tool("missing".into());
        assert!(ADAPTER.prepare_request(&model, &request, false).is_err());
    }

    #[test]
    fn pv2b_gemini_budget_controls_are_numeric_including_off() {
        let mut model = discovery::model_from_metadata(
            &json!({"reasoning":true,"reasoning_options":[{"type":"toggle"},{"type":"budget_tokens","min":128,"max":24576}],"outputTokenLimit":65536}),
            "gemini-2.5-flash",
            "Gemini",
            "https://test:generateContent",
            ModelProtocol::OpenAiCompatible,
        );
        configure_model(&mut model);
        let mut request: ChatRequest = serde_json::from_value(
            json!({"provider_id":"google","model_id":model.id,"messages":[]}),
        )
        .unwrap();
        for (variant, budget) in [
            (ThinkingVariant::None, 0),
            (ThinkingVariant::High, 12288),
            (ThinkingVariant::Max, 24576),
        ] {
            request.thinking_variant = Some(variant);
            let body = ADAPTER
                .prepare_request(&model, &request, false)
                .unwrap()
                .body;
            let config = &body["generationConfig"]["thinkingConfig"];
            assert_eq!(config["thinkingBudget"], budget);
            assert!(config.get("thinkingLevel").is_none());
        }
    }

    #[test]
    fn pv2b_gemini_discovery_keeps_explicit_restrictions() {
        let metadata = json!({"reasoning":false,"reasoning_options":[{"type":"budget_tokens","max":24576}],"capabilities":{"supports":{"tool_choice":false}}});
        let mut model = discovery::model_from_metadata(
            &metadata,
            "gemini-2.5-flash",
            "Gemini",
            "https://test:generateContent",
            ModelProtocol::OpenAiCompatible,
        );
        configure_model(&mut model);
        assert!(!model.supports_forced_tool_choice);
        assert!(!model.capabilities.reasoning.value().unwrap().supported);
        assert_eq!(model.thinking_variants, [ThinkingVariant::Default]);
        model.metadata = json!({"supported_parameters":["temperature"]});
        configure_model(&mut model);
        assert!(!model.supports_forced_tool_choice);
    }

    #[test]
    fn pv2b_gemini_discovers_budget_only_metadata_and_pro_cannot_turn_off() {
        let metadata = json!({"reasoning_options":[{"type":"toggle"},{"type":"budget_tokens","min":128,"max":32768}]});
        let mut model = discovery::model_from_metadata(
            &metadata,
            "gemini-2.5-pro",
            "Gemini",
            "https://test:generateContent",
            ModelProtocol::OpenAiCompatible,
        );
        configure_model(&mut model);
        assert!(model.supports_forced_tool_choice);
        assert!(model.thinking_variants.contains(&ThinkingVariant::High));
        assert!(model.thinking_variants.contains(&ThinkingVariant::Max));
        assert!(!model.thinking_variants.contains(&ThinkingVariant::None));
        assert_eq!(
            model
                .capabilities
                .reasoning
                .value()
                .unwrap()
                .wire_format
                .value(),
            Some(&ReasoningWireFormat::GeminiThinkingBudget)
        );
    }

    #[test]
    fn lowers_typed_images_to_inline_data() {
        let parts = gemini_content_parts(&[ChatContentPart::Image {
            media_type: "image/png".into(),
            data: "aW1hZ2U=".into(),
        }]);
        assert_eq!(parts[0]["inlineData"]["mimeType"], "image/png");
        assert_eq!(parts[0]["inlineData"]["data"], "aW1hZ2U=");
    }

    #[test]
    fn streams_split_function_calls_with_canonical_tool_names() {
        let tool_name = "gemini__search";
        let mut parser = GeminiStreamParser::default();
        let first = format!(
            "data: {{\"candidates\":[{{\"content\":{{\"parts\":[{{\"functionCall\":{{\"name\":\"{tool_name}\",\"args\":{{\"q\":\"rust\"}}}}}}]}}"
        );
        assert!(parser.push(&first).unwrap().is_empty());
        let events = parser.push(",\"finishReason\":\"STOP\"}] }\n").unwrap();
        assert!(matches!(
            &events[0],
            ChatStreamEvent::ToolCall { call }
                if call.name == "gemini__search" && call.id.starts_with("gemini-call-")
        ));
        assert!(matches!(
            events[1],
            ChatStreamEvent::Finish {
                reason: FinishReason::Stop
            }
        ));
        assert_eq!(parser.finish().unwrap(), vec![ChatStreamEvent::Done]);
    }

    #[test]
    fn unknown_finish_reasons_are_not_stop_completions() {
        assert_eq!(gemini_finish_reason("STOP"), FinishReason::Stop);
        assert_eq!(gemini_finish_reason("MAX_TOKENS"), FinishReason::Length);
        assert_eq!(gemini_finish_reason("SAFETY"), FinishReason::ContentFilter);
        assert_eq!(
            gemini_finish_reason("RECITATION"),
            FinishReason::Other("RECITATION".into())
        );
        assert_eq!(
            gemini_finish_reason("MALFORMED_FUNCTION_CALL"),
            FinishReason::Other("MALFORMED_FUNCTION_CALL".into())
        );
    }

    #[test]
    fn generated_call_ids_are_unique_across_model_turns() {
        let frame = "data: {\"candidates\":[{\"content\":{\"parts\":[{\"functionCall\":{\"name\":\"ask_user\",\"args\":{}}}]}}]}\n\n";
        let ids = (0..3)
            .map(|_| {
                parser()
                    .push(frame)
                    .unwrap()
                    .into_iter()
                    .find_map(|event| match event {
                        ChatStreamEvent::ToolCall { call } => Some(call.id),
                        _ => None,
                    })
                    .unwrap()
            })
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(ids.len(), 3);
    }

    fn parser() -> GeminiStreamParser {
        GeminiStreamParser::default()
    }

    #[test]
    fn truncated_text_without_a_finish_reason_is_not_completion() {
        let mut parser = parser();
        let events = parser
            .push("data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"partial answer\"}]}}]}\n")
            .unwrap();
        assert_eq!(
            events,
            vec![ChatStreamEvent::Delta {
                text: "partial answer".into()
            }]
        );
        let final_events = parser.finish().unwrap();
        assert!(
            final_events.is_empty(),
            "EOF must not synthesize a terminal event: {final_events:?}"
        );
    }

    #[test]
    fn truncated_function_call_without_a_finish_reason_does_not_complete() {
        let mut parser = parser();
        let events = parser
            .push("data: {\"candidates\":[{\"content\":{\"parts\":[{\"functionCall\":{\"name\":\"write_file\",\"args\":{\"path\":\"proof\"}}}]}}]}\n")
            .unwrap();
        assert!(
            matches!(&events[0], ChatStreamEvent::ToolCall { call } if call.name == "write_file"),
            "the observed call is surfaced: {events:?}"
        );
        let final_events = parser.finish().unwrap();
        assert!(
            final_events.iter().all(|event| !matches!(
                event,
                ChatStreamEvent::Done | ChatStreamEvent::Finish { .. }
            )),
            "EOF must not accept a truncated tool turn: {final_events:?}"
        );
    }

    #[test]
    fn flushes_a_complete_last_line_with_an_explicit_finish_reason() {
        let mut parser = parser();
        let pending = "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"answer\"}]},\"finishReason\":\"STOP\"}]}";
        assert!(parser.push(pending).unwrap().is_empty());
        let events = parser.finish().unwrap();
        assert_eq!(
            events,
            vec![
                ChatStreamEvent::Delta {
                    text: "answer".into()
                },
                ChatStreamEvent::Finish {
                    reason: FinishReason::Stop
                },
                ChatStreamEvent::Done
            ]
        );
    }

    #[test]
    fn done_sentinel_alone_does_not_claim_a_finished_turn() {
        let mut parser = parser();
        assert!(parser.push("data: [DONE]\n").unwrap().is_empty());
        assert!(
            parser.finish().unwrap().is_empty(),
            "the [DONE] transport sentinel is not a semantic finish reason"
        );
    }

    #[test]
    fn unfinished_stream_line_is_refused_at_the_bound() {
        let mut parser = parser();
        assert!(parser.push(&"x".repeat(MAX_STREAM_LINE_BYTES)).is_ok());
        assert!(parser.push("x").is_err());
    }

    #[test]
    fn lowers_only_verified_gemini_thinking_levels() {
        let model = Model {
            name: "Gemini".into(),
            id: "gemini-test".into(),
            endpoint: "https://provider.test/models/gemini-test:generateContent".into(),
            protocol: ModelProtocol::OpenAiCompatible,
            thinking_variants: vec![ThinkingVariant::Default, ThinkingVariant::High],
            supports_forced_tool_choice: false,
            operations: vec![
                kanto_contracts::providers::operations::ProviderOperation::Conversation,
            ],
            capabilities: ModelCapabilities {
                reasoning: CapabilityStatus::available(ReasoningCapabilities {
                    supported: true,
                    variants: vec![ThinkingVariant::High],
                    wire_format: CapabilityStatus::available(
                        ReasoningWireFormat::GeminiThinkingLevel,
                    ),
                }),
                ..Default::default()
            },
            metadata: Value::Null,
        };
        let request = ChatRequest {
            model_settings: Default::default(),
            cache_key: None,
            realtime_call: None,
            realtime_text_only: false,
            provider_id: "google".into(),
            model_id: model.id.clone(),
            account_id: None,
            api_key: String::new(),
            messages: vec![],
            thinking_variant: Some(ThinkingVariant::High),
            speed_variant: None,
            tools: vec![],
            tool_choice: ToolChoice::Auto,
        };
        let prepared = ADAPTER.prepare_request(&model, &request, false).unwrap();
        assert_eq!(
            prepared.body["generationConfig"]["thinkingConfig"],
            json!({"includeThoughts":true,"thinkingLevel":"high"})
        );
        assert!(prepared.body["generationConfig"]
            .get("maxOutputTokens")
            .is_none());
    }
}

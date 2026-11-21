//! Radius gateway adapter. The gateway's `/v1/config` endpoint is the live
//! model catalog; no model identity is bundled in Kanto Bot.

use super::{
    protocols::{body_for_model, extract_text, extract_tool_calls, ProtocolStreamParser},
    ChatResponse, HeaderPair, Model, PreparedRequest, Provider, ProviderAdapter,
    ProviderCapability, ProviderStreamParser, ToolDefinition,
};

use super::{ModelProtocol, ThinkingVariant};
use serde_json::Value;

use super::{
    discovery::{capabilities_from_metadata, read_bounded_json},
    quota, ProviderFuture, ProviderRemoteState,
};

const GATEWAY: &str = "https://radius.pi.dev";

pub use kanto_contracts::providers::inventory::RADIUS as CONFIG;
pub static ADAPTER: RadiusAdapter = RadiusAdapter;
static ADAPTERS: [&'static dyn ProviderAdapter; 1] = [&ADAPTER];
pub(crate) fn adapters() -> &'static [&'static dyn ProviderAdapter] {
    &ADAPTERS
}

pub struct RadiusAdapter;
impl ProviderAdapter for RadiusAdapter {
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

    fn prepare_request(
        &self,
        model: &Model,
        request: &super::ChatRequest,
        stream: bool,
    ) -> anyhow::Result<PreparedRequest> {
        if !stream {
            anyhow::bail!("Radius Pi Messages transport requires streaming")
        }
        Ok(PreparedRequest {
            endpoint: model.endpoint.clone(),
            body: body_for_model(model, request, self.connection_method(), true)?,
        })
    }

    fn auth_headers(&self, _model: &Model, api_key: &str) -> anyhow::Result<Vec<HeaderPair>> {
        Ok(vec![
            header("accept", "text/event-stream"),
            header("content-type", "application/json"),
            header("authorization", format!("Bearer {api_key}")),
        ])
    }

    fn parse_response(
        &self,
        model: &Model,
        raw: &Value,
        tools: &[ToolDefinition],
    ) -> anyhow::Result<ChatResponse> {
        crate::providers::protocols::normalize_response(model.protocol, raw, tools)
    }

    fn stream_parser(
        &self,
        model: &Model,
        tools: Vec<ToolDefinition>,
    ) -> Box<dyn ProviderStreamParser> {
        Box::new(ProtocolStreamParser::new(model.protocol, tools))
    }

    fn refresh_remote<'a>(
        &'a self,
        client: &'a super::data::AdapterClient,
        stored_credential: &'a str,
        _region: &'a str,
    ) -> ProviderFuture<'a, ProviderRemoteState> {
        Box::pin(async move {
            let response = client
                .get(format!("{GATEWAY}/v1/config"))
                .header("accept", "application/json")
                .header("authorization", format!("Bearer {stored_credential}"))
                .send()
                .await?;
            let status = response.status();
            let raw = read_bounded_json(response).await?;
            if !status.is_success() {
                anyhow::bail!("Radius model discovery returned HTTP {status}")
            }
            Ok(ProviderRemoteState {
                models: parse_config(&raw)?,
                subscription_quota: quota::Status::Unavailable,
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

fn parse_config(raw: &Value) -> anyhow::Result<Vec<Model>> {
    let base_url = raw
        .get("baseUrl")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("Radius config omitted baseUrl"))?;
    let parsed = reqwest::Url::parse(base_url)?;
    if parsed.scheme() != "https" || parsed.host_str().is_none() {
        anyhow::bail!("Radius returned an unsafe inference base URL")
    }
    let entries = raw
        .get("models")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("Radius config omitted models"))?;
    let models = entries
        .iter()
        .filter(|entry| entry.get("enabled").and_then(Value::as_bool) != Some(false))
        .filter_map(|entry| {
            let id = entry.get("id")?.as_str()?.trim();
            if id.is_empty() {
                return None;
            }
            let capabilities = capabilities_from_metadata(entry, ModelProtocol::RadiusMessages);
            let thinking_variants = capabilities
                .reasoning
                .value()
                .map(|reasoning| {
                    let mut variants = vec![ThinkingVariant::Default];
                    variants.extend(reasoning.variants.iter().copied());
                    variants
                })
                .unwrap_or_else(|| vec![ThinkingVariant::Default]);
            Some(Model {
                name: entry
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or(id)
                    .to_owned(),
                id: id.to_owned(),
                endpoint: format!("{}/messages", base_url.trim_end_matches('/')),
                protocol: ModelProtocol::RadiusMessages,
                thinking_variants,
                supports_forced_tool_choice: false,
                operations: vec![
                    kanto_contracts::providers::operations::ProviderOperation::Conversation,
                ],
                capabilities,
                metadata: entry.clone(),
            })
        })
        .collect::<Vec<_>>();
    if models.is_empty() {
        anyhow::bail!("Radius returned no enabled models")
    }
    Ok(models)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn request_preserves_images_and_identified_tool_history() {
        use crate::providers::wire::{
            ChatContentPart, ChatMessage, ChatRequest, ChatRole, ToolCall,
        };
        let model =
            parse_config(&json!({"baseUrl":"https://radius.test/v1", "models":[{"id":"future"}]}))
                .unwrap()
                .remove(0);
        let mut user = ChatMessage::text(ChatRole::User, "Look");
        user.content_parts.push(ChatContentPart::Image {
            media_type: "image/png".into(),
            data: "aW1hZ2U=".into(),
        });
        let mut assistant = ChatMessage::text(ChatRole::Assistant, "");
        assistant.tool_calls.push(ToolCall {
            id: "call-1".into(),
            name: "read_file".into(),
            arguments: json!({"path":"日本語.txt"}),
        });
        let mut result = ChatMessage::text(ChatRole::Tool, "found");
        result.tool_call_id = Some("call-1".into());
        result.tool_name = Some("read_file".into());
        let mut request: ChatRequest = serde_json::from_value(json!({
            "provider_id":"radius", "model_id":"future", "messages":[], "tools":[]
        }))
        .unwrap();
        request.messages = vec![user, assistant, result];
        let body = ADAPTER
            .prepare_request(&model, &request, true)
            .unwrap()
            .body;
        let messages = &body["context"]["messages"];
        assert_eq!(
            messages[0]["content"][1],
            json!({"type":"image", "mimeType":"image/png", "data":"aW1hZ2U="})
        );
        assert_eq!(
            messages[1]["content"][0],
            json!({"type":"toolCall", "id":"call-1", "name":"read_file", "arguments":{"path":"日本語.txt"}})
        );
        assert_eq!(messages[2]["role"], "toolResult");
        assert_eq!(messages[2]["toolCallId"], "call-1");
        assert_eq!(messages[2]["toolName"], "read_file");
        assert_eq!(messages[2]["content"][0]["text"], "found");
        request.messages[0].content_parts = vec![ChatContentPart::ImageUrl {
            url: "https://example.test/image.png".into(),
        }];
        assert!(ADAPTER.prepare_request(&model, &request, true).is_err());
    }

    #[test]
    fn parses_live_gateway_shape() {
        let models = parse_config(&json!({
            "baseUrl":"https://radius.test/v1",
            "models":[{"id":"future","name":"Future","enabled":true,"reasoning":true}]
        }))
        .unwrap();
        assert_eq!(models[0].id, "future");
        assert_eq!(models[0].endpoint, "https://radius.test/v1/messages");
    }
}

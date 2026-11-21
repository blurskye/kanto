//! Bounded native assistant replay. Unsupported item kinds fail instead of
//! being silently flattened into a different continuation.
use super::extract::responses_call_id;
use super::stream::PendingToolCall;
use crate::providers::wire::{ChatMessage, ChatRequest, ChatRole, ChatStreamEvent};
use kanto_contracts::providers::catalog::ModelProtocol;
use kanto_contracts::providers::metadata::Model;
use serde_json::Value;
use std::collections::BTreeMap;

use crate::providers::adapters::openrouter::reasoning as openrouter;

const MAX_BYTES: usize = 4 * 1024 * 1024;

/// Only response bookkeeping may differ when reusing the model's prior input.
/// Unknown fields, tool identity/namespace, phase and encrypted reasoning remain
/// significant. Normalize copies for comparison, never the actual replay wire.
pub fn same_responses_item(left: &Value, right: &Value) -> bool {
    if left == right {
        return true;
    }
    fn comparable(item: &Value) -> Value {
        let mut item = item.clone();
        let assistant = item["type"] == "message"
            && item["role"] == "assistant"
            && item.get("content").is_some_and(Value::is_array);
        let call = item["type"] == "function_call"
            && ["call_id", "name", "arguments"]
                .iter()
                .all(|key| item.get(*key).is_some_and(Value::is_string));
        let reasoning = item["type"] == "reasoning"
            && item
                .get("encrypted_content")
                .and_then(Value::as_str)
                .is_some_and(|text| !text.is_empty());
        if assistant || call || reasoning {
            if let Some(object) = item.as_object_mut() {
                object.remove("id");
                object.remove("status");
            }
        }
        if assistant {
            if let Some(parts) = item.get_mut("content").and_then(Value::as_array_mut) {
                for part in parts {
                    if part["type"] == "output_text" {
                        if let Some(object) = part.as_object_mut() {
                            object.remove("annotations");
                            object.remove("logprobs");
                        }
                    }
                }
            }
        }
        if call {
            if let Some(arguments) = item.get("arguments").and_then(Value::as_str) {
                if let Ok(parsed) = serde_json::from_str::<Value>(arguments) {
                    item["arguments"] = parsed;
                }
            }
        }
        item
    }
    comparable(left) == comparable(right)
}

pub(super) fn validate(protocol: ModelProtocol, items: &[Value]) -> anyhow::Result<()> {
    anyhow::ensure!(
        items.len() <= 1024,
        "Native replay contains too many items."
    );
    anyhow::ensure!(
        serde_json::to_vec(items)?.len() <= MAX_BYTES,
        "Native replay exceeds 4 MiB."
    );
    if protocol == ModelProtocol::OpenAiResponses && super::is_window(items) {
        return super::validate(items);
    }
    for item in items {
        let kind = item.get("type").and_then(Value::as_str);
        let supported = match protocol {
            ModelProtocol::OpenAiResponses => {
                matches!(kind, Some("message" | "reasoning" | "function_call"))
                    && (kind != Some("message")
                        || item.get("role").and_then(Value::as_str) == Some("assistant"))
            }
            ModelProtocol::AnthropicMessages => matches!(
                kind,
                Some("text" | "thinking" | "redacted_thinking" | "tool_use")
            ),
            ModelProtocol::OpenAiCompatible => match kind {
                Some("reasoning_content" | "reasoning" | "reasoning_text") => {
                    item["text"].is_string()
                }
                Some("reasoning_details") => item["details"].as_array().is_some_and(|details| {
                    details.len() <= 1024 && details.iter().all(openrouter::valid)
                }),
                _ => false,
            },
            _ => false,
        };
        anyhow::ensure!(supported, "Unsupported native replay item.");
    }
    Ok(())
}

pub(super) fn items<'a>(
    message: &'a ChatMessage,
    request: &ChatRequest,
    model: &Model,
) -> Option<&'a Vec<Value>> {
    let native = message.native.as_ref()?;
    (message.role == ChatRole::Assistant
        && native.protocol == model.protocol
        && native.endpoint == model.endpoint
        && request.cache_key.as_deref() == Some(native.scope.as_str())
        && request.model_id == native.model_id)
        .then_some(&native.items)
}

/// Select the first public scalar field, recording its wire spelling for replay.
pub(super) fn scalar_reasoning(value: &Value) -> Option<(&'static str, &str)> {
    ["reasoning_content", "reasoning", "reasoning_text"]
        .into_iter()
        .find_map(|field| {
            value
                .get(field)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(|text| (field, text))
        })
}

pub(super) fn public_reasoning(value: &Value) -> String {
    scalar_reasoning(value)
        .map(|(_, text)| text.to_owned())
        .unwrap_or_else(|| openrouter::public_text(&value["reasoning_details"]))
}

#[derive(Default)]
pub(super) struct Capture {
    blocks: BTreeMap<usize, Value>,
    bytes: usize,
    text: String,
    reasoning: Option<(&'static str, String)>,
    details: Vec<Value>,
}

impl Capture {
    pub(super) fn push(&mut self, protocol: ModelProtocol, event: &Value) -> anyhow::Result<()> {
        if protocol == ModelProtocol::OpenAiCompatible {
            if let Some(delta) = event.pointer("/choices/0/delta") {
                if let Some((field, text)) = scalar_reasoning(delta) {
                    let (_, reasoning) =
                        self.reasoning.get_or_insert_with(|| (field, String::new()));
                    self.bytes = self.bytes.saturating_add(text.len());
                    anyhow::ensure!(self.bytes <= MAX_BYTES, "Native reasoning exceeds 4 MiB.");
                    reasoning.push_str(text);
                }
                if let Some(details) = delta.get("reasoning_details").and_then(Value::as_array) {
                    for detail in details {
                        self.bytes = self.bytes.saturating_add(serde_json::to_vec(detail)?.len());
                        anyhow::ensure!(self.bytes <= MAX_BYTES, "Native replay exceeds 4 MiB.");
                        openrouter::append(&mut self.details, detail)?;
                    }
                }
            }
        }
        let kind = event.get("type").and_then(Value::as_str);
        let delta = match (protocol, kind) {
            (ModelProtocol::OpenAiResponses, Some("response.output_text.delta")) => {
                event.get("delta").and_then(Value::as_str)
            }
            (ModelProtocol::AnthropicMessages, Some("content_block_delta")) => {
                event.pointer("/delta/text").and_then(Value::as_str)
            }
            (ModelProtocol::AnthropicMessages, Some("content_block_start")) => {
                event.pointer("/content_block/text").and_then(Value::as_str)
            }
            _ => None,
        };
        if let Some(delta) = delta {
            anyhow::ensure!(
                self.text.len().saturating_add(delta.len()) <= MAX_BYTES,
                "Native replay text exceeds 4 MiB."
            );
            self.text.push_str(delta);
        }
        match (protocol, kind) {
            (ModelProtocol::OpenAiResponses, Some("response.output_item.done")) => {
                if let (Some(index), Some(item)) = (
                    event.get("output_index").and_then(Value::as_u64),
                    event.get("item"),
                ) {
                    self.insert(index as usize, item.clone())?;
                }
            }
            (ModelProtocol::OpenAiResponses, Some("response.completed" | "response.done")) => {
                if let Some(items) = event.pointer("/response/output").and_then(Value::as_array) {
                    for (index, item) in items.iter().enumerate() {
                        // Prefer the originally emitted encrypted item, unless the
                        // terminal response is the only source of encrypted content.
                        if let Some(old) = self.blocks.get(&index) {
                            if old
                                .get("encrypted_content")
                                .is_some_and(|value| !value.is_null())
                                || item.get("encrypted_content").is_none()
                            {
                                continue;
                            }
                        }
                        self.insert(index, item.clone())?;
                    }
                }
            }
            (ModelProtocol::AnthropicMessages, Some("content_block_start")) => {
                if let (Some(index), Some(block)) = (
                    event.get("index").and_then(Value::as_u64),
                    event.get("content_block"),
                ) {
                    self.insert(index as usize, block.clone())?;
                }
            }
            (ModelProtocol::AnthropicMessages, Some("content_block_delta")) => {
                let index = event.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                if let Some(delta) = event.get("delta") {
                    for field in ["text", "thinking", "signature"] {
                        if let Some(text) = delta.get(field).and_then(Value::as_str) {
                            self.bytes = self.bytes.saturating_add(text.len());
                            anyhow::ensure!(
                                self.bytes <= MAX_BYTES,
                                "Native replay exceeds 4 MiB."
                            );
                            if let Some(block) = self.blocks.get_mut(&index) {
                                if !block.get(field).is_some_and(Value::is_string) {
                                    block[field] = Value::String(String::new());
                                }
                                if let Some(Value::String(value)) = block.get_mut(field) {
                                    value.push_str(text);
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn insert(&mut self, index: usize, item: Value) -> anyhow::Result<()> {
        anyhow::ensure!(index < 1024, "Native replay contains too many items.");
        let size = serde_json::to_vec(&item)?.len();
        let old = self
            .blocks
            .get(&index)
            .map(serde_json::to_vec)
            .transpose()?
            .map_or(0, |value| value.len());
        self.bytes = self.bytes.saturating_sub(old).saturating_add(size);
        anyhow::ensure!(self.bytes <= MAX_BYTES, "Native replay exceeds 4 MiB.");
        self.blocks.insert(index, item);
        Ok(())
    }

    pub(super) fn finish(
        &mut self,
        protocol: ModelProtocol,
        calls: &BTreeMap<usize, PendingToolCall>,
    ) -> anyhow::Result<Option<ChatStreamEvent>> {
        if protocol == ModelProtocol::OpenAiCompatible {
            let mut items = Vec::new();
            // Structured details replace scalar replay when both were received.
            if !self.details.is_empty() {
                items.push(serde_json::json!({"type":"reasoning_details", "details":std::mem::take(&mut self.details)}));
            } else if let Some((field, text)) = self.reasoning.take() {
                items.push(serde_json::json!({"type":field, "text":text}));
            }
            validate(protocol, &items)?;
            return Ok(
                (!items.is_empty()).then_some(ChatStreamEvent::NativeReplay { protocol, items })
            );
        }
        if self.blocks.is_empty() {
            return Ok(None);
        }
        if protocol == ModelProtocol::AnthropicMessages {
            for (index, call) in calls {
                if let Some(block) = self.blocks.get_mut(index) {
                    if !call.arguments.is_empty() {
                        block["input"] = serde_json::from_str(&call.arguments)?;
                    }
                }
            }
        }
        let items = std::mem::take(&mut self.blocks)
            .into_values()
            .collect::<Vec<_>>();
        validate(protocol, &items)?;
        let text = match protocol {
            ModelProtocol::OpenAiResponses => items
                .iter()
                .filter(|item| item["type"] == "message")
                .flat_map(|item| {
                    item.get("content")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                })
                .filter(|part| part["type"] == "output_text")
                .filter_map(|part| part.get("text").and_then(Value::as_str))
                .collect::<String>(),
            ModelProtocol::AnthropicMessages => items
                .iter()
                .filter(|item| item["type"] == "text")
                .filter_map(|item| item.get("text").and_then(Value::as_str))
                .collect::<String>(),
            _ => String::new(),
        };
        anyhow::ensure!(
            text == self.text,
            "Native replay does not match streamed answer text."
        );
        let native_calls = items
            .iter()
            .filter(|item| matches!(item["type"].as_str(), Some("function_call" | "tool_use")))
            .collect::<Vec<_>>();
        anyhow::ensure!(
            native_calls.len() == calls.len(),
            "Native replay is missing streamed tool calls."
        );
        for (item, call) in native_calls.iter().zip(calls.values()) {
            let id = if protocol == ModelProtocol::OpenAiResponses {
                responses_call_id(item)
            } else {
                item["id"].as_str().unwrap_or_default().to_owned()
            };
            anyhow::ensure!(
                id == call.id && item["name"].as_str() == Some(call.name.as_str()),
                "Native replay tool identity changed."
            );
            let expected: Value = serde_json::from_str(if call.arguments.is_empty() {
                "{}"
            } else {
                &call.arguments
            })?;
            let actual = if protocol == ModelProtocol::OpenAiResponses {
                serde_json::from_str(item["arguments"].as_str().unwrap_or("{}"))?
            } else {
                item["input"].clone()
            };
            anyhow::ensure!(actual == expected, "Native replay tool arguments changed.");
        }
        Ok(Some(ChatStreamEvent::NativeReplay { protocol, items }))
    }
}

//! Bounded streaming parsers, pending tool calls and argument/finish normalization.

use super::extract::{pi_tool_call, responses_call_id};
use super::replay;
use super::usage::{cache_read_tokens, cache_write_tokens};
use crate::providers::wire::{ChatStreamEvent, FinishReason, ToolCall, ToolDefinition};
use kanto_contracts::providers::catalog::ModelProtocol;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
mod tests;

/// Largest complete or unfinished SSE line a provider may send.
pub(crate) const MAX_STREAM_LINE_BYTES: usize = 4 * 1024 * 1024;
const MAX_PENDING_TOOL_CALLS: usize = 128;
const MAX_PENDING_TOOL_BYTES: usize = 4 * 1024 * 1024;

/// Refuses an unfinished SSE line that outgrew the bound. Call it after complete
/// lines are drained, so `buffer` holds only the unfinished tail.
pub(crate) fn ensure_line_bound(buffer: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        buffer.len() <= super::MAX_STREAM_LINE_BYTES,
        "Provider stream line exceeds {MAX_STREAM_LINE_BYTES} bytes."
    );
    Ok(())
}

pub struct ProtocolStreamParser {
    protocol: ModelProtocol,
    tools: Vec<ToolDefinition>,
    buffer: String,
    event_data: String,
    tool_calls: BTreeMap<usize, PendingToolCall>,
    replay: replay::Capture,
    failed: bool,
    failure: Option<crate::providers::inference::ProviderHttpError>,
    refused: bool,
    complete: bool,
    /// Responses reasoning arrives as separate summary parts, each usually a
    /// bold heading and a paragraph; later parts start a new paragraph.
    thinking_started: bool,
    anthropic_cache_read: Option<u64>,
    anthropic_cache_write: Option<u64>,
}

impl ProtocolStreamParser {
    pub fn new(protocol: ModelProtocol, tools: Vec<ToolDefinition>) -> Self {
        Self {
            protocol,
            tools,
            buffer: String::new(),
            event_data: String::new(),
            tool_calls: BTreeMap::new(),
            replay: Default::default(),
            failed: false,
            failure: None,
            refused: false,
            complete: false,
            thinking_started: false,
            anthropic_cache_read: None,
            anthropic_cache_write: None,
        }
    }

    fn error_events(&mut self, raw: &Value) -> Vec<ChatStreamEvent> {
        use crate::providers::inference::{errors, ProviderFailureReason, ProviderHttpError};
        let reason = errors::failure_reason(raw, None);
        let retryable = matches!(
            reason,
            ProviderFailureReason::RateLimit | ProviderFailureReason::Overloaded
        );
        let generic = match reason {
            ProviderFailureReason::QuotaExceeded => "Provider credit limit reached.",
            ProviderFailureReason::RateLimit => "Provider rate limit exceeded.",
            ProviderFailureReason::Overloaded => "Provider is temporarily overloaded.",
            ProviderFailureReason::Authentication => "Provider rejected the credential.",
            ProviderFailureReason::Other => "Provider stream request failed.",
        };
        // Keep only the normal message field here. The transport owns exact
        // credential redaction BEFORE shortening or publishing this event.
        let message = raw
            .pointer("/error/message")
            .or_else(|| raw.get("message"))
            .and_then(Value::as_str)
            .filter(|text| !text.trim().is_empty())
            .unwrap_or(generic)
            .to_owned();
        self.failure = Some(ProviderHttpError {
            message: generic.into(),
            retryable,
            context_too_long: false,
            reason,
            status: None,
            retry_after: errors::retry_after(
                &Default::default(),
                raw,
                std::time::SystemTime::now(),
                reason,
            ),
            authentication_rejected: false,
        });
        self.failed = true;
        vec![
            ChatStreamEvent::Error { message, retryable },
            ChatStreamEvent::Finish {
                reason: FinishReason::Error,
            },
        ]
    }

    fn handle_line(&mut self, line: &str) -> anyhow::Result<Vec<ChatStreamEvent>> {
        if line.is_empty() {
            let data = std::mem::take(&mut self.event_data);
            return self.handle_data(data.trim());
        }
        if let Some(data) = line.strip_prefix("data:") {
            let data = data.strip_prefix(' ').unwrap_or(data);
            anyhow::ensure!(
                self.event_data
                    .len()
                    .saturating_add(data.len())
                    .saturating_add(1)
                    <= MAX_STREAM_LINE_BYTES,
                "Provider stream event exceeds {MAX_STREAM_LINE_BYTES} bytes."
            );
            self.event_data.push_str(data);
            self.event_data.push('\n');
        }
        Ok(Vec::new())
    }

    fn handle_data(&mut self, data: &str) -> anyhow::Result<Vec<ChatStreamEvent>> {
        let mut events = Vec::new();
        if data.is_empty() {
            return Ok(events);
        }
        if data == "[DONE]" {
            self.complete = true;
            return Ok(events);
        }

        let value = serde_json::from_str::<Value>(data)?;
        let kind = value.get("type").and_then(Value::as_str);
        self.complete = match self.protocol {
            ModelProtocol::OpenAiResponses => matches!(
                kind,
                Some(
                    "response.completed"
                        | "response.done"
                        | "response.incomplete"
                        | "response.failed"
                        | "error"
                )
            ),
            ModelProtocol::AnthropicMessages => matches!(kind, Some("message_stop" | "error")),
            ModelProtocol::RadiusMessages => matches!(kind, Some("done" | "error")),
            _ => false,
        };
        if value.get("error").is_some_and(|error| !error.is_null()) {
            return Ok(self.error_events(&value));
        }
        let openai_tool_indices = self.openai_tool_indices(&value)?;
        self.check_pending_tool_limits(&value, &openai_tool_indices)?;
        self.replay.push(self.protocol, &value)?;
        match self.protocol {
            ModelProtocol::ClaudeAgentSdk => {
                anyhow::bail!("SDK sessions cannot use an HTTP stream parser.")
            }
            ModelProtocol::OpenAiCompatible | ModelProtocol::AlibabaChatCompletions => {
                self.handle_openai_chunk(&value, &openai_tool_indices, &mut events);
            }
            ModelProtocol::OpenAiResponses => {
                self.handle_responses_chunk(&value, &mut events);
            }
            ModelProtocol::AnthropicMessages => {
                self.handle_anthropic_chunk(&value, &mut events);
            }
            ModelProtocol::RadiusMessages => {
                self.handle_pi_messages_chunk(&value, &mut events);
            }
        }

        if self.refused {
            for event in &mut events {
                if let ChatStreamEvent::Finish { reason } = event {
                    *reason = FinishReason::ContentFilter;
                }
            }
        }
        Ok(events)
    }

    // Resolve once so bounds and accumulation use the same identities, including
    // calls first seen together without indexes. Never guess a sparse parallel delta.
    fn openai_tool_indices(&self, value: &Value) -> anyhow::Result<Vec<usize>> {
        if !matches!(
            self.protocol,
            ModelProtocol::OpenAiCompatible | ModelProtocol::AlibabaChatCompletions
        ) {
            return Ok(Vec::new());
        }
        let Some(calls) = value
            .pointer("/choices/0/delta/tool_calls")
            .and_then(Value::as_array)
        else {
            return Ok(Vec::new());
        };
        let mut ids: BTreeMap<_, _> = self
            .tool_calls
            .iter()
            .map(|(index, call)| (*index, call.id.as_str()))
            .collect();
        let mut reserved: BTreeSet<_> = calls
            .iter()
            .filter_map(|call| {
                call.get("index")
                    .and_then(Value::as_u64)
                    .map(|index| index as usize)
            })
            .collect();
        // Known identities claim their slots before anonymous entries are routed,
        // even when the identified delta comes later in the batch.
        for call in calls {
            if let Some(id) = call
                .get("id")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
            {
                reserved.extend(
                    self.tool_calls
                        .iter()
                        .filter_map(|(index, pending)| (pending.id == id).then_some(*index)),
                );
            }
        }
        let mut indices = Vec::new();
        for (position, call) in calls.iter().enumerate() {
            let id = call
                .get("id")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty());
            let explicit = call
                .get("index")
                .and_then(Value::as_u64)
                .map(|index| index as usize);
            let matched = id.and_then(|id| {
                ids.iter()
                    .find_map(|(index, old)| (*old == id).then_some(*index))
            });
            let fallback = if calls.len() > 1 && calls.len() >= self.tool_calls.len() {
                Some(position)
            } else if ids.len() <= 1 {
                Some(ids.keys().next().copied().unwrap_or(0))
            } else {
                None
            };
            let index = if let Some(index) = explicit.or(matched) {
                index
            } else if let Some(index) = fallback.filter(|index| {
                !reserved.contains(index)
                    && ids
                        .get(index)
                        .is_none_or(|old| old.is_empty() || id.is_none_or(|id| id == *old))
            }) {
                index
            } else {
                anyhow::ensure!(
                    id.is_some() && (calls.len() > 1 || ids.values().all(|id| !id.is_empty())),
                    "Provider tool call identity is ambiguous."
                );
                (0..)
                    .find(|index| !ids.contains_key(index) && !reserved.contains(index))
                    .unwrap()
            };
            anyhow::ensure!(
                matched.is_none_or(|matched| matched == index),
                "Provider tool call identity changed."
            );
            if let Some(id) = id {
                anyhow::ensure!(
                    ids.get(&index)
                        .is_none_or(|old| old.is_empty() || *old == id),
                    "Provider tool call identity changed."
                );
                ids.insert(index, id);
            } else {
                ids.entry(index).or_insert("");
            }
            reserved.insert(index);
            indices.push(index);
        }
        Ok(indices)
    }

    fn check_pending_tool_limits(
        &self,
        value: &Value,
        openai_tool_indices: &[usize],
    ) -> anyhow::Result<()> {
        let index =
            |value: &Value, key: &str| value.get(key).and_then(Value::as_u64).unwrap_or(0) as usize;
        let size = |value: Option<&Value>| value.and_then(Value::as_str).map_or(0, str::len);
        let mut updates = Vec::new();
        match self.protocol {
            ModelProtocol::OpenAiCompatible | ModelProtocol::AlibabaChatCompletions => {
                for (call, index) in value
                    .pointer("/choices/0/delta/tool_calls")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .zip(openai_tool_indices)
                {
                    updates.push((
                        *index,
                        size(call.get("id"))
                            + size(call.pointer("/function/name"))
                            + size(call.pointer("/function/arguments")),
                    ));
                }
            }
            ModelProtocol::OpenAiResponses => match value["type"].as_str() {
                Some("response.output_item.added")
                    if value.pointer("/item/type").and_then(Value::as_str)
                        == Some("function_call") =>
                {
                    updates.push((
                        index(value, "output_index"),
                        size(value.pointer("/item/id"))
                            + size(value.pointer("/item/call_id"))
                            + size(value.pointer("/item/name")),
                    ));
                }
                Some("response.function_call_arguments.delta") => {
                    updates.push((index(value, "output_index"), size(value.get("delta"))));
                }
                Some("response.function_call_arguments.done") => {
                    let index = index(value, "output_index");
                    let old = self.tool_calls.get(&index);
                    updates.push((
                        index,
                        if old.is_none_or(|old| old.name.is_empty()) {
                            size(value.get("name"))
                        } else {
                            0
                        } + if old.is_none_or(|old| old.arguments.is_empty()) {
                            size(value.get("arguments"))
                        } else {
                            0
                        },
                    ));
                }
                _ => {}
            },
            ModelProtocol::AnthropicMessages => match value["type"].as_str() {
                Some("content_block_start")
                    if value.pointer("/content_block/type").and_then(Value::as_str)
                        == Some("tool_use") =>
                {
                    let block = &value["content_block"];
                    updates.push((
                        index(value, "index"),
                        size(block.get("id"))
                            + size(block.get("name"))
                            + block
                                .get("input")
                                .map_or(0, |input| input.to_string().len()),
                    ));
                }
                Some("content_block_delta")
                    if value.pointer("/delta/type").and_then(Value::as_str)
                        == Some("input_json_delta") =>
                {
                    updates.push((
                        index(value, "index"),
                        size(value.pointer("/delta/partial_json")),
                    ));
                }
                _ => {}
            },
            ModelProtocol::RadiusMessages => match value["type"].as_str() {
                Some("toolcall_start") => updates.push((
                    index(value, "contentIndex"),
                    size(value.get("id")) + size(value.get("toolName")),
                )),
                Some("toolcall_delta") => {
                    updates.push((index(value, "contentIndex"), size(value.get("delta"))))
                }
                _ => {}
            },
            ModelProtocol::ClaudeAgentSdk => {}
        }
        let new_indices: BTreeSet<_> = updates
            .iter()
            .map(|(index, _)| *index)
            .filter(|index| !self.tool_calls.contains_key(index))
            .collect();
        anyhow::ensure!(
            self.tool_calls.len() + new_indices.len() <= MAX_PENDING_TOOL_CALLS,
            "Provider stream contains too many pending tool calls."
        );
        let retained: usize = self
            .tool_calls
            .values()
            .map(|call| call.id.len() + call.name.len() + call.arguments.len())
            .sum();
        let incoming: usize = updates.iter().map(|(_, bytes)| bytes).sum();
        anyhow::ensure!(
            retained.saturating_add(incoming) <= MAX_PENDING_TOOL_BYTES,
            "Provider pending tool data exceeds 4 MiB."
        );
        Ok(())
    }

    // Deliver the parsed prefix before its terminal failure. Never finalize replay
    // or pending tools after a parse failure, even if a finish was already seen.
    fn fail(
        &mut self,
        mut events: Vec<ChatStreamEvent>,
        error: anyhow::Error,
    ) -> anyhow::Result<Vec<ChatStreamEvent>> {
        self.failed = true;
        self.buffer.clear();
        self.event_data.clear();
        if events.is_empty() {
            return Err(error);
        }
        events.push(ChatStreamEvent::Error {
            message: "Provider stream contained invalid or oversized data.".into(),
            retryable: false,
        });
        Ok(events)
    }

    fn handle_pi_messages_chunk(&mut self, value: &Value, events: &mut Vec<ChatStreamEvent>) {
        match value.get("type").and_then(Value::as_str) {
            Some("text_delta") => {
                if let Some(text) = value.get("delta").and_then(Value::as_str) {
                    events.push(ChatStreamEvent::Delta {
                        text: text.to_owned(),
                    });
                }
            }
            Some("thinking_delta") => {
                if let Some(text) = value.get("delta").and_then(Value::as_str) {
                    events.push(ChatStreamEvent::ThinkingDelta {
                        text: text.to_owned(),
                    });
                }
            }
            Some("toolcall_start") => {
                let index = value
                    .get("contentIndex")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
                let pending = self.tool_calls.entry(index).or_default();
                pending.id = value
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                pending.name = value
                    .get("toolName")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                pending.started = true;
                events.push(ChatStreamEvent::ToolCallStart {
                    id: pending.id.clone(),
                    name: pending.name.clone(),
                });
            }
            Some("toolcall_delta") => {
                let index = value
                    .get("contentIndex")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
                if let Some(delta) = value.get("delta").and_then(Value::as_str) {
                    let pending = self.tool_calls.entry(index).or_default();
                    pending.arguments.push_str(delta);
                    events.push(ChatStreamEvent::ToolCallArgumentsDelta {
                        id: pending.id.clone(),
                        delta: delta.to_owned(),
                    });
                }
            }
            Some("toolcall_end") => {
                let index = value
                    .get("contentIndex")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
                self.tool_calls.remove(&index);
                if let Some(mut call) = value.get("toolCall").and_then(pi_tool_call) {
                    normalize_tool_call_arguments(&mut call, &self.tools);
                    events.push(ChatStreamEvent::ToolCall { call });
                }
            }
            Some("done") => {
                if let Some(usage) = value.pointer("/message/usage") {
                    let cache_read_tokens = usage.get("cacheRead").and_then(Value::as_u64);
                    let cache_write_tokens = usage.get("cacheWrite").and_then(Value::as_u64);
                    events.push(ChatStreamEvent::Usage {
                        // Pi reports uncached input separately from cache tokens.
                        input_tokens: usage.get("input").and_then(Value::as_u64).map(|tokens| {
                            tokens
                                .saturating_add(cache_read_tokens.unwrap_or(0))
                                .saturating_add(cache_write_tokens.unwrap_or(0))
                        }),
                        output_tokens: usage.get("output").and_then(Value::as_u64),
                        cache_read_tokens,
                        cache_write_tokens,
                    });
                }
                if let Some(reason) = value.get("reason").and_then(Value::as_str) {
                    events.push(ChatStreamEvent::Finish {
                        reason: normalize_finish_reason(reason),
                    });
                }
            }
            Some("error") => {
                events.push(ChatStreamEvent::Error {
                    message: "Pi Messages request failed.".into(),
                    retryable: false,
                });
            }
            _ => {}
        }
    }

    fn handle_openai_chunk(
        &mut self,
        value: &Value,
        tool_indices: &[usize],
        events: &mut Vec<ChatStreamEvent>,
    ) {
        let choice = value.pointer("/choices/0");
        if let Some(usage) = value
            .get("usage")
            .filter(|usage| !usage.is_null())
            .or_else(|| choice.and_then(|choice| choice.get("usage")))
        {
            events.push(ChatStreamEvent::Usage {
                input_tokens: usage.get("prompt_tokens").and_then(Value::as_u64),
                output_tokens: usage.get("completion_tokens").and_then(Value::as_u64),
                cache_read_tokens: cache_read_tokens(usage),
                cache_write_tokens: cache_write_tokens(usage),
            });
        }
        let Some(delta) = choice.and_then(|choice| choice.get("delta")) else {
            if let Some(reason) = choice
                .and_then(|choice| choice.get("finish_reason"))
                .and_then(Value::as_str)
            {
                events.push(ChatStreamEvent::Finish {
                    reason: normalize_finish_reason(reason),
                });
            }
            return;
        };

        let text = replay::public_reasoning(delta);
        if !text.is_empty() {
            events.push(ChatStreamEvent::ThinkingDelta { text });
        }
        if let Some(text) = delta_string(delta.get("content")) {
            events.push(ChatStreamEvent::Delta { text });
        }
        if let Some(text) = delta_string(delta.get("refusal")) {
            self.refused = true;
            events.push(ChatStreamEvent::Delta { text });
        }

        for (tool_call, index) in delta
            .get("tool_calls")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .zip(tool_indices)
        {
            let pending = self.tool_calls.entry(*index).or_default();

            if let Some(id) = tool_call
                .get("id")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
            {
                pending.id = id.to_owned();
            }
            let mut argument_delta = None;
            if let Some(function) = tool_call.get("function") {
                if let Some(name) = function.get("name").and_then(Value::as_str) {
                    if pending.name != name {
                        pending.name.push_str(name);
                    }
                }
                if let Some(arguments) = function.get("arguments").and_then(Value::as_str) {
                    pending.arguments.push_str(arguments);
                    argument_delta = Some(arguments.to_owned());
                }
            }
            let start = if !pending.started && !pending.id.is_empty() && !pending.name.is_empty() {
                pending.started = true;
                Some((pending.id.clone(), pending.name.clone()))
            } else {
                None
            };
            let id = pending.id.clone();
            if let Some((id, name)) = start {
                events.push(ChatStreamEvent::ToolCallStart {
                    id: id.clone(),
                    name,
                });
                if !pending.arguments.is_empty() {
                    events.push(ChatStreamEvent::ToolCallArgumentsDelta {
                        id,
                        delta: pending.arguments.clone(),
                    });
                }
            } else if pending.started {
                if let Some(delta) = argument_delta {
                    events.push(ChatStreamEvent::ToolCallArgumentsDelta { id, delta });
                }
            }
        }
        if let Some(reason) = choice
            .and_then(|choice| choice.get("finish_reason"))
            .and_then(Value::as_str)
        {
            events.push(ChatStreamEvent::Finish {
                reason: normalize_finish_reason(reason),
            });
        }
    }

    fn handle_responses_chunk(&mut self, value: &Value, events: &mut Vec<ChatStreamEvent>) {
        let kind = match (
            value.get("type").and_then(Value::as_str),
            value.pointer("/response/status").and_then(Value::as_str),
        ) {
            // `response.done` carries any terminal status. Only a completed
            // response is a clean stop; the rest read as their own terminal.
            (Some("response.done"), Some("incomplete")) => Some("response.incomplete"),
            (Some("response.done"), Some(status)) if status != "completed" => {
                Some("response.failed")
            }
            (kind, _) => kind,
        };
        if !self.refused {
            let items = value.pointer("/response/output").and_then(Value::as_array);
            let refusal: String = value
                .get("item")
                .into_iter()
                .chain(items.into_iter().flatten())
                .filter_map(|item| item.get("content").and_then(Value::as_array))
                .flatten()
                .filter(|part| part["type"] == "refusal")
                .filter_map(|part| part.get("refusal").and_then(Value::as_str))
                .collect();
            if !refusal.is_empty() {
                self.refused = true;
                events.push(ChatStreamEvent::Delta { text: refusal });
            }
        }
        if matches!(
            kind,
            Some(
                "response.completed" | "response.done" | "response.incomplete" | "response.failed"
            )
        ) {
            if let Some(usage) = value.pointer("/response/usage") {
                events.push(ChatStreamEvent::Usage {
                    input_tokens: usage.get("input_tokens").and_then(Value::as_u64),
                    output_tokens: usage.get("output_tokens").and_then(Value::as_u64),
                    cache_read_tokens: cache_read_tokens(usage),
                    cache_write_tokens: cache_write_tokens(usage),
                });
            }
        }
        match kind {
            Some("response.refusal.delta") => {
                if let Some(text) = delta_string(value.get("delta")) {
                    self.refused = true;
                    events.push(ChatStreamEvent::Delta { text });
                }
            }
            Some("response.output_text.delta") => {
                if let Some(text) = delta_string(value.get("delta")) {
                    events.push(ChatStreamEvent::Delta { text });
                }
            }
            Some("response.completed") | Some("response.done") => {
                events.push(ChatStreamEvent::Finish {
                    reason: FinishReason::Stop,
                });
            }
            Some("response.incomplete") => {
                let reason = value
                    .pointer("/response/incomplete_details/reason")
                    .and_then(Value::as_str)
                    .unwrap_or("incomplete");
                events.push(ChatStreamEvent::Finish {
                    reason: normalize_finish_reason(reason),
                });
            }
            Some("response.failed") | Some("error") => {
                let raw = value.get("response").unwrap_or(value);
                events.extend(self.error_events(raw));
            }
            Some("response.reasoning_summary_part.added") => {
                if self.thinking_started {
                    events.push(ChatStreamEvent::ThinkingDelta {
                        text: "\n\n".into(),
                    });
                }
            }
            Some("response.reasoning_summary_text.delta")
            | Some("response.reasoning_text.delta") => {
                if let Some(text) = delta_string(value.get("delta")) {
                    self.thinking_started = true;
                    events.push(ChatStreamEvent::ThinkingDelta { text });
                }
            }
            Some("response.output_item.added") => {
                let Some(item) = value.get("item") else {
                    return;
                };
                if item.get("type").and_then(Value::as_str) != Some("function_call") {
                    return;
                }
                let index = value
                    .get("output_index")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
                let pending = self.tool_calls.entry(index).or_default();
                pending.id = responses_call_id(item);
                pending.name = item
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                if !pending.started {
                    pending.started = true;
                    events.push(ChatStreamEvent::ToolCallStart {
                        id: pending.id.clone(),
                        name: pending.name.clone(),
                    });
                }
            }
            Some("response.function_call_arguments.delta") => {
                let index = value
                    .get("output_index")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
                if let Some(arguments) = value.get("delta").and_then(Value::as_str) {
                    let pending = self.tool_calls.entry(index).or_default();
                    pending.arguments.push_str(arguments);
                    events.push(ChatStreamEvent::ToolCallArgumentsDelta {
                        id: pending.id.clone(),
                        delta: arguments.to_owned(),
                    });
                }
            }
            Some("response.function_call_arguments.done") => {
                let index = value
                    .get("output_index")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
                let pending = self.tool_calls.entry(index).or_default();
                if pending.name.is_empty() {
                    pending.name = value
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                }
                if pending.arguments.is_empty() {
                    pending.arguments = value
                        .get("arguments")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                }
            }
            _ => {}
        }
    }

    fn handle_anthropic_chunk(&mut self, value: &Value, events: &mut Vec<ChatStreamEvent>) {
        match value.get("type").and_then(Value::as_str) {
            Some("message_start") => {
                if let Some(usage) = value.pointer("/message/usage") {
                    let cache_read_tokens = cache_read_tokens(usage);
                    let cache_write_tokens = cache_write_tokens(usage);
                    self.anthropic_cache_read = cache_read_tokens;
                    self.anthropic_cache_write = cache_write_tokens;
                    events.push(ChatStreamEvent::Usage {
                        input_tokens: usage.get("input_tokens").and_then(Value::as_u64).map(
                            |tokens| {
                                tokens
                                    .saturating_add(cache_read_tokens.unwrap_or(0))
                                    .saturating_add(cache_write_tokens.unwrap_or(0))
                            },
                        ),
                        output_tokens: usage.get("output_tokens").and_then(Value::as_u64),
                        cache_read_tokens,
                        cache_write_tokens,
                    });
                }
            }
            Some("message_delta") => {
                if let Some(usage) = value.get("usage") {
                    let cache_read_tokens = cache_read_tokens(usage).or(self.anthropic_cache_read);
                    let cache_write_tokens =
                        cache_write_tokens(usage).or(self.anthropic_cache_write);
                    self.anthropic_cache_read = cache_read_tokens;
                    self.anthropic_cache_write = cache_write_tokens;
                    events.push(ChatStreamEvent::Usage {
                        input_tokens: usage.get("input_tokens").and_then(Value::as_u64).map(
                            |tokens| {
                                tokens
                                    .saturating_add(cache_read_tokens.unwrap_or(0))
                                    .saturating_add(cache_write_tokens.unwrap_or(0))
                            },
                        ),
                        output_tokens: usage.get("output_tokens").and_then(Value::as_u64),
                        cache_read_tokens,
                        cache_write_tokens,
                    });
                }
                if let Some(reason) = value.pointer("/delta/stop_reason").and_then(Value::as_str) {
                    events.push(ChatStreamEvent::Finish {
                        reason: normalize_finish_reason(reason),
                    });
                }
            }
            Some("content_block_start") => {
                let Some(block) = value.get("content_block") else {
                    return;
                };
                if let Some(text) = block
                    .get("text")
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
                {
                    events.push(ChatStreamEvent::Delta {
                        text: text.to_owned(),
                    });
                }
                if let Some(text) = block
                    .get("thinking")
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
                {
                    events.push(ChatStreamEvent::ThinkingDelta {
                        text: text.to_owned(),
                    });
                }
                if block.get("type").and_then(Value::as_str) != Some("tool_use") {
                    return;
                }
                let index = value.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                let pending = self.tool_calls.entry(index).or_default();
                if let Some(id) = block.get("id").and_then(Value::as_str) {
                    pending.id = id.to_owned();
                }
                if let Some(name) = block.get("name").and_then(Value::as_str) {
                    pending.name = name.to_owned();
                }
                if let Some(input) = block.get("input").filter(|input| {
                    input.is_object() && input.as_object().is_some_and(|value| !value.is_empty())
                }) {
                    pending.arguments = input.to_string();
                }
                if !pending.started {
                    pending.started = true;
                    events.push(ChatStreamEvent::ToolCallStart {
                        id: pending.id.clone(),
                        name: pending.name.clone(),
                    });
                }
            }
            Some("content_block_delta") => {
                let Some(delta) = value.get("delta") else {
                    return;
                };
                match delta.get("type").and_then(Value::as_str) {
                    Some("text_delta") => {
                        if let Some(text) = delta_string(delta.get("text")) {
                            events.push(ChatStreamEvent::Delta { text });
                        }
                    }
                    Some("thinking_delta") => {
                        if let Some(text) = delta_string(delta.get("thinking")) {
                            events.push(ChatStreamEvent::ThinkingDelta { text });
                        }
                    }
                    Some("input_json_delta") => {
                        let index =
                            value.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                        if let Some(partial) = delta.get("partial_json").and_then(Value::as_str) {
                            let pending = self.tool_calls.entry(index).or_default();
                            pending.arguments.push_str(partial);
                            events.push(ChatStreamEvent::ToolCallArgumentsDelta {
                                id: pending.id.clone(),
                                delta: partial.to_owned(),
                            });
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

impl ProviderStreamParser for ProtocolStreamParser {
    fn failure(&self) -> Option<crate::providers::inference::ProviderHttpError> {
        self.failure.clone()
    }

    fn is_complete(&self) -> bool {
        self.complete || self.failed
    }

    fn push(&mut self, chunk: &str) -> anyhow::Result<Vec<ChatStreamEvent>> {
        if self.is_complete() {
            return Ok(Vec::new());
        }
        let mut events = Vec::new();
        self.buffer.push_str(chunk);

        while let Some(position) = self.buffer.find('\n') {
            if position > MAX_STREAM_LINE_BYTES {
                return self.fail(
                    events,
                    anyhow::anyhow!("Provider stream line exceeds {MAX_STREAM_LINE_BYTES} bytes."),
                );
            }
            let mut line = self.buffer[..position].to_owned();
            self.buffer.drain(..=position);
            if line.ends_with('\r') {
                line.pop();
            }
            match self.handle_line(&line) {
                Ok(parsed) => events.extend(parsed),
                Err(error) => return self.fail(events, error),
            }
            if self.is_complete() {
                self.buffer.clear();
                break;
            }
        }
        // Only the unfinished tail remains here: complete lines were drained above.
        if let Err(error) = ensure_line_bound(&self.buffer) {
            return self.fail(events, error);
        }

        Ok(events)
    }

    fn finish(&mut self) -> anyhow::Result<Vec<ChatStreamEvent>> {
        if self.failed || self.refused {
            return Ok(Vec::new());
        }
        let mut events = Vec::new();
        if !self.buffer.trim().is_empty() {
            let line = std::mem::take(&mut self.buffer);
            match self.handle_line(line.trim_end_matches('\r')) {
                Ok(parsed) => events.extend(parsed),
                Err(error) => return self.fail(events, error),
            }
        }
        match self.handle_line("") {
            Ok(parsed) => events.extend(parsed),
            Err(error) => return self.fail(events, error),
        }

        if matches!(
            self.protocol,
            ModelProtocol::OpenAiCompatible | ModelProtocol::AlibabaChatCompletions
        ) && self
            .tool_calls
            .values()
            .any(|call| call.id.is_empty() || call.name.is_empty())
        {
            return self.fail(
                events,
                anyhow::anyhow!("Provider tool call is missing id or name."),
            );
        }
        match self.replay.finish(self.protocol, &self.tool_calls) {
            Ok(Some(replay)) => events.push(replay),
            Ok(None) => {}
            Err(error) => return self.fail(events, error),
        }
        for pending in std::mem::take(&mut self.tool_calls).into_values() {
            if let Some(mut call) = pending.into_tool_call() {
                normalize_tool_call_arguments(&mut call, &self.tools);
                events.push(ChatStreamEvent::ToolCall { call });
            }
        }

        Ok(events)
    }
}

#[derive(Default)]
pub(super) struct PendingToolCall {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) arguments: String,
    started: bool,
}

impl PendingToolCall {
    fn into_tool_call(self) -> Option<ToolCall> {
        if self.name.is_empty() {
            return None;
        }

        Some(ToolCall {
            id: self.id,
            name: self.name,
            arguments: serde_json::from_str(if self.arguments.is_empty() {
                "{}"
            } else {
                &self.arguments
            })
            .unwrap_or_else(|_| json!({ "raw": self.arguments })),
        })
    }
}

pub(super) fn normalize_tool_call_arguments(call: &mut ToolCall, tools: &[ToolDefinition]) {
    let Some(tool) = tools.iter().find(|tool| tool.name == call.name) else {
        return;
    };
    let Some(arguments) = call.arguments.as_object_mut() else {
        return;
    };
    let Some(properties) = tool.parameters.get("properties").and_then(Value::as_object) else {
        return;
    };

    for (name, schema) in properties {
        let Some(value) = arguments.get_mut(name) else {
            continue;
        };
        normalize_argument_value(value, schema);
    }
}

fn normalize_argument_value(value: &mut Value, schema: &Value) {
    match schema.get("type").and_then(Value::as_str) {
        Some("boolean") => {
            if let Some(text) = value.as_str() {
                match text {
                    "true" => *value = Value::Bool(true),
                    "false" => *value = Value::Bool(false),
                    _ => {}
                }
            }
        }
        Some("integer") => {
            if let Some(text) = value.as_str().and_then(|text| text.parse::<i64>().ok()) {
                *value = Value::Number(text.into());
            }
        }
        Some("number") => {
            if let Some(number) = value
                .as_str()
                .and_then(|text| text.parse::<f64>().ok())
                .and_then(serde_json::Number::from_f64)
            {
                *value = Value::Number(number);
            }
        }
        _ => {}
    }
}

fn delta_string(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(ToOwned::to_owned)
}

pub(super) fn normalize_finish_reason(reason: &str) -> FinishReason {
    match reason {
        "stop" | "end_turn" | "stop_sequence" | "completed" => FinishReason::Stop,
        "length" | "max_tokens" | "max_output_tokens" => FinishReason::Length,
        "function_call" | "tool_calls" | "tool_use" | "toolUse" => FinishReason::ToolCalls,
        "content_filter" => FinishReason::ContentFilter,
        "error" | "failed" | "cancelled" => FinishReason::Error,
        other => FinishReason::Other(other.to_owned()),
    }
}

/// The provider stream parser contract. Adapters own their parser; the lowering
/// module owns the shared wire events.
pub trait ProviderStreamParser: Send {
    /// Typed advice from an accepted stream. Never permission to replay it.
    fn failure(&self) -> Option<crate::providers::inference::ProviderHttpError> {
        None
    }

    /// The actual protocol terminal was received, so the HTTP body can be dropped.
    fn is_complete(&self) -> bool {
        false
    }
    fn push(&mut self, chunk: &str) -> anyhow::Result<Vec<ChatStreamEvent>>;
    fn finish(&mut self) -> anyhow::Result<Vec<ChatStreamEvent>>;
}

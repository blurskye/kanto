//! Gemini SSE decoding shared by API-key and Code Assist transports.
use super::{gemini_output_tokens, gemini_finish_reason, replay};
use crate::providers::{ChatStreamEvent, ToolCall, ProviderStreamParser, protocols::ensure_line_bound};
use serde_json::{json, Value};

#[cfg(test)]
mod tests;

pub(crate) struct GeminiStreamParser {
    wrapped: bool,
    id_prefix: &'static str,
    buffer: String,
    /// Set only when a candidate carried an explicit upstream `finishReason`.
    terminal: bool,
    replay: replay::Capture,
}

impl Default for GeminiStreamParser {
    fn default() -> Self {
        Self { wrapped: false, id_prefix: "gemini-call", buffer: String::new(), terminal: false, replay: Default::default() }
    }
}

impl GeminiStreamParser {
    pub(crate) fn code_assist(id_prefix: &'static str) -> Self {
        Self { wrapped: true, id_prefix, ..Self::default() }
    }

    fn handle_line(&mut self, line: &str) -> anyhow::Result<Vec<ChatStreamEvent>> {
        let Some(data) = line.strip_prefix("data:").map(str::trim) else {
            return Ok(Vec::new());
        };
        if data.is_empty() || data == "[DONE]" {
            return Ok(Vec::new());
        }
        let raw = serde_json::from_str::<Value>(data)?;
        let value = if self.wrapped { raw.get("response").unwrap_or(&raw) } else { &raw };
        let mut events = Vec::new();
        if let Some(usage) = value.get("usageMetadata") {
            events.push(ChatStreamEvent::Usage {
                input_tokens: usage.get("promptTokenCount").and_then(Value::as_u64),
                output_tokens: gemini_output_tokens(usage),
                cache_read_tokens: usage
                    .get("cachedContentTokenCount")
                    .and_then(Value::as_u64),
                cache_write_tokens: None,
            });
        }
        if let Some(parts) = value.pointer("/candidates/0/content/parts").and_then(Value::as_array) {
            self.replay.push(parts)?;
        }
        for part in value
            .pointer("/candidates/0/content/parts")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(text) = part.get("text").and_then(Value::as_str) {
                events.push(if part.get("thought").and_then(Value::as_bool) == Some(true) {
                    ChatStreamEvent::ThinkingDelta {
                        text: text.to_owned(),
                    }
                } else {
                    ChatStreamEvent::Delta {
                        text: text.to_owned(),
                    }
                });
            }
            if let Some(call) = part.get("functionCall") {
                let Some(name) = call.get("name").and_then(Value::as_str) else {
                    continue;
                };
                let id = call
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        format!("{}-{:032x}", self.id_prefix, rand::random::<u128>())
                    });
                events.push(ChatStreamEvent::ToolCall {
                    call: ToolCall {
                        id,
                        name: name.to_owned(),
                        arguments: call.get("args").cloned().unwrap_or_else(|| json!({})),
                    },
                });
            }
        }
        if let Some(reason) = value
            .pointer("/candidates/0/finishReason")
            .and_then(Value::as_str)
        {
            self.terminal = true;
            events.extend(self.replay.finish());
            events.push(ChatStreamEvent::Finish {
                reason: gemini_finish_reason(reason),
            });
        }
        Ok(events)
    }
}

impl ProviderStreamParser for GeminiStreamParser {
    fn push(&mut self, chunk: &str) -> anyhow::Result<Vec<ChatStreamEvent>> {
        self.buffer.push_str(chunk);
        let mut events = Vec::new();
        while let Some(newline) = self.buffer.find('\n') {
            let line = self.buffer[..newline].trim_end_matches('\r').to_owned();
            self.buffer.drain(..=newline);
            events.extend(self.handle_line(&line)?);
        }
        ensure_line_bound(&self.buffer)?;
        Ok(events)
    }

    fn finish(&mut self) -> anyhow::Result<Vec<ChatStreamEvent>> {
        let mut events = if self.buffer.trim().is_empty() {
            Vec::new()
        } else {
            let line = std::mem::take(&mut self.buffer);
            self.handle_line(line.trim_end_matches(['\r', '\n']))?
        };
        // `Done` frames the turn only when the upstream actually sent a
        // `finishReason`. EOF (or a bare `[DONE]` sentinel, which the line
        // handler ignores) must not manufacture completion for a truncated
        // text or functionCall stream.
        if self.terminal {
            events.push(ChatStreamEvent::Done);
        }
        Ok(events)
    }
}


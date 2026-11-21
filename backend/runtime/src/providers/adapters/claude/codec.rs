//! SDK messages become public events; only MCP executes tools.
use super::claude_code::{version_at_least, SERVER, TOOL_PREFIX};
use crate::providers::session::{SessionCompletion, SessionEvent};
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Default)]
struct Block {
    stream: String,
    published: String,
}
pub(super) struct Codec {
    session: String,
    model: String,
    /// Bare names of the tools this run offered on its MCP route.
    offered: BTreeSet<String>,
    initialized: bool,
    current: Option<String>,
    blocks: BTreeMap<(String, u64, bool), Block>,
    seen: BTreeSet<String>,
    assistant_envelopes: BTreeSet<String>,
    envelope_order: VecDeque<String>,
    result_order: VecDeque<String>,
    stream_blocks: BTreeMap<String, Vec<u64>>,
    snapshot_next: BTreeMap<String, usize>,
}
impl Codec {
    pub(super) fn new(session: String, model: String, offered: Vec<String>) -> Self {
        Self {
            session,
            model,
            offered: offered.into_iter().collect(),
            initialized: false,
            current: None,
            blocks: BTreeMap::new(),
            seen: BTreeSet::new(),
            assistant_envelopes: BTreeSet::new(),
            envelope_order: VecDeque::new(),
            result_order: VecDeque::new(),
            stream_blocks: BTreeMap::new(),
            snapshot_next: BTreeMap::new(),
        }
    }
    pub(super) fn initialized(&self) -> bool { self.initialized }
    pub(super) fn session_id(&self) -> &str { &self.session }
    /// Whether `name`, as Claude Code spells it, is a tool this run offered.
    pub(super) fn permits_tool(&self, name: &str) -> bool {
        name.strip_prefix(TOOL_PREFIX).is_some_and(|bare| self.offered.contains(bare))
    }
    /// The bare tool name for a tool use, refusing any tool this run did not offer.
    fn call_name(&self, name: &str) -> Result<String> {
        ensure!(self.permits_tool(name), "SDK attempted an unapproved native or foreign tool.");
        Ok(name[TOOL_PREFIX.len()..].to_owned())
    }
    /// Normalize the same CLI wire envelopes that the official SDK turns into
    /// dataclasses. All validation and event reduction below is shared.
    pub(super) fn receive_cli(&mut self, raw: Value) -> Result<Vec<SessionEvent>> {
        let (kind, data) = match raw["type"].as_str() {
            Some("system") => ("SystemMessage", serde_json::json!({"subtype":raw["subtype"],"data":raw})),
            Some("stream_event") => ("StreamEvent", raw),
            Some("assistant") => ("AssistantMessage", serde_json::json!({
                "content":raw["message"]["content"], "model":raw["message"]["model"],
                "message_id":raw["message"]["id"], "uuid":raw["uuid"], "session_id":raw["session_id"],
                "error":raw["error"], "parent_tool_use_id":raw["parent_tool_use_id"]})),
            Some("result") => ("ResultMessage", raw),
            Some("user") => ("UserMessage", serde_json::json!({"content":raw["message"]["content"], "parent_tool_use_id":raw["parent_tool_use_id"]})),
            Some("rate_limit_event") => return Ok(vec![]),
            _ => anyhow::bail!("Claude Code returned an unexpected message."),
        };
        self.receive(serde_json::json!({"type":"message","kind":kind,"data":data}))
    }
    fn session(&self, value: &Value) -> Result<()> {
        if let Some(id) = value.get("session_id").and_then(Value::as_str) {
            ensure!(id == self.session, "SDK returned a different private session. Resume was refused; start a new chat or restore the original helper data.");
        }
        Ok(())
    }
    pub(super) fn receive(&mut self, frame: Value) -> Result<Vec<SessionEvent>> {
        match frame.get("type").and_then(Value::as_str) {
            Some("opened" | "interrupted") => return Ok(vec![]),
            Some("error") => anyhow::bail!("Official Claude SDK transport failed. Check helper readiness, API-key account and retained session compatibility; no automatic replay was attempted."),
            Some("message") => {},
            _ => anyhow::bail!("Unexpected private SDK transport frame."),
        }
        let data = frame.get("data").context("SDK envelope is missing data.")?;
        self.session(data)?;
        let mut out = vec![];
        match frame.get("kind").and_then(Value::as_str) {
            Some("SystemMessage") => match data["subtype"].as_str() {
                Some("init") => {
                    let init = &data["data"];
                    self.session(init)?;
                    ensure!(init["model"].as_str() == Some(self.model.as_str())
                        && init["claude_code_version"].as_str().is_some_and(|v| version_at_least(v, super::agent_sdk::packaging::CLI_VERSION)),
                        "SDK initialized with a different model/runtime/auth source; no continuation is allowed.");
                    let tools = init["tools"]
                        .as_array()
                        .context("SDK did not report its actual tool surface.")?;
                    ensure!(tools.len() == self.offered.len()
                        && self.offered.iter().all(|name| tools.iter().any(|v| v.as_str() == Some(format!("{TOOL_PREFIX}{name}").as_str()))),
                        "SDK actual tool surface differs from the tools Kanto offered; native tools/delegation must be disabled.");
                    for field in ["skills", "plugins", "agents"] {
                        ensure!(
                            init.get(field)
                                .is_none_or(|v| v.as_array().is_some_and(Vec::is_empty)),
                            "SDK inherited unrelated skills, plugins or agents."
                        );
                    }
                    let servers = init["mcp_servers"]
                        .as_array()
                        .context("SDK MCP initialization is unavailable.")?;
                    ensure!(
                        servers.len() == 1
                            && servers[0]["name"] == SERVER
                            && servers[0]["status"] == "connected",
                        "SDK failed to connect its sole Kanto MCP server."
                    );
                    self.initialized = true;
                    out.push(SessionEvent::Initialized);
                }
                Some("compact_boundary") => out.push(SessionEvent::Compaction {
                    input_tokens: data
                        .pointer("/data/compact_metadata/pre_tokens")
                        .and_then(Value::as_u64),
                }),
                Some("task_started" | "task_progress" | "task_notification") => {
                    anyhow::bail!("SDK native delegation unexpectedly became active.")
                }
                _ => {}
            },
            Some("StreamEvent") => {
                ensure!(
                    self.initialized,
                    "SDK output preceded validated tool initialization."
                );
                ensure!(
                    data["parent_tool_use_id"].is_null(),
                    "SDK native subagent output is unsupported."
                );
                let event = &data["event"];
                match event["type"].as_str() {
                    Some("message_start") => {
                        let message = &event["message"];
                        ensure!(
                            message["model"].as_str().is_none_or(|m| m == self.model),
                            "SDK silently changed the selected model."
                        );
                        let id = message["id"]
                            .as_str()
                            .context("SDK stream has no message identity.")?;
                        if self.current.as_deref() != Some(id) {
                            out.push(SessionEvent::MessageStarted);
                        }
                        self.start_message(id);
                        self.stream_blocks.entry(id.into()).or_default();
                    }
                    Some("content_block_start" | "content_block_delta") => {
                        let id = self
                            .current
                            .clone()
                            .context("SDK block has no current message.")?;
                        let index = event["index"].as_u64().context("SDK block has no index.")?;
                        let block = if event["type"] == "content_block_start" {
                            &event["content_block"]
                        } else {
                            &event["delta"]
                        };
                        if event["type"] == "content_block_start"
                            && matches!(
                                block["type"].as_str(),
                                Some(
                                    "text"
                                        | "thinking"
                                        | "tool_use"
                                        | "tool_result"
                                        | "server_tool_use"
                                        | "advisor_tool_result"
                                )
                            )
                        {
                            let order = self.stream_blocks.entry(id.clone()).or_default();
                            if !order.contains(&index) {
                                order.push(index);
                            }
                        }
                        if let Some(name) = block["name"].as_str() {
                            self.call_name(name)?;
                        }
                        if let Some(text) = block.get("text").and_then(Value::as_str) {
                            self.text(&id, index, text, false, true, &mut out)?;
                        }
                        if let Some(text) = block.get("thinking").and_then(Value::as_str) {
                            self.text(&id, index, text, true, true, &mut out)?;
                        }
                    }
                    _ => {}
                }
            }
            Some("AssistantMessage") => {
                ensure!(
                    self.initialized && data["parent_tool_use_id"].is_null(),
                    "Unvalidated or native-subagent SDK output."
                );
                ensure!(data["error"].is_null(), "Claude SDK reported a model error; inspect the account and session before continuing.");
                ensure!(
                    data["model"].as_str() == Some(self.model.as_str()),
                    "SDK silently changed the selected model."
                );
                let id = data["message_id"]
                    .as_str()
                    .context("SDK assistant output has no stable message identity.")?;
                let uuid = data["uuid"]
                    .as_str()
                    .context("SDK assistant envelope lacks its stable identity.")?;
                if !remember(
                    &mut self.assistant_envelopes,
                    &mut self.envelope_order,
                    uuid,
                ) {
                    return Ok(out);
                }
                if self.current.as_deref() != Some(id) {
                    out.push(SessionEvent::MessageStarted);
                    self.start_message(id);
                }
                let content = data["content"]
                    .as_array()
                    .context("SDK assistant output has no content.")?;
                let cursor = self.snapshot_next.get(id).copied().unwrap_or(0);
                // One-block envelopes advance through the original stream roster;
                // a multi-block complete message addresses positions from zero.
                // Equal text at two positions remains TWO distinct received blocks.
                for (position, block) in content.iter().enumerate() {
                    if let Some(name) = block["name"].as_str() {
                        self.call_name(name)?;
                    }
                    let position = if content.len() == 1 { cursor } else { position };
                    let index = match self.stream_blocks.get(id) {
                        Some(order) if !order.is_empty() => *order
                            .get(position)
                            .context("SDK snapshot block has no corresponding stream identity.")?,
                        _ => u64::try_from(position)?,
                    };
                    if let Some(text) = block["text"].as_str() {
                        self.text(id, index, text, false, false, &mut out)?;
                    }
                    if let Some(text) = block["thinking"].as_str() {
                        self.text(id, index, text, true, false, &mut out)?;
                    }
                }
                self.snapshot_next.insert(
                    id.into(),
                    if content.len() == 1 {
                        cursor.saturating_add(1)
                    } else {
                        content.len()
                    },
                );
                out.push(SessionEvent::MessageCompleted);
            }
            Some("ResultMessage") => {
                ensure!(self.initialized, "SDK ended without validated Kanto tools.");
                let id = data["uuid"]
                    .as_str()
                    .context("SDK terminal lacks its identity.")?;
                ensure!(
                    remember(&mut self.seen, &mut self.result_order, id),
                    "SDK repeated a terminal."
                );
                let success = data["subtype"] == "success"
                    && data["is_error"] == false
                    && data["terminal_reason"] == "completed";
                let code = match data["subtype"].as_str() {
                    Some("success") if success => "completed",
                    Some("error_max_turns") => "sdk_turn_allowance_exhausted",
                    Some("error_max_budget_usd") => "sdk_budget_exceeded",
                    _ => "sdk_terminal_error",
                };
                let usage = &data["usage"];
                out.push(SessionEvent::Completed(SessionCompletion {
                    success,
                    code: code.into(),
                    turns: data["num_turns"]
                        .as_u64()
                        .context("SDK terminal omitted reported turns.")?,
                    input_tokens: usage["input_tokens"].as_u64(),
                    output_tokens: usage["output_tokens"].as_u64(),
                    cache_read_tokens: usage["cache_read_input_tokens"].as_u64(),
                    cache_write_tokens: usage["cache_creation_input_tokens"].as_u64(),
                    estimated_cost_usd: data["total_cost_usd"]
                        .as_f64()
                        .filter(|n| n.is_finite() && *n >= 0.0),
                }));
                self.blocks.clear();
                self.stream_blocks.clear();
                self.snapshot_next.clear();
                self.current = None;
            }
            Some("UserMessage" | "RateLimitEvent") => {}
            Some(
                "TaskStartedMessage"
                | "TaskProgressMessage"
                | "TaskNotificationMessage"
                | "ConversationResetMessage",
            ) => anyhow::bail!("SDK unexpectedly delegated or reset its private context."),
            _ => {}
        }
        Ok(out)
    }
    fn start_message(&mut self, id: &str) {
        if self.current.as_deref() != Some(id) {
            self.blocks.clear();
            self.stream_blocks.clear();
            self.snapshot_next.clear();
            self.current = Some(id.into());
        }
    }
    fn text(
        &mut self,
        id: &str,
        index: u64,
        text: &str,
        reasoning: bool,
        partial: bool,
        out: &mut Vec<SessionEvent>,
    ) -> Result<()> {
        let key = (id.into(), index, reasoning);
        ensure!(
            self.blocks.len() < 16384 || self.blocks.contains_key(&key),
            "Too many SDK output blocks."
        );
        let block = self.blocks.entry(key).or_default();
        ensure!(
            text.len()
                .saturating_add(if partial { block.stream.len() } else { 0 })
                <= 16 * 1024 * 1024,
            "SDK output block exceeded its limit."
        );
        let full = if partial {
            block.stream.push_str(text);
            block.stream.as_str()
        } else {
            text
        };
        if block.published.starts_with(full) {
            return Ok(());
        }
        ensure!(
            full.starts_with(block.published.as_str()),
            "SDK complete output disagrees with its received stream."
        );
        let suffix = full[block.published.len()..].to_owned();
        block.published.push_str(&suffix);
        out.push(if reasoning {
            SessionEvent::Reasoning(suffix)
        } else {
            SessionEvent::Text(suffix)
        });
        Ok(())
    }
}
// Keep recent identities for duplicate detection, not a second transcript.
fn remember(seen: &mut BTreeSet<String>, order: &mut VecDeque<String>, id: &str) -> bool {
    if !seen.insert(id.into()) {
        return false;
    }
    order.push_back(id.into());
    if order.len() > 1024 {
        if let Some(old) = order.pop_front() {
            seen.remove(&old);
        }
    }
    true
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn shared_codec_reads_cli_transcript_with_text_and_tool_calls() {
        let mut codec = Codec::new("private-session".into(), "exact-model".into(), vec!["exec".into()]);
        let mut text = String::new();
        let mut calls = 0;
        for line in include_str!("transcript.jsonl").lines() {
            let frame: Value = serde_json::from_str(line).unwrap();
            if frame["type"] == "assistant" && frame["message"]["content"][0]["type"] == "tool_use" { calls += 1; }
            for event in codec.receive_cli(frame).unwrap() {
                if let SessionEvent::Text(value) = event { text.push_str(&value); }
            }
        }
        assert_eq!(text, "Hello 世界");
        assert_eq!(calls, 1);
        assert!(codec.receive_cli(json!({"type":"assistant","uuid":"foreign","session_id":"private-session","message":{"id":"foreign","model":"exact-model","content":[{"type":"tool_use","name":"Bash","id":"bad","input":{}}]}})).is_err());
    }
    #[test]
    fn offered_names_lose_the_harness_prefix_and_nothing_else_is_admitted() {
        let codec = Codec::new("private-session".into(), "exact-model".into(), vec!["exec".into(), "file_read".into()]);
        assert_eq!(codec.call_name("mcp__harness__exec").unwrap(), "exec");
        assert_eq!(codec.call_name("mcp__harness__file_read").unwrap(), "file_read");
        assert!(codec.call_name("mcp__harness__file_write").is_err(), "not offered by this run");
        assert!(codec.call_name("mcp__kanto__exec").is_err(), "the old server name is gone");
        assert!(codec.call_name("exec").is_err(), "an unprefixed name is not a Claude tool use");
    }
    #[tokio::test]
    async fn exec_through_the_claude_codec_renders_like_a_direct_provider() {
        use crate::tools::presentation::presentation;
        use kanto_contracts::providers::wire::ToolCall;
        let codec = initialized();
        let arguments = json!({"code":"await tools.search('file')"});
        let through_claude = ToolCall {
            id: "tool-9".into(),
            name: codec.call_name("mcp__harness__exec").unwrap(),
            arguments: arguments.clone(),
        };
        let direct = ToolCall { id: "tool-9".into(), name: "exec".into(), arguments };
        assert_eq!(through_claude, direct);
        assert_eq!(presentation(&through_claude).await, presentation(&direct).await);
    }
    fn envelope(kind: &str, data: Value) -> Value {
        json!({"type":"message","kind":kind,"data":data})
    }
    fn initialized() -> Codec {
        let mut codec = Codec::new("private-session".into(), "exact-model".into(), vec!["exec".into()]);
        codec.receive(envelope("SystemMessage", json!({"subtype":"init","data":{
            "session_id":"private-session","model":"exact-model","apiKeySource":"ANTHROPIC_API_KEY",
            "claude_code_version":"2.1.301","tools":["mcp__harness__exec"],
            "skills":[],"plugins":[],"agents":[],"mcp_servers":[{"name":"harness","status":"connected"}]
        }}))).unwrap();
        codec
    }
    fn stream(event: Value) -> Value {
        envelope(
            "StreamEvent",
            json!({"session_id":"private-session","event":event,"parent_tool_use_id":null}),
        )
    }
    #[test]
    fn sdk_block_snapshots_preserve_unicode_reasoning_and_text_without_replaying_tools_or_duplicates(
    ) {
        let mut codec = initialized();
        let mut text = String::new();
        let mut reasoning = String::new();
        for message in ["first", "second"] {
            let frames = [
                stream(
                    json!({"type":"message_start","message":{"id":message,"model":"exact-model"}}),
                ),
                stream(
                    json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"考える e\u{301} 👩‍💻\r\n"}}),
                ),
                stream(
                    json!({"type":"content_block_start","index":1,"content_block":{"type":"text","text":"回答"}}),
                ),
                stream(
                    json!({"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"\nfull"}}),
                ),
                // Pinned SDK dataclasses omit block type and the original stream
                // index. The text-only envelope's index zero is stream index one.
                envelope(
                    "AssistantMessage",
                    json!({"uuid":format!("{message}-thinking"),"message_id":message,"model":"exact-model","content":[{"thinking":"考える e\u{301} 👩‍💻\r\n","signature":"PRIVATE"}]}),
                ),
                envelope(
                    "AssistantMessage",
                    json!({"uuid":format!("{message}-text"),"message_id":message,"model":"exact-model","content":[{"text":"回答\nfull"}]}),
                ),
                stream(
                    json!({"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"sdk-tool","name":"mcp__harness__exec"}}),
                ),
                envelope(
                    "AssistantMessage",
                    json!({"uuid":format!("{message}-tool"),"message_id":message,"model":"exact-model","content":[{"id":"sdk-tool","name":"mcp__harness__exec","input":{"code":"await tools.search('x')"}}]}),
                ),
                envelope(
                    "UserMessage",
                    json!({"content":[{"tool_use_id":"sdk-tool","content":"SDK TOOL OBSERVATION"}]}),
                ),
            ];
            for frame in frames {
                for event in codec.receive(frame).unwrap() {
                    match event {
                        SessionEvent::Text(delta) => text.push_str(&delta),
                        SessionEvent::Reasoning(delta) => reasoning.push_str(&delta),
                        _ => {}
                    }
                }
            }
        }
        assert_eq!(text, "回答\nfull回答\nfull");
        assert_eq!(reasoning, "考える e\u{301} 👩‍💻\r\n考える e\u{301} 👩‍💻\r\n");
    }
    #[test]
    fn foreign_tools_model_substitution_and_nonterminal_results_are_refused() {
        let mut codec = initialized();
        codec
            .receive(stream(
                json!({"type":"message_start","message":{"id":"m","model":"exact-model"}}),
            ))
            .unwrap();
        assert!(codec.receive(stream(json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","name":"Bash"}}))).is_err());
        assert!(codec
            .receive(stream(
                json!({"type":"message_start","message":{"id":"other","model":"fallback-model"}})
            ))
            .is_err());
        let events = codec.receive(envelope("ResultMessage",json!({"session_id":"private-session","uuid":"result","subtype":"success","is_error":false,"num_turns":3,"terminal_reason":"aborted_tools","result":"MUST NOT BECOME PUBLIC TEXT","total_cost_usd":0.001}))).unwrap();
        assert!(
            matches!(events.as_slice(), [SessionEvent::Completed(result)] if !result.success && result.turns == 3)
        );
    }
    #[test]
    fn completed_queries_retire_text_and_bound_identity_memory() {
        let mut codec = initialized();
        for query in 0..9000 {
            let frame = envelope(
                "AssistantMessage",
                json!({"uuid":format!("a{query}"),"message_id":format!("m{query}"),"model":"exact-model","content":[{"text":"hello"}]}),
            );
            let events = codec.receive(frame.clone()).unwrap();
            assert!(
                matches!(&events[..], [SessionEvent::MessageStarted, SessionEvent::Text(text), SessionEvent::MessageCompleted] if text == "hello")
            );
            assert!(codec.receive(frame).unwrap().is_empty());
            codec.receive(envelope("ResultMessage", json!({"uuid":format!("r{query}"),"subtype":"success","is_error":false,"num_turns":1,"terminal_reason":"completed"}))).unwrap();
            assert!(
                codec.blocks.is_empty()
                    && codec.stream_blocks.is_empty()
                    && codec.snapshot_next.is_empty()
            );
            assert!(codec.assistant_envelopes.len() <= 1024 && codec.seen.len() <= 1024);
        }
    }
    #[test]
    fn distinct_complete_blocks_with_equal_text_are_not_content_deduplicated() {
        let mut codec = initialized();
        let mut text = String::new();
        // The official runtime may emit one complete envelope per block even
        // when no partial stream was received. Only the envelope UUID replays.
        for (uuid, content) in [
            ("one", "echo"),
            ("two", "echo"),
            ("three", "echo longer"),
            ("three", "echo longer"),
        ] {
            for event in codec.receive(envelope("AssistantMessage", json!({"uuid":uuid,"message_id":"m","model":"exact-model","content":[{"text":content}]}))).unwrap() {
                if let SessionEvent::Text(delta) = event { text.push_str(&delta); }
            }
        }
        assert_eq!(text, "echoechoecho longer");
    }
}

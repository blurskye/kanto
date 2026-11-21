//! A subagent conversation has its own reader; the main chat and its draft stay untouched.
use super::{Scope, Stamp};
use crate::{
    features::conversations::state::{chat_message_from_store, ChatMessage, MessageRole},
    models::AppState,
};
use dioxus::prelude::*;
use kanto_client::{
    connection::{ClientError, RunEvents, RunSubmissionConnection, RuntimeConnection},
    conversations::ConversationConnection,
};
use kanto_frontend_shared::conversations::{
    replay::{unsettled_replay, ReplayWindow},
    run_projection::{MessageRole as LiveRole, RunProjection},
};

struct ConversationState {
    saved: Vec<ChatMessage>,
    live: RunProjection,
    error: Option<ClientError>,
    loaded: bool,
}
impl ConversationState {
    fn new(chat: i64, saved: Vec<ChatMessage>) -> Self {
        let mut live = RunProjection::new(chat);
        for message in &saved {
            if let Some(tool) = &message.tool {
                live.restore_tool(tool.clone(), message.content.clone(), true);
            }
        }
        Self {
            saved,
            live,
            error: None,
            loaded: true,
        }
    }

    fn messages(&self) -> Vec<ChatMessage> {
        let mut messages = self.saved.clone();
        let next = messages.iter().map(|m| m.id).max().unwrap_or(0) + 1;
        for (index, row) in self.live.messages.iter().enumerate() {
            let existing = row.tool.as_ref().and_then(|tool| {
                messages.iter().position(|message| {
                    message
                        .tool
                        .as_ref()
                        .is_some_and(|saved| saved.id == tool.id)
                })
            });
            let message = ChatMessage {
                id: existing.map_or(next + index, |at| messages[at].id),
                role: match row.role {
                    LiveRole::Thinking => MessageRole::Thinking,
                    LiveRole::Assistant => MessageRole::Assistant,
                    LiveRole::Tool => MessageRole::Tool,
                },
                content: row.content.clone(),
                tool: row.tool.clone(),
                persisted: row.persisted,
                plan_request: false,
                attachments: Vec::new(),
            };
            if let Some(at) = existing {
                messages[at] = message;
            } else {
                messages.push(message);
            }
        }
        messages
    }
}

#[component]
pub(super) fn Conversation(
    app: Signal<AppState>,
    scope: Scope,
    chat: i64,
    active: bool,
) -> Element {
    let identity = use_memo(move || Stamp::capture(&app.read()));
    let mut retry = use_signal(|| 0_u64);
    let mut state = use_signal(move || ConversationState {
        saved: Vec::new(),
        live: RunProjection::new(chat),
        error: None,
        loaded: false,
    });
    let _reader = use_resource(use_reactive!(|(active, chat, scope)| {
        let stamp = identity();
        let _ = retry();
        let source = crate::features::run_view::capture(app);
        async move {
            if !active || chat <= 0 || !scope.current(&app.peek()) {
                return;
            }
            loop {
                let result = async {
                    source.revalidate().await?;
                    let run = source.endpoint()?.active_run(chat).await?;
                    let through = run
                        .as_ref()
                        .map_or(i64::MAX, |run| run.transcript_message_id);
                    let saved = source.endpoint()?.load_chat(chat).await?;
                    source.revalidate().await?;
                    if !stamp.current(&app.peek()) {
                        return Err(ClientError::StaleContext);
                    }
                    if saved.iter().any(|message| message.chat_id != chat) {
                        return Err(ClientError::InvalidResponse);
                    }
                    state.set(ConversationState::new(
                        chat,
                        saved
                            .into_iter()
                            .filter(|message| message.id <= through)
                            .map(chat_message_from_store)
                            .collect(),
                    ));
                    let Some(run) = run else {
                        return Ok(());
                    };
                    if run.chat_id != chat {
                        return Err(ClientError::InvalidResponse);
                    }
                    let mut stream = source
                        .endpoint()?
                        .subscribe_run(&run.run_id, run.replay_after)
                        .await?;
                    let mut cursor = run.replay_after;
                    let mut replay = ReplayWindow::default();
                    let mut replaying = run.snapshot_sequence > cursor;
                    let mut checked_at = std::time::Instant::now();
                    while let Some(frame) = stream.next().await? {
                        if !source.current() || !stamp.current(&app.peek()) {
                            return Err(ClientError::StaleContext);
                        }
                        if checked_at.elapsed() >= std::time::Duration::from_secs(2) {
                            source.revalidate().await?;
                            checked_at = std::time::Instant::now();
                        }
                        if cursor.checked_add(1) != Some(frame.sequence) {
                            return Err(ClientError::InvalidResponse);
                        }
                        cursor = frame.sequence;
                        if replaying {
                            replay
                                .push(frame)
                                .map_err(|_| ClientError::ResponseTooLarge)?;
                            if cursor < run.snapshot_sequence {
                                continue;
                            }
                            let events = std::mem::take(&mut replay)
                                .into_frames()
                                .into_iter()
                                .map(|frame| frame.event)
                                .collect::<Vec<_>>();
                            let mut state = state.write();
                            for event in unsettled_replay(&events) {
                                state.live.apply(&event);
                            }
                            replaying = false;
                        } else {
                            state.write().live.apply(&frame.event);
                        }
                        if state.peek().live.ending.is_some() {
                            return Ok(());
                        }
                    }
                    Err(ClientError::Offline)
                }
                .await;
                if !source.current() || !stamp.current(&app.peek()) {
                    return;
                }
                if let Err(error) = &result {
                    state.write().error = Some(error.clone());
                }
                if matches!(result, Err(ref error) if *error != ClientError::Offline) {
                    return;
                }
                futures_timer::Delay::new(std::time::Duration::from_secs(2)).await;
            }
        }
    }));
    let shown = state.read();
    let messages = shown.messages();
    rsx! {
        section { class: "kanto-subagent-conversation", aria_label: "Subagent conversation",
            if !shown.loaded { p { class: "kanto-workspace-meta", role: "status", "Loading conversation…" } }
            if let Some(error) = &shown.error {
                p { class: "kanto-workspace-error", role: "alert", "Conversation unavailable: {error}" }
                button { r#type: "button", class: "kanto-workspace-text-button", onclick: move |_| retry += 1, "Reconnect conversation" }
            }
            for message in messages {
                ConversationMessage { key: "{message.id}", message }
            }
            if let Some(error) = shown.live.error.as_deref().or(shown.live.terminal_message.as_deref()) {
                p { class: "kanto-workspace-error", "{error}" }
            }
            if shown.loaded && shown.saved.is_empty() && shown.live.messages.is_empty() {
                p { class: "kanto-workspace-meta", "No messages yet." }
            }
        }
    }
}

#[component]
fn ConversationMessage(message: ChatMessage) -> Element {
    use crate::features::conversations::transcript::Markdown;
    let role = match message.role {
        MessageRole::User => "user",
        MessageRole::Thinking => "thinking",
        MessageRole::Error => "error",
        MessageRole::Tool => "tool",
        MessageRole::Compaction => "compaction",
        MessageRole::Assistant => "assistant",
    };
    rsx! {
        article { class: "kanto-subagent-message", "data-role": role,
            match message.role {
                MessageRole::Thinking => rsx! {
                    details { summary { "Thought" }
                        Markdown { content: message.content, class: "kanto-subagent-prose" }
                    }
                },
                MessageRole::Tool => rsx! {
                    if let Some(tool) = message.tool {
                        details { class: "kanto-subagent-tool",
                            summary { "{tool.title}" }
                            crate::features::tool_message::ToolDetails { tool, epoch: 0 }
                        }
                    }
                },
                MessageRole::User => rsx! {
                    p { class: "kanto-subagent-request", "{message.content}" }
                },
                _ => rsx! { Markdown { content: message.content, class: "kanto-subagent-prose" } },
            }
            if !message.attachments.is_empty() {
                p { class: "kanto-workspace-meta", "Open the conversation to view its attachments." }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_contracts::runs::AgentEvent;

    #[test]
    fn live_answers_and_reasoning_keep_all_received_text() {
        let mut state = ConversationState::new(7, Vec::new());
        for _ in 0..2000 {
            state.live.apply(&AgentEvent::ThinkingDelta {
                text: "研究🙂".into(),
            });
        }
        state.live.apply(&AgentEvent::ThinkingCompleted);
        state.live.apply(&AgentEvent::AssistantDelta {
            text: "Answer".into(),
        });
        state.live.apply(&AgentEvent::AssistantMessageCompleted);
        let messages = state.messages();
        assert_eq!(messages[0].content, "研究🙂".repeat(2000));
        assert_eq!(messages[1].content, "Answer");
        assert_eq!(messages[0].role, MessageRole::Thinking);
        assert_eq!(messages[1].role, MessageRole::Assistant);
    }

    #[test]
    fn live_tool_result_updates_the_saved_call_without_duplicate_rows() {
        let saved = chat_message_from_store(
            serde_json::from_value(serde_json::json!({
                "id": 5, "chat_id": 7, "role": "tool", "content": "before",
                "tool_name": "file_read", "tool_title": "Read", "tool_success": null,
                "provider_payload_json": "{\"tool_call_id\":\"call-1\"}"
            }))
            .unwrap(),
        );
        let mut state = ConversationState::new(7, vec![saved]);
        state.live.apply(&AgentEvent::ToolResult {
            call_id: "call-1".into(),
            name: "file_read".into(),
            target: None,
            presentation_json: None,
            output: "完整\r\n\tTAIL".into(),
            ok: true,
            outcome: Some(kanto_contracts::runs::ToolOutcome::Success),
            duration_ms: Some(4),
        });
        let messages = state.messages();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].id, 5);
        assert_eq!(messages[0].tool.as_ref().unwrap().details, "完整\r\n\tTAIL");
    }

    #[test]
    fn conversation_keeps_full_answers_reasoning_and_errors() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                for (id, role, content) in [
                    (1, MessageRole::User, "Check <source>".to_owned()),
                    (2, MessageRole::Thinking, format!("{}reasoning end", "long ".repeat(2000))),
                    (3, MessageRole::Assistant, format!("{}answer end", "text ".repeat(2000))),
                    (4, MessageRole::Error, "Exact failure".to_owned()),
                ] {
                    ConversationMessage { message: ChatMessage {
                        id, role, content, plan_request: false, tool: None, persisted: true, attachments: Vec::new(),
                    } }
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        for text in [
            "Check &#60;source&#62;",
            "reasoning end",
            "answer end",
            "Exact failure",
            "data-role=\"error\"",
        ] {
            assert!(html.contains(text), "Missing {text}");
        }
        assert!(!html.contains("<source>"));
    }
}

//! Conversation view state: transcript rows, tool presentation, composer
//! draft/upload retention and the sidebar chat projection.
use kanto_contracts::conversations::sessions::{StoredChatSummary, StoredMessage};
pub(crate) use kanto_frontend_shared::conversations::run_projection::{
    ToolCall as ToolCallDisplay, ToolStatus,
};

// Durable terminal meaning is shared with the terminal frontend (R7); this
// module only stores the graph's last observed ending per chat.
pub(crate) use kanto_frontend_shared::conversations::ending::RunEnding;
pub(crate) use kanto_frontend_shared::conversations::stored_tool::{
    stored_tool_call, stored_tool_status,
};

#[derive(Clone, PartialEq)]
pub(crate) struct ChatState {
    pub(crate) history: crate::features::conversations::history::History,
    pub(crate) developer_revision: u64,
    pub(crate) goal: Option<kanto_contracts::conversations::ChatGoal>,
    pub(crate) goal_pending: Option<(usize, u64)>,
    pub(crate) goal_status: Option<(usize, Result<String, String>)>,
    pub(crate) input: String,
    pub(crate) queue: super::queue::Queue,
    pub(crate) draft_activity: crate::features::draft::Activity,
    pub(crate) messages: Vec<ChatMessage>,
    pub(crate) next_message_id: usize,
    pub(crate) selected_chat: usize,
    pub(crate) loading_chat: bool,
    pub(crate) pending_run_chat_id: Option<i64>,
    /// Chat, exact run, and (elapsed on the machine, local monotonic sample time).
    pub(crate) activity_run: Option<(i64, String, Option<(u64, f64)>)>,
    pub(crate) active_run_plan: bool,
    pub(crate) last_run_ending: Option<(i64, RunEnding)>,
    /// Exact chat and run that delivered a retryable failure on the live stream.
    /// Used until the canonical transcript has the failure notice.
    pub(crate) live_failed_run: Option<(i64, String)>,
    pub(crate) pending_submission: Option<crate::features::draft::Edit>,
    pub(crate) conversation_pending: bool,
    pub(crate) submission_notice: Option<String>,
    pub(crate) run_activity: Option<String>,
    pub(crate) activity_retry: Option<(i64, super::transcript::run_notice::Retry)>,
    pub(crate) pinned_project_id: Option<usize>,
    pub(crate) attachments: Vec<kanto_contracts::attachments::StoredAttachment>,
    pub(crate) attachment_uploads: usize,
    pub(crate) attachment_error: Option<String>,
    pub(crate) attachment_epoch: u64,
    pub(crate) context_usage: Option<kanto_contracts::conversations::sessions::ChatContextUsage>,
    /// Composer behavior effective for this machine/device. Device overrides in
    /// `features::appearance` take precedence when present.
    pub(crate) composer_motion: bool,
    pub(crate) composer_stick_to_bottom: bool,
    /// How tool calls show (the saved choice, or a session cycle of it).
    pub(crate) tool_calls: kanto_contracts::device_preferences::ToolCallView,
    /// How a codemode script's calls show (the saved choice).
    pub(crate) codemode_calls: kanto_contracts::device_preferences::CodemodeCallView,
    /// Folded runs the user opened, by the id of their first message.
    pub(crate) opened_tool_runs: std::collections::BTreeSet<usize>,
    /// Calls the user opened or closed one by one, by message id and the toggle epoch they were set in.
    pub(crate) tool_overrides: std::collections::BTreeMap<usize, (u64, bool)>,
    pub(crate) tool_toggle_epoch: u64,
    /// How received thinking is shown (the saved choice, or a session toggle of it).
    pub(crate) thinking: kanto_contracts::device_preferences::ThinkingView,
    /// The worktree the next send works in (a path inside the project); None is the project folder.
    pub(crate) worktree: Option<String>,
    /// The chat and project that `worktree` was picked for.
    pub(crate) worktree_for: Option<(usize, Option<String>)>,
    /// A send failed because this (provider, model) is gone; the composer asks for another model.
    pub(crate) model_unavailable: Option<(String, String)>,
}

impl Default for ChatState {
    fn default() -> Self {
        Self {
            goal: None,
            goal_pending: None,
            goal_status: None,
            input: String::new(),
            queue: Default::default(),
            draft_activity: Default::default(),
            history: Default::default(),
            developer_revision: 0,
            messages: Vec::new(),
            next_message_id: 1,
            selected_chat: 0,
            loading_chat: false,
            pending_run_chat_id: None,
            activity_run: None,
            active_run_plan: false,
            last_run_ending: None,
            live_failed_run: None,
            pending_submission: None,
            conversation_pending: false,
            submission_notice: None,
            run_activity: None,
            activity_retry: None,
            pinned_project_id: None,
            attachments: Vec::new(),
            attachment_uploads: 0,
            attachment_error: None,
            attachment_epoch: 0,
            context_usage: None,
            composer_motion: true,
            composer_stick_to_bottom: false,
            tool_calls: Default::default(),
            codemode_calls: Default::default(),
            opened_tool_runs: Default::default(),
            tool_overrides: Default::default(),
            tool_toggle_epoch: 0,
            thinking: Default::default(),
            worktree: None,
            worktree_for: None,
            model_unavailable: None,
        }
    }
}

impl ChatState {
    pub(crate) fn clear_attachments(&mut self) {
        self.attachments.clear();
        self.attachment_uploads = 0;
        self.attachment_error = None;
        self.attachment_epoch = self.attachment_epoch.wrapping_add(1);
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct ChatMessage {
    pub(crate) attachments: Vec<kanto_contracts::attachments::StoredAttachment>,
    pub(crate) id: usize,
    pub(crate) role: MessageRole,
    pub(crate) content: String,
    pub(crate) plan_request: bool,
    pub(crate) tool: Option<ToolCallDisplay>,
    pub(crate) persisted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum MessageRole {
    Compaction,
    Assistant,
    /// A failed run's saved note. Shown as an error, never as a reply.
    Error,
    Thinking,
    Tool,
    User,
}

#[derive(Clone, PartialEq)]
pub(crate) struct SidebarChat {
    pub(crate) id: usize,
    pub(crate) title: String,
    pub(crate) project_id: Option<usize>,
}

pub(crate) fn sidebar_chat_from_store(chat: StoredChatSummary) -> SidebarChat {
    SidebarChat {
        id: chat.id as usize,
        title: chat.title,
        project_id: chat.project_id.map(|id| id as usize),
    }
}

pub(crate) fn chat_message_from_store(message: StoredMessage) -> ChatMessage {
    let tool_call_id = message
        .provider_payload_json
        .as_deref()
        .and_then(|value| serde_json::from_str::<serde_json::Value>(value).ok())
        .and_then(|value| {
            value
                .get("tool_call_id")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        });
    let plan_request =
        message.role == "user" && message.tool_title.as_deref() == Some("Plan request");
    let role = match message.role.as_str() {
        "user" => MessageRole::User,
        "thinking" => MessageRole::Thinking,
        "tool" => MessageRole::Tool,
        "compaction" => MessageRole::Compaction,
        "error" => MessageRole::Error,
        _ => MessageRole::Assistant,
    };
    let compaction_label = (role == MessageRole::Compaction).then(|| {
        message
            .tool_title
            .clone()
            .unwrap_or_else(|| "Compaction summary".into())
    });
    let tool = (role == MessageRole::Tool).then(|| stored_tool_call(&message, tool_call_id));

    ChatMessage {
        attachments: message.attachments,
        id: message.id as usize,
        role,
        content: compaction_label.unwrap_or(message.content),
        plan_request,
        tool,
        persisted: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearing_attachments_invalidates_in_flight_uploads() {
        let mut chat = ChatState::default();
        chat.attachments
            .push(kanto_contracts::attachments::StoredAttachment {
                id: "att-1".into(),
                name: "notes.txt".into(),
                content_type: "text/plain".into(),
                size: 12,
            });
        chat.attachment_uploads = 2;
        chat.attachment_error = Some("upload failed".into());

        chat.clear_attachments();

        assert!(chat.attachments.is_empty());
        assert_eq!(chat.attachment_uploads, 0);
        assert_eq!(chat.attachment_error, None);
        assert_eq!(chat.attachment_epoch, 1);
    }

    #[test]
    fn stored_tools_require_explicit_settlement_and_preserve_exact_output() {
        let output = "未知🙂\r\n\tTAIL\n";
        for (success, expected) in [
            (None, ToolStatus::Unknown),
            (Some(true), ToolStatus::Succeeded),
            (Some(false), ToolStatus::Failed),
        ] {
            for name in ["file_read", "command_run"] {
                let message: StoredMessage = serde_json::from_value(serde_json::json!({
                    "id": 7, "chat_id": 3, "role": "tool", "content": output,
                    "tool_name": name, "tool_success": success
                }))
                .unwrap();
                let projected = chat_message_from_store(message);
                assert_eq!(projected.content, output);
                let tool = projected.tool.unwrap();
                assert_eq!(tool.status, expected);
                assert_eq!(tool.details, output);
                assert_eq!(tool.success, success.unwrap_or(false));
            }
        }
    }

    #[test]
    fn sidebar_chat_projection_keeps_store_identity_and_project() {
        let chat = sidebar_chat_from_store(StoredChatSummary {
            id: 7,
            title: "Thread seven".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            seen_through: None,
            last_message_id: None,
            project_id: Some(3),
            bot_ids: Vec::new(),
            limited: false,
            resets_at: None,
            stop: None,
        });
        assert_eq!(chat.id, 7);
        assert_eq!(chat.title, "Thread seven");
        assert_eq!(chat.project_id, Some(3));
    }
}

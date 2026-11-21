//! Conversation projections and persisted selection intent, independent of transport/storage.
use crate::providers::ThinkingVariant;
use serde::{Deserialize, Serialize};
/// Metadata-only organization; neither a directory grant nor runtime selection.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatProjectChange {
    pub chat_id: i64,
    pub project_id: Option<i64>,
    pub expected_project_id: Option<i64>,
}
impl ChatProjectChange {
    pub fn valid(&self) -> bool {
        self.chat_id > 0
            && self.project_id.is_none_or(|id| id > 0)
            && self.expected_project_id.is_none_or(|id| id > 0)
    }
}

/// Move one chat before another in the captured sidebar snapshot. None means last.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredChatSummary {
    pub id: i64,
    pub title: String,
    pub updated_at: String,
    /// No mark means the chat is treated as seen.
    pub seen_through: Option<i64>,
    pub last_message_id: Option<i64>,
    #[serde(default)]
    pub project_id: Option<i64>,
    /// The bots in this chat, in order. The first one leads and answers a message that
    /// mentions nobody. Empty for a plain chat.
    #[serde(default)]
    pub bot_ids: Vec<String>,
    /// The latest run stopped at a usage limit.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub limited: bool,
    /// Unix seconds, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<crate::runs::RunStop>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MarkChatSeen {
    pub through: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChatContextUsage {
    pub chat_id: i64,
    pub provider_id: String,
    pub model_id: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    #[serde(default)]
    pub context_window: Option<u64>,
    #[serde(default)]
    pub input_cost: Option<f64>,
    #[serde(default)]
    pub output_cost: Option<f64>,
    #[serde(default)]
    pub cache_read_cost: Option<f64>,
    #[serde(default)]
    pub cache_write_cost: Option<f64>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatRuntimeSelection {
    /// Next-send preference projection, not historical run authority. Other
    /// runtime-selection saves never modify this field; use ChatAccessChoice.
    #[serde(default)]
    pub access_scope: Option<crate::runs::access::AccessScope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_selection: Option<crate::providers::pools::ModelSelection>,
    /// The chat's worktree inside the project; None is the project folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    pub chat_id: i64,
    pub agent_id: String,
    pub provider_id: String,
    pub model_id: String,
    pub thinking_variant: ThinkingVariant,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DefaultRuntimeSelection {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_selection: Option<crate::providers::pools::ModelSelection>,
    pub agent_id: String,
    pub provider_id: String,
    pub model_id: String,
    pub thinking_variant: ThinkingVariant,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredMessage {
    #[serde(default)]
    pub steered: bool,
    /// Submitted files in selection order; bytes remain behind attachment authorization.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<crate::attachments::StoredAttachment>,
    pub id: i64,
    pub chat_id: i64,
    pub role: String,
    pub content: String,
    #[serde(default)]
    pub tool_name: Option<String>,
    #[serde(default)]
    pub tool_title: Option<String>,
    #[serde(default)]
    pub tool_target: Option<String>,
    #[serde(default)]
    pub tool_success: Option<bool>,
    #[serde(default)]
    pub tool_presentation_json: Option<String>,
    #[serde(default)]
    pub provider_payload_json: Option<String>,
    /// The bot that wrote this reply, set on rows a bot's run produced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_id: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredProject {
    pub id: i64,
    pub title: String,
    #[serde(default)]
    pub location: Option<String>,
}

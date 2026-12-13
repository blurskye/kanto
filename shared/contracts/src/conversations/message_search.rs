//! Literal substring search over visible conversation messages.
use serde::{Deserialize, Serialize};

pub const MAX_MESSAGE_QUERY_BYTES: usize = 512;
pub const MAX_MESSAGE_SNIPPET_CHARS: usize = 80;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageSearchRequest {
    /// Literal text. Queries shorter than three folded scalars search the
    /// newest 256 indexed messages. An index backfill can return partial results.
    pub query: String,
    pub limit: u16,
    /// Maximum hits from any one chat across the whole result set.
    #[serde(default = "default_per_chat")]
    pub per_chat: u16,
    pub after: Option<MessageSearchCursor>,
}

fn default_per_chat() -> u16 {
    2
}

impl MessageSearchRequest {
    pub fn valid(&self) -> bool {
        self.query.len() <= MAX_MESSAGE_QUERY_BYTES
            && (1..=100).contains(&self.limit)
            && (1..=100).contains(&self.per_chat)
            && self.after.is_none_or(|cursor| cursor.message_id > 0)
    }
}

/// Use with the same query and per-chat cap. Older messages have smaller keys;
/// a missing timestamp (legacy data) sorts before any valid timestamp.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct MessageSearchCursor {
    /// Unix seconds.
    pub created_at: Option<i64>,
    pub message_id: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageSearchPage {
    pub hits: Vec<MessageSearchHit>,
    pub next: Option<MessageSearchCursor>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageSearchHit {
    pub chat_id: i64,
    pub chat_title: String,
    pub message_id: i64,
    pub role: MessageSearchRole,
    /// Unix seconds; absent if the stored timestamp cannot be parsed.
    pub created_at: Option<i64>,
    pub snippet: String,
    pub matches: Vec<MessageMatchRange>,
}

impl MessageSearchHit {
    pub fn cursor(&self) -> MessageSearchCursor {
        MessageSearchCursor {
            created_at: self.created_at,
            message_id: self.message_id,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageSearchRole {
    User,
    Assistant,
}

/// Zero-based, half-open Unicode scalar offsets into the returned snippet,
/// including any leading ellipsis. These are neither byte nor UTF-16 offsets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageMatchRange {
    pub start: u32,
    pub end: u32,
}

//! Bounded server-side chat browsing. Cursors follow the persisted sidebar order.
use super::sessions::StoredChatSummary;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChatGroup {
    #[default]
    All,
    Unassigned,
    Project(i64),
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatCursor {
    pub bucket: i64,
    pub position: i64,
    pub updated_at: String,
    pub id: i64,
    pub revision: i64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatPageRequest {
    pub group: ChatGroup,
    pub query: String,
    pub after: Option<ChatCursor>,
    pub limit: u16,
}
impl ChatPageRequest {
    pub fn valid(&self) -> bool {
        (1..=100).contains(&self.limit)
            && self.query.len() <= 512
            && !matches!(self.group, ChatGroup::Project(id) if id <= 0)
            && self.after.as_ref().is_none_or(|c| {
                (0..=2).contains(&c.bucket)
                    && c.position >= 0
                    && c.id > 0
                    && c.revision >= 0
                    && c.updated_at.len() <= 128
            })
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatPage {
    pub chats: Vec<StoredChatSummary>,
    pub next: Option<ChatCursor>,
    pub revision: i64,
}
/// Relative placement never needs a client to download the entire ordered list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatPlacement {
    pub chat_id: i64,
    pub anchor_id: i64,
    pub after: bool,
    pub revision: i64,
}
impl ChatPlacement {
    pub fn valid(&self) -> bool {
        self.chat_id > 0
            && self.anchor_id > 0
            && self.chat_id != self.anchor_id
            && self.revision >= 0
    }
}

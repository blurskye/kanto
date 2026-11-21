use crate::connection::ClientError;
use kanto_contracts::bots::{Bot, BotChange, BotChangeTarget, NewBot, UpdateBot};
use std::future::Future;
pub trait BotConnection {
    fn answer_bot_ask(
        &self,
        id: String,
        allow: bool,
    ) -> impl Future<Output = Result<(), ClientError>>;
    fn bots(&self) -> impl Future<Output = Result<Vec<Bot>, ClientError>>;
    fn create_bot(&self, draft: NewBot) -> impl Future<Output = Result<Bot, ClientError>>;
    fn update_bot(&self, request: UpdateBot) -> impl Future<Output = Result<Bot, ClientError>>;
    fn delete_bot(&self, id: String) -> impl Future<Output = Result<(), ClientError>>;
    fn bot_thread(&self, id: String) -> impl Future<Output = Result<Option<i64>, ClientError>>;
    /// Bot copies that differ from their project.
    fn bot_changes(&self) -> impl Future<Output = Result<Vec<BotChange>, ClientError>>;
    fn discard_bot_changes(
        &self,
        target: BotChangeTarget,
    ) -> impl Future<Output = Result<(), ClientError>>;
    /// Merges the copy into the project and returns a sentence saying what landed.
    fn merge_bot_changes(
        &self,
        target: BotChangeTarget,
    ) -> impl Future<Output = Result<String, ClientError>>;

    /// Put another bot in a chat. Returns the chat's bot ids, lead first.
    fn add_chat_bot(
        &self,
        chat_id: i64,
        bot_id: String,
    ) -> impl Future<Output = Result<Vec<String>, ClientError>>;
    /// Take a bot out of a chat. Returns the chat's bot ids afterwards.
    fn remove_chat_bot(
        &self,
        chat_id: i64,
        bot_id: String,
    ) -> impl Future<Output = Result<Vec<String>, ClientError>>;
}

#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
use crate::service::{ServiceConnection, Transport};
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
use serde_json::json;
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
impl<T: Transport> BotConnection for ServiceConnection<T> {
    async fn answer_bot_ask(&self, id: String, allow: bool) -> Result<(), ClientError> {
        if id.is_empty()
            || id.len() > 128
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(ClientError::InvalidRequest);
        }
        self.json(&format!("/api/bots/asks/{id}"), json!({ "allow": allow }))
            .await
    }
    async fn bots(&self) -> Result<Vec<Bot>, ClientError> {
        self.json("/api/bots/list", json!({})).await
    }
    async fn create_bot(&self, draft: NewBot) -> Result<Bot, ClientError> {
        let bot: Bot = self
            .json("/api/bots/create", json!({ "draft": draft }))
            .await?;
        if bot.id.is_empty() || bot.revision != 1 || bot.model_selection != draft.model_selection {
            return Err(ClientError::InvalidResponse);
        }
        Ok(bot)
    }
    async fn update_bot(&self, request: UpdateBot) -> Result<Bot, ClientError> {
        let revision = request
            .expected_revision
            .checked_add(1)
            .filter(|_| request.expected_revision > 0)
            .ok_or(ClientError::InvalidRequest)?;
        let bot: Bot = self
            .json("/api/bots/update", json!({ "request": request }))
            .await?;
        if bot.id != request.id
            || bot.revision != revision
            || bot.model_selection != request.draft.model_selection
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(bot)
    }
    async fn delete_bot(&self, id: String) -> Result<(), ClientError> {
        self.json("/api/bots/delete", json!({ "id": id })).await
    }
    async fn bot_thread(&self, id: String) -> Result<Option<i64>, ClientError> {
        self.json("/api/bots/thread", json!({ "id": id })).await
    }
    async fn bot_changes(&self) -> Result<Vec<BotChange>, ClientError> {
        self.json("/api/bots/changes/list", json!({})).await
    }
    async fn discard_bot_changes(&self, target: BotChangeTarget) -> Result<(), ClientError> {
        self.json("/api/bots/changes/discard", json!({ "target": target }))
            .await
    }
    async fn merge_bot_changes(&self, target: BotChangeTarget) -> Result<String, ClientError> {
        self.json("/api/bots/changes/merge", json!({ "target": target }))
            .await
    }

    async fn add_chat_bot(&self, chat_id: i64, bot_id: String) -> Result<Vec<String>, ClientError> {
        self.json(
            "/api/chats/bots/add",
            json!({ "chat_id": chat_id, "bot_id": bot_id }),
        )
        .await
    }
    async fn remove_chat_bot(
        &self,
        chat_id: i64,
        bot_id: String,
    ) -> Result<Vec<String>, ClientError> {
        self.json(
            "/api/chats/bots/remove",
            json!({ "chat_id": chat_id, "bot_id": bot_id }),
        )
        .await
    }
}

#[cfg(all(
    test,
    any(
        feature = "native-client",
        feature = "browser-client",
        feature = "iroh-client",
        feature = "in-process-client"
    )
))]
mod tests;

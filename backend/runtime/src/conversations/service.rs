//! Canonical conversation operations for ingress, admission and background
//! owners. Conversation membership is canonical machine state: the ingestion
//! boundary authenticates the caller (administrator or admitted run) before it
//! calls these names, and no per-chat grant exists to re-check here. Atomic
//! multi-table transitions stay in the query modules; callers pass one database.

use crate::storage::db::{queries, Database};
use kanto_contracts::conversations::sessions::{
    ChatRuntimeSelection, DefaultRuntimeSelection, StoredChatSummary, StoredMessage,
};

pub async fn create_chat(database: &Database, title: &str) -> anyhow::Result<i64> {
    queries::conversations::create_chat(database, title).await
}

pub async fn create_chat_in_project(
    database: &Database,
    title: &str,
    project: Option<i64>,
) -> anyhow::Result<i64> {
    queries::conversations::create_chat_in_project(database, title, project).await
}

pub async fn load_todos(
    database: &Database,
    chat_id: i64,
) -> anyhow::Result<Vec<kanto_contracts::todos::Todo>> {
    queries::todos::load_todos(database, chat_id).await
}

pub async fn list_chats(database: &Database) -> anyhow::Result<Vec<StoredChatSummary>> {
    queries::conversations::list_chats(database).await
}

pub async fn list_chats_for(
    database: &Database,
    principal: &crate::identity::Principal,
) -> anyhow::Result<Vec<StoredChatSummary>> {
    queries::conversations::sidebar::list_chats_for(database, Some(principal.user_id())).await
}

/// Mark messages seen by the signed-in person, not by the current device.
pub async fn mark_seen(
    caller: &crate::identity::caller::AuthenticatedCaller,
    chat_id: i64,
    through: i64,
) -> anyhow::Result<bool> {
    if chat_id <= 0 || through <= 0 {
        return Ok(false);
    }
    let mut tx = caller
        .resources()
        .store
        .database
        .write_transaction()
        .await?;
    caller
        .verify_in_transaction(&mut tx)
        .await
        .map_err(|_| crate::attachments::Failure::Forbidden)?;
    let found = queries::conversations::chats::mark_seen_in(
        &mut tx,
        caller.principal().user_id(),
        chat_id,
        through,
    )
    .await?;
    tx.commit().await?;
    Ok(found)
}

pub async fn load_chat(database: &Database, chat_id: i64) -> anyhow::Result<Vec<StoredMessage>> {
    queries::conversations::load_chat(database, chat_id).await
}

pub async fn save_message(database: &Database, message: &StoredMessage) -> anyhow::Result<i64> {
    queries::conversations::save_message(database, message).await
}

/// Test fixture only: renames a chat without principal authority. Ingress renames
/// through `conversations::edit`, which checks the chat's owners.
#[cfg(any(test, feature = "test-support"))]
pub async fn update_chat_title(
    database: &Database,
    chat_id: i64,
    title: &str,
) -> anyhow::Result<()> {
    let title: String = title.trim().chars().take(80).collect();
    let title = if title.is_empty() {
        "Untitled chat"
    } else {
        &title
    };
    let mut tx = database.write_transaction().await?;
    anyhow::ensure!(
        queries::conversations::chat_row(&mut tx, chat_id)
            .await?
            .is_some(),
        "chat does not exist"
    );
    queries::conversations::rename(&mut tx, chat_id, title).await?;
    tx.commit().await
}

/// Test fixture only: binds a chat without principal authority. Ingress must use
/// `projects::selection::select`, which checks the chat's owners in its transaction.
#[cfg(any(test, feature = "test-support"))]
pub async fn set_chat_project_id(
    database: &Database,
    chat_id: i64,
    project_id: Option<i64>,
) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    anyhow::ensure!(
        queries::conversations::set_chat_project(&mut tx, project_id, chat_id).await? == 1,
        "chat does not exist"
    );
    tx.commit().await
}

pub async fn save_chat_runtime(
    database: &Database,
    selection: &ChatRuntimeSelection,
) -> anyhow::Result<()> {
    queries::conversations::save_chat_runtime(database, selection).await
}

pub async fn load_chat_runtime(
    database: &Database,
    chat_id: i64,
) -> anyhow::Result<Option<ChatRuntimeSelection>> {
    queries::conversations::load_chat_runtime(database, chat_id).await
}

pub async fn legacy_load_default_runtime(
    database: &Database,
) -> anyhow::Result<Option<DefaultRuntimeSelection>> {
    queries::conversations::legacy_load_default_runtime(database).await
}

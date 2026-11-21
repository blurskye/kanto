//! Goal validation and the conflict policy around the goal row. The SQL lives
//! in `crate::storage::db::queries::conversations::goals`.

use crate::storage::db::Database;
use anyhow::{Context, Result};
use kanto_contracts::conversations::ChatGoal;

/// Creating the conversation and its first goal is one mutation. A failed goal
/// insert must not leave an orphan conversation behind.
pub async fn create_chat_goal(database: &Database, value: &str) -> Result<ChatGoal> {
    let value =
        crate::conversations::normalize_goal(Some(value))?.context("A goal is required.")?;
    crate::storage::db::queries::conversations::create_chat_goal(database, value).await
}

/// Authorized chat transport reads the current goal for one chat.
pub async fn load_chat_goal(database: &Database, chat_id: i64) -> Result<ChatGoal> {
    crate::storage::db::queries::conversations::load_chat_goal(database, chat_id).await
}

pub async fn save_chat_goal(
    database: &Database,
    chat_id: i64,
    expected_revision: u64,
    value: Option<&str>,
) -> Result<ChatGoal> {
    let value = crate::conversations::normalize_goal(value)?;
    crate::storage::db::queries::conversations::save_chat_goal(
        database,
        chat_id,
        expected_revision,
        value,
    )
    .await?
    .ok_or_else(|| crate::conversations::GoalConflict.into())
}

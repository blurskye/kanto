//! Authorized branch creation. The fork spans the chat, message, selection,
//! goal, context-usage and todo owners, so this module owns the single
//! transaction and calls each owner's query step with it.

use crate::storage::db::{queries::conversations as conversation_queries, Database};
use kanto_contracts::conversations::sessions::StoredChatSummary;

/// Fork a chat through a message.
pub async fn fork_chat(
    database: &Database,
    chat_id: i64,
    through_message_id: i64,
) -> anyhow::Result<StoredChatSummary> {
    // Writer admission first: a deferred read cannot be upgraded under contention.
    let mut tx = database.write_transaction().await?;
    let original = conversation_queries::fork_source(&mut tx, chat_id).await?;
    let (title, project_id) = original.ok_or_else(|| anyhow::anyhow!("chat does not exist"))?;
    anyhow::ensure!(
        !conversation_queries::fork_has_active_run(&mut tx, chat_id).await?,
        "Wait for this chat's current response to finish before forking it."
    );
    anyhow::ensure!(
        conversation_queries::message_in_chat(&mut tx, chat_id, through_message_id).await?,
        "Choose a message in this chat to fork from."
    );
    anyhow::ensure!(
        !conversation_queries::fork_has_open_tool_exchange(&mut tx, chat_id, through_message_id)
            .await?,
        "This message asked for tools whose results come later. Fork from a message after them."
    );
    let fork_title = format!("{} (fork)", title.trim());
    let fork_id = conversation_queries::insert_fork(&mut tx, &fork_title, project_id).await?;
    conversation_queries::copy_fork_bots(&mut tx, fork_id, chat_id).await?;
    let last_message_id =
        conversation_queries::copy_fork_messages(&mut tx, fork_id, chat_id, through_message_id)
            .await?;
    conversation_queries::copy_fork_selection(&mut tx, fork_id, chat_id).await?;
    crate::storage::db::queries::runs::context_usage::copy_context_usage(&mut tx, fork_id, chat_id)
        .await?;
    conversation_queries::copy_fork_goal(&mut tx, fork_id, chat_id).await?;
    crate::storage::db::queries::todos::rebuild_todos(&mut tx, fork_id).await?;
    tx.commit().await?;
    let bot_ids = crate::storage::db::queries::bots::bot_ids_for(database, &[fork_id])
        .await?
        .remove(&fork_id)
        .unwrap_or_default();
    Ok(conversation_queries::fork_summary(
        fork_id,
        fork_title,
        project_id,
        bot_ids,
        last_message_id,
    ))
}

//! Who is in a chat. A chat starts with at most one bot; more can join, and the
//! first stays the lead. A connector or task chat keeps its one bot.
use super::{authorized_members, by_id, grants};
use crate::identity::Principal;
use crate::storage::db::{queries::bots as bot_queries, Database};
use anyhow::{bail, ensure, Result};

/// Put another of the person's bots in a chat. Returns the chat's bot ids, lead first.
/// A bot with no grant to the chat's project is refused here, not when it is first asked.
pub async fn add(
    database: &Database,
    principal: &Principal,
    chat_id: i64,
    bot_id: &str,
) -> Result<Vec<String>> {
    ensure!(
        principal.is_admin(),
        "Only an administrator can change a chat's bots."
    );
    require_plain_chat(database, principal, chat_id).await?;
    authorized_members(database, principal, chat_id).await?;
    let bot = by_id(database, principal, bot_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("That bot no longer exists."))?;
    let project = crate::projects::selection::for_chat(database, principal.user_id(), chat_id)
        .await?
        .directory;
    if let Some(project) = project {
        grants::ensure_granted(database, principal, &bot, &project.id).await?;
    }
    bot_queries::add_to_chat(database, principal.user_id(), chat_id, &bot.id).await
}

/// Take a bot out of a chat. The last one leaving makes it a plain chat again.
/// Returns the chat's bot ids afterwards.
pub async fn remove(
    database: &Database,
    principal: &Principal,
    chat_id: i64,
    bot_id: &str,
) -> Result<Vec<String>> {
    ensure!(
        principal.is_admin(),
        "Only an administrator can change a chat's bots."
    );
    require_plain_chat(database, principal, chat_id).await?;
    let members = authorized_members(database, principal, chat_id).await?;
    ensure!(
        members.iter().any(|bot| bot.id == bot_id),
        "That bot isn't in this chat."
    );
    bot_queries::remove_from_chat(database, principal.user_id(), chat_id, bot_id).await
}

/// Connector and task chats are fixed to their bot.
async fn require_plain_chat(
    database: &Database,
    principal: &Principal,
    chat_id: i64,
) -> Result<()> {
    ensure!(chat_id > 0, "Chat was not found.");
    ensure!(
        bot_queries::chat_exists(database, chat_id).await?,
        "Chat was not found."
    );
    if bot_queries::is_connector_chat(database, chat_id).await? {
        bail!("A connector chat keeps its one bot.");
    }
    if crate::tasks::authorize_chat(database, principal, chat_id).await? {
        bail!("A task chat keeps its one bot.");
    }
    Ok(())
}

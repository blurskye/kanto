mod browse;
use crate::{
    identity::Principal,
    storage::db::{queries::conversations::sidebar, Database},
};
use anyhow::Result;
pub use browse::{page, place};
use kanto_contracts::conversations::sessions::{ChatProjectChange, StoredChatSummary};

pub async fn migrate(db: &Database) -> Result<()> {
    sidebar::migrate(db).await
}

// Authorization and expected membership are checked in the same write. A folder
// move never registers/opens a directory or changes the principal's default.
pub async fn move_chat(
    db: &Database,
    principal: &crate::identity::Principal,
    request: &ChatProjectChange,
) -> Result<bool> {
    anyhow::ensure!(
        principal.is_admin() && request.valid(),
        "Chat organization is not authorized"
    );
    let changed = sidebar::move_chat(
        db,
        request.chat_id,
        request.project_id,
        request.expected_project_id,
        principal.user_id(),
    )
    .await?;
    Ok(changed == 1)
}

#[cfg(test)]
mod tests;

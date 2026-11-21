//! Per-chat scratch folders, authorized like project directories but hidden from project pickers.
use crate::{
    identity::Principal,
    projects::Projects,
    storage::db::{queries::conversations::chat_tools, Database},
};
use std::path::Path;

/// Bind existing chats before capturing file grants; new chats attach the folder when saved.
pub(crate) async fn chat_folder(
    database: &Database,
    data_dir: &Path,
    principal: &Principal,
    chat_id: i64,
) -> anyhow::Result<String> {
    if chat_id > 0 {
        if let Some(id) = chat_tools::scratch_workspace(database, chat_id).await? {
            return Ok(id);
        }
    }
    let path = data_dir
        .join("scratch")
        .join(uuid::Uuid::new_v4().simple().to_string());
    std::fs::create_dir_all(&path)?;
    let directory = Projects::new(database.clone())
        .register(
            principal,
            path.to_str()
                .ok_or_else(|| anyhow::anyhow!("Data directory path must be UTF-8."))?,
        )
        .await?;
    chat_tools::register_scratch(database, &directory.id).await?;
    if chat_id > 0 {
        let mut tx = database.write_transaction().await?;
        anyhow::ensure!(
            chat_tools::unbound_chat(&mut tx, chat_id).await?,
            "This conversation cannot acquire a scratch workspace."
        );
        let attached = chat_tools::attach_scratch(&mut tx, &directory.id, chat_id).await?;
        tx.commit().await?;
        if attached != directory.id {
            remove_unused(database, principal, &directory.id).await?;
        }
        return Ok(attached);
    }
    Ok(directory.id)
}

/// Only the creator's still-unbound, empty folder may be removed. A concurrent
/// attachment keeps its folder, and a folder containing files is never erased.
pub(crate) async fn remove_unused(
    database: &Database,
    principal: &Principal,
    directory: &str,
) -> anyhow::Result<()> {
    use crate::storage::db::queries::projects::chat_workspace as queries;
    let mut tx = database.write_transaction().await?;
    if let Some(path) =
        queries::unbound_scratch_path(&mut tx, principal.user_id(), directory).await?
    {
        match std::fs::remove_dir(path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::DirectoryNotEmpty => return Ok(()),
            Err(error) => return Err(error.into()),
        }
        queries::delete_unbound_scratch(&mut tx, directory).await?;
    }
    tx.commit().await
}

/// Project/bot chats can read retained scratch files but cannot create a scratch folder.
pub async fn read(
    resources: &crate::resources::RuntimeResources,
    caller: &crate::identity::caller::AuthenticatedCaller,
    chat: i64,
) -> anyhow::Result<Option<kanto_contracts::projects::ChatWorkspace>> {
    anyhow::ensure!(
        chat > 0 && caller.runtime_matches(resources),
        "Invalid chat workspace context."
    );
    let mut tx = resources.store.database.transaction().await?;
    caller.verify_in_transaction(&mut tx).await?;
    crate::storage::db::queries::settings_context_memory::authorize(
        &mut tx,
        caller.principal().user_id(),
        Some(chat),
    )
    .await?;
    let view = crate::storage::db::queries::projects::chat_workspace::binding(
        &mut tx,
        caller.principal().user_id(),
        chat,
    )
    .await?;
    caller.verify_in_transaction(&mut tx).await?;
    tx.commit().await?;
    #[cfg(unix)]
    if let Some(view) = &view {
        Projects::new(resources.store.database.clone())
            .frozen_root(caller.principal().user_id(), &view.directory_id)
            .await?;
    }
    Ok(view)
}

/// Create a file workspace without starting a model run. Retries reuse the same chat.
pub async fn prepare(
    resources: &crate::resources::RuntimeResources,
    caller: &crate::identity::caller::AuthenticatedCaller,
    request: kanto_contracts::projects::PrepareChatWorkspace,
) -> anyhow::Result<kanto_contracts::projects::ChatWorkspace> {
    use crate::storage::db::queries::{projects::chat_workspace as queries, runs::chat_admission};
    anyhow::ensure!(
        caller.runtime_matches(resources) && request.chat_id >= 0,
        "Invalid chat workspace context."
    );
    anyhow::ensure!(
        !request.operation_id.is_empty()
            && request.operation_id.len() <= 128
            && request
                .operation_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
        "Invalid workspace request ID."
    );
    let database = &resources.store.database;
    let principal = caller.principal();
    let mut tx = database.write_transaction().await?;
    caller.verify_in_transaction(&mut tx).await?;
    if let Some(chat) = queries::prepared(&mut tx, principal.user_id(), &request).await? {
        tx.rollback().await?;
        return read(resources, caller, chat)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Chat workspace is unavailable."));
    }
    if request.chat_id > 0 {
        anyhow::ensure!(
            chat_tools::unbound_chat(&mut tx, request.chat_id).await?,
            "This conversation cannot acquire a scratch workspace."
        );
    }
    tx.rollback().await?;
    let directory = chat_folder(database, &resources.data_dir, principal, request.chat_id).await?;
    #[cfg(unix)]
    Projects::new(database.clone())
        .frozen_root(principal.user_id(), &directory)
        .await?;
    let mut tx = database.write_transaction().await?;
    caller.verify_in_transaction(&mut tx).await?;
    let chat = if let Some(chat) = queries::prepared(&mut tx, principal.user_id(), &request).await?
    {
        chat
    } else {
        let chat = if request.chat_id == 0 {
            chat_admission::insert_chat(&mut tx, "Files", None).await?
        } else {
            anyhow::ensure!(
                chat_admission::lock_chat(&mut tx, request.chat_id).await?
                    && chat_tools::unbound_chat(&mut tx, request.chat_id).await?,
                "This conversation cannot acquire a scratch workspace."
            );
            request.chat_id
        };
        anyhow::ensure!(
            chat_admission::project_available(&mut tx, principal.user_id(), &directory, None)
                .await?,
            "Chat workspace is no longer authorized."
        );
        // A concurrent upload or run may have attached the folder first.
        chat_tools::attach_scratch(&mut tx, &directory, chat).await?;
        queries::accept(
            &mut tx,
            principal.user_id(),
            &request.operation_id,
            request.chat_id,
            chat,
        )
        .await?;
        chat
    };
    let view = queries::binding(&mut tx, principal.user_id(), chat)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Chat workspace is unavailable."))?;
    caller.verify_in_transaction(&mut tx).await?;
    tx.commit().await?;
    if view.directory_id != directory {
        remove_unused(database, principal, &directory).await?;
    }
    Ok(view)
}

#[cfg(test)]
mod tests;

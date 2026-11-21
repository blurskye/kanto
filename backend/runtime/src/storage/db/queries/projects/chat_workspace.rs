//! Workspace bindings read/written in the project owner's acceptance transaction.
use crate::storage::db::Transaction;
use kanto_contracts::projects::{ChatWorkspace, PrepareChatWorkspace};

pub(crate) async fn unbound_scratch_path(
    tx: &mut Transaction<'_>,
    principal: &str,
    directory: &str,
) -> anyhow::Result<Option<String>> {
    Ok(sqlx::query_scalar("select w.path from workspaces w join scratch_folders s on s.workspace_id=w.id where w.id=$1 and w.principal_id=$2 and s.chat_id is null")
        .bind(directory).bind(principal).fetch_optional(&mut **tx.transaction_mut()).await?)
}

pub(crate) async fn delete_unbound_scratch(
    tx: &mut Transaction<'_>,
    directory: &str,
) -> anyhow::Result<()> {
    let deleted =
        sqlx::query("delete from scratch_folders where workspace_id=$1 and chat_id is null")
            .bind(directory)
            .execute(&mut **tx.transaction_mut())
            .await?
            .rows_affected();
    anyhow::ensure!(deleted == 1, "Scratch folder is no longer unbound.");
    sqlx::query("delete from workspaces where id=$1")
        .bind(directory)
        .execute(&mut **tx.transaction_mut())
        .await?;
    Ok(())
}

pub(crate) async fn prepared(
    tx: &mut Transaction<'_>,
    principal: &str,
    request: &PrepareChatWorkspace,
) -> anyhow::Result<Option<i64>> {
    let saved: Option<(i64, i64)> = sqlx::query_as("select requested_chat,chat_id from chat_workspace_acquisitions where principal_id=$1 and operation_id=$2")
        .bind(principal).bind(&request.operation_id).fetch_optional(&mut **tx.transaction_mut()).await?;
    if let Some((requested, _)) = saved {
        anyhow::ensure!(
            requested == request.chat_id,
            "Workspace request belongs to another chat."
        );
    }
    Ok(saved.map(|(_, chat)| chat))
}

pub(crate) async fn accept(
    tx: &mut Transaction<'_>,
    principal: &str,
    operation: &str,
    requested_chat: i64,
    chat: i64,
) -> anyhow::Result<()> {
    sqlx::query("insert into chat_workspace_acquisitions(principal_id,operation_id,requested_chat,chat_id) values($1,$2,$3,$4)")
        .bind(principal).bind(operation).bind(requested_chat).bind(chat)
        .execute(&mut **tx.transaction_mut()).await?;
    Ok(())
}

pub(crate) async fn binding(
    tx: &mut Transaction<'_>,
    principal: &str,
    chat: i64,
) -> anyhow::Result<Option<ChatWorkspace>> {
    let row: Option<(String,String)> = sqlx::query_as("select w.id,w.path from scratch_folders s join workspaces w on w.id=s.workspace_id where s.chat_id=$1 and w.principal_id=$2")
        .bind(chat).bind(principal).fetch_optional(&mut **tx.transaction_mut()).await?;
    Ok(row.map(|(directory_id, path)| ChatWorkspace {
        chat_id: chat,
        directory_id,
        path,
    }))
}

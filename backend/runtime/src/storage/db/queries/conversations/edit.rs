//! Authorized sidebar mutation statements. The caller owns the transaction,
//! the principal check and the meaning of a compare-and-swap miss.

use crate::storage::db::{with_transaction, Transaction};

const CHAT_ROW_SQLITE: &str = "select title,project_id from chats where id=$1";
const LAST_MESSAGE: &str = "select coalesce(max(id),0) from messages where chat_id=$1";
/// Runs reachable from this chat through parent links (its workers, however deep).
macro_rules! related {
    () => {
        "with recursive related(id,chat_id,lifecycle_status) as (select id,chat_id,lifecycle_status from agent_runs where chat_id=$1 union select r.id,r.chat_id,r.lifecycle_status from agent_runs r join related p on r.parent_run_id=p.id) "
    };
}
/// Live related runs, and related runs in another chat that has work of its own.
const BLOCKED_RELATED: &str = concat!(
    related!(),
    "select (select count(*) from related where lifecycle_status not in ('completed','failed','cancelled','interrupted') or (chat_id<>$1 and exists(select 1 from agent_runs x where x.chat_id=related.chat_id and x.id not in (select id from related)))) + (select count(*) from conversation_calls where state='active' and (chat_id=$1 or chat_id in (select chat_id from related)))"
);
/// Chats that exist only for this chat's workers; they go with it.
const WORKER_CHATS: &str = "with recursive related(id,chat_id,depth) as (select id,chat_id,0 from agent_runs where chat_id=$1 union all select r.id,r.chat_id,p.depth+1 from agent_runs r join related p on r.parent_run_id=p.id) select chat_id from related where chat_id<>$1 group by chat_id order by max(depth) desc,chat_id";
const RENAME: &str = "update chats set title=$1 where id=$2";
const DETACH_ATTACHMENTS: &str = "update attachment_scopes set chat_id=null where chat_id=$1";
const DELETE: &str = "delete from chats where id=$1";

/// SQLite serializes writers on the transaction's first write, so the row read
/// plus the delete check cannot interleave with another writer.
pub async fn chat_row(
    tx: &mut Transaction<'_>,
    chat_id: i64,
) -> anyhow::Result<Option<(String, Option<i64>)>> {
    {
        let conn = tx.transaction_mut();
        Ok(sqlx::query_as(CHAT_ROW_SQLITE)
            .bind(chat_id)
            .fetch_optional(&mut **conn)
            .await?)
    }
}

pub async fn last_message_id(tx: &mut Transaction<'_>, chat_id: i64) -> anyhow::Result<i64> {
    with_transaction!(tx, |conn| Ok(sqlx::query_scalar(LAST_MESSAGE)
        .bind(chat_id)
        .fetch_one(&mut **conn)
        .await?))
}

/// Count runs reachable from this chat that are still live or whose chat is not
/// just a worker of this one.
pub async fn blocked_related_runs(tx: &mut Transaction<'_>, chat_id: i64) -> anyhow::Result<i64> {
    with_transaction!(tx, |conn| Ok(sqlx::query_scalar(BLOCKED_RELATED)
        .bind(chat_id)
        .fetch_one(&mut **conn)
        .await?))
}

pub async fn worker_chats(tx: &mut Transaction<'_>, chat_id: i64) -> anyhow::Result<Vec<i64>> {
    with_transaction!(tx, |conn| Ok(sqlx::query_scalar(WORKER_CHATS)
        .bind(chat_id)
        .fetch_all(&mut **conn)
        .await?))
}

pub async fn rename(tx: &mut Transaction<'_>, chat_id: i64, title: &str) -> anyhow::Result<()> {
    with_transaction!(tx, |conn| {
        sqlx::query(RENAME)
            .bind(title)
            .bind(chat_id)
            .execute(&mut **conn)
            .await?;
        Ok(())
    })
}

/// Saved files and their project/principal grants stay intact; only the chat
/// binding is dropped.
pub async fn detach_chat_attachments(tx: &mut Transaction<'_>, chat_id: i64) -> anyhow::Result<()> {
    with_transaction!(tx, |conn| {
        sqlx::query(DETACH_ATTACHMENTS)
            .bind(chat_id)
            .execute(&mut **conn)
            .await?;
        Ok(())
    })
}

pub async fn delete(tx: &mut Transaction<'_>, chat_id: i64) -> anyhow::Result<()> {
    with_transaction!(tx, |conn| {
        sqlx::query("delete from conversation_voice_turns where call_id in (select id from conversation_calls where chat_id=$1 and state<>'active')")
            .bind(chat_id).execute(&mut **conn).await?;
        sqlx::query("delete from conversation_calls where chat_id=$1 and state<>'active'")
            .bind(chat_id)
            .execute(&mut **conn)
            .await?;
        sqlx::query("delete from worker_steering where run_id in (select id from agent_runs where chat_id=$1) or applied_message_id in (select id from messages where chat_id=$1)")
            .bind(chat_id)
            .execute(&mut **conn)
            .await?;
        sqlx::query("update task_executions set caller_chat_id=null where caller_chat_id=$1")
            .bind(chat_id)
            .execute(&mut **conn)
            .await?;
        sqlx::query(DELETE)
            .bind(chat_id)
            .execute(&mut **conn)
            .await?;
        Ok(())
    })
}

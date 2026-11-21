//! MCP scope bindings and recovery of received legacy readable blocks.
use crate::storage::db::{Database, Transaction};
use kanto_contracts::runs::AgentEvent;

/// Once-only protected observer binding. This is not executable engine
/// admission. Recovery cannot reconstruct a capability or replay a native
/// stream from equal engine/session values after its original owner disappears.
pub(crate) async fn bind_scope_in(
    tx: &mut Transaction<'_>,
    run: &str,
    engine: &str,
    session: &str,
) -> anyhow::Result<()> {
    let changed = sqlx::query("insert into engine_observation_bindings(run_id,engine,session_id,protocol_version) select $1,$2,$3,1 where not exists(select 1 from engine_observation_bindings where run_id=$1)")
        .bind(run).bind(engine).bind(session).execute(&mut **tx.transaction_mut()).await?.rows_affected();
    anyhow::ensure!(
        changed == 1,
        "An original engine observation binding already exists; no replacement or replay."
    );
    Ok(())
}

pub(crate) async fn scope_current_in(
    tx: &mut Transaction<'_>,
    run: &str,
    engine: &str,
    session: &str,
) -> anyhow::Result<bool> {
    Ok(sqlx::query_scalar("select exists(select 1 from engine_observation_bindings where run_id=$1 and engine=$2 and session_id=$3 and protocol_version=1)")
        .bind(run).bind(engine).bind(session).fetch_one(&mut **tx.transaction_mut()).await?)
}

async fn append(tx: &mut Transaction<'_>, run: &str, event: AgentEvent) -> anyhow::Result<()> {
    super::events::append_agent_event_in_transaction(
        tx.transaction_mut(),
        run,
        &serde_json::to_string(&event)?,
    )
    .await?;
    Ok(())
}

async fn close(tx: &mut Transaction<'_>, run: &str, block: &str) -> anyhow::Result<()> {
    let row: Option<(String, String, bool)> = sqlx::query_as(
        "select role,content,closed from engine_readable_blocks where run_id=$1 and block_id=$2",
    )
    .bind(run)
    .bind(block)
    .fetch_optional(&mut **tx.transaction_mut())
    .await?;
    let Some((role, content, closed)) = row else {
        return Ok(());
    };
    if closed {
        return Ok(());
    }
    let chat: i64 = sqlx::query_scalar("select chat_id from agent_runs where id=$1")
        .bind(run)
        .fetch_one(&mut **tx.transaction_mut())
        .await?;
    let message = if content.is_empty() {
        None
    } else {
        let id = sqlx::query("insert into messages(chat_id,role,content) values($1,$2,$3)")
            .bind(chat)
            .bind(&role)
            .bind(&content)
            .execute(&mut **tx.transaction_mut())
            .await?
            .last_insert_rowid();
        sqlx::query("update chats set updated_at=current_timestamp where id=$1")
            .bind(chat)
            .execute(&mut **tx.transaction_mut())
            .await?;
        Some(id)
    };
    sqlx::query("update engine_readable_blocks set closed=1,message_id=$3 where run_id=$1 and block_id=$2 and closed=0")
        .bind(run).bind(block).bind(message).execute(&mut **tx.transaction_mut()).await?;
    append(
        tx,
        run,
        if role == "thinking" {
            AgentEvent::ThinkingCompleted
        } else {
            AgentEvent::AssistantMessageCompleted
        },
    )
    .await
}

pub(crate) async fn close_pending_in(tx: &mut Transaction<'_>, run: &str) -> anyhow::Result<()> {
    let blocks: Vec<String> = sqlx::query_scalar(
        "select block_id from engine_readable_blocks where run_id=$1 and closed=0 order by rowid",
    )
    .bind(run)
    .fetch_all(&mut **tx.transaction_mut())
    .await?;
    for block in blocks {
        close(tx, run, &block).await?;
    }
    Ok(())
}

/// Only the physical run owner calls this BEFORE generic reasoning recovery and
/// terminal settlement. This closes received text, not an engine success fact.
pub(crate) async fn materialize_pending(database: &Database, run: &str) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    close_pending_in(&mut tx, run).await?;
    tx.commit().await
}

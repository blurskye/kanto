//! `chat_context_usage` table creation, fork copy, accumulation and read.
use crate::storage::db::{with_transaction, Database, Transaction};
use crate::storage::unix_timestamp;
use kanto_contracts::conversations::sessions::ChatContextUsage;

/// Copy the source chat's context-usage counters onto a fork inside the caller's
/// transaction. Forking is a cross-domain write; the run domain owns this step.
pub async fn copy_context_usage(
    tx: &mut Transaction<'_>,
    fork_chat_id: i64,
    source_chat_id: i64,
) -> anyhow::Result<()> {
    with_transaction!(tx, |conn| {
        sqlx::query(COPY_CONTEXT_USAGE_SQL)
            .bind(fork_chat_id)
            .bind(source_chat_id)
            .execute(&mut **conn)
            .await?;
        Ok(())
    })
}

/// Copy one chat's context usage onto a forked chat. The conversations owner
/// executes this inside its fork transaction; the statement stays with the run
/// domain that owns the table.
const COPY_CONTEXT_USAGE_SQL: &str = "insert into chat_context_usage(chat_id,provider_id,model_id,input_tokens,output_tokens,context_window,input_cost,output_cost,cache_read_cost,cache_write_cost,updated_at) select $1,provider_id,model_id,input_tokens,output_tokens,context_window,input_cost,output_cost,cache_read_cost,cache_write_cost,updated_at from chat_context_usage where chat_id=$2";

pub async fn load_chat_context_usage(
    database: &Database,
    chat_id: i64,
) -> anyhow::Result<Option<ChatContextUsage>> {
    let query = "select provider_id,model_id,input_tokens,output_tokens,context_window,input_cost,output_cost,cache_read_cost,cache_write_cost from chat_context_usage where chat_id=$1";
    type ContextRow = (
        String,
        String,
        i64,
        i64,
        Option<i64>,
        Option<f64>,
        Option<f64>,
        Option<f64>,
        Option<f64>,
    );
    let row: Option<ContextRow> = {
        let pool = database.pool();
        sqlx::query_as(query)
            .bind(chat_id)
            .fetch_optional(pool)
            .await?
    };
    Ok(row.map(
        |(
            provider_id,
            model_id,
            input_tokens,
            output_tokens,
            context_window,
            input_cost,
            output_cost,
            cache_read_cost,
            cache_write_cost,
        )| ChatContextUsage {
            chat_id,
            provider_id,
            model_id,
            input_tokens: input_tokens.max(0) as u64,
            output_tokens: output_tokens.max(0) as u64,
            context_window: context_window.map(|v| v.max(0) as u64),
            input_cost,
            output_cost,
            cache_read_cost,
            cache_write_cost,
        },
    ))
}

#[allow(clippy::too_many_arguments)]
pub async fn persist_context_usage(
    database: &Database,
    run_id: &str,
    provider_id: &str,
    model_id: &str,
    input_tokens: i64,
    output_tokens: i64,
    context_window: Option<i64>,
    input_cost: Option<f64>,
    output_cost: Option<f64>,
    cache_read_cost: Option<f64>,
    cache_write_cost: Option<f64>,
) -> anyhow::Result<ChatContextUsage> {
    let now = unix_timestamp()?.to_string();
    let query = "insert into chat_context_usage(chat_id,provider_id,model_id,input_tokens,output_tokens,context_window,input_cost,output_cost,cache_read_cost,cache_write_cost,updated_at) select chat_id,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11 from agent_runs where id=$1 on conflict(chat_id) do update set provider_id=excluded.provider_id,model_id=excluded.model_id,input_tokens=excluded.input_tokens,output_tokens=excluded.output_tokens,context_window=excluded.context_window,input_cost=chat_context_usage.input_cost+excluded.input_cost,output_cost=chat_context_usage.output_cost+excluded.output_cost,cache_read_cost=chat_context_usage.cache_read_cost+excluded.cache_read_cost,cache_write_cost=chat_context_usage.cache_write_cost+excluded.cache_write_cost,updated_at=excluded.updated_at";
    {
        let p = database.pool();
        sqlx::query(query)
            .bind(run_id)
            .bind(provider_id)
            .bind(model_id)
            .bind(input_tokens)
            .bind(output_tokens)
            .bind(context_window)
            .bind(input_cost)
            .bind(output_cost)
            .bind(cache_read_cost)
            .bind(cache_write_cost)
            .bind(&now)
            .execute(p)
            .await?;
    }
    let chat_id: Option<i64> = {
        let p = database.pool();
        sqlx::query_scalar("select chat_id from agent_runs where id=$1")
            .bind(run_id)
            .fetch_optional(p)
            .await?
    };
    load_chat_context_usage(
        database,
        chat_id.ok_or_else(|| anyhow::anyhow!("agent run does not exist"))?,
    )
    .await?
    .ok_or_else(|| anyhow::anyhow!("context usage was not saved"))
}

//! Context-usage accounting: token costs and the durable per-chat counters.
use crate::storage::db::{queries::runs as repo, Database};
use kanto_contracts::conversations::sessions::ChatContextUsage;
use kanto_contracts::providers::catalog::ModelPricing;

#[cfg(test)]
mod tests;

/// Read the chat's durable context-usage counters for inspection surfaces.
pub async fn load_chat_context_usage(
    database: &Database,
    chat_id: i64,
) -> anyhow::Result<Option<ChatContextUsage>> {
    repo::load_chat_context_usage(database, chat_id).await
}

#[allow(clippy::too_many_arguments)]
pub async fn persist_context_usage(
    database: &Database,
    run_id: &str,
    provider_id: &str,
    model_id: &str,
    input_tokens: u64,
    output_tokens: u64,
    cache_read_tokens: u64,
    cache_write_tokens: u64,
    context_window: Option<u64>,
    pricing: &ModelPricing,
) -> anyhow::Result<ChatContextUsage> {
    // Adapters report `input_tokens` including cache reads and writes (OpenAI
    // `prompt_tokens`; Anthropic `message_start` adds its cache counters), so the
    // uncached share is the remainder. Saturate on an inconsistent report.
    let uncached_input =
        input_tokens.saturating_sub(cache_read_tokens.saturating_add(cache_write_tokens));
    let input_cost = token_cost(uncached_input, pricing.input);
    let output_cost = token_cost(output_tokens, pricing.output);
    let cache_read_cost = token_cost(cache_read_tokens, pricing.cache_read);
    let cache_write_cost = token_cost(cache_write_tokens, pricing.cache_write);
    repo::persist_context_usage(
        database,
        run_id,
        provider_id,
        model_id,
        stored_count(input_tokens),
        stored_count(output_tokens),
        context_window.map(stored_count),
        input_cost,
        output_cost,
        cache_read_cost,
        cache_write_cost,
    )
    .await
}

/// Stored counters are signed; saturate rather than wrap an out-of-range value.
fn stored_count(tokens: u64) -> i64 {
    i64::try_from(tokens).unwrap_or(i64::MAX)
}

pub fn token_cost(tokens: u64, per_million: Option<f64>) -> Option<f64> {
    if tokens == 0 {
        Some(0.0)
    } else {
        per_million.map(|rate| tokens as f64 * rate / 1_000_000.0)
    }
}

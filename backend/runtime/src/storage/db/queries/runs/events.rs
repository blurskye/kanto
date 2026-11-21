//! Durable run-event stream and completed-turn counting.
use crate::storage::db::{Database, Transaction};
use kanto_contracts::{
    conversations::sessions::StoredMessage,
    providers::wire::{ChatMessage, ChatRole, ToolCall},
    runs::{AgentEvent, ToolOutcome},
    tools::{ProjectToolResult, ToolPresentation},
};

/// Completed turns owned by this conversation. Independent workers count their
/// own turns; legacy children sharing a parent's chat must not advance its tail.
pub async fn count_completed_turns(database: &Database, chat_id: i64) -> anyhow::Result<u64> {
    let count: i64 = {
        let pool = database.pool();
        sqlx::query_scalar("select count(*) from agent_run_events e join agent_runs r on r.id=e.run_id where r.chat_id=$1 and (r.parent_run_id is null or not exists(select 1 from agent_runs p where p.id=r.parent_run_id and p.chat_id=r.chat_id)) and json_extract(e.event_json,'$.type')='turn_completed'")
                .bind(chat_id)
                .fetch_one(pool)
                .await?
    };
    Ok(count.max(0) as u64)
}

pub async fn append_agent_event(
    database: &Database,
    run_id: &str,
    event_json: &str,
) -> anyhow::Result<i64> {
    let mut tx = database.write_transaction().await?;
    let seq = append_agent_event_in_transaction(tx.transaction_mut(), run_id, event_json).await?;
    tx.commit().await?;
    Ok(seq)
}

pub async fn agent_events_after(
    database: &Database,
    run_id: &str,
    sequence: i64,
) -> anyhow::Result<Vec<(i64, String)>> {
    let q = "select sequence,event_json from agent_run_events where run_id=$1 and sequence>$2 order by sequence";
    Ok({
        let p = database.pool();
        sqlx::query_as(q)
            .bind(run_id)
            .bind(sequence)
            .fetch_all(p)
            .await?
    })
}

/// Open tool identities only; completed results and unrelated output bodies
/// never cross the database boundary during cleanup.
pub(crate) async fn unfinished_tools(
    database: &Database,
    run: &str,
) -> anyhow::Result<Vec<(String, String, Option<String>, Option<String>)>> {
    Ok(sqlx::query_as("select json_extract(e.event_json,'$.call_id'),json_extract(e.event_json,'$.name'),json_extract(e.event_json,'$.target'),json_extract(e.event_json,'$.presentation_json') from agent_run_events e where e.run_id=$1 and json_extract(e.event_json,'$.type')='tool_started' and not exists(select 1 from agent_run_events later where later.run_id=e.run_id and later.sequence>e.sequence and json_extract(later.event_json,'$.call_id')=json_extract(e.event_json,'$.call_id') and json_extract(later.event_json,'$.type') in ('tool_started','tool_result')) order by e.sequence")
        .bind(run).fetch_all(database.pool()).await?)
}

pub(crate) async fn append_in(
    tx: &mut Transaction<'_>,
    run: &str,
    event: AgentEvent,
) -> anyhow::Result<()> {
    append_agent_event_in_transaction(tx.transaction_mut(), run, &serde_json::to_string(&event)?)
        .await?;
    Ok(())
}

/// The canonical tool result: transcript row, provider replay payload and
/// ToolResult event, written together. `model_output` is the content the
/// provider is shown on later turns (the caller's bounded view of the result;
/// the row and the event keep the full output). An Unknown outcome stores no
/// success.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn record_tool_result_in(
    tx: &mut Transaction<'_>,
    run: &str,
    chat: i64,
    call: &ToolCall,
    result: &ProjectToolResult,
    model_output: &str,
    presentation: &ToolPresentation,
    outcome: ToolOutcome,
    duration: Option<u64>,
) -> anyhow::Result<()> {
    let mut presentation = presentation.clone();
    presentation.bot_asks = super::bot_asks::for_call_in(tx, run, &call.id).await?;
    let json = serde_json::to_string(&presentation)?;
    let replay = ChatMessage {
        injected: false,
        role: ChatRole::Tool,
        content: model_output.to_owned(),
        content_parts: vec![],
        tool_calls: vec![],
        tool_call_id: Some(call.id.clone()),
        tool_name: Some(call.name.clone()),
        native: None,
    };
    // A streamed announcement is not an accepted assistant call. Keep its
    // closure inspectable, but never send an unmatched result to the provider.
    let accepted: bool = sqlx::query_scalar("select exists(select 1 from messages m,json_each(case when json_valid(m.provider_payload_json) then m.provider_payload_json else '{}' end,'$.tool_calls') c where m.chat_id=$1 and m.role='assistant' and json_extract(c.value,'$.id')=$2)")
        .bind(chat).bind(&call.id).fetch_one(&mut **tx.transaction_mut()).await?;
    let accepted = accepted
        || super::engine_mcp::accepted_in(tx, run, &call.id)
            .await?
            .is_some();
    let message_id = super::super::conversations::save_message_in(
        tx,
        &StoredMessage {
            steered: false,
            bot_id: None,
            id: 0,
            chat_id: chat,
            role: "tool".into(),
            content: result.output.clone(),
            attachments: vec![],
            tool_name: Some(call.name.clone()),
            tool_title: Some(presentation.title.clone()),
            tool_target: presentation.target.clone(),
            tool_success: if outcome == ToolOutcome::Unknown {
                None
            } else {
                Some(result.ok)
            },
            tool_presentation_json: Some(json.clone()),
            provider_payload_json: accepted
                .then(|| serde_json::to_string(&replay))
                .transpose()?,
        },
    )
    .await?;
    super::super::conversations::attribute_to_run(tx, message_id, run).await?;
    append_in(
        tx,
        run,
        AgentEvent::ToolResult {
            call_id: call.id.clone(),
            name: call.name.clone(),
            target: presentation.target.clone(),
            presentation_json: Some(json),
            output: result.output.clone(),
            ok: result.ok,
            outcome: Some(outcome),
            duration_ms: duration,
        },
    )
    .await
}

pub(crate) async fn append_serialized_in(
    tx: &mut Transaction<'_>,
    run: &str,
    event: &str,
) -> anyhow::Result<i64> {
    append_agent_event_in_transaction(tx.transaction_mut(), run, event).await
}

/// Append one serialized event to a run's stream inside the caller's
/// transaction, mirroring [`crate::storage::db::queries::runs::events::append_agent_event`]
/// so sequence allocation has one implementation.
pub(super) async fn append_agent_event_in_transaction(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    run_id: &str,
    event_json: &str,
) -> anyhow::Result<i64> {
    // SQLite takes its writer lock for this statement before reading the next
    // sequence. Keep allocation and insertion together without extra round trips
    // while stream events hold the shared writer queue.
    Ok(sqlx::query_scalar(
        "insert into agent_run_events(run_id,sequence,event_json) select $1,coalesce(max(sequence),0)+1,$2 from agent_run_events where run_id=$1 returning sequence",
    )
    .bind(run_id)
    .bind(event_json)
    .fetch_one(&mut **tx)
    .await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn shared_appender_allocates_in_order_and_rolls_back_with_its_owner() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        crate::storage::db::migrations::canonical::migrate(&db)
            .await
            .unwrap();
        crate::storage::db::test_support::seed_chat(&db, 1).await;
        super::super::submissions::fixture::insert_agent_run(&db, "events", 1, "{}")
            .await
            .unwrap();
        let mut tx = db.write_transaction().await.unwrap();
        for expected in 1..=3 {
            assert_eq!(
                append_agent_event_in_transaction(tx.transaction_mut(), "events", "{}")
                    .await
                    .unwrap(),
                expected
            );
        }
        tx.rollback().await.unwrap();
        assert!(agent_events_after(&db, "events", 0)
            .await
            .unwrap()
            .is_empty());
        assert_eq!(append_agent_event(&db, "events", "{}").await.unwrap(), 1);
    }
}

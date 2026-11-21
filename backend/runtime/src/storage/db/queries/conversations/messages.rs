//! Message rows and the read models built directly on them: full chat load,
//! append with the chat touch, runtime tail payload, usage currency and the
//! paged projections used by inspection/transcript callers.

use crate::storage::db::Database;
use kanto_contracts::conversations::sessions::StoredMessage;

type MessageRow = (
    i64,
    i64,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<i64>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    bool,
);

pub async fn load_chat(database: &Database, chat_id: i64) -> anyhow::Result<Vec<StoredMessage>> {
    let query = "select id, chat_id, role, content, tool_name, tool_title, tool_target, tool_success, provider_payload_json, tool_presentation_json, attachments_json, bot_id, steered from messages where chat_id = $1 order by id";
    let rows = sqlx::query_as(query)
        .bind(chat_id)
        .fetch_all(database.pool())
        .await?;
    decode_messages(rows)
}

pub(crate) async fn latest_runtime_baseline(
    database: &Database,
    chat: i64,
) -> anyhow::Result<Option<String>> {
    Ok(sqlx::query_scalar("select provider_payload_json from messages where chat_id=$1 and role='runtime_context' order by id desc limit 1")
        .bind(chat).fetch_optional(database.pool()).await?.flatten())
}

pub(crate) async fn latest_public_message(database: &Database, chat: i64) -> anyhow::Result<i64> {
    Ok(sqlx::query_scalar("select coalesce(max(id),0) from messages where chat_id=$1 and role in ('user','assistant','thinking','tool')")
        .bind(chat).fetch_one(database.pool()).await?)
}

pub(crate) async fn attachment_context_payload(
    database: &Database,
    chat: i64,
    content: &str,
    call: Option<&str>,
) -> anyhow::Result<Option<String>> {
    Ok(sqlx::query_scalar("select provider_payload_json from messages where chat_id=$1 and json_valid(provider_payload_json) and json_extract(provider_payload_json,'$.content')=$2 and json_extract(provider_payload_json,'$.tool_call_id') is $3 and instr(provider_payload_json,'attachment://')>0 order by id desc limit 1")
        .bind(chat).bind(content).bind(call).fetch_optional(database.pool()).await?)
}

/// Reconstruct inference from the latest usable checkpoint, not its archived
/// prefix. Native checkpoints are skipped only for an explicit harness rebuild.
/// Full history remains available through load_chat and transcript pagination.
pub(crate) async fn load_context(
    database: &Database,
    chat_id: i64,
    native: bool,
) -> anyhow::Result<(Vec<StoredMessage>, bool)> {
    let (start, has_captures): (i64, bool) = sqlx::query_as(
        "select coalesce((select max(id) from messages where chat_id=$1 and role='runtime_compaction' and provider_payload_json is not null and ($2 or coalesce(json_extract(provider_payload_json,'$.mode'),'harness')<>'native')),0),exists(select 1 from messages where chat_id=$1 and role='runtime_injection')"
    ).bind(chat_id).bind(native).fetch_one(database.pool()).await?;
    let rows = sqlx::query_as(
        "select id, chat_id, role, content, tool_name, tool_title, tool_target, tool_success, provider_payload_json, tool_presentation_json, attachments_json, bot_id, steered from messages where chat_id=$1 and (id >= $2 or id=(select max(id) from messages where chat_id=$1 and role='tool' and tool_name=$3)) order by id"
    ).bind(chat_id).bind(start).bind(crate::instructions::TOOL_NAME).fetch_all(database.pool()).await?;
    Ok((decode_messages(rows)?, has_captures))
}

/// Provider continuation rows from the effective checkpoint onward, read in the
/// chat admission writer so refusal cannot consume the next message or draft.
pub(crate) async fn replay_payloads_in(
    tx: &mut crate::storage::db::Transaction<'_>,
    chat: i64,
    bot: Option<&str>,
) -> anyhow::Result<Vec<(String, String)>> {
    // Another bot's private provider state is never replayed to this bot: it reads that
    // bot's replies as plain named text instead.
    Ok(sqlx::query_as("select role,provider_payload_json from messages where chat_id=$1 and ($2 is null or bot_id is null or bot_id=$2) and provider_payload_json is not null and id>=coalesce((select max(id) from messages where chat_id=$1 and role='runtime_compaction' and provider_payload_json is not null),0) order by id")
        .bind(chat).bind(bot).fetch_all(&mut **tx.transaction_mut()).await?)
}

fn decode_messages(rows: Vec<MessageRow>) -> anyhow::Result<Vec<StoredMessage>> {
    Ok(rows
        .into_iter()
        .map(
            |(
                id,
                chat_id,
                role,
                content,
                tool_name,
                tool_title,
                tool_target,
                tool_success,
                provider_payload_json,
                tool_presentation_json,
                attachments_json,
                bot_id,
                steered,
            )|
             -> anyhow::Result<StoredMessage> {
                Ok(StoredMessage {
                    steered,
                    attachments: attachments_json
                        .as_deref()
                        .map(serde_json::from_str)
                        .transpose()?
                        .unwrap_or_default(),
                    id,
                    chat_id,
                    role,
                    content,
                    tool_name,
                    tool_title,
                    tool_target,
                    tool_success: tool_success.map(|value| value != 0),
                    provider_payload_json,
                    tool_presentation_json,
                    bot_id,
                })
            },
        )
        .collect::<anyhow::Result<Vec<_>>>()?)
}

pub async fn save_message(database: &Database, message: &StoredMessage) -> anyhow::Result<i64> {
    let mut transaction = database.write_transaction().await?;
    let id = save_message_in(&mut transaction, message).await?;
    transaction.commit().await?;
    Ok(id)
}

/// Existing canonical append and chat touch, inside its caller's SAME writer.
/// No own commit, provenance decision, admission or alternate transcript.
pub(crate) async fn save_message_in(
    transaction: &mut crate::storage::db::Transaction<'_>,
    message: &StoredMessage,
) -> anyhow::Result<i64> {
    let query = "insert into messages (chat_id, role, content, tool_name, tool_title, tool_target, tool_success, provider_payload_json, tool_presentation_json, attachments_json, bot_id, steered) values ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)";
    let attachments = (!message.attachments.is_empty())
        .then(|| serde_json::to_string(&message.attachments))
        .transpose()?;
    let id = sqlx::query(query)
        .bind(message.chat_id)
        .bind(&message.role)
        .bind(&message.content)
        .bind(&message.tool_name)
        .bind(&message.tool_title)
        .bind(&message.tool_target)
        .bind(message.tool_success.map(i64::from))
        .bind(&message.provider_payload_json)
        .bind(&message.tool_presentation_json)
        .bind(&attachments)
        .bind(&message.bot_id)
        .bind(message.steered)
        .execute(&mut **transaction.transaction_mut())
        .await?
        .last_insert_rowid();
    sqlx::query("update chats set updated_at=current_timestamp where id=$1")
        .bind(message.chat_id)
        .execute(&mut **transaction.transaction_mut())
        .await?;
    super::sidebar::publish_chat_change(transaction, message.chat_id).await?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::db::queries::{conversations, identity, runs};
    use kanto_contracts::events::{AppEvent, ChangeDomain};

    #[tokio::test]
    async fn sidebar_publishes_completed_messages_not_streamed_deltas() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        crate::storage::db::migrations::canonical::migrate(&db)
            .await
            .unwrap();
        identity::create_local_owner(&db, "owner", "owner", 1)
            .await
            .unwrap();
        let chat = conversations::create_chat(&db, "Chat").await.unwrap();
        runs::fixture::insert_agent_run(&db, "run", chat, "{}")
            .await
            .unwrap();
        let mut events = db.signals().subscribe();
        for text in ["One", " two"] {
            let delta = kanto_contracts::runs::AgentEvent::AssistantDelta { text: text.into() };
            runs::append_agent_event(&db, "run", &serde_json::to_string(&delta).unwrap())
                .await
                .unwrap();
            assert!(events.try_recv().is_err());
        }
        runs::reasoning::persist_answer_segment(&db, "run", "One two", None)
            .await
            .unwrap();
        let event = events.try_recv().unwrap();
        assert_eq!(event.principal, "owner");
        assert_eq!(
            event.event,
            AppEvent::DataChanged {
                domain: ChangeDomain::Sidebar
            }
        );
        assert!(events.try_recv().is_err());
        assert_eq!(load_chat(&db, chat).await.unwrap().len(), 1);
    }
}

/// Mark a row a run just wrote as that run's bot's. Runs without a bot leave it empty.
pub(crate) async fn attribute_to_run(
    transaction: &mut crate::storage::db::Transaction<'_>,
    message_id: i64,
    run_id: &str,
) -> anyhow::Result<()> {
    sqlx::query("update messages set bot_id=(select json_extract(request_json,'$.bot_id') from agent_runs where id=$2) where id=$1")
        .bind(message_id)
        .bind(run_id)
        .execute(&mut **transaction.transaction_mut())
        .await?;
    Ok(())
}

/// Last stored runtime tail payload for a chat/agent/path/directory triple.
pub async fn runtime_tail_payload(
    database: &Database,
    chat_id: i64,
    agent: &str,
    path: &str,
    directory: Option<&String>,
) -> anyhow::Result<Option<String>> {
    let query = "select substr(provider_payload_json,1,524289) from messages where chat_id=$1 and role='runtime_tail' and json_extract(provider_payload_json,'$.agent')=$2 and json_extract(provider_payload_json,'$.path')=$3 and json_extract(provider_payload_json,'$.directory')=$4 order by id desc limit 1";
    {
        let pool = database.pool();
        Ok(sqlx::query_scalar(query)
            .bind(chat_id)
            .bind(agent)
            .bind(path)
            .bind(directory)
            .fetch_optional(pool)
            .await?)
    }
}

/// Whether the newest answer is at least as new as the newest compaction row.
pub async fn usage_is_current(database: &Database, chat_id: i64) -> anyhow::Result<bool> {
    let query = "select coalesce((select max(id) from messages where chat_id=$1 and role='assistant'),0) >= coalesce((select max(id) from messages where chat_id=$1 and role='runtime_compaction' and provider_payload_json is not null),0)";
    {
        let pool = database.pool();
        Ok(sqlx::query_scalar(query)
            .bind(chat_id)
            .fetch_one(pool)
            .await?)
    }
}

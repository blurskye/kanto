//! Call rows and exactly-once turn receipts. Domain owners supply authority and
//! transaction boundaries; no frame, PCM or raw original caller is stored.
use crate::storage::db::{Database, Transaction};
use kanto_contracts::{
    conversations::calls::*,
    providers::wire::{ChatContentPart, ChatMessage, ChatRole},
};

/// Delete ended media history, retaining start identities so late retries
/// cannot reopen a call in a deleted conversation.
pub(crate) async fn delete_chat_in(tx: &mut Transaction<'_>, chat: i64) -> anyhow::Result<bool> {
    let active: bool = sqlx::query_scalar(
        "select exists(select 1 from conversation_calls where chat_id=$1 and state='active')",
    )
    .bind(chat)
    .fetch_one(&mut **tx.transaction_mut())
    .await?;
    if active {
        return Ok(false);
    }
    sqlx::query("insert into conversation_call_refusals(id,principal_id,origin_hash,intent_hash,message) select id,principal_id,origin_hash,intent_hash,'This conversation was deleted. Start a new call in another chat.' from conversation_calls where chat_id=$1")
        .bind(chat).execute(&mut **tx.transaction_mut()).await?;
    sqlx::query("delete from conversation_voice_turns where call_id in (select id from conversation_calls where chat_id=$1)")
        .bind(chat).execute(&mut **tx.transaction_mut()).await?;
    sqlx::query("delete from conversation_calls where chat_id=$1")
        .bind(chat)
        .execute(&mut **tx.transaction_mut())
        .await?;
    Ok(true)
}

pub(crate) async fn insert(
    tx: &mut Transaction<'_>,
    principal: &str,
    view: &CallView,
    intent: &StartCall,
    intent_hash: &str,
    origin_hash: &str,
) -> anyhow::Result<bool> {
    let busy:bool=sqlx::query_scalar("select exists(select 1 from conversation_calls where state='active' and (chat_id=$1 or principal_id=$2))").bind(view.chat_id).bind(principal).fetch_one(&mut **tx.transaction_mut()).await?;
    if busy {
        return Ok(false);
    }
    sqlx::query("insert into conversation_calls(id,chat_id,principal_id,view_json,intent_json,state,ends_at,intent_hash,origin_hash) values($1,$2,$3,$4,$5,'active',$6,$7,$8)")
        .bind(&view.id).bind(view.chat_id).bind(principal).bind(serde_json::to_string(view)?).bind(serde_json::to_string(intent)?).bind(view.ends_at).bind(intent_hash).bind(origin_hash).execute(&mut **tx.transaction_mut()).await?;
    Ok(true)
}
pub(crate) async fn require_live(
    tx: &mut Transaction<'_>,
    principal: &str,
    id: &str,
    chat: i64,
) -> anyhow::Result<()> {
    let active:bool=sqlx::query_scalar("select exists(select 1 from conversation_calls where id=$1 and principal_id=$2 and chat_id=$3 and state='active' and ends_at>$4)")
        .bind(id).bind(principal).bind(chat).bind(crate::storage::unix_timestamp()? as i64).fetch_one(&mut **tx.transaction_mut()).await?;
    anyhow::ensure!(active, "Call ended before voice admission.");
    Ok(())
}
pub(crate) async fn end(database: &Database, view: &CallView) -> anyhow::Result<()> {
    sqlx::query(
        "update conversation_calls set state=$2,view_json=$3 where id=$1 and state='active'",
    )
    .bind(&view.id)
    .bind(if view.state == CallState::Unknown {
        "unknown"
    } else {
        "ended"
    })
    .bind(serde_json::to_string(view)?)
    .execute(database.pool())
    .await?;
    Ok(())
}
pub async fn recover(database: &Database) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    let rows: Vec<String> =
        sqlx::query_scalar("select view_json from conversation_calls where state='active'")
            .fetch_all(&mut **tx.transaction_mut())
            .await?;
    for raw in rows {
        let mut view: CallView = serde_json::from_str(&raw)?;
        view.state = CallState::Ended;
        view.end_reason = Some(CallEndReason::RuntimeRestarted);
        sqlx::query("update conversation_calls set state='ended',view_json=$2 where id=$1 and state='active'").bind(&view.id).bind(serde_json::to_string(&view)?).execute(&mut **tx.transaction_mut()).await?;
    }
    // No retained PCM survives a restart. Accepted runs remain normal run-owner
    // recovery work; their transport refuses missing audio before new effects.
    tx.commit().await
}
pub(crate) async fn active_run(
    database: &Database,
    chat: i64,
) -> anyhow::Result<Option<(String, Option<String>)>> {
    Ok(sqlx::query_as("select id,json_extract(request_json,'$.voice_call') from agent_runs where chat_id=$1 and parent_run_id is null and lifecycle_status in ('queued','running','waiting') order by created_at desc limit 1").bind(chat).fetch_optional(database.pool()).await?)
}
pub(crate) async fn turn_accepted(
    database: &Database,
    principal: &str,
    call: &str,
    turn: u32,
) -> anyhow::Result<bool> {
    Ok(sqlx::query_scalar("select exists(select 1 from conversation_voice_turns t join conversation_calls c on c.id=t.call_id where c.principal_id=$1 and t.call_id=$2 and t.turn=$3)")
        .bind(principal).bind(call).bind(i64::from(turn)).fetch_one(database.pool()).await?)
}

pub(crate) async fn receipt(
    database: &Database,
    principal: &str,
    call: &str,
    turn: u32,
    hash: &str,
) -> anyhow::Result<Option<VoiceTurnReceipt>> {
    let row:Option<(String,bool,String)>=sqlx::query_as("select t.run_id,t.steering,t.sha256 from conversation_voice_turns t join conversation_calls c on c.id=t.call_id where c.principal_id=$1 and t.call_id=$2 and t.turn=$3")
        .bind(principal).bind(call).bind(i64::from(turn)).fetch_optional(database.pool()).await?;
    row.map(|(run_id, steering, old)| {
        anyhow::ensure!(
            old == hash,
            "Turn number already belongs to different audio."
        );
        Ok(VoiceTurnReceipt {
            turn,
            run_id,
            steering,
        })
    })
    .transpose()
}
pub(crate) async fn accept_turn(
    tx: &mut Transaction<'_>,
    call: &str,
    input: &crate::conversations::calls::VoiceInput,
    run: &str,
    steering: bool,
    message: Option<i64>,
    sequence: Option<i64>,
) -> anyhow::Result<()> {
    sqlx::query("insert into conversation_voice_turns(call_id,turn,sha256,duration_ms,run_id,steering,message_id,steering_sequence) values($1,$2,$3,$4,$5,$6,$7,$8)")
        .bind(call).bind(i64::from(input.turn)).bind(&input.sha256).bind(i64::from(input.duration_ms)).bind(run).bind(steering).bind(message).bind(sequence).execute(&mut **tx.transaction_mut()).await?;
    if let Some(message) = message {
        install_message(tx, call, input.turn, input.duration_ms, message).await?;
    }
    Ok(())
}
async fn install_message(
    tx: &mut Transaction<'_>,
    call: &str,
    turn: u32,
    duration_ms: u32,
    message: i64,
) -> anyhow::Result<ChatMessage> {
    let mut value = ChatMessage::text(
        ChatRole::User,
        format!(
            "Voice message ({:.1} s) · not transcribed",
            f64::from(duration_ms) / 1000.0
        ),
    );
    value.content_parts.push(ChatContentPart::VoiceInput {
        call_id: call.into(),
        turn,
        duration_ms,
    });
    sqlx::query("update messages set provider_payload_json=$2 where id=$1")
        .bind(message)
        .bind(serde_json::to_string(&value)?)
        .execute(&mut **tx.transaction_mut())
        .await?;
    Ok(value)
}
pub(crate) async fn apply_steering(
    tx: &mut Transaction<'_>,
    run: &str,
    sequence: i64,
    message: i64,
) -> anyhow::Result<Option<ChatMessage>> {
    let row:Option<(String,i64,i64)>=sqlx::query_as("select call_id,turn,duration_ms from conversation_voice_turns where run_id=$1 and steering_sequence=$2 and message_id is null").bind(run).bind(sequence).fetch_optional(&mut **tx.transaction_mut()).await?;
    if let Some((call, turn, duration)) = row {
        let value = install_message(
            tx,
            &call,
            u32::try_from(turn)?,
            u32::try_from(duration)?,
            message,
        )
        .await?;
        sqlx::query(
            "update conversation_voice_turns set message_id=$3 where call_id=$1 and turn=$2",
        )
        .bind(call)
        .bind(turn)
        .bind(message)
        .execute(&mut **tx.transaction_mut())
        .await?;
        Ok(Some(value))
    } else {
        Ok(None)
    }
}
pub(crate) async fn fill_transcript(
    tx: &mut Transaction<'_>,
    call: &str,
    turn: u32,
    text: &str,
) -> anyhow::Result<()> {
    anyhow::ensure!(text.len() <= 128 * 1024, "Input transcript exceeds bound.");
    let message:Option<i64>=sqlx::query_scalar("update conversation_voice_turns set transcript=$3 where call_id=$1 and turn=$2 and transcript is null returning message_id").bind(call).bind(i64::from(turn)).bind(text).fetch_optional(&mut **tx.transaction_mut()).await?.flatten();
    if let Some(id) = message {
        sqlx::query("update messages set content=$2,provider_payload_json=json_set(provider_payload_json,'$.content',$2) where id=$1 and role='user'").bind(id).bind(text).execute(&mut **tx.transaction_mut()).await?;
    }
    Ok(())
}

pub(crate) async fn transcription_state(
    database: &Database,
    call: &str,
    turn: u32,
    run: &str,
) -> anyhow::Result<Option<String>> {
    Ok(sqlx::query_scalar(
        "select transcription_state from conversation_voice_turns where call_id=$1 and turn=$2 and run_id=$3",
    )
    .bind(call)
    .bind(i64::from(turn))
    .bind(run)
    .fetch_optional(database.pool())
    .await?)
}
pub(crate) async fn claim_transcription(
    tx: &mut Transaction<'_>,
    call: &str,
    turn: u32,
    run: &str,
) -> anyhow::Result<()> {
    let count=sqlx::query("update conversation_voice_turns set transcription_state='dispatching' where call_id=$1 and turn=$2 and run_id=$3 and transcription_state='not_started'").bind(call).bind(i64::from(turn)).bind(run).execute(&mut **tx.transaction_mut()).await?.rows_affected();
    anyhow::ensure!(
        count == 1,
        "Transcription was already accepted; unknown input is never replayed."
    );
    Ok(())
}
pub(crate) async fn settle_transcription(
    tx: &mut Transaction<'_>,
    call: &str,
    turn: u32,
    usage: Option<&serde_json::Value>,
) -> anyhow::Result<()> {
    sqlx::query("update conversation_voice_turns set transcription_state=$3,transcription_usage_json=$4 where call_id=$1 and turn=$2 and transcription_state='dispatching'").bind(call).bind(i64::from(turn)).bind(if usage.is_some(){"completed"}else{"unknown"}).bind(usage.map(serde_json::to_string).transpose()?).execute(&mut **tx.transaction_mut()).await?;
    Ok(())
}

pub(crate) struct StartRecord {
    pub result: CallStart,
    pub intent_hash: Option<String>,
    pub origin_hash: String,
}
/// Both outcome tables share the acceptance writer. A foreign principal or a
/// contradictory identity is unavailable, never another opportunity to insert.
pub(crate) async fn start_record(
    tx: &mut Transaction<'_>,
    principal: &str,
    id: &str,
) -> anyhow::Result<Option<StartRecord>> {
    let rows:Vec<(String,Option<String>,Option<String>,Option<String>,String)>=sqlx::query_as("select principal_id,view_json,null,intent_hash,origin_hash from conversation_calls where id=$1 union all select principal_id,null,message,intent_hash,origin_hash from conversation_call_refusals where id=$1").bind(id).fetch_all(&mut **tx.transaction_mut()).await?;
    anyhow::ensure!(rows.len() <= 1, "Call operation identity is unavailable.");
    rows.into_iter()
        .next()
        .map(|(owner, view, message, intent_hash, origin_hash)| {
            anyhow::ensure!(
                owner == principal,
                "Call operation belongs to another original caller."
            );
            let result = match (view, message) {
                (Some(view), None) => CallStart::Accepted(serde_json::from_str(&view)?),
                (None, Some(message)) => CallStart::Refused {
                    call_id: id.into(),
                    message,
                },
                _ => anyhow::bail!("Call operation outcome is unavailable."),
            };
            Ok(StartRecord {
                result,
                intent_hash,
                origin_hash,
            })
        })
        .transpose()
}
pub(crate) async fn refuse_in(
    tx: &mut Transaction<'_>,
    principal: &str,
    id: &str,
    origin: &str,
    intent: Option<&str>,
    message: &str,
) -> anyhow::Result<()> {
    sqlx::query("insert into conversation_call_refusals(id,principal_id,origin_hash,intent_hash,message) values($1,$2,$3,$4,$5)").bind(id).bind(principal).bind(origin).bind(intent).bind(message).execute(&mut **tx.transaction_mut()).await?;
    Ok(())
}
/// Settles an active or unknown call as hung up by its owner. Any other state is left alone, and
/// a row that does not settle fails the request instead of reporting an ended call.
pub(crate) async fn hang_up_in(tx: &mut Transaction<'_>, view: &CallView) -> anyhow::Result<()> {
    let settled=sqlx::query("update conversation_calls set state='ended',view_json=$2 where id=$1 and state in ('active','unknown')").bind(&view.id).bind(serde_json::to_string(view)?).execute(&mut **tx.transaction_mut()).await?.rows_affected();
    anyhow::ensure!(
        settled == 1,
        "Call changed before it could be ended; nothing was ended."
    );
    Ok(())
}

pub(crate) async fn pending_transcriptions(
    tx: &mut Transaction<'_>,
) -> anyhow::Result<Vec<(String, i64, String)>> {
    Ok(sqlx::query_as("select t.call_id,t.turn,c.principal_id from conversation_voice_turns t join conversation_calls c on c.id=t.call_id where t.transcription_state='dispatching'").fetch_all(&mut **tx.transaction_mut()).await?)
}

/// Frozen call route for an already admitted run. Media origin proof remains
/// with the live media owner; this read grants no run or provider authority.
pub(crate) async fn binding(
    database: &Database,
    principal: &str,
    id: &str,
) -> anyhow::Result<CallView> {
    let raw: String = sqlx::query_scalar(
        "select view_json from conversation_calls where id=$1 and principal_id=$2",
    )
    .bind(id)
    .bind(principal)
    .fetch_optional(database.pool())
    .await?
    .ok_or_else(|| anyhow::anyhow!("Admitted voice call binding is unavailable."))?;
    Ok(serde_json::from_str(&raw)?)
}

use crate::storage::db::{Database, Transaction};
use kanto_contracts::runs::{ResumeTrigger, ResumedRun, UsageLimitResume};

// The settlement event is the source of the stopped route and reset time,
// including for runs that stopped before this migration.
pub(crate) const STOP: &str = "(select json_extract(e.event_json,'$.stop') from agent_run_events e where e.run_id=r.id and json_extract(e.event_json,'$.type')='run_failed' and json_extract(e.event_json,'$.user_started')=1 and json_extract(e.event_json,'$.stop.type')='usage_limit' order by e.sequence desc limit 1)";
const ELIGIBLE: &str = "r.lifecycle_status='failed' and r.parent_run_id is null and r.resumed_at is null
    and r.rowid=(select max(l.rowid) from agent_runs l where l.chat_id=r.chat_id and l.parent_run_id is null)
    and not exists(select 1 from task_executions t join agent_runs a on a.id=t.run_id where a.chat_id=r.chat_id)";

pub(crate) async fn target_in(
    tx: &mut Transaction<'_>,
    run: &str,
) -> anyhow::Result<Option<(i64, String, UsageLimitResume)>> {
    let mut q = sqlx::QueryBuilder::new(format!(
        "select r.chat_id,r.request_json,{STOP} as stop,r.resume_at_reset from agent_runs r where r.id=$1 and {ELIGIBLE} and stop is not null"
    ));
    let row: Option<(i64, String, String, bool)> = q
        .build_query_as()
        .bind(run)
        .fetch_optional(&mut **tx.transaction_mut())
        .await?;
    row.map(|(chat, request, stop, on)| {
        Ok((chat, request, state(&stop, on, None, None, "unknown")?))
    })
    .transpose()
}

pub(crate) fn state(
    raw: &str,
    resume_at_reset: bool,
    at: Option<i64>,
    account_label: Option<String>,
    trigger: &str,
) -> anyhow::Result<UsageLimitResume> {
    Ok(UsageLimitResume {
        stop: serde_json::from_str(raw)?,
        resume_at_reset,
        resumed: at.zip(account_label).map(|(at, account_label)| ResumedRun {
            at,
            account_label,
            trigger: match trigger {
                "at_reset" => ResumeTrigger::AtReset,
                "other_account" => ResumeTrigger::OtherAccount,
                _ => ResumeTrigger::Unknown,
            },
        }),
    })
}

/// Resolve only the canonical notice linked in the same transaction as settlement.
pub(crate) async fn transcript_notice(
    database: &Database,
    principal: &str,
    chat: i64,
    message: i64,
) -> anyhow::Result<Option<kanto_contracts::conversations::transcript::UsageLimitNotice>> {
    let mut sql = sqlx::QueryBuilder::new(format!("select r.id,{STOP},r.resume_at_reset,r.resumed_at,r.resumed_account_label,r.resumed_trigger
        from agent_runs r where r.terminal_message_id=$1 and r.chat_id=$2
        and json_extract(r.request_json,'$.execution_principal')=$3 and r.parent_run_id is null"));
    let value: Option<(
        String,
        Option<String>,
        bool,
        Option<i64>,
        Option<String>,
        String,
    )> = sql
        .build_query_as()
        .bind(message)
        .bind(chat)
        .bind(principal)
        .fetch_optional(database.pool())
        .await?;
    match value {
        Some((run_id, Some(raw), on, at, label, trigger)) => Ok(Some(
            kanto_contracts::conversations::transcript::UsageLimitNotice {
                run_id,
                state: state(&raw, on, at, label, &trigger)?,
            },
        )),
        _ => Ok(None),
    }
}

pub(crate) async fn title_in(tx: &mut Transaction<'_>, chat: i64) -> anyhow::Result<String> {
    Ok(sqlx::query_scalar("select title from chats where id=$1")
        .bind(chat)
        .fetch_one(&mut **tx.transaction_mut())
        .await?)
}

/// The successor inherited the stopped account and was admitted at or after the
/// reported reset. No elapsed timestamp by itself lifts verified exhaustion.
pub(crate) async fn continued_after_reset(
    database: &Database,
    run: &str,
) -> anyhow::Result<Option<i64>> {
    let mut q = sqlx::QueryBuilder::new(format!(
        "select cast(json_extract({STOP},'$.resets_at') as integer) from agent_runs n
         join agent_runs r on r.id=n.previous_run_id where n.id=$1 and r.resumed_at is not null
         and json_extract(n.request_json,'$.preferred_account_id')=json_extract({STOP},'$.account_id')
         and r.resumed_at>=json_extract({STOP},'$.resets_at')"
    ));
    Ok(q.build_query_scalar()
        .bind(run)
        .fetch_optional(database.pool())
        .await?)
}

pub(crate) async fn due(database: &Database, now: i64) -> anyhow::Result<Vec<String>> {
    let mut q = sqlx::QueryBuilder::new(format!(
        "select r.id from agent_runs r where r.resume_at_reset=1 and {ELIGIBLE}
         and json_extract({STOP},'$.resets_at')<=$1 order by r.rowid limit 32"
    ));
    Ok(q.build_query_scalar()
        .bind(now)
        .fetch_all(database.pool())
        .await?)
}

pub(crate) async fn set_flag_in(
    tx: &mut Transaction<'_>,
    run: &str,
    on: bool,
) -> anyhow::Result<()> {
    let changed = sqlx::query("update agent_runs set resume_at_reset=$2 where id=$1 and resumed_at is null and resume_at_reset<>$2")
        .bind(run).bind(on).execute(&mut **tx.transaction_mut()).await?.rows_affected();
    if changed != 0 {
        super::super::live::announce_run_change_in(tx, run).await?;
    }
    Ok(())
}

pub(crate) async fn record_in(
    tx: &mut Transaction<'_>,
    run: &str,
    next: &str,
    resumed: &ResumedRun,
) -> anyhow::Result<()> {
    let trigger = match resumed.trigger {
        ResumeTrigger::AtReset => "at_reset",
        ResumeTrigger::OtherAccount => "other_account",
        ResumeTrigger::Unknown => {
            anyhow::bail!("A new usage continuation must record its trigger.")
        }
    };
    sqlx::query("update agent_runs set resume_at_reset=0,resumed_at=$2,resumed_account_label=$3,resumed_trigger=$4 where id=$1")
        .bind(run).bind(resumed.at).bind(&resumed.account_label).bind(trigger)
        .execute(&mut **tx.transaction_mut()).await?;
    super::super::live::announce_run_change_in(tx, run).await?;
    super::super::live::announce_run_in(tx, next).await
}

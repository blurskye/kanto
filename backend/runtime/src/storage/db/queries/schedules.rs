//! Scoped schedule CAS and stable occurrence acceptance. SQLx stays in this owner.
use crate::storage::db::{Database, Transaction};
use kanto_contracts::schedules::*;
use kanto_contracts::tasks::TaskHandle;
pub(crate) mod authority;

#[derive(Clone)]
pub(crate) struct Record {
    pub id: String,
    pub principal: String,
    pub revision: i64,
    pub definition: ScheduleDefinition,
    pub retired: bool,
    pub next_at: Option<i64>,
}
type RecordRow = (String, String, i64, String, bool, Option<i64>);
fn record(row: RecordRow) -> anyhow::Result<Record> {
    let (id, principal, revision, json, retired, next_at) = row;
    Ok(Record {
        id,
        principal,
        revision,
        definition: stored_definition(&json)?,
        retired,
        next_at,
    })
}
// Older saved snapshots included an approval choice. Keep strict parsing for
// everything else, and never change the saved access level.
fn stored_definition(json: &str) -> anyhow::Result<ScheduleDefinition> {
    anyhow::ensure!(
        json.len() <= crate::schedules::MAX_SNAPSHOT_BYTES,
        "Schedule record exceeds storage bounds."
    );
    let mut definition: serde_json::Value = serde_json::from_str(json)?;
    if let Some(fields) = definition.as_object_mut() {
        fields.remove("approval");
    }
    Ok(serde_json::from_value(definition)?)
}
pub(crate) async fn enabled(tx: &mut Transaction<'_>, principal: &str) -> anyhow::Result<bool> {
    Ok(sqlx::query_scalar(
        "select exists(select 1 from users where id=$1 and enabled=true and role='admin')",
    )
    .bind(principal)
    .fetch_one(&mut **tx.transaction_mut())
    .await?)
}
pub(crate) async fn load(
    tx: &mut Transaction<'_>,
    principal: &str,
    id: &str,
) -> anyhow::Result<Option<Record>> {
    let row: Option<RecordRow> = sqlx::query_as("select s.id,s.principal_id,s.revision,s.definition_json,s.retired,s.next_at from prompt_schedules s join users u on u.id=s.principal_id where s.principal_id=$1 and s.id=$2 and u.enabled=true and u.role='admin'")
        .bind(principal).bind(id).fetch_optional(&mut **tx.transaction_mut()).await?;
    row.map(record).transpose()
}
pub(crate) async fn list(
    database: &Database,
    principal: &str,
    after: Option<&str>,
) -> anyhow::Result<Vec<Record>> {
    let rows: Vec<RecordRow> = sqlx::query_as("select s.id,s.principal_id,s.revision,s.definition_json,s.retired,s.next_at from prompt_schedules s join users u on u.id=s.principal_id where s.principal_id=$1 and s.id>$2 and u.enabled=true and u.role='admin' order by s.id limit 33")
        .bind(principal).bind(after.unwrap_or("")).fetch_all(database.pool()).await?;
    rows.into_iter().map(record).collect()
}
pub(crate) async fn save(
    tx: &mut Transaction<'_>,
    principal: &str,
    input: &SaveSchedule,
    next: Option<i64>,
    now: i64,
) -> anyhow::Result<bool> {
    if !enabled(tx, principal).await? {
        return Ok(false);
    }
    let json = serde_json::to_string(&input.definition)?;
    let changed = if input.expected_revision == 0 {
        sqlx::query("insert into prompt_schedules(id,principal_id,revision,definition_json,paused,next_at,created_at,updated_at) values($1,$2,1,$3,$4,$5,$6,$6) on conflict(id) do nothing")
            .bind(&input.id).bind(principal).bind(&json).bind(input.definition.paused).bind(next).bind(now)
            .execute(&mut **tx.transaction_mut()).await?.rows_affected()
    } else {
        sqlx::query("update prompt_schedules set revision=revision+1,definition_json=$1,paused=$2,next_at=$3,updated_at=$4 where id=$5 and principal_id=$6 and revision=$7 and retired=false")
            .bind(&json).bind(input.definition.paused).bind(next).bind(now).bind(&input.id).bind(principal).bind(input.expected_revision)
            .execute(&mut **tx.transaction_mut()).await?.rows_affected()
    };
    if changed == 1 {
        suppress_pending(tx, &input.id, "Schedule changed before work admission.").await?;
        tx.touch(principal);
    }
    Ok(changed == 1)
}
pub(crate) async fn timing_consumed(
    tx: &mut Transaction<'_>,
    principal: &str,
    id: &str,
    timing: &ScheduleTiming,
) -> anyhow::Result<bool> {
    Ok(sqlx::query_scalar("select exists(select 1 from prompt_schedule_occurrences where principal_id=$1 and schedule_id=$2 and manual=false and json_extract(definition_json,'$.timing')=json($3))")
        .bind(principal).bind(id).bind(serde_json::to_string(timing)?)
        .fetch_one(&mut **tx.transaction_mut()).await?)
}

pub(crate) async fn retire(
    tx: &mut Transaction<'_>,
    principal: &str,
    input: &ScheduleMutation,
    now: i64,
) -> anyhow::Result<bool> {
    if !enabled(tx, principal).await? {
        return Ok(false);
    }
    let changed = sqlx::query("update prompt_schedules set revision=revision+1,retired=true,next_at=null,updated_at=$1 where id=$2 and principal_id=$3 and revision=$4 and retired=false")
        .bind(now).bind(&input.id).bind(principal).bind(input.expected_revision).execute(&mut **tx.transaction_mut()).await?.rows_affected();
    if changed == 1 {
        suppress_pending(tx, &input.id, "Schedule removed before work admission.").await?;
        tx.touch(principal);
    }
    Ok(changed == 1)
}
async fn suppress_pending(tx: &mut Transaction<'_>, id: &str, reason: &str) -> anyhow::Result<()> {
    sqlx::query("update prompt_schedule_occurrences set state='skipped',reason=$1 where schedule_id=$2 and state='queued'")
        .bind(reason).bind(id).execute(&mut **tx.transaction_mut()).await?;
    Ok(())
}
/// Fair bounded scan by stable schedule ID; no one overdue schedule starves others.
pub(crate) async fn due_page(
    database: &Database,
    now: i64,
    after: &str,
) -> anyhow::Result<Vec<Record>> {
    let rows: Vec<RecordRow> = sqlx::query_as("select s.id,s.principal_id,s.revision,s.definition_json,s.retired,s.next_at from prompt_schedules s join users u on u.id=s.principal_id where s.paused=false and s.retired=false and s.next_at<=$1 and s.id>$2 and u.enabled=true and u.role='admin' order by s.id limit 32")
        .bind(now).bind(after).fetch_all(database.pool()).await?;
    rows.into_iter().map(record).collect()
}
pub(crate) struct NewOccurrence<'a> {
    pub id: &'a str,
    pub operation: &'a str,
    pub intent_hash: &'a str,
    pub due: i64,
    pub now: i64,
    pub omitted: u32,
    pub state: OccurrenceState,
    pub reason: Option<&'a str>,
    pub manual_key: Option<&'a str>,
    /// Root run whose settled outcome created this occurrence; None for timed and manual.
    pub source_run: Option<&'a str>,
}
fn state_name(state: OccurrenceState) -> &'static str {
    match state {
        OccurrenceState::Queued => "queued",
        OccurrenceState::Admitting => "admitting",
        OccurrenceState::CheckingAdmission => "checking_admission",
        OccurrenceState::Submitted => "submitted",
        OccurrenceState::Skipped => "skipped",
        OccurrenceState::Blocked => "blocked",
    }
}
fn state_value(state: &str) -> anyhow::Result<OccurrenceState> {
    Ok(match state {
        "queued" => OccurrenceState::Queued,
        "admitting" => OccurrenceState::Admitting,
        "checking_admission" => OccurrenceState::CheckingAdmission,
        "submitted" => OccurrenceState::Submitted,
        "pending_confirmation" | "skipped" => OccurrenceState::Skipped,
        "blocked" => OccurrenceState::Blocked,
        _ => anyhow::bail!("Unknown schedule occurrence state."),
    })
}
pub(crate) async fn active(tx: &mut Transaction<'_>, schedule: &str) -> anyhow::Result<bool> {
    // Missing run linkage or lifecycle facts are uncertainty, not a free slot.
    // Follow unfinished attempts and command owners through previous_run_id;
    // commands may outlive their completed root or worker attempt.
    Ok(sqlx::query_scalar("select exists(select 1 from prompt_schedule_occurrences o left join agent_runs r on r.id=o.run_id where o.schedule_id=$1 and (o.state in ('admitting','checking_admission') or (o.state='submitted' and (r.id is null or r.lifecycle_status not in ('completed','failed','cancelled','interrupted') or exists(select 1 from agent_runs child where child.root_run_id=o.run_id and child.lifecycle_status not in ('completed','failed','cancelled','interrupted')))))) or exists(with recursive unfinished(id,previous) as (select root.id,root.previous_run_id from agent_runs n join agent_runs root on root.id=coalesce(n.root_run_id,n.id) where n.lifecycle_status not in ('completed','failed','cancelled','interrupted') or exists(select 1 from background_jobs j where j.started_by_run_id=n.id and j.status='running') union all select p.id,p.previous_run_id from unfinished u join agent_runs p on p.id=u.previous) select 1 from unfinished u join prompt_schedule_occurrences o on o.run_id=u.id where o.schedule_id=$1 and o.state='submitted')")
        .bind(schedule).fetch_one(&mut **tx.transaction_mut()).await?)
}
pub(crate) async fn waiting(tx: &mut Transaction<'_>, schedule: &str) -> anyhow::Result<bool> {
    Ok(sqlx::query_scalar("select exists(select 1 from prompt_schedule_occurrences where schedule_id=$1 and state='queued')")
        .bind(schedule).fetch_one(&mut **tx.transaction_mut()).await?)
}
pub(crate) async fn insert_occurrence(
    tx: &mut Transaction<'_>,
    schedule: &Record,
    input: &NewOccurrence<'_>,
) -> anyhow::Result<bool> {
    let changed = sqlx::query("insert into prompt_schedule_occurrences(id,schedule_id,principal_id,schedule_revision,due_at,observed_at,manual,omitted,state,reason,definition_json,operation_id,manual_key,intent_hash,source_run_id) values($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15) on conflict(id) do nothing")
        .bind(input.id).bind(&schedule.id).bind(&schedule.principal).bind(schedule.revision).bind(input.due).bind(input.now)
        .bind(input.manual_key.is_some()).bind(i64::from(input.omitted)).bind(state_name(input.state)).bind(input.reason)
        .bind(serde_json::to_string(&schedule.definition)?).bind(input.operation).bind(input.manual_key).bind(input.intent_hash).bind(input.source_run)
        .execute(&mut **tx.transaction_mut()).await?.rows_affected();
    if changed == 1 {
        tx.touch(&schedule.principal);
    }
    Ok(changed == 1)
}
/// The owner and project a settled root run was admitted under, from its own
/// durable request. Children and runs without both facts never trigger work.
pub(crate) async fn root_run_scope_in(
    tx: &mut Transaction<'_>,
    run: &str,
) -> anyhow::Result<Option<(String, String)>> {
    let row: Option<(Option<String>, Option<String>)> = sqlx::query_as("select json_extract(r.request_json,'$.execution_principal'),json_extract(r.request_json,'$.workspace_id') from agent_runs r where r.id=$1 and r.parent_run_id is null and json_valid(r.request_json)")
        .bind(run)
        .fetch_optional(&mut **tx.transaction_mut())
        .await?;
    Ok(row.and_then(|(principal, project)| Some((principal?, project?))))
}
/// Enabled project-work triggers the owner saved for this project. The domain
/// chooses the outcome and applies the lineage guard.
pub(crate) async fn event_candidates_in(
    tx: &mut Transaction<'_>,
    principal: &str,
    project: &str,
) -> anyhow::Result<Vec<Record>> {
    let rows: Vec<RecordRow> = sqlx::query_as("select s.id,s.principal_id,s.revision,s.definition_json,s.retired,s.next_at from prompt_schedules s join users u on u.id=s.principal_id where s.principal_id=$1 and s.paused=false and s.retired=false and json_extract(s.definition_json,'$.timing.kind')='after_project_work' and json_extract(s.definition_json,'$.project_directory_id')=$2 and u.enabled=true and u.role='admin' order by s.id")
        .bind(principal)
        .bind(project)
        .fetch_all(&mut **tx.transaction_mut())
        .await?;
    rows.into_iter().map(record).collect()
}
/// Event occurrences are idempotent per schedule revision and source run.
pub(crate) async fn event_recorded_in(
    tx: &mut Transaction<'_>,
    schedule: &str,
    revision: i64,
    run: &str,
) -> anyhow::Result<bool> {
    Ok(sqlx::query_scalar("select exists(select 1 from prompt_schedule_occurrences where schedule_id=$1 and schedule_revision=$2 and source_run_id=$3)")
        .bind(schedule)
        .bind(revision)
        .bind(run)
        .fetch_one(&mut **tx.transaction_mut())
        .await?)
}
/// True when this run's chat lineage reaches an event-admitted occurrence. The walk
/// follows earlier attempts and the chats that submitted each task, so helper tasks
/// and continuations of event work never start another event.
pub(crate) async fn event_origin_in(tx: &mut Transaction<'_>, run: &str) -> anyhow::Result<bool> {
    Ok(sqlx::query_scalar(EVENT_ORIGIN)
        .bind(run)
        .fetch_one(&mut **tx.transaction_mut())
        .await?)
}
/// Capture rows exist only for admitted work, so a queued or skipped trigger never
/// counts as an origin.
const EVENT_ORIGIN: &str = "with recursive attempts(id,previous_run_id,chat_id) as (select id,previous_run_id,chat_id from agent_runs where id=$1 union select p.id,p.previous_run_id,p.chat_id from agent_runs p join attempts a on p.id=a.previous_run_id), lineage(chat_id) as (select chat_id from attempts union select t.caller_chat_id from task_executions t join lineage l on t.chat_id=l.chat_id where t.caller_chat_id is not null) select exists(select 1 from lineage l join task_executions t on t.chat_id=l.chat_id join schedule_effect_authority_captures c on c.run_id in (with recursive attempts(id,previous_run_id) as (select id,previous_run_id from agent_runs where id=t.run_id union select r.id,r.previous_run_id from agent_runs r join attempts a on r.id=a.previous_run_id) select id from attempts) join prompt_schedule_occurrences o on o.id=c.occurrence_id where o.source_run_id is not null)";
/// Cursor advancement and occurrence insertion share the same writer transaction.
pub(crate) async fn advance(
    tx: &mut Transaction<'_>,
    original: &Record,
    next: Option<i64>,
) -> anyhow::Result<bool> {
    let changed = sqlx::query("update prompt_schedules set next_at=$1 where id=$2 and principal_id=$3 and revision=$4 and next_at=$5 and paused=false and retired=false and exists(select 1 from users where id=$3 and enabled=true and role='admin')")
        .bind(next).bind(&original.id).bind(&original.principal).bind(original.revision).bind(original.next_at)
        .execute(&mut **tx.transaction_mut()).await?.rows_affected();
    Ok(changed == 1)
}
#[derive(Clone)]
pub(crate) struct Occurrence {
    pub sequence: i64,
    pub principal: String,
    pub definition: ScheduleDefinition,
    pub operation: String,
    pub view: OccurrenceView,
}
type OccurrenceRow = (
    i64,
    String,
    String,
    String,
    i64,
    i64,
    i64,
    bool,
    i64,
    String,
    Option<String>,
    String,
    String,
    Option<String>,
);
fn occurrence(row: OccurrenceRow) -> anyhow::Result<Occurrence> {
    let (
        sequence,
        id,
        schedule,
        principal,
        revision,
        due,
        now,
        manual,
        omitted,
        state,
        reason,
        json,
        operation,
        source_run,
    ) = row;
    Ok(Occurrence {
        sequence,
        principal,
        definition: stored_definition(&json)?,
        operation,
        view: OccurrenceView {
            id,
            schedule_id: schedule,
            schedule_revision: revision,
            due_at: due,
            observed_at: now,
            manual,
            omitted: omitted.try_into()?,
            state: state_value(&state)?,
            reason,
            work: None,
            execution_status: None,
            result_through_message_id: None,
            source_run_id: source_run,
        },
    })
}
pub(crate) async fn find_occurrence(
    tx: &mut Transaction<'_>,
    principal: &str,
    id: &str,
) -> anyhow::Result<Option<Occurrence>> {
    let row: Option<OccurrenceRow> = sqlx::query_as("select sequence,id,schedule_id,principal_id,schedule_revision,due_at,observed_at,manual,omitted,state,reason,definition_json,operation_id,source_run_id from prompt_schedule_occurrences where principal_id=$1 and id=$2")
        .bind(principal).bind(id).fetch_optional(&mut **tx.transaction_mut()).await?;
    row.map(occurrence).transpose()
}
pub(crate) async fn manual_existing(
    tx: &mut Transaction<'_>,
    principal: &str,
    key: &str,
) -> anyhow::Result<Option<Occurrence>> {
    let row: Option<OccurrenceRow> = sqlx::query_as("select sequence,id,schedule_id,principal_id,schedule_revision,due_at,observed_at,manual,omitted,state,reason,definition_json,operation_id,source_run_id from prompt_schedule_occurrences where principal_id=$1 and manual_key=$2")
        .bind(principal).bind(key).fetch_optional(&mut **tx.transaction_mut()).await?;
    row.map(occurrence).transpose()
}
pub(crate) async fn ready_page(database: &Database, after: i64) -> anyhow::Result<Vec<Occurrence>> {
    let rows: Vec<OccurrenceRow> = sqlx::query_as("select sequence,id,schedule_id,principal_id,schedule_revision,due_at,observed_at,manual,omitted,state,reason,definition_json,operation_id,source_run_id from prompt_schedule_occurrences where state='queued' and sequence>$1 order by sequence limit 32")
        .bind(after).fetch_all(database.pool()).await?;
    rows.into_iter().map(occurrence).collect()
}
/// Only this winner may enter normal task admission. Admitting is durable intent,
/// so later schedule edits apply to future work, not this accepted snapshot.
pub(crate) async fn begin_admission(
    tx: &mut Transaction<'_>,
    occurrence: &Occurrence,
) -> anyhow::Result<bool> {
    let changed = sqlx::query("update prompt_schedule_occurrences set state='admitting',reason=null where id=$1 and state='queued' and exists(select 1 from prompt_schedules s join users u on u.id=s.principal_id where s.id=schedule_id and s.revision=schedule_revision and s.retired=false and u.enabled=true and u.role='admin' and (s.paused=false or manual=true))")
        .bind(&occurrence.view.id).execute(&mut **tx.transaction_mut()).await?.rows_affected();
    Ok(changed == 1)
}
pub(crate) async fn mark(
    tx: &mut Transaction<'_>,
    id: &str,
    from: OccurrenceState,
    to: OccurrenceState,
    reason: Option<&str>,
) -> anyhow::Result<bool> {
    let changed = sqlx::query(
        "update prompt_schedule_occurrences set state=$1,reason=$2 where id=$3 and state=$4",
    )
    .bind(state_name(to))
    .bind(reason)
    .bind(id)
    .bind(state_name(from))
    .execute(&mut **tx.transaction_mut())
    .await?
    .rows_affected()
        == 1;
    if changed {
        touch_occurrence(tx, id).await?;
    }
    Ok(changed)
}
/// A changed occurrence may add or clear its owner's schedule rows.
async fn touch_occurrence(tx: &mut Transaction<'_>, id: &str) -> anyhow::Result<()> {
    let owner: Option<String> =
        sqlx::query_scalar("select principal_id from prompt_schedule_occurrences where id=$1")
            .bind(id)
            .fetch_optional(&mut **tx.transaction_mut())
            .await?;
    if let Some(owner) = owner {
        tx.touch(&owner);
    }
    Ok(())
}
pub(crate) async fn bind_work(
    database: &Database,
    id: &str,
    handle: &TaskHandle,
) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    let changed=sqlx::query("update prompt_schedule_occurrences set state='submitted',reason=null,task_id=$1,chat_id=$2,run_id=$3 where id=$4 and state in ('admitting','checking_admission','submitted') and exists(select 1 from task_executions t where t.task_id=$1 and t.chat_id=$2 and exists(with recursive attempts(id,previous_run_id) as (select id,previous_run_id from agent_runs where id=t.run_id union select r.id,r.previous_run_id from agent_runs r join attempts a on r.id=a.previous_run_id) select 1 from attempts where id=$3) and t.principal_id=prompt_schedule_occurrences.principal_id and t.operation_id=prompt_schedule_occurrences.operation_id and t.intent_hash=prompt_schedule_occurrences.intent_hash and exists(select 1 from schedule_effect_authority_captures c where c.occurrence_id=prompt_schedule_occurrences.id and c.run_id in (with recursive attempts(id,previous_run_id) as (select id,previous_run_id from agent_runs where id=t.run_id union select r.id,r.previous_run_id from agent_runs r join attempts a on r.id=a.previous_run_id) select id from attempts) and c.principal_id=prompt_schedule_occurrences.principal_id))")
        .bind(handle.task_id).bind(handle.chat_id).bind(&handle.run_id).bind(id).execute(&mut **tx.transaction_mut()).await?.rows_affected();
    if changed != 1 {
        // A receipt for an ordinary task, even with the same operation and
        // intent, is not scheduled acceptance. Preserve real submitted rows.
        sqlx::query("update prompt_schedule_occurrences set state='blocked',reason='The committed task receipt does not prove this scheduled acceptance; no work was replayed.' where id=$1 and state in ('admitting','checking_admission') and exists(select 1 from task_executions t where t.principal_id=prompt_schedule_occurrences.principal_id and t.operation_id=prompt_schedule_occurrences.operation_id and (t.intent_hash<>prompt_schedule_occurrences.intent_hash or not exists(select 1 from schedule_effect_authority_captures c where c.occurrence_id=prompt_schedule_occurrences.id and c.run_id in (with recursive attempts(id,previous_run_id) as (select id,previous_run_id from agent_runs where id=t.run_id union select r.id,r.previous_run_id from agent_runs r join attempts a on r.id=a.previous_run_id) select id from attempts) and c.principal_id=prompt_schedule_occurrences.principal_id)))")
            .bind(id).execute(&mut **tx.transaction_mut()).await?;
        touch_occurrence(&mut tx, id).await?;
        tx.commit().await?;
        anyhow::bail!("Schedule task lineage could not be confirmed.");
    }
    crate::storage::db::queries::device_notifications::publish_schedule_result_in(&mut tx, id)
        .await?;
    tx.commit().await?;
    Ok(())
}
/// Recovery ONLY reconciles a durable submission; it never re-enters admission.
/// The existing task dispatcher owns queued/physical attempt recovery.
pub(crate) async fn recover(database: &Database) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    let recovered: Vec<String> = sqlx::query_scalar("update prompt_schedule_occurrences set task_id=(select t.task_id from task_executions t where t.principal_id=prompt_schedule_occurrences.principal_id and t.operation_id=prompt_schedule_occurrences.operation_id),chat_id=(select t.chat_id from task_executions t where t.principal_id=prompt_schedule_occurrences.principal_id and t.operation_id=prompt_schedule_occurrences.operation_id),run_id=(select c.run_id from schedule_effect_authority_captures c where c.occurrence_id=prompt_schedule_occurrences.id and c.principal_id=prompt_schedule_occurrences.principal_id),state='submitted',reason=null where id in (select o.id from prompt_schedule_occurrences o where o.state in ('admitting','checking_admission') and exists(select 1 from task_executions t where t.principal_id=o.principal_id and t.operation_id=o.operation_id and t.intent_hash=o.intent_hash and exists(select 1 from schedule_effect_authority_captures c where c.occurrence_id=o.id and c.run_id in (with recursive attempts(id,previous_run_id) as (select id,previous_run_id from agent_runs where id=t.run_id union select r.id,r.previous_run_id from agent_runs r join attempts a on r.id=a.previous_run_id) select id from attempts) and c.principal_id=o.principal_id)) order by o.sequence limit 32) returning id")
        .fetch_all(&mut **tx.transaction_mut()).await?;
    for id in recovered {
        crate::storage::db::queries::device_notifications::publish_schedule_result_in(&mut tx, &id)
            .await?;
    }
    sqlx::query("update prompt_schedule_occurrences set state='blocked',reason='Stable operation identity has a different intent or lacks this exact scheduled acceptance; no work was replayed.' where id in (select o.id from prompt_schedule_occurrences o join task_executions t on t.principal_id=o.principal_id and t.operation_id=o.operation_id where o.state in ('admitting','checking_admission') and (t.intent_hash<>o.intent_hash or not exists(select 1 from schedule_effect_authority_captures c where c.occurrence_id=o.id and c.run_id in (with recursive attempts(id,previous_run_id) as (select id,previous_run_id from agent_runs where id=t.run_id union select r.id,r.previous_run_id from agent_runs r join attempts a on r.id=a.previous_run_id) select id from attempts) and c.principal_id=o.principal_id)) order by o.sequence limit 32)")
        .execute(&mut **tx.transaction_mut()).await?;
    sqlx::query("update prompt_schedule_occurrences set state='checking_admission',reason='Admission outcome is not confirmed; no work was replayed.' where id in (select id from prompt_schedule_occurrences where state='admitting' order by sequence limit 32)")
        .execute(&mut **tx.transaction_mut()).await?;
    tx.commit().await?;
    Ok(())
}
/// Called by the sole dispatcher at startup or between completed admission
/// attempts, never concurrently with admission. Settle confirmed absence without
/// replaying work; bounded batches let the timer yield while recovering.
pub(crate) async fn resolve_absent_after_restart(database: &Database) -> anyhow::Result<u64> {
    let mut tx = database.write_transaction().await?;
    let changed=sqlx::query("update prompt_schedule_occurrences set state='blocked',reason='No task was accepted for this occurrence. This occurrence was not replayed.' where id in (select o.id from prompt_schedule_occurrences o where o.state in ('admitting','checking_admission') and not exists(select 1 from task_executions t where t.principal_id=o.principal_id and t.operation_id=o.operation_id) order by o.sequence limit 32)")
        .execute(&mut **tx.transaction_mut()).await?.rows_affected();
    tx.commit().await?;
    Ok(changed)
}
type ActivityRow = (
    i64,
    String,
    String,
    i64,
    i64,
    i64,
    bool,
    i64,
    String,
    Option<String>,
    Option<i64>,
    Option<i64>,
    Option<String>,
    Option<String>,
    Option<i64>,
    Option<String>,
);
fn activity(row: ActivityRow) -> anyhow::Result<(i64, OccurrenceView)> {
    let (
        sequence,
        id,
        schedule,
        revision,
        due,
        now,
        manual,
        omitted,
        state,
        reason,
        task,
        chat,
        run,
        status,
        result,
        source,
    ) = row;
    let work = match (task, chat, run) {
        (Some(task_id), Some(chat_id), Some(run_id)) => Some(TaskHandle {
            task_id,
            chat_id,
            run_id,
        }),
        (None, None, None) => None,
        _ => anyhow::bail!("Incomplete occurrence lineage."),
    };
    let status = status
        .map(|s| super::tasks::views::status_value(&s))
        .transpose()?;
    Ok((
        sequence,
        OccurrenceView {
            id,
            schedule_id: schedule,
            schedule_revision: revision,
            due_at: due,
            observed_at: now,
            manual,
            omitted: omitted.try_into()?,
            state: state_value(&state)?,
            reason,
            work,
            execution_status: status,
            result_through_message_id: result,
            source_run_id: source,
        },
    ))
}
pub(crate) async fn last_for_schedules(
    database: &Database,
    principal: &str,
    ids: &[String],
) -> anyhow::Result<std::collections::BTreeMap<String, OccurrenceView>> {
    let mut result = std::collections::BTreeMap::new();
    if ids.is_empty() {
        return Ok(result);
    }
    anyhow::ensure!(
        ids.len() <= PAGE_SIZE,
        "Schedule page exceeds storage bounds."
    );
    let mut query=sqlx::QueryBuilder::new("select o.sequence,o.id,o.schedule_id,o.schedule_revision,o.due_at,o.observed_at,o.manual,o.omitted,o.state,o.reason,o.task_id,o.chat_id,coalesce(e.run_id,o.run_id),r.lifecycle_status,t.through_message_id,o.source_run_id from prompt_schedule_occurrences o join users u on u.id=o.principal_id left join task_executions e on e.task_id=o.task_id and e.principal_id=o.principal_id and e.operation_id=o.operation_id and e.intent_hash=o.intent_hash left join agent_runs r on r.id=coalesce(e.run_id,o.run_id) left join task_results t on t.task_id=o.task_id and t.run_id=r.id where u.enabled=true and u.role='admin' and o.principal_id=");
    query.push_bind(principal).push(" and o.schedule_id in (");
    let mut list = query.separated(",");
    for id in ids {
        list.push_bind(id);
    }
    list.push_unseparated(")");
    query.push(" and o.sequence=(select max(previous.sequence) from prompt_schedule_occurrences previous where previous.schedule_id=o.schedule_id)");
    let rows: Vec<ActivityRow> = query.build_query_as().fetch_all(database.pool()).await?;
    for row in rows {
        let (_, view) = activity(row)?;
        result.insert(view.schedule_id.clone(), view);
    }
    Ok(result)
}
pub(crate) async fn activity_page(
    database: &Database,
    principal: &str,
    schedule: &str,
    before: Option<i64>,
) -> anyhow::Result<Vec<(i64, OccurrenceView)>> {
    let rows: Vec<ActivityRow> = sqlx::query_as("select o.sequence,o.id,o.schedule_id,o.schedule_revision,o.due_at,o.observed_at,o.manual,o.omitted,o.state,o.reason,o.task_id,o.chat_id,coalesce(e.run_id,o.run_id),r.lifecycle_status,t.through_message_id,o.source_run_id from prompt_schedule_occurrences o join users u on u.id=o.principal_id left join task_executions e on e.task_id=o.task_id and e.principal_id=o.principal_id and e.operation_id=o.operation_id and e.intent_hash=o.intent_hash left join agent_runs r on r.id=coalesce(e.run_id,o.run_id) left join task_results t on t.task_id=o.task_id and t.run_id=r.id where o.principal_id=$1 and o.schedule_id=$2 and o.sequence<$3 and u.enabled=true and u.role='admin' order by o.sequence desc limit 33")
        .bind(principal).bind(schedule).bind(before.unwrap_or(i64::MAX)).fetch_all(database.pool()).await?;
    rows.into_iter().map(activity).collect()
}

/// One bounded metadata projection for the schedule list, not per-row reads.
/// References are (schedule ID, pool ID, alias ID, exact revision), never labels.
pub(crate) async fn current_pool_references(
    database: &Database,
    principal: &str,
    references: &[(String, String, String, i64)],
) -> anyhow::Result<std::collections::BTreeSet<String>> {
    anyhow::ensure!(
        references.len() <= PAGE_SIZE,
        "Schedule pool projection exceeds its page bound."
    );
    if references.is_empty() {
        return Ok(Default::default());
    }
    let rows: Vec<String> = sqlx::query_scalar("select json_extract(r.value,'$[0]') from json_each($2) r join provider_pools p on p.id=json_extract(r.value,'$[1]') and p.principal_id=$1 and p.revision=json_extract(r.value,'$[3]') and p.retired=0 and json_extract(p.payload,'$.paused')=0 where exists(select 1 from json_each(p.payload,'$.aliases') a where json_extract(a.value,'$.id')=json_extract(r.value,'$[2]')) and exists(select 1 from users where id=$1 and enabled=1 and role='admin')")
        .bind(principal).bind(serde_json::to_string(references)?).fetch_all(database.pool()).await?;
    Ok(rows.into_iter().collect())
}
#[cfg(test)]
pub(crate) mod tests;

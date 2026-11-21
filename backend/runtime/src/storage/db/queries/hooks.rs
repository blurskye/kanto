//! Hook-scoped persistence. Domain owns validation/authority/effects; no process waits in transactions.
use crate::storage::db::{Database, Transaction};
use anyhow::{ensure, Result};
use kanto_contracts::{
    events::{AppEvent, ChangeDomain},
    hooks::*,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct StoredHook {
    pub definition: HookDefinition,
    pub activation: i64,
}
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct CaptureRecord {
    pub id: String,
    pub principal_id: String,
    pub run_id: Option<String>,
    pub is_test: bool,
    pub directory_id: Option<String>,
    pub bot_id: Option<String>,
    pub connectors: Vec<crate::hooks::HookConnectorBinding>,
    pub hooks: Vec<StoredHook>,
}
fn changed_hooks(tx: &mut Transaction<'_>, principal: &str) {
    tx.publish(
        principal,
        AppEvent::DataChanged {
            domain: ChangeDomain::Hooks,
        },
    );
}
fn scope_key(scope: &HookScope) -> (&'static str, Option<&str>) {
    match scope {
        HookScope::Machine => ("machine", None),
        HookScope::Project { directory_id } => ("project", Some(directory_id)),
        HookScope::Bot { bot_id } => ("bot", Some(bot_id)),
    }
}
pub(crate) async fn scope_authorized(
    tx: &mut Transaction<'_>,
    principal: &str,
    scope: &HookScope,
) -> Result<bool> {
    let (kind, id) = scope_key(scope);
    Ok(sqlx::query_scalar("select exists(select 1 from users where id=$1 and enabled=true and role='admin') and ($2='machine' or ($2='project' and exists(select 1 from workspaces where id=$3 and principal_id=$1)) or ($2='bot' and exists(select 1 from bots where id=$3 and principal_id=$1)))")
        .bind(principal).bind(kind).bind(id).fetch_one(&mut **tx.transaction_mut()).await?)
}
pub(crate) async fn authorized(database: &Database, principal: &str) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "select exists(select 1 from users where id=$1 and enabled=true and role='admin')",
    )
    .bind(principal)
    .fetch_one(database.pool())
    .await?)
}
fn decode(row: (String, i64, bool, i64)) -> Result<StoredHook> {
    ensure!(row.0.len() <= 64 * 1024, "Hook document exceeds bounds.");
    let mut definition: HookDefinition = serde_json::from_str(&row.0)?;
    definition.revision = row.1;
    definition.enabled = row.2;
    Ok(StoredHook {
        definition,
        activation: row.3,
    })
}
pub(crate) async fn list(database: &Database, principal: &str) -> Result<Vec<HookDefinition>> {
    let rows: Vec<(String, i64, bool, i64)> = sqlx::query_as("select payload,revision,enabled,activation from hook_definitions h where principal_id=$1 and retired=0 and exists(select 1 from users where id=$1 and enabled=true and role='admin') order by sort_order,id limit 201")
        .bind(principal).fetch_all(database.pool()).await?;
    ensure!(rows.len() <= MAX_HOOKS, "Hook list exceeds its bound.");
    rows.into_iter()
        .map(|row| Ok(decode(row)?.definition))
        .collect()
}
pub(crate) async fn load(
    tx: &mut Transaction<'_>,
    principal: &str,
    id: &str,
) -> Result<Option<StoredHook>> {
    let row: Option<(String, i64, bool, i64)> = sqlx::query_as("select payload,revision,enabled,activation from hook_definitions where principal_id=$1 and id=$2 and retired=0")
        .bind(principal).bind(id).fetch_optional(&mut **tx.transaction_mut()).await?;
    row.map(decode).transpose()
}
pub(crate) async fn mutation(
    tx: &mut Transaction<'_>,
    principal: &str,
    id: &str,
    hash: &str,
) -> Result<Option<Vec<HookDefinition>>> {
    let row: Option<(String, String)> = sqlx::query_as(
        "select request_hash,result from hook_mutations where principal_id=$1 and id=$2",
    )
    .bind(principal)
    .bind(id)
    .fetch_optional(&mut **tx.transaction_mut())
    .await?;
    row.map(|(expected, result)| {
        ensure!(
            expected == hash,
            "Mutation identity was reused for different intent."
        );
        ensure!(
            result.len() <= 64 * 1024 * MAX_HOOKS,
            "Hook mutation result exceeds bounds."
        );
        Ok(serde_json::from_str(&result)?)
    })
    .transpose()
}
pub(crate) async fn record_mutation(
    tx: &mut Transaction<'_>,
    principal: &str,
    id: &str,
    hash: &str,
    result: &[HookDefinition],
) -> Result<()> {
    sqlx::query(
        "insert into hook_mutations(principal_id,id,request_hash,result) values($1,$2,$3,$4)",
    )
    .bind(principal)
    .bind(id)
    .bind(hash)
    .bind(serde_json::to_string(result)?)
    .execute(&mut **tx.transaction_mut())
    .await?;
    // Keep recent retry replies, not an unbounded copy of every old definition.
    sqlx::query("delete from hook_mutations where principal_id=$1 and rowid not in (select seq from (select rowid as seq,sum(length(result)) over(order by rowid desc) as bytes from hook_mutations where principal_id=$1) where bytes<=16777216 order by seq desc limit 128)")
        .bind(principal).execute(&mut **tx.transaction_mut()).await?;
    Ok(())
}
pub(crate) async fn save(
    tx: &mut Transaction<'_>,
    principal: &str,
    definition: &HookDefinition,
    expected: i64,
) -> Result<bool> {
    let (kind, scope) = scope_key(&definition.draft.scope);
    let event = serde_json::to_string(&definition.draft.event)?;
    let payload = serde_json::to_string(definition)?;
    ensure!(
        payload.len() <= 64 * 1024,
        "Hook definition exceeds bounds."
    );
    let changed = sqlx::query("insert into hook_definitions(id,principal_id,revision,activation,enabled,scope_kind,scope_id,event_kind,sort_order,payload) select $1,$2,$3,1,0,$4,$5,$6,$7,$8 where $9=0 and exists(select 1 from users where id=$2 and enabled=true and role='admin') and (select count(*) from hook_definitions where principal_id=$2 and retired=0)<200 on conflict(id) do nothing")
        .bind(&definition.id).bind(principal).bind(definition.revision).bind(kind).bind(scope).bind(&event).bind(definition.draft.order).bind(&payload).bind(expected)
        .execute(&mut **tx.transaction_mut()).await?.rows_affected();
    let changed = if expected == 0 {
        changed == 1
    } else {
        sqlx::query("update hook_definitions set revision=$3,scope_kind=$4,scope_id=$5,event_kind=$6,sort_order=$7,payload=$8 where id=$1 and principal_id=$2 and revision=$9 and retired=0 and exists(select 1 from users where id=$2 and enabled=true and role='admin')")
            .bind(&definition.id).bind(principal).bind(definition.revision).bind(kind).bind(scope).bind(event).bind(definition.draft.order).bind(payload).bind(expected)
            .execute(&mut **tx.transaction_mut()).await?.rows_affected() == 1
    };
    if changed {
        changed_hooks(tx, principal);
    }
    Ok(changed)
}
pub(crate) async fn enable(
    tx: &mut Transaction<'_>,
    principal: &str,
    id: &str,
    expected: i64,
    enabled: bool,
) -> Result<bool> {
    let changed = sqlx::query("update hook_definitions set enabled=$4,revision=revision+1,activation=activation+1 where id=$1 and principal_id=$2 and revision=$3 and retired=0 and exists(select 1 from users where id=$2 and enabled=true and role='admin')")
        .bind(id).bind(principal).bind(expected).bind(enabled).execute(&mut **tx.transaction_mut()).await?.rows_affected() == 1;
    if changed {
        changed_hooks(tx, principal);
    }
    Ok(changed)
}
pub(crate) async fn retire(
    tx: &mut Transaction<'_>,
    principal: &str,
    id: &str,
    expected: i64,
) -> Result<bool> {
    let changed = sqlx::query("update hook_definitions set retired=1,enabled=0,revision=revision+1,activation=activation+1 where id=$1 and principal_id=$2 and revision=$3 and retired=0 and exists(select 1 from users where id=$2 and enabled=true and role='admin')")
        .bind(id).bind(principal).bind(expected).execute(&mut **tx.transaction_mut()).await?.rows_affected() == 1;
    if changed {
        changed_hooks(tx, principal);
    }
    Ok(changed)
}
pub(crate) async fn applicable(
    tx: &mut Transaction<'_>,
    principal: &str,
    directory: Option<&str>,
    bot: Option<&str>,
    run: Option<&str>,
) -> Result<Vec<StoredHook>> {
    // A worker run also keeps the Bot hooks of the run that started it. A Needs you hook
    // belongs to no run, so a run never captures it.
    let rows: Vec<(String, i64, bool, i64)> = sqlx::query_as("select payload,revision,enabled,activation from hook_definitions where principal_id=$1 and enabled=1 and retired=0 and event_kind<>'\"needs_you\"' and (scope_kind='machine' or (scope_kind='project' and scope_id=$2) or (scope_kind='bot' and (scope_id=$3 or scope_id in (select b.bot_id from agent_runs r join run_original_authority_bindings b on b.run_id=r.root_run_id where r.id=$4 and b.principal_id=$1)))) order by sort_order,id limit 201")
        .bind(principal).bind(directory).bind(bot).bind(run).fetch_all(&mut **tx.transaction_mut()).await?;
    ensure!(rows.len() <= MAX_HOOKS, "Hook capture exceeds bounds.");
    rows.into_iter().map(decode).collect()
}

/// The enabled Needs you hooks for a thing that belongs to this project and bot, if any.
pub(crate) async fn applicable_needs_you(
    tx: &mut Transaction<'_>,
    principal: &str,
    directory: Option<&str>,
    bot: Option<&str>,
) -> Result<Vec<StoredHook>> {
    let rows: Vec<(String, i64, bool, i64)> = sqlx::query_as("select payload,revision,enabled,activation from hook_definitions where principal_id=$1 and enabled=1 and retired=0 and event_kind='\"needs_you\"' and (scope_kind='machine' or (scope_kind='project' and scope_id=$2) or (scope_kind='bot' and scope_id=$3)) order by sort_order,id limit 201")
        .bind(principal).bind(directory).bind(bot).fetch_all(&mut **tx.transaction_mut()).await?;
    ensure!(rows.len() <= MAX_HOOKS, "Hook capture exceeds bounds.");
    rows.into_iter().map(decode).collect()
}

pub(crate) async fn capture(
    tx: &mut Transaction<'_>,
    principal: &str,
    id: &str,
    run: Option<String>,
    directory: Option<String>,
    bot: Option<String>,
    connectors: Vec<crate::hooks::HookConnectorBinding>,
) -> Result<CaptureRecord> {
    let existing = load_capture(tx, principal, id).await?;
    if let Some(existing) = existing {
        ensure!(
            !existing.is_test
                && existing.run_id == run
                && existing.directory_id == directory
                && existing.bot_id == bot
                && serde_json::to_vec(&existing.connectors)? == serde_json::to_vec(&connectors)?,
            "Hook capture identity conflict."
        );
        return Ok(existing);
    }
    let hooks = applicable(
        tx,
        principal,
        directory.as_deref(),
        bot.as_deref(),
        run.as_deref(),
    )
    .await?;
    let record = CaptureRecord {
        id: id.into(),
        principal_id: principal.into(),
        run_id: run,
        is_test: false,
        directory_id: directory,
        bot_id: bot,
        connectors,
        hooks,
    };
    insert_capture(tx, &record).await?;
    Ok(record)
}
/// Installed effects use the ordinary durable tool lifecycle, never raw invoke.
pub(crate) async fn installed_tool_started(
    database: &Database,
    run: &str,
    call: &str,
    wire_name: &str,
) -> Result<bool> {
    Ok(sqlx::query_scalar("select exists(select 1 from agent_run_events e join agent_runs r on r.id=e.run_id where e.run_id=$1 and r.lifecycle_status='running' and r.cancel_requested_at is null and json_extract(e.event_json,'$.type')='tool_started' and json_extract(e.event_json,'$.call_id')=$2 and json_extract(e.event_json,'$.name')=$3) and not exists(select 1 from agent_run_events e where e.run_id=$1 and json_extract(e.event_json,'$.type')='tool_result' and json_extract(e.event_json,'$.call_id')=$2)")
        .bind(run).bind(call).bind(wire_name).fetch_one(database.pool()).await?)
}
/// Human Git scope discovery is metadata only; never fabricates an accepted run.
pub(crate) async fn applicable_git(
    database: &Database,
    principal: &str,
    directory: &str,
    chat: Option<i64>,
) -> Result<Vec<StoredHook>> {
    let rows:Vec<(String,i64,bool,i64)>=sqlx::query_as("select payload,revision,enabled,activation from hook_definitions where principal_id=$1 and enabled=1 and retired=0 and event_kind<>'\"needs_you\"' and (scope_kind='machine' or (scope_kind='project' and scope_id=$2) or (scope_kind='bot' and exists(select 1 from chat_bots where chat_id=$3 and bot_id=hook_definitions.scope_id))) order by sort_order,id limit 201")
        .bind(principal).bind(directory).bind(chat).fetch_all(database.pool()).await?;
    ensure!(rows.len() <= MAX_HOOKS, "Git hook metadata exceeds bound.");
    rows.into_iter().map(decode).collect()
}
/// A direct tool entry without its captured hook scope must not bypass policy.
pub(crate) async fn needs_scope(database: &Database, principal: &str, run: &str) -> Result<bool> {
    Ok(sqlx::query_scalar("select exists(select 1 from hook_captures where principal_id=$1 and run_id=$2) or exists(select 1 from hook_definitions where principal_id=$1 and enabled=1 and retired=0)")
        .bind(principal).bind(run).fetch_one(database.pool()).await?)
}
pub(crate) async fn insert_capture(tx: &mut Transaction<'_>, record: &CaptureRecord) -> Result<()> {
    sqlx::query(
        "insert into hook_captures(id,principal_id,run_id,is_test,payload) values($1,$2,$3,$4,$5)",
    )
    .bind(&record.id)
    .bind(&record.principal_id)
    .bind(&record.run_id)
    .bind(record.is_test)
    .bind(serde_json::to_string(record)?)
    .execute(&mut **tx.transaction_mut())
    .await?;
    Ok(())
}
pub(crate) async fn load_capture(
    tx: &mut Transaction<'_>,
    principal: &str,
    id: &str,
) -> Result<Option<CaptureRecord>> {
    let payload: Option<String> =
        sqlx::query_scalar("select payload from hook_captures where principal_id=$1 and id=$2")
            .bind(principal)
            .bind(id)
            .fetch_optional(&mut **tx.transaction_mut())
            .await?;
    payload
        .map(|payload| {
            ensure!(
                payload.len() <= 64 * 1024 * MAX_HOOKS,
                "Hook capture exceeds bounds."
            );
            Ok(serde_json::from_str(&payload)?)
        })
        .transpose()
}
pub(crate) async fn active(
    database: &Database,
    principal: &str,
    hook: &StoredHook,
    is_test: bool,
) -> Result<bool> {
    Ok(sqlx::query_scalar("select exists(select 1 from hook_definitions where id=$1 and principal_id=$2 and retired=0 and activation=$3 and (($4=1 and revision=$5) or ($4=0 and enabled=1))) and exists(select 1 from users where id=$2 and enabled=true and role='admin')")
        .bind(&hook.definition.id).bind(principal).bind(hook.activation).bind(is_test).bind(hook.definition.revision).fetch_one(database.pool()).await?)
}
pub(crate) async fn active_in(
    tx: &mut Transaction<'_>,
    principal: &str,
    hook: &StoredHook,
) -> Result<bool> {
    Ok(sqlx::query_scalar("select exists(select 1 from hook_definitions where id=$1 and principal_id=$2 and retired=0 and activation=$3 and enabled=1) and exists(select 1 from users where id=$2 and enabled=true and role='admin')")
        .bind(&hook.definition.id).bind(principal).bind(hook.activation).fetch_one(&mut **tx.transaction_mut()).await?)
}
/// Protected original run metadata checked IN the connector claim writer. No
/// credentials or synthetic caller grants; sender captures cannot use this path.
pub(crate) async fn notification_run_in(
    tx: &mut Transaction<'_>,
    principal: &str,
    run: &str,
) -> Result<Option<(String, String)>> {
    Ok(sqlx::query_as("select r.lifecycle_status,r.request_json from agent_runs r join users u on u.id=$2 where r.id=$1 and u.enabled=true and u.role='admin' and r.cancel_requested_at is null and json_extract(r.request_json,'$.execution_principal')=$2 and json_extract(r.request_json,'$.connector_delegation') is null and (json_extract(r.request_json,'$.workspace_id') is null or exists(select 1 from workspaces w where w.id=json_extract(r.request_json,'$.workspace_id') and w.principal_id=$2)) and (json_extract(r.request_json,'$.bot_id') is null or exists(select 1 from bots b where b.id=json_extract(r.request_json,'$.bot_id') and b.principal_id=$2 and not exists(select 1 from json_each(b.ask_first) where value='commands'))) and not exists(select 1 from task_executions t where t.run_id=coalesce(r.root_run_id,r.id) and t.principal_id<>$2)")
        .bind(run).bind(principal).fetch_optional(&mut **tx.transaction_mut()).await?)
}
fn state_key(state: HookInvocationState) -> Result<String> {
    Ok(serde_json::to_string(&state)?.trim_matches('"').to_owned())
}
fn invocation(row: (i64, String, String)) -> Result<HookInvocationView> {
    ensure!(row.2.len() <= 64 * 1024, "Hook activity exceeds bounds.");
    let mut value: HookInvocationView = serde_json::from_str(&row.2)?;
    value.sequence = row.0;
    value.state = serde_json::from_str(&format!("\"{}\"", row.1))?;
    if value.state == HookInvocationState::Unknown {
        value.summary = "Outcome unknown. Reconcile; no automatic replay.".into();
    }
    Ok(value)
}
pub(crate) enum Claim {
    New(HookInvocationView),
    Existing(HookInvocationView),
}
pub(crate) async fn claim(
    database: &Database,
    capture: &CaptureRecord,
    value: &HookInvocationView,
    fingerprint: &str,
) -> Result<Claim> {
    let inserted = sqlx::query("insert into hook_invocations(id,principal_id,capture_id,event_id,hook_id,definition_revision,state,payload,event_fingerprint) values($1,$2,$3,$4,$5,$6,'pending',$7,$8) on conflict(capture_id,event_id,hook_id) do nothing")
        .bind(&value.id).bind(&capture.principal_id).bind(&capture.id).bind(&value.event_id).bind(&value.hook_id).bind(value.definition_revision).bind(serde_json::to_string(value)?).bind(fingerprint)
        .execute(database.pool()).await?.rows_affected();
    let row: (i64, String, String, String) = sqlx::query_as("select sequence,state,payload,event_fingerprint from hook_invocations where principal_id=$1 and capture_id=$2 and event_id=$3 and hook_id=$4")
        .bind(&capture.principal_id).bind(&capture.id).bind(&value.event_id).bind(&value.hook_id).fetch_one(database.pool()).await?;
    ensure!(
        row.3 == fingerprint,
        "Event identity reused for different targets/versions. No replay."
    );
    let stored = invocation((row.0, row.1, row.2))?;
    ensure!(
        stored.event == value.event && stored.original_outcome == value.original_outcome,
        "Event identity was reused for different facts."
    );
    Ok(if inserted == 1 {
        Claim::New(stored)
    } else {
        Claim::Existing(stored)
    })
}
pub(crate) async fn start(database: &Database, id: &str) -> Result<bool> {
    Ok(
        sqlx::query("update hook_invocations set state='running' where id=$1 and state='pending'")
            .bind(id)
            .execute(database.pool())
            .await?
            .rows_affected()
            == 1,
    )
}
pub(crate) async fn settle(database: &Database, value: &HookInvocationView) -> Result<bool> {
    let key = state_key(value.state)?;
    ensure!(
        !matches!(
            value.state,
            HookInvocationState::Pending | HookInvocationState::Running
        ),
        "Cannot settle to a nonterminal hook state."
    );
    let mut tx = database.write_transaction().await?;
    let principal: Option<String> = sqlx::query_scalar("update hook_invocations set state=$2,payload=$3 where id=$1 and state in ('pending','running') returning principal_id")
        .bind(&value.id).bind(key).bind(serde_json::to_string(value)?).fetch_optional(&mut **tx.transaction_mut()).await?;
    if let Some(principal) = &principal {
        changed_hooks(&mut tx, principal);
    }
    tx.commit().await?;
    Ok(principal.is_some())
}
pub(crate) async fn activity(
    database: &Database,
    principal: &str,
    request: &HookActivityRequest,
) -> Result<HookActivityPage> {
    let rows: Vec<(i64, String, String)> = sqlx::query_as("select sequence,state,payload from hook_invocations where principal_id=$1 and ($2 is null or hook_id=$2) and ($3 is null or sequence<$3) and exists(select 1 from users where id=$1 and enabled=true and role='admin') order by sequence desc limit $4")
        .bind(principal).bind(&request.hook_id).bind(request.before_sequence).bind(i64::from(request.limit) + 1).fetch_all(database.pool()).await?;
    let mut invocations = rows
        .into_iter()
        .map(invocation)
        .collect::<Result<Vec<_>>>()?;
    let more = invocations.len() > usize::from(request.limit);
    invocations.truncate(usize::from(request.limit));
    let next_before = if more {
        invocations.last().map(|v| v.sequence)
    } else {
        None
    };
    Ok(HookActivityPage {
        invocations,
        next_before,
    })
}
/// Exact hook continuation metadata used by the existing connector pre-send gate.
pub(crate) async fn notification_continuation(
    database: &Database,
    id: &str,
) -> Result<Option<(HookInvocationView, CaptureRecord)>> {
    let row: Option<(i64, String, String, String)> = sqlx::query_as("select i.sequence,i.state,i.payload,c.payload from hook_invocations i join hook_captures c on c.id=i.capture_id and c.principal_id=i.principal_id where i.id=$1 and c.is_test=0")
        .bind(id).fetch_optional(database.pool()).await?;
    row.map(|(sequence, state, payload, capture)| {
        ensure!(
            capture.len() <= 64 * 1024 * MAX_HOOKS,
            "Hook capture exceeds bounds."
        );
        Ok((
            invocation((sequence, state, payload))?,
            serde_json::from_str(&capture)?,
        ))
    })
    .transpose()
}
/// Same original protected metadata, but no read outside the final writer.
pub(crate) async fn notification_continuation_in(
    tx: &mut Transaction<'_>,
    id: &str,
) -> Result<Option<(HookInvocationView, CaptureRecord)>> {
    let row:Option<(i64,String,String,String)>=sqlx::query_as("select i.sequence,i.state,i.payload,c.payload from hook_invocations i join hook_captures c on c.id=i.capture_id and c.principal_id=i.principal_id where i.id=$1 and c.is_test=0")
        .bind(id).fetch_optional(&mut **tx.transaction_mut()).await?;
    row.map(|(sequence, state, payload, capture)| {
        ensure!(
            capture.len() <= 64 * 1024 * MAX_HOOKS,
            "Hook capture exceeds bounds."
        );
        Ok((
            invocation((sequence, state, payload))?,
            serde_json::from_str(&capture)?,
        ))
    })
    .transpose()
}
/// Daemon startup, after previous runtime custody is acquired. Never replays effects.
pub(crate) async fn mark_unsettled_unknown(database: &Database) -> Result<u64> {
    let mut tx = database.write_transaction().await?;
    let principals: Vec<String> = sqlx::query_scalar(
        "update hook_invocations set state='unknown' where state in ('pending','running') returning principal_id",
    )
    .fetch_all(&mut **tx.transaction_mut())
    .await?;
    for principal in &principals {
        changed_hooks(&mut tx, principal);
    }
    tx.commit().await?;
    Ok(principals.len() as u64)
}

#[cfg(test)]
pub(crate) mod tests;

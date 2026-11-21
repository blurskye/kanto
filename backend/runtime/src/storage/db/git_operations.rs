//! Concrete durable admission/settlement queries. No Git or authorization effects.
use super::Database;
use anyhow::{ensure, Context, Result};
use kanto_contracts::projects::git::*;

pub(crate) enum Admission {
    Inserted(GitOperationRecord),
    Existing(GitOperationRecord),
}
#[derive(sqlx::FromRow)]
struct Row {
    sequence: i64,
    runtime_id: String,
    principal_id: String,
    request_id: String,
    project_directory_id: String,
    chat_id: Option<i64>,
    intent_json: String,
    preview_summary: String,
    state_json: String,
    message: String,
    admitted_at: i64,
    updated_at: i64,
}
impl Row {
    fn record(self) -> Result<GitOperationRecord> {
        let request: GitApplyRequest = serde_json::from_str(&self.intent_json)
            .context("Stored Git intent is unreadable; no replay")?;
        let scope = GitScope {
            runtime_id: self.runtime_id,
            project_directory_id: self.project_directory_id,
            chat_id: self.chat_id,
        };
        ensure!(
            request.scope == scope && request.request_id == self.request_id,
            "Stored Git intent binding is inconsistent; no replay"
        );
        Ok(GitOperationRecord {
            sequence: self.sequence,
            request_id: self.request_id,
            scope,
            principal_id: self.principal_id,
            operation: request.operation,
            preview_fingerprint: request.expected_state,
            summary: self.preview_summary,
            state: serde_json::from_str(&self.state_json)?,
            message: self.message,
            admitted_at: self.admitted_at,
            updated_at: self.updated_at,
        })
    }
}
fn identical(stored: &GitApplyRequest, request: &GitApplyRequest) -> Result<()> {
    ensure!(stored == request, "Git request ID was already used with different scope, intent, preview or confirmation; no effect started.");
    Ok(())
}
fn now() -> Result<i64> {
    Ok(crate::storage::unix_timestamp()? as i64)
}
fn state(state: &GitOperationState) -> Result<String> {
    Ok(serde_json::to_string(state)?)
}

/// Called only by installed startup under the physical DB owner lease.
/// Never claims rollback or schedules a replay of an old process.
pub(crate) async fn recover_interrupted(db: &Database) -> Result<()> {
    let mut tx = db.write_transaction().await?;
    sqlx::query("update git_operation_journal set state_json=$1, message=$2, updated_at=$3
        where state_json=$4 and owner_token<>$5")
        .bind(state(&GitOperationState::Unknown)?)
        .bind("Previous execution owner ended without a durable settlement. Git effects may remain; inspect, never replay automatically.")
        .bind(now()?).bind(state(&GitOperationState::EffectInFlight)?).bind(&db.git_owner_token)
        .execute(&mut **tx.transaction_mut()).await?;
    tx.commit().await?;
    Ok(())
}
/// Scoped lazy reconciliation never resumes effects.
async fn recover_scope(db: &Database, principal: &str, scope: &GitScope) -> Result<()> {
    let mut tx = db.write_transaction().await?;
    sqlx::query("update git_operation_journal set state_json=$1,message=$2,updated_at=$3
        where state_json=$4 and owner_token<>$5 and runtime_id=$6 and principal_id=$7
        and project_directory_id=$8 and chat_id is $9")
        .bind(state(&GitOperationState::Unknown)?)
        .bind("Execution ownership changed without a durable settlement. Partial effects may remain; inspect, never replay automatically.")
        .bind(now()?).bind(state(&GitOperationState::EffectInFlight)?).bind(&db.git_owner_token)
        .bind(&scope.runtime_id).bind(principal).bind(&scope.project_directory_id).bind(scope.chat_id)
        .execute(&mut **tx.transaction_mut()).await?;
    tx.commit().await?;
    Ok(())
}
/// Match before any new repository read/preview: success may have changed it.
/// ID uniqueness includes principal/runtime, but scope mismatch is still rejected.
pub(crate) async fn reconcile(
    db: &Database,
    principal: &str,
    request: &GitApplyRequest,
) -> Result<Option<GitOperationRecord>> {
    recover_scope(db, principal, &request.scope).await?;
    let row = sqlx::query_as::<_, Row>("select * from git_operation_journal where runtime_id=$1 and principal_id=$2 and request_id=$3")
        .bind(&request.scope.runtime_id).bind(principal).bind(&request.request_id).fetch_optional(db.pool()).await?;
    row.map(|row| {
        identical(&serde_json::from_str(&row.intent_json)?, request)?;
        row.record()
    })
    .transpose()
}
pub(crate) async fn admit(
    db: &Database,
    principal: &str,
    request: &GitApplyRequest,
    summary: &str,
) -> Result<Admission> {
    let timestamp = now()?;
    let mut tx = db.write_transaction().await?;
    // This statement commits before effects. A transaction cannot make Git and
    // SQLite atomic; an unrecorded settlement is deliberately conservative.
    let inserted = sqlx::query("insert into git_operation_journal
        (runtime_id,principal_id,request_id,project_directory_id,chat_id,intent_json,preview_summary,owner_token,state_json,message,admitted_at,updated_at)
        values($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$11)
        on conflict(runtime_id,principal_id,request_id) do nothing")
        .bind(&request.scope.runtime_id).bind(principal).bind(&request.request_id)
        .bind(&request.scope.project_directory_id).bind(request.scope.chat_id)
        .bind(serde_json::to_string(request)?).bind(summary).bind(&db.git_owner_token)
        .bind(state(&GitOperationState::EffectInFlight)?)
        .bind("Admitted before effects. Settlement not recorded; the effect may be in progress or its owner may have been lost. No replay.")
        .bind(timestamp).execute(&mut **tx.transaction_mut()).await?.rows_affected() == 1;
    tx.commit().await?;
    let record = reconcile(db, principal, request)
        .await?
        .context("Git admission record unavailable; no effect may start")?;
    Ok(if inserted {
        Admission::Inserted(record)
    } else {
        Admission::Existing(record)
    })
}
/// Settlement is conditional and immutable. It may be written despite authority
/// revocation: recording what already happened does not authorize another effect.
pub(crate) async fn settle(
    db: &Database,
    principal: &str,
    request: &GitApplyRequest,
    outcome: &GitOperationState,
    message: &str,
) -> Result<GitOperationRecord> {
    ensure!(
        *outcome != GitOperationState::EffectInFlight,
        "Settlement must record an actual outcome"
    );
    let existing = reconcile(db, principal, request)
        .await?
        .context("Git admission missing")?;
    if existing.state != GitOperationState::EffectInFlight {
        return Ok(existing);
    }
    let mut tx = db.write_transaction().await?;
    sqlx::query("update git_operation_journal set state_json=$1,message=$2,updated_at=$3
        where runtime_id=$4 and principal_id=$5 and request_id=$6 and owner_token=$7 and state_json=$8")
        .bind(state(outcome)?).bind(message).bind(now()?)
        .bind(&request.scope.runtime_id).bind(principal).bind(&request.request_id).bind(&db.git_owner_token)
        .bind(state(&GitOperationState::EffectInFlight)?).execute(&mut **tx.transaction_mut()).await?;
    tx.commit().await?;
    reconcile(db, principal, request)
        .await?
        .context("Git settlement unavailable")
}
pub(crate) async fn get(
    db: &Database,
    principal: &str,
    scope: &GitScope,
    request_id: &str,
) -> Result<Option<GitOperationRecord>> {
    recover_scope(db, principal, scope).await?;
    sqlx::query_as::<_, Row>(
        "select * from git_operation_journal where runtime_id=$1 and principal_id=$2
        and project_directory_id=$3 and chat_id is $4 and request_id=$5",
    )
    .bind(&scope.runtime_id)
    .bind(principal)
    .bind(&scope.project_directory_id)
    .bind(scope.chat_id)
    .bind(request_id)
    .fetch_optional(db.pool())
    .await?
    .map(Row::record)
    .transpose()
}
pub(crate) async fn list(
    db: &Database,
    principal: &str,
    scope: &GitScope,
    before: Option<i64>,
    limit: u16,
) -> Result<(Vec<GitOperationRecord>, Option<i64>)> {
    ensure!(
        (1..=100).contains(&limit) && before.is_none_or(|n| n > 0),
        "Invalid Git operation page"
    );
    recover_scope(db, principal, scope).await?;
    let rows = sqlx::query_as::<_, Row>(
        "select * from git_operation_journal where runtime_id=$1 and principal_id=$2
        and project_directory_id=$3 and chat_id is $4 and ($5 is null or sequence<$5)
        order by sequence desc limit $6",
    )
    .bind(&scope.runtime_id)
    .bind(principal)
    .bind(&scope.project_directory_id)
    .bind(scope.chat_id)
    .bind(before)
    .bind(i64::from(limit) + 1)
    .fetch_all(db.pool())
    .await?;
    let more = rows.len() > usize::from(limit);
    let records: Vec<_> = rows
        .into_iter()
        .take(usize::from(limit))
        .map(Row::record)
        .collect::<Result<_>>()?;
    let next = if more {
        records.last().map(|r| r.sequence)
    } else {
        None
    };
    Ok((records, next))
}

#[cfg(test)]
mod tests;

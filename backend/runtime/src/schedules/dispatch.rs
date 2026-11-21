//! One daemon-owned occurrence timer; only the supplied installed common task
//! admission may accept work. No reconstructed uninstalled context/agent loop.
use super::{
    admission::{ScheduleAdmission, ScheduledSubmission},
    calendar::{iana::IanaCalendar, Calendar},
    claim_due, q, Failure,
};
use crate::{
    identity::{IdentityService, Principal},
    resources::{OwnedWork, RuntimeLifecycle},
    runs::coordinator::RunContext,
    storage::{db::Database, unix_timestamp},
};
use kanto_contracts::schedules::OccurrenceState;
use std::{sync::Arc, time::Duration};
#[cfg(test)]
mod tests;
pub struct Dispatcher {
    task: Option<tokio::task::JoinHandle<()>>,
}
impl Dispatcher {
    /// Admission closure retains daemon's installed hooks/tool policy/resources.
    /// Caller must call ScheduledSubmission::freeze in the task acceptance writer.
    pub fn start(context: &RunContext<'_>, admission: ScheduleAdmission) -> Self {
        Self::start_with_calendar(context, Arc::new(IanaCalendar), admission)
    }
    pub fn start_with_calendar(
        context: &RunContext<'_>,
        calendar: Arc<dyn Calendar>,
        admission: ScheduleAdmission,
    ) -> Self {
        let database = context.database.clone();
        let resume_context = context.capture_provider_context();
        let lifecycle = context.handles.lifecycle.clone();
        let owner = lifecycle.clone();
        let task = owner.spawn(OwnedWork::Effect, None, async move {
            let mut due_after = String::new(); let mut ready_after = 0; let mut startup_reconciled = false;
            loop {
                if lifecycle.is_stopping() { break; }
                if !startup_reconciled {
                    let result = async { q::recover(&database).await?; q::resolve_absent_after_restart(&database).await }.await;
                    match result { Ok(changed) => startup_reconciled = changed < 32, Err(_) => tracing::warn!("Schedule startup reconciliation could not be confirmed") }
                    if !startup_reconciled {
                        tokio::select! { _ = tokio::time::sleep(Duration::from_secs(1)) => {}, _ = lifecycle.wait_for_stop() => break }
                        continue;
                    }
                }
                match tick(&database, &lifecycle, calendar.as_ref(), &admission, &due_after, ready_after).await {
                    Ok((due, ready)) => { due_after = due; ready_after = ready; },
                    Err(_) => { tracing::warn!("Schedule reconciliation could not be confirmed"); due_after.clear(); ready_after = 0; },
                }
                let resume = async {
                    crate::runs::admission::resume::tick_at(
                        &resume_context.borrowed(), unix_timestamp()? as i64,
                    ).await
                };
                if resume.await.is_err() {
                    tracing::debug!("Reset continuation discovery could not be confirmed");
                }
                tokio::select! { _ = tokio::time::sleep(Duration::from_secs(1)) => {}, _ = lifecycle.wait_for_stop() => break }
            }
        });
        Self { task }
    }
    pub async fn stop(mut self, bound: Duration) -> bool {
        let Some(mut task) = self.task.take() else {
            return true;
        };
        match tokio::time::timeout(bound, &mut task).await {
            Ok(result) => result.is_ok(),
            Err(_) => {
                task.abort();
                let _ = task.await;
                false
            }
        }
    }
}
impl Drop for Dispatcher {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}
pub async fn tick(
    database: &Database,
    lifecycle: &Arc<RuntimeLifecycle>,
    calendar: &dyn Calendar,
    admission: &ScheduleAdmission,
    due_after: &str,
    ready_after: i64,
) -> anyhow::Result<(String, i64)> {
    tick_at(
        database,
        lifecycle,
        calendar,
        admission,
        due_after,
        ready_after,
        unix_timestamp()? as i64,
    )
    .await
}
/// Clock injection is fixture-only observation, never a second timer or wall
/// clock fallback. Occurrence IDs still derive from persisted due cursors.
pub(crate) async fn tick_at(
    database: &Database,
    lifecycle: &Arc<RuntimeLifecycle>,
    calendar: &dyn Calendar,
    admission: &ScheduleAdmission,
    due_after: &str,
    ready_after: i64,
    now: i64,
) -> anyhow::Result<(String, i64)> {
    q::recover(database).await?;
    // This sole dispatcher awaits each attempt. At the next tick no previous
    // admission future can still publish a task, so a confirmed absence is final.
    q::resolve_absent_after_restart(database).await?;
    let due = q::due_page(database, now, due_after).await?;
    for row in &due {
        if lifecycle.is_stopping() {
            break;
        }
        if claim_due(database, calendar, row, now).await.is_err() {
            tracing::warn!(schedule_id=%row.id, "Schedule due calculation/claim could not be confirmed");
        }
    }
    let ready = q::ready_page(database, ready_after).await?;
    for occurrence in &ready {
        if lifecycle.is_stopping() {
            break;
        }
        if admit_occurrence(database, lifecycle, admission, occurrence)
            .await
            .is_err()
        {
            tracing::warn!(occurrence_id=%occurrence.view.id, "Schedule admission reconciliation could not be confirmed");
        }
    }
    Ok((
        due.last().map(|r| r.id.clone()).unwrap_or_default(),
        ready.last().map(|r| r.sequence).unwrap_or(0),
    ))
}
async fn admit_occurrence(
    database: &Database,
    lifecycle: &Arc<RuntimeLifecycle>,
    admission: &ScheduleAdmission,
    occurrence: &q::Occurrence,
) -> anyhow::Result<()> {
    let Some(_admission) = lifecycle.try_admit() else {
        return Ok(());
    };
    let mut tx = database.write_transaction().await?;
    let current = q::find_occurrence(&mut tx, &occurrence.principal, &occurrence.view.id)
        .await?
        .ok_or(Failure::Unavailable)?;
    if current.view.state != OccurrenceState::Queued {
        return Ok(());
    }
    let schedule = q::load(&mut tx, &current.principal, &current.view.schedule_id).await?;
    if schedule.as_ref().is_none_or(|s| {
        s.retired
            || s.revision != current.view.schedule_revision
            || (s.definition.paused && !current.view.manual)
    }) {
        q::mark(
            &mut tx,
            &current.view.id,
            OccurrenceState::Queued,
            OccurrenceState::Blocked,
            Some("Schedule/principal authority changed before admission."),
        )
        .await?;
        tx.commit().await?;
        return Ok(());
    }
    if q::active(&mut tx, &current.view.schedule_id).await? {
        return Ok(());
    }
    let submission = match ScheduledSubmission::capture(&mut tx, current.clone()).await {
        Ok(s) => s,
        Err(_) => {
            q::mark(
                &mut tx,
                &current.view.id,
                OccurrenceState::Queued,
                OccurrenceState::Blocked,
                None,
            )
            .await?;
            tx.commit().await?;
            return Ok(());
        }
    };
    if !q::begin_admission(&mut tx, &current).await? {
        return Ok(());
    }
    tx.commit().await?;
    let role = IdentityService::new(database.clone())
        .user_role(&current.principal)
        .await?;
    let Some(role) = role.filter(|r| r == "admin") else {
        mark(
            database,
            &current.view.id,
            OccurrenceState::Blocked,
            "Schedule owner was revoked before normal admission.",
        )
        .await?;
        return Ok(());
    };
    // Saved schedule owner authenticated by current runtime identity, NOT an
    // external connector sender and NOT a caller-asserted administrator label.
    let principal = Principal::verified(current.principal.clone(), role);
    if super::validate_selection(database, &principal, &current.definition.selection)
        .await
        .is_err()
    {
        mark(
            database,
            &current.view.id,
            OccurrenceState::Blocked,
            "Saved exact pool/alias revision is unavailable; no account/model was substituted.",
        )
        .await?;
        return Ok(());
    }
    if lifecycle.is_stopping() {
        mark(
            database,
            &current.view.id,
            OccurrenceState::Queued,
            "Runtime stopped before common admission; safe queued intent retained.",
        )
        .await?;
        return Ok(());
    }
    match admission(principal.clone(), submission).await {
        Ok(handle) => q::bind_work(database, &current.view.id, &handle).await?,
        Err(error) => settle_failed_admission(database, &current, &principal, error).await?,
    }
    Ok(())
}

/// A failed admission may still have committed its task before it failed. The
/// task is looked up by the occurrence's operation ID: found means accepted, and
/// absent means nothing was accepted, so the occurrence is blocked instead of
/// waiting for a restart.
async fn settle_failed_admission(
    database: &Database,
    occurrence: &q::Occurrence,
    principal: &Principal,
    error: anyhow::Error,
) -> anyhow::Result<()> {
    // Same identity as the task writer, including any pinned workflow version.
    let found = match super::request_hash(&occurrence.definition) {
        Ok(hash) => {
            crate::tasks::reconcile_submission(database, principal, &occurrence.operation, &hash)
                .await
        }
        Err(error) => Err(error),
    };
    match found {
        Ok(Some(handle)) => q::bind_work(database, &occurrence.view.id, &handle).await,
        Ok(None) => {
            mark(
                database,
                &occurrence.view.id,
                OccurrenceState::Blocked,
                &format!("Scheduled work was refused before a task was accepted: {error}"),
            )
            .await
        }
        Err(_) => {
            mark(database, &occurrence.view.id, OccurrenceState::CheckingAdmission, "Common acceptance outcome is unconfirmed. Reconcile the same occurrence/task identity; no prompt was replayed.").await
        }
    }
}
async fn mark(
    database: &Database,
    id: &str,
    to: OccurrenceState,
    reason: &str,
) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    q::mark(&mut tx, id, OccurrenceState::Admitting, to, Some(reason)).await?;
    tx.commit().await
}

//! Cancellation: request, descendant interruption and cooperative polling.
//! The transition values come from [`crate::runs::lifecycle`]; this module owns
//! the cancellation intent and the descendant interruption order. Shutdown of
//! the owning runtime is a separate cooperative interrupt: it never rewrites
//! durable cancellation state and settles ambiguous work through the normal
//! interruption path.
use crate::resources::RuntimeLifecycle;
use crate::runs::{events, lifecycle, service};
use crate::storage::db::{queries::runs as repo, Database};
use kanto_contracts::runs::{AgentEvent, RunLifecycleState};
use std::time::Duration;

const CANCELLATION_POLL: Duration = Duration::from_millis(75);

#[derive(Debug)]
pub struct RunCancelled;

impl std::fmt::Display for RunCancelled {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Run cancelled.")
    }
}

impl std::error::Error for RunCancelled {}

/// The owning runtime stopped before the attempt finished. Physical effects may
/// already have happened, so execution and effect owners must settle it as
/// interrupted/unknown rather than completed, failed-with-certainty or replayed.
#[derive(Debug)]
pub struct RuntimeStopping;

impl std::fmt::Display for RuntimeStopping {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(
            "The run stopped before finishing. A tool may have already made changes. The work was not retried.",
        )
    }
}

impl std::error::Error for RuntimeStopping {}

/// Returns whether this call moved the run into `cancelling`.
pub async fn request_cancellation(database: &Database, run_id: &str) -> anyhow::Result<bool> {
    let event = serde_json::to_string(&AgentEvent::CancellationRequested)?;
    Ok(repo::request_agent_run_cancellation(database, run_id, &event).await? > 0)
}

/// Interrupt every descendant: reconcile the child's received public reasoning
/// under its own owner claim, settle its open tools, then finish the child run.
///
/// A descendant with a live owner is left untouched: that owner materializes
/// and settles its own segment, so recovery never projects over live work. A
/// descendant whose materialization fails stays nonterminal for a later retry
/// instead of being settled ahead of its received text.
pub async fn interrupt_descendants(
    database: &Database,
    data_dir: &std::path::Path,
    run_id: &str,
    _chat_id: i64,
    message: &str,
) -> anyhow::Result<()> {
    for child_id in repo::descendant_agent_runs(database, run_id).await? {
        // Cheap fast path: a terminal child has nothing left to reconcile.
        let child = service::inspect(database, &child_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Child run disappeared during recovery."))?;
        if lifecycle::is_terminal(child.status) {
            continue;
        }
        // Reconcile only under the child's own owner claim. `None` means a live
        // owner (in this process or another) holds the child; it owns
        // materialization and terminal settlement, so this caller must not
        // assume the child is quiescent or project over it.
        let Some(_owner) = crate::runs::coordinator::try_acquire_run_owner(data_dir, &child_id)?
        else {
            continue;
        };
        // Re-read the durable state under the claim: the child may have been
        // settled or moved to cancelling while this loop waited for the lock.
        // A stale snapshot must not drive a projection or a competing
        // terminal write.
        let child = service::inspect(database, &child_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Child run disappeared during recovery."))?;
        if lifecycle::is_terminal(child.status) {
            continue;
        }
        // Received child reasoning must be durable before the child is
        // terminalized. A failed write propagates so this descendant stays
        // nonterminal and the next recovery retries instead of turning the
        // text into a permanent terminal skip.
        crate::runs::events::materialize_received_text(database, &child_id, true).await?;
        // A child with a durable cancellation request settles cancelled through
        // `lifecycle::settle`; its unfinished tools must report cancellation,
        // not the competing interruption.
        let message = if child.status == RunLifecycleState::Cancelling {
            "Run cancelled."
        } else {
            message
        };
        events::persist_unfinished_tools(database, child.chat_id, &child_id, message).await?;
        lifecycle::settle(
            database,
            &child_id,
            lifecycle::TerminalStatus::Interrupted,
            Some(message),
        )
        .await?;
    }
    Ok(())
}

pub async fn ensure_not_cancelled(
    database: &Database,
    run_id: &str,
    lifecycle: &RuntimeLifecycle,
) -> anyhow::Result<()> {
    anyhow::ensure!(!lifecycle.is_stopping(), RuntimeStopping);
    match lifecycle::status(database, run_id).await? {
        Some(RunLifecycleState::Queued | RunLifecycleState::Running) => Ok(()),
        Some(
            RunLifecycleState::Cancelling
            | RunLifecycleState::Cancelled
            | RunLifecycleState::Interrupted,
        ) => Err(RunCancelled.into()),
        _ => anyhow::bail!("Run is no longer executable."),
    }
}

/// True once the run is cancelled or interrupted, or the runtime is stopping.
/// A run that finished normally is not cancelled. A failed status read counts
/// as cancelled, so the caller does nothing when it is in doubt.
pub async fn was_cancelled(
    database: &Database,
    run_id: &str,
    lifecycle: &RuntimeLifecycle,
) -> bool {
    if lifecycle.is_stopping() {
        return true;
    }
    match lifecycle::status(database, run_id).await {
        Ok(Some(
            RunLifecycleState::Cancelling
            | RunLifecycleState::Cancelled
            | RunLifecycleState::Interrupted,
        ))
        | Err(_) => true,
        Ok(_) => false,
    }
}

pub async fn wait_for_cancellation(
    database: &Database,
    run_id: &str,
    lifecycle: &RuntimeLifecycle,
) -> anyhow::Result<()> {
    loop {
        ensure_not_cancelled(database, run_id, lifecycle).await?;
        tokio::select! {
            _ = tokio::time::sleep(CANCELLATION_POLL) => {}
            _ = lifecycle.wait_for_stop() => return Err(RuntimeStopping.into()),
        }
    }
}

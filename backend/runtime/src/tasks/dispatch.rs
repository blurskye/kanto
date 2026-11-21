//! Host-owned discovery of committed task attempts and of background worker
//! reports waiting for an idle root. Reuses the existing native execution owner
//! and its queued-only replay rule; never introduces a model loop.
//! The loop observes its runtime's shutdown gate and exits cooperatively; the
//! owning daemon composition joins it instead of relying on an aborting `Drop`.
use crate::{
    runs::coordinator::{ensure_run_started, RunContext},
    storage::unix_timestamp,
};
use std::time::Duration;

const DISCOVERY_INTERVAL: Duration = Duration::from_millis(250);

pub struct Dispatcher {
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Dispatcher {
    pub fn start(context: &RunContext<'_>) -> Self {
        let database = context.database.clone();
        let data_dir = context.data_dir.clone();
        let credential_store = context.credential_store.clone();
        let credentials = context.credentials.clone();
        let handles = context.handles.clone();
        let lifecycle = context.handles.lifecycle.clone();
        let hook_dependencies = context.hook_dependencies();
        let task = tokio::spawn(async move {
            let context = RunContext::new(
                &database,
                &data_dir,
                &credential_store,
                &credentials,
                handles,
            )
            .with_hook_dependencies(hook_dependencies);
            let mut after = 0;
            let mut run_after = 0;
            loop {
                match reconcile_runs(&context, run_after).await {
                    Ok(next) => run_after = next,
                    Err(error) => {
                        tracing::warn!(%error, "Accepted run recovery failed");
                        run_after = 0;
                    }
                }
                match tick(&context, after).await {
                    Ok(next) => after = next,
                    Err(error) => {
                        tracing::warn!(%error, "Task dispatch reconciliation failed");
                        after = 0;
                    }
                }
                tokio::select! {
                    _ = tokio::time::sleep(DISCOVERY_INTERVAL) => {}
                    _ = lifecycle.wait_for_stop() => break,
                }
            }
        });
        Self { task: Some(task) }
    }

    /// Join the discovery loop after its runtime has requested shutdown. A
    /// loop that ignores the gate within the bound is aborted, and `false`
    /// reports that the stop was not cooperative or the loop panicked.
    pub async fn stop(mut self, bound: Duration) -> bool {
        let Some(mut task) = self.task.take() else {
            return true;
        };
        match tokio::time::timeout(bound, &mut task).await {
            Ok(Ok(())) => true,
            Ok(Err(error)) => {
                tracing::error!(%error, "Task dispatch loop ended abnormally");
                false
            }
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
        // Last resort for panic paths; normal shutdown awaits `stop` with the
        // gate already closed, so this abort never races accepted work.
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

async fn reconcile_runs(context: &RunContext<'_>, after: i64) -> anyhow::Result<i64> {
    let runs =
        crate::storage::db::queries::runs::root_reports::active_runs_page(context.database, after)
            .await?;
    for (_, run) in &runs {
        if let Err(error) = ensure_run_started(context, run).await {
            tracing::warn!(%run, %error, "Accepted run could not be recovered");
        }
    }
    Ok(runs.last().map_or(0, |(row, _)| *row))
}

pub async fn tick(context: &RunContext<'_>, after: i64) -> anyhow::Result<i64> {
    let page = crate::storage::db::queries::tasks::active_page(context.database, after).await?;
    let now = unix_timestamp()? as i64;
    for (task, run, deadline) in &page {
        if *deadline <= now && super::limits::expire(context.database, *task).await? {
            crate::runs::cancellation::request_cancellation(context.database, run).await?;
        }
        // A bad attempt does not starve later queued tasks. Admission is already
        // durable; a failed notification/start is not a rollback of its handle.
        if let Err(error) = ensure_run_started(context, run).await {
            tracing::warn!(%run,%error,"Task attempt could not be reconciled");
        }
    }
    // Background workers report to a root that may be idle by now: settle a
    // lost worker, wake a root with reports waiting. Not a second executor.
    crate::runs::root_reports::reconcile(context).await;
    // Bots a group message named after the first one answer in their turn.
    crate::runs::admission::bot_turns::reconcile(context).await;
    Ok(page.last().map(|row| row.0).unwrap_or(0))
}

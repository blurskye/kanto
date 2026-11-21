//! Each executing root owns its deadline watch; scanning many tasks cannot delay
//! a running task's cancellation until the next discovery page.
use crate::storage::db::{queries::tasks as task_queries, Database};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
pub(crate) struct Watch(tokio::task::JoinHandle<()>);
impl Drop for Watch {
    fn drop(&mut self) {
        self.0.abort();
    }
}
pub(crate) async fn watch(database: &Database, run: &str) -> anyhow::Result<Option<Watch>> {
    let task = task_queries::find_watch(database, run).await?;
    let deadline = match task {
        Some((_, deadline)) => deadline,
        None => {
            let Some(deadline) =
                crate::storage::db::queries::tasks::accepted_deadline(database, run).await?
            else {
                return Ok(None);
            };
            deadline
        }
    };
    let remaining = Duration::from_secs(deadline.max(0) as u64)
        .saturating_sub(SystemTime::now().duration_since(UNIX_EPOCH)?);
    let db = database.clone();
    let run = run.to_owned();
    Ok(Some(Watch(tokio::spawn(async move {
        tokio::time::sleep(remaining).await;
        let result = async {
            loop {
                let expired = match task {
                    Some((task, _)) => super::limits::expire(&db, task).await?,
                    None => crate::storage::db::queries::tasks::accepted_deadline(&db, &run)
                        .await?
                        .is_some_and(|deadline| {
                            deadline
                                <= SystemTime::now()
                                    .duration_since(UNIX_EPOCH)
                                    .map_or(0, |now| now.as_secs())
                                    as i64
                        }),
                };
                if expired {
                    crate::runs::cancellation::request_cancellation(&db, &run).await?;
                    break;
                }
                // The database subtracts human waiting before expiring the run.
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            Ok::<(), anyhow::Error>(())
        }
        .await;
        if let Err(error) = result {
            tracing::warn!(%run, %error, "Task deadline cancellation needs reconciliation");
        }
    }))))
}

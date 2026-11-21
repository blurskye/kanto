//! Owns saved executable tasks, request validation, dispatch, limits and control operations.
//! `admit`, `inspect`, `list` and `cancel` manage tasks, while
//! `dispatch::Dispatcher::start` picks up accepted work.
//! It does not implement the agent loop; `runs` executes attempts, and title-only
//! sidebar notes are not executable tasks.
mod admission;
pub(crate) mod deadline;
pub mod delivery;
pub mod dispatch;
pub mod limits;
pub mod steering;
#[cfg(test)]
mod tests;

use crate::identity::Principal;
use crate::storage::db::migrations::tasks as task_migrations;
use crate::storage::db::queries::runs::observation;
use crate::storage::db::queries::tasks as task_queries;
use crate::storage::db::Database;
pub(crate) use admission::intent_hash_for_workflow;
pub use admission::{admit, admit_scheduled, intent_hash, validate};
use kanto_contracts::tasks::{TaskHandle, TaskPage, TaskView};

pub async fn migrate(database: &Database) -> anyhow::Result<()> {
    task_migrations::migrate(database).await
}

/// Task inspection is scoped by principal in SQL; the admin check is the domain
/// authorization decision and the scoped read fails closed without it.
pub async fn inspect(
    database: &Database,
    principal: &Principal,
    id: i64,
) -> anyhow::Result<TaskView> {
    anyhow::ensure!(principal.is_admin(), "Task is unavailable.");
    task_queries::find_task_view(database, principal.user_id(), id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Task is unavailable."))
}

pub async fn list(
    database: &Database,
    principal: &Principal,
    before: Option<i64>,
) -> anyhow::Result<TaskPage> {
    anyhow::ensure!(
        principal.is_admin() && before.is_none_or(|id| id > 0),
        "Tasks are unavailable."
    );
    task_queries::list_tasks(database, principal.user_id(), before).await
}

/// Read before asynchronous preparation so lost acknowledgements do not depend
/// on today's defaults/catalog. This never re-dispatches the accepted operation.
pub async fn reconcile_submission(
    database: &Database,
    principal: &Principal,
    operation: &str,
    hash: &str,
) -> anyhow::Result<Option<TaskHandle>> {
    match task_queries::find_submission(database, principal.user_id(), operation).await? {
        None => Ok(None),
        Some((id, original)) => {
            anyhow::ensure!(
                original == hash,
                "Operation ID already belongs to different task intent."
            );
            Ok(Some(inspect(database, principal, id).await?.handle))
        }
    }
}

/// A run is controlled and inspected only by its execution principal, and only
/// while that principal still owns its chat, project, bot and task. Ordinary chat
/// history is shared, but a run another administrator started is not.
pub async fn authorize_run(
    database: &Database,
    principal: &Principal,
    run: &str,
) -> anyhow::Result<()> {
    anyhow::ensure!(principal.is_admin(), "Run is unavailable.");
    let mut tx = database.transaction().await?;
    let state = observation::scoped_state_in(&mut tx, principal.user_id(), run).await?;
    tx.commit().await?;
    anyhow::ensure!(state.is_some(), "Run is unavailable.");
    Ok(())
}

pub async fn authorize_chat(
    database: &Database,
    principal: &Principal,
    chat: i64,
) -> anyhow::Result<bool> {
    let owners = task_queries::task_owners_for_chat(database, chat).await?;
    anyhow::ensure!(
        owners
            .iter()
            .all(|owner| principal.is_admin() && principal.user_id() == owner),
        "Task is unavailable."
    );
    Ok(!owners.is_empty())
}

pub async fn cancel(
    database: &Database,
    principal: &Principal,
    task_id: i64,
) -> anyhow::Result<TaskView> {
    let task = inspect(database, principal, task_id).await?;
    crate::runs::cancellation::request_cancellation(database, &task.handle.run_id).await?;
    inspect(database, principal, task_id).await
}

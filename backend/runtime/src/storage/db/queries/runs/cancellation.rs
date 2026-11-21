//! Conditional subtree cancellation under the root admission lock.
//! Domain lifecycle types own the target, phase and allowed source states;
//! storage commits the status changes and their events together.
use crate::runs::lifecycle::{ActiveStatus, RunPhase};
use crate::storage::db::Database;
use crate::storage::unix_timestamp;

// A continued root still owns unfinished workers of its earlier attempts.
// Start at the oldest linked attempt, but never climb a worker's parent link:
// stopping one worker must not stop its siblings.
macro_rules! run_tree {
    () => {
        "with recursive attempts(id,previous_run_id) as (select id,previous_run_id from agent_runs where id=$1 union select r.id,r.previous_run_id from agent_runs r join attempts a on r.id=a.previous_run_id), descendants(id) as (select id from attempts where previous_run_id is null union select r.id from agent_runs r join descendants d on r.parent_run_id=d.id or r.previous_run_id=d.id) "
    };
}

/// Cancel this run and every active descendant. Root-before-child locking
/// serializes the tree snapshot with concurrent child admission on both drivers.
pub async fn request_agent_run_cancellation(
    database: &Database,
    run_id: &str,
    event_json: &str,
) -> anyhow::Result<u64> {
    let cancel = ActiveStatus::Cancelling;
    let sources = super::lifecycle::state_slots(cancel.sources())?;
    let now = unix_timestamp()? as i64;
    let updated_at = now.to_string();
    let descendants = concat!(run_tree!(), "select agent_runs.id from agent_runs join descendants using(id) where lifecycle_status in ($2,$3,$4)");
    let update = "update agent_runs set status=$2,lifecycle_status=$3,phase=$4,cancel_requested_at=$5,updated_at=$6 where id=$1 and lifecycle_status in ($7,$8,$9)";
    macro_rules! cancel_subtree {
        ($pool:expr) => {{
            let mut tx = $pool.begin().await?;
            sqlx::query("update agent_runs set attempt=attempt where id=(select coalesce(root_run_id,id) from agent_runs where id=$1)")
                .bind(run_id)
                .execute(&mut *tx)
                .await?;
            // Stop intent survives completed attempts and follows already
            // linked successors, including one admitted just before this stop.
            // Terminal outcomes are not rewritten.
            sqlx::query(concat!(run_tree!(), "update agent_runs set cancel_requested_at=coalesce(cancel_requested_at,$2) where id in (select id from descendants)"))
                .bind(run_id)
                .bind(now)
                .execute(&mut *tx)
                .await?;
            let ids: Vec<String> = sqlx::query_scalar(descendants)
                .bind(run_id)
                .bind(sources[0].as_str())
                .bind(sources[1].as_str())
                .bind(sources[2].as_str())
                .fetch_all(&mut *tx)
                .await?;
            let mut changed = 0;
            for id in &ids {
                let affected = sqlx::query(update)
                    .bind(id)
                    .bind(cancel.legacy())
                    .bind(cancel.state().as_str())
                    .bind(RunPhase::Cancelling.as_str())
                    .bind(now)
                    .bind(&updated_at)
                    .bind(sources[0].as_str())
                    .bind(sources[1].as_str())
                    .bind(sources[2].as_str())
                    .execute(&mut *tx)
                    .await?
                    .rows_affected();
                if affected == 0 {
                    continue;
                }
                changed += affected;
                super::events::append_agent_event_in_transaction(&mut tx, id, event_json).await?;
            }
            tx.commit().await?;
            for id in &ids {
                if let Err(error) =
                    crate::storage::db::queries::live::announce_run(database, id).await
                {
                    tracing::debug!(%error, "A run change was not announced.");
                }
            }
            Ok(changed)
        }};
    }
    {
        let pool = database.pool();
        cancel_subtree!(pool)
    }
}

/// The same linked-attempt subtree used by cancellation, including its root.
pub async fn linked_agent_runs(database: &Database, run_id: &str) -> anyhow::Result<Vec<String>> {
    Ok(
        sqlx::query_scalar(concat!(run_tree!(), "select id from descendants"))
            .bind(run_id)
            .fetch_all(database.pool())
            .await?,
    )
}

pub(crate) async fn is_cancelled(database: &Database, run: &str) -> anyhow::Result<bool> {
    Ok(sqlx::query_scalar("select not exists(select 1 from agent_runs where id=$1 and cancel_requested_at is null and lifecycle_status not in ('cancelling','cancelled','interrupted'))")
        .bind(run).fetch_one(database.pool()).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn descendants_include_each_linked_worker_attempt_once() {
        let fixture = crate::storage::db::test_support::Fixture::sqlite().await;
        let db = &fixture.database;
        let insert = super::super::submissions::fixture::insert_agent_run_with_parent;
        super::super::submissions::fixture::insert_agent_run(db, "root", 1, "{}")
            .await
            .unwrap();
        for n in 0..8 {
            let id = format!("worker-{n}");
            insert(db, &id, 1, "{}", Some("root"), "root", 1)
                .await
                .unwrap();
            if n > 0 {
                sqlx::query("update agent_runs set previous_run_id=$1 where id=$2")
                    .bind(format!("worker-{}", n - 1))
                    .bind(&id)
                    .execute(db.pool())
                    .await
                    .unwrap();
            }
        }
        let mut descendants = descendant_agent_runs(db, "root").await.unwrap();
        descendants.sort();
        assert_eq!(
            descendants,
            (0..8).map(|n| format!("worker-{n}")).collect::<Vec<_>>()
        );
    }
}

pub async fn descendant_agent_runs(
    database: &Database,
    run_id: &str,
) -> anyhow::Result<Vec<String>> {
    let query = "with recursive descendants(id) as (select id from agent_runs where parent_run_id=$1 or previous_run_id=$1 union select r.id from agent_runs r join descendants d on r.parent_run_id=d.id or r.previous_run_id=d.id) select id from descendants";
    Ok({
        let pool = database.pool();
        sqlx::query_scalar(query)
            .bind(run_id)
            .fetch_all(pool)
            .await?
    })
}

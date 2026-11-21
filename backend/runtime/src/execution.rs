//! Owns tool cancellation rules and Linux command, Git, terminal and browser execution.
//! `settle_tool` either waits for an operation to finish or cancels a read-only
//! operation, returning `ToolCompletion`.
//! It does not plan agent work; `runs` chooses and coordinates the operations.

use kanto_contracts::tools::ToolCancellation;
use std::future::Future;

#[cfg(target_os = "linux")]
pub(crate) mod browser;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod command;
pub(crate) mod command_platform;
#[cfg(unix)]
pub(crate) mod engine;
#[cfg(target_os = "linux")]
pub mod git;
#[cfg(unix)]
pub(crate) mod json_process;
#[cfg(target_os = "linux")]
pub mod terminal;

#[derive(Debug, PartialEq, Eq)]
pub enum ToolCompletion<T> {
    Settled(T),
    Cancelled,
}

pub async fn settle_tool<T>(
    policy: ToolCancellation,
    operation: impl Future<Output = T>,
    cancellation: impl Future<Output = anyhow::Result<()>>,
) -> anyhow::Result<ToolCompletion<T>> {
    if policy == ToolCancellation::Settle {
        return Ok(ToolCompletion::Settled(operation.await));
    }
    tokio::select! {
        // Preserve an actual result when completion and cancellation arrive together.
        biased;
        result = operation => Ok(ToolCompletion::Settled(result)),
        cancelled = cancellation => { cancelled?; Ok(ToolCompletion::Cancelled) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    struct DropMarker(Arc<AtomicBool>);
    impl Drop for DropMarker {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn cancellation_drops_a_read_only_future() {
        let dropped = Arc::new(AtomicBool::new(false));
        let marker = DropMarker(dropped.clone());
        let result = settle_tool(
            ToolCancellation::DropReadOnly,
            async move {
                let _marker = marker;
                std::future::pending::<()>().await;
            },
            async { Ok(()) },
        )
        .await
        .unwrap();
        assert_eq!(result, ToolCompletion::Cancelled);
        assert!(dropped.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn cancellation_cannot_hide_a_settling_mutation() {
        let (started, acknowledged) = tokio::sync::oneshot::channel();
        let (finish, ready) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(settle_tool(
            ToolCancellation::Settle,
            async move {
                started.send(()).unwrap();
                ready.await.unwrap()
            },
            async { Ok(()) },
        ));
        acknowledged.await.unwrap();
        assert!(!task.is_finished());
        finish.send("committed").unwrap();
        assert_eq!(
            task.await.unwrap().unwrap(),
            ToolCompletion::Settled("committed")
        );
    }

    #[tokio::test]
    async fn cancelled_plan_waits_for_sqlite_write_and_returns_the_saved_outcome() {
        use crate::storage::db::{queries::todos, test_support::Fixture};
        let fixture = Fixture::sqlite().await;
        let call = kanto_contracts::providers::wire::ToolCall {
            id: "plan".into(),
            name: "propose_plan".into(),
            arguments: serde_json::json!({"objective":"Fix it", "steps":[{"action":"Test it"}]}),
        };
        let plan = kanto_contracts::todos::from_plan(&call.arguments).unwrap();
        let mut writer = fixture
            .database
            .sqlite_pool()
            .unwrap()
            .begin()
            .await
            .unwrap();
        // Hold a real SQLite write lock, not just the application's writer mutex.
        sqlx::query("update chats set title='locked' where id=1")
            .execute(&mut *writer)
            .await
            .unwrap();
        let database = fixture.database.clone();
        let expected = plan.clone();
        let policy = crate::policy::cancellation_policy(&call).await;
        let task = tokio::spawn(async move {
            settle_tool(
                policy,
                async move { todos::save_todos(&database, 1, &plan).await },
                async { Ok(()) },
            )
            .await
            .unwrap()
        });
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(
            !task.is_finished(),
            "A cancelled plan must settle its write"
        );
        writer.commit().await.unwrap();
        assert!(matches!(
            task.await.unwrap(),
            ToolCompletion::Settled(Ok(()))
        ));
        assert_eq!(
            todos::load_todos(&fixture.database, 1).await.unwrap(),
            expected
        );
        drop(fixture.database);
        std::fs::remove_dir_all(fixture.root).unwrap();
    }

    #[tokio::test]
    async fn completed_results_win_over_simultaneous_cancellation() {
        assert_eq!(
            settle_tool(ToolCancellation::DropReadOnly, async { 42 }, async {
                Ok(())
            })
            .await
            .unwrap(),
            ToolCompletion::Settled(42)
        );
    }
}

//! Exercise the actual background-job owner; no subprocess or provider is started.
use super::*;
use crate::runs::lifecycle::{self, TerminalStatus};
use crate::storage::db::{queries::runs, test_support};
use kanto_contracts::tools::project::CommandOutcome;

#[tokio::test]
async fn completion_retries_a_failed_database_write_without_rerunning_command() {
    let fixture = test_support::Fixture::sqlite().await;
    let database = &fixture.database;
    test_support::seed_user(database, "owner").await;
    runs::submissions::fixture::insert_agent_run(database, "run", 1, "{}")
        .await
        .unwrap();
    let store = crate::storage::installed::DurableStore::from_test_database(
        database.clone(),
        fixture.root.clone(),
    );
    let resources = crate::resources::RuntimeResources::from_store(store, &fixture.root).unwrap();
    sqlx::query("create trigger fail_finish before update of status on background_jobs begin select raise(abort, 'temporary failure'); end")
        .execute(database.sqlite_pool().unwrap()).await.unwrap();
    let id = start(
        database,
        &resources.handles,
        1,
        "run",
        "owner",
        &RunCommand {
            command: "finished fixture".into(),
            cwd: ".".into(),
            background: true,
            timeout_seconds: Some(30),
            notify: None,
        },
        |_| async {
            Ok(CommandResult {
                outcome: CommandOutcome {
                    scope: "fixture".into(),
                    status: CommandStatus::Exited,
                    exit_code: Some(0),
                    signal: None,
                    stdout_bytes: 0,
                    stderr_bytes: 0,
                    output_lossy: false,
                    output_truncated: false,
                    cleanup_confirmed: true,
                },
                stdout: String::new(),
                stderr: String::new(),
                detail: None,
            })
        },
    )
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let active = resources
        .handles
        .jobs
        .running
        .lock()
        .unwrap()
        .get(&id)
        .unwrap()
        .clone();
    assert!(!*active.finished.borrow());
    assert_eq!(
        queries::get(database, 1, &id).await.unwrap().job.status,
        "running"
    );
    sqlx::query("drop trigger fail_finish")
        .execute(database.sqlite_pool().unwrap())
        .await
        .unwrap();
    tokio::time::timeout(
        Duration::from_secs(5),
        active.finished.subscribe().wait_for(|done| *done),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        queries::get(database, 1, &id).await.unwrap().job.status,
        "exited"
    );
    assert!(resources
        .shutdown_owned_work(Duration::from_secs(3))
        .await
        .clean());
}

#[tokio::test]
async fn subtree_stop_waits_for_command_cleanup_after_starting_worker_completed() {
    stop_waits_for_cleanup(false).await;
}

#[tokio::test]
async fn continuation_stop_waits_for_a_predecessor_workers_command_cleanup() {
    stop_waits_for_cleanup(true).await;
}

async fn stop_waits_for_cleanup(continued: bool) {
    let fixture = test_support::Fixture::sqlite().await;
    let database = &fixture.database;
    test_support::seed_user(database, "owner").await;
    runs::submissions::fixture::insert_agent_run(database, "script", 1, "{}")
        .await
        .unwrap();
    test_support::seed_chat(database, 2).await;
    runs::submissions::fixture::insert_agent_run_with_parent(
        database,
        "worker",
        2,
        "{}",
        Some("script"),
        "script",
        1,
    )
    .await
    .unwrap();
    for id in ["script", "worker"] {
        lifecycle::mark_running(database, id).await.unwrap();
    }
    let store = crate::storage::installed::DurableStore::from_test_database(
        database.clone(),
        fixture.root.clone(),
    );
    let resources = crate::resources::RuntimeResources::from_store(store, &fixture.root).unwrap();
    let stopped = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let saw_stop = stopped.clone();
    let cleanup = release.clone();
    let id = start(
        database,
        &resources.handles,
        2,
        "worker",
        "owner",
        &RunCommand {
            command: "owned fixture".into(),
            cwd: ".".into(),
            background: true,
            timeout_seconds: Some(30),
            notify: None,
        },
        move |mut stop| async move {
            stop.wait_for(|stopped| *stopped).await?;
            saw_stop.notify_one();
            cleanup.notified().await;
            Ok(CommandResult {
                outcome: CommandOutcome {
                    scope: "fixture".into(),
                    status: CommandStatus::Cancelled,
                    exit_code: None,
                    signal: None,
                    stdout_bytes: 0,
                    stderr_bytes: 0,
                    output_lossy: false,
                    output_truncated: false,
                    cleanup_confirmed: true,
                },
                stdout: String::new(),
                stderr: String::new(),
                detail: None,
            })
        },
    )
    .await
    .unwrap();
    lifecycle::settle(database, "worker", TerminalStatus::Completed, None)
        .await
        .unwrap();
    let root = if continued {
        lifecycle::settle(database, "script", TerminalStatus::Completed, None)
            .await
            .unwrap();
        let mut tx = database.write_transaction().await.unwrap();
        runs::root_reports::insert_continuation_in(&mut tx, "continued", 1, "{}", "script")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        lifecycle::mark_running(database, "continued")
            .await
            .unwrap();
        "continued"
    } else {
        "script"
    };
    let settlement = settle_subtree(database, &resources.handles, root, true);
    tokio::pin!(settlement);
    tokio::select! {
        result = &mut settlement => panic!("command cleanup was still owned: {result:?}"),
        _ = stopped.notified() => {},
    }
    assert_eq!(
        queries::get(database, 2, &id).await.unwrap().job.status,
        "running"
    );
    release.notify_one();
    tokio::time::timeout(Duration::from_secs(3), &mut settlement)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        queries::get(database, 2, &id).await.unwrap().job.status,
        "stopped"
    );
    assert!(resources
        .shutdown_owned_work(Duration::from_secs(3))
        .await
        .clean());
    std::fs::remove_dir_all(fixture.root).unwrap();
}

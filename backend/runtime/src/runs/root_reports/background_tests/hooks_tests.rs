//! After-tool and run-end hooks through the real agent loop for foreground
//! commands, background commands and worker runs. The command runner is a
//! scripted stand-in (the installation's native command adapter), so these
//! tests do not need user-systemd; the hooks, the loop and the jobs are real.
use super::jobs_tests::{worker_run, Scenario};
use super::*;
use crate::execution::command::CommandResult;
use crate::hooks;
use kanto_contracts::hooks::*;
use kanto_contracts::tools::project::{CommandOutcome, CommandStatus};
use std::sync::atomic::{AtomicUsize, Ordering};

/// The scripted command runner: every command waits for `release`, then exits 0,
/// or fails to run when `fail` is set.
struct Commands {
    release: watch::Sender<bool>,
    started: AtomicUsize,
    fail: bool,
}

fn installation(resources: &RuntimeResources, commands: &Arc<Commands>) -> hooks::HookInstallation {
    let mut installation = crate::hooks_effects::command_installation(resources.clone());
    let commands = Arc::clone(commands);
    installation.native_command = Some(Arc::new(move |_dispatch| {
        let commands = Arc::clone(&commands);
        Box::pin(async move {
            commands.started.fetch_add(1, Ordering::SeqCst);
            let mut gate = commands.release.subscribe();
            let _ = gate.wait_for(|open| *open).await;
            anyhow::ensure!(!commands.fail, "The command could not be started.");
            Ok(CommandResult {
                outcome: CommandOutcome {
                    scope: "scripted".into(),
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
        }) as hooks::NativeCommandFuture
    }));
    installation
}

async fn save_enabled(
    harness: &Harness,
    installation: &hooks::HookInstallation,
    id: &str,
    event: HookEventKind,
    tool_kinds: &[&str],
    directory: &str,
) {
    let mut draft = hooks::tests::draft(event);
    draft.filter.tool_kinds = tool_kinds.iter().map(|kind| (*kind).into()).collect();
    draft.action = HookAction::Check {
        check: HookCheck::FileExists {
            directory_id: directory.into(),
            path: "marker".into(),
        },
    };
    let owner = harness.caller.principal();
    let saved = hooks::save(
        harness.database(),
        owner,
        HookSaveRequest {
            id: id.into(),
            expected_revision: 0,
            mutation_id: format!("save-{id}"),
            draft,
        },
    )
    .await
    .unwrap();
    hooks::enable(
        harness.database(),
        owner,
        HookEnableRequest {
            id: saved.id,
            expected_revision: saved.revision,
            mutation_id: format!("enable-{id}"),
            enabled: true,
        },
        installation,
    )
    .await
    .unwrap();
}

/// Two hooks (after a `command_run` tool, and when a run finishes) are saved and
/// enabled before the root is accepted, so every run captures them.
async fn hooked(scenario: Scenario, hold_commands: bool) -> (Harness, Arc<Commands>) {
    hooked_with(scenario, hold_commands, false).await
}

async fn hooked_with(
    scenario: Scenario,
    hold_commands: bool,
    fail: bool,
) -> (Harness, Arc<Commands>) {
    let (mut harness, directory) = Harness::prepare_jobs(false, scenario).await;
    std::fs::write(harness.fixture.root.join("commands/marker"), "x").unwrap();
    let commands = Arc::new(Commands {
        release: watch::channel(!hold_commands).0,
        started: AtomicUsize::new(0),
        fail,
    });
    let installation = installation(&harness.resources, &commands);
    harness.resources.hook_installation = Some(installation.clone());
    for (id, event, tools) in [
        (
            "after-command",
            HookEventKind::AfterTool,
            &["command_run"][..],
        ),
        ("run-end", HookEventKind::Finished, &[][..]),
    ] {
        save_enabled(&harness, &installation, id, event, tools, &directory).await;
    }
    harness.launch_jobs(directory).await;
    (harness, commands)
}

/// How many times `hook` passed for `run`.
async fn passed(harness: &Harness, hook: &str, run: &str) -> usize {
    hooks::activity(
        harness.database(),
        harness.caller.principal(),
        HookActivityRequest {
            hook_id: Some(hook.into()),
            before_sequence: None,
            limit: 50,
        },
    )
    .await
    .unwrap()
    .invocations
    .iter()
    .filter(|v| v.run_id.as_deref() == Some(run) && v.state == HookInvocationState::Passed)
    .count()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hooks_fire_for_a_foreground_command_and_the_run_end() {
    let (harness, commands) = hooked(Scenario::Command(json!({"command":"echo hi"})), false).await;
    original_fixture::terminal(harness.database(), ROOT).await;
    until!(
        harness,
        "the after-command hook",
        passed(&harness, "after-command", ROOT).await == 1
    );
    until!(
        harness,
        "the run-end hook",
        passed(&harness, "run-end", ROOT).await == 1
    );
    assert_eq!(commands.started.load(Ordering::SeqCst), 1);
    harness.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_background_command_hook_runs_after_the_starting_run_has_finished() {
    let (harness, commands) = hooked(
        Scenario::Command(json!({"command":"build","background":true})),
        true,
    )
    .await;
    original_fixture::terminal(harness.database(), ROOT).await;
    until!(
        harness,
        "the run-end hook",
        passed(&harness, "run-end", ROOT).await == 1
    );
    let job = harness.job().await;
    assert_eq!(job.status, "running");
    assert_eq!(passed(&harness, "after-command", ROOT).await, 0);
    commands.release.send_replace(true);
    assert_eq!(harness.job_ended(&job.id).await.status, "exited");
    until!(
        harness,
        "the after-command hook",
        passed(&harness, "after-command", ROOT).await == 1
    );
    harness.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hooks_fire_for_a_worker_run_and_its_foreground_command() {
    let (harness, _) = hooked(
        Scenario::WorkerCommand(json!({"command":"echo hi","background":false})),
        false,
    )
    .await;
    let worker = worker_run(&harness).await;
    until!(
        harness,
        "the worker's terminal state",
        lifecycle::status(harness.database(), &worker)
            .await
            .unwrap()
            .is_some_and(lifecycle::is_terminal)
    );
    until!(
        harness,
        "the worker's after-command hook",
        passed(&harness, "after-command", &worker).await == 1
    );
    until!(
        harness,
        "the worker's run-end hook",
        passed(&harness, "run-end", &worker).await == 1
    );
    harness.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_worker_background_command_hook_runs_after_the_worker_has_finished() {
    let (harness, commands) = hooked(
        Scenario::WorkerCommand(json!({"command":"build","background":true})),
        true,
    )
    .await;
    let worker = worker_run(&harness).await;
    original_fixture::terminal(harness.database(), &worker).await;
    until!(
        harness,
        "the worker's run-end hook",
        passed(&harness, "run-end", &worker).await == 1
    );
    assert_eq!(passed(&harness, "after-command", &worker).await, 0);
    commands.release.send_replace(true);
    until!(
        harness,
        "the worker's after-command hook",
        passed(&harness, "after-command", &worker).await == 1
    );
    harness.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_background_command_that_cannot_run_still_fires_its_hook() {
    let (harness, _) = hooked_with(
        Scenario::Command(json!({"command":"build","background":true})),
        false,
        true,
    )
    .await;
    original_fixture::terminal(harness.database(), ROOT).await;
    let job = harness.job().await;
    assert_eq!(harness.job_ended(&job.id).await.status, "interrupted");
    until!(
        harness,
        "the after-command hook",
        passed(&harness, "after-command", ROOT).await == 1
    );
    harness.close().await;
}

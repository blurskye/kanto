//! Linux project commands: bounded local shell execution with owned cleanup.
//!
//! The run's engine controls shell isolation. The supervisor bounds runtime,
//! output and the process tree for both host and sandboxed shells.
pub mod jobs;
#[cfg(target_os = "linux")]
mod settlement;
mod typed;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) fn command_place(
    lease: &std::fs::File,
    cwd: &str,
) -> anyhow::Result<super::engine::Place> {
    typed::LeaseDirectory::capture(lease, cwd)?.place()
}
use crate::credentials::named::SecretEnvironment;
use crate::execution::engine::{self, Engine};
#[cfg(test)]
use crate::resources::OwnedWork;
use crate::resources::RuntimeLifecycle;
use anyhow::{ensure, Context, Result};
use kanto_contracts::tools::project::{CommandOutcome, CommandStatus, RunCommand};
use serde_json::{json, Value};
#[cfg(target_os = "linux")]
pub(crate) use settlement::settle_scope;
use std::{
    fs::File,
    future::Future,
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    process::Command,
};
pub use typed::{
    run_typed, TypedInvocation, ARGUMENT_BYTES_LIMIT, ARGUMENT_COUNT_LIMIT, STDIN_LIMIT,
};
use typed::{Invocation, LeaseDirectory};

#[cfg(target_os = "macos")]
pub const DESCRIPTION: &str = "Run a noninteractive shell command in the project. Set cwd relative to the project. Foreground commands return exit status and separate stdout/stderr. Use background only for long commands; use command_output and command_stop to read output and stop them.";

#[cfg(target_os = "linux")]
pub const DESCRIPTION: &str = "Run local tests, builds, searches or inspections in the authorized project through /bin/sh. cwd is project-relative (default .). Use file_patch to create or change files. After edits, run the relevant tests, inspect failures, fix and rerun before claiming success. Group independent checks when useful; preserve each check's exit status (&& stops on the first failure). Returns the observed exit status and separate stdout/stderr; ordinary shell exit codes pass through, while signal termination is encoded as 128+signal. Nonzero exit is a failed command, not a passed test. Use background:true for long builds, servers or monitors so you can keep working. It returns a job_id immediately; jobs belong to the chat and survive the run. Exit messages arrive automatically; never poll in a loop. Use command_output to read new output (optionally wait up to 600 seconds), and command_stop to stop the process tree. With background:true, notify:'lines' also sends batched new lines automatically; otherwise notify defaults to 'exit'. Choose timeout_seconds: foreground defaults to 120 (1–1200), background to 3600 (1–86400). Noninteractive only. Limits: two executing commands (background jobs wait for capacity), 8 background jobs per chat, 2 GiB memory/no swap, 128 processes/threads, two CPU cores of quota. Foreground captures 256 KiB per stream and stops on overflow. Background interleaves line-buffered stdout/stderr in a rotating file retaining at least the newest 4 MiB. Timeout/cancellation stops the process tree and records partial output; earlier project writes remain. No automatic replay.";
// Runtime-local physical handshakes, absent from production. Tests pause the
// SAME command owner, never a substitute process runner or authorization path.
#[cfg(test)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    Spawned,
    Cleanup,
}
#[cfg(test)]
pub(crate) struct Probe {
    stage: Stage,
    reached: tokio::sync::Notify,
    release: tokio::sync::Semaphore,
}
#[cfg(test)]
impl Probe {
    pub(crate) fn new(stage: Stage) -> Arc<Self> {
        Arc::new(Self {
            stage,
            reached: Default::default(),
            release: tokio::sync::Semaphore::new(0),
        })
    }
    pub(crate) async fn reached(&self) {
        self.reached.notified().await;
    }
    pub(crate) fn release(&self) {
        self.release.add_permits(1);
    }
    async fn pause(&self, stage: Stage) {
        if stage == self.stage {
            self.reached.notify_one();
            self.release
                .acquire()
                .await
                .expect("fixture command probe open")
                .forget();
        }
    }
}
#[cfg(test)]
async fn checkpoint(lifecycle: &RuntimeLifecycle, stage: Stage) {
    if let Some(probe) = lifecycle.command_probe() {
        probe.pause(stage).await;
    }
}

pub const OUTPUT_LIMIT: usize = 256 * 1024;
pub(crate) use crate::execution::engine::SAFE_PATH;
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(3);
const SUPERVISOR_PROBE_LIMIT: usize = 1024;

pub fn schema() -> Value {
    json!({"type":"object","additionalProperties":false,"properties":{
        "command":{"type":"string","minLength":1,"maxLength":16384},
        "cwd":{"type":"string","default":".","description":"Relative project directory; no parent traversal or symlink components."},
        "timeout_seconds":{"type":"integer","minimum":1,"maximum":86400,"description":"Foreground: default 120, maximum 1200. Background: default 3600, maximum 86400."},
        "background":{"type":"boolean","default":false},
        "notify":{"type":"string","enum":["exit","lines"],"description":"Only with background:true; defaults to exit. lines also reports batched output automatically."},
        "secrets":{"type":"array","maxItems":16,"uniqueItems":true,"items":{"type":"string","pattern":"^[A-Z_][A-Z0-9_]{0,63}$"},"description":"Saved secret names to set as environment variables for this command only. Values are never shown; output containing them is redacted. Values under 8 characters are not redacted."}
    },"required":["command"]})
}
pub fn validate(request: &RunCommand) -> Result<()> {
    ensure!(
        !request.command.trim().is_empty()
            && request.command.len() <= 16 * 1024
            && !request.command.contains('\0'),
        "command must contain 1–16384 bytes without NUL."
    );
    let maximum = if request.background { 86400 } else { 1200 };
    ensure!(
        (1..=maximum).contains(&request.timeout_seconds()),
        "timeout_seconds must be an integer from 1 to {maximum}."
    );
    ensure!(
        request.background || request.notify.is_none(),
        "notify is only allowed with background:true."
    );
    ensure!(!request.cwd.is_empty(), "cwd cannot be empty.");
    crate::projects::Directory::parts(&request.cwd)?;
    Ok(())
}

pub struct CommandResult {
    pub outcome: CommandOutcome,
    pub stdout: String,
    pub stderr: String,
    pub detail: Option<String>,
}
impl CommandResult {
    pub fn ok(&self) -> bool {
        self.outcome.status == CommandStatus::Exited
            && self.outcome.exit_code == Some(0)
            && self.outcome.cleanup_confirmed
    }
    /// Header stays first even when a downstream inference view is shortened.
    pub fn render(&self) -> String {
        format!(
            "{}\n{}\nstdout:\n{}\nstderr:\n{}",
            serde_json::to_string(&self.outcome)
                .expect("Command outcome contains primitive values"),
            self.detail
                .as_deref()
                .unwrap_or("Process tree settled. Project writes, if any, remain applied."),
            self.stdout,
            self.stderr
        )
    }
}

pub(crate) fn system_tool(name: &str) -> Result<PathBuf> {
    // Fixed administrator-managed locations, never model input or process PATH.
    ["/run/current-system/sw/bin", "/usr/bin", "/bin"]
        .into_iter()
        .map(|directory| Path::new(directory).join(name))
        .find(|path| path.is_file())
        .with_context(|| format!("Project commands require the installed system {name} utility."))
}
pub(crate) fn supervisor(executable: &Path) -> Command {
    let mut command = Command::new(executable);
    command.env_clear();
    supervisor_environment(&mut command);
    command
        .current_dir("/")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    command
}
pub(crate) fn home_and_path() -> (String, String) {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    let path = format!("{home}/.cargo/bin:{home}/.local/bin:{SAFE_PATH}");
    (home, path)
}
fn supervisor_environment(command: &mut Command) {
    let uid = rustix::process::getuid().as_raw();
    let (home, path) = home_and_path();
    command
        .env("HOME", home)
        .env("PATH", path)
        .env("XDG_RUNTIME_DIR", format!("/run/user/{uid}"))
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            format!("unix:path=/run/user/{uid}/bus"),
        );
}

/// Check the manager from the backend's actual namespace and environment, not
/// from a host-side availability probe. In particular, ProtectHome=true masks
/// /run/user even when a healthy user manager exists outside that namespace.
/// This read-only subprocess must settle before a project command can start.
pub(crate) async fn require_supervisor(systemctl: &Path) -> Result<()> {
    let result = async {
        let mut child = supervisor(systemctl)
            .args(["--user", "show", "--property=Version"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("Supervisor observation could not start")?;
        let observed = tokio::time::timeout(CLEANUP_TIMEOUT, async {
            let mut bytes = Vec::new();
            child
                .stdout
                .as_mut()
                .context("Supervisor observation pipe unavailable")?
                .take(SUPERVISOR_PROBE_LIMIT as u64 + 1)
                .read_to_end(&mut bytes)
                .await?;
            ensure!(
                bytes.len() <= SUPERVISOR_PROBE_LIMIT,
                "Supervisor observation exceeded its byte bound"
            );
            let status = child.wait().await?;
            ensure!(
                status.success(),
                "systemctl --user show exited with {status}"
            );
            validate_supervisor_version(&bytes)
        })
        .await
        .context("Supervisor observation timed out")
        .and_then(|result| result);
        if observed.is_err() {
            // Timeout drops only the wait/read future, not this child. Explicitly
            // kill and reap the read-only probe before releasing its owner/lease.
            let _ = child.start_kill();
            child
                .wait()
                .await
                .context("Supervisor observation could not be reaped")?;
        }
        observed
    }
    .await;
    let uid = rustix::process::getuid().as_raw();
    result.with_context(|| format!(
        "Project command supervisor is unavailable. Verify user-systemd access to /run/user/{uid}/systemd/private from the backend's own execution environment (including service path restrictions). No command started."
    ))
}

fn validate_supervisor_version(bytes: &[u8]) -> Result<()> {
    let version = std::str::from_utf8(bytes)?
        .strip_prefix("Version=")
        .and_then(|text| text.strip_suffix('\n'))
        .context("Supervisor returned no complete manager Version property")?;
    ensure!(
        bytes.len() <= SUPERVISOR_PROBE_LIMIT
            && !version.trim().is_empty()
            && !version.chars().any(char::is_control),
        "Supervisor returned an invalid manager Version property"
    );
    Ok(())
}

/// Retain the same pinned stop future across the read-only preflight. A stop
/// arriving during it wins before spawn, but never abandons the probe's reap.
async fn prepare_spawn(
    mut cancelled: std::pin::Pin<&mut impl Future<Output = Result<()>>>,
    preflight: impl Future<Output = Result<()>>,
) -> Result<bool> {
    if tokio::select! { biased; _ = &mut cancelled => true, _ = std::future::ready(()) => false } {
        return Ok(false);
    }
    let result = preflight.await;
    if tokio::select! { biased; _ = &mut cancelled => true, _ = std::future::ready(()) => false } {
        return Ok(false);
    }
    result?;
    Ok(true)
}

/// The real folders a command under this lease would be given, for tests that
/// check what an engine binds.
#[cfg(test)]
pub(crate) fn place_of_lease(lease: &File) -> Result<engine::Place> {
    typed::LeaseDirectory::capture(lease, ".")?.place()
}

/// The lease is an independently opened, exclusively locked project descriptor.
pub async fn run(
    owner: &Arc<RuntimeLifecycle>,
    lease: File,
    request: &RunCommand,
    cancelled: impl Future<Output = Result<()>>,
) -> Result<CommandResult> {
    validate(request)?;
    start_owned(
        owner,
        lease,
        Invocation::Shell(request.clone(), None, engine::host()),
        std::future::ready(Ok(None)),
        None,
        cancelled,
    )
    .await
}

/// The same owned shell supervisor, with a current-authority callback AFTER
/// read-only supervisor preflight and immediately before final lease/stop/spawn.
/// Shell inputs cannot receive named secrets; the callback only authorizes.
/// `engine` decides what the shell runs under; this computer is `engine::host()`.
pub async fn run_authorized(
    owner: &Arc<RuntimeLifecycle>,
    lease: File,
    request: &RunCommand,
    authority: crate::projects::effect::LiveAuthority,
    engine: Arc<dyn Engine>,
    cancelled: impl Future<Output = Result<()>>,
) -> Result<CommandResult> {
    run_authorized_with_input(owner, lease, request, None, authority, engine, cancelled).await
}

/// `run_authorized` for a shell command that also receives scoped secrets. They are
/// resolved AFTER the same authority check and immediately before spawn, so a changed
/// grant starts nothing. Output stays retained for the tool-result redaction boundary.
pub async fn run_authorized_with_secrets(
    owner: &Arc<RuntimeLifecycle>,
    lease: File,
    request: &RunCommand,
    secrets: impl Future<Output = Result<SecretEnvironment>> + Send + 'static,
    authority: crate::projects::effect::LiveAuthority,
    engine: Arc<dyn Engine>,
    cancelled: impl Future<Output = Result<()>>,
) -> Result<CommandResult> {
    validate(request)?;
    // Refuse before anything resolves: secrets are never dropped silently.
    ensure!(
        engine.secret_delivery() != engine::SecretDelivery::Unsupported,
        "{}",
        engine::SECRETS_REFUSED
    );
    let before_spawn = authority.clone();
    start_owned(
        owner,
        lease,
        Invocation::Shell(request.clone(), None, engine),
        async move {
            before_spawn().await?;
            Ok(Some(secrets.await?))
        },
        Some(authority),
        cancelled,
    )
    .await
}

/// `run_authorized` that also writes `input` to the shell's stdin. Content goes
/// here, never into `request.command`, so it stays out of argv and the command limit.
pub async fn run_authorized_with_input(
    owner: &Arc<RuntimeLifecycle>,
    lease: File,
    request: &RunCommand,
    input: Option<Vec<u8>>,
    authority: crate::projects::effect::LiveAuthority,
    engine: Arc<dyn Engine>,
    cancelled: impl Future<Output = Result<()>>,
) -> Result<CommandResult> {
    validate(request)?;
    ensure!(
        input.as_ref().is_none_or(|bytes| bytes.len() <= 512 * 1024),
        "Command input exceeds the 512 KiB byte bound. No command started."
    );
    let before_spawn = authority.clone();
    start_owned(
        owner,
        lease,
        Invocation::Shell(request.clone(), input, engine),
        async move {
            before_spawn().await?;
            Ok(None)
        },
        Some(authority),
        cancelled,
    )
    .await
}

async fn start_owned(
    owner: &Arc<RuntimeLifecycle>,
    lease: File,
    invocation: Invocation,
    authorize_spawn: impl Future<Output = Result<Option<SecretEnvironment>>> + Send + 'static,
    custody: Option<crate::projects::effect::LiveAuthority>,
    cancelled: impl Future<Output = Result<()>>,
) -> Result<CommandResult> {
    ensure!(
        rustix::process::getuid().as_raw() != 0
            && rustix::process::getuid() == rustix::process::geteuid(),
        "Project commands require a non-root, non-setuid backend."
    );
    let unit = format!("kanto-command-{:032x}.scope", rand::random::<u128>());
    tokio::pin!(cancelled);
    if tokio::select! { biased; _ = &mut cancelled => true, _ = std::future::ready(()) => false } {
        return Ok(before_spawn(unit));
    }
    // The caller can disappear; the owned task must retain the project lease
    // and slot until its process tree settles. Dropping the sender requests stop.
    // The runtime lifecycle owns the task so bounded daemon shutdown can wait
    // for the scope cleanup instead of aborting it with the executor.
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let executor = tokio::runtime::Handle::current();
    let owned_unit = unit.clone();
    let lifecycle = owner.clone();
    let output = jobs::current_output();
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    // Queued jobs must not occupy blocking threads needed by active output writers.
    let slot = if output.is_some() {
        tokio::select! {
            result = SLOTS.acquire() => result.context("Command capacity unavailable")?,
            _ = &mut cancelled => return Ok(before_spawn(unit)),
            _ = owner.wait_for_stop() => return Ok(before_spawn(unit)),
        }
    } else {
        SLOTS
            .try_acquire()
            .context("Project command slots are busy. No new command started.")?
    };
    // A begun physical effect must not lose its tree/lease if lifecycle shutdown
    // delivers an abort after grace expires. Reuse the existing unabortable
    // physical-custody registration, driving the SAME run_owned on this runtime's
    // executor. No second process runner or executor is constructed.
    let Some(task) = owner.spawn_blocking_effect(None, move || {
        // Authorization is consumed before spawn; its captures cannot stand in
        // for custody. Retain the SAME authority independently through physical
        // process-tree cleanup, even if the async caller is actually aborted.
        let _custody = custody;
        let _slot = slot;
        executor.block_on(run_owned(
            lease,
            invocation,
            owned_unit,
            stopped,
            authorize_spawn,
            lifecycle,
            output,
        ))
    }) else {
        // The runtime stopped before the physical effect existed; report no
        // command was started instead of pretending one was joined.
        return Ok(before_spawn(unit));
    };
    await_settlement(task, stop, cancelled).await
}

/// Dropping the caller closes `stop`, but dropping its JoinHandle never aborts
/// the runtime-owned effect. Cancellation requests stop, then joins cleanup.
async fn await_settlement(
    mut task: tokio::task::JoinHandle<Result<CommandResult>>,
    stop: tokio::sync::oneshot::Sender<Result<()>>,
    cancelled: impl Future<Output = Result<()>>,
) -> Result<CommandResult> {
    tokio::pin!(cancelled);
    tokio::select! {
        biased;
        result = &mut task => result.context("Command task failed; outcomes may be uncertain. Do not replay.")?,
        reason = &mut cancelled => {
            let _ = stop.send(reason);
            task.await.context("Command task failed during settlement; outcomes may be uncertain. Do not replay.")?
        }
    }
}

fn before_spawn(scope: String) -> CommandResult {
    CommandResult {
        outcome: CommandOutcome {
            scope,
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
        detail: Some("Command stopped before spawn. No command started.".into()),
    }
}

async fn run_owned(
    lease: File,
    request: Invocation,
    unit: String,
    stopped: tokio::sync::oneshot::Receiver<Result<()>>,
    authorize_spawn: impl Future<Output = Result<Option<SecretEnvironment>>> + Send,
    lifecycle: Arc<RuntimeLifecycle>,
    output: Option<Arc<jobs::Output>>,
) -> Result<CommandResult> {
    use std::os::unix::process::ExitStatusExt;
    let cancelled = async {
        tokio::select! {
            biased;
            _ = lifecycle.wait_for_stop() => Ok(()),
            stop = stopped => stop.unwrap_or_else(|_| Err(anyhow::anyhow!("Command caller disappeared"))),
        }
    };
    tokio::pin!(cancelled);
    let directory = LeaseDirectory::capture(&lease, request.cwd())?;
    let place = directory.place()?;
    let timeout_seconds = request.timeout_seconds();
    #[cfg(target_os = "linux")]
    let mut command = {
        let systemd_run = system_tool("systemd-run")?;
        let mut command = supervisor(&systemd_run);
        command
            .args([
                "--user",
                "--scope",
                "--quiet",
                "--collect",
                "--expand-environment=no",
            ])
            .arg(format!("--unit={unit}"))
            .args([
                "--property=MemoryMax=2147483648",
                "--property=MemorySwapMax=0",
                "--property=TasksMax=128",
                "--property=CPUQuota=200%",
                "--property=TimeoutStopSec=1",
            ])
            // The runtime deadline is primary; the scope is a crash/startup backstop.
            .arg(format!("--property=RuntimeMaxSec={}", timeout_seconds + 5))
            // systemd otherwise uses argv as the unit's descriptive metadata.
            .arg("--description=Kanto protected command")
            .arg("--");
        command.current_dir(directory.child_path());
        command
    };
    #[cfg(target_os = "macos")]
    let mut command = {
        // The fixed trampoline execs the engine's argv as literal arguments;
        // neither the project path nor the requested shell body is interpolated.
        let mut command = supervisor(Path::new("/bin/sh"));
        command.args(["-c", "exec \"$@\"", "kanto"]);
        command.process_group(0);
        command
    };
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(target_os = "macos")]
    let cwd_fd = directory.child_fd();
    // SAFETY: after fork, only async-signal-safe fchdir/umask/setrlimit syscalls.
    unsafe {
        command.pre_exec(move || {
            #[cfg(target_os = "macos")]
            if libc::fchdir(cwd_fd) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o077));
            for (resource, limit) in [
                (rustix::process::Resource::Core, 0),
                (rustix::process::Resource::Fsize, 512 * 1024 * 1024),
            ] {
                rustix::process::setrlimit(
                    resource,
                    rustix::process::Rlimit {
                        current: Some(limit),
                        maximum: Some(limit),
                    },
                )?;
            }
            Ok(())
        });
    }
    #[cfg(target_os = "linux")]
    let systemctl = system_tool("systemctl")?;
    #[cfg(target_os = "linux")]
    if !prepare_spawn(cancelled.as_mut(), require_supervisor(&systemctl)).await? {
        return Ok(before_spawn(unit));
    }
    // A typed hook's fresh grants/revisions/budgets and scoped secret resolution
    // happen here, not before the read-only supervisor await. Never abandon an
    // already-spawned effect on denial; at this boundary no effect exists yet.
    let environment = tokio::select! {
        biased;
        _ = &mut cancelled => return Ok(before_spawn(unit)),
        result = authorize_spawn => result?,
    };
    // Shell output is retained so the tool-result boundary can redact it. A typed
    // hook's output stays withheld: it is not model-facing command text.
    let retain_output = environment.is_none() || matches!(request, Invocation::Shell(..));
    if let Some(environment) = &environment {
        request.reject_resolved_secrets(environment)?;
        typed::apply_environment(&mut command, environment)?;
    }
    // Arguments come after secret resolution because the engine decides how the
    // saved secrets are delivered. The file, if any, stays open until spawn.
    let _secret_file = match &environment {
        Some(environment) if !environment.is_empty() => {
            request.apply_arguments_with_secrets(&mut command, &place, environment)?
        }
        _ => {
            request.apply_arguments(&mut command, &place)?;
            None
        }
    };
    // Keep the original descriptor-bound cwd; replacement/symlink paths cannot
    // acquire its authority. Stop wins again after an asynchronous authority gate.
    directory.revalidate(&lease, request.cwd())?;
    if tokio::select! { biased; _ = &mut cancelled => true, _ = std::future::ready(()) => false } {
        return Ok(before_spawn(unit));
    }
    let input = request.into_input();
    let mut child = command.spawn().context("Project command could not start")?;
    #[cfg(target_os = "macos")]
    let group = child.id().and_then(|pid| i32::try_from(pid).ok());
    // No fallible `?` after spawn may bypass the authoritative cleanup path.
    #[cfg(test)]
    checkpoint(&lifecycle, Stage::Spawned).await;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stdin = child.stdin.take();
    let mut out = CapturedOutput::new(retain_output);
    let mut err = CapturedOutput::new(retain_output);
    let mut job_stdout = Vec::new();
    let mut job_stderr = Vec::new();
    let mut exit = None;
    let mut pipes_open = false;
    let deadline = tokio::time::sleep(Duration::from_secs(timeout_seconds));
    let (mut status, mut detail) = tokio::select! {
        biased;
        _ = &mut cancelled => (CommandStatus::Cancelled, Some("Stopped. Output so far and file changes were kept.".into())),
        _ = deadline => (CommandStatus::TimedOut, Some("Timed out. Output so far and file changes were kept.".into())),
        result = async {
                    let input=match input {typed::Input::Bytes(bytes)=>Some(bytes),typed::Input::Closed=>None};
                    if let Some(output) = &output {
                        tokio::try_join!(capture_job_pipe(stdout, output, &mut job_stdout), capture_job_pipe(stderr, output, &mut job_stderr),
                            deliver_stdin(stdin,input),
                            async {exit=Some(child.wait().await.map_err(CaptureError::Io)?);Ok(())}).map(|_|())
                    } else {
                        // Output pipes can stay open through a detached child after the shell
                        // exits. Record the exit when it happens, then give the pipes a short
                        // grace period; scope cleanup stops whatever is still running.
                        let has_input = input.is_some();
                        let mut drain = std::pin::pin!(async {
                            tokio::try_join!(capture_pipe(stdout,&mut out),capture_pipe(stderr,&mut err),deliver_stdin(stdin,input)).map(|_|())
                        });
                        let mut wait = std::pin::pin!(child.wait());
                        let status = tokio::select! {
                            biased;
                            drained = &mut drain => {
                                drained?;
                                wait.await.map_err(CaptureError::Io)?
                            }
                            waited = &mut wait => {
                                let status = waited.map_err(CaptureError::Io)?;
                                match tokio::time::timeout(Duration::from_secs(1), &mut drain).await {
                                    Ok(drained) => drained?,
                                    // Stdin may not have reached the process, so the run cannot succeed.
                                    Err(_) if has_input => return Err(CaptureError::Input),
                                    // Only a detached descendant still holds the pipes; its later
                                    // output is not captured and the result says so.
                                    Err(_) => pipes_open = true,
                                }
                                status
                            }
                        };
                        exit = Some(status);
                        Ok(())
                    }
        } => match result {
            Ok(_) => (CommandStatus::Exited, None),
            Err(CaptureError::Limit) => (CommandStatus::OutputLimit, Some("Command stopped at the 256 KiB per-stream output limit. Captured prefixes are retained; remaining output is unavailable. Redirect verbose output to a project file when needed.".into())),
            Err(CaptureError::Io(error)) => (CommandStatus::Failed, Some(format!("Command output/wait failed: {}. Inspect retained effects before retrying.", error.kind()))),
            Err(CaptureError::Input) => (CommandStatus::Failed, Some("Typed stdin delivery failed or the pipe closed before delivery. Effects may already have begun; the owned process tree is stopped and reaped. Do not replay automatically.".into())),
        }
    };
    if let Some(output) = &output {
        for partial in [&job_stdout, &job_stderr] {
            if !partial.is_empty() {
                if let Err(error) = output.append(partial).await {
                    tracing::warn!(%error, "Command partial output could not be retained");
                }
            }
        }
    }
    // Also stop detached descendants after ordinary exit. Scope names are fresh
    // backend-generated identities; never signal a model-supplied PID or unit.
    let output_truncated = status == CommandStatus::OutputLimit || !retain_output || pipes_open;
    #[cfg(test)]
    checkpoint(&lifecycle, Stage::Cleanup).await;
    #[cfg(target_os = "linux")]
    let mut cleanup_confirmed = settle_scope(&systemctl, &unit).await;
    #[cfg(target_os = "macos")]
    if let Some(group) = group {
        // Only the group created by this spawn, never a caller-supplied PID.
        // SAFETY: a positive group id is passed as a negative kill target.
        unsafe {
            libc::kill(-group, libc::SIGKILL);
        }
    }
    #[cfg(target_os = "macos")]
    let mut cleanup_confirmed = false;
    if !cleanup_confirmed {
        // One diagnostic per command, not an unbounded log on every retry.
        // A missing/unreachable manager is NOT evidence of an empty scope.
        tracing::warn!(scope = %unit,
            "Command scope cleanup is unconfirmed; retaining project lease and slot. Verify user-systemd access from the backend execution environment. No command replay.");
    }
    if exit.is_none() {
        // A very early stop may observe not-found before systemd-run finished
        // registering its scope. Reap the launcher, then observe the scope AGAIN
        // so that first observation cannot prematurely release its lease/slot.
        cleanup_confirmed = false;
        while exit.is_none() {
            let _ = child.start_kill();
            // Settlement is not abandoned merely because the deadline expired.
            match child.wait().await {
                Ok(value) => exit = Some(value),
                Err(_) => {
                    status = CommandStatus::Failed;
                    detail = Some("Supervisor wait is unconfirmed; retaining effect custody until it can be reaped. Do not replay.".into());
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
            }
        }
    }
    #[cfg(target_os = "macos")]
    if let Some(group) = group {
        // An absent process group is the only confirmation. Permission or
        // observation errors never count as successful cleanup.
        for _ in 0..20 {
            // SAFETY: signal zero only checks the group.
            let absent = unsafe { libc::kill(-group, 0) } < 0
                && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
            if absent {
                cleanup_confirmed = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }
    #[cfg(target_os = "linux")]
    while !cleanup_confirmed {
        // Keep the project lease and command slot until the OS confirms cleanup.
        // These are idempotent cleanup/status operations, never command retries.
        tokio::time::sleep(Duration::from_millis(500)).await;
        cleanup_confirmed = settle_scope(&systemctl, &unit).await;
    }
    if !retain_output {
        let notice = "Output withheld because this invocation received scoped secrets. Process output is untrusted and can disclose credentials, including encoded values.";
        detail = Some(match detail {
            Some(detail) => format!("{detail} {notice}"),
            None => notice.into(),
        });
    }
    let output_lossy =
        std::str::from_utf8(&out.bytes).is_err() || std::str::from_utf8(&err.bytes).is_err();
    Ok(CommandResult {
        outcome: CommandOutcome {
            scope: unit,
            status,
            exit_code: exit.and_then(|s| s.code()),
            signal: exit.and_then(|s| s.signal()),
            // Contract counts retained bytes, not secret-bearing discarded bytes.
            stdout_bytes: out.bytes.len() as u64,
            stderr_bytes: err.bytes.len() as u64,
            output_lossy,
            output_truncated,
            cleanup_confirmed,
        },
        stdout: String::from_utf8_lossy(&out.bytes).into_owned(),
        stderr: String::from_utf8_lossy(&err.bytes).into_owned(),
        detail,
    })
}

enum CaptureError {
    Limit,
    Io(std::io::Error),
    Input,
}
struct CapturedOutput {
    bytes: Vec<u8>,
    total: u64,
    retain: bool,
}
impl CapturedOutput {
    fn new(retain: bool) -> Self {
        Self {
            bytes: Vec::new(),
            total: 0,
            retain,
        }
    }
}
/// Invalid bytes are rendered lossily, but an incomplete final character waits for more bytes.
fn complete_utf8_len(bytes: &[u8]) -> usize {
    let mut offset = 0;
    loop {
        match std::str::from_utf8(&bytes[offset..]) {
            Ok(_) => return bytes.len(),
            Err(error) => {
                offset += error.valid_up_to();
                match error.error_len() {
                    Some(length) => offset += length,
                    None => return offset,
                }
            }
        }
    }
}

async fn capture_job_pipe(
    stream: Option<impl AsyncRead + Unpin>,
    output: &jobs::Output,
    line: &mut Vec<u8>,
) -> std::result::Result<(), CaptureError> {
    let mut stream = stream.ok_or(CaptureError::Input)?;
    let mut buffer = [0; 8192];
    loop {
        let count = stream.read(&mut buffer).await.map_err(CaptureError::Io)?;
        line.extend_from_slice(&buffer[..count]);
        // One append per pipe read, not per newline. Keep incomplete UTF-8 and
        // a short partial line together so interleaved streams stay readable.
        let complete = complete_utf8_len(line);
        let flush = if line.len() >= 8192 {
            complete
        } else {
            line[..complete]
                .iter()
                .rposition(|byte| *byte == b'\n')
                .map_or(0, |at| at + 1)
        };
        if flush > 0 {
            output
                .append(&line[..flush])
                .await
                .map_err(|error| CaptureError::Io(std::io::Error::other(error)))?;
            line.drain(..flush);
        }
        if count == 0 {
            if !line.is_empty() {
                output
                    .append(line)
                    .await
                    .map_err(|error| CaptureError::Io(std::io::Error::other(error)))?;
                line.clear();
            }
            return Ok(());
        }
    }
}

async fn capture_pipe(
    stream: Option<impl AsyncRead + Unpin>,
    output: &mut CapturedOutput,
) -> std::result::Result<(), CaptureError> {
    let stream = stream.ok_or_else(|| {
        CaptureError::Io(std::io::Error::other("Command output pipe unavailable"))
    })?;
    capture_output(stream, output).await
}
async fn capture_output(
    mut stream: impl AsyncRead + Unpin,
    output: &mut CapturedOutput,
) -> std::result::Result<(), CaptureError> {
    let mut buffer = [0; 8192];
    loop {
        let count = stream.read(&mut buffer).await.map_err(CaptureError::Io)?;
        if count == 0 {
            return Ok(());
        }
        let available = OUTPUT_LIMIT.saturating_sub(output.total as usize);
        let accepted = count.min(available);
        if output.retain {
            output.bytes.extend_from_slice(&buffer[..accepted]);
        }
        output.total += accepted as u64;
        buffer.fill(0);
        if count > available {
            return Err(CaptureError::Limit);
        }
    }
}
#[cfg(test)]
async fn capture(
    stream: impl AsyncRead + Unpin,
    bytes: &mut Vec<u8>,
) -> std::result::Result<(), CaptureError> {
    let total = bytes.len() as u64;
    let mut output = CapturedOutput {
        bytes: std::mem::take(bytes),
        total,
        retain: true,
    };
    let result = capture_output(stream, &mut output).await;
    *bytes = output.bytes;
    result
}
async fn deliver_stdin(
    stream: Option<impl AsyncWrite + Unpin>,
    input: Option<Vec<u8>>,
) -> std::result::Result<(), CaptureError> {
    let Some(input) = input else {
        return Ok(());
    };
    let mut stream = stream.ok_or(CaptureError::Input)?;
    // This future is joined with output and wait under the SAME deadline/stop
    // select. Dropping it closes stdin before scope cleanup, never its lease.
    stream
        .write_all(&input)
        .await
        .map_err(|_| CaptureError::Input)?;
    stream.shutdown().await.map_err(|_| CaptureError::Input)?;
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
mod tests;

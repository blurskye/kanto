//! Backend-only hook process inputs. These are not ingress DTOs or authority.
use super::*;
use crate::credentials::named::SecretEnvironment;
use crate::execution::engine::{secret_pairs, Place, SecretDelivery, SECRETS_FD, SECRETS_REFUSED};
use anyhow::bail;
use std::path::Component;

pub const STDIN_LIMIT: usize = 256 * 1024;
pub const ARGUMENT_BYTES_LIMIT: usize = 64 * 1024;
pub const ARGUMENT_COUNT_LIMIT: usize = 128;
const ENVIRONMENT_BYTES_LIMIT: usize = 128 * 1024;

/// Exact executable and literal argv; event bytes are never interpolated into
/// shell text. An explicitly configured interpreter still requires its actual
/// unsandboxed-process grant. Neither this type nor JSON metadata confers it.
pub struct TypedInvocation {
    executable: PathBuf,
    arguments: Vec<String>,
    cwd: String,
    stdin_json: Vec<u8>,
    timeout_seconds: u64,
}
impl TypedInvocation {
    pub fn new(
        executable: PathBuf,
        arguments: Vec<String>,
        cwd: String,
        stdin_json: Vec<u8>,
        timeout_seconds: u64,
    ) -> Result<Self> {
        let path = executable.to_str().context("Executable must be UTF-8.")?;
        ensure!(
            executable.is_absolute()
                && executable.file_name().is_some()
                && path.len() <= 4096
                && !path.contains('\0')
                && executable
                    .components()
                    .all(|part| matches!(part, Component::RootDir | Component::Normal(_))),
            "Choose an explicit absolute executable without parent traversal or NUL."
        );
        ensure!(
            arguments.len() <= ARGUMENT_COUNT_LIMIT
                && arguments
                    .iter()
                    .all(|value| value.len() <= 16 * 1024 && !value.contains('\0'))
                && arguments.iter().map(|value| value.len() + 1).sum::<usize>()
                    <= ARGUMENT_BYTES_LIMIT,
            "Literal arguments exceed their byte/count bounds or contain NUL."
        );
        ensure!(
            !cwd.is_empty() && !cwd.contains('\0'),
            "Choose a relative working directory without NUL."
        );
        crate::projects::Directory::parts(&cwd)?;
        ensure!(
            (1..=300).contains(&timeout_seconds),
            "Typed checks require a timeout from 1 to 300 seconds within the accepted work budget."
        );
        ensure!(
            !stdin_json.is_empty() && stdin_json.len() <= STDIN_LIMIT,
            "Typed JSON stdin must contain 1–262144 bytes."
        );
        // Validate but do not reserialize: exact whitespace, Unicode and CRLF
        // belong to the captured event/input. Parser errors can quote content.
        let json = serde_json::from_slice::<Value>(&stdin_json)
            .map_err(|_| anyhow::anyhow!("Typed stdin is not valid bounded JSON."))?;
        ensure!(json.is_object(), "Typed stdin must be a JSON event object.");
        Ok(Self {
            executable,
            arguments,
            cwd,
            stdin_json,
            timeout_seconds,
        })
    }
}
impl std::fmt::Debug for TypedInvocation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Even configured argv/path may accidentally contain a credential;
        // never make ordinary diagnostics another secret readback boundary.
        f.write_str("TypedInvocation([REDACTED])")
    }
}

pub(super) enum Invocation {
    // Optional bytes go to the shell's stdin; the command text itself stays fixed.
    // The engine decides what the shell runs under. Typed hooks always run here.
    Shell(RunCommand, Option<Vec<u8>>, Arc<dyn Engine>),
    Typed(TypedInvocation),
}
pub(super) enum Input {
    Closed,
    Bytes(Vec<u8>),
}
impl Invocation {
    pub(super) fn cwd(&self) -> &str {
        match self {
            Self::Shell(request, _, _) => &request.cwd,
            Self::Typed(request) => &request.cwd,
        }
    }
    pub(super) fn timeout_seconds(&self) -> u64 {
        match self {
            Self::Shell(request, _, _) => request.timeout_seconds(),
            Self::Typed(request) => request.timeout_seconds,
        }
    }
    pub(super) fn apply_arguments(&self, command: &mut Command, place: &Place) -> Result<()> {
        match self {
            Self::Shell(request, input, engine) => {
                let stdin = if input.is_some() {
                    Stdio::piped()
                } else {
                    Stdio::null()
                };
                command
                    .args(engine.shell_argv(place, &request.command)?)
                    .stdin(stdin);
            }
            Self::Typed(request) => {
                command
                    .arg(&request.executable)
                    .args(&request.arguments)
                    .stdin(Stdio::piped());
            }
        }
        Ok(())
    }
    /// `apply_arguments` for a command that also receives saved secrets. The
    /// engine decides how they arrive; one that cannot receive them refuses, so
    /// they are never dropped silently. The returned file must stay open until spawn.
    pub(super) fn apply_arguments_with_secrets(
        &self,
        command: &mut Command,
        place: &Place,
        secrets: &SecretEnvironment,
    ) -> Result<Option<File>> {
        use std::io::{Seek, Write};
        let Self::Shell(request, input, engine) = self else {
            self.apply_arguments(command, place)?;
            return Ok(None);
        };
        match engine.secret_delivery() {
            SecretDelivery::Environment => {
                self.apply_arguments(command, place)?;
                Ok(None)
            }
            SecretDelivery::Unsupported => bail!("{SECRETS_REFUSED}"),
            #[cfg(not(target_os = "linux"))]
            SecretDelivery::ArgsFile => bail!("{SECRETS_REFUSED}"),
            #[cfg(target_os = "linux")]
            SecretDelivery::ArgsFile => {
                let memory =
                    rustix::fs::memfd_create("kanto-secrets", rustix::fs::MemfdFlags::CLOEXEC)
                        .context("Saved secrets could not be prepared. No command started.")?;
                let mut file = File::from(memory);
                file.write_all(&secret_pairs(secrets.values()))?;
                file.rewind()?;
                let source = std::os::fd::AsRawFd::as_raw_fd(&file);
                // SAFETY: after fork, only the async-signal-safe dup2 syscall. The copy
                // has no close-on-exec flag, so the sandbox launcher can read it.
                unsafe {
                    command.pre_exec(move || {
                        if libc::dup2(source, SECRETS_FD) < 0 {
                            return Err(std::io::Error::last_os_error());
                        }
                        Ok(())
                    });
                }
                let stdin = if input.is_some() {
                    Stdio::piped()
                } else {
                    Stdio::null()
                };
                command
                    .args(engine.shell_argv_with_secrets_fd(place, &request.command, SECRETS_FD)?)
                    .stdin(stdin);
                Ok(Some(file))
            }
        }
    }
    pub(super) fn reject_resolved_secrets(&self, environment: &SecretEnvironment) -> Result<()> {
        let request = match self {
            Self::Typed(request) => request,
            Self::Shell(command, _, _) => {
                // The command text is model-written and must never carry a resolved value.
                anyhow::ensure!(
                    environment.redact_output(&command.command) == command.command,
                    "A resolved credential appeared in the command text. No command started."
                );
                return Ok(());
            }
        };
        // Do not place known bound values in process listings or event pipes.
        // This catches accidental exact-value copies, not arbitrary encodings;
        // configured argv and public event metadata must be nonsecret by design.
        let safe = |text: &str| environment.redact_output(text) == text;
        let event = serde_json::from_slice::<Value>(&request.stdin_json)
            .map_err(|_| anyhow::anyhow!("Typed stdin validation failed. No command started."))?;
        ensure!(safe(request.executable.to_str().unwrap_or("")) && safe(&request.cwd)
            && request.arguments.iter().all(|arg| safe(arg))
            && !json_contains_secret(&event, environment),
            "A resolved credential appeared in executable/argv/cwd/event input. Use only its protected environment binding. No command started.");
        Ok(())
    }
    pub(super) fn into_input(self) -> Input {
        match self {
            Self::Shell(_, input, _) => input.map_or(Input::Closed, Input::Bytes),
            Self::Typed(request) => Input::Bytes(request.stdin_json),
        }
    }
}

pub(super) fn json_contains_secret(value: &Value, environment: &SecretEnvironment) -> bool {
    let contains = |text: &str| environment.redact_output(text) != text;
    match value {
        Value::String(text) => contains(text),
        Value::Array(values) => values
            .iter()
            .any(|value| json_contains_secret(value, environment)),
        Value::Object(values) => values
            .iter()
            .any(|(key, value)| contains(key) || json_contains_secret(value, environment)),
        _ => false,
    }
}

/// Runs inside the same owned task and process slots as legacy shell tools.
/// `authorize_spawn` is polled AFTER supervisor preflight, immediately before
/// the final lease/stop checks. It must recheck current runtime/principal/run,
/// captured hook/config/target revisions and remaining budgets, and resolve only
/// the exact named-secret consumer bindings. It is NOT client supplied grants.
/// `custody` retains that ORIGINAL authority through physical cleanup, separately
/// from the consumed spawn future. None is only for genuinely unbound commands.
/// Persist accepted invocation/claim before calling. No automatic replay.
pub async fn run_typed(
    owner: &Arc<RuntimeLifecycle>,
    lease: File,
    invocation: TypedInvocation,
    authorize_spawn: impl Future<Output = Result<Option<SecretEnvironment>>> + Send + 'static,
    custody: Option<crate::projects::effect::LiveAuthority>,
    cancelled: impl Future<Output = Result<()>>,
) -> Result<CommandResult> {
    super::start_owned(
        owner,
        lease,
        Invocation::Typed(invocation),
        authorize_spawn,
        custody,
        cancelled,
    )
    .await
}

/// Only secret custody can construct SecretEnvironment. Validate its exact
/// slots again at this physical boundary before restoring our fixed manager
/// environment. Never format the populated Command, env values or argv.
pub(super) fn apply_environment(
    command: &mut Command,
    environment: &SecretEnvironment,
) -> Result<()> {
    command.env_clear();
    environment.apply_to(command);
    validate_environment(command)?;
    super::supervisor_environment(command);
    Ok(())
}
fn valid_effect_environment_slot(name: &str) -> bool {
    crate::credentials::named::valid_environment_slot(name)
        && ![
            "DBUS_",
            "XDG_",
            "SYSTEMD_",
            "CREDENTIALS_",
            "LISTEN_",
            "NOTIFY_",
            "WATCHDOG_",
            "LC_",
            "MALLOC_",
            "GLIBC_",
        ]
        .iter()
        .any(|prefix| name.starts_with(prefix))
        && !matches!(
            name,
            "LANG"
                | "LANGUAGE"
                | "TZ"
                | "LOCPATH"
                | "GCONV_PATH"
                | "TMPDIR"
                | "TMP"
                | "TEMP"
                | "PAGER"
                | "SYSTEMD_PAGER"
                | "PYTHONSTARTUP"
                | "PYTHONINSPECT"
                | "PYTHONWARNINGS"
                | "PERLIO"
                | "RUBYLIB"
                | "BASHOPTS"
                | "SHELLOPTS"
        )
}
fn validate_environment(command: &Command) -> Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let mut total = 0usize;
    let mut count = 0usize;
    for (name, value) in command.as_std().get_envs() {
        let name = name.to_str().context("Environment slot is invalid.")?;
        let value = value
            .context("Environment binding is unavailable.")?
            .as_bytes();
        ensure!(valid_effect_environment_slot(name) && !value.contains(&0),
            "Environment binding is a process/supervisor-control slot or contains NUL. No command started.");
        count += 1;
        total = total
            .saturating_add(name.len())
            .saturating_add(value.len())
            .saturating_add(2);
        ensure!(
            count <= 32 && total <= ENVIRONMENT_BYTES_LIMIT,
            "Scoped environment exceeds its byte/count bounds. No command started."
        );
    }
    Ok(())
}

/// Captures the descriptor-bound cwd before any await and verifies the same
/// root/cwd identities again afterwards. Current-directory resolution in the
/// child uses its inherited descriptor before exec closes CLOEXEC handles.
pub(super) struct LeaseDirectory {
    root: PathBuf,
    cwd: File,
}
impl LeaseDirectory {
    pub(super) fn capture(lease: &File, relative: &str) -> Result<Self> {
        use std::os::unix::fs::MetadataExt;
        let metadata = lease.metadata()?;
        ensure!(
            metadata.is_dir() && metadata.nlink() > 0,
            "Project command requires an available directory lease."
        );
        let root = descriptor_path(lease)?;
        ensure!(
            root.is_absolute() && root.parent().is_some(),
            "Project command directory is unavailable."
        );
        let directory = crate::projects::Directory::open(
            root.to_str().context("Project path must be UTF-8.")?,
            &metadata.dev().to_string(),
            &metadata.ino().to_string(),
        )?;
        let cwd = directory.listing_directory(relative)?;
        Ok(Self { root, cwd })
    }
    pub(super) fn revalidate(&self, lease: &File, relative: &str) -> Result<()> {
        use std::os::unix::fs::MetadataExt;
        let fresh = Self::capture(lease, relative)?;
        let old = self.cwd.metadata()?;
        let current = fresh.cwd.metadata()?;
        ensure!(
            self.root == fresh.root
                && old.nlink() > 0
                && old.dev() == current.dev()
                && old.ino() == current.ino(),
            "Project command directory changed during spawn preparation. No command started."
        );
        Ok(())
    }
    #[cfg(target_os = "linux")]
    pub(super) fn child_path(&self) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", self.cwd.as_raw_fd()))
    }
    /// The real host paths of the project and the working directory, read from
    /// the descriptors this capture already holds. Sandboxes bind these paths.
    pub(super) fn place(&self) -> Result<Place> {
        let cwd = descriptor_path(&self.cwd)?;
        ensure!(
            cwd.starts_with(&self.root),
            "Project command directory is outside its project. No command started."
        );
        Ok(Place {
            // The run's selected project is the only folder granted for now.
            granted_roots: vec![self.root.clone()],
            cwd,
        })
    }
}

#[cfg(target_os = "linux")]
fn descriptor_path(file: &File) -> Result<PathBuf> {
    Ok(std::fs::read_link(format!(
        "/proc/self/fd/{}",
        file.as_raw_fd()
    ))?)
}

#[cfg(target_os = "macos")]
fn descriptor_path(file: &File) -> Result<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let mut path = [0u8; libc::MAXPATHLEN as usize];
    // SAFETY: F_GETPATH writes at most MAXPATHLEN bytes to the live buffer.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETPATH, path.as_mut_ptr()) } < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let len = path
        .iter()
        .position(|byte| *byte == 0)
        .context("Project path is too long.")?;
    Ok(std::ffi::OsStr::from_bytes(&path[..len]).into())
}

#[cfg(target_os = "macos")]
impl LeaseDirectory {
    pub(super) fn child_fd(&self) -> i32 {
        self.cwd.as_raw_fd()
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests;

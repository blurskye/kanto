//! Where a run's shell commands and file tools execute. The admitted run keeps
//! its bot engine or its chat access level. The command supervisor and the file
//! tools only ask the run's engine what to launch and where to read. Host is
//! this computer as the signed-in user; restricted chat engines use bubblewrap
//! or Seatbelt. Engines that have not landed yet refuse their runs rather than
//! moving them to this computer.
use super::command_platform::{self, CommandLane, Platform};
use crate::runs::context::AdmittedRunRequest;
use anyhow::{bail, ensure, Context, Result};
use kanto_contracts::{bots::EngineConfig, runs::access::AccessScope};
use std::{
    ffi::OsString,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    sync::Arc,
};

#[cfg(any(target_os = "macos", test))]
mod seatbelt;

/// The `--args` payload for saved secrets: NUL-separated `--setenv NAME VALUE`.
pub(crate) fn secret_pairs<'a>(pairs: impl Iterator<Item = (&'a str, &'a str)>) -> Vec<u8> {
    let mut bytes = Vec::new();
    for (name, value) in pairs {
        for part in ["--setenv", name, value] {
            bytes.extend_from_slice(part.as_bytes());
            bytes.push(0);
        }
    }
    bytes
}

/// The fixed command search path. Administrator-managed folders only, never model input.
pub(crate) const SAFE_PATH: &str = "/run/current-system/sw/bin:/usr/local/bin:/usr/bin:/bin";
const BWRAP_MISSING: &str = "Install bubblewrap to use Workspace write.";

#[derive(Debug)]
pub(crate) struct BwrapMissing {
    chat: bool,
}

impl std::fmt::Display for BwrapMissing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.chat {
            BWRAP_MISSING
        } else {
            "Install bubblewrap to use the sandbox"
        })
    }
}

impl std::error::Error for BwrapMissing {}
pub(crate) const SECRETS_REFUSED: &str =
    "Saved secrets can't be used with this bot's engine yet. No command started.";
const COMING_SOON: &str = "Coming soon";
/// Where the bot's private home appears inside the sandbox, and HOME there.
const SANDBOX_HOME: &str = "/home/kanto";
/// System folders the sandbox may read. Everything else is absent, including the
/// user's home, the user runtime directory and the bus sockets under /run.
const READ_ONLY_SYSTEM_PATHS: [&str; 9] = [
    "/usr",
    "/bin",
    "/sbin",
    "/lib",
    "/lib32",
    "/lib64",
    "/etc",
    "/opt",
    "/nix/store",
];
const CURRENT_SYSTEM: &str = "/run/current-system";
const FALLBACK_BINARY_DIRECTORIES: [&str; 4] = [
    "/run/current-system/sw/bin",
    "/usr/local/bin",
    "/usr/bin",
    "/bin",
];

/// The real host folders one shell command runs in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    /// Every folder the command may change. For now this is only the run's
    /// selected project; project grants for bots add more folders here.
    pub(crate) granted_roots: Vec<PathBuf>,
    /// The working directory. It must be inside one of the granted folders.
    pub(crate) cwd: PathBuf,
}

/// Where file tools read and write. A remote engine adds its own variant when it lands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileRoot {
    /// The run's project folder on this computer, reached through the project lease.
    Local,
}

/// What the UI and the run prompt show about an engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Description {
    /// The stable key, the same as the engine's `kind` in stored settings.
    pub(crate) kind: &'static str,
    /// The plain name shown to people.
    pub(crate) label: &'static str,
}

fn describe_config(config: &EngineConfig) -> Description {
    Description {
        kind: config.kind(),
        label: config.label(),
    }
}

/// How saved secrets reach a command under an engine. Values never go in argv.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SecretDelivery {
    /// The command inherits them as environment variables.
    Environment,
    /// The engine reads `--setenv` pairs from a descriptor passed with `--args`.
    ArgsFile,
    /// The engine cannot receive them safely, so such a command is refused.
    Unsupported,
}

/// The descriptor number that carries a sandbox's secret pairs.
pub(crate) const SECRETS_FD: i32 = 63;

/// One way a run's shell commands and file tools execute.
pub(crate) trait Engine: Send + Sync {
    /// The kind and plain name for the UI and the run prompt.
    fn describe(&self) -> Description;
    /// Ready to run now, or the plain reason it cannot be.
    fn health(&self) -> Result<()>;
    /// The argv that runs `command` with `/bin/sh -c` inside `place`.
    fn shell_argv(&self, place: &Place, command: &str) -> Result<Vec<OsString>>;
    /// How saved secrets reach this engine's commands.
    fn secret_delivery(&self) -> SecretDelivery {
        SecretDelivery::Unsupported
    }
    /// `shell_argv` for an engine that reads secret pairs from descriptor `fd`.
    fn shell_argv_with_secrets_fd(
        &self,
        _place: &Place,
        _command: &str,
        _fd: i32,
    ) -> Result<Vec<OsString>> {
        bail!("{SECRETS_REFUSED}")
    }
    /// Where file tools reach the project.
    fn file_root(&self) -> Result<FileRoot>;
    /// Whether the runtime may start helper processes, such as language servers,
    /// directly on this computer for this engine.
    fn unsandboxed_helpers_allowed(&self) -> bool;
}

/// This computer as the signed-in user.
struct Host;

impl Engine for Host {
    fn describe(&self) -> Description {
        describe_config(&EngineConfig::Host)
    }
    fn health(&self) -> Result<()> {
        Ok(())
    }
    fn shell_argv(&self, _place: &Place, command: &str) -> Result<Vec<OsString>> {
        Ok(shell(command))
    }
    fn secret_delivery(&self) -> SecretDelivery {
        SecretDelivery::Environment
    }
    fn file_root(&self) -> Result<FileRoot> {
        Ok(FileRoot::Local)
    }
    fn unsandboxed_helpers_allowed(&self) -> bool {
        true
    }
}

/// This computer inside bubblewrap. Chat commands get a read-only home;
/// bots keep their own separate writable home.
struct Sandbox {
    network: bool,
    home: SandboxHome,
}

enum SandboxHome {
    Private(PathBuf),
    Chat { data_dir: PathBuf, writable: bool },
}

impl Engine for Sandbox {
    fn describe(&self) -> Description {
        describe_config(&EngineConfig::Sandbox {
            network: self.network,
        })
    }
    fn health(&self) -> Result<()> {
        self.require_bubblewrap(bubblewrap()).map(|_| ())
    }
    fn shell_argv(&self, place: &Place, command: &str) -> Result<Vec<OsString>> {
        self.argv(place, command, None)
    }
    fn secret_delivery(&self) -> SecretDelivery {
        SecretDelivery::ArgsFile
    }
    fn shell_argv_with_secrets_fd(
        &self,
        place: &Place,
        command: &str,
        fd: i32,
    ) -> Result<Vec<OsString>> {
        self.argv(place, command, Some(fd))
    }
    fn file_root(&self) -> Result<FileRoot> {
        // File tools stay on this computer. Their project-root checks confine
        // them to the granted folder, whatever the sandbox does to commands.
        Ok(FileRoot::Local)
    }
    fn unsandboxed_helpers_allowed(&self) -> bool {
        false
    }
}

impl Sandbox {
    fn require_bubblewrap(&self, bwrap: Option<PathBuf>) -> Result<PathBuf> {
        bwrap.ok_or_else(|| {
            BwrapMissing {
                chat: matches!(self.home, SandboxHome::Chat { .. }),
            }
            .into()
        })
    }

    /// bubblewrap clears the environment, so saved secrets come in as `--setenv`
    /// pairs read from `secrets_fd` (`--args`). Their values never reach argv.
    fn argv(&self, place: &Place, command: &str, secrets_fd: Option<i32>) -> Result<Vec<OsString>> {
        let bwrap = self.require_bubblewrap(bubblewrap())?;
        let options = self.options(place)?;
        if let SandboxHome::Private(home) = &self.home {
            ensure_private_home(home)?;
        }
        let mut argv = vec![bwrap.into_os_string()];
        argv.extend(options);
        if let Some(fd) = secrets_fd {
            argv.extend(["--args".into(), fd.to_string().into()]);
        }
        argv.push("--".into());
        argv.extend(shell(command));
        Ok(argv)
    }

    /// The bubblewrap options for one command. Mounts are ordered so that every
    /// mount point is created inside the fresh root, never in a host folder.
    fn options(&self, place: &Place) -> Result<Vec<OsString>> {
        ensure!(
            !place.granted_roots.is_empty()
                && place.granted_roots.iter().all(|root| root.is_absolute()
                    && (!matches!(self.home, SandboxHome::Private(_))
                        || !root.starts_with(SANDBOX_HOME)))
                && place
                    .granted_roots
                    .iter()
                    .any(|root| place.cwd.starts_with(root)),
            "Sandbox commands must run inside their granted project folder."
        );
        let home = match &self.home {
            SandboxHome::Private(_) => PathBuf::from(SANDBOX_HOME),
            SandboxHome::Chat { .. } => dirs::home_dir()
                .context("Set your home folder before running commands.")?
                .canonicalize()
                .context("Check that your home folder is available.")?,
        };
        self.mount_options(place, &home)
    }

    fn mount_options(&self, place: &Place, home: &Path) -> Result<Vec<OsString>> {
        let text = OsString::from;
        let path = |value: &Path| value.as_os_str().to_owned();
        let mut args = vec![
            text("--unshare-all"),
            text("--die-with-parent"),
            text("--new-session"),
        ];
        if self.network {
            args.push(text("--share-net"));
        }
        args.extend([
            text("--dev"),
            text("/dev"),
            text("--proc"),
            text("/proc"),
            text("--tmpfs"),
            text("/tmp"),
        ]);
        for system in READ_ONLY_SYSTEM_PATHS {
            if Path::new(system).exists() {
                args.extend([text("--ro-bind"), text(system), text(system)]);
            }
        }
        if let Ok(current) = std::fs::canonicalize(CURRENT_SYSTEM) {
            args.extend([text("--ro-bind"), path(&current), text(CURRENT_SYSTEM)]);
        }
        let writable = match &self.home {
            SandboxHome::Private(source) => {
                args.extend([text("--bind"), path(source), path(home)]);
                true
            }
            SandboxHome::Chat { writable, .. } => {
                ensure!(
                    home.parent().is_some()
                        && !mount_conflict(home)
                        && place.granted_roots.iter().all(|root| !mount_conflict(root)),
                    "Choose a project and home folder away from system folders."
                );
                args.extend([text("--ro-bind"), path(home), path(home)]);
                *writable
            }
        };
        for root in &place.granted_roots {
            mount_project(&mut args, root, writable);
        }
        if let SandboxHome::Chat { data_dir, .. } = &self.home {
            protect_chat_paths(&mut args, place, home, data_dir, writable)?;
            args.extend([
                text("--remount-ro"),
                text("/dev"),
                text("--remount-ro"),
                text("/"),
            ]);
        }
        args.extend([text("--chdir"), path(&place.cwd)]);
        args.push(text("--clearenv"));
        args.extend([text("--setenv"), text("HOME"), path(home)]);
        let mut search = path(&home.join(".cargo/bin"));
        search.push(":");
        search.push(home.join(".local/bin"));
        search.push(":");
        search.push(SAFE_PATH);
        args.extend([text("--setenv"), text("PATH"), search]);
        Ok(args)
    }
}

// Never cover the sandbox's own mounts with a host directory.
fn mount_conflict(path: &Path) -> bool {
    path == Path::new("/tmp")
        || ["/dev", "/proc"]
            .iter()
            .any(|mount| path.starts_with(mount) || Path::new(mount).starts_with(path))
}

fn existing_directory(path: &Path) -> Result<Option<PathBuf>> {
    match path.canonicalize() {
        Ok(path) if path.is_dir() => Ok(Some(path)),
        Ok(_) => Ok(None),
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(None)
        }
        Err(error) => Err(error).context("Check that your private folders can be hidden."),
    }
}

/// Cover private data last, even when it lies inside a writable project. A
/// symlink to a private directory must not leave the target visible elsewhere.
fn protect_chat_paths(
    args: &mut Vec<OsString>,
    place: &Place,
    home: &Path,
    data_dir: &Path,
    writable: bool,
) -> Result<()> {
    const BROWSERS: [&str; 4] = [".mozilla", "google-chrome", "chromium", "BraveSoftware"];
    let mut private = vec![home.join(BROWSERS[0])];
    private.extend(
        BROWSERS[1..]
            .iter()
            .map(|name| home.join(".config").join(name)),
    );
    let flatpak = home.join(".var/app");
    if let Some(flatpak) = existing_directory(&flatpak)? {
        for app in std::fs::read_dir(flatpak)? {
            let app = app?.path();
            private.push(app.join(BROWSERS[0]));
            private.extend(
                BROWSERS[1..]
                    .iter()
                    .map(|name| app.join("config").join(name)),
            );
        }
    }
    for name in [".ssh", ".gnupg"] {
        if let Some(target) = existing_directory(&home.join(name))? {
            if place
                .granted_roots
                .iter()
                .any(|root| target.starts_with(root))
            {
                let target = target.into_os_string();
                args.extend(["--ro-bind".into(), target.clone(), target]);
            }
        }
    }
    if let Some(data) = existing_directory(data_dir)? {
        ensure!(
            !home.starts_with(&data),
            "Move your home folder outside Kanto's data folder."
        );
        let path = data.as_os_str().to_owned();
        // Scratch projects live inside the data folder. Mask the parent and
        // then restore only this chat's granted scratch project, not its neighbors.
        let scratch_parent = data.join("scratch");
        let mut scratch = Vec::new();
        for root in &place.granted_roots {
            if root.starts_with(&data) {
                ensure!(
                    root.parent() == Some(scratch_parent.as_path())
                        && root
                            .file_name()
                            .and_then(|name| name.to_str())
                            .is_some_and(
                                |name| name.len() == 32 && uuid::Uuid::parse_str(name).is_ok()
                            ),
                    "Choose a project outside Kanto's data folder."
                );
                scratch.push(root);
            }
        }
        if visible(&data, place, home) || !scratch.is_empty() {
            args.extend(["--tmpfs".into(), path.clone()]);
            for root in scratch {
                mount_project(args, root, writable);
            }
            args.extend(["--remount-ro".into(), path]);
        }
    }
    let mut hidden = Vec::new();
    for candidate in private {
        if let Some(target) = existing_directory(&candidate)? {
            ensure!(
                !home.starts_with(&target)
                    && !place
                        .granted_roots
                        .iter()
                        .any(|root| root.starts_with(&target)),
                "Choose a project and home folder outside browser folders."
            );
            // Folders outside all host mounts are already hidden.
            if visible(&target, place, home) {
                hidden.push(target);
            }
        }
    }
    hidden.sort_unstable();
    let mut masks = Vec::<PathBuf>::new();
    for target in hidden {
        if !masks.iter().any(|parent| target.starts_with(parent)) {
            let path = target.as_os_str().to_owned();
            args.extend(["--tmpfs".into(), path.clone(), "--remount-ro".into(), path]);
            masks.push(target);
        }
    }
    Ok(())
}

fn visible(path: &Path, place: &Place, home: &Path) -> bool {
    path.starts_with(home)
        || place
            .granted_roots
            .iter()
            .any(|root| path.starts_with(root))
        || READ_ONLY_SYSTEM_PATHS
            .iter()
            .any(|root| path.starts_with(root))
        || path.starts_with(CURRENT_SYSTEM)
}

fn mount_project(args: &mut Vec<OsString>, root: &Path, writable: bool) {
    let path = root.as_os_str().to_owned();
    args.extend([
        if writable { "--bind" } else { "--ro-bind" }.into(),
        path.clone(),
        path,
    ]);
    // Repository config and hooks name programs that Git runs on this computer.
    for protected in [".git/config", ".git/hooks"] {
        let target = root.join(protected);
        if target.exists() {
            let path = target.into_os_string();
            args.extend(["--ro-bind".into(), path.clone(), path]);
        }
    }
}

/// An engine whose lane has not landed. Its runs are refused, never moved to this computer.
struct Unavailable(EngineConfig);

impl Engine for Unavailable {
    fn describe(&self) -> Description {
        describe_config(&self.0)
    }
    fn health(&self) -> Result<()> {
        bail!("{COMING_SOON}")
    }
    fn shell_argv(&self, _place: &Place, _command: &str) -> Result<Vec<OsString>> {
        bail!("{} No command started.", COMING_SOON)
    }
    fn file_root(&self) -> Result<FileRoot> {
        bail!("{} Nothing was read or changed.", COMING_SOON)
    }
    fn unsandboxed_helpers_allowed(&self) -> bool {
        false
    }
}

fn shell(command: &str) -> Vec<OsString> {
    vec!["/bin/sh".into(), "-c".into(), command.into()]
}

/// The engine for commands that run directly on this computer.
pub(crate) fn host() -> Arc<dyn Engine> {
    Arc::new(Host)
}

/// The engine for an explicit bot setting. A bot's private home is only for that bot.
pub(crate) fn for_engine(
    config: &EngineConfig,
    bot_id: Option<&str>,
    data_dir: &Path,
) -> Result<Arc<dyn Engine>> {
    let engine: Arc<dyn Engine> = match config {
        EngineConfig::Host => host(),
        EngineConfig::Sandbox { network } => {
            let bot = bot_id.context("Sandbox commands need a bot with its own home folder.")?;
            Arc::new(Sandbox {
                network: *network,
                home: SandboxHome::Private(private_home(data_dir, bot)?),
            })
        }
        other => Arc::new(Unavailable(other.clone())),
    };
    Ok(engine)
}

/// Select the engine from admitted settings, never from command arguments.
/// A bot run with no recorded engine is refused.
fn select(
    engine: Option<&EngineConfig>,
    bot_id: Option<&str>,
    access: Option<AccessScope>,
    internet: bool,
    data_dir: &Path,
) -> Result<Arc<dyn Engine>> {
    let lane = command_platform::select(Platform::CURRENT, access, bot_id.is_some())?;
    match (engine, bot_id, lane) {
        (None | Some(EngineConfig::Host), None, CommandLane::Bubblewrap) => Ok(Arc::new(Sandbox {
            network: internet,
            home: SandboxHome::Chat {
                data_dir: data_dir.to_owned(),
                writable: access == Some(AccessScope::WorkspaceWrite),
            },
        })),
        #[cfg(target_os = "macos")]
        (None, None, CommandLane::Seatbelt)
        | (Some(EngineConfig::Host), _, CommandLane::Seatbelt) => {
            Ok(Arc::new(seatbelt::Seatbelt {
                data_dir: data_dir.to_owned(),
                writable: access == Some(AccessScope::WorkspaceWrite),
                network: internet,
                temp: std::sync::OnceLock::new(),
            }))
        }
        #[cfg(target_os = "macos")]
        (Some(_), _, CommandLane::Seatbelt) => {
            bail!("Choose this computer to run restricted commands on a Mac.")
        }
        (Some(config), bot, _) => for_engine(config, bot, data_dir),
        (None, None, CommandLane::Host) => Ok(host()),
        #[cfg(not(target_os = "macos"))]
        (None, None, CommandLane::Seatbelt) => unreachable!("Seatbelt is only selected on macOS"),
        (None, Some(_), _) => {
            bail!("This bot's engine was not recorded for this run. Start the run again.")
        }
    }
}

/// The engine for a run's admitted snapshot.
pub(crate) fn for_request(
    request: &AdmittedRunRequest,
    data_dir: &Path,
) -> Result<Arc<dyn Engine>> {
    select(
        request.engine(),
        request.bot_id(),
        request.access_scope(),
        request.internet,
        data_dir,
    )
}

/// Admission refuses a run whose engine is not ready, before anything starts.
pub(crate) fn check(config: &EngineConfig, bot_id: Option<&str>, data_dir: &Path) -> Result<()> {
    for_engine(config, bot_id, data_dir)?.health()
}

/// The bot's private home folder. Each bot has its own, under the data directory.
pub(crate) fn private_home(data_dir: &Path, bot_id: &str) -> Result<PathBuf> {
    ensure!(
        !bot_id.is_empty()
            && bot_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_'),
        "The bot's identity cannot name a home folder."
    );
    Ok(data_dir.join("bots").join(bot_id).join("home"))
}

/// Creates a bot's private home folder readable only by its owner.
pub(crate) fn ensure_private_home(home: &Path) -> Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(home)
        .context("The bot's home folder could not be created.")
}

/// The bubblewrap binary: the first match on PATH, then the fixed system folders.
/// Only absolute PATH folders count, so a relative entry never names a program
/// in the working directory.
fn bubblewrap() -> Option<PathBuf> {
    let mut directories: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| {
            std::env::split_paths(&path)
                .filter(|directory| directory.is_absolute())
                .collect()
        })
        .unwrap_or_default();
    directories.extend(FALLBACK_BINARY_DIRECTORIES.iter().map(PathBuf::from));
    locate("bwrap", &directories)
}

fn locate(name: &str, directories: &[PathBuf]) -> Option<PathBuf> {
    directories
        .iter()
        .filter(|directory| !directory.as_os_str().is_empty())
        .map(|directory| directory.join(name))
        .find(|candidate| candidate.is_file())
}

#[cfg(all(test, target_os = "macos"))]
#[tokio::test]
async fn macos_launcher_enforces_seatbelt_on_the_project_shell() {
    use crate::{execution::command, resources::RuntimeLifecycle};
    use kanto_contracts::tools::project::RunCommand;
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("project");
    std::fs::create_dir(&root).unwrap();
    let protected = fixture.path().join("protected");
    std::fs::create_dir(&protected).unwrap();
    std::fs::write(protected.join("private"), "local fixture").unwrap();
    let lifecycle = RuntimeLifecycle::new_shared();
    for (scope, expected) in [
        (AccessScope::WorkspaceWrite, true),
        (AccessScope::ReadOnly, false),
    ] {
        let engine = select(None, None, Some(scope), false, &protected).unwrap();
        let request = RunCommand {
            command: r#"test -n "$TMPDIR" && printf local > "$TMPDIR/test" && ! /bin/cat ../protected/private && { printf checked; printf project > new-file; }"#.into(),
            cwd: ".".into(), timeout_seconds: Some(5), background: false, notify: None,
        };
        let result = command::run_authorized(
            &lifecycle,
            std::fs::File::open(&root).unwrap(),
            &request,
            Arc::new(|| Box::pin(async { Ok(()) })),
            engine,
            std::future::pending(),
        )
        .await
        .unwrap();
        assert_eq!(result.stdout, "checked");
        assert_eq!(result.ok(), expected);
        assert_eq!(root.join("new-file").exists(), expected);
        if expected {
            std::fs::remove_file(root.join("new-file")).unwrap();
        }
    }
}

#[cfg(test)]
mod tests;

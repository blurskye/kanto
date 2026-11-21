//! Linux attach/start and protected native HTTP. No backend/store dependency.
//! The Unix socket is a second ingress to the SAME router, not a local-admin bypass.
use kanto_platform::installation as files;
#[cfg(all(test, feature = "local-client"))]
mod tests;
use anyhow::{ensure, Context, Result};
pub(crate) use files::Directory;
use kanto_contracts::daemon::{DaemonPrincipal, DaemonReady, API_VERSION, DEFAULT_PORT};
use serde::{Deserialize, Serialize};
use std::{
    fs::TryLockError,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

pub use kanto_platform::paths::default_data_dir;

/// Installed companion lookup, never PATH/CWD or a development build scan.
pub fn daemon_executable() -> Result<std::path::PathBuf> {
    let path = if let Some(path) = std::env::var_os("KANTO_DAEMON_EXE") {
        std::path::PathBuf::from(path)
    } else {
        std::env::current_exe()?
            .parent()
            .context("Executable has no installation directory.")?
            .join("kanto-daemon")
    };
    ensure!(
        path.is_absolute() && path.is_file(),
        "Install kanto-daemon beside this frontend, or set KANTO_DAEMON_EXE to an absolute production executable path."
    );
    Ok(path)
}

/// A daemon that could not start. Displayed, it is the reason on one line, then
/// the full path of the log to read.
#[derive(Debug)]
pub struct DaemonStartFailure {
    reason: String,
    log: PathBuf,
}

impl DaemonStartFailure {
    fn new(reason: String, log: PathBuf) -> Self {
        Self { reason, log }
    }
}

impl std::fmt::Display for DaemonStartFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Kanto daemon failed to start: {}\n{}",
            self.reason,
            self.log.display()
        )
    }
}

impl std::error::Error for DaemonStartFailure {}

/// The last line written to the log since `offset` that has a letter or a digit,
/// so the block-character banner never counts as a reason.
fn last_useful_line(log: &Path, offset: u64) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    const TAIL: u64 = 64 * 1024;
    let mut file = std::fs::File::open(log).ok()?;
    let length = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(offset.max(length.saturating_sub(TAIL))))
        .ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    String::from_utf8_lossy(&bytes)
        .lines()
        .map(str::trim)
        .rev()
        .find(|line| line.bytes().any(|byte| byte.is_ascii_alphanumeric()))
        .map(|line| line.chars().take(300).collect())
}

pub async fn ensure_default_running() -> Result<LocalDaemon> {
    let installation = LocalInstallation::default_installation()?;
    if let Ok(daemon) = installation.connect().await {
        return Ok(daemon);
    }
    let executable = daemon_executable()
        .map_err(|error| DaemonStartFailure::new(format!("{error:#}"), installation.log_path()))?;
    installation.ensure_running(&executable).await
}
#[derive(Clone)]
pub struct LocalInstallation {
    directory: Arc<Directory>,
    port: u16,
}
#[derive(Clone)]
pub struct LocalDaemon {
    pub ready: DaemonReady,
    directory: Arc<Directory>,
    client: reqwest::Client,
}
// Deliberately no Debug: even native diagnostic formatting cannot expose tokens.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedSession {
    installation_id: String,
    user_id: String,
    token: String,
}
impl LocalInstallation {
    pub fn open(path: &Path, port: u16) -> Result<Self> {
        ensure!(
            port != 0,
            "Managed daemon port must be explicit and nonzero."
        );
        let directory = Arc::new(Directory::open(path)?);
        ensure!(
            directory.socket_path().as_os_str().len() < 108,
            "Installation path is too long for its Unix socket."
        );
        Ok(Self { directory, port })
    }
    pub fn default_installation() -> Result<Self> {
        let port = match std::env::var("KANTO_DAEMON_PORT") {
            Ok(value) => value
                .parse::<u16>()
                .context("KANTO_DAEMON_PORT must be a nonzero port number.")?,
            Err(std::env::VarError::NotPresent) => DEFAULT_PORT,
            Err(error) => return Err(error.into()),
        };
        ensure!(port != 0, "KANTO_DAEMON_PORT must be nonzero.");
        Self::open(&default_data_dir()?, port)
    }
    pub fn origin(&self) -> String {
        format!("http://localhost:{}", self.port)
    }
    async fn attach(&self) -> Result<LocalDaemon> {
        self.directory.check_socket()?;
        let client = reqwest::Client::builder()
            .unix_socket(self.directory.socket_path())
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            // No read timeout: a quiet run must not look offline (see `Deadline`).
            .connect_timeout(Duration::from_secs(1))
            .build()?;
        let ready: DaemonReady = local_json(
            &client,
            &self.origin(),
            "/api/daemon/ready",
            serde_json::json!({}),
            None,
        )
        .await?;
        let id = self
            .directory
            .read("installation-id")?
            .context("Installation identity is missing.")?;
        ensure!(
            ready.api_version == API_VERSION
                && ready.origin == self.origin()
                && ready.installation_id.as_bytes() == id,
            "Daemon identity, port or API version does not match this installation."
        );
        let mut daemon = LocalDaemon {
            ready,
            directory: self.directory.clone(),
            client,
        };
        if daemon.ready.setup_required {
            // First run on this computer: its owner is this OS user, created here
            // without a password, so no frontend shows a setup or sign-in screen.
            daemon.local_sign_in().await?;
            daemon.ready.setup_required = false;
        }
        Ok(daemon)
    }
    pub async fn connect(&self) -> Result<LocalDaemon> {
        self.attach().await
    }
    /// Starts this computer's daemon if it is not running. A failed start is a
    /// `DaemonStartFailure`: one reason line, then the log to read.
    pub async fn ensure_running(&self, executable: &Path) -> Result<LocalDaemon> {
        self.start_daemon(executable).await.map_err(|error| {
            match error.downcast::<DaemonStartFailure>() {
                Ok(failure) => failure.into(),
                Err(error) => DaemonStartFailure::new(format!("{error:#}"), self.log_path()).into(),
            }
        })
    }
    fn log_path(&self) -> PathBuf {
        self.directory.path.join("daemon.log")
    }
    /// The failure names the last useful line this start wrote to the log, or
    /// the fallback reason when the child wrote nothing useful.
    fn startup_failure(&self, offset: u64, fallback: String) -> anyhow::Error {
        let log = self.log_path();
        let reason = last_useful_line(&log, offset).unwrap_or(fallback);
        DaemonStartFailure::new(reason, log).into()
    }
    async fn start_daemon(&self, executable: &Path) -> Result<LocalDaemon> {
        ensure!(
            executable.is_absolute() && executable.is_file(),
            "An absolute installed daemon executable is required."
        );
        let deadline = Instant::now() + Duration::from_secs(30);
        let starter = self.directory.file("startup.lock", true)?;
        loop {
            match starter.try_lock() {
                Ok(()) => break,
                Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(50)).await
                }
                Err(e) => return Err(anyhow::anyhow!("Could not acquire the startup lock: {e}")),
            }
        }
        let authority = self.directory.file("daemon.lock", true)?;
        match authority.try_lock() {
            Err(TryLockError::WouldBlock) => {
                // Do not spawn a competing worker just because readiness is slow.
                loop {
                    if let Ok(Ok(daemon)) = tokio::time::timeout_at(
                        tokio::time::Instant::from_std(deadline),
                        self.attach(),
                    )
                    .await
                    {
                        return Ok(daemon);
                    }
                    ensure!(
                        Instant::now() < deadline,
                        "The locked daemon did not become compatible/ready; inspect daemon.log."
                    );
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
            Err(e) => return Err(e.into()),
            Ok(()) => authority.unlock()?,
        }
        // Never send a credential or readiness request to a foreign TCP listener.
        // Reserve/check before spawn; the child performs the authoritative bind.
        let reservation = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, self.port))
            .context(
            "Port is occupied. No process was stopped and no alternate port was selected.",
        )?;
        drop(reservation);
        let log = self.directory.log()?;
        let offset = log.metadata()?.len();
        let mut command = Command::new(executable);
        command
            .arg("--managed-daemon")
            .env("KANTO_DATA_DIR", &self.directory.path)
            .env("KANTO_DAEMON_PORT", self.port.to_string())
            .current_dir(&self.directory.path)
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log);
        // Session independence without an unsafe pre_exec callback or shell daemonization.
        use std::os::unix::process::CommandExt;
        command.process_group(0);
        let mut child = command
            .spawn()
            .context("Could not spawn the installed daemon.")?;
        loop {
            if let Some(status) = child.try_wait()? {
                return Err(self
                    .startup_failure(offset, format!("Daemon exited during startup ({status}).")));
            }
            if let Ok(Ok(daemon)) =
                tokio::time::timeout_at(tokio::time::Instant::from_std(deadline), self.attach())
                    .await
            {
                // Reap this child eventually; dropping a caller never kills the daemon.
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                return Ok(daemon);
            }
            if Instant::now() >= deadline {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                return Err(self.startup_failure(
                    offset,
                    "Daemon readiness timed out; no work was submitted.".into(),
                ));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}
async fn local_json<T: serde::de::DeserializeOwned>(
    client: &reqwest::Client,
    origin: &str,
    path: &'static str,
    body: serde_json::Value,
    token: Option<&str>,
) -> Result<T> {
    let mut request = client
        .post(format!("{origin}{path}"))
        .timeout(Duration::from_secs(3))
        .header("origin", origin)
        .json(&body);
    if let Some(token) = token {
        let mut value = reqwest::header::HeaderValue::from_str(&format!("Bearer {token}"))?;
        value.set_sensitive(true);
        request = request.header("authorization", value);
    }
    let mut response = request
        .send()
        .await
        .context("Protected daemon request failed.")?;
    ensure!(
        response.status().is_success(),
        "Daemon rejected the request (HTTP {}).",
        response.status().as_u16()
    );
    ensure!(
        response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.split(';').next() == Some("application/json")),
        "Daemon response type is invalid."
    );
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            bytes.len() + chunk.len() <= files::MAX_FILE,
            "Daemon response exceeds its bound."
        );
        bytes.extend(chunk);
    }
    Ok(serde_json::from_slice(&bytes)?)
}
/// The daemon definitively refused an identity request; correcting it is safe.
#[derive(Debug)]
pub struct AuthenticationRejected(pub u16);
impl std::fmt::Display for AuthenticationRejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Sign-in rejected (HTTP {}). Check your credentials or setup code.",
            self.0
        )
    }
}
impl std::error::Error for AuthenticationRejected {}

fn require_identity_success(status: reqwest::StatusCode) -> Result<()> {
    if status.is_client_error() && status != reqwest::StatusCode::REQUEST_TIMEOUT {
        return Err(AuthenticationRejected(status.as_u16()).into());
    }
    ensure!(
        status.is_success(),
        "Couldn't confirm sign-in (HTTP {}).",
        status.as_u16()
    );
    Ok(())
}

impl LocalDaemon {
    /// The runtime this daemon is. Language scopes name it, so each editor can say which runtime
    /// its documents belong to.
    pub fn runtime_id(&self) -> &str {
        &self.ready.installation_id
    }
    /// This computer's owner session: the saved one while the daemon still accepts
    /// it, otherwise a new one minted over the private socket. No password is needed.
    pub async fn connection(&self) -> Result<(DaemonPrincipal, crate::http::HttpConnection)> {
        match self.saved_connection().await? {
            Some(connection) => Ok(connection),
            None => self.local_sign_in().await,
        }
    }
    /// Expired, revoked or replaced sessions return `None`, so the caller signs in again.
    pub async fn saved_connection(
        &self,
    ) -> Result<Option<(DaemonPrincipal, crate::http::HttpConnection)>> {
        let Some(saved) = self.saved_session()? else {
            return Ok(None);
        };
        let status: kanto_contracts::identity::AuthStatus = local_json(
            &self.client,
            &self.ready.origin,
            "/api/auth/status",
            serde_json::json!({}),
            Some(&saved.token),
        )
        .await?;
        let Some(binding) = status.binding else {
            return Ok(None);
        };
        ensure!(
            binding.runtime_id == self.ready.installation_id,
            "Daemon identity, port or API version does not match this installation."
        );
        if !binding.is_valid() || binding.principal_id != saved.user_id {
            return Ok(None);
        }
        let principal = DaemonPrincipal {
            user_id: binding.principal_id.clone(),
        };
        let connection = crate::http::HttpConnection::with_local_client(
            &self.ready.origin,
            &saved.token,
            self.client.clone(),
            binding,
        )?;
        Ok(Some((principal, connection)))
    }
    fn saved_session(&self) -> Result<Option<SavedSession>> {
        let Some(bytes) = self.directory.read("native-session.json")? else {
            return Ok(None);
        };
        let saved: SavedSession = serde_json::from_slice(&bytes)?;
        ensure!(
            saved.installation_id == self.ready.installation_id,
            "Saved session belongs to another installation."
        );
        Ok(Some(saved))
    }
    /// Mints this computer's owner session over the private socket and saves it.
    async fn local_sign_in(&self) -> Result<(DaemonPrincipal, crate::http::HttpConnection)> {
        let response = self
            .client
            .post(format!("{}/api/daemon/local-session", self.ready.origin))
            .timeout(Duration::from_secs(15))
            .header("origin", &self.ready.origin)
            .json(&serde_json::json!({}))
            .send()
            .await
            .context("Local sign-in request failed.")?;
        ensure!(
            response.status().is_success(),
            "Local sign-in failed (HTTP {}). Inspect daemon.log.",
            response.status().as_u16()
        );
        self.save_session(response).await
    }
    /// A one-time browser sign-in link for this computer's owner, minted over the
    /// private socket. The browser exchanges it once for an ordinary session cookie.
    pub async fn web_link(&self) -> Result<String> {
        let (_principal, _connection) = self.connection().await?;
        let saved = self.saved_session()?.context("Sign-in state is missing.")?;
        let link: kanto_contracts::daemon::WebSignIn = local_json(
            &self.client,
            &self.ready.origin,
            "/api/daemon/web-link",
            serde_json::json!({}),
            Some(&saved.token),
        )
        .await?;
        Ok(link.url)
    }
    pub async fn login(&self, username: &str, password: &str) -> Result<DaemonPrincipal> {
        self.authenticate(username, password)
            .await
            .map(|(principal, _)| principal)
    }
    pub async fn authenticate(
        &self,
        username: &str,
        password: &str,
    ) -> Result<(DaemonPrincipal, crate::http::HttpConnection)> {
        // Same login service and password/rate-limit policy as the browser. No
        // local automatic admin grant and no credential sent over loopback TCP.
        let response = self
            .client
            .post(format!("{}/api/auth/login", self.ready.origin))
            .header("x-kanto-runtime", &self.ready.installation_id)
            .timeout(Duration::from_secs(15))
            .header("origin", &self.ready.origin)
            .json(&serde_json::json!({"username":username,"password":password}))
            .send()
            .await?;
        require_identity_success(response.status())?;
        self.save_session(response).await
    }
    /// Owner creation invokes the ordinary single-use proof service. The returned
    /// cookie becomes a protected native session, never graphical view state.
    pub async fn initialize(
        &self,
        request: kanto_contracts::identity::InitializeRuntimeRequest,
    ) -> Result<(DaemonPrincipal, crate::http::HttpConnection)> {
        let response = self
            .client
            .post(format!("{}/api/provider/setup/complete", self.ready.origin))
            .header("x-kanto-runtime", &self.ready.installation_id)
            .timeout(Duration::from_secs(15))
            .header("origin", &self.ready.origin)
            .json(&serde_json::json!({"request": request}))
            .send()
            .await?;
        require_identity_success(response.status())?;
        self.save_session(response).await
    }
    pub async fn setup_required(&self) -> Result<bool> {
        let status: kanto_contracts::identity::AuthStatus = local_json(
            &self.client,
            &self.ready.origin,
            "/api/auth/status",
            serde_json::json!({}),
            None,
        )
        .await?;
        Ok(status.setup_required)
    }
    async fn save_session(
        &self,
        mut response: reqwest::Response,
    ) -> Result<(DaemonPrincipal, crate::http::HttpConnection)> {
        let token = response
            .headers()
            .get("set-cookie")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(';').next())
            .and_then(|v| v.strip_prefix("kanto_session="))
            .context("Login did not return a session.")?
            .to_owned();
        ensure!(
            token.len() <= 4096
                && !token.is_empty()
                && token
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
            "Login session is invalid."
        );
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            ensure!(
                chunk.len() <= files::MAX_FILE.saturating_sub(bytes.len()),
                "Login response exceeds its bound."
            );
            bytes.extend_from_slice(&chunk);
        }
        let binding: kanto_contracts::identity::SessionBinding = serde_json::from_slice(&bytes)?;
        ensure!(
            binding.is_valid() && binding.runtime_id == self.ready.installation_id,
            "Login authority does not match this installation."
        );
        let principal = DaemonPrincipal {
            user_id: binding.principal_id.clone(),
        };
        self.directory.write(
            "native-session.json",
            &serde_json::to_vec(&SavedSession {
                installation_id: self.ready.installation_id.clone(),
                user_id: principal.user_id.clone(),
                token: token.clone(),
            })?,
        )?;
        let connection = crate::http::HttpConnection::with_local_client(
            &self.ready.origin,
            &token,
            self.client.clone(),
            binding,
        )?;
        Ok((principal, connection))
    }
    pub async fn shutdown(&self) -> Result<()> {
        let (_principal, _connection) = self.connection().await?;
        let saved = self.saved_session()?.context("Sign-in state is missing.")?;
        local_json(
            &self.client,
            &self.ready.origin,
            "/api/daemon/shutdown",
            serde_json::json!({}),
            Some(&saved.token),
        )
        .await
    }
}

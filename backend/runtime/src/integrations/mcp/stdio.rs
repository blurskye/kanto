//! Runtime-owned newline-delimited MCP subprocesses. Requests share a process, not a timeout.
use super::{protocol, DispatchGuard};
use anyhow::Context;
use kanto_contracts::mcp_settings::McpDefinition;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, Command},
    sync::{mpsc, oneshot, watch},
    task::JoinHandle,
};

const TIMEOUT: Duration = Duration::from_secs(30);
const MAX_SESSIONS: usize = 16;
const MAX_RESPONSE: usize = 4 * 1024 * 1024;
const MAX_STDERR: usize = 64 * 1024;
/// The model sees only a prefix of a tool result, so an error carries the newest stderr bytes.
const MAX_STDERR_IN_ERROR: usize = 8 * 1024;
type Reply = oneshot::Sender<Result<Value, String>>;

/// Keep the verified directory open until the child has inherited its cwd.
pub(super) struct WorkingDirectory {
    directory: std::fs::File,
}
impl WorkingDirectory {
    #[cfg(unix)]
    pub(super) fn new(directory: crate::projects::Directory) -> anyhow::Result<Self> {
        Ok(Self {
            directory: directory.protection_root()?,
        })
    }
    fn key(&self) -> anyhow::Result<PathBuf> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let metadata = self.directory.metadata()?;
            Ok(PathBuf::from(format!(
                "{}/{}",
                metadata.dev(),
                metadata.ino()
            )))
        }
        #[cfg(not(unix))]
        anyhow::bail!("Pinned MCP directories are unavailable on this platform.")
    }
    fn path(&self) -> anyhow::Result<PathBuf> {
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            Ok(PathBuf::from(format!(
                "/proc/{}/fd/{}",
                std::process::id(),
                self.directory.as_raw_fd()
            )))
        }
        #[cfg(not(target_os = "linux"))]
        anyhow::bail!("Pinned MCP directories are unavailable on this platform.")
    }
}

pub struct Pool {
    state: Mutex<PoolState>,
    shutdown: watch::Sender<bool>,
}
impl Default for Pool {
    fn default() -> Self {
        Self {
            state: Mutex::new(PoolState::default()),
            shutdown: watch::channel(false).0,
        }
    }
}
#[derive(Default)]
struct PoolState {
    stopped: bool,
    slots: HashMap<(String, String, PathBuf), Arc<SlotCell>>,
}

struct SlotCell {
    slot: tokio::sync::Mutex<Slot>,
    invalidated: watch::Sender<()>,
}
impl Default for SlotCell {
    fn default() -> Self {
        Self {
            slot: Default::default(),
            invalidated: watch::channel(()).0,
        }
    }
}

/// The process for one principal, server and directory. Its lock serializes starts and stops.
#[derive(Default)]
struct Slot {
    running: Option<(McpDefinition, Arc<Session>)>,
}
impl Pool {
    /// Reuses the process for this principal, server and directory, or starts one. Starts for one
    /// slot are serialized, so concurrent first uses share a process. A removal signals
    /// an in-progress initialization before waiting for its process to be reaped.
    pub(super) async fn connect(
        &self,
        principal: &str,
        definition: &McpDefinition,
        cwd: &WorkingDirectory,
        environment: &[(String, String)],
        guard: Arc<dyn DispatchGuard>,
    ) -> anyhow::Result<Arc<Session>> {
        let (cell, mut invalidated) = self.slot(principal, &definition.id, &cwd.key()?)?;
        let mut slot = cell.slot.lock().await;
        // A change committed before the lock is refused by the guard. A later
        // invalidation stops this attempt without waiting for the handshake deadline.
        anyhow::ensure!(!self.stopped(), "MCP runtime has stopped.");
        guard.before_dispatch().await?;
        anyhow::ensure!(
            !invalidated.has_changed()?,
            "Couldn't start the MCP server. Try again."
        );
        if let Some((saved, session)) = &slot.running {
            if saved == definition && session.usable() {
                return Ok(session.clone());
            }
        }
        if let Some((_, old)) = slot.running.take() {
            old.stop().await;
        }
        let session = Arc::new(
            Session::connect(
                definition,
                &cwd.path()?,
                environment,
                guard,
                self.shutdown.subscribe(),
                async move {
                    let _ = invalidated.changed().await;
                },
            )
            .await?,
        );
        slot.running = Some((definition.clone(), session.clone()));
        Ok(session)
    }
    /// Stops this server's running and starting processes in every directory.
    pub(super) async fn remove(&self, principal: &str, id: &str) {
        let cells: Vec<_> = self
            .state
            .lock()
            .unwrap()
            .slots
            .iter()
            .filter(|((owner, server, _), _)| owner.as_str() == principal && server.as_str() == id)
            .map(|(_, cell)| {
                cell.invalidated.send_replace(());
                cell.clone()
            })
            .collect();
        for cell in cells {
            stop_slot(&cell).await;
        }
        self.state
            .lock()
            .unwrap()
            .slots
            .retain(|(owner, server, _), cell| {
                owner != principal || server != id || Arc::strong_count(cell) != 1
            });
    }
    pub async fn shutdown(&self) {
        self.shutdown.send_replace(true);
        let cells: Vec<_> = {
            let mut state = self.state.lock().unwrap();
            state.stopped = true;
            state.slots.drain().map(|(_, cell)| cell).collect()
        };
        for cell in cells {
            stop_slot(&cell).await;
        }
    }
    fn slot(
        &self,
        principal: &str,
        id: &str,
        cwd: &Path,
    ) -> anyhow::Result<(Arc<SlotCell>, watch::Receiver<()>)> {
        let mut state = self.state.lock().unwrap();
        anyhow::ensure!(!state.stopped, "MCP runtime has stopped.");
        let key = (principal.to_owned(), id.to_owned(), cwd.to_owned());
        if !state.slots.contains_key(&key) && state.slots.len() >= MAX_SESSIONS {
            let idle = state.slots.iter().find_map(|(key, cell)| {
                if Arc::strong_count(cell) != 1 {
                    return None;
                }
                let slot = cell.slot.try_lock().ok()?;
                slot.running
                    .as_ref()
                    .is_none_or(|(_, session)| Arc::strong_count(session) == 1)
                    .then(|| key.clone())
            });
            if let Some(key) = idle {
                // Dropping the final session stops its owned process and writer.
                state.slots.remove(&key);
            } else {
                anyhow::bail!("All MCP process slots are busy; try again after a call finishes.");
            }
        }
        let cell = state.slots.entry(key).or_default();
        Ok((cell.clone(), cell.invalidated.subscribe()))
    }
    fn stopped(&self) -> bool {
        self.state.lock().unwrap().stopped
    }
}
async fn stop_slot(cell: &SlotCell) {
    let mut slot = cell.slot.lock().await;
    if let Some((_, session)) = slot.running.take() {
        session.stop().await;
    }
}

struct Request {
    method: &'static str,
    params: Value,
    reply: Reply,
    notification: bool,
    guard: Arc<dyn DispatchGuard>,
    deadline: tokio::time::Instant,
}
pub(super) struct Session {
    requests: mpsc::Sender<Request>,
    stop: watch::Sender<bool>,
    task: Mutex<Option<JoinHandle<()>>>,
    failure: Arc<Mutex<Option<String>>>,
}
impl Session {
    async fn connect(
        definition: &McpDefinition,
        cwd: &Path,
        environment: &[(String, String)],
        guard: Arc<dyn DispatchGuard>,
        mut shutdown: watch::Receiver<bool>,
        invalidated: impl std::future::Future<Output = ()>,
    ) -> anyhow::Result<Self> {
        let kanto_contracts::mcp_settings::McpTransport::Stdio {
            executable,
            arguments,
            ..
        } = &definition.transport
        else {
            anyhow::bail!("Not a stdio MCP server.");
        };
        let mut command = Command::new(executable);
        // Do not pass daemon/provider credentials from the inherited environment.
        command.env_clear();
        for name in [
            "PATH",
            "HOME",
            "USER",
            "LANG",
            "LC_ALL",
            "TMPDIR",
            "SYSTEMROOT",
        ] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        command
            .args(arguments)
            .envs(environment.iter().map(|(k, v)| (k, v)))
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        command.process_group(0);
        #[cfg(not(unix))]
        anyhow::bail!("Stdio MCP process groups are unavailable on this platform.");
        guard.before_dispatch().await?;
        let child = command.spawn().context("MCP server failed to start")?;
        let (requests, receiver) = mpsc::channel(32);
        let (stop, stopped) = watch::channel(false);
        let failure = Arc::new(Mutex::new(None));
        let process = Process {
            group: child.id(),
            child,
        };
        let task = tokio::spawn(serve(process, receiver, stopped, failure.clone()));
        let session = Self {
            requests,
            stop,
            task: Mutex::new(Some(task)),
            failure,
        };
        let initialization = async {
            let initialized = session
                .request("initialize", protocol::initialize(), false, guard.clone())
                .await?;
            protocol::negotiated_version(&initialized)?;
            session
                .request("notifications/initialized", json!({}), true, guard)
                .await?;
            anyhow::Ok(())
        };
        let result = tokio::select! {
            biased;
            _ = async { if !*shutdown.borrow() { let _ = shutdown.changed().await; } } => Err(anyhow::anyhow!("MCP runtime has stopped.")),
            _ = invalidated => Err(anyhow::anyhow!("Couldn't start the MCP server. Try again.")),
            result = initialization => result,
        };
        if let Err(error) = result {
            session.stop().await;
            return Err(error);
        }
        Ok(session)
    }
    pub(super) async fn list_tools(
        &self,
        guard: Arc<dyn DispatchGuard>,
    ) -> anyhow::Result<Vec<Value>> {
        let mut list = protocol::ToolList::default();
        loop {
            let page = self
                .request("tools/list", list.params(), false, guard.clone())
                .await?;
            if list.push(page)? {
                return Ok(list.tools);
            }
        }
    }
    pub(super) async fn call_tool(
        &self,
        name: &str,
        arguments: &Value,
        guard: Arc<dyn DispatchGuard>,
    ) -> anyhow::Result<Value> {
        self.request(
            "tools/call",
            json!({"name":name,"arguments":arguments}),
            false,
            guard,
        )
        .await
    }
    async fn request(
        &self,
        method: &'static str,
        params: Value,
        notification: bool,
        guard: Arc<dyn DispatchGuard>,
    ) -> anyhow::Result<Value> {
        let deadline = tokio::time::Instant::now() + TIMEOUT;
        tokio::time::timeout_at(deadline, async {
            guard.before_dispatch().await?;
            let (reply, result) = oneshot::channel();
            self.requests
                .send(Request {
                    method,
                    params,
                    reply,
                    notification,
                    guard,
                    deadline,
                })
                .await
                .map_err(|_| self.error())?;
            result
                .await
                .map_err(|_| self.error())?
                .map_err(anyhow::Error::msg)
        })
        .await
        .map_err(|_| anyhow::anyhow!("MCP outcome unknown after timeout; do not replay."))?
    }
    fn error(&self) -> anyhow::Error {
        anyhow::anyhow!(self
            .failure
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| "MCP server stopped.".into()))
    }
    fn usable(&self) -> bool {
        !self.requests.is_closed() && self.failure.lock().unwrap().is_none()
    }
    async fn stop(&self) {
        self.stop.send_replace(true);
        let task = self.task.lock().unwrap().take();
        if let Some(task) = task {
            let _ = task.await;
        }
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.stop.send_replace(true);
        if let Some(task) = self.task.get_mut().unwrap().take() {
            task.abort();
        }
    }
}
struct Process {
    child: Child,
    group: Option<u32>,
}
impl Process {
    fn kill(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self
            .group
            .take()
            .and_then(|id| rustix::process::Pid::from_raw(id as i32))
        {
            let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
        }
        let _ = self.child.start_kill();
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        self.kill();
    }
}
struct Writer(JoinHandle<anyhow::Result<()>>);
impl Drop for Writer {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn serve(
    mut process: Process,
    mut requests: mpsc::Receiver<Request>,
    mut stop: watch::Receiver<bool>,
    failure: Arc<Mutex<Option<String>>>,
) {
    let input = Arc::new(tokio::sync::Mutex::new(process.child.stdin.take().unwrap()));
    let writer_input = input.clone();
    let mut output = process.child.stdout.take().unwrap();
    let mut stderr = process.child.stderr.take().unwrap();
    let pending = Arc::new(Mutex::new(HashMap::<u64, Reply>::new()));
    let replies = pending.clone();
    // Runs may overlap on one process: writes are serialized and replies are matched by id.
    let mut writer = Writer(tokio::spawn(async move {
        let mut next_id = 1u64;
        while let Some(request) = requests.recv().await {
            if request.reply.is_closed() {
                continue;
            }
            let authorized =
                tokio::time::timeout_at(request.deadline, request.guard.before_dispatch()).await;
            match authorized {
                Ok(Ok(())) if !request.reply.is_closed() => {}
                result => {
                    let message = match result {
                        Ok(Err(error)) => error.to_string(),
                        _ => "MCP request cancelled or expired before dispatch.".into(),
                    };
                    let _ = request.reply.send(Err(message));
                    continue;
                }
            }
            let id = next_id;
            next_id += 1;
            let mut body = json!({"jsonrpc":"2.0","method":request.method,"params":request.params});
            if !request.notification {
                body["id"] = json!(id);
            }
            let mut line = serde_json::to_vec(&body)?;
            line.push(b'\n');
            let notification = if request.notification {
                Some(request.reply)
            } else {
                let mut pending = replies.lock().unwrap();
                pending.retain(|_, reply| !reply.is_closed());
                if pending.len() >= 256 {
                    let _ = request
                        .reply
                        .send(Err("Too many concurrent MCP requests.".into()));
                    continue;
                }
                pending.insert(id, request.reply);
                None
            };
            // A partial timed-out frame cannot be reused; stop the process rather than
            // transmitting later queued calls behind an indefinitely blocked write.
            tokio::time::timeout_at(request.deadline, async {
                writer_input.lock().await.write_all(&line).await
            })
            .await??;
            if let Some(reply) = notification {
                let _ = reply.send(Ok(Value::Null));
            }
        }
        anyhow::bail!("MCP client closed.")
    }));
    let mut bytes = vec![];
    let mut buffer = [0u8; 8192];
    let mut errors = [0u8; 8192];
    let mut tail = VecDeque::new();
    let mut stderr_open = true;
    let mut exited = false;
    let mut drain_deadline = tokio::time::Instant::now();
    let result: anyhow::Result<()> = async {
        loop {
            tokio::select! {
                _ = stop.changed() => anyhow::bail!("MCP server stopped."),
                status = process.child.wait(), if !exited => {
                    status?;
                    exited = true;
                    // stdout can still contain the peer's final complete response.
                    drain_deadline = tokio::time::Instant::now() + Duration::from_millis(100);
                },
                _ = tokio::time::sleep_until(drain_deadline), if exited => anyhow::bail!("MCP server exited."),
                result = &mut writer.0 => { result??; anyhow::bail!("MCP writer stopped."); },
                read = stderr.read(&mut errors), if stderr_open => {
                    let count = read?;
                    stderr_open = count != 0;
                    append_stderr(&mut tail, &errors[..count]);
                }
                read = output.read(&mut buffer) => {
                    let count = read?;
                    anyhow::ensure!(count != 0, "MCP server closed stdout.");
                    bytes.extend_from_slice(&buffer[..count]);
                    while let Some(end) = bytes.iter().position(|b| *b == b'\n') {
                        anyhow::ensure!(end <= MAX_RESPONSE, "MCP response exceeds bound");
                        let value: Value = serde_json::from_slice(&bytes[..end])?;
                        bytes.drain(..=end);
                        anyhow::ensure!(value["jsonrpc"] == "2.0", "Invalid MCP JSON-RPC version");
                        // Server requests and notifications carry a method. Their ids are not ours to settle.
                        if let Some(response) = super::server_response(&value) {
                            let mut line = serde_json::to_vec(&response)?;
                            line.push(b'\n');
                            tokio::time::timeout(Duration::from_secs(2), async {
                                input.lock().await.write_all(&line).await
                            }).await??;
                        } else if value.get("method").is_none() {
                            if let Some(id) = value.get("id").and_then(Value::as_u64) {
                            if let Some(reply) = pending.lock().unwrap().remove(&id) {
                                let result = if value.get("error").is_some() {
                                    Err("MCP request failed; upstream message withheld".into())
                                } else { value.get("result").cloned().ok_or_else(|| "MCP response omitted result".into()) };
                                let _ = reply.send(result);
                            }
                            }
                        }
                    }
                    anyhow::ensure!(bytes.len() <= MAX_RESPONSE, "MCP response exceeds bound");
                }
            }
        }
    }.await;
    process.kill();
    let _ = process.child.wait().await;
    let _ = tokio::time::timeout(Duration::from_millis(100), async {
        loop {
            let count = stderr.read(&mut errors).await?;
            if count == 0 {
                break;
            }
            append_stderr(&mut tail, &errors[..count]);
        }
        Ok::<_, std::io::Error>(())
    })
    .await;
    let captured = tail.make_contiguous();
    let newest = &captured[captured.len().saturating_sub(MAX_STDERR_IN_ERROR)..];
    let message = format!(
        "{}\nMCP stderr (newest {} bytes): {}",
        result.unwrap_err(),
        newest.len(),
        String::from_utf8_lossy(newest)
    );
    *failure.lock().unwrap() = Some(message.clone());
    writer.0.abort();
    if !writer.0.is_finished() {
        let _ = (&mut writer.0).await;
    }
    for (_, reply) in pending.lock().unwrap().drain() {
        let _ = reply.send(Err(message.clone()));
    }
}
#[cfg(test)]
mod tests;

fn append_stderr(tail: &mut VecDeque<u8>, bytes: &[u8]) {
    tail.extend(bytes);
    if tail.len() > MAX_STDERR {
        tail.drain(..tail.len() - MAX_STDERR);
    }
}

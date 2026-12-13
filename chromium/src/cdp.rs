//! The browser owns both its process and its private CDP connection. Cloning
//! the client never keeps Chromium alive.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use anyhow::{anyhow, bail, ensure, Context, Result};
use serde_json::{json, Value};
use tokio::sync::{broadcast, oneshot};
use tokio::time::{sleep, timeout};

#[cfg(unix)]
#[path = "cdp/unix.rs"]
mod platform;
#[cfg(windows)]
#[path = "cdp/windows.rs"]
mod platform;
#[cfg(test)]
pub(crate) mod tests;

const PIPE_SWITCH: &str = "--remote-debugging-pipe";
const CALL_TIMEOUT: Duration = Duration::from_secs(60);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);
const EXIT_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_PENDING: usize = 128;
const MAX_QUEUED_BYTES: usize = 32 * 1024 * 1024;
// Responses can include large base64 screenshots and PDFs.
const MAX_PACKET: usize = 64 * 1024 * 1024;
const EVENT_CAPACITY: usize = 256;

pub struct Browser {
    pub cdp: Cdp,
    process: Option<platform::Process>,
}

impl Browser {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn pid(&self) -> Option<u32> {
        self.process.as_ref().map(platform::Process::id)
    }

    pub async fn launch(executable: &Path, args: &[OsString]) -> Result<Self> {
        validate_args(args)?;
        let executable = executable.to_owned();
        let args = args.to_owned();
        // The returned owner also cleans up if launch is cancelled during spawn.
        tokio::task::spawn_blocking(move || {
            let (input, commands) = io::pipe()?;
            let (events, output) = io::pipe()?;
            let process = platform::spawn(&executable, &args, input, output)
                .with_context(|| format!("launch Chromium at {}", executable.display()))?;
            let cdp = Cdp::connect(events, commands)?;
            Ok(Self {
                cdp,
                process: Some(process),
            })
        })
        .await?
    }

    /// Cancellation-safe: the process remains owned until it has been reaped.
    pub async fn wait(&mut self) -> Result<()> {
        while let Some(process) = &mut self.process {
            if let Some(status) = process.try_wait().context("wait for Chromium")? {
                self.process.take();
                let reason = format!("Chromium exited unexpectedly ({status})");
                self.cdp.close(&reason);
                bail!("{reason}");
            }
            sleep(Duration::from_millis(50)).await;
        }
        Ok(())
    }

    pub async fn shutdown(&mut self) {
        if let Some(process) = &mut self.process {
            let _ = timeout(
                CLOSE_TIMEOUT,
                self.cdp.call(None, "Browser.close", json!({})),
            )
            .await;
            // Browser.close acknowledges before target detach and profile
            // flush. Keep draining both sides until Chromium exits; closing
            // here breaks its final event writes on every normal shutdown.
            let _ = timeout(EXIT_TIMEOUT, async {
                while let Ok(None) = process.try_wait() {
                    sleep(Duration::from_millis(25)).await;
                }
            })
            .await;
            self.cdp.close("Chromium is shutting down");
            // Process drop terminates and reaps a browser that missed its deadline.
            if let Some(process) = self.process.take() {
                let _ = tokio::task::spawn_blocking(move || drop(process)).await;
            }
        }
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.cdp.close("Chromium owner dropped");
    }
}

// Chromium accepts single-dash switches too, and '/' on Windows.
fn validate_args(args: &[OsString]) -> Result<()> {
    for arg in args {
        let text = arg.to_string_lossy();
        let text = text.trim();
        if !(text.starts_with('-') || cfg!(windows) && text.starts_with('/')) {
            continue;
        }
        let name = text
            .trim_start_matches(['-', '/'])
            .split('=')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        ensure!(
            !name.starts_with("remote-debugging-")
                && name != "no-sandbox"
                && !(name.starts_with("disable-") && name.ends_with("-sandbox")),
            "unsupported Chromium switch: {name}"
        );
    }
    Ok(())
}

#[derive(Clone)]
pub struct Cdp {
    shared: Arc<Mutex<State>>,
}

struct State {
    next_id: i32,
    pending: HashMap<i32, oneshot::Sender<Result<Value>>>,
    queued_bytes: usize,
    commands: Option<mpsc::SyncSender<Command>>,
    events: Option<broadcast::Sender<Value>>,
    interception: Option<broadcast::Sender<Value>>,
    pictures: Option<broadcast::Sender<Value>>,
    closed: Option<String>,
}

// A missing experimental command can be distinguished from a refused one.
#[derive(Debug)]
pub struct MethodNotFound;

impl std::fmt::Display for MethodNotFound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("method not found")
    }
}

impl std::error::Error for MethodNotFound {}

struct Command {
    id: i32,
    bytes: Vec<u8>,
}

/// Dropping a call removes its reply slot. The writer skips abandoned queued
/// requests but always finishes an already started frame.
struct Pending<'a> {
    cdp: &'a Cdp,
    id: i32,
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        self.cdp.state().pending.remove(&self.id);
    }
}

impl Cdp {
    fn state(&self) -> MutexGuard<'_, State> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn connect(events: io::PipeReader, commands: io::PipeWriter) -> io::Result<Self> {
        let (tx, rx) = mpsc::sync_channel(MAX_PENDING);
        let client = Self {
            shared: Arc::new(Mutex::new(State {
                next_id: 0,
                pending: HashMap::new(),
                queued_bytes: 0,
                commands: Some(tx),
                events: Some(broadcast::channel(EVENT_CAPACITY).0),
                interception: Some(broadcast::channel(512).0),
                pictures: Some(broadcast::channel(4).0),
                closed: None,
            })),
        };

        // Anonymous pipes are synchronous on Windows. Keep the two blocking
        // directions independent and off Tokio's shared blocking thread pool.
        let writer = client.clone();
        thread::Builder::new()
            .name("cdp-write".into())
            .spawn(move || {
                if let Err(error) = writer.write_commands(commands, rx) {
                    writer.close(&format!("write Chromium pipe: {error}"));
                }
            })?;
        let reader = client.clone();
        if let Err(error) = thread::Builder::new()
            .name("cdp-read".into())
            .spawn(move || {
                if let Err(error) = reader.read_packets(events) {
                    reader.close(&format!("read Chromium pipe: {error:#}"));
                }
            })
        {
            client.close("failed to start CDP reader");
            return Err(error);
        }
        Ok(client)
    }

    fn close(&self, reason: &str) {
        let pending = {
            let mut state = self.state();
            if state.closed.is_some() {
                return;
            }
            state.closed = Some(reason.to_owned());
            state.commands.take();
            state.events.take();
            state.interception.take();
            state.pictures.take();
            std::mem::take(&mut state.pending)
        };
        for reply in pending.into_values() {
            let _ = reply.send(Err(anyhow!("{reason}")));
        }
    }

    pub fn events(&self) -> broadcast::Receiver<Value> {
        match &self.state().events {
            Some(events) => events.subscribe(),
            None => broadcast::channel(1).1,
        }
    }

    // The matcher needs navigation and request events in the same order
    // Chromium wrote them. Page consumers never need paused request bodies.
    pub fn interception(&self) -> broadcast::Receiver<Value> {
        match &self.state().interception {
            Some(events) => events.subscribe(),
            None => broadcast::channel(1).1,
        }
    }

    // Keep base64 frames out of the lifecycle and request interception queues.
    // A full control queue must never consume the compositor's last ACK token.
    pub fn pictures(&self) -> broadcast::Receiver<Value> {
        match &self.state().pictures {
            Some(events) => events.subscribe(),
            None => broadcast::channel(1).1,
        }
    }

    pub async fn call(&self, session: Option<&str>, method: &str, params: Value) -> Result<Value> {
        let (reply, response) = oneshot::channel();
        let id = {
            let mut state = self.state();
            if let Some(reason) = &state.closed {
                bail!("{reason}");
            }
            ensure!(
                state.pending.len() < MAX_PENDING,
                "too many pending CDP calls"
            );
            // Chromium uses signed 32-bit ids. Never recycle a cancelled id.
            state.next_id = state
                .next_id
                .checked_add(1)
                .context("CDP call ids exhausted")?;
            let id = state.next_id;
            state.pending.insert(id, reply);
            id
        };
        let _pending = Pending { cdp: self, id };
        let mut packet = json!({"id": id, "method": method});
        packet["params"] = params;
        if let Some(session) = session {
            packet["sessionId"] = Value::from(session);
        }
        let mut frame = Frame(Vec::new());
        serde_json::to_writer(&mut frame, &packet)?;
        frame.0.push(0);
        drop(packet);
        {
            let mut state = self.state();
            let size = frame.0.len();
            ensure!(
                state.queued_bytes + size <= MAX_QUEUED_BYTES,
                "CDP command queue is full"
            );
            state
                .commands
                .as_ref()
                .context("Chromium pipe closed")?
                .try_send(Command { id, bytes: frame.0 })
                .map_err(|error| anyhow!("queue CDP command: {error}"))?;
            state.queued_bytes += size;
        }
        timeout(CALL_TIMEOUT, response)
            .await
            .with_context(|| format!("CDP {method} timed out"))?
            .context("Chromium pipe closed")?
            .map_err(|error| {
                let message = format!("CDP {method}: {error}");
                error.context(message)
            })
    }

    fn write_commands(
        &self,
        mut output: io::PipeWriter,
        commands: mpsc::Receiver<Command>,
    ) -> io::Result<()> {
        for Command { id, bytes } in commands {
            {
                let mut state = self.state();
                state.queued_bytes -= bytes.len();
                if !state.pending.contains_key(&id) {
                    continue;
                }
            }
            output.write_all(&bytes)?;
        }
        Ok(())
    }

    fn read_packets(&self, input: io::PipeReader) -> Result<()> {
        let mut input = BufReader::with_capacity(64 * 1024, input);
        let mut bytes = Vec::new();
        loop {
            read_frame(&mut input, &mut bytes, MAX_PACKET)?;
            let mut packet: Value = serde_json::from_slice(&bytes).context("invalid CDP JSON")?;
            if let Some(id) = packet.get("id") {
                let id = id
                    .as_i64()
                    .and_then(|id| i32::try_from(id).ok())
                    .context("invalid CDP response id")?;
                let reply = self.state().pending.remove(&id);
                let Some(reply) = reply else {
                    // A cancelled or timed-out call can still receive a reply.
                    continue;
                };
                let result = if let Some(error) = packet.get("error") {
                    if error["code"] == -32601 {
                        Err(anyhow!(MethodNotFound).context(error.to_string()))
                    } else {
                        Err(anyhow!("{error}"))
                    }
                } else {
                    packet
                        .get_mut("result")
                        .map(Value::take)
                        .context("missing CDP result")
                };
                let _ = reply.send(result);
            } else {
                let events = match packet["method"].as_str().context("invalid CDP event")? {
                    "Page.screencastFrame" => self.state().pictures.clone(),
                    "Fetch.requestPaused" => {
                        // Large POST bodies, headers and initiator stacks must
                        // not sit in a replay buffer or fan out to tab waiters.
                        if let Some(params) =
                            packet.get_mut("params").and_then(Value::as_object_mut)
                        {
                            params.retain(|key, _| {
                                matches!(
                                    key.as_str(),
                                    "requestId" | "frameId" | "resourceType" | "request"
                                )
                            });
                            if let Some(request) =
                                params.get_mut("request").and_then(Value::as_object_mut)
                            {
                                request.retain(|key, _| key == "url");
                            }
                        }
                        self.state().interception.clone()
                    }
                    "Runtime.bindingCalled" => self.state().interception.clone(),
                    "Target.attachedToTarget"
                    | "Target.detachedFromTarget"
                    | "Target.targetInfoChanged"
                    | "Page.frameAttached"
                    | "Page.frameDetached"
                    | "Page.frameNavigated"
                    | "Page.navigatedWithinDocument" => {
                        let (interception, events) = {
                            let state = self.state();
                            (state.interception.clone(), state.events.clone())
                        };
                        if let Some(tx) = interception {
                            let _ = tx.send(packet.clone());
                        }
                        events
                    }
                    _ => self.state().events.clone(),
                };
                let Some(events) = events else { return Ok(()) };
                let _ = events.send(packet);
            }
        }
    }
}

// Limit both directions while framing, before an unbounded buffer can grow.
struct Frame(Vec<u8>);

impl Write for Frame {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() >= MAX_QUEUED_BYTES - self.0.len() {
            return Err(io::Error::other("CDP command too large"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn read_frame(input: &mut impl BufRead, bytes: &mut Vec<u8>, limit: usize) -> Result<()> {
    bytes.clear();
    let n = input.take(limit as u64 + 1).read_until(0, bytes)?;
    ensure!(n > 0, "Chromium closed the CDP pipe");
    ensure!(
        bytes.last() == Some(&0) || n <= limit,
        "CDP packet too large"
    );
    ensure!(bytes.pop() == Some(0), "truncated CDP packet");
    Ok(())
}

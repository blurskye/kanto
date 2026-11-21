//! Runtime-owned, bounded, ephemeral Linux host terminals. Disconnect is not
//! cancellation. Every public operation rechecks verified identity and grants.
mod pty;
mod screen;
#[cfg(test)]
mod tests;
use crate::{
    identity::{IdentityService, Principal},
    projects::Projects,
    resources::{OwnedWork, RuntimeLifecycle},
    storage::db::Database,
};
use kanto_contracts::projects::terminal::*;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    io::{Read, Write},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot};

const ACTIVE_SLOTS: usize = 8;
const RETAINED_SESSIONS: usize = 64;
// Long enough for retried starts and late reads of a finished session to resolve.
const FINISHED_RETENTION: Duration = Duration::from_secs(3600);
const OUTPUT_LIMIT: u64 = 64 * 1024 * 1024;
const INPUT_DEADLINE: Duration = Duration::from_secs(3);
const SESSION_DEADLINE: Duration = Duration::from_secs(86400);

pub use crate::projects::effect::LiveAuthority as Authority;

async fn require_authority(authority: &Authority) -> TerminalResult<()> {
    tokio::time::timeout(Duration::from_secs(2), authority())
        .await
        .map_err(|_| TerminalError::Unauthorized)?
        .map_err(|_| TerminalError::Unauthorized)
}

#[derive(Default)]
pub struct TerminalPool {
    entries: Mutex<HashMap<String, Entry>>,
}
struct Entry {
    principal: String,
    request: StartTerminal,
    state: Arc<Mutex<State>>,
    input: mpsc::Sender<Envelope>,
}
struct Envelope {
    authority: Authority,
    command: TerminalCommand,
    reply: oneshot::Sender<TerminalResult<TerminalSnapshot>>,
}
struct State {
    scope: TerminalScope,
    session: String,
    revision: u64,
    next_sequence: u64,
    parser: screen::Parser,
    status: TerminalStatus,
    // Set once the process tree is confirmed gone; starts the retention clock.
    finished_at: Option<Instant>,
    receipts: VecDeque<(u64, [u8; 32])>,
}
impl State {
    fn new(request: &StartTerminal, session: String) -> Self {
        Self {
            scope: request.scope.clone(),
            session,
            revision: 1,
            next_sequence: 1,
            parser: screen::parser(request.size),
            receipts: VecDeque::new(),
            finished_at: None,
            status: TerminalStatus {
                phase: TerminalPhase::Starting,
                exit_code: None,
                signal: None,
                cleanup_confirmed: false,
                output_bytes: 0,
                detail: None,
            },
        }
    }
    /// The process tree is confirmed gone. Only this starts the finished-session retention.
    fn confirm_cleanup(&mut self) {
        self.status.cleanup_confirmed = true;
        self.finished_at = Some(Instant::now());
    }
    fn snapshot(&mut self, after: Option<u64>, scrollback: usize) -> TerminalSnapshot {
        TerminalSnapshot {
            scope: self.scope.clone(),
            session_id: self.session.clone(),
            revision: self.revision,
            next_sequence: self.next_sequence,
            status: self.status.clone(),
            screen: if after == Some(self.revision) {
                None
            } else {
                Some(screen::project(&mut self.parser, scrollback))
            },
        }
    }
    fn phase(&mut self, phase: TerminalPhase, detail: Option<&str>) {
        self.status.phase = phase;
        self.status.detail = detail.map(str::to_owned);
        self.revision += 1;
    }
    fn admit(&mut self, command: &TerminalCommand) -> TerminalResult<bool> {
        let digest: [u8; 32] = Sha256::digest(
            serde_json::to_vec(&command.action).map_err(|_| TerminalError::InvalidRequest)?,
        )
        .into();
        if command.sequence < self.next_sequence {
            return if self
                .receipts
                .iter()
                .any(|(n, value)| *n == command.sequence && *value == digest)
            {
                Ok(false)
            } else {
                Err(TerminalError::SequenceConflict)
            };
        }
        if command.sequence != self.next_sequence || command.sequence == u64::MAX {
            return Err(TerminalError::SequenceConflict);
        }
        if self.status.phase != TerminalPhase::Running
            && !matches!(command.action, TerminalAction::Close)
        {
            return Err(TerminalError::NotRunning);
        }
        self.receipts.push_back((command.sequence, digest));
        if self.receipts.len() > 64 {
            self.receipts.pop_front();
        }
        // Consume BEFORE any physical write. A partial/error write is never
        // replayed as fresh input merely because its acknowledgement was lost.
        self.next_sequence += 1;
        self.revision += 1;
        Ok(true)
    }
}
fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
fn validate_scope(scope: &TerminalScope, runtime: &str) -> TerminalResult<()> {
    if scope.runtime_id != runtime {
        return Err(TerminalError::StaleScope);
    }
    if !valid_id(runtime) || !valid_id(&scope.project_directory_id) || scope.chat_id <= 0 {
        return Err(TerminalError::InvalidRequest);
    }
    Ok(())
}
async fn authorize(
    database: &Database,
    principal: &Principal,
    scope: &TerminalScope,
    runtime: &str,
) -> TerminalResult<()> {
    tokio::time::timeout(Duration::from_secs(2), async {
        validate_scope(scope, runtime)?;
        if !principal.is_admin()
            || IdentityService::new(database.clone())
                .user_role(principal.user_id())
                .await
                .map_err(|_| TerminalError::Unauthorized)?
                .as_deref()
                != Some("admin")
        {
            return Err(TerminalError::Unauthorized);
        }
        let projects = Projects::new(database.clone());
        projects
            .authorize(principal, &scope.project_directory_id)
            .await
            .map_err(|_| TerminalError::Unauthorized)?;
        // Validate the granted inode/path again, never silently follow a replacement.
        projects
            .open_frozen(principal.user_id(), &scope.project_directory_id)
            .await
            .map_err(|_| TerminalError::Unauthorized)?;
        let selection =
            crate::projects::selection::for_chat(database, principal.user_id(), scope.chat_id)
                .await
                .map_err(|_| TerminalError::Unauthorized)?;
        if selection.directory.as_ref().map(|v| v.id.as_str())
            != Some(scope.project_directory_id.as_str())
        {
            return Err(TerminalError::StaleScope);
        }
        Ok(())
    })
    .await
    .unwrap_or(Err(TerminalError::Unauthorized))
}
fn existing_start(
    entries: &HashMap<String, Entry>,
    principal: &Principal,
    request: &StartTerminal,
) -> TerminalResult<Option<TerminalSnapshot>> {
    let Some(entry) = entries.values().find(|entry| {
        entry.principal == principal.user_id() && entry.request.operation_id == request.operation_id
    }) else {
        return Ok(None);
    };
    if entry.request != *request {
        return Err(TerminalError::SequenceConflict);
    }
    entry
        .state
        .lock()
        .map_err(|_| TerminalError::Unavailable)
        .map(|mut state| Some(state.snapshot(None, 0)))
}
impl TerminalPool {
    /// Composition must inspect this as well as the lifecycle join report.
    /// A poisoned/panicked session never becomes fabricated clean shutdown.
    pub fn unsettled_count(&self) -> usize {
        self.entries
            .lock()
            .map(|entries| entries.values().filter(|e| !e.finished()).count())
            .unwrap_or(ACTIVE_SLOTS)
    }
    pub async fn start(
        &self,
        database: Database,
        principal: Principal,
        authority: Authority,
        runtime: &str,
        lifecycle: Arc<RuntimeLifecycle>,
        request: StartTerminal,
    ) -> TerminalResult<TerminalSnapshot> {
        require_authority(&authority).await?;
        authorize(&database, &principal, &request.scope, runtime).await?;
        if request.acknowledgement != Some(HostAccessAcknowledgement::FullHostAccess) {
            return Err(TerminalError::AcknowledgementRequired);
        }
        if !request.size.valid() || !valid_id(&request.operation_id) {
            return Err(TerminalError::InvalidRequest);
        }
        {
            let entries = self
                .entries
                .lock()
                .map_err(|_| TerminalError::Unavailable)?;
            if let Some(snapshot) = existing_start(&entries, &principal, &request)? {
                return Ok(snapshot);
            }
        }
        // A full-host shell is not a coordinated file mutation. Pin its cwd
        // without blocking independent foreground commands.
        let directory = Projects::new(database.clone())
            .open_frozen(principal.user_id(), &request.scope.project_directory_id)
            .await
            .map_err(|_| TerminalError::Unauthorized)?;
        let lease = directory
            .listing_directory(".")
            .map_err(|_| TerminalError::Unavailable)?;
        // Capture the accepted shell before spawning the same supervised owner.
        // A later Settings edit never retargets an already-accepted session.
        let shell = crate::configuration::service::current(&database)
            .await
            .map_err(|_| TerminalError::Unavailable)?
            .preferences
            .editor
            .shell;
        if shell.as_ref().is_some_and(|s| !s.valid()) {
            return Err(TerminalError::InvalidRequest);
        }
        let mut entries = self
            .entries
            .lock()
            .map_err(|_| TerminalError::Unavailable)?;
        if let Some(snapshot) = existing_start(&entries, &principal, &request)? {
            return Ok(snapshot);
        }
        forget_finished(&mut entries);
        if entries.values().filter(|e| !e.finished()).count() >= ACTIVE_SLOTS {
            return Err(TerminalError::Busy);
        }
        let session = format!("terminal-{:032x}", rand::random::<u128>());
        let state = Arc::new(Mutex::new(State::new(&request, session.clone())));
        let (input, receiver) = mpsc::channel(32);
        let task_state = state.clone();
        let scope = request.scope.clone();
        let runtime = runtime.to_owned();
        let owner = lifecycle.clone();
        let principal_id = principal.user_id().to_owned();
        let dimensions = request.size;
        let handle = lifecycle
            .spawn(OwnedWork::Effect, None, async move {
                run(
                    database, principal, authority, runtime, owner, scope, lease, dimensions,
                    shell, task_state, receiver,
                )
                .await;
            })
            .ok_or(TerminalError::Unavailable)?;
        // Dropping a JoinHandle detaches, not aborts. RuntimeLifecycle owns stop
        // and join; requests/view lifetimes never own the accepted PTY.
        drop(handle);
        let result = state
            .lock()
            .map_err(|_| TerminalError::Unavailable)?
            .snapshot(None, 0);
        entries.insert(
            session,
            Entry {
                principal: principal_id,
                request,
                state,
                input,
            },
        );
        Ok(result)
    }
    pub async fn read(
        &self,
        database: &Database,
        principal: &Principal,
        runtime: &str,
        request: ReadTerminal,
    ) -> TerminalResult<TerminalSnapshot> {
        authorize(database, principal, &request.scope, runtime).await?;
        if request.scrollback > SCROLLBACK_ROWS || !valid_id(&request.session_id) {
            return Err(TerminalError::InvalidRequest);
        }
        let entries = self
            .entries
            .lock()
            .map_err(|_| TerminalError::Unavailable)?;
        let entry = entries
            .get(&request.session_id)
            .ok_or(TerminalError::NotFound)?;
        entry.check(principal, &request.scope)?;
        let result = entry
            .state
            .lock()
            .map_err(|_| TerminalError::Unavailable)
            .map(|mut state| state.snapshot(request.after_revision, request.scrollback));
        result
    }
    pub async fn command(
        &self,
        database: &Database,
        principal: &Principal,
        runtime: &str,
        command: TerminalCommand,
        authority: Authority,
    ) -> TerminalResult<TerminalSnapshot> {
        require_authority(&authority).await?;
        authorize(database, principal, &command.scope, runtime).await?;
        validate_command(&command)?;
        let (reply, received) = oneshot::channel();
        {
            let entries = self
                .entries
                .lock()
                .map_err(|_| TerminalError::Unavailable)?;
            let entry = entries
                .get(&command.session_id)
                .ok_or(TerminalError::NotFound)?;
            entry.check(principal, &command.scope)?;
            if entry.input.is_closed() {
                let mut state = entry.state.lock().map_err(|_| TerminalError::Unavailable)?;
                // Closed sessions allow reconciliation only, not new input.
                if command.sequence < state.next_sequence {
                    let mut_digest: [u8; 32] = Sha256::digest(
                        serde_json::to_vec(&command.action)
                            .map_err(|_| TerminalError::InvalidRequest)?,
                    )
                    .into();
                    if state
                        .receipts
                        .iter()
                        .any(|(n, d)| *n == command.sequence && *d == mut_digest)
                    {
                        return Ok(state.snapshot(None, 0));
                    }
                }
                return if matches!(command.action, TerminalAction::Close)
                    && state.status.cleanup_confirmed
                {
                    Ok(state.snapshot(None, 0))
                } else {
                    Err(TerminalError::NotRunning)
                };
            }
            entry
                .input
                .try_send(Envelope {
                    authority,
                    command,
                    reply,
                })
                .map_err(|_| TerminalError::Busy)?;
        }
        // A timeout means unknown acknowledgement, NOT a fresh input attempt.
        tokio::time::timeout(Duration::from_secs(5), received)
            .await
            .map_err(|_| TerminalError::Unavailable)?
            .map_err(|_| TerminalError::Unavailable)?
    }
}
impl Entry {
    /// When the process tree was confirmed gone. A poisoned session reports None,
    /// so it stays unfinished and is never forgotten.
    fn finished_at(&self) -> Option<Instant> {
        self.state.lock().ok().and_then(|s| s.finished_at)
    }
    fn finished(&self) -> bool {
        self.finished_at().is_some()
    }
    fn check(&self, principal: &Principal, scope: &TerminalScope) -> TerminalResult<()> {
        if self.principal != principal.user_id() {
            return Err(TerminalError::Unauthorized);
        }
        if self.request.scope != *scope {
            return Err(TerminalError::StaleScope);
        }
        Ok(())
    }
}
/// A finished terminal keeps its final result and start receipt for FINISHED_RETENTION,
/// so retried starts and late reads still resolve. Beyond RETAINED_SESSIONS finished
/// terminals, the oldest go early to bound memory. Unfinished sessions are never dropped.
fn forget_finished(entries: &mut HashMap<String, Entry>) {
    entries.retain(|_, entry| {
        !entry
            .finished_at()
            .is_some_and(|at| at.elapsed() >= FINISHED_RETENTION)
    });
    let mut finished: Vec<(Instant, String)> = entries
        .iter()
        .filter_map(|(id, entry)| entry.finished_at().map(|at| (at, id.clone())))
        .collect();
    let excess = finished.len().saturating_sub(RETAINED_SESSIONS);
    finished.sort();
    for (_, id) in finished.into_iter().take(excess) {
        entries.remove(&id);
    }
}
fn validate_command(command: &TerminalCommand) -> TerminalResult<()> {
    if command.sequence == 0 || !valid_id(&command.session_id) {
        return Err(TerminalError::InvalidRequest);
    }
    match &command.action {
        TerminalAction::Input { text, paste }
            if text.is_empty()
                || text.len() > MAX_INPUT_BYTES
                || (*paste && text.contains('\x1b')) =>
        {
            Err(TerminalError::InvalidRequest)
        }
        TerminalAction::Resize { size } if !size.valid() => Err(TerminalError::InvalidRequest),
        _ => Ok(()),
    }
}
fn input_bytes(text: &str, paste: bool, bracketed: bool) -> Vec<u8> {
    if !paste {
        return text.as_bytes().to_vec();
    }
    let normalized = text.replace("\r\n", "\n").replace('\n', "\r");
    if bracketed {
        format!("\x1b[200~{normalized}\x1b[201~").into_bytes()
    } else {
        normalized.into_bytes()
    }
}

async fn run(
    database: Database,
    principal: Principal,
    authority: Authority,
    runtime: String,
    lifecycle: Arc<RuntimeLifecycle>,
    scope: TerminalScope,
    directory: std::fs::File,
    dimensions: TerminalSize,
    shell: Option<kanto_contracts::configuration::EditorCommand>,
    state: Arc<Mutex<State>>,
    mut receiver: mpsc::Receiver<Envelope>,
) {
    if lifecycle.is_stopping()
        || require_authority(&authority).await.is_err()
        || authorize(&database, &principal, &scope, &runtime)
            .await
            .is_err()
        || lifecycle.is_stopping()
    {
        if let Ok(mut s) = state.lock() {
            s.phase(
                TerminalPhase::Revoked,
                Some("Start authority unavailable before spawn; no shell was started."),
            );
            s.confirm_cleanup();
        }
        return;
    }
    let mut terminal = match pty::Pty::spawn(directory, dimensions, shell) {
        Ok(pty) => pty,
        Err(_) => {
            if let Ok(mut s) = state.lock() {
                s.phase(
                    TerminalPhase::Failed,
                    Some("Supervised PTY could not start."),
                );
                s.confirm_cleanup();
            }
            return;
        }
    };
    let gate_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    let admitted = loop {
        if lifecycle.is_stopping() || tokio::time::Instant::now() >= gate_deadline {
            break false;
        }
        match pty::Pty::gate_ready(terminal.systemctl.clone(), terminal.unit.clone()).await {
            Ok(true) => {
                break authorize(&database, &principal, &scope, &runtime)
                    .await
                    .is_ok()
                    && require_authority(&authority).await.is_ok()
            }
            Ok(false) => tokio::time::sleep(Duration::from_millis(20)).await,
            Err(_) => break false,
        }
    };
    if !admitted
        || lifecycle.is_stopping()
        || pty::Pty::release_gate(terminal.systemctl.clone(), terminal.unit.clone())
            .await
            .is_err()
    {
        state.lock().unwrap().phase(TerminalPhase::Failed, Some("Verified cgroup supervision or current authority unavailable; shell gate was not admitted."));
        cleanup(&mut terminal, &state).await;
        return;
    }
    state.lock().unwrap().phase(TerminalPhase::Running, None);
    let mut interval = tokio::time::interval(Duration::from_millis(10));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let deadline = tokio::time::Instant::now() + SESSION_DEADLINE;
    let mut authority_check = tokio::time::Instant::now();
    let mut pending: Option<(
        Vec<u8>,
        usize,
        tokio::time::Instant,
        Option<oneshot::Sender<TerminalResult<TerminalSnapshot>>>,
    )> = None;
    let mut input_authority = authority.clone();
    let mut buffer = [0u8; 8192];
    loop {
        tokio::select! {
            biased;
            _ = lifecycle.wait_for_stop() => { state.lock().unwrap().phase(TerminalPhase::Closing, Some("Runtime shutdown requested.")); break; }
            envelope = receiver.recv(), if pending.is_none() => {
                let Some(envelope) = envelope else { state.lock().unwrap().phase(TerminalPhase::Closing, Some("Terminal owner released.")); break; };
                if let Err(error) = authorize(&database, &principal, &scope, &runtime).await {
                    let _ = envelope.reply.send(Err(error));
                    state.lock().unwrap().phase(TerminalPhase::Revoked, Some("Administrator/project/chat authority changed.")); break;
                }
                if require_authority(&authority).await.is_err() || require_authority(&envelope.authority).await.is_err() {
                    let _ = envelope.reply.send(Err(TerminalError::Unauthorized));
                    state.lock().unwrap().phase(TerminalPhase::Revoked, Some("Terminal session or input client was revoked.")); break;
                }
                input_authority = envelope.authority;
                let admitted = state.lock().unwrap().admit(&envelope.command);
                match admitted {
                    Err(error) => { let _ = envelope.reply.send(Err(error)); continue; }
                    Ok(false) => { let _ = envelope.reply.send(Ok(state.lock().unwrap().snapshot(None, 0))); continue; }
                    Ok(true) => {}
                }
                match envelope.command.action {
                    TerminalAction::Input { text, paste } => {
                        let bracketed = state.lock().unwrap().parser.screen().bracketed_paste();
                        pending = Some((input_bytes(&text, paste, bracketed), 0, tokio::time::Instant::now() + INPUT_DEADLINE, Some(envelope.reply)));
                    }
                    TerminalAction::Resize { size } => {
                        if terminal.master.resize(pty::size(size)).is_err() {
                            state.lock().unwrap().phase(TerminalPhase::Failed, Some("PTY resize failed."));
                            let _ = envelope.reply.send(Err(TerminalError::Unavailable)); break;
                        }
                        let mut s = state.lock().unwrap(); s.parser.screen_mut().set_size(size.rows, size.cols); s.revision += 1;
                        let _ = envelope.reply.send(Ok(s.snapshot(None, 0)));
                    }
                    TerminalAction::Close => {
                        state.lock().unwrap().phase(TerminalPhase::Closing, Some("Explicit Stop requested."));
                        cleanup(&mut terminal, &state).await;
                        let _ = envelope.reply.send(Ok(state.lock().unwrap().snapshot(None, 0)));
                        return;
                    }
                }
            }
            _ = interval.tick() => {
                if tokio::time::Instant::now() >= deadline { state.lock().unwrap().phase(TerminalPhase::TimedOut, Some("Terminal reached its 24-hour host-session limit.")); break; }
                if tokio::time::Instant::now() >= authority_check {
                    authority_check = tokio::time::Instant::now() + Duration::from_secs(1);
                    if require_authority(&authority).await.is_err() || authorize(&database, &principal, &scope, &runtime).await.is_err() {
                        state.lock().unwrap().phase(TerminalPhase::Revoked, Some("Administrator/project/chat authority changed.")); break;
                    }
                }
                let mut eof = false;
                for _ in 0..8 {
                    match terminal.reader.read(&mut buffer) {
                        Ok(0) => { eof = true; break; }
                        Ok(count) => {
                            let mut s = state.lock().unwrap();
                            if s.status.output_bytes + count as u64 > OUTPUT_LIMIT { s.phase(TerminalPhase::OutputLimit, Some("Terminal stopped at its 64 MiB output limit; screen history is bounded.")); eof = true; break; }
                            s.status.output_bytes += count as u64; s.parser.process(&buffer[..count]); s.revision += 1;
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                        Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(error) if error.raw_os_error() == Some(5) => { eof = true; break; } // Linux PTY EIO after slave EOF
                        Err(_) => { state.lock().unwrap().phase(TerminalPhase::Failed, Some("PTY output failed.")); eof = true; break; }
                    }
                }
                if pending.is_none() {
                    let mut s = state.lock().unwrap();
                    if s.parser.callbacks().overflow { s.phase(TerminalPhase::OutputLimit, Some("Terminal query backpressure exceeded its bound.")); eof = true; }
                    let replies = std::mem::take(&mut s.parser.callbacks_mut().replies);
                    if !replies.is_empty() { pending = Some((replies, 0, tokio::time::Instant::now() + INPUT_DEADLINE, None)); }
                }
                if pending.is_some() && (authorize(&database, &principal, &scope, &runtime).await.is_err()
                    || require_authority(&authority).await.is_err()
                    || require_authority(&input_authority).await.is_err()) {
                    state.lock().unwrap().phase(TerminalPhase::Revoked, Some("Input authority changed; partial input is not replayed.")); break;
                }
                if let Some((bytes, offset, bound, _)) = pending.as_mut() {
                    match terminal.writer.write(&bytes[*offset..]) {
                        Ok(n) if n > 0 => *offset += n,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock || error.kind() == std::io::ErrorKind::Interrupted => {}
                        _ => { state.lock().unwrap().phase(TerminalPhase::Failed, Some("PTY input failed; partial input is not replayed.")); eof = true; }
                    }
                    if tokio::time::Instant::now() >= *bound { state.lock().unwrap().phase(TerminalPhase::Failed, Some("PTY input deadline exceeded; partial input is not replayed.")); eof = true; }
                    if *offset == bytes.len() {
                        if let Some((_, _, _, Some(reply))) = pending.take() { let _ = reply.send(Ok(state.lock().unwrap().snapshot(None, 0))); }
                    }
                }
                match terminal.child.try_wait() {
                    Ok(Some(exit)) => {
                        let mut s = state.lock().unwrap(); s.status.exit_code = if exit.signal().is_none() { Some(exit.exit_code()) } else { None };
                        s.status.signal = exit.signal().map(str::to_owned);
                        if s.status.phase == TerminalPhase::Running { s.phase(TerminalPhase::Exited, None); }
                        // A shell exit must settle detached descendants, not wait
                        // indefinitely for a background slave to close its PTY.
                        break;
                    }
                    Ok(None) => {}
                    Err(_) => { state.lock().unwrap().phase(TerminalPhase::Failed, Some("PTY supervisor wait failed.")); break; }
                }
                if eof {
                    let mut s = state.lock().unwrap(); if s.status.phase == TerminalPhase::Running { s.phase(TerminalPhase::Eof, Some("PTY EOF observed; shell exit is not yet known.")); }
                    break;
                }
            }
        }
    }
    cleanup(&mut terminal, &state).await;
    if let Some((_, _, _, Some(reply))) = pending {
        let _ = reply.send(Err(TerminalError::Unavailable));
    }
}
async fn cleanup(terminal: &mut pty::Pty, state: &Arc<Mutex<State>>) {
    while !terminal.settle().await {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // Capture remaining readable output after the scope is empty; bounded,
    // and never wait for a nonexistent future output/EOF event.
    let mut bytes = [0u8; 8192];
    for index in 0..64 {
        match terminal.reader.read(&mut bytes) {
            Ok(0) => break,
            Ok(count) => {
                let mut s = state.lock().unwrap();
                if s.status.output_bytes + count as u64 > OUTPUT_LIMIT {
                    s.phase(
                        TerminalPhase::OutputLimit,
                        Some("Remaining PTY output exceeded its 64 MiB limit."),
                    );
                    break;
                }
                s.status.output_bytes += count as u64;
                s.parser.process(&bytes[..count]);
                s.revision += 1;
                if index == 63 {
                    s.status.detail = Some("Final output drain reached its 512 KiB bound; any remaining output is unavailable.".into());
                }
            }
            Err(_) => break,
        }
    }
    let mut s = state.lock().unwrap();
    if s.status.exit_code.is_none() && s.status.signal.is_none() {
        if let Ok(Some(exit)) = terminal.child.try_wait() {
            s.status.exit_code = if exit.signal().is_none() {
                Some(exit.exit_code())
            } else {
                None
            };
            s.status.signal = exit.signal().map(str::to_owned);
        }
    }
    s.confirm_cleanup();
    if s.status.phase == TerminalPhase::Eof
        && (s.status.exit_code.is_some() || s.status.signal.is_some())
    {
        s.phase(
            TerminalPhase::Exited,
            Some("PTY EOF; supervisor exit observed during settlement."),
        );
    }
    if s.status.phase == TerminalPhase::Closing {
        s.status.phase = TerminalPhase::Closed;
    }
    s.revision += 1;
}

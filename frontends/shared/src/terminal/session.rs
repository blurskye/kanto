//! The protocol state of one terminal: the snapshot the runtime last confirmed, the call in
//! flight, input waiting to be sent, and the rules for retrying a call and reading its reply.
//! Frontends draw the snapshot, send the requests this returns, and give each reply back.

use kanto_contracts::projects::terminal::*;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};

/// Most input items that may wait behind the call in flight.
const MAX_QUEUED_ITEMS: usize = 256;

/// The transport's words for a reply that breaks the protocol.
const INVALID_REPLY: &str = "The runtime returned an invalid response.";

/// Tokens tell a reply which request it answers. They are unique in the process, so one session
/// never takes another session's reply.
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

fn next_token() -> u64 {
    NEXT_TOKEN.fetch_add(1, Ordering::Relaxed)
}

/// What a request asks the runtime to do.
#[derive(Clone, PartialEq, Eq)]
pub enum Call {
    Start(StartTerminal),
    Command(TerminalCommand),
    Read(ReadTerminal),
}

/// A request to send. Hand it to the transport, then give the transport's reply to
/// [`TerminalSession::apply`].
#[derive(Clone, PartialEq, Eq)]
pub struct TerminalRequest {
    token: u64,
    pub call: Call,
}

/// The transport's answer to one request.
pub struct TerminalReply {
    pub request: TerminalRequest,
    pub result: Result<TerminalSnapshot, TerminalFailure>,
}

/// A call that returned no snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalFailure {
    /// The transport's words for the failure.
    pub message: String,
    /// The runtime or the transport says the call did not run, so it is not kept for a retry.
    pub definite: bool,
    /// The runtime no longer has this terminal session.
    pub missing: bool,
}

/// Why a request was not sent. The frontend words the reason for its user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotSent {
    /// Another call is in flight.
    Busy,
    /// The terminal has not started.
    NotStarted,
    /// The terminal is stopping, so only a stop can be sent.
    Stopping,
    /// The terminal is not running, so typed input is not accepted.
    NotReady,
    /// Too much input is already waiting.
    TooMuchInput,
    /// The owner cannot make a valid operation id.
    InvalidOwner,
    /// The runtime no longer has this terminal.
    Unavailable,
}

/// What became of a reply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The reply is now the current snapshot. `cleanup_confirmed` says the terminal has stopped.
    /// `unsent_input` says input that was never sent was dropped with it.
    Snapshot {
        cleanup_confirmed: bool,
        unsent_input: bool,
    },
    /// The reply is older than the current snapshot, so nothing else changed.
    Superseded,
    /// The call failed. `kept` says the request stays in flight, uncertain, for a retry.
    Failed { message: String, kept: bool },
}

/// The call in flight.
struct Pending {
    call: Call,
    /// The call may or may not have run. It is retried unchanged, never replaced.
    uncertain: bool,
}

/// One terminal's protocol state. A frontend draws `snapshot`, sends the requests that `start`,
/// `input`, `command`, `poll`, `read` and `retry` return, and gives each reply to `apply`.
pub struct TerminalSession {
    scope: TerminalScope,
    snapshot: Option<TerminalSnapshot>,
    pending: Option<Pending>,
    /// The token of the read in flight.
    read: Option<u64>,
    queued: VecDeque<TerminalAction>,
    size: TerminalSize,
    scrollback: usize,
    unavailable: bool,
    observation_failed: bool,
}

impl TerminalSession {
    pub fn new(scope: TerminalScope) -> Self {
        Self {
            scope,
            snapshot: None,
            pending: None,
            read: None,
            queued: VecDeque::new(),
            size: TerminalSize::default(),
            scrollback: 0,
            unavailable: false,
            observation_failed: false,
        }
    }

    pub fn scope(&self) -> &TerminalScope {
        &self.scope
    }

    /// The last snapshot the runtime confirmed.
    pub fn snapshot(&self) -> Option<&TerminalSnapshot> {
        self.snapshot.as_ref()
    }

    /// The call waiting for its reply.
    pub fn pending(&self) -> Option<&Call> {
        self.pending.as_ref().map(|pending| &pending.call)
    }

    /// Whether the call in flight may or may not have run.
    pub fn uncertain(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|pending| pending.uncertain)
    }

    /// Whether a stop is waiting for its reply.
    pub fn stopping(&self) -> bool {
        matches!(
            self.pending(),
            Some(Call::Command(TerminalCommand {
                action: TerminalAction::Close,
                ..
            }))
        )
    }

    /// Whether the runtime no longer has this terminal.
    pub fn unavailable(&self) -> bool {
        self.unavailable
    }

    /// Whether the last observation of this terminal failed.
    pub fn observation_failed(&self) -> bool {
        self.observation_failed
    }

    /// Whether the last snapshot shows a running terminal.
    pub fn is_running(&self) -> bool {
        self.snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.status.phase == TerminalPhase::Running)
    }

    /// How many input items wait behind the call in flight.
    pub fn queued_items(&self) -> usize {
        self.queued.len()
    }

    /// The size the terminal was last asked to have.
    pub fn size(&self) -> TerminalSize {
        self.size
    }

    /// How many rows the view is scrolled back. Zero is live.
    pub fn scrollback(&self) -> usize {
        self.scrollback
    }

    pub fn set_scrollback(&mut self, rows: usize) {
        self.scrollback = rows;
    }

    /// Starts the terminal with full host access. Call it only after the user has agreed to that.
    /// `owner` names the frontend's session. The operation id it makes must be ASCII letters,
    /// digits, `-` or `_`, and at most 128 bytes long.
    pub fn start(&mut self, owner: &str, size: TerminalSize) -> Result<TerminalRequest, NotSent> {
        if self.pending.is_some() || self.snapshot.is_some() {
            return Err(NotSent::Busy);
        }
        let token = next_token();
        let operation_id = format!("{owner}-{token}");
        if operation_id.len() > 128
            || !operation_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        {
            return Err(NotSent::InvalidOwner);
        }
        self.size = size;
        let call = Call::Start(StartTerminal {
            scope: self.scope.clone(),
            operation_id,
            acknowledgement: Some(HostAccessAcknowledgement::FullHostAccess),
            size,
        });
        self.pending = Some(Pending {
            call: call.clone(),
            uncertain: false,
        });
        Ok(TerminalRequest { token, call })
    }

    /// Sends typed text or a paste now, or queues it behind the call in flight.
    pub fn input(&mut self, text: String, paste: bool) -> Result<Option<TerminalRequest>, NotSent> {
        if self.unavailable {
            return Err(NotSent::Unavailable);
        }
        if !self.is_running() || self.stopping() {
            return Err(NotSent::NotReady);
        }
        if self.pending.is_none() && self.queued.is_empty() {
            return self
                .command(TerminalAction::Input { text, paste })
                .map(Some);
        }
        if self.queued.len() >= MAX_QUEUED_ITEMS
            || self.queued_bytes() + text.len() > MAX_INPUT_BYTES
        {
            return Err(NotSent::TooMuchInput);
        }
        let merged = match self.queued.back_mut() {
            Some(TerminalAction::Input {
                text: queued,
                paste: false,
            }) if !paste => {
                queued.push_str(&text);
                true
            }
            _ => false,
        };
        if !merged {
            self.queued.push_back(TerminalAction::Input { text, paste });
        }
        Ok(None)
    }

    /// Sends a command now. Only a stop may be sent while the terminal is stopping.
    pub fn command(&mut self, action: TerminalAction) -> Result<TerminalRequest, NotSent> {
        if self.pending.is_some() {
            return Err(NotSent::Busy);
        }
        let Some(snapshot) = self.snapshot.as_ref() else {
            return Err(NotSent::NotStarted);
        };
        let winding_down = snapshot.status.phase != TerminalPhase::Running
            && !matches!(action, TerminalAction::Close);
        if self.unavailable || winding_down {
            return Err(NotSent::Stopping);
        }
        let call = Call::Command(TerminalCommand {
            scope: self.scope.clone(),
            session_id: snapshot.session_id.clone(),
            sequence: snapshot.next_sequence,
            action,
        });
        let token = next_token();
        self.pending = Some(Pending {
            call: call.clone(),
            uncertain: false,
        });
        Ok(TerminalRequest { token, call })
    }

    /// Stops the terminal. Input that was never sent is dropped now, unless a call in flight may
    /// have sent it.
    pub fn close(&mut self) -> Result<TerminalRequest, NotSent> {
        if self.pending.is_none() {
            self.queued.clear();
        }
        self.command(TerminalAction::Close)
    }

    /// Puts text behind the call in flight without sending it now.
    pub fn queue_text(&mut self, text: &str) {
        self.queued.push_back(TerminalAction::Input {
            text: text.to_owned(),
            paste: false,
        });
    }

    /// The read that brings the view up to date. None while a read is in flight, or another call
    /// is pending unless the session is missing, or the final snapshot is already shown.
    pub fn read(&mut self) -> Option<TerminalRequest> {
        if self.read.is_some() || (self.pending.is_some() && !self.unavailable) {
            return None;
        }
        let snapshot = self.snapshot.as_ref()?;
        let same_viewport = snapshot
            .screen
            .as_ref()
            .is_some_and(|screen| screen.scrollback == self.scrollback);
        if snapshot.status.cleanup_confirmed && same_viewport {
            return None;
        }
        let call = Call::Read(ReadTerminal {
            scope: self.scope.clone(),
            session_id: snapshot.session_id.clone(),
            after_revision: same_viewport.then_some(snapshot.revision),
            scrollback: self.scrollback,
        });
        let token = next_token();
        self.read = Some(token);
        Some(TerminalRequest { token, call })
    }

    /// Sends the call in flight again, unchanged: same sequence, same action. It stays uncertain
    /// until its reply arrives. With no call in flight, it reads again instead.
    pub fn retry(&mut self) -> Option<TerminalRequest> {
        if let Some(pending) = self.pending.as_mut() {
            pending.uncertain = true;
            return Some(TerminalRequest {
                token: next_token(),
                call: pending.call.clone(),
            });
        }
        self.read = None;
        self.read()
    }

    /// The next request for a terminal shown at `size`. `paused` is true while the view only reads
    /// (navigation or details): then nothing is resized and no input is sent.
    pub fn poll(&mut self, size: TerminalSize, paused: bool) -> Option<TerminalRequest> {
        self.size = size;
        if self.unavailable {
            return None;
        }
        if paused {
            return self.read();
        }
        let idle = self.pending.is_none() && self.read.is_none();
        let shown = self
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.screen.as_ref())
            .map(|screen| screen.size);
        if idle && self.is_running() && shown.is_some_and(|shown| shown != size) {
            return self.command(TerminalAction::Resize { size }).ok();
        }
        if self.pending.is_none() && self.is_running() {
            if let Some(action) = self.queued.pop_front() {
                return self.command(action).ok();
            }
        }
        self.read()
    }

    /// Whether `request` is the call in flight, so its reply belongs to this session.
    pub fn accepts(&self, request: &TerminalRequest) -> bool {
        match &request.call {
            Call::Read(_) => self.read == Some(request.token),
            call => self
                .pending
                .as_ref()
                .is_some_and(|pending| &pending.call == call),
        }
    }

    /// Applies a reply. None when the reply answers no call in flight in this session.
    pub fn apply(&mut self, reply: TerminalReply) -> Option<Outcome> {
        if !self.accepts(&reply.request) {
            return None;
        }
        let TerminalReply { request, result } = reply;
        let checked = result.and_then(|snapshot| {
            if check_snapshot(&self.scope, &request.call, &snapshot) {
                Ok(snapshot)
            } else {
                Err(TerminalFailure {
                    message: INVALID_REPLY.to_owned(),
                    definite: false,
                    missing: false,
                })
            }
        });
        Some(match checked {
            Ok(snapshot) => self.accept(&request.call, snapshot),
            Err(failure) => self.fail(&request, failure),
        })
    }

    fn accept(&mut self, call: &Call, mut snapshot: TerminalSnapshot) -> Outcome {
        match call {
            Call::Read(_) => self.read = None,
            Call::Start(_) | Call::Command(_) => self.pending = None,
        }
        if self
            .snapshot
            .as_ref()
            .is_some_and(|old| old.revision > snapshot.revision)
        {
            return Outcome::Superseded;
        }
        self.unavailable = false;
        self.observation_failed = false;
        if snapshot.screen.is_none() {
            snapshot.screen = self.snapshot.as_ref().and_then(|old| old.screen.clone());
        }
        let cleanup_confirmed = snapshot.status.cleanup_confirmed;
        let unsent_input = cleanup_confirmed && !self.queued.is_empty();
        if cleanup_confirmed {
            self.queued.clear();
        }
        self.snapshot = Some(snapshot);
        Outcome::Snapshot {
            cleanup_confirmed,
            unsent_input,
        }
    }

    fn fail(&mut self, request: &TerminalRequest, failure: TerminalFailure) -> Outcome {
        self.observation_failed = true;
        if failure.missing {
            self.unavailable = true;
        }
        let kept = match &request.call {
            Call::Read(_) => {
                self.read = None;
                false
            }
            _ if failure.definite
                && self
                    .pending
                    .as_ref()
                    .is_some_and(|pending| !pending.uncertain) =>
            {
                self.pending = None;
                false
            }
            _ => {
                if let Some(pending) = self.pending.as_mut() {
                    pending.uncertain = true;
                }
                true
            }
        };
        Outcome::Failed {
            message: failure.message,
            kept,
        }
    }

    /// The bytes of typed input that wait behind the call in flight.
    pub fn queued_bytes(&self) -> usize {
        self.queued
            .iter()
            .map(|action| match action {
                TerminalAction::Input { text, .. } => text.len(),
                _ => 0,
            })
            .sum()
    }
}

/// The size to ask for when a view has `rows` by `cols` cells, within the runtime's limits.
pub fn fit_size(rows: u16, cols: u16) -> TerminalSize {
    TerminalSize {
        rows: rows.clamp(2, MAX_ROWS),
        cols: cols.clamp(2, MAX_COLS),
    }
}

/// Whether `snapshot` can answer `call` in `scope`. Every frontend checks replies this way, so a
/// reply from another runtime, project, chat or session never reaches the screen.
pub fn check_snapshot(scope: &TerminalScope, call: &Call, snapshot: &TerminalSnapshot) -> bool {
    let (answered_session, answers_sequence) = match call {
        Call::Start(_) => (None, true),
        Call::Read(read) => (Some(read.session_id.as_str()), true),
        Call::Command(command) => (
            Some(command.session_id.as_str()),
            snapshot.next_sequence > command.sequence
                || (matches!(command.action, TerminalAction::Close)
                    && snapshot.status.cleanup_confirmed),
        ),
    };
    let invalid_screen = snapshot.screen.as_ref().is_some_and(|screen| {
        !screen.size.valid()
            || screen.rows.len() != usize::from(screen.size.rows)
            || screen.cursor_row >= screen.size.rows
            || screen.cursor_col >= screen.size.cols
            || screen.scrollback > SCROLLBACK_ROWS
            || screen.scrollback_available > SCROLLBACK_ROWS
            || screen.rows.iter().any(|row| {
                row.cells.len() != usize::from(screen.size.cols)
                    || row.cells.iter().any(|cell| cell.text.len() > 64)
            })
    });
    let long_status = snapshot
        .status
        .detail
        .as_ref()
        .is_some_and(|detail| detail.len() > 1024)
        || snapshot
            .status
            .signal
            .as_ref()
            .is_some_and(|signal| signal.len() > 128);
    &snapshot.scope == scope
        && answered_session.is_none_or(|session| snapshot.session_id == session)
        && !snapshot.session_id.is_empty()
        && snapshot.session_id.len() <= 128
        && snapshot.revision != 0
        && snapshot.next_sequence != 0
        && !invalid_screen
        && !long_status
        && answers_sequence
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope() -> TerminalScope {
        TerminalScope {
            runtime_id: "machine".into(),
            project_directory_id: "project".into(),
            chat_id: 7,
        }
    }

    fn blank() -> TerminalCell {
        TerminalCell {
            text: " ".into(),
            wide: false,
            continuation: false,
            foreground: TerminalColor::Default,
            background: TerminalColor::Default,
            bold: false,
            dim: false,
            italic: false,
            underline: false,
            inverse: false,
        }
    }

    /// A running 2 by 8 terminal in revision `revision`, whose next sequence is `next`.
    fn snapshot(next: u64, revision: u64) -> TerminalSnapshot {
        let row = TerminalRow {
            cells: vec![blank(); 8],
            wrapped: false,
        };
        TerminalSnapshot {
            scope: scope(),
            session_id: "session-one".into(),
            revision,
            next_sequence: next,
            status: TerminalStatus {
                phase: TerminalPhase::Running,
                exit_code: None,
                signal: None,
                cleanup_confirmed: false,
                output_bytes: 0,
                detail: None,
            },
            screen: Some(TerminalScreen {
                size: TerminalSize { rows: 2, cols: 8 },
                rows: vec![row; 2],
                cursor_row: 0,
                cursor_col: 0,
                cursor_visible: true,
                scrollback: 0,
                scrollback_available: 0,
                modes: TerminalModes::default(),
            }),
        }
    }

    /// A session whose start has been confirmed.
    fn running() -> TerminalSession {
        let mut session = TerminalSession::new(scope());
        let request = session
            .start("owner", TerminalSize { rows: 2, cols: 8 })
            .unwrap();
        session.apply(TerminalReply {
            request,
            result: Ok(snapshot(1, 1)),
        });
        session
    }

    fn refused(message: &str, definite: bool) -> Result<TerminalSnapshot, TerminalFailure> {
        Err(TerminalFailure {
            message: message.into(),
            definite,
            missing: false,
        })
    }

    #[test]
    fn typed_text_is_sent_then_waits_behind_the_call_and_merges() {
        let mut session = running();
        assert!(session.input("a".into(), false).unwrap().is_some());
        assert!(session.input("b".into(), false).unwrap().is_none());
        assert!(session.input("c".into(), false).unwrap().is_none());
        assert_eq!(session.queued_items(), 1);
    }

    #[test]
    fn a_call_that_may_have_run_is_retried_as_the_same_call() {
        let mut session = running();
        let first = session.input("a".into(), false).unwrap().unwrap();
        let outcome = session.apply(TerminalReply {
            request: first.clone(),
            result: refused("timed out", false),
        });
        assert_eq!(
            outcome,
            Some(Outcome::Failed {
                message: "timed out".into(),
                kept: true,
            })
        );
        assert!(session.uncertain());
        let retried = session.retry().unwrap();
        assert!(retried.call == first.call);
        assert!(session.accepts(&retried));
    }

    #[test]
    fn a_call_the_runtime_refused_is_dropped_so_typing_can_go_on() {
        let mut session = running();
        let first = session.input("a".into(), false).unwrap().unwrap();
        let outcome = session.apply(TerminalReply {
            request: first,
            result: refused("not allowed", true),
        });
        assert_eq!(
            outcome,
            Some(Outcome::Failed {
                message: "not allowed".into(),
                kept: false,
            })
        );
        assert!(session.pending().is_none());
        assert!(session.input("b".into(), false).unwrap().is_some());
    }

    #[test]
    fn a_reply_to_another_read_is_not_applied() {
        let mut session = running();
        let read = session.read().unwrap();
        let stale = TerminalRequest {
            token: read.token + 1000,
            call: read.call.clone(),
        };
        let outcome = session.apply(TerminalReply {
            request: stale,
            result: Ok(snapshot(1, 2)),
        });
        assert!(outcome.is_none());
        assert!(session.accepts(&read));
    }

    #[test]
    fn a_confirmed_stop_drops_input_that_was_never_sent() {
        let mut session = running();
        let first = session.input("a".into(), false).unwrap().unwrap();
        assert!(session.input("b".into(), false).unwrap().is_none());
        let mut stopped = snapshot(2, 2);
        stopped.status.phase = TerminalPhase::Closed;
        stopped.status.cleanup_confirmed = true;
        let outcome = session.apply(TerminalReply {
            request: first,
            result: Ok(stopped),
        });
        assert_eq!(
            outcome,
            Some(Outcome::Snapshot {
                cleanup_confirmed: true,
                unsent_input: true,
            })
        );
        assert_eq!(session.queued_items(), 0);
    }

    #[test]
    fn an_owner_that_cannot_make_an_operation_id_is_refused() {
        let mut session = TerminalSession::new(scope());
        assert_eq!(
            session.start("bad owner", TerminalSize::default()).err(),
            Some(NotSent::InvalidOwner)
        );
    }

    #[test]
    fn sizes_are_kept_within_what_the_runtime_accepts() {
        assert_eq!(
            fit_size(0, 1000),
            TerminalSize {
                rows: 2,
                cols: MAX_COLS,
            }
        );
        assert_eq!(
            fit_size(500, 1),
            TerminalSize {
                rows: MAX_ROWS,
                cols: 2,
            }
        );
    }

    #[test]
    fn a_reply_from_another_chat_or_session_is_refused() {
        let call = Call::Read(ReadTerminal {
            scope: scope(),
            session_id: "session-one".into(),
            after_revision: None,
            scrollback: 0,
        });
        assert!(check_snapshot(&scope(), &call, &snapshot(1, 1)));
        let mut other_chat = snapshot(1, 1);
        other_chat.scope.chat_id = 8;
        assert!(!check_snapshot(&scope(), &call, &other_chat));
        let mut other_session = snapshot(1, 1);
        other_session.session_id = "session-two".into();
        assert!(!check_snapshot(&scope(), &call, &other_session));
    }
}

//! Retained terminal state belongs above both workspace slots, not either tab. Each Terminal tab
//! keeps one engine session here, and the view draws the session its tab names. The engine decides
//! what each call is; this file adds what the web needs around it: the request waiting to be sent,
//! a stop waiting for a call in flight, and the text the input box holds.
use kanto_contracts::projects::terminal::{self as wire, *};
use kanto_frontend_shared::terminal::{
    valid_paste, Call, NotSent, Outcome, TerminalReply, TerminalRequest, TerminalSession,
};
use std::{collections::HashMap, rc::Rc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TerminalScope {
    pub target: wire::TerminalScope,
    pub principal_id: String,
    pub binding: crate::features::session::OwnerIdentity,
    pub retained_owner: Option<u64>,
    /// The workspace tab; a chat can have several terminals.
    pub tab: u64,
    /// Composition increments on runtime/auth/project/chat transitions, even A→B→A.
    pub epoch: u64,
}
impl TerminalScope {
    pub(crate) fn matches_app(&self, app: &crate::models::AppState) -> bool {
        self.binding.is_valid()
            && app.auth.owner_identity().as_ref() == Some(&self.binding)
            && self.target.runtime_id == self.binding.runtime_id
            && self.principal_id == self.binding.principal_id
            && self.retained_owner.is_some()
            && self.retained_owner == crate::features::chat_sessions::active_owner(app)
            && self.target.chat_id == app.chat.selected_chat as i64
            && app.projects.selected_id.as_deref() == Some(&self.target.project_directory_id)
            && !app.chat.loading_chat
            && app.projects.pending.is_none()
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Identity {
    target: wire::TerminalScope,
    principal: String,
    owner: Option<u64>,
    tab: u64,
}
impl From<&TerminalScope> for Identity {
    fn from(scope: &TerminalScope) -> Self {
        Self {
            target: scope.target.clone(),
            principal: scope.principal_id.clone(),
            owner: scope.retained_owner,
            tab: scope.tab,
        }
    }
}

/// The terminal of Terminal tab `tab` in the chat on screen. None unless the project is ready, the
/// chat is saved and the owner is known. The workspace stamps its own epoch on the result.
pub(crate) fn terminal_scope(app: &crate::models::AppState, tab: u64) -> Option<TerminalScope> {
    if !crate::features::workspace::project_ready(app) || app.chat.selected_chat == 0 {
        return None;
    }
    let scope =
        crate::features::workspace::Scope::capture(app).filter(|scope| scope.owner.is_some())?;
    Some(TerminalScope {
        target: wire::TerminalScope {
            runtime_id: scope.runtime_id,
            project_directory_id: scope.project_directory_id?,
            chat_id: scope.chat_id,
        },
        principal_id: scope.principal_id,
        binding: app.auth.owner_identity()?,
        retained_owner: scope.owner,
        tab,
        epoch: 0,
    })
}

#[derive(Default)]
pub(crate) struct TerminalStore {
    models: HashMap<Identity, TerminalModel>,
    pub binding: Option<TerminalScope>,
    pub owner: Option<Rc<()>>,
}

/// One Terminal tab's shell: the engine's session plus what the web view keeps beside it.
pub(crate) struct TerminalModel {
    /// The protocol state: the last snapshot the runtime confirmed and the call in flight.
    pub session: TerminalSession,
    /// A start or command the session has made that the driver has not sent yet.
    pub outgoing: Option<TerminalRequest>,
    /// A request the driver has sent and not yet heard back about.
    pub in_flight: bool,
    /// Stop was pressed while a call was in flight. It is sent once that call settles.
    pub stop_requested: bool,
    /// The session's read was dropped with a view that is gone, so it must be asked again.
    pub reread: bool,
    /// The user agreed to full host access in this chat, so the dialog is shown once.
    pub acknowledgement: bool,
    pub error: Option<String>,
    /// The grid the screen was last measured at. The next request asks the shell for it.
    pub grid: Option<TerminalSize>,
    pub capture_text: String,
    pub capture_base: String,
    pub capture_reset: bool,
    pub last_input_at: u128,
    pub composing: bool,
    pub paste_next: bool,
}

impl TerminalStore {
    /// A hidden pane is not a stopped process. Any busy terminal keeps the owning root alive.
    pub(crate) fn blocks_retirement(&self) -> bool {
        self.models.values().any(TerminalModel::busy)
    }
    pub(crate) fn blocks_chat_deletion(&self, runtime: &str, principal: &str, chat: i64) -> bool {
        self.models.iter().any(|(identity, model)| {
            identity.target.runtime_id == runtime
                && identity.principal == principal
                && identity.target.chat_id == chat
                && model.busy()
        })
    }
    /// A tab can close only once its shell is stopped; nothing else would stop it.
    pub(crate) fn busy(&self, scope: &TerminalScope) -> bool {
        self.model(scope).is_some_and(TerminalModel::busy)
    }
    /// Drop a closed tab's stopped terminal.
    pub(crate) fn forget(&mut self, scope: &TerminalScope) {
        if !self.busy(scope) {
            self.models.remove(&scope.into());
        }
    }
    pub fn activate(&mut self, scope: &TerminalScope, owner: Rc<()>) {
        let changed = self.binding.as_ref() != Some(scope)
            || !self.owner.as_ref().is_some_and(|v| Rc::ptr_eq(v, &owner));
        self.binding = Some(scope.clone());
        self.owner = Some(owner);
        if !changed {
            return;
        }
        let model = self.model_mut(scope);
        model.in_flight = false;
        model.capture_reset = false;
        model.outgoing = None;
        if model.session.pending().is_some() {
            // The call may or may not have run. Nothing repeats by itself; the user retries it.
            model.error = Some("Couldn't confirm the last action. Retry it.".into());
        } else {
            model.reread = true;
        }
    }
    pub fn current(&self, scope: &TerminalScope, owner: &Rc<()>) -> bool {
        self.binding.as_ref() == Some(scope)
            && self.owner.as_ref().is_some_and(|v| Rc::ptr_eq(v, owner))
    }
    pub fn model(&self, scope: &TerminalScope) -> Option<&TerminalModel> {
        self.models.get(&scope.into())
    }
    pub fn model_mut(&mut self, scope: &TerminalScope) -> &mut TerminalModel {
        self.models
            .entry(scope.into())
            .or_insert_with(|| TerminalModel::new(scope.target.clone()))
    }
    /// Starts a shell. The view offers this only after the user agrees to full host access.
    pub fn start(&mut self, scope: &TerminalScope) {
        if self.binding.as_ref() != Some(scope) {
            return;
        }
        let model = self.model_mut(scope);
        if !model.acknowledgement || model.in_flight || model.session.pending().is_some() {
            return;
        }
        if model
            .session
            .snapshot()
            .is_some_and(|s| s.status.cleanup_confirmed)
            || model.session.unavailable()
        {
            // A stopped or vanished shell is replaced by a fresh session that can start again.
            model.session = TerminalSession::new(scope.target.clone());
        }
        let owner = format!("web-{:x}", crate::platform::clock::now_nanos());
        let size = model.grid.unwrap_or_default();
        match model.session.start(&owner, size) {
            Ok(request) => {
                model.outgoing = Some(request);
                model.error = None;
            }
            Err(refused) => model.error = Some(refusal_text(refused).into()),
        }
    }
    /// Stops the shell. A stop pressed during a call waits for that call.
    pub fn stop(&mut self, scope: &TerminalScope) {
        if self.binding.as_ref() == Some(scope) {
            self.model_mut(scope).request_stop();
        }
    }
    /// Sends typed text or a paste now, or holds it behind the call in flight.
    pub fn input(&mut self, scope: &TerminalScope, text: String, paste: bool) {
        if self.binding.as_ref() != Some(scope) || text.is_empty() {
            return;
        }
        let model = self.model_mut(scope);
        if (paste && !valid_paste(&text)) || text.len() > MAX_INPUT_BYTES {
            model.error = Some("Input over 16 KiB or with escape sequences wasn't sent.".into());
            return;
        }
        model.last_input_at = crate::platform::clock::now_nanos();
        match model.session.input(text, paste) {
            Ok(Some(request)) => model.outgoing = Some(request),
            Ok(None) => {}
            Err(refused) => model.error = Some(refusal_text(refused).into()),
        }
    }
    /// Reads a missing terminal again without replaying its retained call; otherwise retries it.
    pub fn retry(&mut self, scope: &TerminalScope) {
        if self.binding.as_ref() != Some(scope) {
            return;
        }
        let model = self.model_mut(scope);
        if model.in_flight || (model.session.pending().is_none() && !model.session.unavailable()) {
            return;
        }
        let request = if model.session.unavailable() {
            model.session.read()
        } else {
            model.session.retry()
        };
        if let Some(request) = request {
            model.outgoing = Some(request);
            model.error = None;
        }
    }
}

impl TerminalModel {
    fn new(target: wire::TerminalScope) -> Self {
        Self {
            session: TerminalSession::new(target),
            outgoing: None,
            in_flight: false,
            stop_requested: false,
            reread: false,
            acknowledgement: false,
            error: None,
            grid: None,
            capture_text: String::new(),
            capture_base: String::new(),
            capture_reset: false,
            last_input_at: 0,
            composing: false,
            paste_next: false,
        }
    }
    /// Unknown Start/Close, EOF without cleanup and every queued or in-flight call mean the shell may
    /// still be running.
    fn busy(&self) -> bool {
        self.in_flight
            || self.composing
            || self.stop_requested
            || self.session.pending().is_some()
            || self.session.queued_items() > 0
            || self.session.snapshot().is_some_and(|s| {
                !s.status.cleanup_confirmed
                    || matches!(
                        s.status.phase,
                        TerminalPhase::Starting | TerminalPhase::Running | TerminalPhase::Closing
                    )
            })
    }
    /// Nothing is waiting to be sent or confirmed, so the input box may be reset.
    pub fn settled(&self) -> bool {
        !self.in_flight
            && self.outgoing.is_none()
            && self.session.pending().is_none()
            && self.session.queued_items() == 0
    }
    /// The request the driver sends next, if any. A request returned here is in flight until
    /// `finish`. A retired root may only read or stop, so anything else waits for it to be current.
    pub fn next_request(&mut self, retired: bool) -> Option<TerminalRequest> {
        if self.in_flight {
            return None;
        }
        let request = match self.outgoing.take() {
            Some(request) if !retired || reads_or_stops(&request) => Some(request),
            Some(request) => {
                self.outgoing = Some(request);
                return None;
            }
            None => self.poll(retired),
        };
        self.in_flight = request.is_some();
        request
    }
    /// Applies the reply to the request this terminal sent. The engine checks that it answers that
    /// request. The screen is shown only by a view whose source is current.
    pub fn finish(&mut self, reply: TerminalReply) {
        self.in_flight = false;
        match self.session.apply(reply) {
            Some(Outcome::Snapshot {
                cleanup_confirmed,
                unsent_input,
            }) => {
                if cleanup_confirmed {
                    self.stop_requested = false;
                }
                self.error =
                    unsent_input.then(|| "Terminal closed. Queued input wasn't run.".into());
            }
            Some(Outcome::Superseded) => self.error = None,
            Some(Outcome::Failed { message, .. }) => self.error = Some(message),
            None => {}
        }
    }
    fn poll(&mut self, retired: bool) -> Option<TerminalRequest> {
        if self.reread && self.session.pending().is_none() {
            self.reread = false;
            if let Some(request) = self.session.retry() {
                return Some(request);
            }
        }
        if self.stop_requested && self.session.pending().is_none() {
            self.stop_requested = false;
            if self.stoppable() {
                return self.close();
            }
        }
        let size = self.grid.unwrap_or_else(|| self.session.size());
        self.session.poll(size, retired)
    }
    fn request_stop(&mut self) {
        if !self.stoppable() {
            return;
        }
        match self.session.close() {
            Ok(request) => self.outgoing = Some(request),
            // The call in flight settles first; the stop follows it.
            Err(NotSent::Busy) => self.stop_requested = true,
            Err(refused) => self.error = Some(refusal_text(refused).into()),
        }
    }
    fn close(&mut self) -> Option<TerminalRequest> {
        match self.session.close() {
            Ok(request) => Some(request),
            Err(refused) => {
                self.error = Some(refusal_text(refused).into());
                None
            }
        }
    }
    /// A stop applies while the shell is starting or running.
    fn stoppable(&self) -> bool {
        self.session.snapshot().is_some_and(|s| {
            matches!(
                s.status.phase,
                TerminalPhase::Starting | TerminalPhase::Running
            )
        })
    }
}

/// What a retired root may still send: a read, or a stop.
fn reads_or_stops(request: &TerminalRequest) -> bool {
    matches!(
        request.call,
        Call::Read(_)
            | Call::Command(TerminalCommand {
                action: TerminalAction::Close,
                ..
            })
    )
}

fn refusal_text(refused: NotSent) -> &'static str {
    match refused {
        NotSent::Busy => "The terminal is busy. Try again in a moment.",
        NotSent::NotStarted => "The terminal has not started.",
        NotSent::Stopping => "The terminal is stopping.",
        NotSent::NotReady => "The terminal isn't ready; input wasn't sent.",
        NotSent::TooMuchInput => "Too much input at once. This wasn't sent.",
        NotSent::InvalidOwner => "Couldn't start the terminal. Try again.",
        NotSent::Unavailable => "The terminal is gone. Start a new one.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope(epoch: u64) -> TerminalScope {
        TerminalScope {
            target: wire::TerminalScope {
                runtime_id: "a".repeat(32),
                project_directory_id: "p".into(),
                chat_id: 1,
            },
            principal_id: "owner".into(),
            binding: kanto_contracts::identity::SessionBinding {
                runtime_id: "a".repeat(32),
                principal_id: "owner".into(),
                session_id: "b".repeat(64),
            }
            .into(),
            retained_owner: Some(1),
            tab: 0,
            epoch,
        }
    }

    /// A snapshot of `scope`'s terminal in session `session-<chat>`.
    fn snapshot(
        scope: &TerminalScope,
        phase: TerminalPhase,
        confirmed: bool,
        revision: u64,
        sequence: u64,
    ) -> TerminalSnapshot {
        TerminalSnapshot {
            scope: scope.target.clone(),
            session_id: format!("session-{}", scope.target.chat_id),
            revision,
            next_sequence: sequence,
            status: TerminalStatus {
                phase,
                exit_code: None,
                signal: None,
                cleanup_confirmed: confirmed,
                output_bytes: 0,
                detail: None,
            },
            screen: None,
        }
    }

    /// Answers the start the session just made, as the driver would.
    fn answer_start(store: &mut TerminalStore, scope: &TerminalScope, reply: TerminalSnapshot) {
        let request = store
            .model_mut(scope)
            .session
            .start("test", TerminalSize::default())
            .unwrap();
        store.model_mut(scope).finish(TerminalReply {
            request,
            result: Ok(reply),
        });
    }

    #[test]
    fn a_b_a_rejects_stale_owner_and_epoch_but_retains_one_model() {
        let mut store = TerminalStore::default();
        let one = Rc::new(());
        let other = Rc::new(());
        let a = scope(1);
        store.activate(&a, one.clone());
        store.model_mut(&a).capture_text = "draft".into();
        let mut b = scope(2);
        b.target.runtime_id = "b".into();
        store.activate(&b, other.clone());
        let again = scope(3);
        store.activate(&again, other.clone());
        assert!(!store.current(&a, &one));
        assert!(!store.current(&again, &one));
        assert!(store.current(&again, &other));
        assert_eq!(store.model(&again).unwrap().capture_text, "draft");
        assert_eq!(store.models.len(), 2);
    }

    #[test]
    fn each_tab_has_its_own_terminal_and_only_a_stopped_one_is_forgotten() {
        let mut store = TerminalStore::default();
        let owner = Rc::new(());
        let one = scope(1);
        let two = TerminalScope { tab: 1, ..scope(1) };
        store.activate(&one, owner.clone());
        answer_start(
            &mut store,
            &one,
            snapshot(&one, TerminalPhase::Running, false, 1, 1),
        );
        store.activate(&two, owner.clone());
        assert!(store.model(&two).unwrap().session.snapshot().is_none());
        assert!(store.busy(&one) && !store.busy(&two));
        store.forget(&one);
        store.forget(&two);
        assert!(
            store.model(&one).is_some(),
            "a running shell is never dropped"
        );
        assert!(store.model(&two).is_none());
    }

    #[test]
    fn opening_or_reloading_a_pane_never_requests_start() {
        let mut store = TerminalStore::default();
        let scope = scope(1);
        store.activate(&scope, Rc::new(()));
        assert!(store.model(&scope).unwrap().outgoing.is_none());
        store.start(&scope);
        assert!(store.model(&scope).unwrap().outgoing.is_none());
        store.model_mut(&scope).acknowledgement = true;
        store.start(&scope);
        let request = store.model(&scope).unwrap().outgoing.clone();
        assert!(request.is_some());
        store.start(&scope);
        assert!(store
            .model(&scope)
            .unwrap()
            .outgoing
            .as_ref()
            .is_some_and(|sent| request
                .as_ref()
                .is_some_and(|first| sent.call == first.call)));
    }

    #[test]
    fn the_confirmation_stays_for_the_chat_after_a_start() {
        let mut store = TerminalStore::default();
        let scope = scope(1);
        store.activate(&scope, Rc::new(()));
        store.model_mut(&scope).acknowledgement = true;
        store.start(&scope);
        assert!(store.model(&scope).unwrap().outgoing.is_some());
        // Remounting the pane for the same chat keeps the confirmation.
        store.activate(&scope, Rc::new(()));
        assert!(store.model(&scope).unwrap().acknowledgement);
    }

    #[test]
    fn closed_inactive_terminal_blocks_until_exact_confirmed_cleanup_and_only_one_owner_is_released(
    ) {
        let mut store = TerminalStore::default();
        let a = scope(1);
        let owner = Rc::new(());
        store.activate(&a, owner.clone());
        answer_start(
            &mut store,
            &a,
            snapshot(&a, TerminalPhase::Running, false, 1, 1),
        );
        let mut b = scope(2);
        b.target.chat_id = 2;
        store.activate(&b, owner.clone());
        answer_start(
            &mut store,
            &b,
            snapshot(&b, TerminalPhase::Running, false, 1, 1),
        );
        store.owner = None;
        assert!(
            store.blocks_retirement(),
            "closing the view never stops its retained sessions"
        );
        store.activate(&a, owner.clone());
        store.stop(&a);
        let close = store.model_mut(&a).outgoing.take().unwrap();
        // A reply that does not consume the stop's sequence confirms nothing.
        store.model_mut(&a).finish(TerminalReply {
            request: close.clone(),
            result: Ok(snapshot(&a, TerminalPhase::Closing, false, 1, 1)),
        });
        assert!(
            store.blocks_retirement(),
            "unconsumed sequence is no confirmed stop"
        );
        store.retry(&a);
        let retried = store.model_mut(&a).outgoing.take().unwrap();
        store.model_mut(&a).finish(TerminalReply {
            request: retried,
            result: Ok(snapshot(&a, TerminalPhase::Closing, false, 2, 2)),
        });
        assert!(
            store.blocks_retirement(),
            "stop receipt alone cannot release the root"
        );
        store.model_mut(&a).session.queue_text("unsent");
        let read = store.model_mut(&a).session.read().unwrap();
        store.model_mut(&a).finish(TerminalReply {
            request: read,
            result: Ok(snapshot(&a, TerminalPhase::Closed, true, 3, 2)),
        });
        assert_eq!(
            store.model(&a).unwrap().session.queued_items(),
            0,
            "confirmed cleanup retires only unsent actions for this terminal"
        );
        assert!(
            store.blocks_retirement(),
            "the other terminal is still running"
        );
        store.activate(&b, owner.clone());
        let wrong = {
            let mut wrong = snapshot(&b, TerminalPhase::Closed, true, 2, 2);
            wrong.session_id = "unrelated".into();
            wrong
        };
        let read = store.model_mut(&b).session.read().unwrap();
        store.model_mut(&b).finish(TerminalReply {
            request: read,
            result: Ok(wrong),
        });
        assert!(store.blocks_retirement());
        let read = store.model_mut(&b).session.read().unwrap();
        store.model_mut(&b).finish(TerminalReply {
            request: read,
            result: Ok(snapshot(&b, TerminalPhase::Closed, true, 2, 2)),
        });
        assert!(!store.blocks_retirement());
    }
}

#[cfg(test)]
mod deletion_tests {
    use super::*;
    #[test]
    fn hidden_terminal_models_are_checked_by_chat_and_machine() {
        let mut store = TerminalStore::default();
        let target = wire::TerminalScope {
            runtime_id: "runtime".into(),
            project_directory_id: "project".into(),
            chat_id: 7,
        };
        let mut model = TerminalModel::new(target.clone());
        model.in_flight = true;
        store.models.insert(
            Identity {
                target,
                principal: "owner".into(),
                owner: Some(1),
                tab: 1,
            },
            model,
        );
        assert!(store.blocks_chat_deletion("runtime", "owner", 7));
        assert!(!store.blocks_chat_deletion("runtime", "owner", 8));
        assert!(!store.blocks_chat_deletion("other", "owner", 7));
        store.models.values_mut().next().unwrap().in_flight = false;
        assert!(!store.blocks_chat_deletion("runtime", "owner", 7));
    }
}

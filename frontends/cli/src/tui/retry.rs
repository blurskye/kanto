//! Retains the failed turn's identity without touching the composer draft.
use super::*;
use kanto_contracts::runs::submissions::{RetryOutcome, RetryRequest};
use std::time::Duration;

const FAILED: &str = "Couldn't retry. Try again.";

pub(super) type Reply = (RetryRequest, Result<RetryOutcome, ClientError>);

pub(super) struct FailedTurn {
    source: String,
    request: Option<RetryRequest>,
    pub(super) pending: bool,
}

impl FailedTurn {
    pub(super) fn new(source: String) -> Self {
        Self {
            source,
            request: None,
            pending: false,
        }
    }

    pub(super) fn mark_pending(&mut self, request: RetryRequest) {
        self.pending = true;
        self.request = Some(request);
    }

    pub(super) fn hint(&self) -> &'static str {
        if self.pending {
            "  Retrying…"
        } else {
            "  Alt+T Try again"
        }
    }
}

async fn request_retry(
    session: &Session,
    request: &RetryRequest,
    read_only: bool,
) -> Result<RetryOutcome, ClientError> {
    let connection = session.connection();
    let reply = tokio::time::timeout(Duration::from_secs(8), async {
        if read_only {
            connection.retry_status(request).await
        } else {
            connection.retry_run(request).await
        }
    })
    .await;
    reply.unwrap_or(Err(ClientError::Offline))
}

impl TuiApp {
    pub(super) fn retry_key(&mut self, event: &Event) -> anyhow::Result<bool> {
        let chat = self.selected();
        if !matches!(event, Event::Key(key) if key.code == KeyCode::Char('t')
            && key.modifiers == KeyModifiers::ALT
            && key.kind == crossterm::event::KeyEventKind::Press)
            || !matches!(
                chat.transcript.focus,
                FocusTarget::Composer | FocusTarget::Transcript
            )
            || chat.transcript.read_surface.is_some()
            || chat.transcript.inspector.is_some()
        {
            return Ok(false);
        }
        let Some(turn) = chat.transcript.transcript.retry_target() else {
            return Ok(false);
        };
        if turn.pending
            || chat.transcript.running
            || chat.pending().is_some()
            || chat.run().is_some_and(|run| run.unresolved())
        {
            return Ok(true);
        }
        let Some(runtime) = self.state.runtime.clone() else {
            terminal::action_toast(
                self,
                self.selected_id(),
                FAILED,
                theme::RED,
                std::time::Instant::now(),
            );
            return Ok(true);
        };
        let read_only = turn.request.is_some();
        let request = match turn.request.clone() {
            Some(request) => request,
            None => {
                let Ok(operation_id) = kanto_platform::request_identity::opaque_request_id() else {
                    terminal::action_toast(
                        self,
                        self.selected_id(),
                        FAILED,
                        theme::RED,
                        std::time::Instant::now(),
                    );
                    return Ok(true);
                };
                RetryRequest {
                    runtime_id: chat.session().context().runtime_id.clone(),
                    chat_id: chat.chat_id(),
                    source_run_id: turn.source.clone(),
                    operation_id,
                }
            }
        };
        let owner = self
            .sessions
            .capture_request(self.selected_id(), RequestKind::Mutation)?;
        self.begin_retry_presentation(request.clone());
        let sender = self.sender.clone();
        runtime.spawn(async move {
            let result = request_retry(&owner.session, &request, read_only).await;
            let _ = sender.send(Completion::Retry(owner, (request, result)));
        });
        Ok(true)
    }

    pub(super) fn begin_retry_presentation(&mut self, request: RetryRequest) {
        let tab = self.selected_id();
        self.toasts
            .retain(|toast| toast.tab != tab || toast.message != FAILED);
        self.selected_mut()
            .transcript
            .transcript
            .update_failed_turn(|turn| turn.mark_pending(request));
    }

    pub(super) fn retry_reply(
        &mut self,
        owner: RequestOwner,
        (request, result): Reply,
    ) -> anyhow::Result<()> {
        let matches = self.sessions.with_request(&owner, |chat| {
            chat.transcript
                .transcript
                .retry_target()
                .is_some_and(|turn| turn.pending && turn.request.as_ref() == Some(&request))
        });
        if matches == Some(true) {
            match result {
                Ok(RetryOutcome::Accepted(receipt)) if receipt.matches(&request) => {
                    let ticket = RunTicket {
                        run_id: receipt.run.run_id,
                        chat_id: receipt.run.chat_id,
                        accepted_sequence: 0,
                    };
                    self.sessions.install_retry(&owner, ticket.clone())?;
                    let chat = self.sessions.get_mut(owner.tab).unwrap();
                    chat.transcript.transcript.bind_run(ticket)?;
                    chat.transcript.running = true;
                    chat.transcript.cancel_requested = false;
                    chat.transcript.status.clear();
                    self.subscribe(owner.tab)?;
                }
                result => {
                    let chat = self.sessions.get_mut(owner.tab).unwrap();
                    chat.transcript.transcript.update_failed_turn(|turn| {
                        turn.pending = false;
                        // A transport failure is ambiguous. Subsequent presses only
                        // check this receipt; they never dispatch a second request.
                        if matches!(
                            result,
                            Ok(RetryOutcome::Ineligible | RetryOutcome::Conflict)
                        ) {
                            turn.request = None;
                        }
                    });
                    terminal::action_toast(
                        self,
                        owner.tab,
                        FAILED,
                        theme::RED,
                        std::time::Instant::now(),
                    );
                }
            }
        }
        let _ = self.sessions.finish_request(&owner);
        Ok(())
    }
}

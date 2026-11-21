//! The latest failed turn can start a new run using the daemon's retry receipt.
use crate::{features::run_view, models::AppState, primitives::controls::Button};
use dioxus::prelude::*;
use kanto_client::connection::ClientError;
use kanto_contracts::runs::submissions::{RetryOutcome, RetryRequest};

const FAILURE: &str = "Couldn't retry.";

#[derive(Default)]
struct Attempt {
    pending: bool,
    accepted: bool,
    failure: bool,
    unconfirmed: Option<RetryRequest>,
}

impl Attempt {
    fn disabled(&self) -> bool {
        self.pending || self.accepted
    }

    fn begin(&mut self) -> bool {
        if self.disabled() {
            return false;
        }
        self.pending = true;
        self.failure = false;
        true
    }

    fn finish(&mut self, request: RetryRequest, result: Result<RetryOutcome, ClientError>) {
        self.pending = false;
        self.accepted =
            matches!(&result, Ok(RetryOutcome::Accepted(receipt)) if receipt.matches(&request));
        self.failure = !self.accepted;
        self.unconfirmed = match result {
            Ok(RetryOutcome::NotObserved) => Some(request),
            Err(error) if !error.definitely_rejected() => Some(request),
            _ => None,
        };
    }
}

/// The newest turn's saved notice takes precedence over a live observation.
pub(super) fn saved_failure(
    state: &AppState,
) -> Option<(
    usize,
    &kanto_contracts::conversations::transcript::FailedRunNotice,
)> {
    let chat = &state.chat;
    if chat.history.chat != chat.selected_chat as i64 {
        return None;
    }
    chat.messages
        .iter()
        .rev()
        .take_while(|message| message.role != super::MessageRole::User)
        .find_map(|message| {
            chat.history
                .failed_runs
                .get(&message.id)
                .map(|notice| (message.id, notice))
        })
}

pub(in crate::features::conversations) fn failed_run_id(state: &AppState) -> Option<&str> {
    let chat = &state.chat;
    if chat.selected_chat == 0
        || chat.loading_chat
        || chat.pending_run_chat_id.is_some()
        || chat.pending_submission.is_some()
        || chat.activity_run.is_some()
    {
        return None;
    }
    if let Some((_, notice)) = saved_failure(state) {
        return notice.retry_allowed.then_some(notice.run_id.as_str());
    }
    chat.live_failed_run
        .as_ref()
        .filter(|(id, _)| *id == chat.selected_chat as i64)
        .map(|(_, run_id)| run_id.as_str())
}

#[component]
pub(super) fn RetryTurn(mut app: Signal<AppState>, id: String) -> Element {
    let mut attempt = use_signal(Attempt::default);
    let disabled = attempt.read().disabled();
    let failure = attempt.read().failure;
    if attempt.read().accepted {
        return rsx! {};
    }
    rsx! {
        div { class: "transcript-failed-turn",
        p { role: "alert", if failure { "{FAILURE}" } else { "Couldn't finish." } }
        Button {
            r#type: "button", class: "transcript-retry", disabled, aria_busy: attempt.read().pending,
            onclick: move |_| {
                if failed_run_id(&app.peek()) != Some(id.as_str()) || !attempt.write().begin() { return; }
                let source = run_view::capture(app);
                let retained = attempt.peek().unconfirmed.clone();
                let read_only = retained.is_some();
                let request = retained.map(Ok).unwrap_or_else(|| {
                    let runtime = &source.identity().ok_or(ClientError::Unauthorized)?.runtime_id;
                    let reference = crate::platform::submission_identity::new_reference(runtime)
                        .map_err(|_| ClientError::InvalidRequest)?;
                    Ok::<_, ClientError>(RetryRequest {
                        runtime_id: reference.runtime_id, operation_id: reference.nonce,
                        chat_id: source.chat_id, source_run_id: id.clone(),
                    })
                });
                let Ok(request) = request else {
                    let mut state = attempt.write();
                    state.pending = false;
                    state.failure = true;
                    return;
                };
                let accepted_source = request.source_run_id.clone();
                spawn(async move {
                    let result = async {
                        source.revalidate().await?;
                        if failed_run_id(&app.peek()) != Some(request.source_run_id.as_str()) {
                            return Err(ClientError::StaleContext);
                        }
                        let endpoint = source.endpoint()?;
                        if read_only {
                            endpoint.retry_status(&request).await
                        } else {
                            endpoint.retry_run(&request).await
                        }
                    }.await;
                    if source.current() {
                        attempt.write().finish(request, result);
                        if attempt.peek().accepted {
                            if failed_run_id(&app.peek()) == Some(accepted_source.as_str()) {
                                let mut state = app.write();
                                state.chat.live_failed_run = None;
                                for notice in state.chat.history.failed_runs.values_mut() {
                                    if notice.run_id == accepted_source {
                                        notice.retry_allowed = false;
                                    }
                                }
                            }
                            super::super::run::resume_chat_run(app, source.chat_id);
                        }
                    }
                });
            },
            if attempt.read().pending {
                span { class: "activity-icon", super::codemode::LoaderIcon { size: 13 } }
            }
            span { "Try again" }
        }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_contracts::runs::{submissions::RetryReceipt, StartedAgentRun};

    fn request() -> RetryRequest {
        RetryRequest {
            chat_id: 1,
            runtime_id: "runtime".into(),
            source_run_id: "failed".into(),
            operation_id: "operation".into(),
        }
    }

    #[test]
    fn only_an_observed_live_failure_supplies_a_retry_id() {
        use crate::features::conversations::state::RunEnding;

        let mut state = AppState::default();
        state.chat.selected_chat = 7;
        state.chat.last_run_ending = Some((7, RunEnding::Failed));
        assert_eq!(
            failed_run_id(&state),
            None,
            "an ending or saved row is not an ID"
        );

        state.chat.live_failed_run = Some((7, "exact-live-run".into()));
        assert_eq!(failed_run_id(&state), Some("exact-live-run"));
        state.chat.pending_run_chat_id = Some(7);
        assert_eq!(failed_run_id(&state), None);
        state.chat.pending_run_chat_id = None;
        state.chat.selected_chat = 8;
        assert_eq!(failed_run_id(&state), None);
        crate::features::chat_sessions::state::clear_rendered(&mut state.chat);
        assert!(state.chat.live_failed_run.is_none());
    }

    #[test]
    fn retry_waits_for_its_own_fresh_receipt() {
        let mut state = Attempt::default();
        assert!(state.begin());
        assert!(state.disabled());
        assert!(!state.begin());
        let request = request();
        state.finish(
            request.clone(),
            Ok(RetryOutcome::Accepted(RetryReceipt {
                request,
                run: StartedAgentRun {
                    run_id: "fresh".into(),
                    chat_id: 1,
                    title: "Chat".into(),
                },
            })),
        );
        assert!(state.accepted && !state.pending && !state.failure);
    }

    #[test]
    fn retry_failure_is_quiet_and_unconfirmed_submission_is_only_observed() {
        let mut state = Attempt::default();
        state.begin();
        state.finish(request(), Err(ClientError::Offline));
        assert!(state.failure && !state.disabled());
        assert_eq!(FAILURE, "Couldn't retry.");
        assert_eq!(state.unconfirmed, Some(request()));
        state.begin();
        state.finish(request(), Ok(RetryOutcome::Ineligible));
        assert!(state.failure && !state.disabled());
        assert!(state.unconfirmed.is_none());
    }
}

//! Submission to the existing daemon-owned execution services; no client runner.
use crate::connection::ClientError;
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
use crate::connection::RunSubmissionConnection;
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
use crate::service::{ServiceConnection, Transport};
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
use kanto_contracts::runs::{ActiveAgentRun, AgentChatIntent, StartedAgentRun};
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
use serde_json::json;
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
mod questions;
#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
mod submissions;

impl<T: crate::service::Transport> crate::service::ServiceConnection<T> {
    pub async fn set_resume_at_reset(
        &self,
        run_id: &str,
        on: bool,
    ) -> Result<kanto_contracts::runs::UsageLimitResume, ClientError> {
        use crate::service::{Deadline, MAX_RESPONSE, UNARY_DEADLINE};
        let path = resume_path(run_id, "resume-at-reset")?;
        self.request_json(
            "PUT",
            &path,
            serde_json::json!({"on":on}),
            Deadline::Unary(UNARY_DEADLINE),
            MAX_RESPONSE,
        )
        .await
    }

    pub async fn resume_run(
        &self,
        run_id: &str,
        account_id: &str,
    ) -> Result<kanto_contracts::runs::StartedAgentRun, ClientError> {
        if account_id.is_empty() {
            return Err(ClientError::InvalidRequest);
        }
        let path = resume_path(run_id, "resume")?;
        self.json(&path, serde_json::json!({"account_id":account_id}))
            .await
    }
}

fn resume_path(run_id: &str, action: &str) -> Result<String, ClientError> {
    if run_id.is_empty()
        || run_id.len() > 128
        || !run_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(ClientError::InvalidRequest);
    }
    Ok(format!("/api/runs/{run_id}/{action}"))
}

/// The run list across chats, cut to a time window.
pub trait RunHistoryConnection {
    fn list_runs(
        &self,
        request: kanto_contracts::runs::history::RunListRequest,
    ) -> impl std::future::Future<Output = Result<kanto_contracts::runs::history::RunPage, ClientError>>;
}

impl<T: crate::service::Transport> RunHistoryConnection for crate::service::ServiceConnection<T> {
    async fn list_runs(
        &self,
        request: kanto_contracts::runs::history::RunListRequest,
    ) -> Result<kanto_contracts::runs::history::RunPage, ClientError> {
        if request.invalid().is_some() {
            return Err(ClientError::InvalidRequest);
        }
        let page: kanto_contracts::runs::history::RunPage = self
            .json("/api/runs/list", serde_json::json!({"request": request}))
            .await?;
        if page
            .runs
            .iter()
            .any(|run| run.run_id.is_empty() || run.created_at >= request.to)
            || page.next_before.is_some_and(|before| {
                before <= 0 || request.before.is_some_and(|asked| before >= asked)
            })
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(page)
    }
}

#[cfg(all(
    test,
    any(
        feature = "native-client",
        feature = "browser-client",
        feature = "iroh-client",
        feature = "in-process-client"
    )
))]
mod tests {
    use super::*;
    use crate::service::Body;
    use std::cell::RefCell;
    struct Fixture {
        response: serde_json::Value,
        requests: RefCell<Vec<(String, serde_json::Value)>>,
    }
    struct Bytes(Option<Vec<u8>>);
    impl Body for Bytes {
        async fn chunk(&mut self) -> Result<Option<Vec<u8>>, ClientError> {
            Ok(self.0.take())
        }
    }
    impl Transport for Fixture {
        type Body = Bytes;
        async fn post(
            &self,
            route: &str,
            body: serde_json::Value,
            deadline: crate::service::Deadline,
        ) -> Result<Bytes, ClientError> {
            assert!(matches!(deadline, crate::service::Deadline::Unary(_)));
            self.requests.borrow_mut().push((route.to_owned(), body));
            Ok(Bytes(Some(serde_json::to_vec(&self.response).unwrap())))
        }
    }
    fn request() -> AgentChatIntent {
        AgentChatIntent {
            codemode: None,
            project_directory_id: None,
            preferred_account_id: None,
            chat_id: 7,
            mode: kanto_contracts::runs::AgentRunMode::Build,
            access_scope: kanto_contracts::runs::access::AccessScope::WorkspaceWrite,
            prompt: "exact prompt 界".into(),
            model_selection: None,
            agent_id: Some("main".into()),
            bot_id: None,
            preferred_provider_id: Some("provider".into()),
            preferred_model_id: Some("model-fast".into()),
            speed_variant: None,
            thinking_variant: Some(kanto_contracts::providers::ThinkingVariant::High),
            attachment_ids: vec!["attachment".into()],
            worktree: None,
        }
    }
    #[tokio::test]
    async fn submission_preserves_pins_and_binds_success_and_errors_to_original_session() {
        use crate::connection::{ClientSession, ResourceContext};
        let fixture = ServiceConnection(Fixture {
            response: json!({"run_id":"run","chat_id":7,"title":"title"}),
            requests: RefCell::new(vec![]),
        });
        let context = ResourceContext {
            runtime_id: "runtime".into(),
            principal_id: "principal".into(),
            project_directory_id: None,
        };
        let first = ClientSession::new(fixture, context.clone());
        let reply = first.start_run(request()).await;
        let calls = first.connection().0.requests.borrow();
        assert_eq!(calls.len(), 1);
        assert_eq!(
            calls[0],
            (
                kanto_contracts::daemon::admission::START_RUN.to_owned(),
                json!({"request":request()})
            )
        );
        drop(calls);
        let returned = ClientSession::new((), context);
        assert_eq!(
            reply.into_current(&returned),
            Err(ClientError::StaleContext)
        );
        let mut invalid = request();
        invalid.prompt.clear();
        invalid.attachment_ids.clear();
        let error = first.start_run(invalid).await;
        assert_eq!(
            error.into_current(&returned),
            Err(ClientError::StaleContext)
        );
        assert_eq!(
            first.connection().0.requests.borrow().len(),
            1,
            "invalid input or stale publication must not resubmit"
        );
    }
    #[tokio::test]
    async fn attachment_only_submission_does_not_invent_a_prompt() {
        let client = ServiceConnection(Fixture {
            response: json!({"run_id":"run","chat_id":7,"title":"Files"}),
            requests: RefCell::new(vec![]),
        });
        let mut input = request();
        input.prompt.clear();
        client.start_run(input.clone()).await.unwrap();
        assert_eq!(client.0.requests.borrow()[0].1, json!({"request":input}));
        input.attachment_ids.clear();
        assert_eq!(
            client.start_run(input).await,
            Err(ClientError::InvalidRequest)
        );
        assert_eq!(client.0.requests.borrow().len(), 1);
    }

    #[tokio::test]
    async fn questions_answer_on_captured_transport_and_reject_mismatched_reply() {
        use kanto_contracts::runs::questions::{AnswerQuestion, PendingQuestion};
        let answer = AnswerQuestion {
            question_id: "q".into(),
            answers: vec![vec!["Green 雪".into()]],
        };
        let response = json!({"id":"q", "run_id":"run", "chat_id":7, "tool_call_id":"call", "created_at":1,
            "answered_at":2, "status":"answered", "questions":[], "answers":answer.answers});
        let client = ServiceConnection(Fixture {
            response: response.clone(),
            requests: RefCell::new(vec![]),
        });
        let actual = client.answer_question(answer.clone()).await.unwrap();
        assert_eq!(
            actual,
            serde_json::from_value::<PendingQuestion>(response.clone()).unwrap()
        );
        assert_eq!(
            client.0.requests.borrow()[0],
            (
                "/api/agent/run/question/answer".to_owned(),
                serde_json::to_value(&answer).unwrap()
            )
        );
        let mut response = response;
        response["id"] = json!("wrong-question");
        let client = ServiceConnection(Fixture {
            response,
            requests: RefCell::new(vec![]),
        });
        assert!(matches!(
            client.answer_question(answer).await,
            Err(ClientError::InvalidResponse)
        ));
    }

    #[tokio::test]
    async fn retry_observation_rejects_a_different_operation() {
        use kanto_contracts::{daemon::admission, runs::submissions::RetryRequest};
        let request = RetryRequest {
            runtime_id: "0".repeat(32),
            operation_id: "original-retry-123".into(),
            source_run_id: "old".into(),
            chat_id: 7,
        };
        let mut different = request.clone();
        different.operation_id = "different-retry-123".into();
        let client = ServiceConnection(Fixture {
            response: json!({"status":"accepted","receipt":{"request":different,
                "run":{"run_id":"new","chat_id":7,"title":"Chat"}}}),
            requests: RefCell::new(vec![]),
        });
        assert_eq!(
            client.retry_status(&request).await,
            Err(ClientError::InvalidResponse)
        );
        assert_eq!(
            client.0.requests.borrow().as_slice(),
            &[(admission::RETRY_STATUS.into(), json!({"request": request})),]
        );
    }

    #[tokio::test]
    async fn workers_use_the_selected_transport_and_reject_invalid_requests() {
        use crate::connection::RuntimeConnection;
        let client = ServiceConnection(Fixture {
            response: json!({"root_run_id":null,"workers":[],"more":false}),
            requests: RefCell::new(vec![]),
        });
        assert!(client.workers(7).await.unwrap().workers.is_empty());
        assert_eq!(
            client.0.requests.borrow()[0],
            ("/api/agent/workers".to_owned(), json!({"chat_id":7}))
        );
        assert_eq!(client.workers(0).await, Err(ClientError::InvalidRequest));
        assert_eq!(client.0.requests.borrow().len(), 1);
    }

    #[tokio::test]
    async fn run_history_sends_the_window_and_rejects_bad_requests_and_pages() {
        use kanto_contracts::runs::history::RunListRequest;
        let window = RunListRequest {
            from: 100,
            to: 200,
            before: None,
            limit: 50,
        };
        let run = |created_at: i64| {
            json!({"run_id":"run","chat_id":1,"parent_run_id":null,"kind":"chat","title":"t",
                "agent_id":null,"model":null,"project_id":null,"bot_id":null,
                "origin":{"type":"session"},"created_at":created_at,"settled_at":null,
                "status":"running","worker_count":0,"step":null,"report":null})
        };
        let client = ServiceConnection(Fixture {
            response: json!({"runs":[run(150)],"next_before":150}),
            requests: RefCell::new(vec![]),
        });
        let page = client.list_runs(window.clone()).await.unwrap();
        assert_eq!(page.runs.len(), 1);
        assert_eq!(page.next_before, Some(150));
        assert_eq!(
            client.0.requests.borrow()[0],
            (
                "/api/runs/list".to_owned(),
                json!({"request":{"from":100,"to":200,"before":null,"limit":50}})
            )
        );
        assert_eq!(
            client
                .list_runs(RunListRequest {
                    limit: 0,
                    ..window.clone()
                })
                .await,
            Err(ClientError::InvalidRequest)
        );
        assert_eq!(client.0.requests.borrow().len(), 1);
        for response in [
            json!({"runs":[run(250)],"next_before":null}),
            json!({"runs":[],"next_before":150}),
        ] {
            let client = ServiceConnection(Fixture {
                response,
                requests: RefCell::new(vec![]),
            });
            let asked = RunListRequest {
                before: Some(150),
                ..window.clone()
            };
            assert_eq!(
                client.list_runs(asked).await,
                Err(ClientError::InvalidResponse)
            );
        }
    }

    #[tokio::test]
    async fn original_submission_and_status_preserve_exact_identity_without_another_dispatch() {
        use kanto_contracts::runs::submissions::*;
        let reference = ComposerSubmissionReference {
            runtime_id: "a".repeat(32),
            nonce: "original-nonce-0001".into(),
        };
        let mut intent = request();
        intent.prompt = " 日本 e\u{301}\r\nlast\r▎\n".into();
        let draft = kanto_contracts::conversations::drafts::ComposerDraft {
            chat_id: 7,
            revision: 4,
            text: intent.prompt.clone(),
        };
        let submitted = SubmitComposerRun {
            reference: reference.clone(),
            intent,
            composer_draft: Some(draft),
        };
        let receipt = ComposerSubmissionReceipt {
            reference: reference.clone(),
            run: StartedAgentRun {
                run_id: "run".into(),
                chat_id: 7,
                title: "title".into(),
            },
            user_message_id: 9,
            accepted_at: 10,
            draft: ComposerDraftDisposition::Consumed {
                chat_id: 7,
                submitted_revision: 4,
                resulting_revision: 5,
            },
        };
        let admission = ComposerAdmission {
            receipt: receipt.clone(),
            startup: ComposerStartup::BoundaryFailed,
        };
        let client = ServiceConnection(Fixture {
            response: serde_json::to_value(&admission).unwrap(),
            requests: RefCell::new(vec![]),
        });
        assert_eq!(
            client
                .submit_original_composer(submitted.clone())
                .await
                .unwrap(),
            admission
        );
        assert_eq!(
            client.0.requests.borrow().as_slice(),
            &[(
                kanto_contracts::daemon::admission::SUBMIT_COMPOSER.to_owned(),
                json!({"submitted": &submitted})
            )]
        );
        let client = ServiceConnection(Fixture {
            response: serde_json::to_value(ComposerSubmissionStatus::NotObserved).unwrap(),
            requests: RefCell::new(vec![]),
        });
        assert_eq!(
            client
                .original_composer_status(reference.clone())
                .await
                .unwrap(),
            ComposerSubmissionStatus::NotObserved
        );
        assert_eq!(
            client.0.requests.borrow().as_slice(),
            &[(
                kanto_contracts::daemon::admission::COMPOSER_STATUS.to_owned(),
                json!({"reference": reference})
            )]
        );
        let mut wrong = receipt;
        wrong.reference.nonce = "different-nonce-01".into();
        let client = ServiceConnection(Fixture {
            response: serde_json::to_value(ComposerSubmissionStatus::Accepted(wrong)).unwrap(),
            requests: RefCell::new(vec![]),
        });
        assert_eq!(
            client.original_composer_status(submitted.reference).await,
            Err(ClientError::InvalidResponse)
        );
        assert_eq!(
            client.0.requests.borrow().len(),
            1,
            "malformed status never dispatches a fallback"
        );
    }

    #[tokio::test]
    async fn wrong_chat_and_invalid_snapshots_are_rejected() {
        for response in [
            json!({"run_id":"run","chat_id":8,"title":"wrong"}),
            json!({"run_id":"","chat_id":7,"title":"wrong"}),
        ] {
            let client = ServiceConnection(Fixture {
                response,
                requests: RefCell::new(vec![]),
            });
            assert_eq!(
                client.start_run(request()).await,
                Err(ClientError::InvalidResponse)
            );
        }
        let client = ServiceConnection(Fixture {
            response: json!({"run_id":"run","chat_id":8,"status":"running","mode":"build","snapshot_sequence":0,"transcript_message_id":0}),
            requests: RefCell::new(vec![]),
        });
        assert_eq!(
            client.active_run(7).await,
            Err(ClientError::InvalidResponse)
        );
    }
}

#[cfg(any(
    feature = "native-client",
    feature = "browser-client",
    feature = "iroh-client",
    feature = "in-process-client"
))]
impl<T: Transport> RunSubmissionConnection for ServiceConnection<T> {
    async fn submit_original_composer(
        &self,
        submitted: kanto_contracts::runs::submissions::SubmitComposerRun,
    ) -> Result<kanto_contracts::runs::submissions::ComposerAdmission, ClientError> {
        submissions::submit(self, submitted).await
    }
    async fn original_composer_status(
        &self,
        reference: kanto_contracts::runs::submissions::ComposerSubmissionReference,
    ) -> Result<kanto_contracts::runs::submissions::ComposerSubmissionStatus, ClientError> {
        submissions::status(self, reference).await
    }
    async fn start_run(&self, request: AgentChatIntent) -> Result<StartedAgentRun, ClientError> {
        if request.chat_id < 0
            || (request.prompt.trim().is_empty() && request.attachment_ids.is_empty())
        {
            return Err(ClientError::InvalidRequest);
        }
        let chat_id = request.chat_id;
        let started: StartedAgentRun = self
            .json(
                kanto_contracts::daemon::admission::START_RUN,
                json!({"request": request}),
            )
            .await
            .map_err(|error| match error {
                ClientError::Rejected(404) => ClientError::Incompatible,
                other => other,
            })?;
        if started.chat_id <= 0
            || (chat_id > 0 && started.chat_id != chat_id)
            || started.run_id.is_empty()
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(started)
    }
    async fn active_run(&self, chat_id: i64) -> Result<Option<ActiveAgentRun>, ClientError> {
        if chat_id <= 0 {
            return Err(ClientError::InvalidRequest);
        }
        let run: Option<ActiveAgentRun> = self
            .json("/api/agent/run/active", json!({"chat_id": chat_id}))
            .await?;
        if run.as_ref().is_some_and(|r| {
            r.chat_id != chat_id
                || r.run_id.is_empty()
                || r.snapshot_sequence < 0
                || r.replay_after < 0
                || r.replay_after > r.snapshot_sequence
                || r.transcript_message_id < 0
        }) {
            return Err(ClientError::InvalidResponse);
        }
        Ok(run)
    }
}

impl<T: crate::service::Transport> crate::service::ServiceConnection<T> {
    /// Dispatch once. Retain the request before dispatch so an unknown reply
    /// can be observed using the same identity, never by submitting again.
    pub async fn retry_run(
        &self,
        request: &kanto_contracts::runs::submissions::RetryRequest,
    ) -> Result<kanto_contracts::runs::submissions::RetryOutcome, ClientError> {
        use kanto_contracts::{daemon::admission::RETRY_RUN, runs::submissions::RetryOutcome};
        match self.call_retry(RETRY_RUN, request).await {
            Ok(RetryOutcome::NotObserved) => Err(ClientError::InvalidResponse),
            Ok(outcome) => Ok(outcome),
            Err(error) if !error.definitely_rejected() => match self.retry_status(request).await {
                Ok(outcome @ RetryOutcome::Accepted(_)) => Ok(outcome),
                _ => Err(error),
            },
            Err(error) => Err(error),
        }
    }

    pub async fn retry_status(
        &self,
        request: &kanto_contracts::runs::submissions::RetryRequest,
    ) -> Result<kanto_contracts::runs::submissions::RetryOutcome, ClientError> {
        self.call_retry(kanto_contracts::daemon::admission::RETRY_STATUS, request)
            .await
    }

    async fn call_retry(
        &self,
        path: &str,
        request: &kanto_contracts::runs::submissions::RetryRequest,
    ) -> Result<kanto_contracts::runs::submissions::RetryOutcome, ClientError> {
        use kanto_contracts::runs::submissions::RetryOutcome;
        if !request.is_valid() {
            return Err(ClientError::InvalidRequest);
        }
        let result: RetryOutcome = self
            .json(path, serde_json::json!({"request": request}))
            .await?;
        if matches!(&result, RetryOutcome::Accepted(receipt) if !receipt.matches(request)) {
            return Err(ClientError::InvalidResponse);
        }
        Ok(result)
    }
}

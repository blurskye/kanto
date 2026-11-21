//! Fake transport only. These fixtures never execute Git or touch a checkout.
use super::*;
mod operations;
use crate::{
    connection::ResourceContext,
    service::{Body, ServiceConnection, Transport},
};
use serde_json::{json, Value};
use std::cell::RefCell;

struct Fixture {
    response: Result<Value, ClientError>,
    calls: RefCell<Vec<(String, Value)>>,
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
        path: &str,
        body: Value,
        deadline: crate::service::Deadline,
    ) -> Result<Bytes, ClientError> {
        assert!(matches!(deadline, crate::service::Deadline::Unary(_)));
        self.calls.borrow_mut().push((path.to_owned(), body));
        self.response
            .clone()
            .map(|value| Bytes(Some(serde_json::to_vec(&value).unwrap())))
    }
}
fn context() -> ResourceContext {
    ResourceContext {
        runtime_id: "runtime".into(),
        principal_id: "principal".into(),
        project_directory_id: Some("project".into()),
    }
}
fn scope() -> GitScope {
    GitScope {
        runtime_id: "runtime".into(),
        project_directory_id: "project".into(),
        chat_id: Some(7),
    }
}
fn session(response: Result<Value, ClientError>) -> ClientSession<ServiceConnection<Fixture>> {
    ClientSession::new(
        ServiceConnection(Fixture {
            response,
            calls: RefCell::new(Vec::new()),
        }),
        context(),
    )
}
fn snapshot() -> GitSnapshot {
    GitSnapshot {
        scope: scope(),
        state: "broad-snapshot-state".into(),
        head: None,
        head_ref: None,
        head_tree: Vec::new(),
        index: Vec::new(),
        working: Vec::new(),
        status: String::new(),
        refs: Vec::new(),
        active_operations: Vec::new(),
        unsupported_operations: Vec::new(),
    }
}
fn preview() -> GitPreview {
    GitPreview {
        request_id: "captured-preview-0001".into(),
        scope: scope(),
        operation: GitOperation::SwitchBranch {
            branch: "topic".into(),
            object_id: "a".repeat(40),
        },
        expected_state: "full-preview-binding".into(),
        summary: "Switch to topic".into(),
        requires_confirmation: true,
        confirmation: "exact-operation-confirmation".into(),
        notices: Vec::new(),
    }
}
fn applied() -> GitApplyResult {
    GitApplyResult::Applied {
        previous_state: preview().expected_state,
        snapshot: snapshot(),
    }
}

#[tokio::test]
async fn apply_preserves_full_preview_binding_and_deliberate_confirmation() {
    for confirmed in [false, true] {
        let session = session(Ok(serde_json::to_value(applied()).unwrap()));
        let selected = GitSelection::new(Some(7));
        assert_eq!(
            session
                .apply_git(&selected, preview(), confirmed)
                .await
                .into_current(&session, &selected)
                .unwrap(),
            applied()
        );
        let expected = GitApplyRequest {
            request_id: preview().request_id,
            scope: scope(),
            operation: preview().operation,
            expected_state: preview().expected_state,
            confirmation: confirmed.then(|| preview().confirmation),
        };
        assert_eq!(
            *session.connection().0.calls.borrow(),
            vec![(
                "/api/projects/git/apply".to_owned(),
                json!({"request": expected})
            ),]
        );
    }
}

#[tokio::test]
async fn stale_preview_scope_is_rejected_without_an_effect() {
    for field in ["runtime", "project", "chat"] {
        let session = session(Ok(serde_json::to_value(applied()).unwrap()));
        let selected = GitSelection::new(Some(7));
        let mut request = preview();
        match field {
            "runtime" => request.scope.runtime_id = "another-runtime".into(),
            "project" => request.scope.project_directory_id = "another-project".into(),
            _ => request.scope.chat_id = Some(8),
        }
        assert_eq!(
            session
                .apply_git(&selected, request, true)
                .await
                .into_current(&session, &selected),
            Err(ClientError::StaleContext)
        );
        assert!(session.connection().0.calls.borrow().is_empty());
    }
}

#[tokio::test]
async fn apply_refuses_wrong_preview_acknowledgement_or_checkout_snapshot() {
    for field in ["binding", "runtime", "project", "chat"] {
        let mut result = applied();
        let GitApplyResult::Applied {
            previous_state,
            snapshot,
        } = &mut result
        else {
            unreachable!()
        };
        match field {
            "binding" => *previous_state = snapshot.state.clone(),
            "runtime" => snapshot.scope.runtime_id = "another-runtime".into(),
            "project" => snapshot.scope.project_directory_id = "another-project".into(),
            _ => snapshot.scope.chat_id = Some(8),
        }
        let session = session(Ok(serde_json::to_value(result).unwrap()));
        let selected = GitSelection::new(Some(7));
        assert_eq!(
            session
                .apply_git(&selected, preview(), true)
                .await
                .into_current(&session, &selected),
            Err(ClientError::InvalidResponse)
        );
        assert_eq!(session.connection().0.calls.borrow().len(), 1);
    }
}

#[tokio::test]
async fn uncertain_outcomes_and_transport_failures_are_not_retried() {
    let uncertain = GitApplyResult::Uncertain {
        message: "Effect acknowledgement lost; refresh before retrying".into(),
    };
    let session = session(Ok(serde_json::to_value(&uncertain).unwrap()));
    let selected = GitSelection::new(Some(7));
    assert_eq!(
        session
            .apply_git(&selected, preview(), true)
            .await
            .into_current(&session, &selected)
            .unwrap(),
        uncertain
    );
    assert_eq!(session.connection().0.calls.borrow().len(), 1);
    for error in [
        ClientError::Forbidden,
        ClientError::Conflict,
        ClientError::Offline,
    ] {
        let session = self::session(Err(error.clone()));
        assert_eq!(
            session
                .apply_git(&selected, preview(), true)
                .await
                .into_current(&session, &selected),
            Err(error)
        );
        assert_eq!(session.connection().0.calls.borrow().len(), 1);
    }
}

#[tokio::test]
async fn mutation_replies_keep_both_session_and_chat_selection_epochs() {
    let selected = GitSelection::new(Some(7));
    let original = session(Ok(serde_json::to_value(applied()).unwrap()));
    let reply = original.apply_git(&selected, preview(), true).await;
    let returned = GitSelection::new(Some(7));
    assert_eq!(
        reply.into_current(&original, &returned),
        Err(ClientError::StaleContext)
    );
    let reply = original.apply_git(&selected, preview(), true).await;
    let returned_session = session(Ok(Value::Null));
    assert_eq!(
        reply.into_current(&returned_session, &selected),
        Err(ClientError::StaleContext)
    );
    assert_eq!(
        original.connection().0.calls.borrow().len(),
        2,
        "only the two explicit intents were sent"
    );
}

#[test]
fn no_repository_is_only_a_context_reply_for_the_requested_folder() {
    let original = scope();
    let result = GitQueryResult::NoRepository {
        scope: original.clone(),
    };
    let wire = serde_json::to_string(&result).unwrap();
    let decoded = serde_json::from_str(&wire).unwrap();
    assert!(super::validate_query_reply(&original, &GitQuery::Context, &decoded).is_ok());
    assert!(super::validate_query_reply(&original, &GitQuery::Snapshot, &decoded).is_err());
    let mut other = original.clone();
    other.project_directory_id.push('x');
    assert!(super::validate_query_reply(&other, &GitQuery::Context, &decoded).is_err());
}

#[tokio::test]
async fn query_and_preview_use_exact_routes_and_observed_state() {
    let selected = GitSelection::new(Some(7));
    let result = GitQueryResult::Snapshot(snapshot());
    let session = session(Ok(serde_json::to_value(&result).unwrap()));
    assert_eq!(
        session
            .query_git(&selected, GitQuery::Snapshot, Some("observed-state".into()))
            .await
            .into_current(&session, &selected)
            .unwrap(),
        result
    );
    assert_eq!(
        *session.connection().0.calls.borrow(),
        vec![(
            "/api/projects/git/query".to_owned(),
            json!({"request": GitQueryRequest {
                scope: scope(), query: GitQuery::Snapshot, expected_state: Some("observed-state".into()),
            }})
        ),]
    );
    let session = self::session(Ok(serde_json::to_value(preview()).unwrap()));
    assert_eq!(
        session
            .preview_git(&selected, preview().operation)
            .await
            .into_current(&session, &selected)
            .unwrap(),
        preview()
    );
    assert_eq!(
        *session.connection().0.calls.borrow(),
        vec![(
            "/api/projects/git/preview".to_owned(),
            json!({"request": GitPreviewRequest { scope: scope(), operation: preview().operation }})
        ),]
    );
}

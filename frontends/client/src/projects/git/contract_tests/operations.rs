use super::*;
fn record() -> GitOperationRecord {
    GitOperationRecord {
        sequence: 3,
        request_id: preview().request_id,
        scope: scope(),
        principal_id: context().principal_id,
        operation: preview().operation,
        preview_fingerprint: preview().expected_state,
        summary: preview().summary,
        state: GitOperationState::Succeeded,
        message: "effect settled; snapshot unavailable".into(),
        admitted_at: 1,
        updated_at: 2,
    }
}
#[tokio::test]
async fn explicit_resubmission_reuses_the_captured_identity_without_an_automatic_retry() {
    let selected = GitSelection::new(Some(7));
    let session = session(Err(ClientError::Offline));
    let retained = preview();
    for _ in 0..2 {
        assert_eq!(
            session
                .apply_git(&selected, retained.clone(), true)
                .await
                .into_current(&session, &selected),
            Err(ClientError::Offline)
        );
    }
    let calls = session.connection().0.calls.borrow();
    assert_eq!(
        calls.len(),
        2,
        "one transport call per explicit submission, no hidden retry"
    );
    assert_eq!(calls[0], calls[1]);
    assert_eq!(calls[0].1["request"]["request_id"], retained.request_id);
}
#[tokio::test]
async fn missing_identity_is_not_replaced_with_a_random_retry() {
    let selected = GitSelection::new(Some(7));
    let session = session(Ok(Value::Null));
    let mut retained = preview();
    retained.request_id.clear();
    assert_eq!(
        session
            .apply_git(&selected, retained, true)
            .await
            .into_current(&session, &selected),
        Err(ClientError::InvalidRequest)
    );
    assert!(session.connection().0.calls.borrow().is_empty());
}
#[tokio::test]
async fn durable_apply_fact_must_match_scope_principal_request_preview_and_intent() {
    let selected = GitSelection::new(Some(7));
    let record = record();
    let session = session(Ok(serde_json::to_value(GitApplyResult::Recorded {
        operation: record.clone(),
    })
    .unwrap()));
    assert!(matches!(
        session
            .apply_git(&selected, preview(), true)
            .await
            .into_current(&session, &selected)
            .unwrap(),
        GitApplyResult::Recorded { .. }
    ));
    for n in 0..5 {
        let mut changed = record.clone();
        match n {
            0 => changed.request_id.push('x'),
            1 => changed.principal_id.push('x'),
            2 => changed.preview_fingerprint.push('x'),
            3 => {
                changed.operation = GitOperation::AddWorktree {
                    branch: "other".into(),
                    commit: "b".repeat(40),
                }
            }
            _ => changed.scope.chat_id = None,
        }
        let session = super::session(Ok(serde_json::to_value(GitApplyResult::Recorded {
            operation: changed,
        })
        .unwrap()));
        assert_eq!(
            session
                .apply_git(&selected, preview(), true)
                .await
                .into_current(&session, &selected),
            Err(ClientError::InvalidResponse)
        );
    }
}
#[tokio::test]
async fn lookup_is_scoped_read_only_and_retains_session_epochs() {
    let selected = GitSelection::new(Some(7));
    let record = record();
    let query = GitQuery::Operations(GitOperationsQuery::Get {
        request_id: record.request_id.clone(),
    });
    let result = GitQueryResult::Operations(GitOperationsResult::Record {
        scope: scope(),
        request_id: record.request_id.clone(),
        record: Some(record),
    });
    let session = session(Ok(serde_json::to_value(&result).unwrap()));
    let late = session.query_git(&selected, query.clone(), None).await;
    assert_eq!(
        late.into_current(&session, &GitSelection::new(Some(7))),
        Err(ClientError::StaleContext)
    );
    assert_eq!(
        session
            .query_git(&selected, query.clone(), Some("not-a-journal-guard".into()))
            .await
            .into_current(&session, &selected),
        Err(ClientError::InvalidRequest)
    );
    assert_eq!(session.connection().0.calls.borrow().len(), 1);
    assert_eq!(
        session.connection().0.calls.borrow()[0],
        (
            "/api/projects/git/query".to_owned(),
            json!({"request":GitQueryRequest { scope: scope(), query, expected_state: None }})
        )
    );
}

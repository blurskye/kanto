//! Regression checks at the durable history and worker-query boundaries.
use crate::storage::db::{queries, test_support::Fixture};
use kanto_contracts::providers::{
    catalog::ModelProtocol,
    wire::{ChatMessage, ChatRole, NativeReplay},
};

#[tokio::test]
async fn native_selection_is_checked_before_writes_and_forks_export_canonical_history() {
    for protocol in [
        ModelProtocol::AnthropicMessages,
        ModelProtocol::OpenAiResponses,
    ] {
        let f = Fixture::sqlite().await;
        let db = &f.database;
        let chat = queries::conversations::create_chat(db, "source")
            .await
            .unwrap();
        let directory = std::path::Path::new("/fixture-runtime");
        let mut answer = ChatMessage::text(ChatRole::Assistant, "Canonical answer");
        answer.native = Some(NativeReplay {
            checkpoint: None,
            scope: super::coordinator::cache_identity(
                &directory.to_string_lossy(),
                "owner",
                "account",
                chat,
            ),
            model_id: "old-model".into(),
            endpoint: "/messages".into(),
            protocol,
            items: vec![serde_json::json!({"private":"source-only"})],
        });
        super::coordinator::persist_message(db, chat, "assistant", &answer.content, Some(&answer))
            .await
            .unwrap();
        let mut request = super::context::AdmittedRunRequest::from_intent(
            super::admission::original_authority::tests::intent(),
        );
        request.chat_id = chat;
        request.execution_principal = Some("owner".into());
        request.preferred_account_id = Some("account".into());
        request.preferred_model_id = Some("old-model".into());
        let mut tx = db.write_transaction().await.unwrap();
        super::context::require_replay_selection_in(&mut tx, &request, directory)
            .await
            .unwrap();
        request.preferred_model_id = Some("new-model".into());
        assert!(
            super::context::require_replay_selection_in(&mut tx, &request, directory)
                .await
                .is_err()
        );
        tx.rollback().await.unwrap();
        let source = queries::conversations::load_chat(db, chat).await.unwrap();
        assert_eq!(source.len(), 1);
        let fork = crate::conversations::forks::fork_chat(db, chat, source[0].id)
            .await
            .unwrap();
        let copied = queries::conversations::load_chat(db, fork.id)
            .await
            .unwrap();
        let portable: ChatMessage =
            serde_json::from_str(copied[0].provider_payload_json.as_deref().unwrap()).unwrap();
        assert_eq!(portable.content, answer.content);
        assert!(portable.native.is_none());
        assert_eq!(
            queries::conversations::load_chat(db, chat).await.unwrap()[0].provider_payload_json,
            source[0].provider_payload_json
        );
        request.chat_id = fork.id;
        let mut tx = db.transaction().await.unwrap();
        super::context::require_replay_selection_in(&mut tx, &request, directory)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn an_interrupted_announcement_has_an_unknown_closure_but_no_protocol_result() {
    for error in ["Cancelled by owner", "Transport failure"] {
        let f = Fixture::sqlite().await;
        let db = &f.database;
        queries::runs::submissions::fixture::insert_agent_run(db, "interrupted", 1, "{}")
            .await
            .unwrap();
        super::events::append_event(
            db,
            "interrupted",
            &kanto_contracts::runs::AgentEvent::ToolStarted {
                call_id: "partial-call".into(),
                name: "file_patch".into(),
                target: None,
                presentation_json: None,
            },
        )
        .await
        .unwrap();
        super::events::persist_unfinished_tools(db, 1, "interrupted", error)
            .await
            .unwrap();
        let rows = queries::conversations::load_chat(db, 1).await.unwrap();
        let result = rows
            .iter()
            .find(|r| r.tool_name.as_deref() == Some("file_patch"))
            .unwrap();
        assert!(result.provider_payload_json.is_none());
        assert_eq!(result.tool_success, None);
        assert!(super::events::events_after(db, "interrupted", 0)
            .await
            .unwrap()
            .iter()
            .any(|(_, event)| matches!(
                event,
                kanto_contracts::runs::AgentEvent::ToolResult {
                    outcome: Some(kanto_contracts::runs::ToolOutcome::Unknown),
                    ..
                }
            )));
    }
}

#[tokio::test]
async fn live_workers_cannot_hide_abandoned_workers_and_listing_pages_active_first() {
    let f = Fixture::sqlite().await;
    let db = &f.database;
    queries::runs::submissions::fixture::insert_agent_run(db, "root", 1, "{}")
        .await
        .unwrap();
    let mut live = Vec::new();
    for index in 0..257 {
        let id = format!("worker-{index}");
        queries::runs::submissions::fixture::insert_agent_run(db, &id, 1, "{}")
            .await
            .unwrap();
        sqlx::query(
            "update agent_runs set parent_run_id='root',root_run_id='root',depth=1 where id=$1",
        )
        .bind(&id)
        .execute(db.sqlite_pool().unwrap())
        .await
        .unwrap();
        let mut tx = db.write_transaction().await.unwrap();
        queries::runs::root_reports::expect_in(&mut tx, &id, 1)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        if index < 256 {
            live.push(id);
        }
    }
    assert_eq!(
        queries::runs::root_reports::unfinished_workers(db, 256, &live)
            .await
            .unwrap(),
        vec!["worker-256"]
    );
    sqlx::query(
        "update agent_runs set lifecycle_status='completed' where id<>'root' and id<>'worker-256'",
    )
    .execute(db.sqlite_pool().unwrap())
    .await
    .unwrap();
    let first = queries::runs::workers::descendants(db, "root", 32, 0)
        .await
        .unwrap();
    assert_eq!(first[0].run_id, "worker-256");
    assert_eq!(first[0].total, 257);
    let mut ids = std::collections::HashSet::new();
    for offset in (0..257).step_by(32) {
        for row in queries::runs::workers::descendants(db, "root", 32, offset)
            .await
            .unwrap()
        {
            assert!(ids.insert(row.run_id));
        }
    }
    assert_eq!(ids.len(), 257);
}

#[tokio::test]
async fn stopping_a_continued_worker_includes_earlier_children_but_not_siblings() {
    let f = Fixture::sqlite().await;
    let db = &f.database;
    for run in ["root", "first", "continued", "grandchild", "sibling"] {
        queries::runs::submissions::fixture::insert_agent_run(db, run, 1, "{}")
            .await
            .unwrap();
    }
    sqlx::query("update agent_runs set parent_run_id=case when id='grandchild' then 'first' else 'root' end,previous_run_id=case when id='continued' then 'first' end where id<>'root'").execute(db.sqlite_pool().unwrap()).await.unwrap();
    let runs = queries::runs::cancellation::linked_agent_runs(db, "continued")
        .await
        .unwrap();
    assert_eq!(runs.len(), 3);
    for expected in ["first", "continued", "grandchild"] {
        assert!(runs.iter().any(|r| r == expected));
    }
}

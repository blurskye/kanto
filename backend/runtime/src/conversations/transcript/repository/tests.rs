use super::content;
use crate::storage::installed::DurableStore;
use crate::{identity::Principal, storage::db::Database};
use kanto_contracts::conversations::transcript::*;

#[tokio::test]
async fn compaction_markers_are_public_metadata_not_private_context() {
    let store = DurableStore::connect("sqlite::memory:").await.unwrap();
    let pool = store.database.sqlite_pool().expect("sqlite fixture");
    sqlx::query("insert into users(id,username,role,enabled,created_at,updated_at) values('owner','owner','admin',true,1,1)").execute(pool).await.unwrap();
    let session = store.identity().issue_session("owner", 1).await.unwrap();
    let owner = store
        .identity()
        .authenticate(&session.token, 2)
        .await
        .unwrap()
        .unwrap();
    let chat = store.create_chat("compaction markers").await.unwrap();
    crate::conversations::inspection::record(
        &store.database,
        chat,
        "System prompt",
        "system",
        "PRIVATE-BASELINE",
    )
    .await
    .unwrap();
    for mode in ["Harness", "Native"] {
        crate::conversations::inspection::record_at(
            &store.database,
            chat,
            &format!("Compaction · {mode}"),
            "continuation context",
            "PRIVATE-CONTINUATION",
            Some(0),
        )
        .await
        .unwrap();
    }
    sqlx::query("insert into messages(chat_id,role,content,provider_payload_json) values($1,'runtime_compaction','','{\"encrypted_content\":\"PRIVATE-REPLAY\"}')").bind(chat).execute(pool).await.unwrap();
    let page = page(
        &store.database,
        &owner,
        &TranscriptRequest {
            chat_id: chat,
            before: None,
            through: i64::MAX,
            limit: 20,
        },
    )
    .await
    .unwrap();
    assert_eq!(page.entries.len(), 2);
    for entry in &page.entries {
        assert_eq!(entry.message.role, "compaction");
        assert!(entry.message.content.is_empty());
        assert_eq!(entry.content_chars, 0);
        assert!(entry.message.provider_payload_json.is_none());
        assert!(entry.message.tool_presentation_json.is_none());
        assert!(!entry.presentation_deferred);
        assert!(content(
            &store.database,
            &owner,
            &ContentRequest {
                chat_id: chat,
                message_id: entry.message.id,
                offset: 0
            }
        )
        .await
        .unwrap()
        .is_none());
    }
    assert!(!serde_json::to_string(&page).unwrap().contains("PRIVATE"));
}

#[tokio::test]
async fn search_result_records_survive_raw_text_paging_and_historical_recovery() {
    use kanto_contracts::tools::{ToolPresentation, ToolPresentationKind};
    let store = DurableStore::connect("sqlite::memory:").await.unwrap();
    let pool = store.database.sqlite_pool().expect("sqlite fixture");
    sqlx::query("insert into users(id,username,role,enabled,created_at,updated_at) values('owner','owner','admin',true,1,1)").execute(pool).await.unwrap();
    let token = store.identity().issue_session("owner", 1).await.unwrap();
    let owner = store
        .identity()
        .authenticate(&token.token, 2)
        .await
        .unwrap()
        .unwrap();
    let chat = store.create_chat("Search results").await.unwrap();
    let other = store.create_chat("Other chat").await.unwrap();
    let output = format!(
        "Search results for: rust\n\n{}",
        (1..=20)
            .map(|n| format!(
                "{n}. Returned title {n}\n   URL: https://example.com/result/{n}\n   {}",
                "actual excerpt ".repeat(40)
            ))
            .collect::<Vec<_>>()
            .join("\n\n")
    );
    let records = (1..=20).map(|n|serde_json::json!({"title":format!("Returned title {n}"),"url":format!("https://example.com/result/{n}"),"snippet":"actual excerpt"})).collect::<Vec<_>>();
    for historical in [true, false] {
        let raw = serde_json::to_string(&ToolPresentation {
            kind: ToolPresentationKind::Search,
            title: "Search".into(),
            sources: (!historical).then(|| crate::providers::tool_sources::from_results(&records)),
            ..Default::default()
        })
        .unwrap();
        let id:i64 = sqlx::query_scalar("insert into messages(chat_id,role,content,tool_name,tool_success,tool_presentation_json,provider_payload_json) values($1,'tool',$2,'openai__web_search',1,$3,'{\"private\":\"never-project\"}') returning id").bind(chat).bind(&output).bind(&raw).fetch_one(pool).await.unwrap();
        let page = page(
            &store.database,
            &owner,
            &TranscriptRequest {
                chat_id: chat,
                before: None,
                through: id,
                limit: 20,
            },
        )
        .await
        .unwrap();
        let entry = page
            .entries
            .iter()
            .find(|entry| entry.message.id == id)
            .unwrap();
        assert_eq!(entry.message.content.chars().count(), 4096);
        assert!(!entry
            .message
            .content
            .contains("https://example.com/result/20"));
        let preview: ToolPresentation =
            serde_json::from_str(entry.message.tool_presentation_json.as_ref().unwrap()).unwrap();
        let sources = preview.sources.unwrap();
        assert_eq!(
            sources.links.len(),
            20,
            "All result records are independent of raw text chunks"
        );
        assert_eq!(sources.links[19].url, "https://example.com/result/20");
        assert!(!sources.more);
        assert!(entry.message.provider_payload_json.is_none());
        assert!(super::presentation(&store.database, &owner, other, id)
            .await
            .unwrap()
            .is_none());
        let stored: String =
            sqlx::query_scalar("select tool_presentation_json from messages where id=$1")
                .bind(id)
                .fetch_one(pool)
                .await
                .unwrap();
        assert_eq!(stored, raw, "Historical recovery does not rewrite data");
    }
}

#[tokio::test]
async fn historical_write_content_is_recovered_bounded_without_rewriting_history() {
    let store = DurableStore::connect("sqlite::memory:").await.unwrap();
    let pool = store.database.sqlite_pool().expect("sqlite fixture");
    sqlx::query("insert into users(id,username,role,enabled,created_at,updated_at) values('owner','owner','admin',true,1,1)").execute(pool).await.unwrap();
    let token = store.identity().issue_session("owner", 1).await.unwrap();
    let owner = store
        .identity()
        .authenticate(&token.token, 2)
        .await
        .unwrap()
        .unwrap();
    let chat = store.create_chat("Recovered").await.unwrap();
    let written = "captured file\n".repeat(2000);
    let native=serde_json::json!({"tool_calls":[{"id":"original","name":"write_file","arguments":{"path":"original.txt","content":written}}],"private":"must-not-be-projected"}).to_string();
    sqlx::query("insert into messages(chat_id,role,content,provider_payload_json) values($1,'assistant','',$2)").bind(chat).bind(native).execute(pool).await.unwrap();
    let raw = serde_json::to_string(&kanto_contracts::tools::ToolPresentation {
        kind: kanto_contracts::tools::ToolPresentationKind::Write,
        target: Some("original.txt".into()),
        preview_omitted: Some("Old preview failure".into()),
        ..Default::default()
    })
    .unwrap();
    let id:i64=sqlx::query_scalar("insert into messages(chat_id,role,content,tool_name,tool_target,tool_success,provider_payload_json,tool_presentation_json) values($1,'tool','Wrote file','write_file','original.txt',1,'{\"tool_call_id\":\"original\"}',$2) returning id").bind(chat).bind(&raw).fetch_one(pool).await.unwrap();
    let page = page(
        &store.database,
        &owner,
        &TranscriptRequest {
            chat_id: chat,
            before: None,
            through: i64::MAX,
            limit: 20,
        },
    )
    .await
    .unwrap();
    let entry = page.entries.iter().find(|e| e.message.id == id).unwrap();
    assert!(entry.message.tool_presentation_json.is_none() && entry.presentation_deferred);
    assert!(entry.message.provider_payload_json.is_none());
    let restored = super::presentation(&store.database, &owner, chat, id)
        .await
        .unwrap()
        .unwrap();
    assert!(!restored.contains("must-not-be-projected"));
    let restored: kanto_contracts::tools::ToolPresentation =
        serde_json::from_str(&restored).unwrap();
    assert_eq!(restored.after.as_deref(), Some(written.as_str()));
    assert!(
        restored.before.is_none(),
        "An unknown before state is not an empty file"
    );
    let stored: String =
        sqlx::query_scalar("select tool_presentation_json from messages where id=$1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(stored, raw, "Recovery is read-only");
    sqlx::query("update messages set tool_target='different.txt' where id=$1")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(
        super::presentation(&store.database, &owner, chat, id)
            .await
            .unwrap()
            .unwrap(),
        raw,
        "Do not borrow another file's content"
    );
    sqlx::query("update messages set tool_target='original.txt' where id=$1")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("update messages set provider_payload_json=json_set(provider_payload_json,'$.tool_calls',json_array(json_extract(provider_payload_json,'$.tool_calls[0]'),json_extract(provider_payload_json,'$.tool_calls[0]'))) where chat_id=$1 and role='assistant'").bind(chat).execute(pool).await.unwrap();
    assert_eq!(
        super::presentation(&store.database, &owner, chat, id)
            .await
            .unwrap()
            .unwrap(),
        raw,
        "Ambiguous duplicate call IDs cannot invent a preview"
    );
}

#[tokio::test]
async fn keyset_pages_slice_large_unicode_bodies_and_exclude_native_history() {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    let store = DurableStore::from_test_database(
        Database::from_sqlite_pool(pool.clone()),
        std::path::PathBuf::new(),
    );
    store.migrate().await.unwrap();
    sqlx::query("insert into users(id,username,role,enabled,created_at,updated_at) values('owner','owner','admin',true,1,1),('reader','reader','user',true,1,1)").execute(&pool).await.unwrap();
    let token = store.identity().issue_session("owner", 1).await.unwrap();
    let owner = store
        .identity()
        .authenticate(&token.token, 2)
        .await
        .unwrap()
        .unwrap();
    let chat = store.create_chat("paged").await.unwrap();
    let other = store.create_chat("other").await.unwrap();
    let text = "🦀日é\n".repeat(5000);
    let presentation = "x".repeat(32_000);
    for _ in 0..53 {
        sqlx::query("insert into messages(chat_id,role,content,provider_payload_json,tool_presentation_json) values($1,'tool',$2,'{\"tool_call_id\":\"call-safe\",\"private\":\"private-provider-history\"}',$3)").bind(chat).bind(&text).bind(&presentation).execute(&pool).await.unwrap();
    }
    sqlx::query("insert into messages(chat_id,role,content) values($1,'provider_context','must not leave server')").bind(chat).execute(&pool).await.unwrap();
    let mut request = TranscriptRequest {
        chat_id: chat,
        before: None,
        through: i64::MAX,
        limit: PAGE_SIZE,
    };
    let first = page(&store.database, &owner, &request).await.unwrap();
    assert_eq!(first.entries.len(), 20);
    for e in &first.entries {
        assert_eq!(e.message.content.chars().count(), 4096);
        assert_eq!(e.content_chars, 20_000);
        assert!(e.message.provider_payload_json.is_none());
        assert_eq!(e.tool_call_id.as_deref(), Some("call-safe"));
        assert!(e.message.tool_presentation_json.is_none());
        assert!(e.presentation_deferred);
    }
    let id = first.entries[0].message.id;
    let mut rebuilt = String::new();
    for offset in (0..20_000).step_by(4096) {
        rebuilt += &content(
            &store.database,
            &owner,
            &ContentRequest {
                chat_id: chat,
                message_id: id,
                offset,
            },
        )
        .await
        .unwrap()
        .unwrap()
        .text;
    }
    assert_eq!(rebuilt, text);
    assert!(content(
        &store.database,
        &owner,
        &ContentRequest {
            chat_id: other,
            message_id: id,
            offset: 0
        }
    )
    .await
    .unwrap()
    .is_none());
    assert!(content(
        &store.database,
        &owner,
        &ContentRequest {
            chat_id: chat,
            message_id: 54,
            offset: 0
        }
    )
    .await
    .unwrap()
    .is_none());
    assert_eq!(
        super::presentation(&store.database, &owner, chat, id)
            .await
            .unwrap(),
        Some(presentation)
    );
    let mut ids = Vec::new();
    loop {
        let result = page(&store.database, &owner, &request).await.unwrap();
        ids.extend(result.entries.iter().map(|e| e.message.id));
        if result.next_before.is_none() {
            break;
        }
        request.before = result.next_before;
    }
    assert_eq!(ids.len(), 53);
    assert_eq!(
        ids.iter().collect::<std::collections::BTreeSet<_>>().len(),
        53
    );
    let snapshot = page(
        &store.database,
        &owner,
        &TranscriptRequest {
            through: 10,
            before: None,
            ..request.clone()
        },
    )
    .await
    .unwrap();
    assert_eq!(snapshot.entries.len(), 10);
    let token = store.identity().issue_session("reader", 1).await.unwrap();
    let reader = store
        .identity()
        .authenticate(&token.token, 2)
        .await
        .unwrap()
        .unwrap();
    assert!(page(&store.database, &reader, &request).await.is_err());
    assert!(page(
        &store.database,
        &owner,
        &TranscriptRequest {
            limit: 21,
            ..request
        }
    )
    .await
    .is_err());
}

#[tokio::test]
async fn only_the_current_ordinary_failure_has_a_retry_notice() {
    use crate::runs::{
        admission::{original_authority::tests::fixture, retry},
        lifecycle::{self, TerminalStatus},
    };
    use kanto_contracts::runs::{
        submissions::{RetryOutcome, RetryRequest},
        RunStop,
    };

    let f = fixture().await;
    let context = f.context();
    let db = context.database;
    let owner = f.caller.principal();
    let source = f.queue("retry-history-failed").await;
    let request = TranscriptRequest {
        chat_id: source.chat_id,
        before: None,
        through: i64::MAX,
        limit: PAGE_SIZE,
    };
    assert!(
        lifecycle::settle(db, &source.run_id, TerminalStatus::Failed, Some("Failed."))
            .await
            .unwrap()
    );
    let saved = page(db, owner, &request).await.unwrap();
    assert_eq!(
        saved
            .entries
            .iter()
            .filter(|entry| entry.failed_run.is_some())
            .count(),
        1
    );
    let error = saved.entries.last().unwrap();
    assert_eq!(error.message.role, "error");
    assert_eq!(
        error.failed_run,
        Some(FailedRunNotice {
            run_id: source.run_id.clone(),
            retry_allowed: true,
        })
    );
    let runtime = "1".repeat(32);
    let retry_request = RetryRequest {
        runtime_id: runtime.clone(),
        chat_id: source.chat_id,
        source_run_id: source.run_id.clone(),
        operation_id: "retry-from-history-01".into(),
    };
    assert!(matches!(
        retry::admit(&context, owner, &runtime, retry_request)
            .await
            .unwrap(),
        RetryOutcome::Accepted(_)
    ));
    let saved = page(db, owner, &request).await.unwrap();
    assert!(saved
        .entries
        .iter()
        .all(|entry| entry.message.id != error.message.id));
    assert_eq!(
        saved
            .entries
            .iter()
            .filter(|entry| entry.message.role == "user")
            .count(),
        1
    );
    let failed = crate::storage::db::queries::attention::failed_roots(db, owner.user_id(), 0, 20)
        .await
        .unwrap();
    assert!(failed.iter().all(|run| run.run_id != source.run_id));

    let stop = RunStop::UsageLimit {
        provider: "fixture".into(),
        account_id: "fixture-account".into(),
        account_label: "Fixture".into(),
        model: "fixture-model".into(),
        resets_at: None,
    };
    for (label, terminal, quota) in [
        ("cancelled", Some(TerminalStatus::Cancelled), None),
        ("usage-limit", Some(TerminalStatus::Failed), Some(&stop)),
        ("running", None, None),
    ] {
        let run = f.queue(label).await;
        assert!(lifecycle::mark_running(db, &run.run_id).await.unwrap());
        if let Some(status) = terminal {
            assert!(lifecycle::settle_with_stop(
                db,
                &run.run_id,
                status,
                Some("Stopped."),
                None,
                quota
            )
            .await
            .unwrap());
        }
        let request = TranscriptRequest {
            chat_id: run.chat_id,
            ..request.clone()
        };
        let saved = page(db, owner, &request).await.unwrap();
        assert!(!saved.entries.is_empty(), "{label}");
        assert!(
            saved.entries.iter().all(|entry| entry.failed_run.is_none()),
            "{label}"
        );
        assert_eq!(
            saved
                .entries
                .iter()
                .any(|entry| entry.usage_limit.is_some()),
            quota.is_some(),
            "{label}"
        );
    }
    f.close().await;
}

async fn page(
    db: &Database,
    principal: &Principal,
    request: &TranscriptRequest,
) -> anyhow::Result<TranscriptPage> {
    let project = if request.before.is_none() {
        Some(crate::projects::selection::for_chat(db, principal.user_id(), request.chat_id).await?)
    } else {
        None
    };
    super::page(db, principal, request, project).await
}

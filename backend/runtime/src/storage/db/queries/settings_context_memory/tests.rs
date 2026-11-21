use super::*;
use crate::{
    credentials::store::CredentialStore, identity::Principal, memory::service::MemoryService,
};
use kanto_contracts::memory::{
    MemoryKind, MemoryMode, MemoryScope, MemorySettings, RememberMemoryRequest,
};

// The administrator, chats and project ownership the memory queries read. Chats 7
// and 8 are in projects 10 and 20, both owned by "owner".
async fn fixture() -> Database {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    for q in [
        "create table canonical_schema_migrations(version integer primary key,name text not null,applied_at integer not null)",
        "create table users(id text primary key,role text,enabled boolean)",
        "insert into users values('owner','admin',1),('other','admin',1)",
        "create table projects(id integer primary key)",
        "create table project_owners(project_id integer,principal_id text)",
        "create table bots(id integer primary key,principal_id text)",
        "create table chats(id integer primary key,project_id integer)",
        "create table chat_bots(chat_id integer,bot_id text,position integer)",
        "create table task_executions(run_id text,principal_id text)",
        "create table agent_runs(id text,root_run_id text,chat_id integer,previous_run_id text)",
        "insert into projects values(10),(20)",
        "insert into project_owners values(10,'owner'),(20,'owner')",
        "insert into chats values(7,10),(8,20)",
    ] {
        sqlx::query(q).execute(db.pool()).await.unwrap();
    }
    crate::storage::db::queries::memory::migrate_memory(&db)
        .await
        .unwrap();
    db
}

fn principal() -> Principal {
    Principal::verified("owner".into(), "admin".into())
}

fn snapshot(revision: i64, mode: MemoryMode) -> MemorySettingsSnapshot {
    MemorySettingsSnapshot {
        revision,
        settings: MemorySettings {
            mode,
            ..Default::default()
        },
    }
}

#[tokio::test]
async fn revision_compare_and_swap_refuses_a_stale_save() {
    let db = fixture().await;
    let initial = settings(&db, "owner").await.unwrap();
    assert_eq!(initial.revision, 0);
    assert_eq!(initial.settings.mode, MemoryMode::Off);
    let saved = save_settings(&db, "owner", &snapshot(0, MemoryMode::Direct))
        .await
        .unwrap();
    assert_eq!(saved.revision, 1);
    assert!(
        save_settings(&db, "owner", &snapshot(0, MemoryMode::Agent))
            .await
            .is_err(),
        "a save based on revision 0 is stale once revision 1 exists"
    );
    assert_eq!(
        settings(&db, "owner").await.unwrap().settings.mode,
        MemoryMode::Direct
    );
}

#[tokio::test]
async fn captured_policy_is_not_revived_by_a_round_trip_to_the_same_settings() {
    let db = fixture().await;
    let direct = save_settings(&db, "owner", &snapshot(0, MemoryMode::Direct))
        .await
        .unwrap();
    let mut tx = db.write_transaction().await.unwrap();
    let captured = capture_for_admission(&mut tx, "owner", 7)
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    let off = save_settings(&db, "owner", &snapshot(direct.revision, MemoryMode::Off))
        .await
        .unwrap();
    save_settings(
        &db,
        "owner",
        &MemorySettingsSnapshot {
            revision: off.revision,
            settings: captured.settings.clone(),
        },
    )
    .await
    .unwrap();
    // The settings are equal again, but the revision moved on, so the run's captured
    // snapshot is still refused.
    let mut tx = db.write_transaction().await.unwrap();
    assert!(require_captured_settings(&mut tx, &captured).await.is_err());
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn inspection_pages_stay_inside_the_chat_scope() {
    let db = fixture().await;
    let root = std::env::temp_dir().join(format!("kanto-settings-scope-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    let credential_store = CredentialStore::open_in(&root).unwrap();
    let principal = principal();
    let first_chat =
        MemoryService::for_principal(&db, &root, &credential_store, &principal, Some(7))
            .await
            .unwrap();
    let revision = first_chat.settings_snapshot().await.unwrap().revision;
    first_chat
        .save_settings_snapshot(snapshot(revision, MemoryMode::Direct))
        .await
        .unwrap();
    for (chat, title, scope) in [
        (7, "Project ten", MemoryScope::Project),
        (8, "Project twenty", MemoryScope::Project),
        (7, "This chat", MemoryScope::Session),
        (7, "Everyone", MemoryScope::User),
    ] {
        MemoryService::for_principal(&db, &root, &credential_store, &principal, Some(chat))
            .await
            .unwrap()
            .remember(RememberMemoryRequest {
                chat_id: chat,
                title: title.into(),
                folder: String::new(),
                kind: MemoryKind::Fact,
                when: None,
                content: title.into(),
                pinned: false,
                scope: Some(scope),
                mutation_id: format!("scope-{title}"),
                call_id: None,
                provenance: Some("user".into()),
            })
            .await
            .unwrap();
    }
    let first = inspect(&db, "owner", 7, "", None, 1).await.unwrap();
    assert_eq!(first.records.len(), 1);
    assert!(first.more, "a page of one reports that more records follow");
    let after = first.records[0].id.clone();
    let rest = inspect(&db, "owner", 7, "", Some(&after), 10)
        .await
        .unwrap();
    let mut titles = first
        .records
        .iter()
        .chain(rest.records.iter())
        .map(|record| record.title.as_str())
        .collect::<Vec<_>>();
    titles.sort_unstable();
    assert_eq!(titles, ["Everyone", "Project ten", "This chat"]);
    let none = inspect(&db, "owner", 0, "", None, 10).await.unwrap();
    let titles = none
        .records
        .iter()
        .map(|record| record.title.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        titles,
        ["Everyone"],
        "no chat shows only the user's own memories"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn embedding_setup_is_single_flight_and_recovery_never_replays() {
    let db = fixture().await;
    let descriptor = kanto_contracts::memory::LOCAL_MINILM_ID;
    let saved = save_settings(
        &db,
        "owner",
        &MemorySettingsSnapshot {
            revision: 0,
            settings: MemorySettings {
                mode: MemoryMode::Direct,
                embedding_descriptor: Some(descriptor.into()),
                ..Default::default()
            },
        },
    )
    .await
    .unwrap();
    let refused = claim_initialization(&db, "owner", "stale-op", saved.revision - 1, descriptor)
        .await
        .unwrap_err();
    assert!(refused.is::<EmbeddingRevisionConflict>());
    assert!(initialization(&db, "owner", "stale-op").await.is_err());
    assert!(
        claim_initialization(&db, "owner", "op-1", saved.revision, descriptor)
            .await
            .unwrap()
    );
    assert!(
        !claim_initialization(&db, "owner", "op-1", saved.revision, descriptor)
            .await
            .unwrap(),
        "the same operation identity is observed, not claimed twice"
    );
    start_initialization(&db, "owner", "op-1").await.unwrap();
    assert_eq!(recover_initializations(&db).await.unwrap(), 1);
    assert_eq!(
        initialization(&db, "owner", "op-1").await.unwrap().state,
        kanto_contracts::memory::EmbeddingInitializationState::Failed
    );
    assert!(
        claim_initialization(&db, "owner", "op-2", saved.revision, descriptor)
            .await
            .unwrap(),
        "a restart ends the interrupted attempt, so a new explicit initialization can start"
    );
}

// A task owned by another administrator keeps its worker's chat closed to this
// administrator after the task is continued, because the continuation's attempt
// is linked back through previous_run_id.
#[tokio::test]
async fn a_continued_task_keeps_its_worker_chat_closed() {
    let db = fixture().await;
    for q in [
        "insert into agent_runs(id,root_run_id,chat_id) values('task-1',null,7)",
        "insert into agent_runs(id,root_run_id,chat_id) values('worker','task-1',8)",
        "insert into task_executions values('task-1','other')",
    ] {
        sqlx::query(q).execute(db.pool()).await.unwrap();
    }
    let mut tx = db.write_transaction().await.unwrap();
    assert!(authorize(&mut tx, "owner", Some(8)).await.is_err());
    tx.commit().await.unwrap();
    for q in [
        "insert into agent_runs(id,root_run_id,chat_id,previous_run_id) values('task-2',null,7,'task-1')",
        "update task_executions set run_id='task-2' where run_id='task-1'",
    ] {
        sqlx::query(q).execute(db.pool()).await.unwrap();
    }
    let mut tx = db.write_transaction().await.unwrap();
    assert!(authorize(&mut tx, "owner", Some(8)).await.is_err());
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn unrelated_setting_save_does_not_duplicate_an_indexed_revision() {
    let db = fixture().await;
    let mut value = snapshot(0, MemoryMode::Direct);
    value.settings.embedding_descriptor = Some("local-test".into());
    value = save_settings(&db, "owner", &value).await.unwrap();
    sqlx::query("insert into memory_versions(id,version,scope_kind,scope_id,owner_id,title,kind,content,lifecycle,provenance_json,sources_json) values('indexed',1,'user',0,'owner','Title','fact','Content','active','\"fixture\"','[]')").execute(db.pool()).await.unwrap();
    sqlx::query("insert into embedding_jobs(id,memory_id,memory_version,embedding_space,action,state) values('emb_indexed','indexed',1,'local-test','upsert','committed')").execute(db.pool()).await.unwrap();
    value.settings.context_budget_tokens += 1;
    save_settings(&db, "owner", &value).await.unwrap();
    let count: i64 = sqlx::query_scalar(
        "select count(*) from embedding_jobs where memory_id='indexed' and action='upsert'",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(count, 1);
    value = settings(&db, "owner").await.unwrap();
    value.settings.embedding_descriptor = Some("another-space".into());
    save_settings(&db, "owner", &value).await.unwrap();
    let count: i64 = sqlx::query_scalar(
        "select count(*) from embedding_jobs where memory_id='indexed' and action='upsert'",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(count, 2, "a genuinely new space still needs indexing");
}

#[tokio::test]
async fn inspection_and_tool_search_use_the_same_unicode_case_matching() {
    let db = fixture().await;
    for (index, (upper, lower)) in [("ЦВЕТ", "цвет"), ("ΑΘΉΝΑ", "αθήνα"), ("ÉCOLE", "école")]
        .into_iter()
        .enumerate()
    {
        for field in ["title", "content"] {
            let id = format!("{index}-{field}");
            sqlx::query("insert into memory_versions(id,version,scope_kind,scope_id,owner_id,title,kind,content,lifecycle,provenance_json,sources_json) values($1,1,'user',0,'owner',$2,'fact',$3,'active','\"fixture\"','[]')")
                .bind(&id).bind(if field == "title" { upper } else { "" }).bind(if field == "content" { upper } else { "" }).execute(db.pool()).await.unwrap();
        }
        let page = inspect(&db, "owner", 7, lower, None, 10).await.unwrap();
        assert_eq!(page.records.len(), 2, "inspection: {lower}");
        let results = records::search_visible(&db, "owner", 7, lower, None, 10, false)
            .await
            .unwrap();
        assert_eq!(results.len(), 2, "tool search: {lower}");
    }
}

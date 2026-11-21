use super::*;

#[tokio::test]
async fn mutation_replies_are_bounded_and_recent_retries_still_match() {
    let db = fixture().await;
    let mut tx = db.write_transaction().await.unwrap();
    for n in 0..150 {
        record_mutation(&mut tx, "owner", &format!("save-{n}"), "intent", &[])
            .await
            .unwrap();
    }
    let count: i64 =
        sqlx::query_scalar("select count(*) from hook_mutations where principal_id='owner'")
            .fetch_one(&mut **tx.transaction_mut())
            .await
            .unwrap();
    assert_eq!(count, 128);
    assert_eq!(
        mutation(&mut tx, "owner", "save-149", "intent")
            .await
            .unwrap(),
        Some(vec![])
    );
    assert!(mutation(&mut tx, "owner", "save-149", "different")
        .await
        .is_err());
    assert!(mutation(&mut tx, "owner", "save-0", "intent")
        .await
        .unwrap()
        .is_none());
    tx.commit().await.unwrap();
}

pub(crate) async fn fixture() -> Database {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    for sql in [
        "create table users(id text primary key,enabled integer,role text)",
        "create table workspaces(id text primary key,principal_id text)",
        "create table bots(id text primary key,principal_id text)",
        "create table agent_runs(id text primary key,root_run_id text)",
        "create table run_original_authority_bindings(run_id text primary key,principal_id text,bot_id text)",
        "insert into users values('owner',1,'admin'),('other',1,'admin')",
        "insert into workspaces values('directory','owner')",
        "insert into bots values('bot','owner')",
        "create table preserved(id text primary key,text_bytes blob,memory_enabled integer)",
        "insert into preserved values('seed',cast('日本'||char(13)||char(10)||'é'||char(10) as blob),0)",
    ] { sqlx::query(sql).execute(database.pool()).await.unwrap(); }
    crate::storage::db::migrations::hooks::migrate(&database)
        .await
        .unwrap();
    database
}
pub(crate) async fn attach_work_budget(database: &Database, run: &str, limit: i64) {
    crate::storage::db::test_support::seed_task(database, 1, "accepted-hook-work").await;
    crate::storage::db::test_support::attach_task_execution(
        database,
        1,
        "accepted-hook-work",
        run,
        1,
    )
    .await;
    sqlx::query("update task_executions set tool_limit=$1 where task_id=1")
        .bind(limit)
        .execute(database.pool())
        .await
        .unwrap();
}
pub(crate) async fn used_budget(database: &Database) -> i64 {
    sqlx::query_scalar("select tool_used from task_executions where task_id=1")
        .fetch_one(database.pool())
        .await
        .unwrap()
}
pub(crate) async fn saved(database: &Database, id: &str, enabled: bool) -> HookDefinition {
    let principal = crate::identity::Principal::verified("owner".into(), "admin".into());
    let value = crate::hooks::save(
        database,
        &principal,
        HookSaveRequest {
            id: id.into(),
            expected_revision: 0,
            mutation_id: format!("save-{id}"),
            draft: crate::hooks::tests::draft(HookEventKind::BeforeRun),
        },
    )
    .await
    .unwrap();
    if enabled {
        crate::hooks::enable(
            database,
            &principal,
            HookEnableRequest {
                id: id.into(),
                expected_revision: 1,
                mutation_id: format!("enable-{id}"),
                enabled: true,
            },
            &crate::hooks::HookInstallation {
                events: vec![HookEventKind::BeforeRun],
                ..Default::default()
            },
        )
        .await
        .unwrap()
    } else {
        value
    }
}
#[tokio::test]
async fn additive_repeat_migration_disabled_new_cas_and_current_revoke() {
    let database = fixture().await;
    let principal = crate::identity::Principal::verified("owner".into(), "admin".into());
    let value = saved(&database, "hook", false).await;
    assert!(!value.enabled);
    crate::storage::db::migrations::hooks::migrate(&database)
        .await
        .unwrap();
    let bytes: (Vec<u8>, bool) =
        sqlx::query_as("select text_bytes,memory_enabled from preserved where id='seed'")
            .fetch_one(database.pool())
            .await
            .unwrap();
    assert_eq!(bytes.0, "日本\r\né\n".as_bytes());
    assert!(!bytes.1);
    let request = HookSaveRequest {
        id: "hook".into(),
        expected_revision: 1,
        mutation_id: "next".into(),
        draft: value.draft.clone(),
    };
    let first = crate::hooks::save(&database, &principal, request.clone())
        .await
        .unwrap();
    assert_eq!(first.revision, 2);
    assert_eq!(
        crate::hooks::save(&database, &principal, request.clone())
            .await
            .unwrap(),
        first
    );
    let mut stale = request.clone();
    stale.mutation_id = "stale".into();
    assert!(crate::hooks::save(&database, &principal, stale)
        .await
        .is_err());
    let mut reused = request;
    reused.draft.name = "different".into();
    assert!(crate::hooks::save(&database, &principal, reused)
        .await
        .is_err());
    sqlx::query("update users set enabled=0 where id='owner'")
        .execute(database.pool())
        .await
        .unwrap();
    assert!(crate::hooks::list(&database, &principal).await.is_err());
}
#[tokio::test]
async fn disable_enable_a_b_a_revokes_the_captured_activation_but_config_edit_is_frozen() {
    let database = fixture().await;
    let principal = crate::identity::Principal::verified("owner".into(), "admin".into());
    let value = saved(&database, "hook", true).await;
    let mut tx = database.write_transaction().await.unwrap();
    let capture = capture(
        &mut tx,
        "owner",
        "capture",
        Some("run".into()),
        Some("directory".into()),
        None,
        vec![],
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let mut draft = value.draft;
    draft.name = "New name".into();
    crate::hooks::save(
        &database,
        &principal,
        HookSaveRequest {
            id: "hook".into(),
            expected_revision: 2,
            mutation_id: "edit".into(),
            draft,
        },
    )
    .await
    .unwrap();
    assert!(active(&database, "owner", &capture.hooks[0], false)
        .await
        .unwrap());
    assert_eq!(capture.hooks[0].definition.draft.name, "Fixture hook");
    let installation = crate::hooks::HookInstallation {
        events: vec![HookEventKind::BeforeRun],
        ..Default::default()
    };
    crate::hooks::enable(
        &database,
        &principal,
        HookEnableRequest {
            id: "hook".into(),
            expected_revision: 3,
            mutation_id: "off".into(),
            enabled: false,
        },
        &installation,
    )
    .await
    .unwrap();
    crate::hooks::enable(
        &database,
        &principal,
        HookEnableRequest {
            id: "hook".into(),
            expected_revision: 4,
            mutation_id: "on".into(),
            enabled: true,
        },
        &installation,
    )
    .await
    .unwrap();
    assert!(!active(&database, "owner", &capture.hooks[0], false)
        .await
        .unwrap());
}
#[tokio::test]
async fn imported_batch_rolls_back_on_foreign_project_and_duplicates_remain_disabled() {
    let database = fixture().await;
    let principal = crate::identity::Principal::verified("owner".into(), "admin".into());
    let mut first = crate::hooks::tests::draft(HookEventKind::BeforeRun);
    let mut second = first.clone();
    second.scope = HookScope::Bot {
        bot_id: "foreign-bot".into(),
    };
    let request = |id: &str, draft| HookSaveRequest {
        id: id.into(),
        expected_revision: 0,
        mutation_id: format!("import-{id}"),
        draft,
    };
    assert!(crate::hooks::import(
        &database,
        &principal,
        HookImportRequest {
            definitions: vec![request("one", first.clone()), request("two", second)]
        }
    )
    .await
    .is_err());
    assert!(list(&database, "owner").await.unwrap().is_empty());
    first.order = -1;
    let rows = crate::hooks::import(
        &database,
        &principal,
        HookImportRequest {
            definitions: vec![request("one", first)],
        },
    )
    .await
    .unwrap();
    assert!(!rows[0].enabled);
    let duplicate = crate::hooks::duplicate(
        &database,
        &principal,
        HookDuplicateRequest {
            source_id: "one".into(),
            expected_revision: 1,
            new_id: "copy".into(),
            mutation_id: "copy-mutation".into(),
        },
    )
    .await
    .unwrap();
    assert!(!duplicate.enabled);
    assert!(list(&database, "other").await.unwrap().is_empty());
}

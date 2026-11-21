//! Disposable SQLite fixtures for runtime tests.
//!
//! Fixtures are in-memory or temporary-file SQLite databases owned by this
//! process; they never connect to an existing database or user state. Fixture
//! SQL and raw driver access stay in this module so a later opaque
//! `Database`/`Transaction` change adapts one test-support owner instead of
//! scattering driver access through test files.

use crate::storage::db::Database;
use std::path::PathBuf;

/// Whether a provider request body is the app's own chat-title request, which
/// fixtures that count model calls do not count.
pub(crate) fn is_title_request(input: &serde_json::Value) -> bool {
    input["messages"]
        .as_array()
        .and_then(|messages| messages.iter().rev().find(|m| m["role"] == "user"))
        .and_then(|m| m["content"].as_str())
        .is_some_and(|content| content.starts_with("Write a title"))
}

pub(crate) struct TestDirectory(PathBuf);
impl TestDirectory {
    pub(crate) fn new() -> Self {
        let root = temp_root();
        std::fs::create_dir_all(&root).unwrap();
        Self(root)
    }
}
impl std::ops::Deref for TestDirectory {
    type Target = std::path::Path;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) struct Fixture {
    pub(crate) database: Database,
    pub(crate) root: PathBuf,
    _directory: std::sync::Arc<TestDirectory>,
}

impl Fixture {
    pub(crate) async fn sqlite() -> Self {
        Self::open(true).await
    }

    pub(crate) fn directory(&self) -> std::sync::Arc<TestDirectory> {
        self._directory.clone()
    }

    /// An empty disposable database without the partial runtime fixture
    /// schema. Canonical migration fixtures use this so the real migration
    /// chain owns the schema.
    pub(crate) async fn canonical() -> Self {
        Self::open(false).await
    }

    async fn open(fixture_schema: bool) -> Self {
        let directory = TestDirectory::new();
        let root = directory.to_path_buf();
        // File-backed SQLite: shared-cache in-memory pools can reject the
        // concurrent read/write races these fixtures exercise.
        let url = format!("sqlite://{}", root.join("fixture.sqlite3").display());
        let database = Database::connect(&url).await.unwrap_or_else(|error| {
            panic!("fixture database '{url}' could not be opened: {error:#}")
        });
        if fixture_schema {
            schema(&database).await;
        }
        Self {
            database,
            root,
            _directory: std::sync::Arc::new(directory),
        }
    }
}

#[tokio::test]
async fn fixture_directory_is_removed_on_drop_and_unwind() {
    let fixture = Fixture::sqlite().await;
    let root = fixture.root.clone();
    fixture.database.pool().close().await;
    drop(fixture);
    assert!(!root.exists());
    let fixture = Fixture::sqlite().await;
    let root = fixture.root.clone();
    fixture.database.pool().close().await;
    assert!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _fixture = fixture;
            panic!("fixture unwind");
        }))
        .is_err()
    );
    assert!(!root.exists());
}

fn temp_root() -> PathBuf {
    std::env::temp_dir().join(format!(
        "kanto-sqlite-fixture-{:032x}",
        rand::random::<u128>()
    ))
}

/// Actual installed schema on an owned disposable database. No routes, saved
/// limits, active hooks, grants or model overrides are invented by the fixture.
async fn schema(database: &Database) {
    crate::storage::db::migrations::canonical::migrate(database)
        .await
        .unwrap();
    execute(
        database,
        "insert into chats(id,title) values(1,'fixture') on conflict(id) do nothing",
    )
    .await
    .unwrap();
}

/// Run one fixture statement. Literal SQL only; no production SQL lives here.
pub(crate) async fn execute(database: &Database, statement: &'static str) -> anyhow::Result<()> {
    sqlx::query(statement).execute(database.pool()).await?;
    Ok(())
}

pub(crate) async fn seed_user(database: &Database, id: &str) {
    sqlx::query("insert into users(id,username,role,enabled,created_at,updated_at) values($1,$1,'admin',true,0,0) on conflict(id) do nothing")
        .bind(id)
        .execute(database.pool())
        .await
        .unwrap();
}

pub(crate) async fn seed_task(database: &Database, id: i64, title: &str) {
    sqlx::query("insert into tasks(id,title) values($1,$2)")
        .bind(id)
        .bind(title)
        .execute(database.pool())
        .await
        .unwrap();
}

/// Attach an executable task to a run so terminal settlement must commit the
/// task result in the same transaction. `execution_chat_id` is unique per
/// execution, so callers seed a dedicated chat row for each attached task.
pub(crate) async fn attach_task_execution(
    database: &Database,
    task_id: i64,
    operation_id: &str,
    run_id: &str,
    execution_chat_id: i64,
) {
    let statement = "insert into task_executions(task_id,principal_id,operation_id,intent_hash,objective,criteria_json,caller_chat_id,bot_id,run_id,limits_json,model_limit,tool_limit,worker_limit,deadline,chat_id) values($1,'owner',$2,'hash','objective','[]',null,null,$3,'{}',1,1,1,4102444800,$4)";
    sqlx::query(statement)
        .bind(task_id)
        .bind(operation_id)
        .bind(run_id)
        .bind(execution_chat_id)
        .execute(database.pool())
        .await
        .unwrap();
}

pub(crate) async fn seed_chat(database: &Database, id: i64) {
    let query = "insert into chats(id,title) values($1,'fixture') on conflict(id) do nothing";
    sqlx::query(query)
        .bind(id)
        .execute(database.pool())
        .await
        .unwrap();
}

/// Make the task-result insert fail so a terminal settlement must roll back
/// the whole transaction, including the lifecycle write and events.
pub(crate) async fn reject_task_results(database: &Database) {
    sqlx::query("create trigger reject_result before insert on task_results begin select raise(abort,'fixture rejection'); end")
        .execute(database.pool())
        .await
        .unwrap();
}

pub(crate) async fn task_result(
    database: &Database,
    task_id: i64,
    run_id: &str,
) -> Option<(String, i64)> {
    let query = "select status,committed_at from task_results where task_id=$1 and run_id=$2";
    sqlx::query_as(query)
        .bind(task_id)
        .bind(run_id)
        .fetch_optional(database.pool())
        .await
        .unwrap()
}

pub(crate) async fn task_result_count(database: &Database, run_id: &str) -> i64 {
    let query = "select count(*) from task_results where run_id=$1";
    sqlx::query_scalar(query)
        .bind(run_id)
        .fetch_one(database.pool())
        .await
        .unwrap()
}

/// Raw stored legacy `status` column; production code derives it from
/// `lifecycle_status`, and this read exists only to prove that derivation.
pub(crate) async fn legacy_status(database: &Database, run_id: &str) -> Option<String> {
    let query = "select status from agent_runs where id=$1";
    sqlx::query_scalar(query)
        .bind(run_id)
        .fetch_optional(database.pool())
        .await
        .unwrap()
}

pub(crate) async fn force_legacy_status(database: &Database, run_id: &str, value: &str) {
    let query = "update agent_runs set status=$2 where id=$1";
    sqlx::query(query)
        .bind(run_id)
        .bind(value)
        .execute(database.pool())
        .await
        .unwrap();
}

pub(crate) async fn force_lifecycle_status(database: &Database, run_id: &str, value: &str) {
    let query = "update agent_runs set lifecycle_status=$2 where id=$1";
    sqlx::query(query)
        .bind(run_id)
        .bind(value)
        .execute(database.pool())
        .await
        .unwrap();
}

#[tokio::test]
async fn execution_fixture_has_real_settings_schema_without_fabricated_defaults() {
    let fixture = Fixture::sqlite().await;
    let database = &fixture.database;
    let migrations: Vec<(i64, String)> = sqlx::query_as(
        "select version,name from canonical_schema_migrations where version in (24,25) order by version",
    )
    .fetch_all(database.pool())
    .await
    .unwrap();
    assert_eq!(
        migrations,
        vec![
            (24, "model_settings".into()),
            (25, "chat_access_scope".into())
        ]
    );
    let settings: i64 = sqlx::query_scalar("select count(*) from model_settings")
        .fetch_one(database.pool())
        .await
        .unwrap();
    assert_eq!(
        settings, 0,
        "the schema must not invent saved model defaults"
    );
    assert!(
        crate::storage::db::queries::conversations::load_chat_runtime(database, 1)
            .await
            .unwrap()
            .is_none(),
        "the fixture must not invent an access/model choice"
    );
    let legacy = r#"{"chat_id":1,"prompt":"legacy","execution_principal":"owner"}"#;
    crate::storage::db::queries::runs::submissions::fixture::insert_agent_run(
        database,
        "legacy-fixture",
        1,
        legacy,
    )
    .await
    .unwrap();
    let stored = crate::storage::db::queries::runs::agent_run_execution(database, "legacy-fixture")
        .await
        .unwrap()
        .unwrap()
        .1;
    assert_eq!(stored, legacy);
    let request =
        crate::runs::context::AdmittedRunRequest::decode_stored_snapshot(&stored).unwrap();
    assert_eq!(request.access_scope(), None);
    assert!(crate::runs::service::incomplete_snapshot_reason(&request).is_some());
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn seed_attachment(
    database: &Database,
    id: &str,
    name: &str,
    content_type: &str,
    original_size: i64,
    inline: &[u8],
    backend: &str,
    object_key: &str,
    stored_size: i64,
) -> anyhow::Result<()> {
    let q = "insert into attachments(id,name,content_type,original_size,compressed_data,storage_backend,object_key,compression,compressed_size) values($1,$2,$3,$4,$5,$6,$7,'zstd',$8) on conflict(id) do update set name=excluded.name,content_type=excluded.content_type,storage_backend=excluded.storage_backend,object_key=excluded.object_key,compression=excluded.compression,compressed_size=excluded.compressed_size";
    {
        let pool = database.pool();
        sqlx::query(q)
            .bind(id)
            .bind(name)
            .bind(content_type)
            .bind(original_size)
            .bind(inline)
            .bind(backend)
            .bind(object_key)
            .bind(stored_size)
            .execute(pool)
            .await?;
    }
    Ok(())
}

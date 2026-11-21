use super::*;
fn temporary_credential_store(
    name: &str,
) -> (
    std::path::PathBuf,
    crate::credentials::store::CredentialStore,
) {
    let root = std::env::temp_dir().join(format!(
        "kanto-installed-{name}-{:032x}",
        rand::random::<u128>()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let credential_store = crate::credentials::store::CredentialStore::open_in(&root).unwrap();
    (root, credential_store)
}

// Environment overrides belong only to the child, never parallel readers.
fn run_database_environment_fixture(test: &str) -> bool {
    if std::env::var("KANTO_INSTALLED_ENV_FIXTURE").as_deref() == Ok(test) {
        return false;
    }
    let before = std::env::var_os("KANTO_DATABASE_URL");
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .env("KANTO_INSTALLED_ENV_FIXTURE", test)
        .env(
            "KANTO_DATABASE_URL",
            "postgres://owner:supersecret@environment/initial",
        )
        .status()
        .expect("spawn database environment fixture");
    assert_eq!(std::env::var_os("KANTO_DATABASE_URL"), before);
    assert!(status.success(), "database environment fixture failed");
    true
}

// Markers of a dedicated working-directory fixture child. The child test
// process is started with `current_dir(working)` before exec, so relative
// paths resolve against a real process cwd without any in-process
// `set_current_dir` visible to the parallel test threads.
#[cfg(unix)]
const CWD_FIXTURE_WORKING: &str = "KANTO_INSTALLED_CWD_WORKING";
#[cfg(unix)]
const CWD_FIXTURE_CONFIG: &str = "KANTO_INSTALLED_CWD_CONFIG";

// Re-runs one test in an owned child process with `working` as its cwd.
// The parent creates the directories first; the child creates its fixture
// state and assertions, so no other test can observe the relative
// resolution or the fixture files.
#[cfg(unix)]
fn run_cwd_fixture(test: &str, working: &Path, config: Option<&Path>) {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", test, "--nocapture"])
        .current_dir(working)
        .env(CWD_FIXTURE_WORKING, working)
        .env_remove("KANTO_DATABASE_URL")
        .env_remove("KANTO_STORAGE_KIND");
    if let Some(config) = config {
        command.env(CWD_FIXTURE_CONFIG, config);
    }
    let status = command
        .status()
        .expect("spawn the isolated working-directory fixture");
    assert!(status.success(), "isolated cwd fixture {test} failed");
}

// A raw temporary root for fixtures that must write configuration files
// exactly as recorded instead of going through the validating store.
fn temporary_root(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "kanto-installed-{tag}-{:032x}",
        rand::random::<u128>()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

// Writes a live `bootstrap.json` with exactly the given rows, without
// opening the validating store, so a fixture can record an unsupported
// family the way it was found on disk.

// A legacy `bootstrap.sqlite3` with exactly the given rows, created
// without opening the validating bootstrap path.

#[cfg(unix)]
fn file_alias(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[tokio::test]
async fn legacy_credential_references_are_preserved_and_never_used_as_secrets() {
    let (root, credential_store) = temporary_credential_store("legacy-reference");
    let store = DurableStore::connect("sqlite::memory:").await.unwrap();
    let pool = store.database.sqlite_pool().expect("sqlite fixture");
    sqlx::query("insert into provider_accounts(id,provider_id,label,enabled,created_at,updated_at) values ('account','openai','Retained',true,1,1)").execute(pool).await.unwrap();
    sqlx::query("insert into provider_credentials(account_id,protected_blob,updated_at) values ('account','keyring://existing-user-secret',1)").execute(pool).await.unwrap();
    store.migrate().await.unwrap();
    assert_eq!(
        crate::storage::db::queries::providers::list_accounts(&store.database, "openai")
            .await
            .unwrap()[0]
            .label,
        "Retained"
    );
    let reference: String = sqlx::query_scalar(
        "select protected_blob from provider_credentials where account_id='account'",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(reference, "keyring://existing-user-secret");
    assert!(store
        .credential(&credential_store, "account")
        .await
        .unwrap()
        .is_none());
    let retained: String = sqlx::query_scalar(
        "select protected_blob from provider_credentials where account_id='account'",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(retained, reference);
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn sqlite_persists_and_invalidates_provider_state() {
    let (root, credential_store) = temporary_credential_store("provider-state");
    let store = DurableStore::connect("sqlite::memory:").await.unwrap();
    assert!(!store.identity().owner_configured().await.unwrap());
    store
        .identity()
        .create_initial_admin("test-owner", "owner", "fixture-hash", 1)
        .await
        .unwrap();
    assert!(store.identity().owner_configured().await.unwrap());
    store
        .upsert_account(
            &credential_store,
            &ProviderAccount {
                region: String::new(),
                method: String::new(),
                id: "a".into(),
                provider_id: "openai".into(),
                label: "Primary".into(),
                enabled: true,
                credential_present: false,
            },
            Some("not-a-key"),
            1,
        )
        .await
        .unwrap();
    assert!(
        crate::storage::db::queries::providers::list_accounts(&store.database, "openai")
            .await
            .unwrap()[0]
            .credential_present
    );
    assert_eq!(
        store
            .credential(&credential_store, "a")
            .await
            .unwrap()
            .as_deref(),
        Some("not-a-key")
    );
    assert_eq!(
        crate::storage::db::queries::providers::credential_blob(&store.database, "a")
            .await
            .unwrap()
            .as_deref(),
        Some("not-a-key")
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(credential_store.path())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
    let binding = ProviderToolBinding {
        tool_name: "openai__web_search".into(),
        provider_id: "openai".into(),
        account_id: "a".into(),
        enabled: true,
        authorization_policy: "account_enabled".into(),
    };
    crate::storage::db::queries::providers::upsert_tool_binding(&store.database, &binding, 1)
        .await
        .unwrap();
    assert_eq!(
        crate::storage::db::queries::providers::tool_binding(&store.database, "openai__web_search")
            .await
            .unwrap(),
        Some(binding)
    );
    assert_eq!(
        crate::storage::db::queries::providers::account(&store.database, "openai", "a")
            .await
            .unwrap()
            .unwrap()
            .label,
        "Primary"
    );
    assert!(store
        .upsert_account(
            &credential_store,
            &ProviderAccount {
                region: String::new(),
                method: String::new(),
                id: "a".into(),
                provider_id: "claude".into(),
                label: "Collision".into(),
                enabled: true,
                credential_present: false,
            },
            Some("other-secret"),
            3,
        )
        .await
        .is_err());
    assert!(store
        .delete_account(&credential_store, "openai", "a")
        .await
        .unwrap());
    assert!(
        crate::storage::db::queries::providers::account(&store.database, "openai", "a")
            .await
            .unwrap()
            .is_none()
    );
    assert!(crate::storage::db::queries::providers::tool_binding(
        &store.database,
        "openai__web_search"
    )
    .await
    .unwrap()
    .is_none());
    assert!(!store
        .delete_account(&credential_store, "openai", "a")
        .await
        .unwrap());
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}
#[tokio::test]
async fn initialization_claim_creates_only_one_admin() {
    let store = DurableStore::connect("sqlite::memory:").await.unwrap();
    store
        .identity()
        .create_initial_admin("usr_one", "owner", "argon2-hash", 1)
        .await
        .unwrap();
    assert!(store.identity().owner_configured().await.unwrap());
    assert_eq!(
        store.identity().password_credential("owner").await.unwrap(),
        Some(("usr_one".into(), "argon2-hash".into()))
    );
    assert!(store
        .identity()
        .create_initial_admin("usr_two", "other", "argon2-hash", 2)
        .await
        .is_err());
}

#[tokio::test]
async fn iroh_bootstrap_invitation_is_node_bound_and_single_use() {
    let store = DurableStore::connect("sqlite::memory:").await.unwrap();
    store
        .machines()
        .create_iroh_invitation(&IrohInvitation {
            id: "invite-one".into(),
            secret_hash: "secret-hash".into(),
            purpose: "bootstrap_owner".into(),
            target_user_id: None,
            expires_at: 100,
            consumed_at: None,
            consumed_by_endpoint_id: None,
            created_by_user_id: None,
            created_at: 1,
        })
        .await
        .unwrap();
    let first_device = IrohDevice {
        id: "dev-one".into(),
        endpoint_id: "node-one".into(),
        user_id: "usr-one".into(),
        device_name: "Laptop".into(),
        auth_secret_hash: "device-secret".into(),
        enabled: true,
        created_at: 2,
        last_seen_at: 2,
        revoked_at: None,
    };
    crate::storage::db::queries::machines::claim_initial_admin_via_iroh(
        &store.database,
        "invite-one",
        "secret-hash",
        "node-one",
        &first_device,
        "owner",
        "argon2-hash",
        2,
    )
    .await
    .unwrap();
    let consumed = store
        .machines()
        .iroh_invitation("invite-one")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        consumed.consumed_by_endpoint_id.as_deref(),
        Some("node-one")
    );
    assert_eq!(
        store.machines().list_iroh_devices().await.unwrap(),
        vec![first_device]
    );

    let replay_device = IrohDevice {
        id: "dev-two".into(),
        endpoint_id: "node-two".into(),
        user_id: "usr-two".into(),
        device_name: "Other".into(),
        auth_secret_hash: "other-secret".into(),
        enabled: true,
        created_at: 3,
        last_seen_at: 3,
        revoked_at: None,
    };
    assert!(
        crate::storage::db::queries::machines::claim_initial_admin_via_iroh(
            &store.database,
            "invite-one",
            "secret-hash",
            "node-two",
            &replay_device,
            "other",
            "argon2-hash",
            3,
        )
        .await
        .is_err()
    );
    assert_eq!(store.machines().list_iroh_devices().await.unwrap().len(), 1);
}

#[tokio::test]
async fn auth_sessions_survive_sqlite_reconnect() {
    let root = std::env::temp_dir().join(format!(
        "kanto-session-restart-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let url = format!("sqlite://{}", root.join("app.sqlite3").display());
    let store = DurableStore::connect(&url).await.unwrap();
    store
        .identity()
        .create_initial_admin("usr_session", "owner", "hash", 1)
        .await
        .unwrap();
    let session = store
        .identity()
        .issue_session("usr_session", 1)
        .await
        .unwrap();
    drop(store);

    let reopened = DurableStore::connect(&url).await.unwrap();
    assert!(reopened
        .identity()
        .authenticate(&session.token, 2)
        .await
        .unwrap()
        .is_some());
    assert!(reopened
        .identity()
        .authenticate(&session.token, session.expires_at)
        .await
        .unwrap()
        .is_none());
    drop(reopened);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn derives_local_sqlite_url() {
    let (root, credential_store) = temporary_credential_store("local-url");
    let url = database_url(&root, &credential_store).unwrap();
    assert!(url.starts_with("sqlite://"));
    assert!(root.exists());
    drop(credential_store);
    let _ = std::fs::remove_dir_all(root);
}

// The pure selected-custody preflight mirrors the resolver precedence: a
// saved URL wins over an environment root, so the saved root's unsupported
// family is refused even when the environment names another file; a saved
// local kind ignores the environment entirely and never reads or refuses
// another root's records.

// The one selection owner and the physical custody resolver agree on the
// two URL spellings the previous lexical map got wrong: a file symlink
// resolves to its real target's directory, and a relative SQLite name
// resolves against the process working directory rather than a caller's
// data root. A symlink cycle is a clear refusal, not a fallback.
//
// The relative-name half needs a real process working directory, so the
// fixture runs in a dedicated child test process whose cwd is set before
// exec; parallel tests never observe a process cwd change.

// A whitespace-padded or empty `database.kind` is normalized identically
// by the pure preflight and the effectful resolver: a padded `sqlite`
// kind selects the installation's own file, an empty kind counts as
// absent, and a padded external kind is refused before reconciliation.

// A present-but-blank recorded URL is refused by the pure choice
// validation, mirroring the late bootstrap validation instead of being
// filtered away as if it were absent. An empty environment entry keeps
// its own blank-is-absent rule.

// A legacy blank `database.url` is refused before the legacy file can be
// merged or renamed, matching the late bootstrap validation instead of
// failing after reconciliation.

// A blank URL in either merged location is refused before reconciliation
// even when the other location holds a supported URL, mirroring the late
// bootstrap validation's inspection of every recorded location.

// A live recorded URL still masks a blank legacy value of the same key
// exactly as before: the legacy file is reconciled normally and the
// merged value is what both validations inspect.

// A supplied store's real custody family is validated before the
// configuration root it will be composed with is opened or reconciled:
// a supported legacy-only A keeps its bytes and path when B's recorded
// family is foreign. This is the helper the supplied-store constructor
// must call before opening A.

// A saved SQLite URL that is a file symlink to another root is refused
// when the *real* root's recorded family is unsupported, before the
// A `sqlite:` URL whose driver-parsed filename begins with `file:` is a
// nested URI for the pinned driver: SQLite would open the URI target
// while the pure physical map names a literal cwd-relative file. Every
// recorded entry point refuses it before a lease, reconciliation or
// canonical creation, preserving the saved bytes and any named file.

// A local transition recorded by the previous release is inert: it does
// not block startup, is never applied and stays exactly as recorded.

// A saved SQLite URL that is a file symlink to another root is refused
// when the *real* root's recorded family is unsupported, before the
// configuration lease, the A bootstrap reconciliation or any canonical
// B database can be created. The previous lexical map inspected the
// alias's own clean directory and created an unleased canonical B.

// A saved relative `sqlite://name` URL resolves against the process
// working directory, so the preflight validates that directory's custody
// family (not the installation root's) and refuses before any canonical
// file appears. The fixture runs in a child process whose cwd is the
// working directory, so parallel tests never observe a cwd change.

// The supported relative choice opens the file the driver actually
// selects — under the working directory — with credential custody beside
// it, and never creates a database at the installation root. The fixture
// runs in a child process whose cwd is the working directory.

// A recorded external attachment backend in the real target family is
// refused before an empty canonical database can be created through the
// alias, for both a live JSON record and a legacy sqlite record.

// The supported alias spelling still works end to end: the real target
// file is created and migrated, credential custody follows it, and no
// database appears at the configuration root.

// A legacy whitespace-padded `sqlite` kind selects the local database
// through the shared selector, so reconciliation merges the legacy file
// and startup does not fail after the rename with an unsupported-kind
// error from the effectful resolver.

// A legacy whitespace-padded `sqlite` kind that masks a recorded external
// URL is still refused before the legacy file can be merged or renamed;
// the raw external field is validated independently of the selected kind.

// An empty legacy `database.kind` is absent, so the recorded external URL
// must still be refused before reconciliation instead of being treated as
// a local choice.

#[test]
fn classifies_postgres_urls_without_connecting() {
    assert!(is_postgres_url("postgres://user@host/db"));
    assert!(is_postgres_url("postgresql://user@host/db"));
    assert!(!is_postgres_url("sqlite://tmp/kanto.sqlite3"));
}

#[test]
fn canonical_database_accepts_only_real_file_sqlite() {
    for url in ["postgres://user@host/db", "postgresql://user@host/db"] {
        let error = ensure_application_database_supported(url).unwrap_err();
        assert!(
            format!("{error:#}").contains("UNSUPPORTED_EXTERNAL_STORAGE"),
            "{url} must fail with the actionable unsupported-storage error: {error:#}"
        );
    }
    assert!(ensure_application_database_supported("sqlite://tmp/kanto.sqlite3").is_ok());
    assert!(ensure_application_database_supported("sqlite://tmp/kanto.sqlite3?mode=rwc").is_ok());
    // File names that the driver's own URL round-trip cannot spell back —
    // a relative colon name or a percent-encoded space — are still real
    // on-disk databases, not in-memory ones.
    assert!(ensure_application_database_supported("sqlite://data:colon.sqlite3").is_ok());
    assert!(ensure_application_database_supported("sqlite://tmp/kanto%20space.sqlite3").is_ok());
    for alias in [
        "sqlite::memory:",
        "sqlite://:memory:",
        "sqlite://?mode=memory",
        "sqlite://sqlite::memory:",
        "sqlite:sqlite::memory:",
        "sqlite://tmp/kanto.sqlite3?mode=memory",
        "sqlite://tmp/kanto%20space.sqlite3?mode=%6demory",
    ] {
        assert!(
            ensure_application_database_supported(alias).is_err(),
            "{alias} must be refused as the canonical application store"
        );
    }
}

fn database_table_count(path: &std::path::Path) -> i64 {
    let connection = rusqlite::Connection::open(path).unwrap();
    connection
        .query_row(
            "select count(*) from sqlite_master where type='table'",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

// Recorded and effective database configuration is validated with the
// same precedence the resolver uses: a saved local choice wins over an
// initial environment URL, while a masked or pending external URL is
// refused with no secret in the error chain.

// A driver connection that selects a different physical file than the one
// the lease owns is refused before any migration can write through it.
#[tokio::test]
async fn a_connection_to_an_unleased_file_is_refused_before_migration() {
    let (root, _bootstrap) = temporary_credential_store("lease-mismatch");
    let lease = std::sync::Arc::new(
        crate::storage::db::StoreLease::try_acquire(&format!(
            "sqlite://{}",
            root.join("leased.sqlite3").display()
        ))
        .await
        .unwrap(),
    );
    let actual = root.join("actual.sqlite3");
    let actual_url = format!("sqlite://{}", actual.display());

    let error = DurableStore::connect_at_with_store_lease(&actual_url, &root, Some(&lease))
        .await
        .err()
        .expect("a connection outside the leased resource must fail");
    assert!(
        format!("{error:#}").contains("leased physical resource"),
        "{error:#}"
    );
    assert!(
        actual.exists(),
        "the driver may have created the file it selected"
    );
    assert_eq!(
        database_table_count(&actual),
        0,
        "no migration may run before the physical identity is verified"
    );
    drop(lease);
    let _ = std::fs::remove_dir_all(root);
}

// In-memory spellings can never stand in for the leased physical store.
#[tokio::test]
async fn in_memory_urls_cannot_connect_under_a_file_lease() {
    let (root, _bootstrap) = temporary_credential_store("memory-lease");
    let lease = std::sync::Arc::new(
        crate::storage::db::StoreLease::try_acquire(&format!(
            "sqlite://{}",
            root.join("kanto.sqlite3").display()
        ))
        .await
        .unwrap(),
    );

    for url in ["sqlite::memory:", ":memory:"] {
        let error = DurableStore::connect_at_with_store_lease(url, &root, Some(&lease))
            .await
            .err()
            .unwrap_or_else(|| panic!("{url} must not connect under a file lease"));
        let text = format!("{error:#}");
        assert!(
            text.contains("UNSUPPORTED_EXTERNAL_STORAGE")
                || text.contains("in-memory")
                || text.contains("leased"),
            "{url}: {text}"
        );
    }
    drop(lease);
    let _ = std::fs::remove_dir_all(root);
}

// A saved external-database choice fails before any local SQLite file,
// migration or configuration rewrite; the bootstrap bytes stay identical.

// An environment URL is validated before any local file appears. A saved
// SQLite choice still wins over the environment, preserving working data.
#[test]
fn environment_postgres_url_fails_closed_without_creating_a_local_database() {
    if run_database_environment_fixture("storage::installed::tests::environment_postgres_url_fails_closed_without_creating_a_local_database") { return; }
    let root = temporary_root("env-postgres");
    let error = crate::resources::ensure_supported_installation_configuration(&root).unwrap_err();

    let text = format!("{error:#}");
    assert!(text.contains("UNSUPPORTED_EXTERNAL_STORAGE"), "{error:#}");
    assert!(
        !text.contains("supersecret") && !text.contains("postgres://"),
        "the refusal must not echo the environment connection string: {text}"
    );
    assert!(!root.join("kanto.sqlite3").exists());
}

// A transition recorded by the previous release is surfaced as an
// unsupported-storage failure at startup; the record, the active choice
// and the bootstrap bytes are all left untouched (no silent clear, no
// fallback).

#[tokio::test]
async fn connecting_to_a_postgres_url_is_refused_without_artifacts() {
    let error = DurableStore::connect("postgres://owner:supersecret@host/db")
        .await
        .err()
        .expect("a PostgreSQL URL must be refused");
    let text = format!("{error:#}");
    assert!(text.contains("UNSUPPORTED_EXTERNAL_STORAGE"), "{error:#}");
    assert!(
        !text.contains("supersecret") && !text.contains("postgres://"),
        "the refusal must not echo the connection string: {text}"
    );
}

// Unknown, mixed-case and plain-path spellings can never be treated as a
// local SQLite file or create a fresh database; only real `sqlite:`
// spellings the driver resolves to a file are admitted.
#[test]
fn unknown_database_schemes_fail_closed_without_artifacts() {
    for url in [
        "mysql://owner:supersecret@host/db",
        "https://example/db",
        "file://tmp/kanto.sqlite3",
        "/tmp/plain.sqlite3",
        "PostgreSQL://owner:supersecret@host/db",
        "  postgres://owner:supersecret@host/db  ",
    ] {
        let error = ensure_application_database_supported(url).unwrap_err();
        let text = format!("{error:#}");
        assert!(
            text.contains("UNSUPPORTED_EXTERNAL_STORAGE"),
            "{url:?} must fail with the actionable unsupported error: {text}"
        );
        assert!(
            !text.contains("supersecret") && !text.contains("postgres://"),
            "{url:?} must not echo credentials: {text}"
        );
    }
    // Only the exact lower-case driver spelling is admitted; a diverging
    // case or unknown scheme fails closed instead of creating a literal
    // file named after the URL.
    assert!(ensure_application_database_supported("  sqlite://tmp/kanto.sqlite3  ").is_ok());
    assert!(ensure_application_database_supported("  SQLITE://tmp/kanto.sqlite3  ").is_err());
    assert!(ensure_application_database_supported("  sqlite::memory:  ").is_err());
}

#[tokio::test]
async fn supplied_store_root_round_trips_without_a_process_global() {
    let store = DurableStore::connect("sqlite::memory:").await.unwrap();
    store.create_chat("boundary test").await.unwrap();
    assert_eq!(store.list_chats().await.unwrap().len(), 1);
}

#[tokio::test]
async fn canonical_chat_core_round_trips_through_sqlx() {
    let store = DurableStore::connect("sqlite::memory:").await.unwrap();
    store.migrate().await.unwrap();
    let pool = store.database.sqlite_pool().expect("sqlite fixture");
    let migration_count: i64 =
        sqlx::query_scalar("select count(*) from canonical_schema_migrations where version=1")
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(migration_count, 1);
    let preferences = AppPreferences {
        display_name: " Ada ".into(),
        search: Default::default(),
        chat_budget: None,
        bots: Default::default(),
        custom_instructions: " Be precise. ".into(),
        instruction_bundles: Vec::new(),
        context: Default::default(),
        editor: Default::default(),
        composer_motion: false,
        composer_stick_to_bottom: true,
        subagents_enabled: false,
        compaction: kanto_contracts::configuration::CompactionMode::Native,
        codemode: kanto_contracts::configuration::Codemode::Off,
    };
    crate::configuration::service::save_app_preferences(&store.database, &preferences)
        .await
        .unwrap();
    assert_eq!(
        crate::configuration::service::current(&store.database)
            .await
            .unwrap()
            .preferences,
        AppPreferences {
            display_name: "Ada".into(),
            search: Default::default(),
            chat_budget: None,
            bots: Default::default(),
            custom_instructions: " Be precise. ".into(),
            instruction_bundles: Vec::new(),
            context: Default::default(),
            editor: Default::default(),
            composer_motion: false,
            composer_stick_to_bottom: true,
            subagents_enabled: false,
            compaction: kanto_contracts::configuration::CompactionMode::Native,
            codemode: kanto_contracts::configuration::Codemode::Off,
        }
    );
    let agents = crate::configuration::service::current(&store.database)
        .await
        .unwrap()
        .agents;
    assert!(!agents.iter().any(|agent| agent.id == "sub-sisyphus"));
    assert!(agents
        .iter()
        .any(|agent| { agent.id == "coding" && agent.is_main_agent && agent.is_subagent }));

    let chat_id = store.create_chat("  SQLx chat  ").await.unwrap();
    assert_eq!(store.list_chats().await.unwrap()[0].title, "SQLx chat");

    let message = StoredMessage {
        steered: false,
        bot_id: None,
        attachments: Vec::new(),
        id: 0,
        chat_id,
        role: "assistant".into(),
        content: "done".into(),
        tool_name: Some("todo_write".into()),
        tool_title: Some("Todo list".into()),
        tool_target: None,
        tool_success: Some(true),
        provider_payload_json: Some("{\"role\":\"assistant\",\"content\":\"done\"}".into()),
        tool_presentation_json: Some(
            r#"{"arguments":{"todos":[{"content":"Migrate storage","status":"in_progress"}]}}"#
                .into(),
        ),
    };
    let message_id = store.save_message(&message).await.unwrap();
    let messages = store.load_chat(chat_id).await.unwrap();
    assert_eq!(messages[0].id, message_id);
    assert_eq!(
        messages[0].provider_payload_json.as_deref(),
        message.provider_payload_json.as_deref()
    );
    assert_eq!(messages[0].tool_success, Some(true));
    assert_eq!(
        messages[0].tool_presentation_json.as_deref(),
        message.tool_presentation_json.as_deref()
    );

    let runtime = ChatRuntimeSelection {
        access_scope: None,
        model_selection: None,
        chat_id,
        agent_id: "coding".into(),
        provider_id: "provider".into(),
        model_id: "model".into(),
        thinking_variant: crate::providers::ThinkingVariant::High,
        worktree: None,
    };
    store.save_chat_runtime(&runtime).await.unwrap();
    assert_eq!(
        store.load_chat_runtime(chat_id).await.unwrap(),
        Some(runtime)
    );

    let default_runtime = kanto_contracts::conversations::sessions::DefaultRuntimeSelection {
        agent_id: "coding".into(),
        provider_id: "provider".into(),
        model_id: "model".into(),
        model_selection: None,
        thinking_variant: crate::providers::ThinkingVariant::Low,
    };
    crate::configuration::service::save_default_runtime(&store.database, &default_runtime)
        .await
        .unwrap();
    assert_eq!(
        crate::configuration::service::current(&store.database)
            .await
            .unwrap()
            .default_runtime,
        Some(default_runtime)
    );
    verify_memory_store(&store, chat_id).await;
    verify_todo_store(&store, chat_id).await;
    let goal = crate::conversations::goals::save_chat_goal(
        &store.database,
        chat_id,
        0,
        Some("Finish the verified task"),
    )
    .await
    .unwrap();
    let fork = crate::conversations::forks::fork_chat(&store.database, chat_id, message_id)
        .await
        .unwrap();
    let fork_goal = crate::conversations::goals::load_chat_goal(&store.database, fork.id)
        .await
        .unwrap();
    assert_eq!(fork_goal.value, goal.value);
    assert_eq!(fork_goal.chat_id, fork.id);
    assert_eq!(fork_goal.revision, 1);
    assert_eq!(
        crate::storage::db::queries::todos::load_todos(&store.database, fork.id)
            .await
            .unwrap()
            .len(),
        1
    );
}

async fn verify_todo_store(store: &DurableStore, chat_id: i64) {
    let todos = kanto_contracts::todos::parse(&serde_json::json!({"todos":[
        {"content":"Migrate storage","status":"in_progress"}
    ]}))
    .unwrap();
    crate::storage::db::queries::todos::save_todos(&store.database, chat_id, &todos)
        .await
        .unwrap();
    assert_eq!(
        crate::storage::db::queries::todos::load_todos(&store.database, chat_id)
            .await
            .unwrap(),
        todos
    );
}

async fn verify_memory_store(store: &DurableStore, chat_id: i64) {
    let memory = kanto_contracts::memory::StoredMemory {
        id: "memory-test".into(),
        version: 1,
        scope: kanto_contracts::memory::MemoryScope::Session,
        scope_id: chat_id,
        owner_id: String::new(),
        title: "Decision".into(),
        folder: String::new(),
        kind: kanto_contracts::memory::MemoryKind::Fact,
        when: None,
        content: "Use canonical SQL".into(),
        pinned: false,
        lifecycle: kanto_contracts::memory::MemoryLifecycle::Active,
        provenance: "test".into(),
        sources: Vec::new(),
        desired_embedding_space: None,
        updated_at: String::new(),
    };
    let mut tx = store.database.write_transaction().await.unwrap();
    let saved = crate::storage::db::queries::memory::persist_memory_in(
        &mut tx,
        &memory,
        "mutation-test",
        "hash-test",
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(saved.content, "Use canonical SQL");
    assert_eq!(
        crate::storage::db::queries::memory::search_visible(
            &store.database,
            "owner",
            chat_id,
            "canonical",
            None,
            10,
            false
        )
        .await
        .unwrap()
        .len(),
        1
    );
    assert_eq!(
        crate::storage::db::queries::memory::replay_memory_mutation(
            &store.database,
            "mutation-test",
            "hash-test"
        )
        .await
        .unwrap()
        .unwrap()
        .id,
        memory.id
    );
}

// The full canonical store round-trips through SQLite: credentials,
// sessions, preferences, chats, projects, memory, todos, messages,
// runs, events, attachments and forks. This is the SQLite replacement for
// the former PostgreSQL parity fixture, so the behavior coverage survives
// the external-database removal.
#[tokio::test]
async fn canonical_chat_core_round_trips_full_store() {
    let store = DurableStore::connect("sqlite::memory:").await.unwrap();
    store
        .identity()
        .create_initial_admin("usr_local", "sqlite-owner", "hash", 1)
        .await
        .unwrap();
    let session = store
        .identity()
        .issue_session("usr_local", 1)
        .await
        .unwrap();
    assert!(store
        .identity()
        .authenticate(&session.token, 2)
        .await
        .unwrap()
        .is_some());
    let preferences = AppPreferences {
        display_name: "Postgres".into(),
        search: Default::default(),
        chat_budget: None,
        bots: Default::default(),
        custom_instructions: "Portable".into(),
        instruction_bundles: Vec::new(),
        context: Default::default(),
        editor: Default::default(),
        composer_motion: true,
        composer_stick_to_bottom: true,
        subagents_enabled: false,
        compaction: kanto_contracts::configuration::CompactionMode::Native,
        codemode: kanto_contracts::configuration::Codemode::Off,
    };
    crate::configuration::service::save_app_preferences(&store.database, &preferences)
        .await
        .unwrap();
    assert_eq!(
        crate::configuration::service::current(&store.database)
            .await
            .unwrap()
            .preferences,
        preferences
    );
    let chat_id = store.create_chat("PostgreSQL parity").await.unwrap();
    let project_id = crate::registry::service::create_sidebar_item(
        &store.database,
        "projects",
        "Postgres project",
        Some("/srv/project"),
    )
    .await
    .unwrap();
    crate::conversations::service::set_chat_project_id(&store.database, chat_id, Some(project_id))
        .await
        .unwrap();
    crate::conversations::service::update_chat_title(&store.database, chat_id, "Portable chat")
        .await
        .unwrap();
    verify_memory_store(&store, chat_id).await;
    verify_todo_store(&store, chat_id).await;
    assert_eq!(
        crate::registry::service::list_sidebar_items(&store.database, "projects")
            .await
            .unwrap()[0]
            .id,
        project_id
    );
    assert!(crate::configuration::service::current(&store.database)
        .await
        .unwrap()
        .agents
        .iter()
        .any(|agent| agent.id == "coding"));
    let message = StoredMessage {
        steered: false,
        bot_id: None,
        attachments: Vec::new(),
        id: 0,
        chat_id,
        role: "assistant".into(),
        content: "portable".into(),
        tool_name: Some("todo_write".into()),
        tool_title: None,
        tool_target: None,
        tool_success: Some(true),
        provider_payload_json: None,
        tool_presentation_json: Some(
            r#"{"arguments":{"todos":[{"content":"Migrate storage","status":"in_progress"}]}}"#
                .into(),
        ),
    };
    store.save_message(&message).await.unwrap();
    let run_id = format!("postgres-run-{chat_id}");
    crate::storage::db::queries::runs::submissions::fixture::insert_agent_run(
        &store.database,
        &run_id,
        chat_id,
        "{}",
    )
    .await
    .unwrap();
    assert_eq!(
        crate::storage::db::queries::runs::append_agent_event(&store.database, &run_id, "{}")
            .await
            .unwrap(),
        1
    );
    crate::storage::db::queries::runs::update_agent_run_status(
        &store.database,
        &run_id,
        crate::runs::lifecycle::ActiveStatus::Running,
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        crate::storage::db::queries::runs::agent_run_status(&store.database, &run_id)
            .await
            .unwrap()
            .as_deref(),
        Some("running")
    );
    crate::storage::db::test_support::seed_attachment(
        &store.database,
        "att_pg",
        "note.txt",
        "text/plain",
        4,
        b"zstd",
        "embedded",
        "objects/att",
        4,
    )
    .await
    .unwrap();
    assert_eq!(
        crate::storage::db::queries::attachments::attachment_payload_metadata(
            &store.database,
            "att_pg",
        )
        .await
        .unwrap()
        .unwrap()
        .0,
        "note.txt"
    );
    let usage = crate::storage::db::queries::runs::persist_context_usage(
        &store.database,
        &run_id,
        "provider",
        "model",
        12,
        3,
        Some(4096),
        Some(0.1),
        Some(0.2),
        Some(0.0),
        Some(0.0),
    )
    .await
    .unwrap();
    assert_eq!(usage.input_tokens, 12);
    assert_eq!(
        store.load_chat(chat_id).await.unwrap()[0].content,
        "portable"
    );
    let message_id = store.load_chat(chat_id).await.unwrap()[0].id;
    // A fork refuses a chat with work in progress, so this run finishes first.
    sqlx::query(
        "update agent_runs set status='completed', lifecycle_status='completed' where id=$1",
    )
    .bind(&run_id)
    .execute(store.database.sqlite_pool().expect("sqlite store"))
    .await
    .unwrap();
    let fork = crate::conversations::forks::fork_chat(&store.database, chat_id, message_id)
        .await
        .unwrap();
    assert_eq!(store.load_chat(fork.id).await.unwrap().len(), 1);
    assert_eq!(
        crate::storage::db::queries::todos::load_todos(&store.database, fork.id)
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(store
        .list_chats()
        .await
        .unwrap()
        .iter()
        .any(|chat| chat.id == chat_id));
}

#[tokio::test]
async fn agent_run_cancellation_cascades_and_terminal_transition_is_idempotent() {
    let store = DurableStore::connect("sqlite::memory:").await.unwrap();
    let chat_id = store.create_chat("Lifecycle").await.unwrap();
    crate::storage::db::queries::runs::submissions::fixture::insert_agent_run(
        &store.database,
        "root",
        chat_id,
        "{}",
    )
    .await
    .unwrap();
    crate::storage::db::queries::runs::submissions::fixture::insert_agent_run_with_parent(
        &store.database,
        "child",
        chat_id,
        "{}",
        Some("root"),
        "root",
        1,
    )
    .await
    .unwrap();
    crate::storage::db::queries::runs::update_agent_run_status(
        &store.database,
        "root",
        crate::runs::lifecycle::ActiveStatus::Running,
        None,
    )
    .await
    .unwrap();
    crate::storage::db::queries::runs::update_agent_run_status(
        &store.database,
        "child",
        crate::runs::lifecycle::ActiveStatus::Running,
        None,
    )
    .await
    .unwrap();

    assert_eq!(
        crate::storage::db::queries::runs::request_agent_run_cancellation(
            &store.database,
            "root",
            "{\"type\":\"cancellation_requested\"}",
        )
        .await
        .unwrap(),
        2
    );
    assert_eq!(
        crate::storage::db::queries::runs::agent_run_status(&store.database, "root")
            .await
            .unwrap()
            .as_deref(),
        Some("cancelling")
    );
    assert_eq!(
        crate::storage::db::queries::runs::agent_run_status(&store.database, "child")
            .await
            .unwrap()
            .as_deref(),
        Some("cancelling")
    );
    assert!(!crate::storage::db::queries::runs::finish_agent_run(
        &store.database,
        "root",
        crate::runs::lifecycle::TerminalStatus::Completed,
        None,
        &["{\"type\":\"done\"}".into()],
    )
    .await
    .unwrap());

    assert!(crate::storage::db::queries::runs::finish_agent_run(
        &store.database,
        "root",
        crate::runs::lifecycle::TerminalStatus::Cancelled,
        Some("cancelled"),
        &["{\"type\":\"done\"}".into()]
    )
    .await
    .unwrap());
    assert!(!crate::storage::db::queries::runs::finish_agent_run(
        &store.database,
        "root",
        crate::runs::lifecycle::TerminalStatus::Completed,
        None,
        &["{\"type\":\"done\"}".into()]
    )
    .await
    .unwrap());
    assert_eq!(
        crate::storage::db::queries::runs::agent_run_status(&store.database, "root")
            .await
            .unwrap()
            .as_deref(),
        Some("cancelled")
    );
    assert_eq!(
        crate::storage::db::queries::runs::agent_events_after(&store.database, "root", 0)
            .await
            .unwrap()
            .len(),
        2
    );

    crate::storage::db::queries::runs::submissions::fixture::insert_agent_run(
        &store.database,
        "race",
        chat_id,
        "{}",
    )
    .await
    .unwrap();
    crate::storage::db::queries::runs::update_agent_run_status(
        &store.database,
        "race",
        crate::runs::lifecycle::ActiveStatus::Running,
        None,
    )
    .await
    .unwrap();
    let completed_store = store.clone();
    let failed_store = store.clone();
    let completed_events = ["{\"type\":\"run_completed\"}".into()];
    let failed_events = ["{\"type\":\"run_failed\",\"message\":\"failed\"}".into()];
    let (completed, failed) = tokio::join!(
        crate::storage::db::queries::runs::finish_agent_run(
            &completed_store.database,
            "race",
            crate::runs::lifecycle::TerminalStatus::Completed,
            None,
            &completed_events,
        ),
        crate::storage::db::queries::runs::finish_agent_run(
            &failed_store.database,
            "race",
            crate::runs::lifecycle::TerminalStatus::Failed,
            Some("failed"),
            &failed_events,
        )
    );
    assert_ne!(completed.unwrap(), failed.unwrap());
    assert_eq!(
        crate::storage::db::queries::runs::agent_events_after(&store.database, "race", 0)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn cancellation_is_durable_from_every_replay_boundary() {
    let store = DurableStore::connect("sqlite::memory:").await.unwrap();
    let chat_id = store.create_chat("Cancellation phases").await.unwrap();
    for (index, phase) in [
        crate::runs::lifecycle::RunPhase::Queued,
        crate::runs::lifecycle::RunPhase::Provider,
        crate::runs::lifecycle::RunPhase::Tool,
        crate::runs::lifecycle::RunPhase::Compaction,
    ]
    .into_iter()
    .enumerate()
    {
        let run_id = format!("phase-{index}");
        crate::storage::db::queries::runs::submissions::fixture::insert_agent_run(
            &store.database,
            &run_id,
            chat_id,
            "{}",
        )
        .await
        .unwrap();
        let phase_name = phase.as_str();
        if phase != crate::runs::lifecycle::RunPhase::Queued {
            crate::storage::db::queries::runs::update_agent_run_status(
                &store.database,
                &run_id,
                crate::runs::lifecycle::ActiveStatus::Running,
                None,
            )
            .await
            .unwrap();
            crate::storage::db::queries::runs::update_agent_run_phase(
                &store.database,
                &run_id,
                phase,
                1,
            )
            .await
            .unwrap();
        }
        assert_eq!(
            crate::storage::db::queries::runs::request_agent_run_cancellation(
                &store.database,
                &run_id,
                "{\"type\":\"cancellation_requested\"}",
            )
            .await
            .unwrap(),
            1,
            "{phase_name}"
        );
        let inspection =
            crate::storage::db::queries::runs::inspect_agent_run(&store.database, &run_id)
                .await
                .unwrap()
                .unwrap();
        assert_eq!(inspection.status, "cancelling", "{phase_name}");
        assert_eq!(inspection.phase, "cancelling", "{phase_name}");
        assert_eq!(
            crate::storage::db::queries::runs::agent_events_after(&store.database, &run_id, 0)
                .await
                .unwrap()
                .len(),
            1,
            "{phase_name}"
        );
    }
}

#[tokio::test]
async fn direct_child_cancellation_cascades_down_but_not_up() {
    let store = DurableStore::connect("sqlite::memory:").await.unwrap();
    let chat_id = store.create_chat("Child cancellation").await.unwrap();
    crate::storage::db::queries::runs::submissions::fixture::insert_agent_run(
        &store.database,
        "root",
        chat_id,
        "{}",
    )
    .await
    .unwrap();
    crate::storage::db::queries::runs::submissions::fixture::insert_agent_run_with_parent(
        &store.database,
        "child",
        chat_id,
        "{}",
        Some("root"),
        "root",
        1,
    )
    .await
    .unwrap();
    crate::storage::db::queries::runs::submissions::fixture::insert_agent_run_with_parent(
        &store.database,
        "grandchild",
        chat_id,
        "{}",
        Some("child"),
        "root",
        2,
    )
    .await
    .unwrap();
    for run_id in ["root", "child", "grandchild"] {
        crate::storage::db::queries::runs::update_agent_run_status(
            &store.database,
            run_id,
            crate::runs::lifecycle::ActiveStatus::Running,
            None,
        )
        .await
        .unwrap();
    }

    assert_eq!(
        crate::storage::db::queries::runs::request_agent_run_cancellation(
            &store.database,
            "child",
            "{\"type\":\"cancellation_requested\"}",
        )
        .await
        .unwrap(),
        2
    );
    assert_eq!(
        crate::storage::db::queries::runs::agent_run_status(&store.database, "root")
            .await
            .unwrap()
            .as_deref(),
        Some("running")
    );
    for run_id in ["child", "grandchild"] {
        assert_eq!(
            crate::storage::db::queries::runs::agent_run_status(&store.database, run_id)
                .await
                .unwrap()
                .as_deref(),
            Some("cancelling")
        );
    }
}

#[tokio::test]
async fn active_snapshot_and_terminal_child_inspection_are_durable() {
    let store = DurableStore::connect("sqlite::memory:").await.unwrap();
    let chat_id = store.create_chat("Snapshot").await.unwrap();
    let message_id = store
        .save_message(&StoredMessage {
            steered: false,
            bot_id: None,
            attachments: Vec::new(),
            id: 0,
            chat_id,
            role: "user".into(),
            content: "hello".into(),
            tool_name: None,
            tool_title: None,
            tool_target: None,
            tool_success: None,
            provider_payload_json: None,
            tool_presentation_json: None,
        })
        .await
        .unwrap();
    crate::storage::db::queries::runs::submissions::fixture::insert_agent_run(
        &store.database,
        "root",
        chat_id,
        "{}",
    )
    .await
    .unwrap();
    crate::storage::db::queries::runs::submissions::fixture::insert_agent_run_with_parent(
        &store.database,
        "child",
        chat_id,
        "{}",
        Some("root"),
        "root",
        1,
    )
    .await
    .unwrap();
    crate::storage::db::queries::runs::append_agent_event(&store.database, "root", "{}")
        .await
        .unwrap();
    crate::storage::db::queries::runs::update_agent_run_status(
        &store.database,
        "root",
        crate::runs::lifecycle::ActiveStatus::Running,
        None,
    )
    .await
    .unwrap();
    let snapshot =
        crate::storage::db::queries::runs::latest_active_agent_run(&store.database, chat_id)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(snapshot.0, "root");
    assert_eq!(snapshot.3, 1);
    assert_eq!(snapshot.4, message_id);
    assert_eq!(snapshot.5, 0);
    crate::storage::db::queries::runs::append_agent_event(
        &store.database,
        "root",
        "{\"type\":\"assistant_message_completed\"}",
    )
    .await
    .unwrap();
    crate::storage::db::queries::runs::append_agent_event(
        &store.database,
        "root",
        "{\"type\":\"assistant_delta\",\"text\":\"new\"}",
    )
    .await
    .unwrap();
    let resumed =
        crate::storage::db::queries::runs::latest_active_agent_run(&store.database, chat_id)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(resumed.3, 3);
    assert_eq!(resumed.5, 2);
    assert_eq!(resumed.4, message_id);

    assert!(crate::storage::db::queries::runs::finish_agent_run(
        &store.database,
        "child",
        crate::runs::lifecycle::TerminalStatus::Completed,
        None,
        &[
            "{\"type\":\"run_completed\"}".into(),
            "{\"type\":\"done\"}".into()
        ],
    )
    .await
    .unwrap());
    let child = crate::storage::db::queries::runs::inspect_agent_run(&store.database, "child")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(child.status, "completed");
    assert_eq!(child.phase, "terminal");
    assert_eq!(child.parent_run_id.as_deref(), Some("root"));
    assert_eq!(child.root_run_id, "root");
    assert_eq!(child.depth, 1);
    assert_eq!(child.last_sequence, 2);
    assert_eq!(
        crate::storage::db::queries::runs::agent_events_after(&store.database, "child", 0)
            .await
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn child_runs_are_not_exposed_as_active_chat_runs() {
    let store = DurableStore::connect("sqlite::memory:").await.unwrap();
    let chat_id = store.create_chat("Children").await.unwrap();
    crate::storage::db::queries::runs::submissions::fixture::insert_agent_run(
        &store.database,
        "root",
        chat_id,
        "{}",
    )
    .await
    .unwrap();
    crate::storage::db::queries::runs::submissions::fixture::insert_agent_run_with_parent(
        &store.database,
        "child",
        chat_id,
        "{}",
        Some("root"),
        "root",
        1,
    )
    .await
    .unwrap();
    crate::storage::db::queries::runs::update_agent_run_status(
        &store.database,
        "root",
        crate::runs::lifecycle::ActiveStatus::Running,
        None,
    )
    .await
    .unwrap();
    crate::storage::db::queries::runs::update_agent_run_status(
        &store.database,
        "child",
        crate::runs::lifecycle::ActiveStatus::Running,
        None,
    )
    .await
    .unwrap();

    let active =
        crate::storage::db::queries::runs::latest_active_agent_run(&store.database, chat_id)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(active.0, "root");
    let child = crate::storage::db::queries::runs::agent_run_execution(&store.database, "child")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(child.2.as_deref(), Some("root"));
    assert_eq!(child.3, "root");
    assert_eq!(child.4, 1);
}

#[tokio::test]
async fn transitions_oauth_attempt_to_failed() {
    let store = DurableStore::connect("sqlite::memory:").await.unwrap();
    store.migrate().await.unwrap();
    crate::identity::IdentityService::new(store.database.clone())
        .create_initial_admin("owner", "owner", "test-hash", 1)
        .await
        .unwrap();
    let mut attempt = ConnectionAttempt {
        method: String::new(),
        id: "oauth".into(),
        provider_id: "github_copilot".into(),
        account_id: None,
        auth_kind: "oauth".into(),
        status: "authorizing".into(),
        verification_uri: None,
        user_code: None,
        expires_at: None,
        error: None,
    };
    crate::storage::db::queries::providers::account_effects::accept_oauth(
        &store.database,
        "owner",
        &attempt,
        1,
    )
    .await
    .unwrap();
    attempt.status = "failed".into();
    attempt.error = Some("authorization expired".into());
    crate::storage::db::queries::providers::account_effects::settle(
        &store.database,
        "owner",
        &attempt,
        2,
    )
    .await
    .unwrap();
    let saved =
        crate::storage::db::queries::providers::connection_attempt(&store.database, "oauth")
            .await
            .unwrap()
            .unwrap();
    assert_eq!(saved.status, "failed");
    assert_eq!(saved.error.as_deref(), Some("authorization expired"));
}

#[tokio::test]
async fn deleting_an_admitted_chat_removes_its_run_owned_rows() {
    let store = DurableStore::connect("sqlite::memory:").await.unwrap();
    store.migrate().await.unwrap();
    let pool = store.database.sqlite_pool().expect("sqlite fixture");
    sqlx::query("insert into users(id,username,role,enabled,created_at,updated_at) values('owner','owner','admin',true,1,1)")
        .execute(pool)
        .await
        .unwrap();
    let chat = store.create_chat("Admitted").await.unwrap();
    sqlx::query("insert into agent_runs(id,chat_id,request_json,status,lifecycle_status) values('run',$1,'{}','completed','completed')")
        .bind(chat)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("insert into accepted_settings_chat_effect_budgets(run_id,principal_id,model_limit,tool_limit,deadline) values('run','owner',1,1,1)")
        .execute(pool)
        .await
        .unwrap();
    let mut tx = store.database.write_transaction().await.unwrap();
    crate::storage::db::queries::conversations::edit::delete(&mut tx, chat)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let left: i64 =
        sqlx::query_scalar("select count(*) from accepted_settings_chat_effect_budgets")
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn local_sqlite_url_preserves_literal_url_characters_in_installation_names() {
    let root = std::env::temp_dir().join(format!("kanto-literal-path-{}", uuid::Uuid::new_v4()));
    for name in ["owner%20name", "owner%2Fname", "owner?name"] {
        let directory = root.join(name);
        let url = local_sqlite_url(&directory).unwrap();
        let expected = std::fs::canonicalize(&directory)
            .unwrap()
            .join("kanto.sqlite3");
        for _ in 0..2 {
            let db = crate::storage::db::Database::connect(&url).await.unwrap();
            let file = crate::storage::db::queries::credentials::sqlite_database_file(&db)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(file, expected);
            drop(db);
        }
    }
    let names: std::collections::BTreeSet<_> = std::fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(
        names,
        ["owner%20name", "owner%2Fname", "owner?name"]
            .into_iter()
            .map(std::ffi::OsString::from)
            .collect()
    );
    std::fs::remove_dir_all(root).unwrap();
}

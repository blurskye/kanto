//! Service-level memory tests: the run profile in each mode, the tool surface per
//! mode, the record operations, the File-mode memory file and the memory agent's
//! tool set. Each test runs against the real schema subset and the same service
//! boundary that runs and tools use.
use crate::credentials::store::CredentialStore;
use crate::identity::Principal;
use crate::memory::file;
use crate::memory::service::MemoryService;
use crate::storage::db::queries::memory as memory_queries;
use crate::storage::db::Database;
use kanto_contracts::memory::MemorySettingsSnapshot;
use kanto_contracts::memory::{
    MemoryKind, MemoryMode, MemoryScope, MemorySettings, RememberMemoryRequest, StoredMemory,
    UpdateMemoryRequest,
};
use std::path::PathBuf;

// The tables memory reads: the administrator, chats and project ownership. Chat 7
// and 9 are in project 10 and no project; chat 8 is in project 20.
struct Fixture {
    database: Database,
    root: PathBuf,
    credential_store: CredentialStore,
    principal: Principal,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Fixture {
    async fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "kanto-memory-tests-{name}-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let database = Database::connect("sqlite::memory:").await.unwrap();
        for statement in [
            "create table canonical_schema_migrations(version integer primary key,name text not null,applied_at integer not null)",
            "create table users(id text primary key,role text,enabled boolean)",
            "insert into users values('owner','admin',1)",
            "create table projects(id integer primary key)",
            "create table project_owners(project_id integer,principal_id text)",
            "create table bots(id integer primary key,principal_id text)",
            "create table chats(id integer primary key,project_id integer)",
            "create table chat_bots(chat_id integer,bot_id text,position integer)",
            "create table task_executions(run_id text,principal_id text)",
            "create table agent_runs(id text,root_run_id text,chat_id integer,previous_run_id text)",
            "insert into projects values(10),(20)",
            "insert into project_owners values(10,'owner'),(20,'owner')",
            "insert into chats values(7,10),(8,20),(9,null)",
        ] {
            sqlx::query(statement).execute(database.sqlite_pool().expect("sqlite fixture")).await.unwrap();
        }
        memory_queries::migrate_memory(&database).await.unwrap();
        let credential_store = CredentialStore::open_in(&root).unwrap();
        Self {
            database,
            root,
            credential_store,
            principal: Principal::verified("owner".into(), "admin".into()),
        }
    }

    async fn service(&self, chat: i64) -> MemoryService<'_> {
        MemoryService::for_principal(
            &self.database,
            &self.root,
            &self.credential_store,
            &self.principal,
            Some(chat),
        )
        .await
        .unwrap()
    }

    // Saves the memory settings through the same revision-checked writer the
    // Settings page uses, and returns the saved settings.
    async fn set_mode(&self, mode: MemoryMode, budget: u32) -> MemorySettings {
        let service = self.service(7).await;
        let revision = service.settings_snapshot().await.unwrap().revision;
        let settings = MemorySettings {
            mode,
            agent_model: None,
            context_budget_tokens: budget,
            embedding_descriptor: None,
            provider_embedding: None,
        };
        service
            .save_settings_snapshot(MemorySettingsSnapshot {
                revision,
                settings: settings.clone(),
            })
            .await
            .unwrap();
        settings
    }

    async fn current_settings(&self) -> MemorySettings {
        self.service(7)
            .await
            .settings_snapshot()
            .await
            .unwrap()
            .settings
    }

    async fn remember(
        &self,
        chat: i64,
        title: &str,
        folder: &str,
        scope: MemoryScope,
        pinned: bool,
        content: &str,
    ) -> StoredMemory {
        self.service(chat)
            .await
            .remember(RememberMemoryRequest {
                chat_id: chat,
                title: title.into(),
                folder: folder.into(),
                kind: MemoryKind::Fact,
                when: None,
                content: content.into(),
                pinned,
                scope: Some(scope),
                mutation_id: format!("test-{title}"),
                call_id: None,
                provenance: Some("user".into()),
            })
            .await
            .unwrap()
    }

    async fn profile_text(&self, chat: i64) -> Option<String> {
        let settings = self.current_settings().await;
        self.service(chat)
            .await
            .profile(chat, &settings)
            .await
            .unwrap()
            .map(|profile| profile.text)
    }

    async fn tool(&self, chat: i64, arguments: serde_json::Value) -> anyhow::Result<String> {
        self.service(chat)
            .await
            .execute_tool(chat, "call-1", &arguments)
            .await
    }
}

#[tokio::test]
async fn fixture_removes_owned_files_on_success_and_unwind() {
    for panic in [false, true] {
        let fixture = Fixture::new("cleanup").await;
        let path = fixture.root.clone();
        assert!(path.is_dir());
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _fixture = fixture;
            if panic {
                panic!("fixture unwind");
            }
        }));
        assert_eq!(result.is_err(), panic);
        assert!(!path.exists());
    }
}

#[tokio::test]
async fn semantic_limit_counts_only_current_visible_folder_matches() {
    let fixture = Fixture::new("semantic-filters").await;
    fixture.set_mode(MemoryMode::Direct, 1200).await;
    let other_project = fixture
        .remember(
            8,
            "Other project",
            "wanted",
            MemoryScope::Project,
            false,
            "x",
        )
        .await;
    let other_folder = fixture
        .remember(
            7,
            "Other folder",
            "elsewhere",
            MemoryScope::Project,
            false,
            "x",
        )
        .await;
    let wanted = fixture
        .remember(
            7,
            "Wanted",
            "wanted/nested",
            MemoryScope::Project,
            false,
            "x",
        )
        .await;
    for (memory, version, vector) in [
        (&other_project, 1, vec![1.0, 0.0]),
        (&other_folder, 1, vec![0.99, 0.01]),
        (&wanted, 99, vec![0.98, 0.02]),
        (&wanted, 1, vec![0.9, 0.1]),
    ] {
        crate::memory::vector_store::upsert(
            &fixture.credential_store,
            &fixture.root,
            "filter-test",
            2,
            &memory.id,
            version,
            vector,
        )
        .unwrap();
    }
    let service = fixture.service(7).await;
    let lifecycle = crate::resources::RuntimeLifecycle::new_shared();
    let found = service
        .ranked_memories(7, "filter-test", 2, vec![1.0, 0.0], None, 1, &lifecycle)
        .await
        .unwrap();
    assert_eq!(found[0].id, other_folder.id);
    let found = service
        .ranked_memories(
            7,
            "filter-test",
            2,
            vec![1.0, 0.0],
            Some("wanted"),
            1,
            &lifecycle,
        )
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, wanted.id);
    assert_eq!(found[0].version, 1);
}

fn args(value: serde_json::Value) -> serde_json::Value {
    value
}

#[tokio::test]
async fn direct_profile_lists_visible_pinned_memories_then_folder_names() {
    let fixture = Fixture::new("direct-profile").await;
    fixture.set_mode(MemoryMode::Direct, 2_000).await;
    fixture
        .remember(7, "Name", "personal", MemoryScope::User, true, "Ada")
        .await;
    fixture
        .remember(
            7,
            "Rust style",
            "prefs/coding/rust",
            MemoryScope::Project,
            true,
            "Use clippy",
        )
        .await;
    fixture
        .remember(
            7,
            "Chat goal",
            "",
            MemoryScope::Session,
            true,
            "Plan the release",
        )
        .await;
    fixture
        .remember(
            7,
            "Hobby",
            "personal/hobbies",
            MemoryScope::User,
            false,
            "Climbing",
        )
        .await;
    fixture
        .remember(
            8,
            "Other project",
            "",
            MemoryScope::Project,
            true,
            "Not for chat 7",
        )
        .await;

    let profile = fixture.profile_text(7).await.expect("a profile");
    assert!(profile.starts_with("What you know about the user."));
    assert!(profile.contains("Ada"));
    assert!(profile.contains("Use clippy"));
    assert!(profile.contains("Plan the release"));
    assert!(
        !profile.contains("Climbing"),
        "unpinned memories stay out of the profile"
    );
    assert!(
        !profile.contains("Not for chat 7"),
        "another project's memory is not visible"
    );
    let ada = profile.find("Ada").unwrap();
    let clippy = profile.find("Use clippy").unwrap();
    let release = profile.find("Plan the release").unwrap();
    assert!(
        ada < clippy && clippy < release,
        "user, then project, then session"
    );
    assert!(profile.contains("Saved folders: personal, prefs."));
}

#[tokio::test]
async fn profile_cut_at_the_budget_keeps_the_first_lines_only() {
    let fixture = Fixture::new("budget").await;
    fixture.set_mode(MemoryMode::Direct, 2_000).await;
    let long = "x".repeat(300);
    for index in 0..10 {
        let stored = fixture
            .remember(
                7,
                &format!("Memory {index}"),
                "",
                MemoryScope::User,
                true,
                &long,
            )
            .await;
        // updated_at has one-second resolution, so give each record its own time.
        // The profile lists the newest records first, so Memory 9 is the newest.
        sqlx::query("update memory_versions set updated_at=$1 where id=$2")
            .bind(format!("2026-10-14 00:00:{index:02}"))
            .bind(&stored.id)
            .execute(fixture.database.sqlite_pool().expect("sqlite fixture"))
            .await
            .unwrap();
    }
    let mut settings = fixture.current_settings().await;
    settings.context_budget_tokens = 256;
    let profile = fixture
        .service(7)
        .await
        .profile(7, &settings)
        .await
        .unwrap()
        .expect("a profile");
    assert!(
        profile.text.len() <= 256 * 4,
        "the profile stays within the budget"
    );
    assert!(profile.text.contains("Memory 9"));
    assert!(!profile.text.contains("Memory 0"));
    assert!(profile.records.len() < 10);
}

#[tokio::test]
async fn user_scope_memories_appear_in_chats_of_every_project_and_no_project() {
    let fixture = Fixture::new("user-scope").await;
    fixture.set_mode(MemoryMode::Direct, 2_000).await;
    fixture
        .remember(
            7,
            "Language",
            "prefs",
            MemoryScope::User,
            true,
            "Writes Rust",
        )
        .await;
    for chat in [7, 8, 9] {
        let profile = fixture.profile_text(chat).await.expect("a profile");
        assert!(
            profile.contains("Writes Rust"),
            "chat {chat} sees the user memory"
        );
    }
}

#[tokio::test]
async fn a_question_finds_memories_by_its_words_best_match_first() {
    let fixture = Fixture::new("search-words").await;
    fixture.set_mode(MemoryMode::Direct, 2_000).await;
    fixture
        .remember(7, "Colour", "", MemoryScope::User, false, "Likes indigo")
        .await;
    fixture
        .remember(
            7,
            "Favourite colour",
            "",
            MemoryScope::User,
            false,
            "Favourite colour is green",
        )
        .await;
    fixture
        .remember(7, "Editor", "", MemoryScope::User, false, "Uses helix")
        .await;
    let found = fixture
        .tool(
            7,
            args(serde_json::json!({"operation":"search","query":"What is my favourite colour?"})),
        )
        .await
        .unwrap();
    let green = found.find("green").expect("the closest memory is found");
    let indigo = found
        .find("indigo")
        .expect("a memory with one word is found");
    assert!(green < indigo, "more matching words come first: {found}");
    assert!(!found.contains("helix"));
}

#[tokio::test]
async fn off_has_no_profile_and_no_memory_operation() {
    let fixture = Fixture::new("off").await;
    fixture.set_mode(MemoryMode::Direct, 2_000).await;
    fixture
        .remember(7, "Name", "", MemoryScope::User, true, "Ada")
        .await;
    fixture.set_mode(MemoryMode::Off, 2_000).await;
    assert!(fixture.profile_text(7).await.is_none());
    let refused = fixture
        .tool(
            7,
            args(serde_json::json!({"operation":"search","query":"Ada"})),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("Durable memory is off"));
}

#[tokio::test]
async fn file_profile_reads_the_memory_file_and_never_the_records() {
    let fixture = Fixture::new("file-profile").await;
    fixture.set_mode(MemoryMode::Direct, 2_000).await;
    fixture
        .remember(
            7,
            "Record only",
            "",
            MemoryScope::User,
            true,
            "Lives in a record",
        )
        .await;
    fixture.set_mode(MemoryMode::File, 2_000).await;
    let path = file::path(&fixture.root, "owner").unwrap();
    file::save(&path, "Prefers tabs over spaces", || Ok(())).unwrap();

    let profile = fixture.profile_text(7).await.expect("a profile");
    assert!(profile.starts_with("What you know about the user."));
    assert!(profile.contains("- Prefers tabs over spaces"));
    assert!(!profile.contains("Lives in a record"));
    assert!(!profile.contains("Saved folders"));
}

#[tokio::test]
async fn file_profile_cut_at_the_budget_adds_the_tighten_notice() {
    let fixture = Fixture::new("file-budget").await;
    fixture.set_mode(MemoryMode::File, 256).await;
    let path = file::path(&fixture.root, "owner").unwrap();
    for index in 0..200 {
        file::save(
            &path,
            &format!("Fact number {index} about the user"),
            || Ok(()),
        )
        .unwrap();
    }
    let profile = fixture.profile_text(7).await.expect("a profile");
    assert!(
        profile.len() <= 256 * 4,
        "the prompt stays within the budget"
    );
    assert!(profile.contains("- Fact number 0 about the user"));
    assert!(!profile.contains("- Fact number 199 about the user"));
    assert!(
        profile.contains("Tighten it"),
        "the agent is told the file must be tightened"
    );
}

#[tokio::test]
async fn file_mode_refuses_unbound_tool_mutations() {
    let fixture = Fixture::new("file-tool").await;
    fixture.set_mode(MemoryMode::File, 2_000).await;
    let path = file::path(&fixture.root, "owner").unwrap();
    let error = fixture
        .tool(
            7,
            args(serde_json::json!({"operation":"save","text":"Likes tea"})),
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("accepted run"));
    assert_eq!(file::read(&path).unwrap(), "");
}

#[tokio::test]
async fn file_mode_refuses_record_operations() {
    let fixture = Fixture::new("file-refuses").await;
    fixture.set_mode(MemoryMode::File, 2_000).await;
    for operation in ["search", "view"] {
        let refused = fixture
            .tool(
                7,
                args(serde_json::json!({"operation": operation, "query": "a"})),
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains("supports save, update and forget"),
            "{operation}"
        );
    }
    let remember = fixture
        .service(7)
        .await
        .remember(RememberMemoryRequest {
            chat_id: 7,
            title: "Record".into(),
            folder: String::new(),
            kind: MemoryKind::Fact,
            when: None,
            content: "Not a file line".into(),
            pinned: false,
            scope: Some(MemoryScope::User),
            mutation_id: "file-refuses".into(),
            call_id: None,
            provenance: None,
        })
        .await;
    assert!(remember.is_err(), "file mode never writes records");
}

#[tokio::test]
async fn save_and_update_round_trip_folder_pinned_and_when() {
    let fixture = Fixture::new("round-trip").await;
    fixture.set_mode(MemoryMode::Direct, 2_000).await;
    let saved = fixture
        .service(7)
        .await
        .remember(RememberMemoryRequest {
            chat_id: 7,
            title: "Allergy".into(),
            folder: "personal/health".into(),
            kind: MemoryKind::Fact,
            when: Some("When ordering food".into()),
            content: "Allergic to peanuts".into(),
            pinned: true,
            scope: Some(MemoryScope::User),
            mutation_id: "save-allergy".into(),
            call_id: None,
            provenance: Some("user".into()),
        })
        .await
        .unwrap();
    assert_eq!(saved.folder, "personal/health");
    assert!(saved.pinned);
    assert_eq!(saved.when.as_deref(), Some("When ordering food"));

    let updated = fixture
        .service(7)
        .await
        .update(UpdateMemoryRequest {
            chat_id: 7,
            id: saved.id.clone(),
            expected_version: saved.version,
            title: "Allergy (peanuts)".into(),
            folder: "personal/health/allergies".into(),
            kind: MemoryKind::Lesson,
            when: None,
            content: "Allergic to peanuts and tree nuts".into(),
            pinned: false,
            mutation_id: "update-allergy".into(),
            provenance: Some("user".into()),
        })
        .await
        .unwrap();
    let stored = memory_queries::load_memory(&fixture.database, &saved.id, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored, updated);
    assert_eq!(stored.version, saved.version + 1);
    assert_eq!(stored.folder, "personal/health/allergies");
    assert!(!stored.pinned);
    assert_eq!(stored.when, None);
    assert_eq!(stored.kind, MemoryKind::Lesson);
}

#[tokio::test]
async fn correction_uses_current_chat_and_forget_replays_immutable_intent() {
    let fixture = Fixture::new("correct-forget").await;
    fixture.set_mode(MemoryMode::Direct, 2_000).await;
    let saved = fixture
        .remember(7, "Project fact", "", MemoryScope::Project, false, "old")
        .await;
    sqlx::query("update chats set project_id=20 where id=7")
        .execute(fixture.database.sqlite_pool().expect("sqlite fixture"))
        .await
        .unwrap();
    sqlx::query("insert into chats values(11,10)")
        .execute(fixture.database.sqlite_pool().expect("sqlite fixture"))
        .await
        .unwrap();
    let updated = fixture
        .tool(
            11,
            serde_json::json!({
                "operation":"update", "id":saved.id, "expected_version":1, "content":"corrected"
            }),
        )
        .await
        .unwrap();
    assert!(updated.contains("v2"));
    let current = memory_queries::load_memory(&fixture.database, &saved.id, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(current.sources.len(), 1);
    assert_eq!(current.sources[0].chat_id, 11);
    assert_eq!(current.sources[0].call_id.as_deref(), Some("call-1"));
    let historical = memory_queries::load_memory(&fixture.database, &saved.id, Some(1))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(historical.sources[0].chat_id, 7);
    let service = fixture.service(11).await;
    let arguments = serde_json::json!({"operation":"forget", "id":saved.id});
    let first = service
        .execute_tool(11, "forget-call", &arguments)
        .await
        .unwrap();
    let count: i64 = sqlx::query_scalar("select count(*) from embedding_jobs")
        .fetch_one(fixture.database.sqlite_pool().expect("sqlite fixture"))
        .await
        .unwrap();
    assert_eq!(
        service
            .execute_tool(11, "forget-call", &arguments)
            .await
            .unwrap(),
        first
    );
    assert_eq!(
        memory_queries::load_memory(&fixture.database, &saved.id, None)
            .await
            .unwrap()
            .unwrap()
            .version,
        3
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("select count(*) from embedding_jobs")
            .fetch_one(fixture.database.sqlite_pool().expect("sqlite fixture"))
            .await
            .unwrap(),
        count
    );
    let other = serde_json::json!({"operation":"forget", "id":"different"});
    assert!(service
        .execute_tool(11, "forget-call", &other)
        .await
        .unwrap_err()
        .to_string()
        .contains("another request"));
}

#[tokio::test]
async fn update_with_a_stale_expected_version_is_refused() {
    let fixture = Fixture::new("stale").await;
    fixture.set_mode(MemoryMode::Direct, 2_000).await;
    let saved = fixture
        .remember(7, "Editor", "prefs", MemoryScope::User, false, "Vim")
        .await;
    let first = fixture
        .service(7)
        .await
        .update(UpdateMemoryRequest {
            chat_id: 7,
            id: saved.id.clone(),
            expected_version: saved.version,
            title: "Editor".into(),
            folder: "prefs".into(),
            kind: MemoryKind::Preference,
            when: None,
            content: "Helix".into(),
            pinned: false,
            mutation_id: "first-edit".into(),
            provenance: None,
        })
        .await
        .unwrap();
    assert_eq!(first.version, saved.version + 1);
    let stale = fixture
        .service(7)
        .await
        .update(UpdateMemoryRequest {
            chat_id: 7,
            id: saved.id.clone(),
            expected_version: saved.version,
            title: "Editor".into(),
            folder: "prefs".into(),
            kind: MemoryKind::Preference,
            when: None,
            content: "Emacs".into(),
            pinned: false,
            mutation_id: "stale-edit".into(),
            provenance: None,
        })
        .await
        .unwrap_err()
        .to_string();
    assert!(stale.contains("Memory changed"));
    let current = memory_queries::load_memory(&fixture.database, &saved.id, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(current.content, "Helix");
}

#[test]
fn tool_surface_matches_each_mode() {
    use crate::memory::tools::memory_tools;

    assert!(memory_tools(MemoryMode::Off).is_empty());

    let file_tools = memory_tools(MemoryMode::File);
    assert_eq!(file_tools.len(), 1);
    assert_eq!(file_tools[0].name, "memory");
    let file_properties = file_tools[0].parameters["properties"].as_object().unwrap();
    let mut keys = file_properties.keys().cloned().collect::<Vec<_>>();
    keys.sort();
    assert_eq!(keys, ["new_text", "old_text", "operation", "text"]);
    assert_eq!(
        file_properties["operation"]["enum"],
        serde_json::json!(["save", "update", "forget"])
    );

    let direct_tools = memory_tools(MemoryMode::Direct);
    assert_eq!(direct_tools.len(), 1);
    assert_eq!(direct_tools[0].name, "memory");
    let direct_properties = direct_tools[0].parameters["properties"]
        .as_object()
        .unwrap();
    for key in ["folder", "pinned", "when", "query", "expected_version"] {
        assert!(
            direct_properties.contains_key(key),
            "direct mode offers {key}"
        );
    }
    assert_eq!(
        direct_properties["operation"]["enum"],
        serde_json::json!(["search", "view", "save", "update", "forget"])
    );

    let agent_names = memory_tools(MemoryMode::Agent)
        .into_iter()
        .map(|tool| tool.name)
        .collect::<Vec<_>>();
    assert_eq!(agent_names, ["ask_memory", "tell_memory"]);
}

#[tokio::test]
async fn memory_agent_run_gets_only_the_memory_tool_and_the_configured_model() {
    use crate::runs::context::AdmittedRunRequest;
    use kanto_contracts::providers::pools::ModelSelection;
    use kanto_contracts::runs::{access::AccessScope, AgentChatIntent, AgentRunMode};

    let fixture = crate::storage::db::test_support::Fixture::sqlite().await;
    crate::storage::db::test_support::seed_user(&fixture.database, "owner").await;
    let pool = |id: &str| ModelSelection::PoolAlias {
        pool_id: id.into(),
        alias_id: "alias".into(),
        revision: 1,
    };
    let (agent_model, chat_model) = (pool("memory-pool"), pool("chat-pool"));
    let intent = |model_selection: Option<ModelSelection>| AgentChatIntent {
        codemode: None,
        project_directory_id: None,
        preferred_account_id: None,
        model_selection,
        chat_id: 7,
        bot_id: None,
        access_scope: AccessScope::WorkspaceWrite,
        mode: AgentRunMode::Build,
        prompt: "Ada is my name".into(),
        agent_id: None,
        preferred_provider_id: None,
        preferred_model_id: None,
        thinking_variant: None,
        speed_variant: None,
        attachment_ids: Vec::new(),
        worktree: None,
    };
    let parent = AdmittedRunRequest::from_intent(intent(Some(chat_model.clone())));
    let settings = MemorySettings {
        mode: MemoryMode::Agent,
        agent_model: Some(agent_model.clone()),
        context_budget_tokens: 2_000,
        embedding_descriptor: None,
        provider_embedding: None,
    };
    assert_eq!(
        crate::runs::admission::memory_worker_model(&settings, &parent),
        Some(agent_model)
    );
    let chat_own = MemorySettings {
        agent_model: None,
        ..settings.clone()
    };
    assert_eq!(
        crate::runs::admission::memory_worker_model(&chat_own, &parent),
        Some(chat_model)
    );

    let custody = crate::credentials::CredentialCustody::open(
        &fixture.root,
        std::sync::Arc::new(tokio::sync::Mutex::new(())),
    )
    .unwrap();
    let operation = tokio::sync::Mutex::new(());
    let mut worker = AdmittedRunRequest::from_intent(intent(None));
    worker.execution_principal = Some("owner".into());
    worker.tool_policy_revision = Some(0);
    worker.memory_worker = true;
    worker.memory_settings = Some(MemorySettingsSnapshot {
        revision: 1,
        settings,
    });
    let tools =
        crate::tools::registry::declared_tools(&fixture.database, &custody, &operation, &worker)
            .await
            .unwrap()
            .all();
    let names = tools
        .iter()
        .map(|tool| tool.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["memory"]);
    assert_eq!(
        tools[0].parameters["properties"]["operation"]["enum"],
        serde_json::json!(["search", "view", "save", "update", "forget"])
    );
}

#[tokio::test]
async fn read_only_direct_run_gets_memory_search_and_view_only() {
    use crate::runs::context::AdmittedRunRequest;
    use kanto_contracts::runs::{access::AccessScope, AgentChatIntent, AgentRunMode};

    let fixture = crate::storage::db::test_support::Fixture::sqlite().await;
    crate::storage::db::test_support::seed_user(&fixture.database, "owner").await;
    let custody = crate::credentials::CredentialCustody::open(
        &fixture.root,
        std::sync::Arc::new(tokio::sync::Mutex::new(())),
    )
    .unwrap();
    let operation = tokio::sync::Mutex::new(());
    let mut request = AdmittedRunRequest::from_intent(AgentChatIntent {
        codemode: None,
        project_directory_id: None,
        preferred_account_id: None,
        model_selection: None,
        chat_id: 7,
        bot_id: None,
        access_scope: AccessScope::ReadOnly,
        mode: AgentRunMode::Build,
        prompt: "What do you know about me?".into(),
        agent_id: None,
        preferred_provider_id: None,
        preferred_model_id: None,
        thinking_variant: None,
        speed_variant: None,
        attachment_ids: Vec::new(),
        worktree: None,
    });
    request.execution_principal = Some("owner".into());
    request.tool_policy_revision = Some(0);
    request.configuration = Some(Box::new(Default::default()));
    request.memory_settings = Some(MemorySettingsSnapshot {
        revision: 1,
        settings: MemorySettings {
            mode: MemoryMode::Direct,
            agent_model: None,
            context_budget_tokens: 2_000,
            embedding_descriptor: None,
            provider_embedding: None,
        },
    });
    for worker in [false, true] {
        request.memory_worker = worker;
        request.memory_settings.as_mut().unwrap().settings.mode = if worker {
            MemoryMode::Agent
        } else {
            MemoryMode::Direct
        };
        let tools = crate::tools::registry::declared_tools(
            &fixture.database,
            &custody,
            &operation,
            &request,
        )
        .await
        .unwrap()
        .all();
        let memory = tools
            .iter()
            .filter(|tool| tool.name == "memory")
            .collect::<Vec<_>>();
        assert_eq!(memory.len(), 1);
        assert_eq!(
            memory[0].parameters["properties"]["operation"]["enum"],
            serde_json::json!(["search", "view"])
        );

        let call = |arguments: serde_json::Value| kanto_contracts::providers::wire::ToolCall {
            id: "call".into(),
            name: "memory".into(),
            arguments,
        };
        assert!(crate::policy::access::require_tool(
            &request,
            &call(serde_json::json!({"operation": "search", "query": "tea"}))
        )
        .is_ok());
        for operation in ["save", "update", "forget"] {
            assert!(
                crate::policy::access::require_tool(
                    &request,
                    &call(serde_json::json!({"operation": operation}))
                )
                .is_err(),
                "{operation} needs write access"
            );
        }
    }
}

#[tokio::test]
async fn an_oversized_pin_does_not_hide_smaller_pins() {
    let fixture = Fixture::new("oversized-pin").await;
    fixture.set_mode(MemoryMode::Agent, 256).await;
    // The user-wide record sorts first but is too large for the room; the chat's note still fits.
    fixture
        .remember(
            7,
            "Chat goal",
            "",
            MemoryScope::Session,
            true,
            "Ship the release",
        )
        .await;
    fixture
        .remember(
            7,
            "Long notes",
            "",
            MemoryScope::User,
            true,
            &"x".repeat(3_000),
        )
        .await;
    let profile = fixture.profile_text(7).await.expect("a profile");
    assert!(profile.contains("Ship the release"));
    assert!(profile.len() <= 256 * 4);
}

#[tokio::test]
async fn folder_names_and_folder_views_do_not_depend_on_the_recent_record_window() {
    let fixture = Fixture::new("folder-window").await;
    fixture.set_mode(MemoryMode::Direct, 2_000).await;
    let pool = fixture.database.sqlite_pool().expect("sqlite fixture");
    // More recent records than one record scan reads, then one older record in a nested folder.
    sqlx::query("with recursive n(i) as (select 1 union all select i+1 from n where i<1001) insert into memory_versions(id,version,scope_kind,scope_id,owner_id,title,folder,kind,content,lifecycle,provenance_json,sources_json,updated_at) select 'bulk-'||i,1,'user',0,'owner','Bulk','bulk','fact','x','active','\"user\"','[]','2026-10-14 00:00:00' from n")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("insert into memory_versions(id,version,scope_kind,scope_id,owner_id,title,folder,kind,content,lifecycle,provenance_json,sources_json,updated_at) values('old-health',1,'user',0,'owner','Checkup','personal/health','fact','Annual','active','\"user\"','[]','2000-01-01 00:00:00')")
        .execute(pool)
        .await
        .unwrap();
    let profile = fixture.profile_text(7).await.expect("a profile");
    assert!(
        profile.contains("Saved folders: bulk, personal."),
        "{profile}"
    );
    let view = fixture
        .tool(
            7,
            args(serde_json::json!({"operation":"view","folder":"personal"})),
        )
        .await
        .unwrap();
    assert!(view.contains("Subfolders: health"), "{view}");
}

#[tokio::test]
async fn memory_agent_keeps_its_memory_tool_under_scripting() {
    use crate::runs::context::AdmittedRunRequest;
    use kanto_contracts::configuration::{AppPreferences, Codemode, Configuration};
    use kanto_contracts::runs::{access::AccessScope, AgentChatIntent, AgentRunMode};

    let fixture = crate::storage::db::test_support::Fixture::sqlite().await;
    crate::storage::db::test_support::seed_user(&fixture.database, "owner").await;
    let settings = MemorySettings {
        mode: MemoryMode::Agent,
        agent_model: None,
        context_budget_tokens: 2_000,
        embedding_descriptor: None,
        provider_embedding: None,
    };
    let custody = crate::credentials::CredentialCustody::open(
        &fixture.root,
        std::sync::Arc::new(tokio::sync::Mutex::new(())),
    )
    .unwrap();
    let operation = tokio::sync::Mutex::new(());
    let mut worker = AdmittedRunRequest::from_intent(AgentChatIntent {
        codemode: None,
        project_directory_id: None,
        preferred_account_id: None,
        model_selection: None,
        chat_id: 7,
        bot_id: None,
        access_scope: AccessScope::FullAccess,
        mode: AgentRunMode::Build,
        prompt: "Ada is my name".into(),
        agent_id: None,
        preferred_provider_id: None,
        preferred_model_id: None,
        thinking_variant: None,
        speed_variant: None,
        attachment_ids: Vec::new(),
        worktree: None,
    });
    worker.execution_principal = Some("owner".into());
    worker.tool_policy_revision = Some(0);
    worker.memory_worker = true;
    worker.memory_settings = Some(MemorySettingsSnapshot {
        revision: 1,
        settings,
    });
    worker.configuration = Some(Box::new(Configuration {
        preferences: AppPreferences {
            codemode: Codemode::Only,
            ..Default::default()
        },
        ..Default::default()
    }));
    let tools =
        crate::tools::registry::definitions(&fixture.database, &custody, &operation, &worker)
            .await
            .unwrap();
    let names = tools
        .iter()
        .map(|tool| tool.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["memory"], "the memory agent is not wrapped in exec");
}

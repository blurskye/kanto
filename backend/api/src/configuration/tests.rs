use super::*;

/// The admitted snapshot's frozen configuration is backend state; tests read it
/// through the serialized snapshot instead of private runtime fields.
fn frozen_configuration(request: &crate::agent_runtime::AdmittedRunRequest) -> Configuration {
    let value = serde_json::to_value(request).unwrap();
    serde_json::from_value(value["configuration"].clone()).unwrap()
}

#[test]
fn configuration_in_owned_process() {
    if std::env::var_os("KANTO_CONFIGURATION_FIXTURE").is_some() {
        tokio::runtime::Runtime::new().unwrap().block_on(check());
        return;
    }
    let directory = crate::test_directory::TestDirectory::new("kanto-configuration");
    let root = directory.to_path_buf();
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "configuration::tests::configuration_in_owned_process",
            "--nocapture",
        ])
        .env("KANTO_CONFIGURATION_FIXTURE", "1")
        .env("KANTO_SERVER_NAME", "Fixture machine")
        .env("HOME", &root)
        .env("KANTO_DATA_DIR", &root)
        .env("XDG_DATA_HOME", &root)
        .env("XDG_CONFIG_HOME", &root)
        .env("XDG_CACHE_HOME", &root)
        .env_remove("KANTO_DATABASE_URL")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "Owned configuration fixture failed:\n{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
}
async fn check() {
    use crate::{auth::http::HttpState, host, resources::RuntimeResourceScope};
    use kanto_client::configuration::ConfigurationConnection;
    use kanto_client::connection::ClientError;
    use kanto_runtime::storage::installed::DurableStore;
    let store = DurableStore::connect("sqlite::memory:").await.unwrap();
    let installation =
        std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).join("installation");
    let resources =
        crate::resources::RuntimeResources::from_store(store.clone(), &installation).unwrap();
    let hash = store
        .identity()
        .hash_password("owned configuration password")
        .await
        .unwrap();
    store
        .identity()
        .create_initial_admin("owner", "owner", &hash, 1)
        .await
        .unwrap();
    let pool = store.database.sqlite_pool().expect("SQLite fixture");
    sqlx::query("insert into users(id,username,role,enabled,created_at,updated_at) values('member','member','member',true,1,1)").execute(pool).await.unwrap();
    let now = kanto_runtime::storage::unix_timestamp().unwrap() as i64;
    let owner = store.identity().issue_session("owner", now).await.unwrap();
    let member = store.identity().issue_session("member", now).await.unwrap();
    let caller = kanto_runtime::identity::caller::AuthenticatedCaller::from_session(
        resources.clone(),
        owner.token.clone(),
    )
    .await
    .unwrap();
    let provider_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let provider_origin = format!("http://{}", provider_listener.local_addr().unwrap());
    let provider_app = dioxus::server::axum::Router::new()
        .route("/models", dioxus::server::axum::routing::get(|| async {
            dioxus::server::axum::Json(serde_json::json!({"data":[{"id":"fixture-model","limit":{"context":100000,"output":1000},
                "modalities":{"input":["text"],"output":["text"]},"tool_call":true,"reasoning":false}]}))
        }))
        .route("/infer", dioxus::server::axum::routing::post(|| async { panic!("configuration/queued plan fixture never dispatches inference"); #[allow(unreachable_code)] "" }));
    let provider = tokio::spawn(async move {
        dioxus::server::axum::serve(provider_listener, provider_app)
            .await
            .unwrap();
    });
    kanto_runtime::providers::accounts::service::connect_account(&store.database, &resources.credentials, "owner",
        &kanto_contracts::providers::accounts::ConnectProviderAccountRequest { region: String::new(),
        method: String::new(),
            operation_id:"configuration-connect".into(), expected_revision:None,
            id:"fixture-account".into(), provider_id:"custom".into(), label:"Disposable configuration fixture".into(),
            credential:serde_json::json!({"api_key":"fixture-only","models_url":format!("{provider_origin}/models"),
                "inference_url":format!("{provider_origin}/infer"),"protocol":"openai_compatible"}).to_string(),
        }, &caller).await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let security = HttpState::new(&store, installation, &origin).unwrap();
    let original_runtime = security.runtime_id.clone();
    let router = host::router(host::headless_frontend(), resources.clone(), security);
    let server = tokio::spawn(async move {
        dioxus::server::axum::serve(listener, router).await.unwrap();
    });
    let a = kanto_client::http::HttpConnection::new(&origin, &owner.token).unwrap();
    let b = kanto_client::http::HttpConnection::new(&origin, &member.token).unwrap();
    // Simulate the existing production snapshot format in this disposable store.
    // Reading its default label must not rewrite instructions or advance revision.
    let (revision, payload) =
        kanto_runtime::storage::db::queries::configuration::load(&store.database)
            .await
            .unwrap();
    let mut legacy: serde_json::Value = serde_json::from_str(&payload).unwrap();
    legacy.as_object_mut().unwrap().remove("machine_name");
    let payload = serde_json::to_string(&legacy).unwrap();
    kanto_runtime::storage::db::queries::configuration::save(
        &store.database,
        revision,
        &payload,
        revision,
    )
    .await
    .unwrap();
    let initial = a.load_configuration().await.unwrap();
    assert_eq!(initial.machine_name.as_deref(), Some("Fixture machine"));
    assert_eq!(
        kanto_runtime::storage::db::queries::configuration::load(&store.database)
            .await
            .unwrap(),
        (revision, payload)
    );
    let original_preferences = initial.preferences.clone();
    let mut rename = initial.clone();
    rename.machine_name = Some("  Office workstation  ".into());
    assert!(matches!(
        b.save_configuration(rename.clone()).await,
        Err(ClientError::Forbidden)
    ));
    let renamed = a.save_configuration(rename).await.unwrap();
    assert_eq!(renamed.machine_name.as_deref(), Some("Office workstation"));
    assert_eq!(renamed.preferences, original_preferences);
    assert_eq!(a.load_configuration().await.unwrap(), renamed);
    assert!(matches!(
        a.save_configuration(initial).await,
        Err(ClientError::Conflict)
    ));
    // An installed older client does not know the additive field. Its unrelated
    // configuration save must retain the canonical name rather than reset it.
    let mut older_client = renamed.clone();
    older_client.machine_name = None;
    let preserved = a.save_configuration(older_client).await.unwrap();
    assert_eq!(preserved.machine_name, renamed.machine_name);
    for name in [
        "".to_owned(),
        "   ".into(),
        "a".repeat(65),
        "bad\nname".into(),
    ] {
        let mut invalid = preserved.clone();
        invalid.machine_name = Some(name);
        assert!(a.save_configuration(invalid).await.is_err());
        assert_eq!(a.load_configuration().await.unwrap(), preserved);
    }
    let initial = a.load_configuration().await.unwrap();
    // Settings and inspection exercise the selected authenticated transport, not
    // a generated server function called without its bound session.
    let observed = a.context_memory_settings().await.unwrap();
    use kanto_client::context_memory::original::{reference, MemoryOperationsConnection};
    use kanto_contracts::memory::operations::*;
    let intent = MemoryOperationIntent::Settings(SaveMemorySettings {
        operation_id: "configuration-original-memory-save".into(),
        value: observed.clone(),
    });
    let submitted = SubmitMemoryOperation {
        reference: reference(original_runtime.clone(), &intent).unwrap(),
        intent,
    };
    let receipt = a.submit_memory_operation(submitted.clone()).await.unwrap();
    assert!(receipt.matches(&submitted));
    let MemoryOperationOutcome::ConfirmedSettings(saved) = receipt.outcome else {
        panic!("actual memory CAS must save");
    };
    assert_eq!(saved.revision, observed.revision + 1);
    assert_eq!(saved.settings, observed.settings);
    assert_eq!(a.context_memory_settings().await.unwrap(), saved);
    let intent = MemoryOperationIntent::Settings(SaveMemorySettings {
        operation_id: "configuration-original-memory-stale".into(),
        value: observed,
    });
    let stale = SubmitMemoryOperation {
        reference: reference(original_runtime, &intent).unwrap(),
        intent,
    };
    let refused = a.submit_memory_operation(stale.clone()).await.unwrap();
    assert!(refused.matches(&stale));
    assert!(matches!(
        refused.outcome,
        MemoryOperationOutcome::Refused(MemoryOperationRefusal::VersionConflict)
    ));
    assert_eq!(a.context_memory_settings().await.unwrap(), saved);
    a.load_infrastructure_settings().await.unwrap();
    assert!(matches!(
        b.context_memory_settings().await,
        Err(ClientError::Forbidden)
    ));
    let inspect_chat = store.create_chat("Inspection transport").await.unwrap();
    kanto_runtime::conversations::inspection::record(
        &store.database,
        inspect_chat,
        "System prompt",
        "system",
        "Actual captured instructions",
    )
    .await
    .unwrap();
    let inspect = kanto_contracts::inspection::InspectionRequest {
        chat_id: inspect_chat,
        ..Default::default()
    };
    assert_eq!(
        a.inspect_context(inspect.clone()).await.unwrap().injections[0].text,
        "Actual captured instructions"
    );
    assert!(matches!(
        b.inspect_context(inspect).await,
        Err(ClientError::Forbidden)
    ));
    assert!(matches!(
        b.load_configuration().await,
        Err(ClientError::Forbidden)
    ));
    assert!(matches!(
        b.save_configuration(initial.clone()).await,
        Err(ClientError::Forbidden)
    ));
    let mut proposed = initial.clone();
    // Explicit finite consent for the genuinely admitted queued plan below;
    // never insert a historical run or a synthetic post-acceptance ledger.
    proposed.preferences.chat_budget = Some(kanto_contracts::configuration::OrdinaryChatBudget {
        model_attempts: 2,
        tool_calls: 0,
        elapsed_seconds: 120,
    });
    proposed.preferences.search = kanto_contracts::configuration::SearchSettings {
        mode: kanto_contracts::configuration::SearchMode::Raw,
        providers: vec!["openai".into(), "claude".into()],
        combine_model: Some(kanto_contracts::configuration::SearchModel {
            provider_id: "openai".into(),
            model_id: "search-summary".into(),
        }),
        model_overrides: [("claude-*".into(), "claude".into())].into(),
    };
    let expected_search = proposed.preferences.search.clone();
    proposed.preferences.custom_instructions = "Frozen configuration fixture".into();
    proposed.preferences.subagents_enabled = false;
    proposed.preferences.compaction = kanto_contracts::configuration::CompactionMode::Native;
    proposed.preferences.codemode = kanto_contracts::configuration::Codemode::Only;
    proposed.agents[0].prompt = "This agent's system instructions".into();
    proposed.agents[0].tail = Some(kanto_contracts::configuration::TailFile {
        path: "context/tail.md".into(),
        every_turns: 7,
    });
    let frozen = a.save_configuration(proposed).await.unwrap();
    assert_eq!(
        {
            let saved = a.load_configuration().await.unwrap();
            assert_eq!(saved.preferences.search, expected_search);
            saved.preferences.compaction
        },
        kanto_contracts::configuration::CompactionMode::Native
    );
    assert_eq!(
        a.load_configuration().await.unwrap().preferences.codemode,
        kanto_contracts::configuration::Codemode::Only
    );
    assert_eq!(frozen.revision, initial.revision + 1);
    assert_eq!(
        a.load_configuration().await.unwrap().agents[0]
            .tail
            .as_ref()
            .unwrap()
            .every_turns,
        7
    );
    assert_eq!(frozen.agents[0].prompt, "This agent's system instructions");
    assert!(matches!(
        a.save_configuration(initial).await,
        Err(ClientError::Conflict)
    ));
    let fixture_chat = store
        .create_chat("Frozen configuration fixture")
        .await
        .unwrap();
    let request: crate::agent_runtime::AdmittedRunRequest = serde_json::from_value(serde_json::json!({"chat_id":fixture_chat,"prompt":"fixture","configuration":frozen,"execution_principal":"owner","access_scope":"full_access","instructions":"Frozen configuration fixture instructions","catalog_revision":1,"preferred_provider_id":"custom","preferred_model_id":"fixture-model","preferred_account_id":"fixture-account"})).unwrap();
    let default_tools = resources
        .scope(crate::agent_tools::declared_tools(&request))
        .await
        .unwrap();
    assert!(!default_tools
        .iter()
        .any(|tool| tool.name.contains("delegate")));
    assert!(default_tools.iter().any(|tool| tool.name == "grep"));
    assert!(default_tools.iter().any(|tool| tool.name == "glob"));
    // Memory remains explicitly disabled; text mentioning memory creates no grant.
    assert!(!default_tools.iter().any(|tool| tool.name == "memory"));
    assert!(!default_tools
        .iter()
        .any(|tool| tool.name == "set_chat_title"));
    // The todo list is small and useful in any longer task, so no wording is needed to offer it.
    assert!(default_tools.iter().any(|tool| tool.name == "todo_write"));
    let routine_reminder = crate::agent_runtime::rebind_admitted(&request, |value| {
        value["prompt"] = serde_json::json!("Remember to run the focused test after editing.")
    });
    // A routine reminder must not enable the disabled memory executor.
    assert!(!resources
        .scope(crate::agent_tools::declared_tools(&routine_reminder))
        .await
        .unwrap()
        .iter()
        .any(|tool| tool.name == "memory"));
    let explicit = crate::agent_runtime::rebind_admitted(&request, |value| {
        value["prompt"] = serde_json::json!("Remember this decision and rename this chat.")
    });
    let explicit_tools = resources
        .scope(crate::agent_tools::declared_tools(&explicit))
        .await
        .unwrap();
    assert!(!explicit_tools.iter().any(|tool| tool.name == "memory"));
    let plan = crate::agent_runtime::rebind_admitted(&explicit, |value| {
        value["mode"] = serde_json::json!("plan");
        value["goal"] =
            serde_json::json!({"chat_id":1,"revision":1,"value":"Plan this goal before execution"})
    });
    let context = resources
        .run_context()
        .with_authenticated_admission(caller.clone());
    let intent = serde_json::from_value(serde_json::json!({
        "chat_id":fixture_chat, "prompt":plan.prompt(), "mode":"plan", "access_scope":"full_access",
        "preferred_provider_id":"custom", "preferred_model_id":"fixture-model", "preferred_account_id":"fixture-account",
    })).unwrap();
    kanto_runtime::configuration::queue_saved_chat_fixture(&context, intent, "plan-authority-test")
        .await
        .unwrap();
    let plan = kanto_runtime::runs::service::load_execution_fixture(
        &store.database,
        "plan-authority-test",
    )
    .await
    .unwrap()
    .unwrap()
    .1;
    kanto_runtime::runs::lifecycle::mark_running(&store.database, "plan-authority-test")
        .await
        .unwrap();
    let plan_tools = resources
        .scope(crate::agent_tools::declared_tools(&plan))
        .await
        .unwrap();
    assert_eq!(
        resources
            .scope(crate::agent_tools::definitions(&plan))
            .await
            .unwrap()
            .iter()
            .map(|tool| tool.name.as_str())
            .collect::<Vec<_>>(),
        vec![
            "subagent_list",
            "glob",
            "grep",
            "file_read",
            "web_fetch",
            "read_attachment",
            "propose_plan"
        ],
        "plan mode keeps inspection tools and cannot use exec or mutation tools"
    );
    let calls = std::sync::atomic::AtomicUsize::new(0);
    for name in [
        "file_patch",
        "command_run",
        "exec",
        "todo_write",
        "memory",
        "subagent_start",
    ] {
        let result = resources
            .scope(crate::agent_tools::execute(
                &plan,
                fixture_chat,
                "plan-authority-test",
                0,
                &crate::provider_client::ToolCall {
                    id: name.into(),
                    name: name.into(),
                    arguments: serde_json::json!({}),
                },
                &calls,
                &plan_tools,
            ))
            .await;
        assert!(!result.ok, "{name} unexpectedly executed in plan mode");
        // Plan mode is rejected by policy before the declaration check; either
        // message is a correct refusal, and no tool may execute.
        assert!(
            result.output.contains("not declared")
                || result
                    .output
                    .contains(&format!("Planning mode cannot run `{name}`")),
            "{name}: {}",
            result.output
        );
    }
    let mut newer = frozen.clone();
    newer.preferences.subagents_enabled = true;
    newer.preferences.codemode = kanto_contracts::configuration::Codemode::Off;
    newer.preferences.compaction = kanto_contracts::configuration::CompactionMode::Harness;
    newer.agents[0].is_subagent = true;
    let newer = a.save_configuration(newer).await.unwrap();
    assert_eq!(
        frozen_configuration(&request).preferences.codemode,
        kanto_contracts::configuration::Codemode::Only
    );
    assert_eq!(
        resources
            .scope(crate::agent_tools::definitions(&request))
            .await
            .unwrap()
            .iter()
            .map(|t| t.name.as_str())
            .collect::<Vec<_>>(),
        vec!["exec"]
    );
    assert_eq!(
        frozen_configuration(&request).preferences.compaction,
        kanto_contracts::configuration::CompactionMode::Native,
        "Compaction policy stays frozen for submitted work"
    );
    assert!(
        !resources
            .scope(crate::agent_tools::definitions(&request))
            .await
            .unwrap()
            .iter()
            .any(|t| t.name.contains("delegate")),
        "new permission must not enter frozen work"
    );
    assert_eq!(frozen_configuration(&request).revision, frozen.revision);
    sqlx::query("create trigger fail_configuration before update on machine_configuration begin select raise(abort,'owned fixture'); end").execute(pool).await.unwrap();
    let mut failed = newer.clone();
    failed.preferences.display_name = "must not partially publish".into();
    assert!(a.save_configuration(failed).await.is_err());
    assert_eq!(a.load_configuration().await.unwrap(), newer);
    sqlx::query("drop trigger fail_configuration")
        .execute(pool)
        .await
        .unwrap();
    kanto_runtime::configuration::service::migrate(&store.database)
        .await
        .unwrap();
    assert_eq!(
        kanto_runtime::configuration::service::current(&store.database)
            .await
            .unwrap(),
        newer,
        "migration must not reseed an existing revision"
    );
    let mut invalid = newer.clone();
    invalid.agents.push(invalid.agents[0].clone());
    assert!(matches!(
        a.save_configuration(invalid).await,
        Err(ClientError::InvalidRequest
            | ClientError::Refused {
                status: 400 | 422,
                ..
            })
    ));
    assert_eq!(
        kanto_runtime::configuration::service::current(&store.database)
            .await
            .unwrap(),
        newer
    );

    // The UI's reviewed move uses this same authenticated CAS: one publication
    // removes the global source and installs the selected agent instructions.
    let source = newer.preferences.custom_instructions.clone();
    let mut moved = newer.clone();
    moved.preferences.custom_instructions.clear();
    moved.agents[0].prompt = format!("{}\n\n{}", source.trim(), newer.agents[0].prompt.trim());
    let migrated = a.save_configuration(moved.clone()).await.unwrap();
    moved.revision += 1;
    assert_eq!(migrated, moved);
    assert_eq!(a.load_configuration().await.unwrap(), moved);
    assert!(matches!(
        a.save_configuration(newer.clone()).await,
        Err(ClientError::Conflict)
    ));
    assert_eq!(
        a.load_configuration().await.unwrap(),
        moved,
        "a stale client cannot resurrect the global prompt"
    );
    let assembled = kanto_runtime::runs::coordinator::system_prompt(
        &migrated.preferences.custom_instructions,
        Some(migrated.agents[0].prompt.clone()),
        None,
    );
    assert_eq!(
        assembled.matches(&source).count(),
        1,
        "the actual runtime assembly injects the moved text once"
    );
    let other_agent = kanto_runtime::runs::coordinator::system_prompt(
        &migrated.preferences.custom_instructions,
        Some("Another agent".into()),
        None,
    );
    assert!(
        !other_agent.contains(&source),
        "the reviewed scope change is not copied into every agent"
    );
    assert_eq!(
        frozen_configuration(&request),
        frozen,
        "existing accepted work keeps its frozen instructions"
    );
    assert!(resources
        .shutdown_owned_work(std::time::Duration::from_secs(3))
        .await
        .clean());
    server.abort();
    let _ = server.await;
    provider.abort();
    let _ = provider.await;
    println!(
        "authorization, CAS, atomic failure, repeat migration and frozen delegation checked; no inference"
    );
}

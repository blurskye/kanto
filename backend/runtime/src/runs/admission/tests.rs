//! Existing admission tests extracted without changing production preparation.
use super::*;
#[path = "tests/budget_tests.rs"]
mod budget_tests;
#[path = "tests/contention_tests.rs"]
pub(super) mod contention_tests;
#[path = "tests/original_fixture.rs"]
mod original_fixture;
#[path = "tests/settings_consumers_tests.rs"]
mod settings_consumers_tests;
#[path = "tests/submission_tests.rs"]
mod submission_tests;

pub(super) fn fixture_chat_budget_policy() -> ChatBudgetPolicy {
    Arc::new(|tx, scope| {
        Box::pin(async move {
            anyhow::ensure!(
                chat_admission::principal_enabled(tx, &scope.principal_id).await?,
                "Disposable configured chat policy lost its current owner."
            );
            // Explicit disposable policy, not a production default or a grant.
            Ok(ChatBudgetLimits {
                model_attempts: 3,
                tool_calls: 2,
                elapsed_seconds: 60,
            })
        })
    })
}

fn intent(provider: Option<&str>, model: Option<&str>, account: Option<&str>) -> AgentChatIntent {
    AgentChatIntent {
        codemode: None,
        project_directory_id: None,
        preferred_account_id: account.map(str::to_owned),
        model_selection: None,
        chat_id: 0,
        bot_id: None,
        access_scope: kanto_contracts::runs::access::AccessScope::WorkspaceWrite,
        mode: kanto_contracts::runs::AgentRunMode::Build,
        prompt: "inspect".into(),
        agent_id: None,
        preferred_provider_id: provider.map(str::to_owned),
        preferred_model_id: model.map(str::to_owned),
        thinking_variant: None,
        speed_variant: None,
        attachment_ids: Vec::new(),
        worktree: None,
    }
}

#[test]
fn saved_bot_supplies_omitted_agent_model_and_reasoning_but_explicit_pins_win() {
    let bot: kanto_contracts::bots::Bot = serde_json::from_value(serde_json::json!({
        "id":"bot", "name":"Bot", "icon":"agent", "instructions":"Bot prompt", "agent_id":"writer",
        "provider":"bot-provider", "model":"bot-model", "thinking_variant":"Default",
        "ask_first":["commands"], "revision":1, "created_at":1
    }))
    .unwrap();
    let mut config = configuration_with_agents(&[("coding", true), ("writer", true)]);
    for chat in [0, 7] {
        let mut request = AdmittedRunRequest::from_intent(intent(None, None, None));
        request.chat_id = chat;
        apply_bot_selection(&mut request, &bot, AdmissionScope::Conversation).unwrap();
        apply_saved_selection(&mut request, &config).unwrap();
        apply_default_agent(&mut request, &config);
        assert_eq!(request.agent_id(), Some("writer"));
        assert_eq!(request.preferred_provider_id(), Some("bot-provider"));
        assert_eq!(request.preferred_model_id(), Some("bot-model"));
        assert!(request.thinking_variant.is_some());
    }
    let mut explicit =
        AdmittedRunRequest::from_intent(intent(Some("explicit"), Some("model"), None));
    explicit.agent_id = Some("coding".into());
    apply_bot_selection(&mut explicit, &bot, AdmissionScope::Conversation).unwrap();
    assert_eq!(explicit.agent_id(), Some("coding"));
    assert_eq!(explicit.preferred_provider_id(), Some("explicit"));
    config.agents.retain(|agent| agent.id != "writer");
    let mut missing = AdmittedRunRequest::from_intent(intent(None, None, None));
    apply_bot_selection(&mut missing, &bot, AdmissionScope::Conversation).unwrap();
    assert!(apply_saved_selection(&mut missing, &config).is_err());
}

#[test]
fn pin_shape_requires_provider_with_model_and_account() {
    assert!(validate_intent(&intent(None, None, None)).is_ok());
    assert!(validate_intent(&intent(Some("provider"), None, None)).is_ok());
    assert!(validate_intent(&intent(Some("provider"), Some("model"), Some("account"))).is_ok());
    assert!(validate_intent(&intent(None, Some("model"), None)).is_err());
    assert!(validate_intent(&intent(None, None, Some("account"))).is_err());
    assert!(validate_intent(&intent(Some(" "), Some("model"), None)).is_err());
    assert!(validate_intent(&intent(Some("provider"), Some(" "), None)).is_err());
}

fn configuration_with_agents(
    agents: &[(&str, bool)],
) -> kanto_contracts::configuration::Configuration {
    kanto_contracts::configuration::Configuration {
        agents: agents
            .iter()
            .map(
                |(id, is_main)| kanto_contracts::configuration::StoredAgent {
                    tools: None,
                    id: (*id).into(),
                    name: (*id).into(),
                    is_main_agent: *is_main,
                    is_subagent: false,
                    description: String::new(),
                    icon: "agent".into(),
                    provider: String::new(),
                    model: String::new(),
                    default_thinking_variant: "Default".into(),
                    prompt: String::new(),
                    tail: None,
                    model_selection: None,
                },
            )
            .collect(),
        ..Default::default()
    }
}

#[test]
fn role_selection_accepts_only_profiles_enabled_for_that_role() {
    for (main, subagent) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut configuration = configuration_with_agents(&[("profile", main)]);
        configuration.agents[0].is_subagent = subagent;
        let mut request =
            AdmittedRunRequest::from_intent(intent(Some("provider"), Some("model"), None));
        request.agent_id = Some("profile".into());
        assert_eq!(
            apply_saved_selection(&mut request, &configuration).is_ok(),
            main
        );
        assert_eq!(
            crate::runs::workers::delegation_tool(&configuration.agents).is_some(),
            subagent
        );
    }
}

#[test]
fn continuation_of_a_chat_saved_without_an_agent_uses_the_default_agent() {
    // A chat whose first run had no agent saves an empty agent id. Continuing it
    // takes the default main agent, the same as a new chat does.
    let mut continued = intent(Some("custom"), Some("fixture-model"), None);
    continued.chat_id = 7;
    continued.agent_id = Some(String::new());
    let mut request = AdmittedRunRequest::from_intent(continued);
    apply_default_agent(
        &mut request,
        &configuration_with_agents(&[("writer", true), ("coding", true)]),
    );
    assert_eq!(request.agent_id(), Some("coding"));
}

#[test]
fn run_without_an_agent_takes_the_first_main_agent_when_sisyphus_is_gone() {
    let mut request = AdmittedRunRequest::from_intent(intent(None, None, None));
    apply_default_agent(
        &mut request,
        &configuration_with_agents(&[("helper", false), ("writer", true)]),
    );
    assert_eq!(request.agent_id(), Some("writer"));
}

#[test]
fn run_without_an_agent_keeps_no_agent_when_no_main_agent_is_left() {
    let mut request = AdmittedRunRequest::from_intent(intent(None, None, None));
    apply_default_agent(
        &mut request,
        &configuration_with_agents(&[("helper", false)]),
    );
    assert_eq!(request.agent_id(), None);
}

#[test]
fn public_intent_rejects_backend_authority_fields() {
    let intent: AgentChatIntent = serde_json::from_str(
        r#"{"chat_id":4,"prompt":"hello","workspace_id":"dir","access_scope":"workspace_write"}"#,
    )
    .unwrap();
    assert_eq!(intent.chat_id, 4);
    assert_eq!(intent.project_directory_id.as_deref(), Some("dir"));
    for forbidden in [
        r#"{"prompt":"x","access_scope":"workspace_write","execution_principal":"owner"}"#,
        r#"{"prompt":"x","access_scope":"workspace_write","instructions":"rules"}"#,
        r#"{"prompt":"x","access_scope":"workspace_write","configuration":null}"#,
        r#"{"prompt":"x","access_scope":"workspace_write","attachments":[]}"#,
        r#"{"prompt":"x","access_scope":"workspace_write","tool_accounts":{}}"#,
        r#"{"prompt":"x","access_scope":"workspace_write","goal":null}"#,
        r#"{"prompt":"x","access_scope":"workspace_write","catalog_revision":1}"#,
    ] {
        assert!(
            serde_json::from_str::<AgentChatIntent>(forbidden).is_err(),
            "ingress must reject backend authority field: {forbidden}"
        );
    }
}

#[test]
fn stored_snapshot_decode_requires_verified_principal_and_preserves_pins() {
    let mut request =
        AdmittedRunRequest::from_intent(intent(Some("provider"), Some("model"), Some("account")));
    request.execution_principal = Some("owner".into());
    request.instructions = Some("rules".into());
    let encoded = request.encode_snapshot().unwrap();
    let decoded = AdmittedRunRequest::decode_stored_snapshot(&encoded).unwrap();
    assert_eq!(decoded.execution_principal(), Some("owner"));
    assert_eq!(decoded.preferred_provider_id(), Some("provider"));
    assert_eq!(decoded.preferred_model_id(), Some("model"));
    assert_eq!(decoded.preferred_account_id(), Some("account"));
    assert_eq!(
        decoded.access_scope(),
        Some(kanto_contracts::runs::access::AccessScope::WorkspaceWrite)
    );
    assert!(AdmittedRunRequest::decode_stored_snapshot("{}").is_err());
}

#[test]
fn assembled_snapshot_supports_valid_large_configuration_and_has_symmetric_bounds() {
    use kanto_contracts::configuration::{Configuration, StoredAgent};
    let mut request = AdmittedRunRequest::from_intent(intent(None, None, None));
    request.execution_principal = Some("owner".into());
    request.instructions = Some("i".repeat(256 * 1024));
    let mut configuration = Configuration {
        revision: 1,
        ..Configuration::default()
    };
    for index in 0..4 {
        configuration.agents.push(StoredAgent {
            id: format!("agent-{index}"),
            name: format!("Agent {index}"),
            is_main_agent: true,
            is_subagent: true,
            description: String::new(),
            icon: "agent".into(),
            provider: String::new(),
            model: String::new(),
            default_thinking_variant: String::new(),
            prompt: "a".repeat(240 * 1024),
            tools: None,
            tail: None,
            model_selection: None,
        });
    }
    assert!(serde_json::to_vec(&configuration).unwrap().len() <= 1024 * 1024);
    request.configuration = Some(Box::new(configuration));
    let encoded = request.encode_snapshot().unwrap();
    assert!(encoded.len() > 1024 * 1024);
    let decoded = AdmittedRunRequest::decode_stored_snapshot(&encoded).unwrap();
    assert_eq!(decoded.configuration, request.configuration);
    assert_eq!(decoded.instructions, request.instructions);
    request.instructions = Some("x".repeat(8 * 1024 * 1024));
    assert!(request.encode_snapshot().is_err());
    assert!(AdmittedRunRequest::decode_stored_snapshot(&" ".repeat(8 * 1024 * 1024 + 1)).is_err());
}

#[test]
fn admission_preparation_is_not_publicly_reachable() {
    let source = include_str!("../admission.rs");
    for sealed in [
        concat!("pub async fn ", "prepare_agent_chat"),
        concat!("pub async fn ", "prepare_worker"),
    ] {
        assert!(
            !source.contains(sealed),
            "common admission preparation must stay crate-private: {sealed}"
        );
    }
}

async fn admission_fixture() -> Database {
    let database = Database::connect("sqlite::memory:").await.unwrap();
    migrate_admission_fixture(&database).await;
    database
}

async fn migrate_admission_fixture(database: &Database) {
    let pool = database.sqlite_pool().expect("fixture is sqlite");
    sqlx::query("create table if not exists canonical_schema_migrations(version integer primary key,name text not null,applied_at bigint not null)")
        .execute(pool).await.unwrap();
    crate::identity::IdentityService::new(database.clone())
        .migrate()
        .await
        .unwrap();
    sqlx::query("insert into users(id,username,role,enabled,created_at,updated_at) values('owner','owner','admin',true,0,0),('revoked','revoked','admin',false,0,0)")
        .execute(pool).await.unwrap();
    crate::storage::db::queries::conversations::migrate_chat_core(database)
        .await
        .unwrap();
    crate::storage::db::migrations::chat_settings::migrate(database)
        .await
        .unwrap();
    crate::storage::db::queries::conversations::migrate_chat_goals(database)
        .await
        .unwrap();
    crate::storage::db::queries::providers::create_provider_tables(database)
        .await
        .unwrap();
    crate::storage::db::queries::registry::migrate_app_metadata(database)
        .await
        .unwrap();
    crate::bots::migrate_bots(database).await.unwrap();
    crate::storage::db::queries::conversations::migrate_message_attachments(database)
        .await
        .unwrap();
    crate::storage::db::migrations::runs::migrate_agent_runs(database)
        .await
        .unwrap();
    crate::tasks::migrate(database).await.unwrap();
    crate::storage::db::queries::projects::migrate_workspaces(database)
        .await
        .unwrap();
    crate::storage::db::migrations::hooks::migrate(database)
        .await
        .unwrap();
    crate::storage::db::migrations::installed_tool_settings::migrate(database)
        .await
        .unwrap();
    crate::storage::db::queries::machines::migrate(database)
        .await
        .unwrap();
    crate::storage::db::migrations::connectors::migrate(database)
        .await
        .unwrap();
    crate::storage::db::migrations::canonical::migrate(database)
        .await
        .unwrap();
}

async fn run_count(database: &Database) -> i64 {
    sqlx::query_scalar("select count(*) from agent_runs")
        .fetch_one(database.sqlite_pool().expect("fixture is sqlite"))
        .await
        .unwrap()
}

#[tokio::test]
async fn admission_rechecks_the_current_principal_grant() {
    let database = admission_fixture().await;
    let mut tx = database.transaction().await.unwrap();
    assert!(chat_admission::principal_enabled(&mut tx, "owner")
        .await
        .unwrap());
    assert!(!chat_admission::principal_enabled(&mut tx, "revoked")
        .await
        .unwrap());
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn recovery_denies_revoked_principal_and_preserves_frozen_pins() {
    let database = admission_fixture().await;
    let identity = crate::identity::IdentityService::new(database.clone());
    let now = i64::try_from(crate::storage::unix_timestamp().unwrap()).unwrap();
    let original = identity.issue_session("owner", now).await.unwrap();
    let owner = identity
        .authenticate(&original.token, now)
        .await
        .unwrap()
        .unwrap();
    let chat = crate::storage::db::queries::conversations::create_chat(&database, "recovery")
        .await
        .unwrap();
    let mut request = AdmittedRunRequest::from_intent(intent(
        Some("frozen-provider"),
        Some("frozen-model"),
        Some("frozen-account"),
    ));
    request.execution_principal = Some(owner.user_id().to_owned());
    request.instructions = Some("frozen rules".into());
    let encoded = request.encode_snapshot().unwrap();
    let mut tx = database.transaction().await.unwrap();
    chat_admission::insert_run(&mut tx, "recovery-run", chat, &encoded)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let recovered =
        crate::runs::service::load_authorized_execution(&database, &owner, "recovery-run")
            .await
            .unwrap()
            .expect("an enabled principal recovers its run");
    assert_eq!(recovered.1.execution_principal(), Some("owner"));
    assert_eq!(recovered.1.preferred_provider_id(), Some("frozen-provider"));
    assert_eq!(recovered.1.preferred_model_id(), Some("frozen-model"));
    assert_eq!(recovered.1.preferred_account_id(), Some("frozen-account"));
    sqlx::query("update users set enabled=false where id='owner'")
        .execute(database.sqlite_pool().unwrap())
        .await
        .unwrap();
    assert!(
        crate::runs::service::load_authorized_execution(&database, &owner, "recovery-run")
            .await
            .is_err(),
        "a disabled principal cannot recover admitted context"
    );
}

#[test]
fn a_refused_request_is_told_apart_from_a_storage_fault() {
    use anyhow::Context;
    assert!(super::is_refusal(&anyhow::anyhow!(
        "No model is chosen for this chat."
    )));
    let fault = anyhow::Error::from(sqlx::Error::RowNotFound).context("Could not accept the run");
    assert!(!super::is_refusal(&fault));
    let io = Err::<(), _>(std::io::Error::other("disk"))
        .context("Could not save")
        .unwrap_err();
    assert!(!super::is_refusal(&io));
}

#[test]
fn a_run_codemode_choice_changes_only_its_own_snapshot() {
    use kanto_contracts::configuration::Codemode;
    let mut saved = configuration_with_agents(&[("coding", true)]);
    saved.preferences.codemode = Codemode::Off;
    let mut chosen = saved.clone();
    apply_run_codemode(&mut chosen, Some(Codemode::Only));
    assert_eq!(chosen.preferences.codemode, Codemode::Only);
    let mut inherited = saved.clone();
    apply_run_codemode(&mut inherited, None);
    assert_eq!(inherited.preferences.codemode, Codemode::Off);
    // The saved machine setting is a separate value and is never rewritten.
    assert_eq!(saved.preferences.codemode, Codemode::Off);
}

#[tokio::test]
async fn direct_model_unavailable_keeps_model_reason_and_dialog_error_type() {
    use kanto_contracts::providers::{catalog::ModelProtocol, pools::ModelSelection};
    let db = crate::storage::db::queries::providers::pools::tests::fixture().await;
    let root = original_fixture::OwnedRoot::new();
    let resources = original_fixture::resources(&db, root.path());
    for (model, protocol, reason) in [
        (
            "missing-model",
            ModelProtocol::OpenAiResponses,
            "Model is no longer offered by this account",
        ),
        (
            "gpt-6",
            ModelProtocol::OpenAiCompatible,
            "Refresh the account's models",
        ),
        (
            "gpt-6",
            ModelProtocol::OpenAiResponses,
            "Account is disabled",
        ),
    ] {
        if reason == "Account is disabled" {
            crate::storage::db::queries::providers::inference::tests::account_enabled(
                &db, "a", false,
            )
            .await;
        }
        let selection = ModelSelection::Direct {
            provider_id: "openai".into(),
            account_id: "a".into(),
            model_id: model.into(),
            protocol,
        };
        let error = resolve_requested_selection(
            &resources.run_context(),
            "owner",
            Some(selection),
            None,
            None,
            None,
            None,
            None,
        )
        .await
        .err()
        .unwrap();
        assert_eq!(error.to_string(), format!("{model}: {reason}."));
        assert!(error.is::<ModelUnavailable>());
    }
}

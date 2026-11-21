//! Real writer predicates only; NO transport/credential/send/native acceptance.
//! The notification adapter is an explicit never-invoked failure sentinel.
use super::*;
use crate::storage::db::queries::runs::chat_admission;
use kanto_contracts::{
    bots::NewBot,
    connectors::{ConnectorService, ExternalDestination},
    runs::AgentChatIntent,
};

struct Fixture {
    resources: RuntimeResources,
    principal: Principal,
    installation: HookInstallation,
    hook: HookDefinition,
    root: std::path::PathBuf,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}
impl Fixture {
    async fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "kanto-notification-writer-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir(&root).unwrap();
        let store = crate::storage::installed::DurableStore::connect("sqlite::memory:")
            .await
            .unwrap();
        store.migrate().await.unwrap();
        crate::storage::db::queries::tasks::migrate_effect_budget_fixture(&store.database).await;
        store
            .identity()
            .create_initial_admin("owner", "Owner", "fixture-only-hash", 1)
            .await
            .unwrap();
        let principal = Principal::verified("owner".into(), "admin".into());
        let bot = crate::bots::create(
            &store.database,
            &principal,
            &NewBot {
                name: "Durable Bot".into(),
                agent_id: "distinct-agent-profile".into(),
                ask_first: vec![],
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_ne!(bot.id, bot.agent_id);
        let directory = crate::projects::Projects::new(store.database.clone())
            .register(&principal, root.to_str().unwrap())
            .await
            .unwrap()
            .id;
        let resources = RuntimeResources::from_store(store, &root.join("installation")).unwrap();
        let destination = ExternalDestination {
            source_id: "fixture-source".into(),
            conversation_id: "fixture-thread".into(),
            thread_id: None,
            direct: true,
        };
        let installation = HookInstallation {
            events: vec![HookEventKind::Finished],
            notification: Some(Arc::new(|_| {
                Box::pin(async { anyhow::bail!("Writer-only fixture never sends.") })
            })),
            ..Default::default()
        };
        let mut draft = crate::hooks::tests::draft(HookEventKind::Finished);
        draft.scope = HookScope::Bot {
            bot_id: bot.id.clone(),
        };
        draft.action = HookAction::ConnectorNotification {
            bot_id: bot.id.clone(),
            destination: destination.clone(),
        };
        let saved = crate::hooks::save(
            &resources.store.database,
            &principal,
            HookSaveRequest {
                id: "claim-hook".into(),
                expected_revision: 0,
                mutation_id: "save".into(),
                draft,
            },
        )
        .await
        .unwrap();
        let hook = crate::hooks::enable(
            &resources.store.database,
            &principal,
            HookEnableRequest {
                id: saved.id,
                expected_revision: saved.revision,
                mutation_id: "enable".into(),
                enabled: true,
            },
            &installation,
        )
        .await
        .unwrap();
        let mut tx = resources.store.database.write_transaction().await.unwrap();
        let chat = chat_admission::insert_chat(&mut tx, "ordinary notification work", None)
            .await
            .unwrap();
        assert!(
            chat_admission::bind_chat_bot(&mut tx, chat, &bot.id, "owner")
                .await
                .unwrap()
        );
        let intent:AgentChatIntent=serde_json::from_value(serde_json::json!({"chat_id":chat,"prompt":"exact 日本\r\n","access_scope":"full_access","workspace_id":directory,"bot_id":bot.id})).unwrap();
        let mut request = crate::runs::context::AdmittedRunRequest::from_intent(intent);
        request.execution_principal = Some("owner".into());
        request.instructions = Some("frozen instructions".into());
        request.configuration = Some(Box::new(Default::default()));
        request.catalog_revision = Some(1);
        request.preferred_provider_id = Some("fixture".into());
        request.preferred_model_id = Some("fixture".into());
        request.preferred_account_id = Some("fixture".into());
        request.tool_policy_revision = Some(0);
        chat_admission::insert_run(
            &mut tx,
            "notification-run",
            chat,
            &request.encode_snapshot().unwrap(),
        )
        .await
        .unwrap();
        crate::storage::db::queries::tasks::accept_chat_budget(
            &mut tx,
            "owner",
            "notification-run",
            &crate::storage::db::queries::tasks::AcceptedChatBudget {
                model_attempts: 1,
                tool_calls: 1,
                deadline: crate::storage::unix_timestamp().unwrap() as i64 + 90,
            },
        )
        .await
        .unwrap();
        // Protected provenance fixture, NOT an existing/live connector or grant.
        // The real connector owner independently refuses this absent connection.
        let binding = HookConnectorBinding {
            principal_id: "owner".into(),
            bot_id: bot.id.clone(),
            connection_id: "fixture-no-send".into(),
            connection_revision: 1,
            binding_revision: 1,
            service: ConnectorService::Telegram,
            destination,
            work_run_id: Some("notification-run".into()),
        };
        freeze_prepared(
            &mut tx,
            &principal,
            "notification-run",
            &request,
            vec![binding],
            &installation.events,
            &installation,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        crate::runs::lifecycle::mark_running(&resources.store.database, "notification-run")
            .await
            .unwrap();
        crate::runs::lifecycle::settle(
            &resources.store.database,
            "notification-run",
            crate::runs::lifecycle::TerminalStatus::Completed,
            None,
        )
        .await
        .unwrap();
        assert!(crate::storage::db::queries::tasks::reserve_budget(
            &resources.store.database,
            "notification-run",
            1,
            true,
            crate::storage::unix_timestamp().unwrap() as i64
        )
        .await
        .unwrap());
        let mut tx = resources.store.database.transaction().await.unwrap();
        let capture = q::load_capture(
            &mut tx,
            "owner",
            &super::super::run_capture_id("notification-run"),
        )
        .await
        .unwrap()
        .unwrap();
        tx.rollback().await.unwrap();
        let view = HookInvocationView {
            sequence: 0,
            id: "notification-invocation".into(),
            hook_id: hook.id.clone(),
            definition_revision: hook.revision,
            event: HookEventKind::Finished,
            event_id: "terminal-event".into(),
            run_id: Some("notification-run".into()),
            is_test: false,
            state: HookInvocationState::Pending,
            original_outcome: Some(HookOriginalOutcome::Succeeded),
            started_at: crate::storage::unix_timestamp().unwrap() as i64,
            duration_ms: None,
            summary: "Writer predicate fixture".into(),
            stdout: None,
            stderr: None,
            output_withheld: true,
        };
        assert!(matches!(
            q::claim(
                &resources.store.database,
                &capture,
                &view,
                "fixture-fingerprint"
            )
            .await
            .unwrap(),
            q::Claim::New(_)
        ));
        assert!(q::start(&resources.store.database, &view.id).await.unwrap());
        Self {
            resources,
            principal,
            installation,
            hook,
            root,
        }
    }
    async fn eligible(&self) -> bool {
        let mut tx = self
            .resources
            .store
            .database
            .write_transaction()
            .await
            .unwrap();
        let result =
            require_notification_effect_in(&self.resources, &mut tx, "notification-invocation")
                .await
                .is_ok();
        tx.rollback().await.unwrap();
        result
    }
}
#[tokio::test]
async fn final_notification_writer_rejects_activation_aba_after_early_preflight() {
    let fixture = Fixture::new().await;
    assert!(fixture.eligible().await);
    let disabled = crate::hooks::enable(
        &fixture.resources.store.database,
        &fixture.principal,
        HookEnableRequest {
            id: fixture.hook.id.clone(),
            expected_revision: fixture.hook.revision,
            mutation_id: "disable".into(),
            enabled: false,
        },
        &fixture.installation,
    )
    .await
    .unwrap();
    crate::hooks::enable(
        &fixture.resources.store.database,
        &fixture.principal,
        HookEnableRequest {
            id: disabled.id,
            expected_revision: disabled.revision,
            mutation_id: "reenable".into(),
            enabled: true,
        },
        &fixture.installation,
    )
    .await
    .unwrap();
    assert!(
        !fixture.eligible().await,
        "writer cannot use earlier passing invocation after A-B-A activation"
    );
    assert_eq!(fixture.resources.handles.lifecycle.outstanding(), 0);
}
#[tokio::test]
async fn final_notification_writer_rejects_policy_revision_aba_and_current_runtime_stop() {
    use kanto_contracts::tools::policy::*;
    let fixture = Fixture::new().await;
    assert!(fixture.eligible().await);
    let policies =
        crate::policy::settings::ToolPolicies::new(fixture.resources.store.database.clone());
    let saved = policies
        .save(
            &fixture.principal,
            SaveToolPolicy {
                expected_revision: 0,
                policy: ToolPolicy {
                    internet: true,
                    rules: vec![ToolRule {
                        tool: "hook:claim-hook".into(),
                        enabled: false,
                        granted: true,
                        rule: kanto_contracts::tools::policy::RuleChoice::Allow,
                        projects: None,
                        paths: None,
                        programs: None,
                        hosts: None,
                    }],
                },
            },
        )
        .await
        .unwrap();
    policies
        .save(
            &fixture.principal,
            SaveToolPolicy {
                expected_revision: saved.revision,
                policy: ToolPolicy::default(),
            },
        )
        .await
        .unwrap();
    assert!(
        !fixture.eligible().await,
        "restored policy cannot revive historical captured revision"
    );
    fixture.resources.handles.lifecycle.request_stop();
    assert!(!fixture.eligible().await);
}

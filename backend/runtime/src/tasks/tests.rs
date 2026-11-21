use super::*;
#[path = "../tools/project/effect_tests/accepted_fixture.rs"]
mod accepted_fixture;
mod controls;
#[path = "../runs/admission/tests/original_fixture.rs"]
mod original_fixture;
use crate::identity::Principal;
use crate::runs::context::AdmittedRunRequest;
use crate::storage::db::Database;
use kanto_contracts::{
    configuration::{AppPreferences, Configuration},
    tasks::{SubmitTask, TaskLimits},
};

struct TaskFixture {
    resources: crate::resources::RuntimeResources,
    caller: crate::identity::caller::AuthenticatedCaller,
    other: crate::identity::caller::AuthenticatedCaller,
    _fixture: crate::storage::db::test_support::Fixture,
}
impl std::ops::Deref for TaskFixture {
    type Target = Database;
    fn deref(&self) -> &Self::Target {
        &self.resources.store.database
    }
}
async fn database() -> TaskFixture {
    let fixture = crate::storage::db::test_support::Fixture::canonical().await;
    let db = fixture.database.clone();
    crate::storage::db::migrations::canonical::migrate(&db)
        .await
        .unwrap();
    sqlx::query("insert into users(id,username,role,created_at,updated_at) values('owner','owner','admin',0,0),('other','other','admin',0,0)")
        .execute(db.sqlite_pool().expect("sqlite fixture")).await.unwrap();
    let resources = original_fixture::resources(&db, &fixture.root);
    let caller = original_fixture::caller(&resources, "owner").await;
    let other = original_fixture::caller(&resources, "other").await;
    TaskFixture {
        resources,
        caller,
        other,
        _fixture: fixture,
    }
}

// One original caller/custody/lifecycle survives all duplicates and revocation.
// Constructing a second context never mints a replacement session or owner.
async fn admit(
    fixture: &TaskFixture,
    principal: &Principal,
    input: &SubmitTask,
    prepared: AdmittedRunRequest,
) -> anyhow::Result<TaskHandle> {
    let context = original_fixture::context(&fixture.resources, &fixture.caller);
    super::admit(&context, principal, input, prepared).await
}
fn input(id: &str) -> SubmitTask {
    SubmitTask {
        operation_id: id.into(),
        request: serde_json::from_value(serde_json::json!({"prompt":"Verify the assigned result","access_scope":"workspace_write"}))
            .unwrap(),
        acceptance_criteria: vec!["Observed verification output".into()],
        limits: TaskLimits {
            model_attempts: 3,
            tool_calls: 2,
            parallel_workers: 1,
            elapsed_seconds: 60,
        },
    }
}
fn prepared(input: &SubmitTask) -> AdmittedRunRequest {
    let mut r = AdmittedRunRequest::from_intent(input.request.clone());
    r.chat_id = 0;
    r.execution_principal = Some("owner".into());
    r.instructions = Some("Frozen common and own role".into());
    r.configuration = Some(Box::new(Configuration {
        revision: 1,
        machine_name: None,
        preferences: AppPreferences::default(),
        agents: vec![],
        default_runtime: None,
    }));
    r.catalog_revision = Some(1);
    r.preferred_provider_id = Some("fixture".into());
    r.preferred_model_id = Some("fixture".into());
    r.preferred_account_id = Some("fixture".into());
    r
}

#[test]
fn different_access_choices_are_different_idempotent_intent() {
    use kanto_contracts::runs::access::AccessScope;
    let mut request = input("scope-hash");
    let project = intent_hash(&request).unwrap();
    request.request.access_scope = AccessScope::ReadOnly;
    let read = intent_hash(&request).unwrap();
    request.request.access_scope = AccessScope::FullAccess;
    let full = intent_hash(&request).unwrap();
    assert_ne!(project, read);
    assert_ne!(project, full);
    assert_ne!(read, full);
}

#[tokio::test]
async fn accepted_task_retains_unicode_crlf_and_final_newlines_exactly() {
    let db = database().await;
    let owner = || db.caller.principal().clone();
    let mut input = input("exact-scheduled-text");
    input.request.prompt = " \r\n日本語 e\u{301} 👩🏽‍💻 ▎\r\n\n ".into();
    let admitted = admit(&db, &owner(), &input, prepared(&input))
        .await
        .unwrap();
    let view = inspect(&db, &owner(), admitted.task_id).await.unwrap();
    assert_eq!(view.objective.as_bytes(), input.request.prompt.as_bytes());
    let goal = crate::storage::db::queries::conversations::load_chat_goal(&db, admitted.chat_id)
        .await
        .unwrap();
    assert_eq!(
        goal.value.as_deref().unwrap().as_bytes(),
        input.request.prompt.as_bytes()
    );
}

#[tokio::test]
async fn task_admission_preserves_notes_and_reconciles_without_duplicate_history() {
    let db = database().await;
    let owner = || db.caller.principal().clone();
    let note = crate::storage::db::queries::registry::create_sidebar_item(
        &db,
        "tasks",
        "Old title only",
        None,
    )
    .await
    .unwrap();
    migrate(&db).await.unwrap();
    assert!(list(&db, &owner(), None).await.unwrap().tasks.is_empty());
    let input = input("same-operation");
    let principal = owner();
    let (a, b) = tokio::join!(
        admit(&db, &principal, &input, prepared(&input)),
        admit(&db, &principal, &input, prepared(&input))
    );
    let a = a.unwrap();
    assert_eq!(a, b.unwrap());
    assert_ne!(a.task_id, note);
    let view = inspect(&db, &owner(), a.task_id).await.unwrap();
    assert_eq!(view.objective, input.request.prompt);
    assert_eq!(view.acceptance_criteria, input.acceptance_criteria);
    assert_eq!(
        view.execution_status,
        kanto_contracts::tasks::TaskExecutionStatus::Queued
    );
    let goal = crate::storage::db::queries::conversations::load_chat_goal(&db, a.chat_id)
        .await
        .unwrap();
    assert_eq!(goal.value.as_deref(), Some(input.request.prompt.as_str()));
    let p = db.sqlite_pool().expect("sqlite fixture");
    assert_eq!(
        sqlx::query_scalar::<_, i64>("select count(*) from messages")
            .fetch_one(p)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("select count(*) from agent_runs")
            .fetch_one(p)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("select title from tasks where id=$1")
            .bind(note)
            .fetch_one(p)
            .await
            .unwrap(),
        "Old title only"
    );
    let mut changed = input.clone();
    changed.request.prompt = "Different assignment".into();
    assert!(admit(&db, &owner(), &changed, prepared(&changed))
        .await
        .is_err());
    assert!(inspect(&db, db.other.principal(), a.task_id).await.is_err());
    assert!(
        sqlx::query("delete from chats where id=$1")
            .bind(a.chat_id)
            .execute(p)
            .await
            .is_err(),
        "Task evidence cannot be cascade-deleted through a view"
    );
}

#[tokio::test]
async fn failure_after_message_and_run_insertion_rolls_back_every_record() {
    let db = database().await;
    let owner = || db.caller.principal().clone();
    let p = db.sqlite_pool().expect("sqlite fixture");
    sqlx::query("create trigger reject_task before insert on task_executions begin select raise(abort,'fixture rejection'); end").execute(p).await.unwrap();
    let input = input("rollback");
    assert!(admit(&db, &owner(), &input, prepared(&input))
        .await
        .is_err());
    for query in [
        "select count(*) from tasks",
        "select count(*) from task_executions",
        "select count(*) from chats",
        "select count(*) from chat_goals",
        "select count(*) from messages",
        "select count(*) from agent_runs",
        "select count(*) from chat_runtime_selections",
    ] {
        assert_eq!(
            sqlx::query_scalar::<_, i64>(query)
                .fetch_one(p)
                .await
                .unwrap(),
            0,
            "{query}"
        );
    }
}

#[tokio::test]
async fn operation_and_model_reservations_are_atomic_and_do_not_grant_acceptance() {
    let fixture = crate::storage::db::test_support::Fixture::sqlite().await;
    let db = fixture.database.clone();
    crate::storage::db::test_support::seed_user(&db, "owner").await;
    let (resources, caller) = accepted_fixture::resources(&fixture).await;
    accepted_fixture::connect_file_account(&resources, &caller).await;
    let context = accepted_fixture::context(&resources, &caller);
    let mut input = input("budget");
    input.request.preferred_provider_id = Some("custom".into());
    input.request.preferred_model_id = Some("fixture".into());
    input.request.preferred_account_id = Some("fixture".into());
    let prepared = crate::runs::admission::prepare_agent_chat(
        &db,
        &fixture.root,
        &resources.credential_store,
        &resources.credentials,
        &resources.handles,
        caller.principal(),
        input.request.clone(),
        crate::runs::admission::AdmissionScope::Independent,
    )
    .await
    .unwrap();
    let task = super::admit(&context, caller.principal(), &input, prepared.request)
        .await
        .unwrap();
    assert_eq!(
        crate::runs::lifecycle::status(&db, &task.run_id)
            .await
            .unwrap(),
        Some(kanto_contracts::runs::RunLifecycleState::Queued)
    );
    assert!(
        crate::runs::lifecycle::mark_running(&db, &task.run_id)
            .await
            .unwrap(),
        "accepted intent precedes the original Running effect owner"
    );
    limits::reserve_tool(&db, &task.run_id).await.unwrap();
    limits::reserve_tool(&db, &task.run_id).await.unwrap();
    let mut workers = Vec::new();
    for _ in 0..12 {
        let db = db.clone();
        let run = task.run_id.clone();
        workers.push(tokio::spawn(async move {
            limits::reserve_model(&db, &run).await.is_ok()
        }));
    }
    let mut allowed = 0;
    for worker in workers {
        if worker.await.unwrap() {
            allowed += 1
        }
    }
    assert_eq!(allowed, 3);
    assert!(limits::reserve_tool(&db, &task.run_id).await.is_err());
    let view = inspect(&db, caller.principal(), task.task_id)
        .await
        .unwrap();
    assert_eq!(view.model_attempts_used, 3);
    assert_eq!(view.tool_calls_used, 2);
    // Reservations are not synthetic completion or model usage/cost records.
    assert_eq!(
        view.execution_status,
        kanto_contracts::tasks::TaskExecutionStatus::Cancelling
    );
    assert_eq!(
        view.limit_reason.as_deref(),
        Some("Model-attempt limit reached")
    );
}

#[tokio::test]
async fn expired_running_task_keeps_reporting_expiry_after_its_reason_is_recorded() {
    let fixture = crate::storage::db::test_support::Fixture::sqlite().await;
    let db = fixture.database.clone();
    crate::storage::db::test_support::seed_user(&db, "owner").await;
    let (resources, caller) = accepted_fixture::resources(&fixture).await;
    accepted_fixture::connect_file_account(&resources, &caller).await;
    let context = accepted_fixture::context(&resources, &caller);
    let mut input = input("expired-retry");
    input.request.preferred_provider_id = Some("custom".into());
    input.request.preferred_model_id = Some("fixture".into());
    input.request.preferred_account_id = Some("fixture".into());
    let prepared = crate::runs::admission::prepare_agent_chat(
        &db,
        &fixture.root,
        &resources.credential_store,
        &resources.credentials,
        &resources.handles,
        caller.principal(),
        input.request.clone(),
        crate::runs::admission::AdmissionScope::Independent,
    )
    .await
    .unwrap();
    let task = super::admit(&context, caller.principal(), &input, prepared.request)
        .await
        .unwrap();
    assert!(crate::runs::lifecycle::mark_running(&db, &task.run_id)
        .await
        .unwrap());
    let pool = db.sqlite_pool().unwrap();
    sqlx::query("update task_executions set deadline=unixepoch()+3600 where task_id=$1")
        .bind(task.task_id)
        .execute(pool)
        .await
        .unwrap();
    assert!(!limits::expire(&db, task.task_id).await.unwrap());
    sqlx::query("update task_executions set deadline=1 where task_id=$1")
        .bind(task.task_id)
        .execute(pool)
        .await
        .unwrap();
    // The first scan records the reason. If its cancellation failed, the next
    // scan must still report expiry so the cancellation is retried.
    assert!(limits::expire(&db, task.task_id).await.unwrap());
    assert!(limits::expire(&db, task.task_id).await.unwrap());
    let view = inspect(&db, caller.principal(), task.task_id)
        .await
        .unwrap();
    assert_eq!(
        view.limit_reason.as_deref(),
        Some("Elapsed-time limit reached")
    );
    assert_eq!(
        crate::runs::lifecycle::status(&db, &task.run_id)
            .await
            .unwrap(),
        Some(kanto_contracts::runs::RunLifecycleState::Running)
    );
}

#[tokio::test]
async fn discovery_pages_have_bounded_previews_without_losing_the_full_objective() {
    let db = database().await;
    let principal = db.caller.principal().clone();
    for n in 0..35 {
        let mut input = input(&format!("page-{n}"));
        input.request.prompt = "界".repeat(1024);
        admit(&db, &principal, &input, prepared(&input))
            .await
            .unwrap();
    }
    let page = list(&db, &principal, None).await.unwrap();
    assert_eq!(page.tasks.len(), 32);
    assert!(page.next_before.is_some());
    assert!(page
        .tasks
        .iter()
        .all(|task| task.objective_truncated && task.objective_preview.chars().count() == 512));
    let rest = list(&db, &principal, page.next_before).await.unwrap();
    assert_eq!(rest.tasks.len(), 3);
    assert!(rest.next_before.is_none());
    assert_eq!(
        inspect(&db, &principal, rest.tasks[0].handle.task_id)
            .await
            .unwrap()
            .objective
            .chars()
            .count(),
        1024
    );
    assert!(list(&db, db.other.principal(), None)
        .await
        .unwrap()
        .tasks
        .is_empty());
}

#[tokio::test]
async fn bot_tasks_keep_provenance_without_replacing_the_bots_conversation() {
    let db = database().await;
    let principal = db.caller.principal().clone();
    let bot = crate::bots::create(
        &db,
        &principal,
        &kanto_contracts::bots::NewBot {
            secrets: Vec::new(),
            name: "Task bot".into(),
            icon: "◆".into(),
            avatar_seed: String::new(),
            instructions: "Private bot identity".into(),
            agent_id: "fixture".into(),
            model_selection: None,
            provider: "fixture".into(),
            model: "fixture".into(),
            thinking_variant: "default".into(),
            engine: Default::default(),
            projects: Default::default(),
            ask_first: vec![kanto_contracts::bots::BotScope::Commands],
        },
    )
    .await
    .unwrap();
    let chat = crate::storage::db::queries::conversations::create_chat(&db, "Bot conversation")
        .await
        .unwrap();
    crate::bots::set_chat_bot(&db, &principal, chat, &bot.id)
        .await
        .unwrap();
    let mut input = input("bot-task");
    input.request.chat_id = chat;
    let mut frozen = prepared(&input);
    frozen.bot_id = Some(bot.id.clone());
    // The bot's own engine, recorded at preparation as the real preparer does.
    frozen.engine = Some(bot.engine.clone());
    let task = admit(&db, &principal, &input, frozen).await.unwrap();
    assert_eq!(
        inspect(&db, &principal, task.task_id).await.unwrap().bot_id,
        Some(bot.id.clone())
    );
    assert_eq!(
        crate::bots::newest_chat(&db, &principal, &bot.id)
            .await
            .unwrap(),
        Some(chat)
    );
    let other = db.other.principal();
    assert!(authorize_run(&db, other, &task.run_id).await.is_err());
    assert!(authorize_chat(&db, other, task.chat_id).await.is_err());
    assert!(cancel(&db, other, task.task_id).await.is_err());
    let view = cancel(&db, &principal, task.task_id).await.unwrap();
    assert_eq!(
        view.execution_status,
        kanto_contracts::tasks::TaskExecutionStatus::Cancelling
    );
    assert!(limits::reserve_model(&db, &task.run_id).await.is_err());
    let view = inspect(&db, &principal, task.task_id).await.unwrap();
    assert_eq!(view.model_attempts_used, 0);
    assert_eq!(
        view.limit_reason, None,
        "A user stop is not budget exhaustion"
    );
}

#[tokio::test]
async fn revoked_principal_cannot_admit_or_reconcile_a_task() {
    let db = database().await;
    let owner = || db.caller.principal().clone();
    let input = input("revoked");
    let task = admit(&db, &owner(), &input, prepared(&input))
        .await
        .unwrap();
    let p = db.sqlite_pool().expect("sqlite fixture");
    sqlx::query("update users set enabled=false where id='owner'")
        .execute(p)
        .await
        .unwrap();
    assert!(admit(&db, &owner(), &input, prepared(&input))
        .await
        .is_err());
    assert!(limits::reserve_model(&db, &task.run_id).await.is_err());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("select model_used from task_executions where task_id=$1")
            .bind(task.task_id)
            .fetch_one(p)
            .await
            .unwrap(),
        0
    );
    assert!(inspect(&db, &owner(), task.task_id).await.is_err());
    assert!(reconcile_submission(
        &db,
        &owner(),
        &input.operation_id,
        &intent_hash(&input).unwrap()
    )
    .await
    .is_err());
}

// Plain chats have no steering target. A member's ordinary run must never be
// locked, sealed or refused by steering, even though only admins run tasks.
#[tokio::test]
async fn plain_chat_runs_are_not_steering_targets_for_non_admin_principals() {
    let fixture = database().await;
    let pool = fixture.sqlite_pool().unwrap();
    sqlx::query("insert into users(id,username,role,enabled,created_at,updated_at) values('member','member','member',true,0,0)")
        .execute(pool)
        .await
        .unwrap();
    let chat = crate::conversations::service::create_chat(&fixture, "ordinary member chat")
        .await
        .unwrap();
    sqlx::query("insert into agent_runs(id,chat_id,request_json,status,lifecycle_status,phase) values('plain-run',$1,$2,'running','running','running')")
        .bind(chat)
        .bind(serde_json::json!({"execution_principal":"member"}).to_string())
        .execute(pool)
        .await
        .unwrap();
    let messages = crate::tasks::steering::apply(&fixture, "plain-run", true)
        .await
        .unwrap();
    assert!(messages.is_empty());
    let (status, phase): (String, String) =
        sqlx::query_as("select lifecycle_status,phase from agent_runs where id='plain-run'")
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!((status.as_str(), phase.as_str()), ("running", "running"));
}

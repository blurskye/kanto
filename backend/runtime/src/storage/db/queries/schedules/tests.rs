//! Disposable owner fixtures and tests for the schedules query owner.
use super::*;
use kanto_contracts::{
    hooks::HookOriginalOutcome, runs::access::AccessScope, tasks::TaskLimits, workflows::Reference,
};
/// Canonical schema, real ABA triggers and append-only notification migration.
/// File-backed so contention probes exercise SQLite's writer wait rather than
/// shared-cache in-memory LOCKED behavior. Never opens installation/user data.
pub(crate) struct Fixture(crate::storage::db::test_support::Fixture);
impl std::ops::Deref for Fixture {
    type Target = Database;
    fn deref(&self) -> &Database {
        &self.0.database
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0.root);
    }
}
pub(crate) async fn fixture() -> Fixture {
    let owned = crate::storage::db::test_support::Fixture::sqlite().await;
    let database = &owned.database;
    for id in ["owner", "other"] {
        crate::storage::db::test_support::seed_user(database, id).await;
    }
    for sql in [
        "create table preservation(id text primary key,payload blob)",
        "insert into preservation values('disabled-memory',x'00ff0d0ae4b896e7958c')",
    ] {
        sqlx::query(sql).execute(database.pool()).await.unwrap();
    }
    Fixture(owned)
}
/// SQL-level accepted lineage, in ONE writer: chat/task/run + the exact intent
/// + optional authority capture. Deliberately not a fabricated runtime admission
/// capability. Negative probes omit capture to model ordinary matching work.
pub(crate) async fn accepted_task_in(
    tx: &mut Transaction<'_>,
    occurrence: &Occurrence,
    run: &str,
    task: i64,
    chat: i64,
    with_capture: bool,
) {
    sqlx::query("insert into chats(id,title) values($1,'schedule fixture')")
        .bind(chat)
        .execute(&mut **tx.transaction_mut())
        .await
        .unwrap();
    sqlx::query("insert into tasks(id,title) values($1,'schedule fixture')")
        .bind(task)
        .execute(&mut **tx.transaction_mut())
        .await
        .unwrap();
    sqlx::query("insert into agent_runs(id,chat_id,request_json,status,lifecycle_status,root_run_id) values($1,$2,$3,'running','running',$1)")
        .bind(run).bind(chat).bind(serde_json::json!({"execution_principal":occurrence.principal,"prompt":occurrence.definition.prompt}).to_string()).execute(&mut **tx.transaction_mut()).await.unwrap();
    sqlx::query("insert into task_executions(task_id,chat_id,run_id,principal_id,operation_id,intent_hash,objective,criteria_json,limits_json,model_limit,tool_limit,worker_limit,deadline) values($1,$2,$3,$4,$5,$6,$7,'[]',$8,3,5,0,4102444800)")
        .bind(task).bind(chat).bind(run).bind(&occurrence.principal).bind(&occurrence.operation).bind(crate::schedules::request_hash(&occurrence.definition).unwrap())
        .bind(&occurrence.definition.prompt).bind(serde_json::to_string(&occurrence.definition.limits).unwrap()).execute(&mut **tx.transaction_mut()).await.unwrap();
    if with_capture {
        let destructive = occurrence.definition.access_scope != AccessScope::ReadOnly
            && occurrence.definition.limits.tool_calls > 0;
        let capture = authority::epochs(
            tx,
            &occurrence.principal,
            occurrence.definition.bot_id.as_deref(),
            destructive,
        )
        .await
        .unwrap()
        .unwrap();
        authority::freeze(
            tx,
            &occurrence.view.id,
            run,
            &occurrence.principal,
            occurrence.definition.bot_id.as_deref(),
            destructive,
            &capture,
        )
        .await
        .unwrap();
        assert!(
            authority::matches_capture_in(tx, &occurrence.view.id, run, &occurrence.principal)
                .await
                .unwrap()
        );
    }
}
pub(crate) async fn seed_run(database: &Database, run: &str, root: Option<&str>, state: &str) {
    crate::storage::db::queries::runs::submissions::fixture::insert_agent_run(
        database,
        run,
        1,
        r#"{"execution_principal":"owner"}"#,
    )
    .await
    .unwrap();
    sqlx::query("update agent_runs set lifecycle_status=$2,root_run_id=$3 where id=$1")
        .bind(run)
        .bind(state)
        .bind(root.unwrap_or(run))
        .execute(database.pool())
        .await
        .unwrap();
}
pub(crate) fn definition() -> ScheduleDefinition {
    ScheduleDefinition {
        name: "Morning α".into(),
        prompt: "  α\r\n你好\n\n".into(),
        project_directory_id: None,
        bot_id: None,
        agent_id: None,
        selection: ScheduleSelection::Direct {
            provider_id: "p".into(),
            account_id: "a".into(),
            model_id: "m".into(),
        },
        access_scope: AccessScope::ReadOnly,
        timing: ScheduleTiming::Daily {
            timezone: "UTC".into(),
            hour: 9,
            minute: 0,
            ambiguous: AmbiguousTime::Earlier,
            gap: GapTime::Skip,
        },
        overlap: OverlapPolicy::QueueOne,
        missed: MissedPolicy::Latest {
            within_seconds: 120,
        },
        limits: TaskLimits {
            model_attempts: 3,
            tool_calls: 5,
            parallel_workers: 0,
            elapsed_seconds: 30,
        },
        paused: false,
        workflow: None,
    }
}
pub(crate) async fn inserted(database: &Database) -> Record {
    let input = SaveSchedule {
        id: "00000000-0000-4000-8000-000000000071".into(),
        expected_revision: 0,
        definition: definition(),
    };
    let mut tx = database.write_transaction().await.unwrap();
    assert!(save(&mut tx, "owner", &input, Some(32400), 0)
        .await
        .unwrap());
    let row = load(&mut tx, "owner", &input.id).await.unwrap().unwrap();
    tx.commit().await.unwrap();
    row
}
async fn insert(database: &Database, row: &Record, id: &str, state: OccurrenceState) -> Occurrence {
    let mut tx = database.write_transaction().await.unwrap();
    let hash = crate::schedules::request_hash(&row.definition).unwrap();
    assert!(insert_occurrence(
        &mut tx,
        row,
        &NewOccurrence {
            id,
            operation: id,
            intent_hash: &hash,
            due: 32400,
            now: 32400,
            omitted: 0,
            state,
            reason: None,
            manual_key: None,
            source_run: None,
        }
    )
    .await
    .unwrap());
    let occurrence = find_occurrence(&mut tx, "owner", id)
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    occurrence
}
#[tokio::test]
async fn batched_pool_reference_projection_is_scoped_revision_exact_and_not_route_admission() {
    use kanto_contracts::providers::pools::{AliasDraft, CapabilityRequirements, PoolDraft};
    let db = fixture().await;
    let mut pool = PoolDraft::default();
    pool.aliases.push(AliasDraft {
        id: Some("alias".into()),
        slug: "alias".into(),
        label: "Exact saved reference".into(),
        declared_identity: "fixture".into(),
        requirements: CapabilityRequirements::default(),
        targets: vec![],
    });
    // Metadata-only query fixture. Zero routes is deliberately NOT support or
    // permission to admit inference; the actual pool owner separately validates.
    sqlx::query("insert into provider_pools(id,principal_id,slug,revision,retired,payload,updated_at) values('pool','owner','pool',7,0,$1,0)").bind(serde_json::to_string(&pool).unwrap()).execute(db.pool()).await.unwrap();
    let references = vec![("schedule".into(), "pool".into(), "alias".into(), 7)];
    assert!(current_pool_references(&db, "owner", &references)
        .await
        .unwrap()
        .contains("schedule"));
    assert!(current_pool_references(&db, "other", &references)
        .await
        .unwrap()
        .is_empty());
    for mutation in [
        "update provider_pools set revision=8",
        "update provider_pools set revision=7,retired=1",
        "update provider_pools set retired=0,payload=json_set(payload,'$.paused',1)",
    ] {
        sqlx::query(mutation).execute(db.pool()).await.unwrap();
        assert!(current_pool_references(&db, "owner", &references)
            .await
            .unwrap()
            .is_empty());
    }
}
#[tokio::test]
async fn additive_migration_cas_exact_text_and_unrelated_bytes() {
    let db = fixture().await;
    let row = inserted(&db).await;
    crate::storage::db::migrations::schedules::migrate(&db)
        .await
        .unwrap();
    assert_eq!(row.definition.prompt, "  α\r\n你好\n\n");
    let input = SaveSchedule {
        id: row.id.clone(),
        expected_revision: 1,
        definition: definition(),
    };
    async fn update(db: &Database, input: &SaveSchedule) -> bool {
        let mut tx = db.write_transaction().await.unwrap();
        let changed = save(&mut tx, "owner", input, Some(118800), 1)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        changed
    }
    let (a, b) = tokio::join!(update(&db, &input), update(&db, &input));
    assert_ne!(a, b);
    let bytes: Vec<u8> = sqlx::query_scalar("select payload from preservation")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(bytes, [0, 255, 13, 10, 228, 184, 150, 231, 149, 140]);
    let mut tx = db.transaction().await.unwrap();
    assert!(load(&mut tx, "other", &row.id).await.unwrap().is_none());
}
#[tokio::test]
async fn concurrent_due_claim_has_one_stable_occurrence_and_cursor() {
    let db = fixture().await;
    let row = inserted(&db).await;
    let (a, b) = tokio::join!(
        crate::schedules::claim_due(&db, &crate::schedules::calendar::FixedCalendar, &row, 32401),
        crate::schedules::claim_due(&db, &crate::schedules::calendar::FixedCalendar, &row, 32401)
    );
    assert_ne!(a.unwrap(), b.unwrap());
    let count: i64 = sqlx::query_scalar("select count(*) from prompt_schedule_occurrences")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(count, 1);
    let mut tx = db.transaction().await.unwrap();
    let latest = load(&mut tx, "owner", &row.id).await.unwrap().unwrap();
    assert_eq!(latest.next_at, Some(118800));
}
#[tokio::test]
async fn edit_pause_retire_suppress_only_not_yet_accepted_occurrences() {
    let db = fixture().await;
    let row = inserted(&db).await;
    insert(&db, &row, "pending", OccurrenceState::Queued).await;
    insert(&db, &row, "accepted", OccurrenceState::Admitting).await;
    let mut definition = definition();
    definition.paused = true;
    let input = SaveSchedule {
        id: row.id.clone(),
        expected_revision: 1,
        definition,
    };
    let mut tx = db.write_transaction().await.unwrap();
    assert!(save(&mut tx, "owner", &input, Some(118800), 1)
        .await
        .unwrap());
    assert_eq!(
        find_occurrence(&mut tx, "owner", "pending")
            .await
            .unwrap()
            .unwrap()
            .view
            .state,
        OccurrenceState::Skipped
    );
    assert_eq!(
        find_occurrence(&mut tx, "owner", "accepted")
            .await
            .unwrap()
            .unwrap()
            .view
            .state,
        OccurrenceState::Admitting
    );
    assert!(retire(
        &mut tx,
        "owner",
        &ScheduleMutation {
            id: row.id.clone(),
            expected_revision: 2
        },
        2
    )
    .await
    .unwrap());
    tx.commit().await.unwrap();
    let mut tx = db.transaction().await.unwrap();
    assert!(
        load(&mut tx, "owner", &row.id)
            .await
            .unwrap()
            .unwrap()
            .retired
    );
}
#[tokio::test]
async fn revoke_before_atomic_admission_and_concurrent_admission_winner() {
    let db = fixture().await;
    let row = inserted(&db).await;
    let occurrence = insert(&db, &row, "one", OccurrenceState::Queued).await;
    async fn begin(db: &Database, o: &Occurrence) -> bool {
        let mut tx = db.write_transaction().await.unwrap();
        let changed = begin_admission(&mut tx, o).await.unwrap();
        tx.commit().await.unwrap();
        changed
    }
    let (a, b) = tokio::join!(begin(&db, &occurrence), begin(&db, &occurrence));
    assert_ne!(a, b);
    let second = insert(&db, &row, "two", OccurrenceState::Queued).await;
    sqlx::query("update users set enabled=false where id='owner'")
        .execute(db.pool())
        .await
        .unwrap();
    assert!(!begin(&db, &second).await);
}
#[tokio::test]
async fn lost_admission_ack_restart_reconciles_exact_handle_never_requeues() {
    let db = fixture().await;
    let row = inserted(&db).await;
    let lost = insert(&db, &row, "lost", OccurrenceState::Admitting).await;
    insert(&db, &row, "uncertain", OccurrenceState::Admitting).await;
    let mut tx = db.write_transaction().await.unwrap();
    accepted_task_in(&mut tx, &lost, "actual-run", 7, 9, true).await;
    tx.commit().await.unwrap();
    recover(&db).await.unwrap();
    recover(&db).await.unwrap();
    let mut tx = db.transaction().await.unwrap();
    assert_eq!(
        find_occurrence(&mut tx, "owner", "lost")
            .await
            .unwrap()
            .unwrap()
            .view
            .state,
        OccurrenceState::Submitted
    );
    assert_eq!(
        find_occurrence(&mut tx, "owner", "uncertain")
            .await
            .unwrap()
            .unwrap()
            .view
            .state,
        OccurrenceState::CheckingAdmission
    );
    tx.commit().await.unwrap();
    assert!(ready_page(&db, 0).await.unwrap().is_empty());
    let rows = activity_page(&db, "owner", &row.id, None).await.unwrap();
    let lost = rows.iter().find(|r| r.1.id == "lost").unwrap();
    assert_eq!(lost.1.work.as_ref().unwrap().run_id, "actual-run");
    assert_eq!(
        lost.1.execution_status,
        Some(kanto_contracts::tasks::TaskExecutionStatus::Running)
    );
    sqlx::query("update agent_runs set lifecycle_status='completed' where id='actual-run'")
        .execute(db.pool())
        .await
        .unwrap();
    sqlx::query("insert into task_results(task_id,run_id,chat_id,status,through_message_id,committed_at) values(7,'actual-run',9,'completed',42,1)").execute(db.pool()).await.unwrap();
    let rows = activity_page(&db, "owner", &row.id, None).await.unwrap();
    let lost = rows.iter().find(|r| r.1.id == "lost").unwrap();
    assert_eq!(lost.1.result_through_message_id, Some(42));
    assert_eq!(
        lost.1.execution_status,
        Some(kanto_contracts::tasks::TaskExecutionStatus::Completed)
    );
}
#[tokio::test]
async fn exclusive_restart_resolves_proven_absence_without_replaying_or_resetting_budget() {
    let db = fixture().await;
    let row = inserted(&db).await;
    insert(&db, &row, "not-committed", OccurrenceState::Admitting).await;
    recover(&db).await.unwrap();
    assert_eq!(resolve_absent_after_restart(&db).await.unwrap(), 1);
    assert_eq!(resolve_absent_after_restart(&db).await.unwrap(), 0);
    assert!(ready_page(&db, 0).await.unwrap().is_empty());
    let rows = activity_page(&db, "owner", &row.id, None).await.unwrap();
    assert_eq!(rows[0].1.state, OccurrenceState::Blocked);
    assert!(rows[0].1.work.is_none());
    let count: i64 = sqlx::query_scalar("select count(*) from task_executions")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(count, 0);
}
#[tokio::test]
async fn wrong_intent_at_same_operation_id_never_fabricates_schedule_lineage() {
    let db = fixture().await;
    let row = inserted(&db).await;
    let occurrence = insert(&db, &row, "collision", OccurrenceState::Admitting).await;
    let mut tx = db.write_transaction().await.unwrap();
    accepted_task_in(&mut tx, &occurrence, "different", 7, 9, false).await;
    tx.commit().await.unwrap();
    sqlx::query("update task_executions set intent_hash='different-hash' where task_id=7")
        .execute(db.pool())
        .await
        .unwrap();
    recover(&db).await.unwrap();
    let rows = activity_page(&db, "owner", &row.id, None).await.unwrap();
    assert_eq!(rows[0].1.state, OccurrenceState::Blocked);
    assert!(rows[0].1.work.is_none());
}
#[tokio::test]
async fn overlap_uses_real_terminal_state_and_unknown_holds_slot() {
    let db = fixture().await;
    let row = inserted(&db).await;
    insert(&db, &row, "held", OccurrenceState::CheckingAdmission).await;
    let mut tx = db.transaction().await.unwrap();
    assert!(active(&mut tx, &row.id).await.unwrap());
    tx.commit().await.unwrap();
    sqlx::query("update prompt_schedule_occurrences set state='blocked' where id='held'")
        .execute(db.pool())
        .await
        .unwrap();
    let mut tx = db.transaction().await.unwrap();
    assert!(!active(&mut tx, &row.id).await.unwrap());
    tx.commit().await.unwrap();
    insert(&db, &row, "submitted", OccurrenceState::Submitted).await;
    let mut tx = db.transaction().await.unwrap();
    assert!(active(&mut tx, &row.id).await.unwrap());
}
#[tokio::test]
async fn completed_root_with_active_descendant_still_overlaps() {
    let db = fixture().await;
    let row = inserted(&db).await;
    insert(&db, &row, "work", OccurrenceState::Submitted).await;
    seed_run(&db, "root", None, "completed").await;
    seed_run(&db, "child", Some("root"), "running").await;
    sqlx::query("update prompt_schedule_occurrences set run_id='root' where id='work'")
        .execute(db.pool())
        .await
        .unwrap();
    let mut tx = db.transaction().await.unwrap();
    assert!(active(&mut tx, &row.id).await.unwrap());
    tx.commit().await.unwrap();
    sqlx::query("update agent_runs set lifecycle_status='cancelled' where id='child'")
        .execute(db.pool())
        .await
        .unwrap();
    let mut tx = db.transaction().await.unwrap();
    assert!(!active(&mut tx, &row.id).await.unwrap());
}
#[tokio::test]
async fn legacy_schedule_definitions_keep_access_and_pending_runs_load_as_skipped() {
    let db = fixture().await;
    let row = inserted(&db).await;
    insert(&db, &row, "pending", OccurrenceState::Queued).await;
    let mut tx = db.write_transaction().await.unwrap();
    for (approval, access) in [
        ("require_confirmation", AccessScope::FullAccess),
        ("read_only_unattended", AccessScope::ReadOnly),
    ] {
        let mut definition = serde_json::to_value(&row.definition).unwrap();
        definition["approval"] = serde_json::json!(approval);
        definition["access_scope"] = serde_json::json!(access);
        sqlx::query("update prompt_schedules set definition_json=$1 where id=$2")
            .bind(definition.to_string())
            .bind(&row.id)
            .execute(&mut **tx.transaction_mut())
            .await
            .unwrap();
        sqlx::query("update prompt_schedule_occurrences set definition_json=$1,state='pending_confirmation' where id='pending'")
            .bind(definition.to_string()).execute(&mut **tx.transaction_mut()).await.unwrap();
        let saved = load(&mut tx, "owner", &row.id).await.unwrap().unwrap();
        let pending = find_occurrence(&mut tx, "owner", "pending")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(saved.definition.access_scope, access);
        assert_eq!(pending.definition, saved.definition);
        assert_eq!(pending.view.state, OccurrenceState::Skipped);
    }
    tx.commit().await.unwrap();
    assert!(ready_page(&db, 0).await.unwrap().is_empty());
}
#[tokio::test]
async fn queue_one_coalesces_downtime_without_replaying_assistant_turns() {
    let db = fixture().await;
    let row = inserted(&db).await;
    insert(&db, &row, "held", OccurrenceState::CheckingAdmission).await;
    assert!(crate::schedules::claim_due(
        &db,
        &crate::schedules::calendar::FixedCalendar,
        &row,
        32401
    )
    .await
    .unwrap());
    let mut tx = db.transaction().await.unwrap();
    let next = load(&mut tx, "owner", &row.id).await.unwrap().unwrap();
    tx.commit().await.unwrap();
    assert!(crate::schedules::claim_due(
        &db,
        &crate::schedules::calendar::FixedCalendar,
        &next,
        118801
    )
    .await
    .unwrap());
    let rows = activity_page(&db, "owner", &row.id, None).await.unwrap();
    assert_eq!(
        rows.iter()
            .filter(|r| r.1.state == OccurrenceState::Queued)
            .count(),
        1
    );
    assert_eq!(
        rows.iter()
            .filter(|r| r.1.state == OccurrenceState::Skipped)
            .count(),
        1
    );
}
#[tokio::test]
async fn manual_identity_and_changed_revision_are_not_replayed() {
    let db = fixture().await;
    let row = inserted(&db).await;
    let principal = crate::identity::Principal::verified("owner".into(), "admin".into());
    let input = RunScheduleNow {
        target: ScheduleMutation {
            id: row.id.clone(),
            expected_revision: 1,
        },
        operation_id: "manual-1".into(),
    };
    let one = crate::schedules::run_now_at(&db, &principal, input.clone(), 50)
        .await
        .unwrap();
    let two = crate::schedules::run_now_at(&db, &principal, input, 51)
        .await
        .unwrap();
    assert_eq!(one, two);
    let mut stale = RunScheduleNow {
        target: ScheduleMutation {
            id: row.id.clone(),
            expected_revision: 2,
        },
        operation_id: "manual-1".into(),
    };
    assert!(
        crate::schedules::run_now_at(&db, &principal, stale.clone(), 52)
            .await
            .is_err()
    );
    stale.operation_id = "different".into();
    assert!(crate::schedules::run_now_at(&db, &principal, stale, 52)
        .await
        .is_err());
}
#[tokio::test]
async fn ordinary_matching_operation_and_intent_are_not_scheduled_acceptance() {
    let db = fixture().await;
    let row = inserted(&db).await;
    let o = insert(&db, &row, "ordinary-match", OccurrenceState::Admitting).await;
    let mut tx = db.write_transaction().await.unwrap();
    accepted_task_in(&mut tx, &o, "ordinary-run", 7, 9, false).await;
    tx.commit().await.unwrap();
    let handle = TaskHandle {
        task_id: 7,
        chat_id: 9,
        run_id: "ordinary-run".into(),
    };
    // Parent must require the SAME occurrence/run/principal capture in bind and
    // recover. An ordinary task is not upgraded by knowing its operation ID.
    assert!(bind_work(&db, "ordinary-match", &handle).await.is_err());
    recover(&db).await.unwrap();
    recover(&db).await.unwrap();
    let rows = activity_page(&db, "owner", &row.id, None).await.unwrap();
    assert_eq!(rows[0].1.state, OccurrenceState::Blocked);
    assert!(rows[0].1.work.is_none());
    assert_eq!(authority::current(&db, "ordinary-run").await.unwrap(), None);
    assert!(ready_page(&db, 0).await.unwrap().is_empty());
}
#[tokio::test]
async fn another_occurrence_capture_cannot_reconcile_same_task_operation() {
    let db = fixture().await;
    let row = inserted(&db).await;
    let o = insert(&db, &row, "claimed", OccurrenceState::Admitting).await;
    insert(&db, &row, "other-occurrence", OccurrenceState::Admitting).await;
    let mut tx = db.write_transaction().await.unwrap();
    accepted_task_in(&mut tx, &o, "different-capture-run", 7, 9, false).await;
    let epoch = authority::epochs(&mut tx, "owner", None, false)
        .await
        .unwrap()
        .unwrap();
    authority::freeze(
        &mut tx,
        "other-occurrence",
        "different-capture-run",
        "owner",
        None,
        false,
        &epoch,
    )
    .await
    .unwrap();
    assert!(
        !authority::matches_capture_in(&mut tx, "claimed", "different-capture-run", "owner")
            .await
            .unwrap()
    );
    tx.commit().await.unwrap();
    recover(&db).await.unwrap();
    let rows = activity_page(&db, "owner", &row.id, None).await.unwrap();
    let claimed = rows.iter().find(|r| r.1.id == "claimed").unwrap();
    assert_eq!(claimed.1.state, OccurrenceState::Blocked);
    assert!(claimed.1.work.is_none());
}
#[tokio::test]
async fn same_writer_rollback_removes_task_run_intent_and_authority_without_touching_occurrence_or_bytes(
) {
    let db = fixture().await;
    let row = inserted(&db).await;
    let o = insert(&db, &row, "rollback", OccurrenceState::Admitting).await;
    let mut tx = db.write_transaction().await.unwrap();
    accepted_task_in(&mut tx, &o, "rolled-back-run", 7, 9, true).await;
    tx.rollback().await.unwrap();
    for query in [
        "select count(*) from task_executions",
        "select count(*) from schedule_effect_authority_captures",
        "select count(*) from agent_runs",
    ] {
        assert_eq!(
            sqlx::query_scalar::<_, i64>(query)
                .fetch_one(db.pool())
                .await
                .unwrap(),
            0
        );
    }
    let mut tx = db.transaction().await.unwrap();
    assert_eq!(
        find_occurrence(&mut tx, "owner", "rollback")
            .await
            .unwrap()
            .unwrap()
            .view
            .state,
        OccurrenceState::Admitting
    );
    assert_eq!(
        load(&mut tx, "owner", &row.id)
            .await
            .unwrap()
            .unwrap()
            .definition
            .prompt,
        "  α\r\n你好\n\n"
    );
    let bytes: Vec<u8> = sqlx::query_scalar("select payload from preservation")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(bytes, [0, 255, 13, 10, 228, 184, 150, 231, 149, 140]);
}

/// A project-work schedule, stored exactly as the owner saves it (no trigger argument).
pub(crate) fn event_definition() -> ScheduleDefinition {
    ScheduleDefinition {
        timing: ScheduleTiming::AfterProjectWork {
            outcomes: vec![HookOriginalOutcome::Succeeded],
        },
        project_directory_id: Some("project".into()),
        workflow: Some(ScheduledWorkflow {
            reference: Reference {
                id: "review".into(),
                revision: 1,
            },
            args: serde_json::json!({"topics": ["first"]}),
        }),
        overlap: OverlapPolicy::SkipWhileActive,
        ..definition()
    }
}
pub(crate) async fn event_inserted(database: &Database) -> Record {
    let input = SaveSchedule {
        id: "00000000-0000-4000-8000-000000000072".into(),
        expected_revision: 0,
        definition: event_definition(),
    };
    let mut tx = database.write_transaction().await.unwrap();
    assert!(save(&mut tx, "owner", &input, None, 0).await.unwrap());
    let row = load(&mut tx, "owner", &input.id).await.unwrap().unwrap();
    tx.commit().await.unwrap();
    row
}
/// Accepted ordinary task with an optional submitting chat, for lineage probes only.
async fn plain_task_run(
    tx: &mut Transaction<'_>,
    run: &str,
    task: i64,
    chat: i64,
    caller: Option<i64>,
) {
    sqlx::query("insert into chats(id,title) values($1,'lineage fixture')")
        .bind(chat)
        .execute(&mut **tx.transaction_mut())
        .await
        .unwrap();
    sqlx::query("insert into tasks(id,title) values($1,'lineage fixture')")
        .bind(task)
        .execute(&mut **tx.transaction_mut())
        .await
        .unwrap();
    sqlx::query(r#"insert into agent_runs(id,chat_id,request_json,status,lifecycle_status,root_run_id) values($1,$2,'{"execution_principal":"owner"}','running','running',$1)"#)
        .bind(run)
        .bind(chat)
        .execute(&mut **tx.transaction_mut())
        .await
        .unwrap();
    sqlx::query("insert into task_executions(task_id,chat_id,run_id,principal_id,operation_id,intent_hash,objective,criteria_json,caller_chat_id,limits_json,model_limit,tool_limit,worker_limit,deadline) values($1,$2,$3,'owner',$4,'hash','objective','[]',$5,'{}',1,1,0,4102444800)")
        .bind(task)
        .bind(chat)
        .bind(run)
        .bind(format!("plain-{run}"))
        .bind(caller)
        .execute(&mut **tx.transaction_mut())
        .await
        .unwrap();
}
#[tokio::test]
async fn event_source_is_unique_per_schedule_revision_and_run() {
    let db = fixture().await;
    let row = event_inserted(&db).await;
    let hash = crate::schedules::request_hash(&row.definition).unwrap();
    let mut tx = db.write_transaction().await.unwrap();
    assert!(insert_occurrence(
        &mut tx,
        &row,
        &NewOccurrence {
            id: "event-a",
            operation: "event-a",
            intent_hash: &hash,
            due: 1,
            now: 1,
            omitted: 0,
            state: OccurrenceState::Queued,
            reason: None,
            manual_key: None,
            source_run: Some("source-run"),
        }
    )
    .await
    .unwrap());
    assert!(
        event_recorded_in(&mut tx, &row.id, row.revision, "source-run")
            .await
            .unwrap()
    );
    assert!(
        !event_recorded_in(&mut tx, &row.id, row.revision, "other-run")
            .await
            .unwrap()
    );
    // A different occurrence identity still cannot record a second trigger for the same
    // schedule revision and source run.
    assert!(insert_occurrence(
        &mut tx,
        &row,
        &NewOccurrence {
            id: "event-b",
            operation: "event-b",
            intent_hash: &hash,
            due: 1,
            now: 1,
            omitted: 0,
            state: OccurrenceState::Queued,
            reason: None,
            manual_key: None,
            source_run: Some("source-run"),
        }
    )
    .await
    .is_err());
    tx.commit().await.unwrap();
    let mut tx = db.transaction().await.unwrap();
    let stored = find_occurrence(&mut tx, "owner", "event-a")
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(stored.view.source_run_id.as_deref(), Some("source-run"));
}
#[tokio::test]
async fn project_work_candidates_are_owner_enabled_project_and_kind_scoped() {
    let db = fixture().await;
    let mut paused = event_definition();
    paused.paused = true;
    let mut other_project = event_definition();
    other_project.project_directory_id = Some("other-project".into());
    let mut timed = definition();
    timed.project_directory_id = Some("project".into());
    let mut tx = db.write_transaction().await.unwrap();
    for (id, principal, definition) in [
        (
            "00000000-0000-4000-8000-000000000093",
            "owner",
            event_definition(),
        ),
        ("00000000-0000-4000-8000-000000000094", "owner", paused),
        (
            "00000000-0000-4000-8000-000000000095",
            "owner",
            other_project,
        ),
        ("00000000-0000-4000-8000-000000000096", "owner", timed),
        (
            "00000000-0000-4000-8000-000000000098",
            "other",
            event_definition(),
        ),
    ] {
        assert!(save(
            &mut tx,
            principal,
            &SaveSchedule {
                id: id.into(),
                expected_revision: 0,
                definition,
            },
            None,
            0,
        )
        .await
        .unwrap());
    }
    let retired = "00000000-0000-4000-8000-000000000097";
    assert!(save(
        &mut tx,
        "owner",
        &SaveSchedule {
            id: retired.into(),
            expected_revision: 0,
            definition: event_definition(),
        },
        None,
        0,
    )
    .await
    .unwrap());
    assert!(retire(
        &mut tx,
        "owner",
        &ScheduleMutation {
            id: retired.into(),
            expected_revision: 1,
        },
        0,
    )
    .await
    .unwrap());
    let candidates = event_candidates_in(&mut tx, "owner", "project")
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        candidates
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>(),
        vec!["00000000-0000-4000-8000-000000000093"]
    );
}
#[tokio::test]
async fn root_scope_excludes_children_and_runs_without_a_project() {
    let db = fixture().await;
    crate::storage::db::queries::runs::submissions::fixture::insert_agent_run(
        &db,
        "root",
        1,
        r#"{"execution_principal":"owner","workspace_id":"project"}"#,
    )
    .await
    .unwrap();
    crate::storage::db::queries::runs::submissions::fixture::insert_agent_run_with_parent(
        &db,
        "child",
        1,
        r#"{"execution_principal":"owner","workspace_id":"project"}"#,
        Some("root"),
        "root",
        1,
    )
    .await
    .unwrap();
    crate::storage::db::queries::runs::submissions::fixture::insert_agent_run(
        &db,
        "unscoped",
        1,
        r#"{"execution_principal":"owner"}"#,
    )
    .await
    .unwrap();
    let mut tx = db.transaction().await.unwrap();
    assert_eq!(
        root_run_scope_in(&mut tx, "root").await.unwrap(),
        Some(("owner".to_owned(), "project".to_owned()))
    );
    assert_eq!(root_run_scope_in(&mut tx, "child").await.unwrap(), None);
    assert_eq!(root_run_scope_in(&mut tx, "unscoped").await.unwrap(), None);
    tx.commit().await.unwrap();
}
#[tokio::test]
async fn helper_and_continuation_lineage_reaches_event_admission() {
    let db = fixture().await;
    let row = event_inserted(&db).await;
    let hash = crate::schedules::request_hash(&row.definition).unwrap();
    let mut tx = db.write_transaction().await.unwrap();
    assert!(insert_occurrence(
        &mut tx,
        &row,
        &NewOccurrence {
            id: "event-occ",
            operation: "event-occ",
            intent_hash: &hash,
            due: 1,
            now: 1,
            omitted: 0,
            state: OccurrenceState::Admitting,
            reason: None,
            manual_key: None,
            source_run: Some("source-run"),
        }
    )
    .await
    .unwrap());
    let occurrence = find_occurrence(&mut tx, "owner", "event-occ")
        .await
        .unwrap()
        .unwrap();
    // The event's own admitted run holds the schedule's authority capture.
    accepted_task_in(&mut tx, &occurrence, "event-run", 701, 701, true).await;
    // A helper task submitted from that chat, a continuation of the event run, and an
    // unrelated task that no trigger started.
    plain_task_run(&mut tx, "helper-run", 702, 702, Some(701)).await;
    sqlx::query(r#"insert into agent_runs(id,chat_id,request_json,status,lifecycle_status,root_run_id,previous_run_id) values('continuation-run',701,'{"execution_principal":"owner"}','queued','queued','continuation-run','event-run')"#)
        .execute(&mut **tx.transaction_mut())
        .await
        .unwrap();
    plain_task_run(&mut tx, "ordinary-run", 703, 703, None).await;
    assert!(event_origin_in(&mut tx, "event-run").await.unwrap());
    assert!(event_origin_in(&mut tx, "continuation-run").await.unwrap());
    assert!(event_origin_in(&mut tx, "helper-run").await.unwrap());
    assert!(!event_origin_in(&mut tx, "ordinary-run").await.unwrap());
    tx.commit().await.unwrap();
}
#[tokio::test]
async fn continued_root_keeps_its_schedule_occurrence_active() {
    let db = fixture().await;
    let row = inserted(&db).await;
    insert(&db, &row, "work", OccurrenceState::Submitted).await;
    seed_run(&db, "root", None, "completed").await;
    seed_run(&db, "continuation", None, "running").await;
    sqlx::query("update agent_runs set previous_run_id='root' where id='continuation'")
        .execute(db.pool())
        .await
        .unwrap();
    sqlx::query("update prompt_schedule_occurrences set run_id='root' where id='work'")
        .execute(db.pool())
        .await
        .unwrap();
    let mut tx = db.transaction().await.unwrap();
    assert!(active(&mut tx, &row.id).await.unwrap());
    tx.commit().await.unwrap();
    sqlx::query("update agent_runs set lifecycle_status='completed' where id='continuation'")
        .execute(db.pool())
        .await
        .unwrap();
    let mut tx = db.transaction().await.unwrap();
    assert!(!active(&mut tx, &row.id).await.unwrap());
}

#[tokio::test]
async fn completed_schedule_attempt_stays_active_until_its_command_exits() {
    let db = fixture().await;
    let row = inserted(&db).await;
    insert(&db, &row, "work", OccurrenceState::Submitted).await;
    seed_run(&db, "root", None, "completed").await;
    seed_run(&db, "continuation", None, "completed").await;
    sqlx::query("update agent_runs set previous_run_id='root' where id='continuation'")
        .execute(db.pool())
        .await
        .unwrap();
    sqlx::query("update prompt_schedule_occurrences set run_id='root' where id='work'")
        .execute(db.pool())
        .await
        .unwrap();
    sqlx::query("insert into background_jobs(id,chat_id,started_by_run_id,principal,command,cwd,notify,status,started_at,output_path) values('command',1,'continuation','owner','wait','/tmp','exit','running',1,'unused')").execute(db.pool()).await.unwrap();
    let mut tx = db.transaction().await.unwrap();
    assert!(active(&mut tx, &row.id).await.unwrap());
    tx.commit().await.unwrap();
    sqlx::query("update background_jobs set status='exited',ended_at=2 where id='command'")
        .execute(db.pool())
        .await
        .unwrap();
    let mut tx = db.transaction().await.unwrap();
    assert!(!active(&mut tx, &row.id).await.unwrap());
}

#[tokio::test]
async fn delayed_binding_and_recovery_keep_original_admission_but_follow_current_attempt() {
    for recover_first in [false, true] {
        let db = fixture().await;
        let row = inserted(&db).await;
        let occurrence = insert(&db, &row, "delayed", OccurrenceState::Admitting).await;
        let mut tx = db.write_transaction().await.unwrap();
        accepted_task_in(&mut tx, &occurrence, "original", 7, 9, true).await;
        tx.commit().await.unwrap();
        seed_run(&db, "next", None, "running").await;
        sqlx::query("update agent_runs set chat_id=9,previous_run_id='original' where id='next'")
            .execute(db.pool())
            .await
            .unwrap();
        sqlx::query("update agent_runs set lifecycle_status='completed' where id='original'")
            .execute(db.pool())
            .await
            .unwrap();
        sqlx::query("update task_executions set run_id='next' where task_id=7")
            .execute(db.pool())
            .await
            .unwrap();
        if recover_first {
            recover(&db).await.unwrap();
        } else {
            bind_work(
                &db,
                "delayed",
                &TaskHandle {
                    task_id: 7,
                    chat_id: 9,
                    run_id: "original".into(),
                },
            )
            .await
            .unwrap();
        }
        let rows = activity_page(&db, "owner", &row.id, None).await.unwrap();
        assert_eq!(rows[0].1.state, OccurrenceState::Submitted);
        assert_eq!(rows[0].1.work.as_ref().unwrap().run_id, "next");
        assert_eq!(
            rows[0].1.execution_status,
            Some(kanto_contracts::tasks::TaskExecutionStatus::Running)
        );
        sqlx::query("update agent_runs set lifecycle_status='failed' where id='next'")
            .execute(db.pool())
            .await
            .unwrap();
        sqlx::query("insert into task_results(task_id,run_id,chat_id,status,through_message_id,committed_at) values(7,'next',9,'failed',99,1)").execute(db.pool()).await.unwrap();
        let rows = activity_page(&db, "owner", &row.id, None).await.unwrap();
        assert_eq!(
            rows[0].1.execution_status,
            Some(kanto_contracts::tasks::TaskExecutionStatus::Failed)
        );
        assert_eq!(rows[0].1.result_through_message_id, Some(99));
        let latest = last_for_schedules(&db, "owner", &[row.id.clone()])
            .await
            .unwrap();
        assert_eq!(latest[&row.id], rows[0].1);
    }
}

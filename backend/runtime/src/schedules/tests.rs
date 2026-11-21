//! Domain policy tests; no runtime, provider or real profile is launched.
use super::*;
use kanto_contracts::runs::access::AccessScope;
fn definition() -> ScheduleDefinition {
    ScheduleDefinition {
        name: "Exact prompt".into(),
        prompt: "\r\n α\n你好\r\n".into(),
        project_directory_id: Some("project".into()),
        bot_id: Some("durable-bot".into()),
        agent_id: Some("main-profile".into()),
        selection: ScheduleSelection::Direct {
            provider_id: "p".into(),
            account_id: "exact-account".into(),
            model_id: "exact-model".into(),
        },
        access_scope: AccessScope::ReadOnly,
        timing: ScheduleTiming::Once {
            at: 50,
            timezone: "UTC".into(),
        },
        overlap: OverlapPolicy::SkipWhileActive,
        missed: MissedPolicy::Skip { grace_seconds: 30 },
        limits: kanto_contracts::tasks::TaskLimits {
            model_attempts: 2,
            tool_calls: 3,
            parallel_workers: 0,
            elapsed_seconds: 30,
        },
        paused: true,
        workflow: None,
    }
}

#[tokio::test]
async fn largest_accepted_event_arguments_remain_readable_after_trigger_injection() {
    let db = q::tests::fixture().await;
    let id = "00000000-0000-4000-8000-000000000093";
    let mut definition = q::tests::event_definition();
    definition.workflow.as_mut().unwrap().args = serde_json::json!({"payload": ""});
    let overhead = serde_json::to_vec(&definition).unwrap().len();
    let room = MAX_SNAPSHOT_BYTES - TRIGGER_RESERVE_BYTES - overhead;
    definition.workflow.as_mut().unwrap().args["payload"] = serde_json::json!("x".repeat(room));
    validate_saved_size(&definition).unwrap();
    let mut too_large = definition.clone();
    too_large.workflow.as_mut().unwrap().args["payload"] = serde_json::json!("x".repeat(room + 1));
    assert!(validate_saved_size(&too_large).is_err());
    save_project_work(&db, id, definition).await;
    project_run(&db, "run-accepted-boundary", "project").await;
    assert!(crate::runs::lifecycle::settle(
        &db,
        "run-accepted-boundary",
        TerminalStatus::Completed,
        None
    )
    .await
    .unwrap());
    let rows = activity(&db, &owner_principal(), id.into(), None)
        .await
        .unwrap()
        .occurrences;
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].source_run_id.as_deref(),
        Some("run-accepted-boundary")
    );
}
/// A pin is part of occurrence identity. Prompt schedules keep their stored
/// bytes and hash, and the same pinned version reconciles to one identity.
#[test]
fn scheduled_workflow_pin_is_part_of_occurrence_identity() {
    let prompt = definition();
    assert!(serde_json::to_value(&prompt)
        .unwrap()
        .get("workflow")
        .is_none());
    let plain = request_from_definition(&prompt, "schedule-hash").unwrap();
    assert_eq!(
        request_hash(&prompt).unwrap(),
        crate::tasks::intent_hash(&plain).unwrap()
    );
    let mut pinned = definition();
    pinned.workflow = Some(ScheduledWorkflow {
        reference: kanto_contracts::workflows::Reference {
            id: "review-projects".into(),
            revision: 2,
        },
        args: serde_json::json!({"topics": ["first"]}),
    });
    let identity = request_hash(&pinned).unwrap();
    assert_ne!(identity, request_hash(&prompt).unwrap());
    assert_eq!(request_hash(&pinned.clone()).unwrap(), identity);
    let mut later_version = pinned.clone();
    later_version.workflow.as_mut().unwrap().reference.revision = 3;
    assert_ne!(request_hash(&later_version).unwrap(), identity);
}
fn occurrence(definition: ScheduleDefinition) -> q::Occurrence {
    q::Occurrence {
        sequence: 1,
        principal: "verified-owner".into(),
        definition,
        operation: "stable-occurrence".into(),
        view: OccurrenceView {
            id: "occurrence".into(),
            schedule_id: "schedule".into(),
            schedule_revision: 1,
            due_at: 50,
            observed_at: 51,
            manual: false,
            omitted: 0,
            state: OccurrenceState::Queued,
            reason: None,
            work: None,
            execution_status: None,
            result_through_message_id: None,
            source_run_id: None,
        },
    }
}
#[test]
fn normal_work_intent_keeps_pins_budgets_bot_and_agent_separate() {
    let definition = definition();
    let input = task_intent(&occurrence(definition.clone())).unwrap();
    assert_eq!(input.request.bot_id.as_deref(), Some("durable-bot"));
    assert_eq!(input.request.agent_id.as_deref(), Some("main-profile"));
    assert_eq!(
        input.request.preferred_account_id.as_deref(),
        Some("exact-account")
    );
    assert_eq!(
        input.request.preferred_model_id.as_deref(),
        Some("exact-model")
    );
    assert_eq!(input.request.prompt, definition.prompt);
    assert_eq!(input.limits, definition.limits);
    assert_eq!(input.operation_id, "stable-occurrence");
    assert_eq!(input.request.chat_id, 0);
    assert!(input.request.attachment_ids.is_empty());
    assert!(crate::tasks::validate(&input).is_ok());
}
#[test]
fn paused_schedules_keep_exact_pool_refs() {
    let mut definition = definition();
    definition.access_scope = AccessScope::FullAccess;
    definition.selection = ScheduleSelection::Pool {
        pool_id: "retired-pool".into(),
        alias_id: "exact-alias".into(),
        revision: 7,
    };
    assert!(validate(&definition).is_ok());
    assert_eq!(support_reason(&FixedCalendar, &definition), None);
    let pool_intent = task_intent(&occurrence(definition.clone())).unwrap();
    assert_eq!(
        pool_intent.request.model_selection,
        Some(
            kanto_contracts::providers::pools::ModelSelection::PoolAlias {
                pool_id: "retired-pool".into(),
                alias_id: "exact-alias".into(),
                revision: 7
            }
        )
    );
    assert!(
        pool_intent.request.preferred_provider_id.is_none()
            && pool_intent.request.preferred_account_id.is_none()
            && pool_intent.request.preferred_model_id.is_none()
    );
    let reloaded: ScheduleDefinition =
        serde_json::from_str(&serde_json::to_string(&definition).unwrap()).unwrap();
    assert_eq!(reloaded, definition);
    assert!(reloaded.paused);
}
#[tokio::test]
async fn persisted_paused_retired_pool_reference_cannot_activate_or_run_now() {
    let db = q::tests::fixture().await;
    let principal = Principal::verified("owner".into(), "admin".into());
    let mut definition = q::tests::definition();
    definition.paused = true;
    definition.selection = ScheduleSelection::Pool {
        pool_id: "retired-pool".into(),
        alias_id: "stable-alias".into(),
        revision: 9,
    };
    let request = SaveSchedule {
        id: "00000000-0000-4000-8000-000000000079".into(),
        expected_revision: 0,
        definition: definition.clone(),
    };
    let view = save_with_calendar(&db, &principal, request, &FixedCalendar, 100)
        .await
        .unwrap();
    assert_eq!(view.definition, definition);
    assert_eq!(view.next_at, None);
    assert!(view.support_reason.is_some());
    assert!(pause(
        &db,
        &principal,
        PauseSchedule {
            target: ScheduleMutation {
                id: view.id.clone(),
                expected_revision: 1
            },
            paused: false
        }
    )
    .await
    .is_err());
    assert!(run_now_at(
        &db,
        &principal,
        RunScheduleNow {
            target: ScheduleMutation {
                id: view.id.clone(),
                expected_revision: 1
            },
            operation_id: "explicit".into(),
        },
        100
    )
    .await
    .is_err());
    assert_eq!(
        load(&db, &principal, view.id).await.unwrap().definition,
        definition
    );
}
#[tokio::test]
async fn repaired_unavailable_one_shot_keeps_original_time_and_is_claimed_once() {
    let db = q::tests::fixture().await;
    let principal = Principal::verified("owner".into(), "admin".into());
    let mut definition = q::tests::definition();
    definition.paused = true;
    definition.timing = ScheduleTiming::Once {
        at: 150,
        timezone: "UTC".into(),
    };
    let direct = definition.selection.clone();
    definition.selection = ScheduleSelection::Pool {
        pool_id: "missing".into(),
        alias_id: "missing".into(),
        revision: 1,
    };
    let id = "00000000-0000-4000-8000-000000000081".to_owned();
    let saved = save_with_calendar(
        &db,
        &principal,
        SaveSchedule {
            id: id.clone(),
            expected_revision: 0,
            definition: definition.clone(),
        },
        &FixedCalendar,
        100,
    )
    .await
    .unwrap();
    assert_eq!(saved.next_at, None);
    definition.selection = direct;
    definition.paused = false;
    let repaired = save_with_calendar(
        &db,
        &principal,
        SaveSchedule {
            id: id.clone(),
            expected_revision: 1,
            definition,
        },
        &FixedCalendar,
        100,
    )
    .await
    .unwrap();
    assert_eq!(repaired.next_at, Some(150));
    let mut tx = db.transaction().await.unwrap();
    let row = q::load(&mut tx, "owner", &id).await.unwrap().unwrap();
    tx.commit().await.unwrap();
    assert!(claim_due(&db, &FixedCalendar, &row, 150).await.unwrap());
    assert!(!claim_due(&db, &FixedCalendar, &row, 150).await.unwrap());
}

#[tokio::test]
async fn consumed_one_shot_is_not_rearmed_by_name_edit_or_pause_resume() {
    let db = q::tests::fixture().await;
    let principal = Principal::verified("owner".into(), "admin".into());
    let mut definition = q::tests::definition();
    definition.timing = ScheduleTiming::Once {
        at: 10,
        timezone: "UTC".into(),
    };
    let id = "00000000-0000-4000-8000-000000000080".to_owned();
    save_with_calendar(
        &db,
        &principal,
        SaveSchedule {
            id: id.clone(),
            expected_revision: 0,
            definition: definition.clone(),
        },
        &FixedCalendar,
        0,
    )
    .await
    .unwrap();
    let mut tx = db.transaction().await.unwrap();
    let row = q::load(&mut tx, "owner", &id).await.unwrap().unwrap();
    tx.commit().await.unwrap();
    assert!(claim_due(&db, &FixedCalendar, &row, 10).await.unwrap());
    definition.name = "Name only".into();
    assert_eq!(
        save_with_calendar(
            &db,
            &principal,
            SaveSchedule {
                id: id.clone(),
                expected_revision: 1,
                definition: definition.clone()
            },
            &FixedCalendar,
            11
        )
        .await
        .unwrap()
        .next_at,
        None
    );
    let paused = pause(
        &db,
        &principal,
        PauseSchedule {
            target: ScheduleMutation {
                id: id.clone(),
                expected_revision: 2,
            },
            paused: true,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        pause(
            &db,
            &principal,
            PauseSchedule {
                target: ScheduleMutation {
                    id,
                    expected_revision: paused.revision
                },
                paused: false
            }
        )
        .await
        .unwrap()
        .next_at,
        None
    );
}
#[test]
fn stable_occurrence_id_includes_revision_not_mutable_names() {
    assert_eq!(stable_id("s", 1, "timed/50"), stable_id("s", 1, "timed/50"));
    assert_ne!(stable_id("s", 1, "timed/50"), stable_id("s", 2, "timed/50"));
    assert_ne!(
        stable_id("s", 1, "timed/50"),
        stable_id("s", 1, "manual/50")
    );
}
#[test]
fn explicit_limits_required_no_default_spend_or_auto_enable() {
    let mut definition = definition();
    definition.limits.model_attempts = 0;
    assert!(validate(&definition).is_err());
    definition.limits.model_attempts = 2;
    definition.limits.elapsed_seconds = 0;
    assert!(validate(&definition).is_err());
    definition.limits.elapsed_seconds = 30;
    definition.missed = MissedPolicy::Latest {
        within_seconds: 8 * 86400,
    };
    assert!(validate(&definition).is_err());
}
fn project_work_definition() -> ScheduleDefinition {
    let mut definition = definition();
    definition.timing = ScheduleTiming::AfterProjectWork {
        outcomes: vec![HookOriginalOutcome::Succeeded],
    };
    definition.workflow = Some(ScheduledWorkflow {
        reference: kanto_contracts::workflows::Reference {
            id: "review-projects".into(),
            revision: 2,
        },
        args: serde_json::json!({"topics": ["first"]}),
    });
    definition
}
#[test]
fn project_work_trigger_needs_saved_workflow_explicit_project_and_outcome() {
    assert!(validate(&project_work_definition()).is_ok());
    let mut missing_workflow = project_work_definition();
    missing_workflow.workflow = None;
    assert!(validate(&missing_workflow).is_err());
    let mut missing_project = project_work_definition();
    missing_project.project_directory_id = None;
    assert!(validate(&missing_project).is_err());
    let mut no_outcome = project_work_definition();
    no_outcome.timing = ScheduleTiming::AfterProjectWork {
        outcomes: Vec::new(),
    };
    assert!(validate(&no_outcome).is_err());
    let mut array_args = project_work_definition();
    array_args.workflow.as_mut().unwrap().args = serde_json::json!(["not", "an", "object"]);
    assert!(validate(&array_args).is_err());
}
#[test]
fn project_work_trigger_has_no_clock_time_and_reserves_the_trigger_argument() {
    let definition = project_work_definition();
    assert_eq!(support_reason(&FixedCalendar, &definition), None);
    assert_eq!(
        calendar::first(&FixedCalendar, &definition.timing, 0).unwrap(),
        None
    );
    assert!(reserve_trigger_key(&definition).is_ok());
    let mut forged = definition.clone();
    forged.workflow.as_mut().unwrap().args = serde_json::json!({"trigger": {"run_id": "forged"}});
    assert!(reserve_trigger_key(&forged).is_err());
}
#[test]
fn project_work_snapshot_adds_only_the_trigger_argument() {
    let saved = project_work_definition();
    let mut snapshot = saved.clone();
    add_trigger(&mut snapshot, "source-run", HookOriginalOutcome::Failed).unwrap();
    assert_eq!(saved_definition(&snapshot, true), saved);
    assert_ne!(saved_definition(&snapshot, false), saved);
    assert_ne!(
        request_hash(&snapshot).unwrap(),
        request_hash(&saved).unwrap()
    );
    let args = &snapshot.workflow.as_ref().unwrap().args;
    assert_eq!(args["trigger"]["run_id"], "source-run");
    assert_eq!(args["trigger"]["outcome"], "failed");
}
fn owner_principal() -> Principal {
    Principal::verified("owner".into(), "admin".into())
}
async fn save_project_work(db: &Database, id: &str, definition: ScheduleDefinition) {
    let mut tx = db.write_transaction().await.unwrap();
    assert!(q::save(
        &mut tx,
        "owner",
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
    tx.commit().await.unwrap();
}
async fn project_run(db: &Database, run: &str, project: &str) {
    crate::storage::db::queries::runs::submissions::fixture::insert_agent_run(
        db,
        run,
        1,
        &format!(r#"{{"execution_principal":"owner","workspace_id":"{project}"}}"#),
    )
    .await
    .unwrap();
}
#[tokio::test]
async fn settled_root_run_records_one_project_work_occurrence() {
    let db = q::tests::fixture().await;
    let id = "00000000-0000-4000-8000-000000000091";
    save_project_work(&db, id, q::tests::event_definition()).await;
    project_run(&db, "root-run", "project").await;
    assert!(
        crate::runs::lifecycle::settle(&db, "root-run", TerminalStatus::Completed, None)
            .await
            .unwrap()
    );
    // The terminal row already won, so a repeated settlement records nothing new.
    assert!(
        !crate::runs::lifecycle::settle(&db, "root-run", TerminalStatus::Completed, None)
            .await
            .unwrap()
    );
    let occurrences = activity(&db, &owner_principal(), id.into(), None)
        .await
        .unwrap()
        .occurrences;
    assert_eq!(occurrences.len(), 1);
    assert_eq!(occurrences[0].source_run_id.as_deref(), Some("root-run"));
    assert_eq!(occurrences[0].state, OccurrenceState::Queued);
    let mut tx = db.transaction().await.unwrap();
    let snapshot = q::find_occurrence(&mut tx, "owner", &occurrences[0].id)
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    let args = &snapshot.definition.workflow.as_ref().unwrap().args;
    assert_eq!(args["trigger"]["run_id"], "root-run");
    assert_eq!(args["trigger"]["outcome"], "succeeded");
    // The saved schedule keeps its own arguments; only the admitted snapshot has the trigger.
    let mut tx = db.transaction().await.unwrap();
    let saved = q::load(&mut tx, "owner", id).await.unwrap().unwrap();
    tx.commit().await.unwrap();
    assert!(saved
        .definition
        .workflow
        .as_ref()
        .unwrap()
        .args
        .get("trigger")
        .is_none());
}
#[tokio::test]
async fn outcome_filter_and_persisted_cancellation_decide_the_trigger() {
    let db = q::tests::fixture().await;
    let id = "00000000-0000-4000-8000-000000000092";
    let mut definition = q::tests::event_definition();
    definition.timing = ScheduleTiming::AfterProjectWork {
        outcomes: vec![HookOriginalOutcome::Cancelled],
    };
    save_project_work(&db, id, definition).await;
    project_run(&db, "failed-run", "project").await;
    project_run(&db, "elsewhere-run", "other-project").await;
    project_run(&db, "racing-run", "project").await;
    // A failed root is outside this saved outcome filter.
    assert!(
        crate::runs::lifecycle::settle(&db, "failed-run", TerminalStatus::Failed, None)
            .await
            .unwrap()
    );
    // Another project never matches this schedule.
    assert!(
        crate::runs::lifecycle::settle(&db, "elsewhere-run", TerminalStatus::Cancelled, None)
            .await
            .unwrap()
    );
    // A completion that loses to a durable cancellation request persists as cancelled.
    sqlx::query("update agent_runs set lifecycle_status='cancelling' where id='racing-run'")
        .execute(db.sqlite_pool().expect("SQLite fixture"))
        .await
        .unwrap();
    assert!(
        crate::runs::lifecycle::settle(&db, "racing-run", TerminalStatus::Completed, None)
            .await
            .unwrap()
    );
    let occurrences = activity(&db, &owner_principal(), id.into(), None)
        .await
        .unwrap()
        .occurrences;
    assert_eq!(occurrences.len(), 1);
    assert_eq!(occurrences[0].source_run_id.as_deref(), Some("racing-run"));
}

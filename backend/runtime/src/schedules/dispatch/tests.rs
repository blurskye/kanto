//! Real injected-clock occurrence consumer; callback deliberately fails before
//! any effect to test a refused admission, never fabricates a work receipt.
use super::*;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Mutex,
};
fn admission(
    calls: Arc<AtomicUsize>,
    seen: Arc<Mutex<Vec<kanto_contracts::tasks::SubmitTask>>>,
) -> ScheduleAdmission {
    Arc::new(move |principal, submission| {
        let calls = calls.clone();
        let seen = seen.clone();
        Box::pin(async move {
            assert_eq!(principal.user_id(), "owner");
            assert!(principal.is_admin());
            seen.lock().unwrap().push(submission.intent().clone());
            calls.fetch_add(1, Ordering::SeqCst);
            anyhow::bail!("Deliberate test-only refusal before any effects")
        })
    })
}
#[tokio::test]
async fn due_occurrence_admits_at_saved_access_and_never_replays_a_refusal() {
    let db = q::tests::fixture().await;
    let row = q::tests::inserted(&db).await;
    let mut definition = row.definition.clone();
    definition.access_scope = kanto_contracts::runs::access::AccessScope::AutoReview;
    let mut tx = db.write_transaction().await.unwrap();
    q::save(
        &mut tx,
        "owner",
        &kanto_contracts::schedules::SaveSchedule {
            id: row.id.clone(),
            expected_revision: row.revision,
            definition: definition.clone(),
        },
        row.next_at,
        0,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let admit = admission(calls.clone(), seen.clone());
    let lifecycle = RuntimeLifecycle::new_shared();
    // The due run needs no manual action, even with tool calls and write access.
    tick_at(
        &db,
        &lifecycle,
        &super::super::calendar::FixedCalendar,
        &admit,
        "",
        0,
        32400,
    )
    .await
    .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let input = seen.lock().unwrap()[0].clone();
    assert_eq!(
        input.request.prompt.as_bytes(),
        row.definition.prompt.as_bytes()
    );
    assert_eq!(input.limits, definition.limits);
    assert_eq!(input.request.access_scope, definition.access_scope);
    for now in [32401, 32402, 32403] {
        tick_at(
            &db,
            &lifecycle,
            &super::super::calendar::FixedCalendar,
            &admit,
            "",
            0,
            now,
        )
        .await
        .unwrap();
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let mut tx = db.transaction().await.unwrap();
    let o = q::find_occurrence(
        &mut tx,
        "owner",
        &super::super::stable_id(&row.id, row.revision + 1, "timed/32400"),
    )
    .await
    .unwrap()
    .unwrap();
    // No task receipt exists for the operation, so the refusal is settled as blocked.
    assert_eq!(o.view.state, OccurrenceState::Blocked);
    tx.commit().await.unwrap();
}
#[tokio::test]
async fn due_bot_schedule_leaves_bot_asks_to_the_run() {
    let db = q::tests::fixture().await;
    let row = q::tests::inserted(&db).await;
    use crate::storage::db::test_support::execute;
    execute(&db, "insert into bots(id,principal_id,name,icon,agent_id,ask_first,created_at) values('bot','owner','Bot','bot','agent','[\"commands\"]',0)")
        .await.unwrap();
    let mut definition = row.definition.clone();
    definition.bot_id = Some("bot".into());
    definition.access_scope = kanto_contracts::runs::access::AccessScope::WorkspaceWrite;
    let mut tx = db.write_transaction().await.unwrap();
    q::save(
        &mut tx,
        "owner",
        &kanto_contracts::schedules::SaveSchedule {
            id: row.id.clone(),
            expected_revision: row.revision,
            definition,
        },
        row.next_at,
        0,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let calls = Arc::new(AtomicUsize::new(0));
    let admit = admission(calls.clone(), Arc::new(Mutex::new(Vec::new())));
    let lifecycle = RuntimeLifecycle::new_shared();
    tick_at(
        &db,
        &lifecycle,
        &super::super::calendar::FixedCalendar,
        &admit,
        "",
        0,
        32400,
    )
    .await
    .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}
#[tokio::test]
async fn completed_attempt_with_unconfirmed_lookup_is_resolved_on_the_next_tick() {
    let db = q::tests::fixture().await;
    let row = q::tests::inserted(&db).await;
    super::super::claim_due(&db, &super::super::calendar::FixedCalendar, &row, 32400)
        .await
        .unwrap();
    let id = super::super::stable_id(&row.id, row.revision, "timed/32400");
    let mut tx = db.write_transaction().await.unwrap();
    let occurrence = q::find_occurrence(&mut tx, "owner", &id)
        .await
        .unwrap()
        .unwrap();
    assert!(q::begin_admission(&mut tx, &occurrence).await.unwrap());
    tx.commit().await.unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let admit = admission(calls.clone(), Arc::new(Mutex::new(vec![])));
    tick_at(
        &db,
        &RuntimeLifecycle::new_shared(),
        &super::super::calendar::FixedCalendar,
        &admit,
        "",
        0,
        32401,
    )
    .await
    .unwrap();
    let mut tx = db.transaction().await.unwrap();
    assert_eq!(
        q::find_occurrence(&mut tx, "owner", &id)
            .await
            .unwrap()
            .unwrap()
            .view
            .state,
        OccurrenceState::Blocked
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn stopped_lifecycle_and_revoked_owner_never_invoke_common_acceptance() {
    let db = q::tests::fixture().await;
    q::tests::inserted(&db).await;
    let calls = Arc::new(AtomicUsize::new(0));
    let admit = admission(calls.clone(), Arc::new(Mutex::new(Vec::new())));
    crate::storage::db::test_support::execute(&db, "update users set role='user' where id='owner'")
        .await
        .unwrap();
    let lifecycle = RuntimeLifecycle::new_shared();
    tick_at(
        &db,
        &lifecycle,
        &super::super::calendar::FixedCalendar,
        &admit,
        "",
        0,
        32400,
    )
    .await
    .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    crate::storage::db::test_support::execute(
        &db,
        "update users set role='admin' where id='owner'",
    )
    .await
    .unwrap();
    lifecycle.request_stop();
    tick_at(
        &db,
        &lifecycle,
        &super::super::calendar::FixedCalendar,
        &admit,
        "",
        0,
        32401,
    )
    .await
    .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

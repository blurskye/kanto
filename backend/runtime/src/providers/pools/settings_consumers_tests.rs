//! Owner tests for routing/usage writer coupling.
use super::*;
use kanto_contracts::providers::usage::reporting as usage;
async fn fixture() -> Database {
    let db = crate::storage::db::queries::providers::pools::tests::fixture().await;
    crate::storage::db::migrations::provider_usage::migrate(&db)
        .await
        .unwrap();
    db
}
async fn accepted(db: &Database) -> AcceptedSelection {
    admit_selection(
        db,
        "owner",
        ModelSelection::Direct {
            provider_id: "openai".into(),
            account_id: "a".into(),
            model_id: "gpt-6".into(),
            protocol: ModelProtocol::OpenAiResponses,
        },
        EngineRouting::ExactOnly,
    )
    .await
    .unwrap()
}
fn requirements() -> CapabilityRequirements {
    CapabilityRequirements {
        input_tokens: 100,
        output_tokens: 100,
        ..Default::default()
    }
}
fn observation(
    reservation: &ReservedOperation,
    logical: &str,
) -> crate::providers::usage_reporting::AttemptObservation {
    crate::providers::usage_reporting::AttemptObservation {
        principal_id: "owner".into(),
        attempt: usage::AttemptView {
            logical_id: logical.into(),
            attempt_id: reservation.id.clone(),
            revision: 0,
            logical_started_at: 100,
            started_at: 100,
            observed_at: 100,
            run_id: Some("run".into()),
            project_id: None,
            agent_id: None,
            operation: "text_generation".into(),
            origin: usage::Origin::Chat,
            route: usage::Route {
                provider_id: reservation.route.provider_id.clone(),
                account_id: reservation.route.account_id.clone(),
                account_label: "a".into(),
                model_id: reservation.route.model_id.clone(),
                protocol: "open_ai_responses".into(),
                pool_id: reservation.route.pool_id.clone(),
                alias_id: reservation.route.alias_id.clone(),
                pool_revision: reservation
                    .route
                    .pool_revision
                    .and_then(|n| u64::try_from(n).ok()),
                requested_tier: None,
                observed_tier: None,
            },
            outcome: usage::Outcome::Pending,
            duration_ms: None,
            first_token_ms: None,
            generation_ms: None,
            tokens: Default::default(),
            costs: vec![],
            failover_reason: None,
        },
    }
}
#[tokio::test]
async fn pending_usage_denial_rolls_back_the_entire_shared_route_reservation() {
    let db = fixture().await;
    let selected = accepted(&db).await;
    // The documented account-label bound is 4096 BYTES, not the 256-byte ID
    // bound. Prove a valid Unicode label and both writer facts before rollback.
    let mut tx = db.write_transaction().await.unwrap();
    let valid = reserve_operation_in(
        &mut tx,
        &selected,
        "run",
        "valid",
        &requirements(),
        &Continuity::Portable { preferred: None },
        100,
    )
    .await
    .unwrap();
    let mut good = observation(&valid, "valid");
    good.attempt.route.account_label = "界".repeat(1365) + "x";
    crate::providers::usage_reporting::UsageReporting::record_attempt_in(&mut tx, &good)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        queries::tests::consumer_reservation_counts(&db).await,
        (1, 1)
    );
    settle_operation(&db, &selected, &valid, AttemptOutcome::NotSent, 101)
        .await
        .unwrap();
    let before = queries::tests::consumer_reservation_counts(&db).await;
    let mut tx = db.write_transaction().await.unwrap();
    let r = reserve_operation_in(
        &mut tx,
        &selected,
        "run",
        "denied",
        &requirements(),
        &Continuity::Portable { preferred: None },
        102,
    )
    .await
    .unwrap();
    let mut bad = observation(&r, "denied");
    bad.attempt.route.account_label = "界".repeat(1365) + "xx";
    assert!(
        crate::providers::usage_reporting::UsageReporting::record_attempt_in(&mut tx, &bad)
            .await
            .is_err()
    );
    tx.rollback().await.unwrap();
    assert_eq!(queries::tests::consumer_reservation_counts(&db).await, before,
        "denied pending usage must roll back only its entire reservation; valid prior facts survive");
}
#[tokio::test]
async fn real_total_correction_changes_one_commitment_but_never_unlocks_unknown_effects() {
    let db = fixture().await;
    let selected = accepted(&db).await;
    let reporter = crate::providers::usage_reporting::UsageReporting::new(db.clone());
    let mut tx = db.write_transaction().await.unwrap();
    let r = reserve_operation_in(
        &mut tx,
        &selected,
        "run",
        "logical",
        &requirements(),
        &Continuity::Portable { preferred: None },
        100,
    )
    .await
    .unwrap();
    crate::providers::usage_reporting::UsageReporting::record_attempt_in(
        &mut tx,
        &observation(&r, "logical"),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    begin_dispatch(&db, &selected, &r, "run").await.unwrap();
    settle_operation(&db, &selected, &r, AttemptOutcome::Unknown, 101)
        .await
        .unwrap();
    let mut correction = observation(&r, "logical");
    correction.attempt.revision = 1;
    correction.attempt.observed_at = 102;
    correction.attempt.outcome = usage::Outcome::Unknown;
    correction.attempt.tokens.total = Some(37);
    correction.attempt.tokens.source = "adapter-total".into();
    reporter.settle_attempt(&correction, 0).await.unwrap();
    reporter.settle_attempt(&correction, 0).await.unwrap();
    let row = queries::tests::consumer_reservation_settlement(&db, &r.id).await;
    assert_eq!(row, (37, "unknown".into()));
    correction.attempt.tokens.total = Some(2);
    assert!(reporter.settle_attempt(&correction, 0).await.is_err());
    let mut tx = db.transaction().await.unwrap();
    assert_eq!(
        queries::pressure(&mut tx, Some("a"), None, None)
            .await
            .unwrap()
            .active,
        0
    );
    tx.rollback().await.unwrap();
    assert!(reserve_operation(
        &db,
        &selected,
        "run",
        "logical",
        &requirements(),
        &Continuity::Portable { preferred: None },
        103
    )
    .await
    .is_err());
}

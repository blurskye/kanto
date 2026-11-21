//! The feed over a disposable database that holds one fact of every kind.
use super::*;
use crate::storage::db::queries::attention::fixture as seed;
use crate::storage::db::queries::schedules::{self as q, tests as scheduled};
use kanto_contracts::{
    connectors::*,
    providers::quota::{MeasuredWindow, Period, ResetBenefit, WindowKind},
    runs::questions::{Question, QuestionKind, QuestionOption},
    schedules::*,
    secrets::*,
    tasks::TaskHandle,
};

const NOW: i64 = 1_800_000_000;
const OWNER: &str = "owner";
const LEGACY: &str = "00000000-0000-4000-8000-0000000000c1";
const RESULT: &str = "00000000-0000-4000-8000-0000000000c2";
const BLOCKED: &str = "00000000-0000-4000-8000-0000000000c3";
const UNSUPPORTED: &str = "00000000-0000-4000-8000-0000000000c4";

fn owner() -> Principal {
    Principal::verified(OWNER.into(), "admin".into())
}

fn prompt(header: &str, options: &[&str]) -> String {
    serde_json::to_string(&[Question {
        question: format!("{header} question?"),
        header: Some(header.into()),
        options: options
            .iter()
            .map(|label| QuestionOption {
                label: (*label).into(),
                description: None,
            })
            .collect(),
        multi_select: false,
        kind: QuestionKind::Choice,
        allow_other: false,
    }])
    .unwrap()
}

async fn run(db: &Database, id: &str, chat: i64, state: &str, error: Option<&str>) {
    seed::run(db, id, chat, OWNER, state, error, NOW - 3600).await;
}

async fn ask(db: &Database, id: &str, run: &str, chat: i64, at: i64, header: &str) {
    seed::question(db, id, run, chat, at, &prompt(header, &["Allow", "Deny"])).await;
}

async fn schedule(
    db: &Database,
    id: &str,
    name: &str,
    definition: ScheduleDefinition,
) -> q::Record {
    let mut definition = definition;
    definition.name = name.into();
    let mut tx = db.write_transaction().await.unwrap();
    let input = SaveSchedule {
        id: id.into(),
        expected_revision: 0,
        definition,
    };
    assert!(q::save(&mut tx, OWNER, &input, Some(NOW + 3600), 0)
        .await
        .unwrap());
    let record = q::load(&mut tx, OWNER, id).await.unwrap().unwrap();
    tx.commit().await.unwrap();
    record
}

async fn occurrence(
    db: &Database,
    record: &q::Record,
    id: &str,
    state: OccurrenceState,
    reason: Option<&str>,
    due: i64,
) {
    let hash = crate::schedules::request_hash(&record.definition).unwrap();
    let mut tx = db.write_transaction().await.unwrap();
    assert!(q::insert_occurrence(
        &mut tx,
        record,
        &q::NewOccurrence {
            id,
            operation: id,
            intent_hash: &hash,
            due,
            now: due,
            omitted: 0,
            state,
            reason,
            manual_key: None,
            source_run: None,
        },
    )
    .await
    .unwrap());
    tx.commit().await.unwrap();
}

/// A schedule whose last occurrence ran and left a report for the owner.
async fn finished_schedule(db: &Database) {
    let record = schedule(db, RESULT, "Nightly review", scheduled::definition()).await;
    occurrence(
        db,
        &record,
        "occurrence-result",
        OccurrenceState::Admitting,
        None,
        NOW - 7200,
    )
    .await;
    let mut tx = db.write_transaction().await.unwrap();
    let found = q::find_occurrence(&mut tx, OWNER, "occurrence-result")
        .await
        .unwrap()
        .unwrap();
    scheduled::accepted_task_in(&mut tx, &found, "run-result", 71, 70, true).await;
    tx.commit().await.unwrap();
    q::bind_work(
        db,
        "occurrence-result",
        &TaskHandle {
            task_id: 71,
            chat_id: 70,
            run_id: "run-result".into(),
        },
    )
    .await
    .unwrap();
    seed::report(db, "run-result", 71, 70, 55, NOW - 7000).await;
}

async fn seed_schedules(db: &Database) {
    let mut unsupported = scheduled::definition();
    unsupported.timing = ScheduleTiming::Once {
        at: NOW + 60,
        timezone: "Nowhere/Land".into(),
    };
    schedule(db, UNSUPPORTED, "Morning review", unsupported).await;
    let blocked = schedule(db, BLOCKED, "Weekly digest", scheduled::definition()).await;
    occurrence(
        db,
        &blocked,
        "occurrence-blocked",
        OccurrenceState::Blocked,
        Some("No task was accepted for this occurrence."),
        NOW - 100,
    )
    .await;
    finished_schedule(db).await;
}

async fn providers(db: &scheduled::Fixture) {
    for (id, label, owner) in [
        ("acct-low", "OpenCode", Some(OWNER)),
        ("acct-out", "Codex", Some(OWNER)),
        // Nobody has signed this one in yet.
        ("acct-new", "Claude", None),
    ] {
        seed::account(db, id, label, owner).await;
    }
    let window = |id: &str, percent: f64, reset: Option<i64>| MeasuredWindow {
        window: kanto_contracts::providers::quota::Window {
            id: id.into(),
            label: id.to_uppercase(),
            kind: WindowKind::Tokens,
            period: Period::Weekly,
            used: None,
            limit: None,
            remaining: None,
            used_percent: Some(percent),
            reset_at: reset.map(|at| {
                chrono::DateTime::from_timestamp(at, 0)
                    .unwrap()
                    .to_rfc3339()
            }),
            breakdown: vec![],
        },
        unit: "percent".into(),
        semantics: "weekly".into(),
        model_ids: vec![],
        operation: None,
    };
    let snapshot = |account: &str, allowed: Option<bool>, windows, benefits| SubjectSnapshot {
        provider_id: "p".into(),
        account_id: account.into(),
        verified_subject: None,
        revision: 1,
        observed_at: NOW - 60,
        fresh_until: NOW + 3000,
        source: "test".into(),
        ordinary_usage_allowed: allowed,
        windows,
        benefits,
        available_reset_count: None,
    };
    let low = snapshot(
        "acct-low",
        Some(true),
        vec![
            window("weekly", 94.0, Some(NOW + 86_400)),
            window("daily", 20.0, Some(NOW + 3600)),
            // Already reset: its percentage no longer says anything.
            window("monthly", 99.0, Some(NOW - 10)),
        ],
        Some(vec![
            ResetBenefit {
                id: "benefit-1".into(),
                expires_at: Some(NOW + 86_400),
                affected_windows: vec![],
                available: true,
            },
            ResetBenefit {
                id: "benefit-late".into(),
                expires_at: Some(NOW + 10 * 86_400),
                affected_windows: vec![],
                available: true,
            },
            ResetBenefit {
                id: "benefit-used".into(),
                expires_at: Some(NOW + 3600),
                affected_windows: vec![],
                available: false,
            },
        ]),
    );
    let out = snapshot(
        "acct-out",
        Some(false),
        vec![window("primary", 40.0, None)],
        None,
    );
    let reporting = UsageReporting::new((**db).clone());
    for snapshot in [low, out] {
        reporting.record_quota(OWNER, &snapshot).await.unwrap();
    }
}

fn connector(id: &str, status: ConnectorStatus) -> ConnectorView {
    ConnectorView {
        definition: ConnectorDefinition {
            id: id.into(),
            revision: 1,
            draft: ConnectorDraft {
                service: ConnectorService::Telegram,
                label: "Telegram".into(),
                bot_id: "bot-kanto".into(),
                access: ConnectorAccess::default(),
            },
        },
        status,
        binding: BotConnectorBinding {
            bot_id: "bot-kanto".into(),
            revision: 1,
            connection_id: Some(id.into()),
        },
        credential_configured: true,
        platform_identity: None,
        last_activity_at: Some(NOW - 1800),
        explanation: "Gave up after 8 reconnects.".into(),
    }
}

fn secret(name: &str, state: SecretState, expires_at: Option<i64>, updated_at: i64) -> SecretView {
    SecretView {
        reference: SecretRef {
            id: format!("id-{name}"),
            revision: 1,
        },
        definition: SecretDefinition {
            name: name.into(),
            project_id: None,
            consumers: vec![],
            expires_at,
        },
        source: SecretSource::Stored,
        state,
        updated_at,
    }
}

fn outside() -> Outside {
    Outside {
        connectors: vec![
            connector("conn-down", ConnectorStatus::ReconnectRequired),
            connector("conn-fine", ConnectorStatus::Connected),
        ],
        secrets: vec![
            secret(
                "EXPIRED_TOKEN",
                SecretState::Expired,
                Some(NOW - 1000),
                NOW - 9000,
            ),
            secret("REVOKED_KEY", SecretState::Revoked, None, NOW - 5000),
            secret("GONE_KEY", SecretState::Unavailable, None, NOW - 3000),
            secret(
                "SOON_KEY",
                SecretState::Configured,
                Some(NOW + 3 * 86_400),
                NOW - 10_000,
            ),
            secret(
                "FINE_KEY",
                SecretState::Configured,
                Some(NOW + 30 * 86_400),
                NOW - 10_000,
            ),
        ],
    }
}

async fn fixture() -> scheduled::Fixture {
    let db = scheduled::fixture().await;
    run(&db, "run-ask", 2, "running", None).await;
    run(&db, "run-ask-bot", 3, "running", None).await;
    run(
        &db,
        "run-failed",
        4,
        "failed",
        Some("Three links return 404."),
    )
    .await;
    ask(&db, "q-ask", "run-ask", 2, NOW - 540, "Choice").await;
    crate::storage::db::test_support::execute(&db,
        "insert into bots(id,principal_id,name,icon,agent_id,created_at) values('ask-bot','owner','Bot','','agent',0)"
    ).await.unwrap();
    crate::storage::db::test_support::execute(&db,
        "update agent_runs set request_json=json_set(request_json,'$.bot_id','ask-bot') where id='run-ask-bot'"
    ).await.unwrap();
    let mut tx = db.write_transaction().await.unwrap();
    crate::storage::db::queries::runs::bot_asks::insert_in(
        &mut tx,
        &kanto_contracts::bots::BotAsk {
            id: "ask".into(),
            run_id: "run-ask-bot".into(),
            bot_id: "ask-bot".into(),
            chat_id: 3,
            call_id: Some("command".into()),
            scope: kanto_contracts::bots::BotScope::Commands,
            action: "run a command".into(),
            command: Some("git status".into()),
            created_at: NOW - 240,
            answer: None,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    seed_schedules(&db).await;
    providers(&db).await;
    db
}

fn ids(feed: &AttentionFeed) -> Vec<&str> {
    feed.rows.iter().map(|row| row.event_id.as_str()).collect()
}

#[tokio::test]
async fn one_of_each_kind_comes_out_in_band_order_oldest_first() {
    let db = fixture().await;
    let feed = feed(&db, &owner(), outside(), NOW).await.unwrap();
    let expected: Vec<String> = vec![
        "question:q-ask".into(),
        "bot-ask:ask".into(),
        // No start time (0) first, then oldest to newest.
        format!("schedule-blocked:{UNSUPPORTED}"),
        "run-failed:run-failed".into(),
        "connector:conn-down".into(),
        format!("schedule-blocked:{BLOCKED}"),
        "schedule-result:occurrence-result".into(),
        "account:acct-new".into(),
        "secret:SOON_KEY".into(),
        "secret:REVOKED_KEY".into(),
        "secret:GONE_KEY".into(),
        "secret:EXPIRED_TOKEN".into(),
        "quota:acct-low:weekly".into(),
        "quota:acct-out:primary".into(),
        "reset:benefit-1".into(),
    ];
    assert_eq!(
        ids(&feed),
        expected.iter().map(String::as_str).collect::<Vec<_>>()
    );
    assert_eq!(usize::try_from(feed.count).unwrap(), feed.rows.len());
    assert!(feed.rows.iter().all(|row| !row.seen));
}

#[tokio::test]
async fn each_row_names_what_it_is_about_and_never_a_value() {
    let db = fixture().await;
    let feed = feed(&db, &owner(), outside(), NOW).await.unwrap();
    let find = |id: &str| feed.rows.iter().find(|r| r.event_id == id).unwrap();
    assert!(matches!(
        &find("question:q-ask").kind,
        AttentionKind::Question { question } if question.id == "q-ask" && question.chat_id == 2
    ));
    assert!(matches!(
        &find("bot-ask:ask").kind,
        AttentionKind::BotAsk { run_id, .. } if run_id == "run-ask-bot"
    ));
    assert_eq!(find("bot-ask:ask").chat_id, Some(3));
    let failed = find("run-failed:run-failed");
    assert_eq!(failed.since, NOW - 3600);
    assert!(matches!(
        &failed.kind,
        AttentionKind::FailedRun { title, message, .. }
            if title == "Chat 4" && message == "Three links return 404."
    ));
    let connector = find("connector:conn-down");
    assert_eq!(connector.bot_id.as_deref(), Some("bot-kanto"));
    let unsupported = find(&format!("schedule-blocked:{UNSUPPORTED}"));
    assert!(matches!(
        &unsupported.kind,
        AttentionKind::ScheduleBlocked { title, reason, .. }
            if title == "Morning review" && reason == schedules::IANA_UNAVAILABLE
    ));
    assert!(matches!(
        &find(&format!("schedule-blocked:{BLOCKED}")).kind,
        AttentionKind::ScheduleBlocked { reason, .. } if reason.contains("No task was accepted")
    ));
    let result = find("schedule-result:occurrence-result");
    assert_eq!(result.chat_id, Some(70));
    assert!(matches!(
        &result.kind,
        AttentionKind::ScheduleResult { title, message_id: 55, .. } if title == "Nightly review"
    ));
    assert!(matches!(
        &find("secret:SOON_KEY").kind,
        AttentionKind::SecretExpiring {
            state: SecretState::Configured,
            ..
        }
    ));
    assert!(matches!(
        &find("account:acct-new").kind,
        AttentionKind::AccountSignIn { label, .. } if label == "Claude"
    ));
    assert!(matches!(
        &find("quota:acct-low:weekly").kind,
        AttentionKind::QuotaLow { window, used_percent, resets_at: Some(at), .. }
            if window == "WEEKLY" && *used_percent == 94.0 && *at == NOW + 86_400
    ));
    // The provider said ordinary use is off, so its fullest window reads as spent.
    assert!(matches!(
        &find("quota:acct-out:primary").kind,
        AttentionKind::QuotaLow { used_percent, .. } if *used_percent == 100.0
    ));
    assert!(matches!(
        &find("reset:benefit-1").kind,
        AttentionKind::ResetExpiring { expires_at, .. } if *expires_at == NOW + 86_400
    ));
    let wire = serde_json::to_string(&feed).unwrap();
    assert!(!wire.contains("FINE_KEY") && !wire.contains("conn-fine"));
}

#[tokio::test]
async fn dismissing_hides_informational_rows_for_the_principal_only() {
    let db = fixture().await;
    for event in [
        "run-failed:run-failed",
        "schedule-result:occurrence-result",
        "reset:benefit-1",
    ] {
        dismiss(&db, &owner(), event, NOW).await.unwrap();
        // Marking again keeps the first mark.
        dismiss(&db, &owner(), event, NOW + 5).await.unwrap();
    }
    let after = feed(&db, &owner(), outside(), NOW).await.unwrap();
    for gone in [
        "run-failed:run-failed",
        "schedule-result:occurrence-result",
        "reset:benefit-1",
    ] {
        assert!(
            !ids(&after).contains(&gone),
            "{gone} stays hidden once seen"
        );
    }
    assert_eq!(after.rows.len(), 12);
    let seen_at = seed::seen_at(&db, OWNER, "run-failed:run-failed").await;
    assert_eq!(seen_at, Some(NOW));
}

#[tokio::test]
async fn a_seen_question_or_secret_stays_until_the_fact_changes() {
    let db = fixture().await;
    for event in ["question:q-ask", "secret:SOON_KEY"] {
        dismiss(&db, &owner(), event, NOW).await.unwrap();
    }
    let after = feed(&db, &owner(), outside(), NOW).await.unwrap();
    assert_eq!(after.rows.len(), 15);
    for event in ["question:q-ask", "secret:SOON_KEY"] {
        assert!(
            after
                .rows
                .iter()
                .find(|r| r.event_id == event)
                .unwrap()
                .seen
        );
    }
}

#[tokio::test]
async fn only_attention_events_can_be_marked_seen() {
    let db = fixture().await;
    for bad in ["", "run-failed:", "unknown:7", "question:1\n2"] {
        let error = dismiss(&db, &owner(), bad, NOW).await.unwrap_err();
        assert!(error.downcast_ref::<NotAnEvent>().is_some(), "{bad:?}");
    }
    let rows = seed::seen_count(&db).await;
    assert_eq!(rows, 0);
}

#[tokio::test]
async fn another_principal_sees_none_of_this() {
    let db = fixture().await;
    let other = Principal::verified("other".into(), "admin".into());
    let theirs = feed(&db, &other, Outside::default(), NOW).await.unwrap();
    // The unclaimed account is open to any administrator; nothing else is theirs.
    assert_eq!(ids(&theirs), ["account:acct-new"]);
    dismiss(&db, &other, "run-failed:run-failed", NOW)
        .await
        .unwrap();
    let mine = feed(&db, &owner(), outside(), NOW).await.unwrap();
    assert!(ids(&mine).contains(&"run-failed:run-failed"));
}

#[tokio::test]
async fn old_failures_and_replaced_attempts_are_not_news() {
    let db = fixture().await;
    let me = owner();
    let feed_at = |at| feed(&db, &me, Outside::default(), at);
    assert!(ids(&feed_at(NOW).await.unwrap()).contains(&"run-failed:run-failed"));
    let eight_days = NOW + 8 * 86_400;
    assert!(!ids(&feed_at(eight_days).await.unwrap()).contains(&"run-failed:run-failed"));
    run(&db, "run-retry", 4, "running", None).await;
    seed::retry_of(&db, "run-retry", "run-failed").await;
    assert!(!ids(&feed_at(NOW).await.unwrap()).contains(&"run-failed:run-failed"));
}

#[tokio::test]
async fn a_legacy_pending_run_does_not_ask_for_attention() {
    let db = fixture().await;
    let record = schedule(&db, LEGACY, "Reading pass", scheduled::definition()).await;
    occurrence(
        &db,
        &record,
        "occurrence-confirm",
        OccurrenceState::Queued,
        None,
        NOW,
    )
    .await;
    crate::storage::db::test_support::execute(
        &db,
        "update prompt_schedule_occurrences set state='pending_confirmation' where id='occurrence-confirm'",
    )
    .await
    .unwrap();
    let attention = feed(&db, &owner(), outside(), NOW).await.unwrap();
    assert!(!attention
        .rows
        .iter()
        .any(|row| row.event_id.contains("occurrence-confirm")));
    assert!(
        seed::notification_kinds(&db, OWNER, "schedule-confirm:occurrence-confirm")
            .await
            .is_empty()
    );
}

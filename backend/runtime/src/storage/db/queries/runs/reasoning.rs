//! Atomic materialization of provider-public output into the transcript.
//!
//! Public reasoning arrives as durable `thinking_delta` events. A segment's
//! transcript row and its `thinking_completed` receipt commit in one
//! transaction, so a crash can never leave a saved row without its receipt or a
//! receipt without the text it covers. A promoted orphaned answer writes its
//! assistant row together with the promotion and completion receipts, so
//! `thinking_promoted_to_answer` is never durable before the row it describes.
//!
//! Segment identity is the durable event high-water, never message content. The
//! receipt a materialization appends covers exactly the deltas scanned for it
//! (the captured delta high-water is rechecked inside the write transaction,
//! under the same run-row lock event writers take), so a delta appended after
//! the scan is never acknowledged without its text. Repeated and competing
//! recoveries converge on exactly one row per receipt; a failed write leaves
//! the caller able to retry. Only durable deltas are materialized; received text
//! the event log refused never bypasses it through transcript-only writes.
//!
//! A run's `reasoning_protocol` column durably distinguishes atomic histories
//! from pre-atomic ones. Runs admitted under this protocol (version 1) can only
//! have a trailing segment when a crash happened before the single atomic
//! write, so recovery reconstructs the exact text. Runs that predate it
//! (version 0) may already hold a transcript row for the same received text
//! without any receipt; that association is unprovable, so recovery never
//! matches rows by content and never presents the reconstruction as an
//! ordinary provider fact: the exact captured text is written under
//! [`LEGACY_RECOVERY_LABEL`] and the durable event log stays the evidence of
//! record.

use crate::storage::db::Database;
use kanto_contracts::runs::AgentEvent;

/// User-visible marker for text recovered from a pre-atomic history where the
/// same reasoning may already exist without a completion receipt. The label
/// states the uncertainty; the received text follows unchanged.
pub const LEGACY_RECOVERY_LABEL: &str = "Recovered reasoning (may also appear earlier):\n\n";

/// Event rows read per page while reconstructing one unmaterialized segment.
const REASONING_PAGE: i64 = 64;

const RECEIPT_HIGH_WATER: &str = "select coalesce(max(sequence),0) from agent_run_events where run_id=$1 and json_extract(event_json,'$.type')='thinking_completed'";
const DELTA_HIGH_WATER: &str = "select coalesce(max(sequence),0) from agent_run_events where run_id=$1 and json_extract(event_json,'$.type')='thinking_delta'";

/// One unmaterialized segment: the durable protocol it belongs to, the receipt
/// high-water it started after, the exact delta boundary scanned, and the
/// received text.
struct ScannedSegment {
    protocol: i64,
    receipt_high_water: i64,
    delta_high_water: i64,
    delta_count: usize,
    text: String,
}

/// The last durable completion receipt and the reasoning deltas received after
/// it. Deliberately scoped to the segment boundary: a completed turn's deltas
/// are never re-read during recovery.
async fn scan_pending_segment(database: &Database, run_id: &str) -> anyhow::Result<ScannedSegment> {
    let pool = database.pool();
    let protocol: i64 = sqlx::query_scalar("select reasoning_protocol from agent_runs where id=$1")
        .bind(run_id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Agent run was not found while materializing reasoning."))?;
    // Only the two defined durable protocols may be acknowledged. An unknown
    // version (a newer writer, or a downgraded binary) fails closed before any
    // row or receipt: inferring compatibility from `>= 1` would acknowledge
    // deltas under semantics this build does not know.
    anyhow::ensure!(
        matches!(protocol, 0 | 1),
        "Unsupported durable reasoning protocol {protocol}; refusing to materialize or acknowledge reasoning under unknown semantics."
    );
    let receipt_high_water: i64 = sqlx::query_scalar(RECEIPT_HIGH_WATER)
        .bind(run_id)
        .fetch_one(pool)
        .await?;
    let mut cursor = receipt_high_water;
    let mut delta_high_water = 0i64;
    let mut delta_count = 0usize;
    let mut text = String::new();
    loop {
        let page: Vec<(i64, String)> = sqlx::query_as(
            "select sequence,event_json from agent_run_events where run_id=$1 and sequence>$2 and json_extract(event_json,'$.type')='thinking_delta' order by sequence limit $3",
        )
        .bind(run_id)
        .bind(cursor)
        .bind(REASONING_PAGE)
        .fetch_all(pool)
        .await?;
        if page.is_empty() {
            break;
        }
        for (sequence, raw) in &page {
            cursor = *sequence;
            delta_high_water = *sequence;
            delta_count += 1;
            match serde_json::from_str::<AgentEvent>(raw)? {
                AgentEvent::ThinkingDelta { text: delta } => text.push_str(&delta),
                other => anyhow::bail!("Reasoning stream contained an unexpected event: {other:?}"),
            }
        }
        if (page.len() as i64) < REASONING_PAGE {
            break;
        }
    }
    Ok(ScannedSegment {
        protocol,
        receipt_high_water,
        delta_high_water,
        delta_count,
        text,
    })
}

/// Serialize event writers on the run row before reading the next sequence.
async fn lock_run(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    run_id: &str,
) -> anyhow::Result<()> {
    sqlx::query("update agent_runs set attempt=attempt where id=$1")
        .bind(run_id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// The conversation the run actually belongs to. Transcript writes are tied to
/// the durable run row, never to a caller-supplied or snapshot chat id.
async fn run_chat_id(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    run_id: &str,
) -> anyhow::Result<i64> {
    sqlx::query_scalar("select chat_id from agent_runs where id=$1")
        .bind(run_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Agent run was not found while materializing reasoning."))
}

async fn append_event_locked(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    run_id: &str,
    event: &AgentEvent,
) -> anyhow::Result<i64> {
    super::events::append_agent_event_in_transaction(tx, run_id, &serde_json::to_string(event)?)
        .await
}

/// Append in the same transaction as the completion markers.
async fn insert_message(
    tx: &mut crate::storage::db::Transaction<'_>,
    run_id: &str,
    chat_id: i64,
    role: &str,
    content: &str,
    provider_payload_json: Option<&str>,
) -> anyhow::Result<i64> {
    let id = super::super::conversations::save_message_in(
        tx,
        &kanto_contracts::conversations::sessions::StoredMessage {
            steered: false,
            bot_id: None,
            id: 0,
            chat_id,
            role: role.into(),
            content: content.into(),
            tool_name: None,
            tool_title: None,
            tool_target: None,
            tool_success: None,
            provider_payload_json: provider_payload_json.map(str::to_owned),
            tool_presentation_json: None,
            attachments: Vec::new(),
        },
    )
    .await?;
    super::super::conversations::attribute_to_run(tx, id, run_id).await?;
    Ok(id)
}

/// Persist the reasoning a live attempt received and its segment receipt in one
/// transaction. `text` may be empty: the receipt still closes the segment so
/// recovery does not rescan it. Equal text from two distinct segments is two
/// separate facts and produces two rows. The receipt covers every delta logged
/// before it, so this is only for a caller whose `text` is the whole segment
/// and whose producer can no longer append; any other caller materializes from
/// the log with [`materialize_pending_reasoning`].
pub async fn persist_thinking_segment(
    database: &Database,
    run_id: &str,
    text: &str,
) -> anyhow::Result<()> {
    let mut owner = database.write_transaction().await?;
    lock_run(owner.transaction_mut(), run_id).await?;
    let chat_id = run_chat_id(owner.transaction_mut(), run_id).await?;
    if !text.is_empty() {
        insert_message(&mut owner, run_id, chat_id, "thinking", text, None).await?;
    }
    append_event_locked(
        owner.transaction_mut(),
        run_id,
        &AgentEvent::ThinkingCompleted,
    )
    .await?;
    owner.commit().await?;
    Ok(())
}

/// Persist an orphaned-thinking promotion as an assistant answer. The row and
/// completion markers commit together, so the promotion marker is proof that the
/// public text is stored, not merely that promotion was decided.
pub async fn persist_promoted_answer(
    database: &Database,
    run_id: &str,
    content: &str,
    provider_payload_json: &str,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        !content.is_empty(),
        "A promoted answer carries the received reasoning text."
    );
    let mut owner = database.write_transaction().await?;
    lock_run(owner.transaction_mut(), run_id).await?;
    let chat_id = run_chat_id(owner.transaction_mut(), run_id).await?;
    insert_message(
        &mut owner,
        run_id,
        chat_id,
        "assistant",
        content,
        Some(provider_payload_json),
    )
    .await?;
    append_event_locked(
        owner.transaction_mut(),
        run_id,
        &AgentEvent::ThinkingPromotedToAnswer,
    )
    .await?;
    append_event_locked(
        owner.transaction_mut(),
        run_id,
        &AgentEvent::ThinkingCompleted,
    )
    .await?;
    append_event_locked(
        owner.transaction_mut(),
        run_id,
        &AgentEvent::AssistantMessageCompleted,
    )
    .await?;
    owner.commit().await?;
    Ok(())
}

/// Save an answer and its existing completion boundary together, so failure
/// cleanup cannot duplicate a row whose completion event was refused.
pub async fn persist_answer_segment(
    database: &Database,
    run_id: &str,
    text: &str,
    provider_payload_json: Option<&str>,
) -> anyhow::Result<()> {
    let mut owner = database.write_transaction().await?;
    lock_run(owner.transaction_mut(), run_id).await?;
    let chat_id = run_chat_id(owner.transaction_mut(), run_id).await?;
    if !text.is_empty() || provider_payload_json.is_some() {
        insert_message(
            &mut owner,
            run_id,
            chat_id,
            "assistant",
            text,
            provider_payload_json,
        )
        .await?;
    }
    append_event_locked(
        owner.transaction_mut(),
        run_id,
        &AgentEvent::AssistantMessageCompleted,
    )
    .await?;
    owner.commit().await?;
    Ok(())
}

/// Preserve only durable answer deltas after the last completed answer.
/// The physical run owner calls this after the producer has stopped.
pub async fn materialize_pending_answer(database: &Database, run_id: &str) -> anyhow::Result<bool> {
    let mut owner = database.write_transaction().await?;
    lock_run(owner.transaction_mut(), run_id).await?;
    let deltas: Vec<String> = sqlx::query_scalar(
        "select event_json from agent_run_events where run_id=$1 and sequence>coalesce((select max(sequence) from agent_run_events where run_id=$1 and json_extract(event_json,'$.type')='assistant_message_completed'),0) and json_extract(event_json,'$.type')='assistant_delta' order by sequence",
    )
    .bind(run_id)
    .fetch_all(&mut **owner.transaction_mut())
    .await?;
    if deltas.is_empty() {
        owner.rollback().await?;
        return Ok(false);
    }
    let mut text = String::new();
    for raw in deltas {
        if let AgentEvent::AssistantDelta { text: delta } = serde_json::from_str(&raw)? {
            text.push_str(&delta);
        }
    }
    let chat_id = run_chat_id(owner.transaction_mut(), run_id).await?;
    if !text.is_empty() {
        insert_message(&mut owner, run_id, chat_id, "assistant", &text, None).await?;
    }
    append_event_locked(
        owner.transaction_mut(),
        run_id,
        &AgentEvent::AssistantMessageCompleted,
    )
    .await?;
    owner.commit().await?;
    Ok(true)
}

/// Commit one scanned segment, or roll back when the durable boundary moved.
///
/// The recheck compares both the receipt high-water and the captured delta
/// high-water under the run-row write lock, so a delta appended after the scan
/// either joins this text (by rescan) or is refused, never acknowledged by a
/// receipt that does not cover it. Returns `false` after rolling back.
async fn commit_scanned_segment(
    database: &Database,
    run_id: &str,
    segment: &ScannedSegment,
) -> anyhow::Result<bool> {
    let mut owner = database.write_transaction().await?;
    lock_run(owner.transaction_mut(), run_id).await?;
    let receipt_now: i64 = sqlx::query_scalar(RECEIPT_HIGH_WATER)
        .bind(run_id)
        .fetch_one(&mut **owner.transaction_mut())
        .await?;
    let delta_now: i64 = sqlx::query_scalar(DELTA_HIGH_WATER)
        .bind(run_id)
        .fetch_one(&mut **owner.transaction_mut())
        .await?;
    if receipt_now != segment.receipt_high_water || delta_now != segment.delta_high_water {
        // A competing materializer closed this segment or new deltas arrived
        // after the scan; neither may be acknowledged by this receipt.
        owner.rollback().await?;
        return Ok(false);
    }
    let chat_id = run_chat_id(owner.transaction_mut(), run_id).await?;
    if !segment.text.is_empty() {
        let text = if segment.protocol == 1 {
            segment.text.clone()
        } else {
            format!("{LEGACY_RECOVERY_LABEL}{}", segment.text)
        };
        insert_message(&mut owner, run_id, chat_id, "thinking", &text, None).await?;
    }
    append_event_locked(
        owner.transaction_mut(),
        run_id,
        &AgentEvent::ThinkingCompleted,
    )
    .await?;
    owner.commit().await?;
    Ok(true)
}

/// Materialize the segment received after the last completion receipt, if any.
///
/// Safe for repeated and competing recoveries: the write transaction rechecks
/// the receipt and delta high-water and rolls back when another writer or a new
/// delta moved the boundary, then re-reads. Returns `false` when nothing was
/// pending. A failure leaves the durable deltas intact and must never be
/// reported as successful completion.
pub async fn materialize_pending_reasoning(
    database: &Database,
    run_id: &str,
) -> anyhow::Result<bool> {
    loop {
        let segment = scan_pending_segment(database, run_id).await?;
        if segment.delta_count == 0 {
            return Ok(false);
        }
        if segment.receipt_high_water == 0 && segment.protocol == 0 {
            // Explicit legacy diagnostic: the deltas are real and are labeled
            // as recovered, but a pre-atomic row without a receipt may already
            // exist and cannot be associated retroactively.
            tracing::warn!(
                run_id,
                delta_high_water = segment.delta_high_water,
                delta_count = segment.delta_count,
                "Materializing labeled legacy reasoning; a pre-atomic transcript row may already exist and is not retroactively associated"
            );
        }
        if commit_scanned_segment(database, run_id, &segment).await? {
            return Ok(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::db::test_support::{execute, seed_chat, Fixture};

    async fn seed_run(fixture: &Fixture, run_id: &str, chat_id: i64) {
        crate::storage::db::queries::runs::submissions::fixture::insert_agent_run(
            &fixture.database,
            run_id,
            chat_id,
            "{}",
        )
        .await
        .unwrap();
    }

    async fn append_delta(fixture: &Fixture, run_id: &str, text: &str) {
        crate::runs::events::append_event(
            &fixture.database,
            run_id,
            &AgentEvent::ThinkingDelta { text: text.into() },
        )
        .await
        .unwrap();
    }

    async fn rows(fixture: &Fixture, chat_id: i64) -> Vec<(String, String)> {
        sqlx::query_as("select role,content from messages where chat_id=$1 order by id")
            .bind(chat_id)
            .fetch_all(fixture.database.pool())
            .await
            .unwrap()
    }

    async fn thinking_rows(fixture: &Fixture, chat_id: i64) -> Vec<String> {
        rows(fixture, chat_id)
            .await
            .into_iter()
            .filter(|(role, _)| role == "thinking")
            .map(|(_, content)| content)
            .collect()
    }

    async fn receipts(fixture: &Fixture, run_id: &str) -> i64 {
        sqlx::query_scalar(
            "select count(*) from agent_run_events where run_id=$1 and json_extract(event_json,'$.type')='thinking_completed'",
        )
        .bind(run_id)
        .fetch_one(fixture.database.pool())
        .await
        .unwrap()
    }

    async fn reject_receipts(fixture: &Fixture) {
        execute(
            &fixture.database,
            "create trigger fixture_reject_thinking_receipt before insert on agent_run_events when new.event_json like '%thinking_completed%' begin select raise(abort,'fixture receipt fault'); end",
        )
        .await
        .unwrap();
    }

    async fn allow_receipts(fixture: &Fixture) {
        execute(
            &fixture.database,
            "drop trigger fixture_reject_thinking_receipt",
        )
        .await
        .unwrap();
    }

    fn fault(error: &anyhow::Error) -> bool {
        format!("{error:#}").contains("fixture receipt fault")
    }

    /// Simulate a run admitted before the atomic protocol existed. Every
    /// installed pre-upgrade run keeps the migration default of 0.
    async fn mark_legacy(fixture: &Fixture, run_id: &str) {
        sqlx::query("update agent_runs set reasoning_protocol=0 where id=$1")
            .bind(run_id)
            .execute(fixture.database.pool())
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn receipt_insert_fault_rolls_back_the_message_and_retry_writes_once() {
        let fixture = Fixture::sqlite().await;
        seed_run(&fixture, "run", 1).await;
        reject_receipts(&fixture).await;

        let error = persist_thinking_segment(&fixture.database, "run", "FAULT-TEXT")
            .await
            .expect_err("the rejected receipt insert must fail the write");
        assert!(fault(&error), "unexpected failure: {error:#}");
        assert!(
            thinking_rows(&fixture, 1).await.is_empty(),
            "the message insert must roll back with the failed receipt"
        );
        assert_eq!(receipts(&fixture, "run").await, 0);

        allow_receipts(&fixture).await;
        persist_thinking_segment(&fixture.database, "run", "FAULT-TEXT")
            .await
            .unwrap();
        assert_eq!(thinking_rows(&fixture, 1).await, vec!["FAULT-TEXT"]);
        assert_eq!(receipts(&fixture, "run").await, 1);
        assert!(
            !materialize_pending_reasoning(&fixture.database, "run")
                .await
                .unwrap(),
            "the retried segment leaves no pending deltas"
        );
    }

    #[tokio::test]
    async fn materialize_receipt_fault_rolls_back_and_retry_is_exactly_once() {
        let fixture = Fixture::sqlite().await;
        seed_run(&fixture, "run", 1).await;
        append_delta(&fixture, "run", "ALPHA").await;
        append_delta(&fixture, "run", "界").await;
        append_delta(&fixture, "run", "GAMMA").await;
        reject_receipts(&fixture).await;

        let error = materialize_pending_reasoning(&fixture.database, "run")
            .await
            .expect_err("the rejected receipt insert must fail materialization");
        assert!(fault(&error), "unexpected failure: {error:#}");
        assert!(
            thinking_rows(&fixture, 1).await.is_empty(),
            "a failed receipt must not leave the materialized row behind"
        );
        assert_eq!(receipts(&fixture, "run").await, 0);

        allow_receipts(&fixture).await;
        assert!(materialize_pending_reasoning(&fixture.database, "run")
            .await
            .unwrap());
        assert_eq!(thinking_rows(&fixture, 1).await, vec!["ALPHA界GAMMA"]);
        assert_eq!(receipts(&fixture, "run").await, 1);
        assert!(
            !materialize_pending_reasoning(&fixture.database, "run")
                .await
                .unwrap(),
            "a retried materialization must not duplicate the segment"
        );
    }

    #[tokio::test]
    async fn two_distinct_equal_text_segments_are_two_facts() {
        let fixture = Fixture::sqlite().await;
        seed_run(&fixture, "live", 1).await;
        persist_thinking_segment(&fixture.database, "live", "SAME-TEXT")
            .await
            .unwrap();
        persist_thinking_segment(&fixture.database, "live", "SAME-TEXT")
            .await
            .unwrap();
        assert_eq!(
            thinking_rows(&fixture, 1).await,
            vec!["SAME-TEXT", "SAME-TEXT"],
            "identical text from two live segments is two facts"
        );
        assert_eq!(receipts(&fixture, "live").await, 2);

        seed_chat(&fixture.database, 2).await;
        seed_run(&fixture, "recovered", 2).await;
        append_delta(&fixture, "recovered", "SAME-TEXT").await;
        assert!(
            materialize_pending_reasoning(&fixture.database, "recovered")
                .await
                .unwrap()
        );
        append_delta(&fixture, "recovered", "SAME-TEXT").await;
        assert!(
            materialize_pending_reasoning(&fixture.database, "recovered")
                .await
                .unwrap()
        );
        assert_eq!(
            thinking_rows(&fixture, 2).await,
            vec!["SAME-TEXT", "SAME-TEXT"],
            "identical text from two recovered segments is two facts"
        );
        assert_eq!(receipts(&fixture, "recovered").await, 2);
    }

    #[tokio::test]
    async fn a_delta_appended_after_scan_is_not_acknowledged_without_its_text() {
        let fixture = Fixture::sqlite().await;
        seed_run(&fixture, "run", 1).await;
        append_delta(&fixture, "run", "ONE").await;
        let scanned = scan_pending_segment(&fixture.database, "run")
            .await
            .unwrap();
        assert_eq!(scanned.delta_count, 1);

        // Simulates any allowed writer appending between scan and commit.
        append_delta(&fixture, "run", "TWO").await;
        assert!(
            !commit_scanned_segment(&fixture.database, "run", &scanned)
                .await
                .unwrap(),
            "a moved delta boundary must refuse the stale receipt"
        );
        assert!(
            thinking_rows(&fixture, 1).await.is_empty(),
            "nothing may be acknowledged for a boundary that moved"
        );
        assert_eq!(receipts(&fixture, "run").await, 0);

        assert!(
            materialize_pending_reasoning(&fixture.database, "run")
                .await
                .unwrap(),
            "the retry rescans and covers both deltas"
        );
        assert_eq!(thinking_rows(&fixture, 1).await, vec!["ONETWO"]);
        assert_eq!(receipts(&fixture, "run").await, 1);
    }

    #[tokio::test]
    async fn legacy_row_with_an_intervening_row_is_not_retroactively_associated() {
        let fixture = Fixture::sqlite().await;
        seed_run(&fixture, "legacy", 1).await;
        mark_legacy(&fixture, "legacy").await;
        // Pre-atomic split write: visible row saved, receipt lost in the crash.
        sqlx::query("insert into messages(chat_id,role,content) values(1,'thinking','LEGACY-ROW')")
            .execute(fixture.database.pool())
            .await
            .unwrap();
        // An intervening public row means the newest-row content check could
        // never have recognized it anyway.
        sqlx::query("insert into messages(chat_id,role,content) values(1,'user','INTERVENING')")
            .execute(fixture.database.pool())
            .await
            .unwrap();
        append_delta(&fixture, "legacy", "LEGACY-ROW").await;

        assert!(materialize_pending_reasoning(&fixture.database, "legacy")
            .await
            .unwrap());
        assert_eq!(
            rows(&fixture, 1).await,
            vec![
                ("thinking".into(), "LEGACY-ROW".into()),
                ("user".into(), "INTERVENING".into()),
                (
                    "thinking".into(),
                    format!("{LEGACY_RECOVERY_LABEL}LEGACY-ROW")
                ),
            ],
            "the pre-atomic row is untouched; the received segment is durable and labeled uncertain"
        );
        assert_eq!(receipts(&fixture, "legacy").await, 1);
    }

    #[tokio::test]
    async fn atomic_runs_recover_exact_text_without_the_legacy_label() {
        let fixture = Fixture::sqlite().await;
        seed_run(&fixture, "run", 1).await;
        append_delta(&fixture, "run", "EXACT-TEXT").await;

        assert!(materialize_pending_reasoning(&fixture.database, "run")
            .await
            .unwrap());
        assert_eq!(thinking_rows(&fixture, 1).await, vec!["EXACT-TEXT"]);
    }

    #[tokio::test]
    async fn whitespace_only_reasoning_is_preserved_exactly() {
        let fixture = Fixture::sqlite().await;
        seed_run(&fixture, "live", 1).await;
        persist_thinking_segment(&fixture.database, "live", " \n\t")
            .await
            .unwrap();
        assert_eq!(
            thinking_rows(&fixture, 1).await,
            vec![" \n\t"],
            "whitespace-only reasoning stays reasoning, never trimmed away"
        );

        seed_chat(&fixture.database, 2).await;
        seed_run(&fixture, "recovered", 2).await;
        append_delta(&fixture, "recovered", "  ").await;
        assert!(
            materialize_pending_reasoning(&fixture.database, "recovered")
                .await
                .unwrap()
        );
        assert_eq!(thinking_rows(&fixture, 2).await, vec!["  "]);
    }

    #[tokio::test]
    async fn materialization_targets_the_run_conversation_not_the_snapshot_chat() {
        let fixture = Fixture::sqlite().await;
        seed_chat(&fixture.database, 7).await;
        seed_run(&fixture, "run", 1).await;
        append_delta(&fixture, "run", "RUN-CHAT-TEXT").await;

        assert!(materialize_pending_reasoning(&fixture.database, "run")
            .await
            .unwrap());
        assert_eq!(thinking_rows(&fixture, 1).await, vec!["RUN-CHAT-TEXT"]);
        assert!(
            thinking_rows(&fixture, 7).await.is_empty(),
            "the transcript write must follow the run row, not a supplied chat"
        );
    }

    #[tokio::test]
    async fn answer_completion_fault_rolls_back_and_cleanup_preserves_only_logged_text_once() {
        let fixture = Fixture::sqlite().await;
        seed_run(&fixture, "run", 1).await;
        let text = "saved answer \n雪\0\t😀";
        crate::runs::events::append_event(
            &fixture.database,
            "run",
            &AgentEvent::AssistantDelta { text: text.into() },
        )
        .await
        .unwrap();
        execute(
            &fixture.database,
            "create trigger fixture_reject_answer_completed before insert on agent_run_events when new.event_json like '%assistant_message_completed%' begin select raise(abort,'fixture answer completion fault'); end",
        )
        .await
        .unwrap();
        persist_answer_segment(&fixture.database, "run", text, Some("{}"))
            .await
            .expect_err("the transcript row must roll back with its completion marker");
        assert!(rows(&fixture, 1).await.is_empty());
        materialize_pending_answer(&fixture.database, "run")
            .await
            .expect_err("cleanup must also roll back if the marker is refused");
        assert!(rows(&fixture, 1).await.is_empty());
        execute(
            &fixture.database,
            "drop trigger fixture_reject_answer_completed",
        )
        .await
        .unwrap();
        assert!(materialize_pending_answer(&fixture.database, "run")
            .await
            .unwrap());
        assert!(!materialize_pending_answer(&fixture.database, "run")
            .await
            .unwrap());
        assert_eq!(
            rows(&fixture, 1).await,
            vec![("assistant".into(), text.into())]
        );
    }

    #[tokio::test]
    async fn promotion_receipt_fault_rolls_back_the_answer_and_retry_writes_once() {
        let fixture = Fixture::sqlite().await;
        seed_run(&fixture, "run", 1).await;
        execute(
            &fixture.database,
            "create trigger fixture_reject_promotion before insert on agent_run_events when new.event_json like '%thinking_promoted_to_answer%' begin select raise(abort,'fixture promotion fault'); end",
        )
        .await
        .unwrap();

        let error = persist_promoted_answer(&fixture.database, "run", "PROMOTED-TEXT", "{}")
            .await
            .expect_err("the rejected promotion receipt must fail the write");
        assert!(
            format!("{error:#}").contains("fixture promotion fault"),
            "unexpected failure: {error:#}"
        );
        assert!(
            rows(&fixture, 1).await.is_empty(),
            "the assistant row must roll back with the failed promotion receipt"
        );
        assert_eq!(receipts(&fixture, "run").await, 0);

        execute(&fixture.database, "drop trigger fixture_reject_promotion")
            .await
            .unwrap();
        persist_promoted_answer(&fixture.database, "run", "PROMOTED-TEXT", "{}")
            .await
            .unwrap();
        assert_eq!(
            rows(&fixture, 1).await,
            vec![("assistant".into(), "PROMOTED-TEXT".into())]
        );
        assert_eq!(receipts(&fixture, "run").await, 1);
    }

    #[tokio::test]
    async fn unsupported_reasoning_protocols_fail_closed_with_and_without_deltas() {
        for protocol in [2_i64, 3] {
            let fixture = Fixture::sqlite().await;
            let run_id = format!("future-{protocol}");
            seed_run(&fixture, &run_id, 1).await;
            sqlx::query("update agent_runs set reasoning_protocol=$1 where id=$2")
                .bind(protocol)
                .bind(&run_id)
                .execute(fixture.database.pool())
                .await
                .unwrap();

            // Without pending deltas the protocol must still be rejected:
            // the no-op early return cannot be allowed to skip validation.
            let error = materialize_pending_reasoning(&fixture.database, &run_id)
                .await
                .expect_err("an unknown protocol must fail closed with no deltas");
            assert!(
                format!("{error:#}").contains("Unsupported durable reasoning protocol"),
                "unexpected failure: {error:#}"
            );
            assert!(thinking_rows(&fixture, 1).await.is_empty());
            assert_eq!(receipts(&fixture, &run_id).await, 0);

            append_delta(&fixture, &run_id, "FUTURE-TEXT").await;
            let error = materialize_pending_reasoning(&fixture.database, &run_id)
                .await
                .expect_err("an unknown protocol must fail closed with pending deltas");
            assert!(
                format!("{error:#}").contains("Unsupported durable reasoning protocol"),
                "unexpected failure: {error:#}"
            );
            assert!(
                thinking_rows(&fixture, 1).await.is_empty(),
                "an unknown protocol must never produce a transcript row"
            );
            assert_eq!(receipts(&fixture, &run_id).await, 0);
            let events: i64 =
                sqlx::query_scalar("select count(*) from agent_run_events where run_id=$1")
                    .bind(&run_id)
                    .fetch_one(fixture.database.pool())
                    .await
                    .unwrap();
            assert_eq!(
                events, 1,
                "the received delta is the only durable fact; no receipt or settlement was appended"
            );
        }
    }
}

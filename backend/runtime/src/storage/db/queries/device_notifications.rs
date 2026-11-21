//! One durable cursor; only settlement's existing writer creates publication facts.
use crate::storage::db::Transaction;
use kanto_contracts::{
    device_notifications::NotificationPage,
    device_preferences::{CommittedNotification, NotificationKind},
    events::{AppEvent, ChangeDomain},
};

pub(crate) async fn authorize(tx: &mut Transaction<'_>, principal: &str) -> anyhow::Result<()> {
    let enabled: Option<(bool,)> = sqlx::query_as("select enabled from users where id=$1")
        .bind(principal)
        .fetch_optional(&mut **tx.transaction_mut())
        .await?;
    anyhow::ensure!(
        enabled == Some((true,)),
        "Notification principal is unavailable."
    );
    Ok(())
}
pub(crate) async fn enqueue(
    tx: &mut Transaction<'_>,
    principal: &str,
    event: &str,
    kind: NotificationKind,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        !event.is_empty() && event.len() <= 128 && !event.chars().any(char::is_control),
        "Invalid notification identity."
    );
    // Revoked/retired recipients do not acquire a delivery grant from terminal
    // publication. Skip them without preventing accepted work from settling.
    let inserted = sqlx::query("insert into device_committed_notifications(principal_id,event_id,kind_json) select $1,$2,$3 where exists(select 1 from users where id=$1 and enabled=1) on conflict(principal_id,event_id) do nothing")
        .bind(principal).bind(event).bind(serde_json::to_string(&kind)?)
        .execute(&mut **tx.transaction_mut()).await?.rows_affected();
    if inserted != 0 {
        tx.publish(
            principal,
            AppEvent::DataChanged {
                domain: ChangeDomain::Notifications,
            },
        );
    }
    Ok(())
}
/// Parent's runs/lifecycle SQL owner calls INSIDE finish_agent_run_in_transaction
/// only after its conditional write won, before committing terminal/result/report.
/// Re-read the actual winning terminal and backend-captured principal; no sender
/// Principal is constructed and no private snapshot is exposed.
pub(crate) async fn publish_run_settlement(
    tx: &mut Transaction<'_>,
    run: &str,
) -> anyhow::Result<()> {
    let row:Option<(Option<String>,String)>=sqlx::query_as("select case when json_valid(r.request_json) then case when json_type(r.request_json,'$.execution_principal')='text' then json_extract(r.request_json,'$.execution_principal') end end,r.lifecycle_status from agent_runs r where r.id=$1")
        .bind(run).fetch_optional(&mut **tx.transaction_mut()).await?;
    let Some((Some(principal), state)) = row else {
        return Ok(());
    };
    match state.as_str() {
        "completed" => {
            enqueue(
                tx,
                &principal,
                &format!("run-completed:{run}"),
                NotificationKind::Completion,
            )
            .await?
        }
        "failed" => {
            enqueue(
                tx,
                &principal,
                &format!("run-failed:{run}"),
                NotificationKind::Failure,
            )
            .await?
        }
        "cancelled" | "interrupted" => (),
        _ => return Ok(()),
    }
    // Operation ID alone is not scheduled lineage. Only the exact SAME accepted
    // owner/occurrence/run/capture and task intent may publish schedule results.
    let occurrences:Vec<(String,String)>=sqlx::query_as("select o.id,o.principal_id from prompt_schedule_occurrences o join schedule_effect_authority_captures c on c.occurrence_id=o.id and c.run_id=o.run_id and c.principal_id=o.principal_id join task_executions t on t.task_id=o.task_id and t.chat_id=o.chat_id and t.run_id=o.run_id and t.principal_id=o.principal_id and t.operation_id=o.operation_id and t.intent_hash=o.intent_hash where o.run_id=$1 and o.principal_id=$2 and o.state='submitted' order by o.sequence limit 33")
        .bind(run).bind(&principal).fetch_all(&mut **tx.transaction_mut()).await?;
    anyhow::ensure!(
        occurrences.len() <= 32,
        "Schedule notification bound exceeded."
    );
    for (id, owner) in occurrences {
        enqueue(
            tx,
            &owner,
            &format!("schedule-result:{id}"),
            NotificationKind::Schedule,
        )
        .await?;
    }
    Ok(())
}
/// Schedule binding can commit AFTER a fast run terminal. Both publication
/// callsites join the same durable identities and deduplicate the factual result.
pub(crate) async fn publish_schedule_result_in(
    tx: &mut Transaction<'_>,
    occurrence: &str,
) -> anyhow::Result<()> {
    let row:Option<(String,String)>=sqlx::query_as("select o.principal_id,r.lifecycle_status from prompt_schedule_occurrences o join agent_runs r on r.id=o.run_id join schedule_effect_authority_captures c on c.occurrence_id=o.id and c.run_id=r.id and c.principal_id=o.principal_id join task_executions t on t.task_id=o.task_id and t.chat_id=o.chat_id and t.run_id=r.id and t.principal_id=o.principal_id and t.operation_id=o.operation_id and t.intent_hash=o.intent_hash where o.id=$1 and o.state='submitted'")
        .bind(occurrence).fetch_optional(&mut **tx.transaction_mut()).await?;
    if let Some((principal, state)) = row {
        if ["completed", "failed", "cancelled", "interrupted"].contains(&state.as_str()) {
            enqueue(
                tx,
                &principal,
                &format!("schedule-result:{occurrence}"),
                NotificationKind::Schedule,
            )
            .await?;
        }
    }
    Ok(())
}
pub(crate) async fn page(
    tx: &mut Transaction<'_>,
    principal: &str,
    runtime: &str,
    after: Option<u64>,
    limit: u16,
) -> anyhow::Result<NotificationPage> {
    anyhow::ensure!(
        (1..=32).contains(&limit)
            && !runtime.is_empty()
            && runtime.len() <= 128
            && !runtime.chars().any(char::is_control),
        "Invalid notification page."
    );
    // Defense in depth for internal readers: a query is not a grant. Ingress
    // still must supply its VERIFIED current caller/session/runtime scope.
    authorize(tx, principal).await?;
    let (baseline,): (i64,) = sqlx::query_as(
        "select coalesce(max(cursor),0) from device_committed_notifications where principal_id=$1",
    )
    .bind(principal)
    .fetch_one(&mut **tx.transaction_mut())
    .await?;
    let baseline = u64::try_from(baseline)?;
    let mut page = NotificationPage {
        runtime_id: runtime.into(),
        baseline,
        next: baseline,
        more: false,
        events: vec![],
    };
    if let Some(after) = after {
        anyhow::ensure!(
            after <= i64::MAX as u64 && after <= baseline,
            "Notification cursor gap requires explicit resubscription."
        );
        let rows: Vec<(i64,String,String)> = sqlx::query_as("select cursor,event_id,kind_json from device_committed_notifications where principal_id=$1 and cursor>$2 order by cursor limit $3")
            .bind(principal).bind(after as i64).bind(i64::from(limit)+1).fetch_all(&mut **tx.transaction_mut()).await?;
        page.more = rows.len() > usize::from(limit);
        page.next = after;
        for (cursor, event_id, json) in rows.into_iter().take(usize::from(limit)) {
            anyhow::ensure!(
                json.len() <= 64
                    && !event_id.is_empty()
                    && event_id.len() <= 128
                    && !event_id.chars().any(char::is_control),
                "Invalid notification projection."
            );
            let cursor = u64::try_from(cursor)?;
            page.events.push(CommittedNotification {
                event_id,
                cursor,
                kind: serde_json::from_str(&json)?,
            });
            page.next = cursor;
        }
    }
    Ok(page)
}
#[cfg(test)]
mod tests;

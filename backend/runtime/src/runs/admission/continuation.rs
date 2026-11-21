//! Idle-root continuation. When background workers report to a conversation
//! whose root attempt already completed, admit ONE linked attempt from that
//! root's frozen request: pins, instructions, project, bot, access scope and
//! the authorized attachment manifest come from the stored snapshot, never from
//! today's defaults. The shared budget ledger and the original accepted
//! authority follow the attempt; tool policy and hooks are captured afresh like
//! any new attempt. A stopped, failed, revoked or exhausted root is not
//! resurrected: its reports stay queued, inspectable and marked with the
//! reason, for the conversation's next root.
use super::freeze_prepared_in;
use crate::identity::{IdentityService, Principal};
use crate::runs::{context::AdmittedRunRequest, coordinator::RunContext, service};
use crate::storage::db::queries::{
    runs::{
        chat_admission, original_authority as authority_queries, root_reports as report_queries,
    },
    tasks as budget_queries,
};
use crate::storage::db::Database;
use kanto_contracts::runs::AgentRunMode;

/// Admit the continuation of `chat`'s latest root attempt, or None when it
/// cannot or should not continue right now. The caller starts the new attempt
/// after this commit, exactly like a freshly admitted chat run.
pub(crate) async fn admit(context: &RunContext<'_>, chat: i64) -> anyhow::Result<Option<String>> {
    let Some(_admission) = context.handles.lifecycle.try_admit() else {
        return Ok(None);
    };
    let database = context.database;
    let Some((previous, stored)) = report_queries::continuable_root(database, chat).await? else {
        return Ok(None);
    };
    let mut request = AdmittedRunRequest::decode_stored_snapshot(&stored)?;
    let principal = request.execution_principal.clone().unwrap_or_default();
    // Frozen pins stay frozen, but current authority must still allow new effects.
    if request.workflow.is_some()
        || request.mode != AgentRunMode::Build
        || request.connector_delegation.is_some()
    {
        return refuse(
            database,
            chat,
            &previous,
            "This root cannot be continued automatically.",
        )
        .await;
    }
    if let Some(reason) = service::incomplete_snapshot_reason(&request) {
        return refuse(database, chat, &previous, reason).await;
    }
    if let Some(reason) = service::current_authority_denial(database, &previous, &request).await? {
        return refuse(database, chat, &previous, reason).await;
    }
    let Some(role) = IdentityService::new(database.clone())
        .user_role(&principal)
        .await?
        .filter(|role| role.as_str() == "admin")
    else {
        return refuse(
            database,
            chat,
            &previous,
            "The root's owner is no longer an enabled administrator.",
        )
        .await;
    };
    let next = service::new_run_id();
    let now = i64::try_from(crate::storage::unix_timestamp()?)?;
    let mut tx = database.write_transaction().await?;
    // The writer reservation serializes dispatchers: the loser finds the
    // conversation busy or the root already continued and changes nothing.
    let unchanged = report_queries::continuable_root_in(&mut tx, chat)
        .await?
        .is_some_and(|(id, _)| id == previous)
        && chat_admission::lock_chat(&mut tx, chat).await?
        && !chat_admission::active_root_run_exists(&mut tx, chat).await?;
    if !unchanged {
        tx.rollback().await?;
        return Ok(None);
    }
    // Preflight may have waited for this writer while the owner changed the
    // bot/project grant. Never capture today's epochs for yesterday's intent.
    if !authority_queries::current_in(&mut tx, &previous, &request).await? {
        tx.rollback().await?;
        return refuse(
            database,
            chat,
            &previous,
            "The root's original accepted authority was revoked.",
        )
        .await;
    }
    // The new attempt answers the reports, not the original files; the earlier
    // turns' manifest stays authorized for their history.
    request.attachment_ids.clear();
    let goal = chat_admission::load_goal(&mut tx, chat).await?;
    let prompt = request.prompt.clone();
    request.bind_chat(chat, prompt, goal);
    let provisional = request.encode_snapshot()?;
    report_queries::insert_continuation_in(&mut tx, &next, chat, &provisional, &previous).await?;
    if !budget_queries::continue_budget(&mut tx, &principal, &previous, &next, now).await? {
        tx.rollback().await?;
        return refuse(
            database,
            chat,
            &previous,
            "The root has no remaining accepted work limits.",
        )
        .await;
    }
    if let Err(error) = freeze_prepared_in(
        &mut tx,
        context,
        &Principal::verified(principal.clone(), role),
        &next,
        &mut request,
    )
    .await
    {
        tx.rollback().await?;
        if super::is_refusal(&error) {
            return refuse(database, chat, &previous, &error.to_string()).await;
        }
        return Err(error);
    }
    anyhow::ensure!(
        chat_admission::freeze_queued_request(
            &mut tx,
            &next,
            &principal,
            &provisional,
            &request.encode_snapshot()?,
        )
        .await?,
        "Continuation snapshot changed before acceptance."
    );
    authority_queries::continue_root_in(&mut tx, &previous, &next, &request).await?;
    if !authority_queries::current_in(&mut tx, &next, &request).await? {
        tx.rollback().await?;
        return refuse(
            database,
            chat,
            &previous,
            "The root's original accepted authority cannot be inherited.",
        )
        .await;
    }
    tx.commit().await?;
    Ok(Some(next))
}

/// A permanent refusal for this root is recorded on its waiting reports so the
/// dispatcher stops re-evaluating them; the next root of the conversation
/// still receives them.
async fn refuse(
    database: &Database,
    chat: i64,
    previous: &str,
    reason: &str,
) -> anyhow::Result<Option<String>> {
    report_queries::block(database, chat, previous, reason).await?;
    Ok(None)
}

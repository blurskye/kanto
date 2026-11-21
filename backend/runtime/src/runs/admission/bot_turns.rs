//! The later bots of a group message. When one message @mentions several bots, the
//! first answers at once and the rest wait in `chat_bot_turns`. Each waiting bot is
//! admitted here once the run before it has finished, as its own run: its own agent,
//! model, engine, project grants and secrets, answering the same user message under
//! the authority that message was accepted with.
use super::{prepare_follow_up, save_chat_run};
use crate::identity::{IdentityService, Principal};
use crate::runs::{context::AdmittedRunRequest, coordinator::RunContext};
use crate::storage::db::queries::bots as queries;
use kanto_contracts::runs::AgentChatIntent;

/// Turns admitted per pass; one per chat, so a busy install is not starved.
const PASS: i64 = 8;

/// Admit every bot turn that is ready and start it. Failures are logged; a turn that
/// is refused (the bot lost its grant, the owner is gone) is dropped, any other fault
/// leaves it queued for the next pass.
pub(crate) async fn reconcile(context: &RunContext<'_>) {
    if context.handles.lifecycle.is_stopping() {
        return;
    }
    if let Err(error) = queries::drop_dead_turns(context.database).await {
        tracing::warn!(%error, "Dropping stopped bot turns failed");
    }
    let turns = match queries::ready_turns(context.database, PASS).await {
        Ok(turns) => turns,
        Err(error) => {
            tracing::warn!(%error, "Bot turn discovery failed");
            return;
        }
    };
    for (turn, chat, bot, previous) in turns {
        match admit(context, chat, &bot, &previous).await {
            Ok(run) => {
                if let Err(error) =
                    crate::runs::coordinator::ensure_run_started(context, &run).await
                {
                    tracing::warn!(chat, %run, %error, "A bot's turn could not be started");
                }
            }
            Err(error) if super::is_refusal(&error) => {
                tracing::warn!(chat, %bot, %error, "A bot's turn was not admitted");
                if let Err(error) = queries::discard_turn(context.database, turn).await {
                    tracing::warn!(%error, "Dropping a refused bot turn failed");
                }
            }
            Err(error) => tracing::warn!(chat, %bot, %error, "A bot's turn could not be admitted"),
        }
    }
}

/// Admit `bot`'s turn as a new run behind `previous`, which answered the same message.
async fn admit(
    context: &RunContext<'_>,
    chat: i64,
    bot: &str,
    previous: &str,
) -> anyhow::Result<String> {
    let (_, stored, ..) =
        crate::storage::db::queries::runs::agent_run_execution(context.database, previous)
            .await?
            .ok_or_else(|| anyhow::anyhow!("The run this turn follows is gone."))?;
    let before = AdmittedRunRequest::decode_stored_snapshot(&stored)?;
    anyhow::ensure!(
        before.chat_id == chat
            && before.workflow.is_none()
            && before.voice_call.is_none()
            && before.connector_delegation.is_none(),
        "This message's other bots cannot answer automatically."
    );
    let user = before.execution_principal.clone().unwrap_or_default();
    let role = IdentityService::new(context.database.clone())
        .user_role(&user)
        .await?
        .filter(|role| role.as_str() == "admin")
        .ok_or_else(|| {
            anyhow::anyhow!("The message's owner is no longer an enabled administrator.")
        })?;
    let principal = Principal::verified(user, role);
    let intent = AgentChatIntent {
        project_directory_id: before.project_directory_id.clone(),
        preferred_account_id: None,
        model_selection: None,
        chat_id: chat,
        bot_id: Some(bot.to_owned()),
        access_scope: before
            .access_scope
            .ok_or_else(|| anyhow::anyhow!("The message has no recorded access."))?,
        mode: before.mode,
        prompt: before.prompt.clone(),
        agent_id: None,
        preferred_provider_id: None,
        preferred_model_id: None,
        thinking_variant: None,
        speed_variant: None,
        attachment_ids: Vec::new(),
        codemode: before
            .configuration
            .as_ref()
            .map(|configuration| configuration.preferences.codemode),
        worktree: before.worktree.as_ref().map(|tree| tree.path.clone()),
    };
    let prepared = prepare_follow_up(context, &principal, intent, previous).await?;
    let admitted = save_chat_run(context, &principal, prepared, None, None, None, None)
        .await?
        .admitted;
    Ok(admitted.run_id)
}

#[cfg(test)]
mod tests;

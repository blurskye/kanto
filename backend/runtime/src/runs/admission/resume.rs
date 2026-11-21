//! Continue a stopped ordinary chat without duplicating its input or granting a
//! new budget. The reset timer has no live caller and inherits accepted authority.
use super::{freeze_prepared_in, original_authority, resolve_selection};
use crate::{
    identity::{IdentityService, Principal},
    runs::{
        context::AdmittedRunRequest,
        coordinator::{self, RunContext},
        service,
    },
    storage::{
        db::queries::{
            providers::pools as accounts,
            runs::{
                chat_admission, observation, original_authority as authority, resume as repo,
                root_reports,
            },
            tasks as budgets,
        },
        unix_timestamp,
    },
};
use kanto_contracts::{
    providers::{model_settings::ModelSettingsTarget, pools::ModelSelection},
    runs::{ResumedRun, RunStop, StartedAgentRun, UsageLimitResume},
};

const NOT_READY: &str = "Stopped chat cannot be continued.";

pub async fn set_at_reset(
    context: &RunContext<'_>,
    principal: &Principal,
    run: &str,
    on: bool,
) -> anyhow::Result<UsageLimitResume> {
    let _admission = original_authority::begin(context, principal).await?;
    let mut tx = context.database.write_transaction().await?;
    original_authority::require_in(context, &mut tx, principal).await?;
    anyhow::ensure!(
        observation::scoped_state_in(&mut tx, principal.user_id(), run)
            .await?
            .is_some(),
        NOT_READY
    );
    let (_, raw, mut state) = repo::target_in(&mut tx, run)
        .await?
        .ok_or_else(|| anyhow::anyhow!(NOT_READY))?;
    let RunStop::UsageLimit { resets_at, .. } = &state.stop;
    if on {
        let request = AdmittedRunRequest::decode_stored_snapshot(&raw)?;
        anyhow::ensure!(
            resets_at.is_some()
                && supported(&request)
                && authority::current_in(&mut tx, run, &request).await?,
            NOT_READY
        );
    }
    repo::set_flag_in(&mut tx, run, on).await?;
    tx.commit().await?;
    state.resume_at_reset = on;
    Ok(state)
}

pub async fn on_account(
    context: &RunContext<'_>,
    principal: &Principal,
    run: &str,
    account: &str,
) -> anyhow::Result<StartedAgentRun> {
    let _admission = original_authority::begin(context, principal).await?;
    let admitted = admit(
        context,
        run,
        Some((principal, account)),
        unix_timestamp()? as i64,
    )
    .await?
    .ok_or_else(|| anyhow::anyhow!(NOT_READY))?;
    start(context, &admitted).await;
    Ok(admitted)
}

pub(crate) async fn tick_at(context: &RunContext<'_>, now: i64) -> anyhow::Result<()> {
    for run in repo::due(context.database, now).await? {
        let Some(_admission) = context.handles.lifecycle.try_admit() else {
            break;
        };
        match admit(context, &run, None, now).await {
            Ok(Some(admitted)) => start(context, &admitted).await,
            Ok(None) => {}
            Err(error) if super::is_refusal(&error) => {
                if !context.handles.lifecycle.is_stopping() {
                    // A revoked grant or a removed account cannot use this one-shot.
                    let mut tx = context.database.write_transaction().await?;
                    repo::set_flag_in(&mut tx, &run, false).await?;
                    tx.commit().await?;
                }
            }
            Err(error) => tracing::debug!(%error, "Reset continuation could not be confirmed"),
        }
    }
    Ok(())
}

async fn start(context: &RunContext<'_>, admitted: &StartedAgentRun) {
    // Admission already committed. Normal queued recovery can start this exact
    // successor if the immediate start cannot be confirmed.
    if let Err(error) = coordinator::ensure_run_started(context, &admitted.run_id).await {
        tracing::debug!(%error, "Reset continuation start could not be confirmed");
    }
}

fn supported(request: &AdmittedRunRequest) -> bool {
    request.workflow.is_none()
        && request.connector_delegation.is_none()
        && request.voice_call.is_none()
        && !request.memory_worker
}

fn due(state: &UsageLimitResume, now: i64) -> bool {
    let RunStop::UsageLimit { resets_at, .. } = &state.stop;
    state.resume_at_reset && resets_at.is_some_and(|reset| reset <= now)
}

async fn admit(
    context: &RunContext<'_>,
    run: &str,
    manual: Option<(&Principal, &str)>,
    now: i64,
) -> anyhow::Result<Option<StartedAgentRun>> {
    let database = context.database;
    let mut read = database.transaction().await?;
    if let Some((principal, _)) = manual {
        anyhow::ensure!(
            observation::scoped_state_in(&mut read, principal.user_id(), run)
                .await?
                .is_some(),
            NOT_READY
        );
    }
    let Some((chat, raw, state)) = repo::target_in(&mut read, run).await? else {
        return Ok(None);
    };
    read.commit().await?;
    if manual.is_none() && !due(&state, now) {
        return Ok(None);
    }
    let original = AdmittedRunRequest::decode_stored_snapshot(&raw)?;
    anyhow::ensure!(supported(&original), NOT_READY);
    anyhow::ensure!(
        service::current_authority_denial(database, run, &original)
            .await?
            .is_none(),
        NOT_READY
    );
    let owner = original
        .execution_principal()
        .ok_or_else(|| anyhow::anyhow!(NOT_READY))?;
    let role = IdentityService::new(database.clone())
        .user_role(owner)
        .await?
        .filter(|role| role == "admin")
        .ok_or_else(|| anyhow::anyhow!(NOT_READY))?;
    let principal = Principal::verified(owner.to_owned(), role);
    let RunStop::UsageLimit {
        provider,
        account_id,
        model,
        ..
    } = &state.stop;
    let mut request = original.clone();
    let (account, keep_model) = match manual {
        Some((caller, account)) => {
            anyhow::ensure!(caller == &principal && account != account_id, NOT_READY);
            let (_, catalog) = crate::providers::accounts::observation::account_observation(
                database, owner, provider, account,
            )
            .await?;
            let offers_model = catalog.models.iter().any(|m| {
                m.id == *model && m.supports(crate::providers::ProviderOperation::Conversation)
            });
            (account, offers_model)
        }
        None => (account_id.as_str(), true),
    };
    if request.preferred_model_id.as_deref() != Some(model) || !keep_model {
        request.thinking_variant = None;
        request.speed_variant = None;
    }
    let selected = resolve_selection(
        context,
        owner,
        Some(provider),
        keep_model.then_some(model.as_str()),
        Some(account),
        request.thinking_variant,
        request.speed_variant,
    )
    .await?;
    let model = &selected.model_ids[0];
    let protocol = selected
        .models
        .iter()
        .find(|entry| entry.id == *model)
        .ok_or(super::ModelUnavailable)?
        .protocol;
    request.preferred_provider_id = Some(provider.clone());
    request.preferred_account_id = Some(account.to_owned());
    request.preferred_model_id = Some(model.clone());
    request.catalog_revision = Some(selected.catalog_revision);
    request.selected_pool = None;
    request.model_selection = Some(ModelSelection::Direct {
        provider_id: provider.clone(),
        account_id: account.to_owned(),
        model_id: model.clone(),
        protocol,
    });
    (request.model_settings_revision, request.model_settings) =
        crate::configuration::model_settings::freeze(
            database,
            owner,
            ModelSettingsTarget {
                provider_id: provider.clone(),
                account_id: account.to_owned(),
                model_id: model.clone(),
                catalog_revision: selected.catalog_revision,
                chat_id: Some(chat),
            },
            request.thinking_variant,
        )
        .await?;
    request.attachment_ids.clear();

    let next = service::new_run_id();
    let mut tx = database.write_transaction().await?;
    if let Some((caller, _)) = manual {
        original_authority::require_in(context, &mut tx, caller).await?;
    }
    if !chat_admission::lock_chat(&mut tx, chat).await?
        || chat_admission::active_root_run_exists(&mut tx, chat).await?
        || !repo::target_in(&mut tx, run)
            .await?
            .is_some_and(|(_, _, state)| manual.is_some() || due(&state, now))
    {
        tx.rollback().await?;
        return Ok(None);
    }
    anyhow::ensure!(
        authority::current_in(&mut tx, run, &original).await?,
        NOT_READY
    );
    let account = accounts::account_snapshot(&mut tx, owner, account, false)
        .await?
        .filter(|a| {
            &a.provider_id == provider
                && a.enabled
                && a.valid
                && a.model_revision == selected.catalog_revision
        })
        .ok_or(super::ModelUnavailable)?;
    let goal = chat_admission::load_goal(&mut tx, chat).await?;
    request.bind_chat(chat, request.prompt.clone(), goal);
    crate::runs::context::require_replay_selection_in(&mut tx, &request, &context.data_dir).await?;

    let provisional = request.encode_snapshot()?;
    root_reports::insert_continuation_in(&mut tx, &next, chat, &provisional, run).await?;
    anyhow::ensure!(
        budgets::continue_budget(&mut tx, owner, run, &next, now).await?,
        NOT_READY
    );
    freeze_prepared_in(&mut tx, context, &principal, &next, &mut request).await?;
    anyhow::ensure!(
        chat_admission::freeze_queued_request(
            &mut tx,
            &next,
            owner,
            &provisional,
            &request.encode_snapshot()?
        )
        .await?,
        NOT_READY
    );
    original_authority::continue_in(&mut tx, run, &next, &request).await?;
    let title = repo::title_in(&mut tx, chat).await?;
    repo::record_in(
        &mut tx,
        run,
        &next,
        &ResumedRun {
            at: now,
            account_label: account.label,
            trigger: if manual.is_some() {
                kanto_contracts::runs::ResumeTrigger::OtherAccount
            } else {
                kanto_contracts::runs::ResumeTrigger::AtReset
            },
        },
    )
    .await?;
    tx.commit().await?;
    Ok(Some(StartedAgentRun {
        run_id: next,
        chat_id: chat,
        title,
    }))
}

#[cfg(test)]
mod tests;

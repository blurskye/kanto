//! Freezes hooks during admission and reconstructs context from the accepted run capture.

use super::*;

/// Admission's transaction must encompass accepted run AND its capture.
/// Each actual engine declares exact observable events; empty/unknown fails closed.
pub(crate) async fn freeze(
    tx: &mut Transaction<'_>,
    principal: &Principal,
    capture_id: &str,
    run_id: String,
    directory_id: Option<String>,
    bot_id: Option<String>,
    connectors: Vec<HookConnectorBinding>,
    observable: &[HookEventKind],
) -> Result<()> {
    validation::id(capture_id)?;
    validation::id(&run_id)?;
    ensure!(
        principal.is_admin()
            && q::scope_authorized(tx, principal.user_id(), &HookScope::Machine).await?,
        "Hook admission authority unavailable."
    );
    ensure!(
        connectors.len() <= MAX_HOOKS,
        "Connector notification capture exceeds bounds."
    );
    for binding in &connectors {
        ensure!(
            Some(&binding.bot_id) == bot_id.as_ref()
                && binding.principal_id == principal.user_id()
                && binding.binding_revision > 0
                && binding.work_run_id.as_deref() == Some(run_id.as_str()),
            "Connector capture must belong to the admitted durable Bot/principal."
        );
    }
    let captured = q::capture(
        tx,
        principal.user_id(),
        capture_id,
        Some(run_id),
        directory_id,
        bot_id,
        connectors,
    )
    .await?;
    for hook in captured.hooks {
        configuration::authority(tx, principal, &hook.definition.draft).await?;
        validation::validate(&hook.definition.draft)?;
        ensure!(
            hook.definition.draft.failure_policy != HookFailurePolicy::Required
                || observable.contains(&hook.definition.draft.event),
            "Engine cannot enforce required hook {}. Reject before admission/provider dispatch.",
            hook.definition.id
        );
    }
    Ok(())
}
/// Common admission uses this installed-action preflight in its SAME writer.
/// `freeze` alone remains useful for engine coverage tests; it is not an action
/// support claim. No required action is accepted with an uninstalled adapter.
pub(crate) async fn freeze_installed(
    tx: &mut Transaction<'_>,
    principal: &Principal,
    run_id: String,
    directory_id: Option<String>,
    bot_id: Option<String>,
    connectors: Vec<HookConnectorBinding>,
    observable: &[HookEventKind],
    installation: &HookInstallation,
) -> Result<()> {
    let capture_id = super::run_capture_id(&run_id);
    freeze(
        tx,
        principal,
        &capture_id,
        run_id,
        directory_id,
        bot_id,
        connectors,
        observable,
    )
    .await?;
    let captured = q::load_capture(tx, principal.user_id(), &capture_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Accepted hook capture unavailable."))?;
    for hook in captured.hooks {
        if hook.definition.draft.failure_policy == HookFailurePolicy::Required {
            validation::require_installation(&hook.definition.draft, installation)?;
        }
    }
    Ok(())
}
/// Common local admission's already-prepared immutable request. This also
/// rejects required action/project incompatibility before commit, not
/// after a paid turn reaches BeforeSuccess. Never derive the principal from
/// client fields or a delegated sender; delegated sealed authority needs its
/// own verified preparation consumer in the admission owner.
pub(crate) async fn freeze_prepared(
    tx: &mut Transaction<'_>,
    principal: &Principal,
    run_id: &str,
    request: &crate::runs::context::AdmittedRunRequest,
    connectors: Vec<HookConnectorBinding>,
    observable: &[HookEventKind],
    installation: &HookInstallation,
) -> Result<()> {
    ensure!(
        request.connector_delegation.is_none(),
        "Local hook preparation cannot mint Principal authority for a delegated sender."
    );
    ensure!(
        request.execution_principal.as_deref() == Some(principal.user_id()),
        "Prepared hook request has another principal."
    );
    let mut connectors = connectors;
    for hook in q::applicable(
        tx,
        principal.user_id(),
        request.project_directory_id.as_deref(),
        request.bot_id.as_deref(),
        Some(run_id),
    )
    .await?
    {
        if let HookAction::ConnectorNotification {
            bot_id,
            destination,
        } = hook.definition.draft.action
        {
            ensure!(
                request.bot_id.as_deref() == Some(bot_id.as_str()),
                "Notification Bot does not match the admitted run."
            );
            if connectors
                .iter()
                .any(|binding| binding.bot_id == bot_id && binding.destination == destination)
            {
                continue;
            }
            let binding = crate::integrations::communication::capture_notification_in(
                tx,
                principal,
                &bot_id,
                destination,
                Some(run_id),
            )
            .await?;
            connectors.push(binding);
        }
    }
    freeze_installed(
        tx,
        principal,
        run_id.into(),
        request.project_directory_id.clone(),
        request.bot_id.clone(),
        connectors,
        observable,
        installation,
    )
    .await?;
    let capture = q::load_capture(tx, principal.user_id(), &super::run_capture_id(run_id))
        .await?
        .ok_or_else(|| anyhow::anyhow!("Prepared hook capture unavailable."))?;
    for hook in capture.hooks {
        if hook.definition.draft.failure_policy == HookFailurePolicy::Required {
            validation::require_attempt(&hook.definition.draft, request)?;
        }
    }
    Ok(())
}
/// SAME delegated acceptance writer. No Principal is constructed for sender.
/// Active hooks are rejected until their concrete actions can intersect the
/// sealed file/inference-only grant; empty captures may run normally.
pub(crate) async fn freeze_delegated(
    tx: &mut Transaction<'_>,
    request: &crate::runs::context::AdmittedRunRequest,
    run: &str,
) -> Result<()> {
    let delegated = request
        .connector_delegation
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("Delegated authority unavailable."))?;
    ensure!(
        request.execution_principal.as_deref() == Some(delegated.owner_id.as_str()),
        "Delegated capture owner mismatch."
    );
    let capture = q::capture(
        tx,
        &delegated.owner_id,
        &super::run_capture_id(run),
        Some(run.into()),
        request.project_directory_id.clone(),
        request.bot_id.clone(),
        vec![],
    )
    .await?;
    ensure!(capture.hooks.is_empty(),"Enabled hooks require action-specific sealed sender grants; this combination is unavailable before admission.");
    Ok(())
}
/// Context constructed only from a protected stored run and its persisted capture.
/// Terminal events use current grants but do not require a terminal run to be Running.
pub(crate) async fn for_run(
    resources: &RuntimeResources,
    request: &crate::runs::context::AdmittedRunRequest,
    run_id: &str,
    capture_id: &str,
    event: HookEventKind,
    background_job: bool,
    reserve: HookBudgetReservation,
) -> Result<HookContext> {
    ensure!(
        request.connector_delegation.is_none(),
        "Hook actions cannot construct a Principal for an external sender."
    );
    let principal_id = request
        .execution_principal
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("Hook principal unavailable."))?;
    let role = resources
        .store
        .identity()
        .user_role(principal_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Hook principal is unavailable."))?;
    ensure!(role == "admin", "Hook principal was revoked.");
    let principal = Principal::verified(principal_id.into(), role);
    let mut tx = resources.store.database.transaction().await?;
    let capture = q::load_capture(&mut tx, principal_id, capture_id)
        .await?
        .ok_or_else(|| {
            anyhow::anyhow!("Required hook snapshot is missing. No effect may bypass admission.")
        })?;
    ensure!(
        !capture.is_test
            && capture.run_id.as_deref() == Some(run_id)
            && capture.directory_id == request.project_directory_id
            && capture.bot_id == request.bot_id,
        "Hook capture does not match durable run provenance."
    );
    tx.rollback().await?;
    let tool_policy_revision = request.tool_policy_revision.unwrap_or(0);
    let database = resources.store.database.clone();
    let request = request.clone();
    let checkout = request.worktree.as_ref().map(|tree| tree.path.clone());
    let run = run_id.to_owned();
    let requirement = if background_job {
        crate::policy::access::RunStatusRequirement::BackgroundCommand
    } else {
        crate::policy::access::RunStatusRequirement::Running
    };
    let live: LiveAuthority = Arc::new(move || {
        let database = database.clone();
        let request = request.clone();
        let run = run.clone();
        Box::pin(async move {
            if matches!(event, HookEventKind::Finished | HookEventKind::Failed) {
                let execution = crate::runs::service::load_execution(&database, &run)
                    .await?
                    .ok_or_else(|| anyhow::anyhow!("Run unavailable."))?;
                ensure!(
                    execution.1.execution_principal == request.execution_principal
                        && execution.0
                            == if event == HookEventKind::Finished {
                                kanto_contracts::runs::RunLifecycleState::Completed
                            } else {
                                kanto_contracts::runs::RunLifecycleState::Failed
                            },
                    "Terminal hook does not match committed outcome."
                );
                crate::runs::service::require_current_authority(&database, &run).await
            } else {
                crate::policy::access::require_bound_for(
                    &database,
                    &request,
                    &run,
                    request.chat_id,
                    requirement,
                )
                .await
            }
        })
    });
    live().await?;
    let connectors = capture.connectors.clone();
    Ok(HookContext {
        background_job,
        checkout,
        resources: resources.clone(),
        principal,
        capture,
        live,
        reserve,
        connectors,
        expected_event: Some(event),
        tool_policy_revision,
    })
}

//! Native context boundary, called by the existing coordinator before transcript
//! assembly. No second loop, admission, background job or external request.
use super::*;
use crate::runs::{context::AdmittedRunRequest, coordinator::RunContext};
#[cfg(test)]
mod original_writer_tests;

/// Normal native memory tool dispatch uses this scoped service, never the
/// historical unscoped constructor. The orchestrator owns tool-start/budgets.
pub(crate) async fn execute_for_run(
    database: &Database,
    data_dir: &Path,
    credential_store: &CredentialStore,
    credentials: &crate::credentials::CredentialCustody,
    lifecycle: &std::sync::Arc<crate::resources::RuntimeLifecycle>,
    request: &AdmittedRunRequest,
    run_id: &str,
    call_id: &str,
    arguments: &serde_json::Value,
    captured_memory: Option<&kanto_contracts::memory::MemorySettingsSnapshot>,
) -> anyhow::Result<String> {
    crate::runs::service::require_current_authority(database, run_id).await?;
    crate::runs::cancellation::ensure_not_cancelled(database, run_id, lifecycle).await?;
    let user = request
        .execution_principal
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("Memory tool has no admitted principal."))?;
    let role = crate::identity::IdentityService::new(database.clone())
        .user_role(user)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Memory principal is no longer enabled."))?;
    let principal = crate::identity::Principal::verified(user.into(), role);
    let scope_chat = request.memory_chat.unwrap_or(request.chat_id);
    let mut service = MemoryService::for_principal(
        database,
        data_dir,
        credential_store,
        &principal,
        Some(scope_chat),
    )
    .await?;
    let captured = captured_memory.ok_or_else(|| {
        anyhow::anyhow!("Memory policy was not captured at admission; no agent memory operation.")
    })?;
    anyhow::ensure!(
        captured.settings.mode.enabled() && service.settings_snapshot().await? == *captured,
        "Captured memory is off or its policy changed; no agent memory effect."
    );
    service.captured_policy = Some(captured.clone());
    if request.connector_delegation.is_some() {
        // A sender is not the owner: Direct records only, kept to its own thread.
        anyhow::ensure!(
            captured.settings.mode == MemoryMode::Direct,
            "Connector threads use memory only in Direct mode."
        );
        service.session_only = true;
    }
    service.bind_accepted_run(run_id, lifecycle);
    service.model_turn =
        crate::tools::invocation::current_tool_run().and_then(|run| run.model_turn);
    service.provider_credentials = Some(credentials.clone());
    let result = service.execute_tool(scope_chat, call_id, arguments).await;
    crate::runs::service::require_current_authority(database, run_id).await?;
    crate::runs::cancellation::ensure_not_cancelled(database, run_id, lifecycle).await?;
    result
}

/// The profile a run's prompt gets from its captured policy. Memory agent runs
/// receive none: they are asked about the records and need not preload them.
pub(crate) async fn for_run(
    context: &RunContext<'_>,
    request: &AdmittedRunRequest,
    run_id: &str,
    captured_memory: Option<&kanto_contracts::memory::MemorySettingsSnapshot>,
) -> anyhow::Result<Option<String>> {
    crate::runs::service::require_current_authority(context.database, run_id).await?;
    crate::runs::cancellation::ensure_not_cancelled(
        context.database,
        run_id,
        &context.handles.lifecycle,
    )
    .await?;
    // External sender is NOT an authenticated human. There is no sealed memory
    // grant vocabulary yet, so never mint an owner administrator for the profile.
    if request.connector_delegation.is_some() || request.memory_worker {
        return Ok(None);
    }
    // Disabled memory must not invoke its privileged owner at all.
    let Some(captured_memory) = captured_memory.filter(|s| s.settings.mode.enabled()) else {
        return Ok(None);
    };
    let user = request
        .execution_principal
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("Memory profile has no admitted principal."))?;
    let role = crate::identity::IdentityService::new(context.database.clone())
        .user_role(user)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Memory profile principal is no longer enabled."))?;
    let principal = crate::identity::Principal::verified(user.into(), role);
    let mut service = MemoryService::for_principal(
        context.database,
        &context.data_dir,
        &context.credential_store,
        &principal,
        Some(request.chat_id),
    )
    .await?;
    anyhow::ensure!(
        service.settings_snapshot().await? == *captured_memory,
        "Memory policy changed after admission; no later enablement or replacement policy."
    );
    service.captured_policy = Some(captured_memory.clone());
    let profile = service
        .profile(request.chat_id, &captured_memory.settings)
        .await?;
    crate::runs::service::require_current_authority(context.database, run_id).await?;
    crate::runs::cancellation::ensure_not_cancelled(
        context.database,
        run_id,
        &context.handles.lifecycle,
    )
    .await?;
    let Some(profile) = profile else {
        return Ok(None);
    };
    // Inspection stores the actual included text plus source versions; it never
    // rebuilds an old prompt from current records or includes private replay.
    let provenance = serde_json::to_string(&profile.records)?;
    let captured = crate::conversations::inspection::capture_message(
        request.chat_id,
        &format!(
            "Memory profile · settings revision {} · {}",
            captured_memory.revision, provenance
        ),
        "sourced evidence",
        &profile.text,
        None,
    )?;
    crate::storage::db::queries::settings_context_memory::record_profile_for_run(
        context.database,
        user,
        &captured,
        captured_memory,
        run_id,
        &context.handles.lifecycle,
    )
    .await?;
    Ok(Some(profile.text))
}

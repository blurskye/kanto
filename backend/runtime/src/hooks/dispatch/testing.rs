//! Runs an explicitly confirmed saved hook revision through normal invocation and effect owners.

use super::*;

#[derive(Debug)]
pub struct TestRefused;
impl std::fmt::Display for TestRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Saved hook changed; inspect a fresh test preview. No test started.")
    }
}
impl std::error::Error for TestRefused {}

/// Settings test uses a SAVED revision, explicit consent, current verified session,
/// and durable identity. It never exposes a public arbitrary event/command API.
pub async fn test(
    resources: &RuntimeResources,
    principal: &Principal,
    request: HookTestRequest,
    installation: &HookInstallation,
    live: LiveAuthority,
) -> Result<HookGateView> {
    validation::id(&request.id)?;
    validation::id(&request.operation_id)?;
    ensure!(
        request.confirmed_effects && principal.is_admin(),
        "Confirm the explicit test effects under current administrator authority."
    );
    live().await?;
    let mut tx = resources.store.database.write_transaction().await?;
    let capture_id = format!("test:{}:{}", principal.user_id(), request.operation_id);
    let captured = if let Some(capture) =
        q::load_capture(&mut tx, principal.user_id(), &capture_id).await?
    {
        ensure!(
            capture.is_test
                && capture.hooks.len() == 1
                && capture.hooks[0].definition.id == request.id
                && capture.hooks[0].definition.revision == request.expected_revision,
            "Test identity was reused for different intent."
        );
        capture
    } else {
        let hook = q::load(&mut tx, principal.user_id(), &request.id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Saved hook unavailable."))?;
        ensure!(
            hook.definition.revision == request.expected_revision,
            TestRefused
        );
        validation::validate(&hook.definition.draft)?;
        configuration::authority(&mut tx, principal, &hook.definition.draft).await?;
        let supported = validation::support(&hook.definition.draft, installation);
        ensure!(supported.available, "{}", supported.reason);
        ensure!(!matches!(hook.definition.draft.action, HookAction::ManagedFormatter { .. } | HookAction::ConnectorNotification { .. } | HookAction::Check { check: HookCheck::FileRevisionUnchanged }),
            "This test requires a captured exact file or original connector binding. Test through its owning workflow; no guessed target.");
        let directory_id = match &hook.definition.draft.scope {
            HookScope::Project { directory_id } => Some(directory_id.clone()),
            _ => None,
        };
        let bot_id = match &hook.definition.draft.scope {
            HookScope::Bot { bot_id } => Some(bot_id.clone()),
            _ => None,
        };
        let capture = q::CaptureRecord {
            id: capture_id,
            principal_id: principal.user_id().into(),
            run_id: None,
            is_test: true,
            directory_id,
            bot_id,
            connectors: vec![],
            hooks: vec![hook],
        };
        q::insert_capture(&mut tx, &capture).await?;
        capture
    };
    let tool_policy_revision = crate::policy::settings::ToolPolicies::capture(
        &mut tx,
        principal.user_id(),
        captured.directory_id.as_deref(),
    )
    .await?
    .revision;
    tx.commit().await?;
    let event_kind = captured.hooks[0].definition.draft.event;
    // Test targets the saved action, not fake file/tool data. Filters are bypassed
    // explicitly for this one test, not relabelled as a production event.
    let mut captured = captured;
    captured.hooks[0].definition.draft.filter = HookFilter::default();
    let context = HookContext {
        background_job: false,
        checkout: None,
        resources: resources.clone(),
        principal: principal.clone(),
        capture: captured,
        tool_policy_revision,
        live,
        reserve: Arc::new(|seconds| {
            Box::pin(async move {
                ensure!(seconds <= 300, "Test time budget exceeded.");
                Ok(())
            })
        }),
        connectors: vec![],
        expected_event: Some(event_kind),
    };
    dispatch(
        &context,
        HookEvent {
            id: request.operation_id,
            kind: event_kind,
            origin: HookOrigin::Native,
            tool_kind: None,
            file: None,
            file_targets_observable: true,
            file_target: None,
            intent_fingerprint: None,
            original_outcome: None,
            needs_you: None,
        },
        installation,
    )
    .await
}

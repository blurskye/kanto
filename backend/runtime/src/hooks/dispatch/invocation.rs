//! Claims hook invocations, tracks their owned execution and commits actual outcomes.

use super::*;

pub(super) fn settlement(
    result: Result<HookEffectResult>,
    required: bool,
) -> (HookInvocationState, String) {
    let blocked = if required {
        HookInvocationState::Blocked
    } else {
        HookInvocationState::Warned
    };
    if let Err(error) = &result {
        if let Some(safe) = error.downcast_ref::<crate::hooks_effects::HookSetupError>() {
            return (blocked, safe.to_string());
        }
    }
    let (state, summary) = match result {
        Ok(HookEffectResult::Passed) => (HookInvocationState::Passed, "Check/action completed with a confirmed result."),
        Ok(HookEffectResult::Denied) => (blocked, "Hook denied or check failed. Original accepted effects, if any, remain."),
        Ok(HookEffectResult::TimedOut) => (blocked, "Hook timed out; physical owner reports settled cleanup. Earlier effects remain."),
        Ok(HookEffectResult::Cancelled) => (HookInvocationState::Cancelled, "Hook cancelled. Earlier effects remain; cancellation is not failure."),
        Ok(HookEffectResult::Unknown) => (HookInvocationState::Unknown, "Outcome unknown. Reconcile; no automatic replay."),
        Ok(HookEffectResult::VersionConflict) => (blocked, "File changed on disk. No proposed edit was applied; newer bytes retained."),
        Err(error) if error.downcast_ref::<crate::runs::cancellation::RunCancelled>().is_some() =>
            (HookInvocationState::Cancelled, "Hook cancelled. Earlier effects remain; cancellation is not failure."),
        Err(_) => (blocked, "Hook unavailable, denied, stopped or budget exhausted. Inspect support/authority; no passing check is claimed."),
    };
    (state, summary.into())
}
#[cfg(test)]
mod failure_tests {
    use super::*;
    #[test]
    fn safe_setup_failures_are_distinct_but_raw_diagnostics_are_withheld() {
        let (_, directory) = settlement(
            Err(crate::hooks_effects::HookSetupError::WorkingDirectory.into()),
            false,
        );
        let (_, formatter) = settlement(
            Err(crate::hooks_effects::HookSetupError::FormatterProtocol.into()),
            true,
        );
        assert!(directory.contains("working directory"));
        assert!(formatter.contains("formatted_content JSON"));
        assert_ne!(directory, formatter);
        let (_, raw) = settlement(
            Err(anyhow::anyhow!("fixture-secret: raw script output")),
            false,
        );
        assert!(!raw.contains("fixture-secret"));
        assert!(!raw.contains("raw script output"));
    }
}

async fn invoke(
    context: HookContext,
    hook: q::StoredHook,
    event: HookEvent,
    mut view: HookInvocationView,
    installation: HookInstallation,
) -> Result<HookInvocationView> {
    let database = &context.resources.store.database;
    ensure!(
        q::start(database, &view.id).await?,
        "Hook claim changed; no action dispatched."
    );
    let began = std::time::Instant::now();
    let builtin = matches!(
        hook.definition.draft.action,
        HookAction::Check {
            check: HookCheck::FileExists { .. } | HookCheck::FileRevisionUnchanged
        }
    );
    let result = if builtin {
        match tokio::time::timeout(
            std::time::Duration::from_secs(u64::from(hook.definition.draft.timeout_seconds)),
            execute(&context, &hook, &event, &view.id, &installation),
        )
        .await
        {
            Ok(result) => result,
            Err(_) => Ok(HookEffectResult::TimedOut),
        }
    } else {
        // Never drop an in-flight mutating effect on timeout. Its authoritative
        // process/connector/publication owner must stop and settle it physically.
        execute(&context, &hook, &event, &view.id, &installation).await
    };
    let required =
        hook.definition.draft.failure_policy == HookFailurePolicy::Required && event.kind.is_gate();
    let (state, summary) = settlement(result, required);
    view.state = state;
    view.summary = summary.into();
    view.duration_ms = Some(began.elapsed().as_millis().min(u128::from(u64::MAX)) as u64);
    // Never publish until settlement commits. Unknown/panic stays claimed and is
    // reconciled at restart. No output is logged or relayed to model context.
    ensure!(
        q::settle(database, &view).await?,
        "Hook settlement lost; inspect activity and do not replay."
    );
    Ok(view)
}
pub(crate) async fn dispatch(
    context: &HookContext,
    event: HookEvent,
    installation: &HookInstallation,
) -> Result<HookGateView> {
    validation::id(&event.id)?;
    ensure!(
        context.expected_event.is_none_or(|kind| kind == event.kind),
        "Hook context/event lifecycle mismatch."
    );
    if event.origin == HookOrigin::Hook {
        return Ok(HookGateView {
            allowed: true,
            invocations: vec![],
            explanation: "Hook-origin event suppressed; no recursive hooks.".into(),
        });
    }
    // A previously passing receipt never resurrects revoked/stopped authority.
    // The physical effect owner must ALSO recheck immediately at its own begin.
    if event.kind.is_gate() {
        (context.live)().await?;
    }
    if let Some(tool) = &event.tool_kind {
        validation::id(tool)?;
    }
    if let Some(target) = &event.file_target {
        ensure!(
            target.valid()
                && context.capture.directory_id.as_deref()
                    == Some(target.project_directory_id.as_str()),
            "Hook file target differs from frozen project."
        );
        ensure!(
            event
                .file
                .as_ref()
                .is_none_or(|file| &file.target == target),
            "Hook snapshot/target mismatch."
        );
    }
    if let Some(file) = &event.file {
        ensure!(
            file.target.valid() && file.revision.valid() && file.content.len() <= 512 * 1024,
            "Invalid bounded file event."
        );
    }
    if !context.capture.is_test {
        ensure!(
            !matches!(
                event.kind,
                HookEventKind::AfterTool
                    | HookEventKind::AfterFileEdit
                    | HookEventKind::Finished
                    | HookEventKind::Failed
            ) || event.original_outcome.is_some(),
            "After-effect event requires its actual original outcome."
        );
        ensure!(
            event.kind != HookEventKind::AfterFileEdit
                || event.original_outcome == Some(HookOriginalOutcome::Succeeded),
            "File-edit event is only emitted for committed edits."
        );
        ensure!(
            event.kind != HookEventKind::Failed
                || event.original_outcome == Some(HookOriginalOutcome::Failed),
            "Cancellation is not a failed event."
        );
        ensure!(
            event.kind != HookEventKind::Finished
                || event.original_outcome == Some(HookOriginalOutcome::Succeeded),
            "Finished notification requires committed completion."
        );
    }
    let mut invocations = Vec::new();
    let mut allowed = true;
    for hook in &context.capture.hooks {
        if !filters::matches(&hook.definition.draft, &event)? {
            continue;
        }
        let view = HookInvocationView {
            sequence: 0,
            id: uuid::Uuid::new_v4().to_string(),
            hook_id: hook.definition.id.clone(),
            definition_revision: hook.definition.revision,
            event: event.kind,
            event_id: event.id.clone(),
            run_id: context.capture.run_id.clone(),
            is_test: context.capture.is_test,
            state: HookInvocationState::Pending,
            original_outcome: event.original_outcome,
            started_at: crate::storage::unix_timestamp()? as i64,
            duration_ms: None,
            summary: "Invocation claimed before effect.".into(),
            stdout: None,
            stderr: None,
            output_withheld: true,
        };
        use sha2::Digest;
        let fingerprint = data_encoding::HEXLOWER
            .encode(&sha2::Sha256::digest(metadata(&event, &context.capture)?));
        let claimed = q::claim(
            &context.resources.store.database,
            &context.capture,
            &view,
            &fingerprint,
        )
        .await?;
        let view = match claimed {
            q::Claim::Existing(view) => view,
            q::Claim::New(view) => {
                let task = context.resources.handles.lifecycle.spawn(
                    OwnedWork::Effect,
                    context.capture.run_id.clone(),
                    invoke(
                        context.clone(),
                        hook.clone(),
                        event.clone(),
                        view,
                        installation.clone(),
                    ),
                );
                let Some(task) = task else {
                    anyhow::bail!(
                        "Runtime stopped after claim. Hook remains pending/unknown; no replay."
                    );
                };
                task.await.map_err(|_| {
                    anyhow::anyhow!("Hook owner interrupted; outcome unknown. No replay.")
                })??
            }
        };
        let required = hook.definition.draft.failure_policy == HookFailurePolicy::Required
            && event.kind.is_gate();
        if required
            && (view.state != HookInvocationState::Passed || current(context, hook).await.is_err())
        {
            allowed = false;
        }
        invocations.push(view);
        if !allowed {
            break;
        } // Saved stable order; no later action after gate denial.
    }
    Ok(HookGateView {
        allowed,
        invocations,
        explanation: if allowed {
            "Applicable hooks observed. Original effect outcome is unchanged."
        } else {
            "Required check did not pass. Protected dispatch/success finalization must not proceed."
        }
        .into(),
    })
}
pub async fn recover(database: &Database) -> Result<u64> {
    q::mark_unsettled_unknown(database).await
}

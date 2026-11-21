//! Workflow worker callbacks and interpreter result conversion.
use crate::runs::{
    children::{launch, recover_child, AdmittedLaunchFailure, Delegate},
    coordinator::RunContext,
    events, lifecycle, service,
};
use crate::storage::db::queries::runs as repository;
use kanto_contracts::runs::{AgentEvent, RunLifecycleState};

/// Scripts use ordinary foreground workers.
pub(crate) fn workflow_worker<'a, 'db: 'a>(
    context: &'a RunContext<'db>,
    parent: &'a str,
    chat: i64,
    depth: i64,
    agent: &'a str,
    prompt: &'a str,
    isolation: bool,
    label: Option<&'a str>,
    phase: Option<&'a str>,
) -> futures_util::future::BoxFuture<'a, anyhow::Result<serde_json::Value>> {
    Box::pin(async move {
        let (_, request, _, _, _) = service::load_execution(context.database, parent)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Workflow caller is unavailable."))?;
        let mut arguments = serde_json::json!({"agent_id":agent,"task":prompt,"background":false});
        if isolation {
            arguments["isolation"] = serde_json::json!("worktree");
        }
        let call = kanto_contracts::providers::wire::ToolCall {
            id: service::new_run_id(),
            name: "subagent_start".into(),
            arguments,
        };
        service::require_current_authority(context.database, parent).await?;
        let hooks =
            crate::hooks::native::captured(context.database, &context.handles, &request, parent)
                .await?;
        let permit =
            crate::tools::invocation::before_tool_permit(hooks.as_ref(), parent, &call).await?;
        let result = crate::hooks::native::scope_effect(
            permit,
            Box::pin(async {
                let gate = crate::tools::dispatch::late_effect_authority(
                    context.database,
                    &context.handles,
                    &request,
                    parent,
                    chat,
                    &call,
                );
                crate::tools::dispatch::scope_effect(
                    gate.clone(),
                    Box::pin(async {
                        crate::policy::access::require_tool(&request, &call)?;
                        crate::tasks::limits::reserve_tool(context.database, parent).await?;
                        gate().await?;
                        Box::pin(workflow_worker_admitted(
                            context, parent, chat, depth, agent, prompt, isolation, label, phase,
                        ))
                        .await
                    }),
                )
                .await
            }),
        )
        .await;
        if let Some(hooks) = hooks.filter(|h| h.observes_tool(&call.name)) {
            let outcome = match &result {
                Ok(value) if value["ok"] == true => kanto_contracts::runs::ToolOutcome::Success,
                Ok(_) => kanto_contracts::runs::ToolOutcome::Failure,
                Err(error) if error.is::<crate::workflows::UnsettledWorker>() => {
                    kanto_contracts::runs::ToolOutcome::Unknown
                }
                Err(_) => kanto_contracts::runs::ToolOutcome::Failure,
            };
            if let Err(error) = Box::pin(hooks.observe(crate::hooks::native::after_tool_event(
                parent, &call, outcome,
            )))
            .await
            {
                tracing::warn!(run_id = parent, %error, "After-tool observation failed; retained worker outcome is unchanged");
            }
        }
        result
    })
}

async fn workflow_worker_admitted(
    context: &RunContext<'_>,
    parent: &str,
    chat: i64,
    depth: i64,
    agent: &str,
    prompt: &str,
    isolation: bool,
    label: Option<&str>,
    phase: Option<&str>,
) -> anyhow::Result<serde_json::Value> {
    let launched = match Box::pin(launch(
        context,
        parent,
        chat,
        depth,
        Delegate::Subagent(agent),
        prompt,
        false,
        isolation,
        None,
    ))
    .await
    {
        Ok(launched) => launched,
        Err(error) => {
            if let Some(failure) = error.downcast_ref::<AdmittedLaunchFailure>() {
                if failure.uncertain {
                    return Err(anyhow::Error::new(crate::workflows::UnsettledWorker)
                        .context(failure.to_string()));
                }
                let state = lifecycle::status(context.database, &failure.run_id)
                    .await
                    .map_err(|_| crate::workflows::UnsettledWorker)?;
                return Ok(
                    serde_json::json!({"run_id":failure.run_id,"agent_id":failure.agent_id,
                    "status":state,"admitted":true,"ok":false,"output":null,"error":failure.detail}),
                );
            }
            if error.chain().any(crate::storage::db::is_driver_fault) {
                return Err(anyhow::Error::new(crate::workflows::UnsettledWorker).context(error));
            }
            return Err(error);
        }
    };
    events::append_event(
        context.database,
        parent,
        &AgentEvent::ChildRunProgress {
            run_id: launched.child_id.clone(),
            agent_id: launched.agent_id.clone(),
            status: "running".into(),
            detail: serde_json::json!({"label":label,"phase":phase}).to_string(),
        },
    )
    .await
    .map_err(|_| crate::workflows::UnsettledWorker)?;
    let result = match launched.task.await {
        Ok(result) => result,
        Err(_) => {
            recover_child(
                context,
                &launched.child_id,
                "Workflow worker task terminated; uncertain work was not replayed.",
            )
            .await
            .map_err(|_| crate::workflows::UnsettledWorker)?;
            Err(anyhow::anyhow!(
                "Worker task terminated; inspect retained results."
            ))
        }
    };
    let (ok, output, error) = match result {
        Ok(output) => (true, Some(output), None),
        Err(error) => {
            recover_child(
                context,
                &launched.child_id,
                "Worker failed; work was not replayed.",
            )
            .await
            .map_err(|_| crate::workflows::UnsettledWorker)?;
            (false, None, Some(error.to_string()))
        }
    };
    let state = lifecycle::status(context.database, &launched.child_id)
        .await
        .map_err(|_| crate::workflows::UnsettledWorker)?;
    anyhow::ensure!(
        state.is_some_and(lifecycle::is_terminal),
        crate::workflows::UnsettledWorker
    );
    anyhow::ensure!(
        !matches!(
            state,
            Some(RunLifecycleState::Interrupted | RunLifecycleState::Cancelled)
        ) && !crate::storage::db::queries::workflows::worker_has_unknown_effects(
            context.database,
            &launched.child_id
        )
        .await
        .map_err(|_| crate::workflows::UnsettledWorker)?,
        crate::workflows::UnsettledWorker
    );
    let mut reports = repository::root_reports::owned_reports(context.database, &launched.child_id)
        .await
        .map_err(|_| crate::workflows::UnsettledWorker)?;
    // Report text is cleaned with its producing run's saved values before a script sees it.
    for report in &mut reports {
        report.content = crate::runs::root_reports::redact_report(
            context.database,
            Some(&context.credentials),
            report.job_id.as_deref(),
            report.run_id.as_deref(),
            &report.content,
        )
        .await;
    }
    let reports_omitted = reports.len() > 64;
    reports.truncate(64);
    Ok(
        serde_json::json!({"run_id":launched.child_id,"agent_id":launched.agent_id,"status":state,"admitted":true,"ok":ok,"output":output,"error":error,
        "reports":reports,"reports_omitted":reports_omitted}),
    )
}

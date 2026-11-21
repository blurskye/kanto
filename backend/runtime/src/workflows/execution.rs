//! Bounded JavaScript callbacks coordinate the ordinary child owner.
//! Script variables retain intermediate values; only final output reaches the lead.
use crate::runs::{context::AdmittedRunRequest, coordinator::RunContext};

use {
    anyhow::ensure,
    kanto_contracts::runs::AgentEvent,
    serde::Deserialize,
    serde_json::{json, Value},
    std::sync::Mutex,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AgentSpec {
    agent_id: String,
    prompt: String,
    schema: Option<Value>,
    label: Option<String>,
    isolation: Option<String>,
}

fn validate_spec(spec: &AgentSpec) -> anyhow::Result<()> {
    ensure!(
        !spec.agent_id.is_empty()
            && spec.agent_id.len() <= 256
            && !spec.prompt.trim().is_empty()
            && spec.prompt.len() <= 48 * 1024,
        "agent requires agent_id and a prompt of 1–49152 bytes."
    );
    ensure!(
        spec.label
            .as_ref()
            .is_none_or(|s| !s.is_empty() && s.len() <= 256),
        "Agent label must contain 1–256 bytes."
    );
    ensure!(
        spec.isolation.as_deref().is_none_or(|s| s == "worktree"),
        "isolation must be worktree or omitted."
    );
    if let Some(schema) = &spec.schema {
        ensure!(
            serde_json::to_vec(schema)?.len() <= 16 * 1024,
            "Worker schema exceeds 16 KiB."
        );
        jsonschema::validator_for(schema).map_err(|_| {
            anyhow::anyhow!("Worker schema is invalid or requires unsupported external references.")
        })?;
    }
    Ok(())
}

pub(crate) async fn run(
    context: &RunContext<'_>,
    request: &AdmittedRunRequest,
    run: &str,
    depth: i64,
) -> anyhow::Result<String> {
    use futures_util::future::join_all;
    let capture = request
        .workflow
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("Workflow capture is missing."))?;
    super::runs::validate_args(&capture.args)?;
    super::validate(&capture.definition)?;
    let limits =
        crate::storage::db::queries::tasks::accepted_work_limits(context.database, run).await?;
    ensure!(
        limits.worker_limit == capture.worker_limit,
        "Captured workflow worker cap differs from its accepted ledger."
    );
    let remaining = limits
        .deadline
        .saturating_sub(crate::storage::unix_timestamp()? as i64);
    ensure!(remaining > 0, "Workflow deadline expired.");
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(remaining as u64);
    let phase = Mutex::new(None::<String>);
    let workers = Mutex::new(0_usize);
    let names = ["agent", "agents", "parallel", "phase", "log"].map(String::from);
    let result = crate::codemode::run_values(&capture.definition.code, &names,
        vec![("args".into(), capture.args.clone())], deadline,
        |name, arguments| {
            let current_phase = &phase;
            let workers = &workers;
            async move {
                check_dispatch(context, request, run).await?;
                let phase = current_phase.lock().map_err(|_| anyhow::anyhow!("Workflow state unavailable."))?.clone();
                let call_id = crate::runs::service::new_run_id();
                let presentation = serde_json::to_string(&kanto_contracts::tools::ToolPresentation {
                    title: format!("Workflow · {name}"), arguments: arguments.clone(), ..Default::default()
                })?;
                crate::runs::events::append_event(context.database, run, &AgentEvent::ToolStarted {
                    call_id: call_id.clone(), name: format!("workflow_{name}"), target: phase.clone(), presentation_json: Some(presentation.clone())
                }).await.map_err(|_| crate::codemode::Unsettled)?;
                let result: anyhow::Result<Value> = async {
                    match name.as_str() {
                        "phase" | "log" => {
                            crate::tasks::limits::reserve_tool(context.database, run).await?;
                            let key = if name == "phase" { "title" } else { "message" };
                            let object = arguments.as_object().ok_or_else(|| anyhow::anyhow!("Expected keyword arguments."))?;
                            ensure!(object.len() == 1, "Use exactly {key}=text.");
                            let text = object.get(key).and_then(Value::as_str).filter(|s| !s.trim().is_empty())
                                .ok_or_else(|| anyhow::anyhow!("Use {key}=text."))?;
                            ensure!(text.len() <= if name == "phase" { 256 } else { 4096 }, "Workflow progress message is too long.");
                            if name == "phase" { *current_phase.lock().map_err(|_| anyhow::anyhow!("Workflow state unavailable."))? = Some(text.into()); }
                            Ok(Value::Null)
                        }
                        "agent" | "agents" | "parallel" => {
                            let single = name == "agent";
                            let specs: Vec<AgentSpec> = if single { vec![serde_json::from_value(arguments.clone())?] }
                            else {
                                let key = if name == "agents" { "specs" } else { "jobs" };
                                let object = arguments.as_object().ok_or_else(|| anyhow::anyhow!("Expected keyword arguments."))?;
                                ensure!(object.len() == 1, "Use {key}=[agent specifications].");
                                serde_json::from_value(object.get(key).cloned().ok_or_else(|| anyhow::anyhow!("Missing {key}."))?)?
                            };
                            // A safety ceiling bounds allocation. Concurrency comes only
                            // from the accepted ledger, never an invented default.
                            ensure!(specs.len() <= 64
                                && capture.worker_limit.is_none_or(|limit| specs.len() as i64 <= limit),
                                "Use a batch within accepted parallel_workers and the 64-job resource ceiling.");
                            for spec in &specs { validate_spec(spec)?; }
                            count_workers(&mut *workers.lock().map_err(|_| anyhow::anyhow!("Workflow state unavailable."))?, specs.len())?;
                            // All futures settle, even if one admission or worker fails.
                            // Input order is retained; errors are data, never retries.
                            let settled = join_all(specs.iter().map(|spec| async {
                                check_dispatch(context, request, run).await?;
                                let prompt = if let Some(schema) = &spec.schema {
                                    format!("{}\n\nReturn only a JSON value matching this schema (no Markdown fences):\n{}", spec.prompt, schema)
                                } else { spec.prompt.clone() };
                                let mut value = super::workers::workflow_worker(context, run, request.chat_id, depth,
                                    &spec.agent_id, &prompt, spec.isolation.is_some(), spec.label.as_deref(), phase.as_deref()).await?;
                                value["label"] = json!(spec.label);
                                let converted: anyhow::Result<Value> = async {
                                    if value["ok"] != true { return Ok(Value::Null); }
                                    let output = value["output"].as_str().unwrap_or_default();
                                    ensure!(output.len() <= 128 * 1024, "Worker output exceeded 128 KiB; inspect its canonical run.");
                                    if let Some(schema) = &spec.schema {
                                        let id = value["run_id"].as_str().unwrap_or_default();
                                        let answer = crate::storage::db::queries::workflows::worker_answer(context.database, id).await?
                                            .ok_or_else(|| anyhow::anyhow!("Worker answer is unavailable."))?;
                                        let structured: Value = serde_json::from_str(&answer)?;
                                        ensure!(jsonschema::validator_for(schema)?.is_valid(&structured), "Worker output did not match schema; retained without retry.");
                                        Ok(structured)
                                    } else { Ok(Value::String(output.into())) }
                                }.await;
                                match converted {
                                    Ok(result) => value["result"] = result,
                                    Err(error) => {
                                        value["ok"] = json!(false);
                                        value["error"] = json!(error.to_string());
                                        value["result"] = Value::Null;
                                        // The canonical child keeps the full text. Never
                                        // send an oversized value into the interpreter.
                                        if value["output"].as_str().is_some_and(|s| s.len() > 128 * 1024) { value["output"] = Value::Null; }
                                    }
                                }
                                anyhow::Ok(value)
                            })).await;
                            if settled.iter().any(|result| result.as_ref().is_err_and(|error| error.is::<crate::codemode::Unsettled>() || error.is::<super::UnsettledWorker>())) {
                                return Err(crate::codemode::Unsettled.into());
                            }
                            let values = settled.into_iter().zip(&specs).map(|(result, spec)| result.unwrap_or_else(|error|
                                json!({"run_id":null,"agent_id":spec.agent_id,"label":spec.label,"status":null,
                                    "admitted":false,"ok":false,"error":error.to_string(),"result":null,"output":null}))).collect::<Vec<_>>();
                            let value = if single { values.into_iter().next().expect("one specification") } else { Value::Array(values) };
                            ensure!(serde_json::to_vec(&value)?.len() <= 1024 * 1024, "Workflow batch result exceeds 1 MiB; child results are retained.");
                            Ok(value)
                        }
                        _ => anyhow::bail!("Unknown workflow function."),
                    }
                }.await;
                let outcome = match &result {
                    Ok(_) => kanto_contracts::runs::ToolOutcome::Success,
                    Err(error) if error.is::<crate::codemode::Unsettled>() || error.is::<super::UnsettledWorker>() => kanto_contracts::runs::ToolOutcome::Unknown,
                    Err(_) => kanto_contracts::runs::ToolOutcome::Failure,
                };
                let (ok, output) = match &result {
                    Ok(value) => (true, serde_json::to_string(value)?),
                    Err(error) => (false, error.to_string()),
                };
                crate::runs::events::append_event(context.database, run, &AgentEvent::ToolResult {
                    call_id, name: format!("workflow_{name}"), target: phase, presentation_json: Some(presentation), output, ok,
                    outcome: Some(outcome), duration_ms: None,
                }).await.map_err(|_| crate::codemode::Unsettled)?;
                result
            }
        }, crate::runs::cancellation::wait_for_cancellation(context.database, run, &context.handles.lifecycle), true).await;
    // Preserve typed cancellation/shutdown across the script's bounded text error.
    crate::runs::cancellation::ensure_not_cancelled(
        context.database,
        run,
        &context.handles.lifecycle,
    )
    .await?;
    let output = result?;
    let output = serde_json::to_string(&json!({"result":output.result,"stdout":output.stdout}))?;
    super::runs::settle_owned(context, run).await?;
    crate::storage::db::queries::workflows::finish_script(
        context.database,
        run,
        request.chat_id,
        &output,
    )
    .await?;
    Ok(output)
}

fn count_workers(used: &mut usize, batch: usize) -> anyhow::Result<()> {
    ensure!(
        batch <= crate::codemode::MAX_CALLS.saturating_sub(*used),
        "Workflow worker limit reached (512 total workers); completed work was retained."
    );
    *used += batch;
    Ok(())
}

#[cfg(test)]
#[test]
fn batches_share_the_total_worker_limit() {
    let mut used = 0;
    for _ in 0..8 {
        count_workers(&mut used, 64).unwrap();
    }
    assert_eq!(used, 512);
    assert!(count_workers(&mut used, 64).is_err());
    assert!(count_workers(&mut used, 1).is_err());
    assert_eq!(used, 512);
}

#[cfg(all(test, target_os = "linux"))]
tokio::task_local! {
    pub(super) static PAUSED_DISPATCH: std::sync::Arc<tokio::sync::Notify>;
}

/// Gates each new worker dispatch. A paused script waits here, while cancellation,
/// authority and the accepted limits (the shared deadline included) still end the
/// wait. The launcher reuses this gate before retrying a paused child admission.
pub(crate) async fn check_dispatch(
    context: &RunContext<'_>,
    request: &AdmittedRunRequest,
    run: &str,
) -> anyhow::Result<()> {
    loop {
        let changed = super::CHANGED.notified();
        tokio::pin!(changed);
        changed.as_mut().enable();
        crate::runs::cancellation::ensure_not_cancelled(
            context.database,
            run,
            &context.handles.lifecycle,
        )
        .await?;
        crate::runs::service::require_current_authority(context.database, run).await?;
        crate::policy::access::require_bound(context.database, request, run, request.chat_id)
            .await?;
        crate::storage::db::queries::tasks::require_dispatch(context.database, run).await?;
        if !crate::storage::db::queries::workflows::run_paused(context.database, run).await? {
            return Ok(());
        }
        #[cfg(all(test, target_os = "linux"))]
        let _ = PAUSED_DISPATCH.try_with(|observed| observed.notify_one());
        // The timeout also rechecks cancellation, permissions and the deadline.
        tokio::select! {
            _ = changed => {},
            _ = tokio::time::sleep(std::time::Duration::from_millis(75)) => {},
        }
    }
}

//! JavaScript uses the ordinary tool executor, hooks and durable inner events.
tokio::task_local! { static INNER: (); }
pub(crate) fn inner() -> bool {
    INNER.try_with(|_| ()).is_ok()
}
#[cfg(test)]
mod tests;
use crate::credentials::store::CredentialStore;
use crate::resources::RuntimeHandles;
use crate::runs::context::AdmittedRunRequest;
use crate::storage::db::Database;
use crate::tools::dispatch::authorize;
use crate::tools::presentation::{failed, missing};
use anyhow::ensure;
use kanto_contracts::configuration::Codemode;
use kanto_contracts::providers::wire::{ToolCall, ToolDefinition};
use kanto_contracts::runs::AgentEvent;
use kanto_contracts::tools::ProjectToolResult;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};

#[derive(Serialize, Deserialize)]
struct Audit {
    version: u8,
    code: String,
    timeout_seconds: u64,
    model: Value,
    calls: Vec<Value>,
}
// Terminal/cancelled/missing runs cannot start new host operations. This monitor
// is only raced against interpreter work and explicitly droppable read tools.
async fn wait_for_stop(
    database: &Database,
    run_id: &str,
    deadline: &crate::codemode::Deadline,
) -> anyhow::Result<()> {
    loop {
        if deadline.expired()
            || crate::runs::lifecycle::status(database, run_id).await?
                != Some(kanto_contracts::runs::RunLifecycleState::Running)
        {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn script_authority(
    deadline: impl Into<crate::codemode::Deadline>,
) -> crate::projects::effect::LiveAuthority {
    let deadline = deadline.into();
    let inherited = crate::tools::dispatch::current_effect_authority();
    std::sync::Arc::new(move || {
        let inherited = inherited.clone();
        let deadline = deadline.clone();
        Box::pin(async move {
            if let Some(check) = inherited {
                check().await?;
            }
            ensure!(
                !deadline.expired(),
                "Script deadline expired; no new operation started."
            );
            Ok(())
        })
    })
}

pub async fn execute(
    database: &Database,
    data_dir: &Path,
    credential_store: &CredentialStore,
    credentials: &crate::credentials::CredentialCustody,
    handles: &RuntimeHandles,
    request: &AdmittedRunRequest,
    chat_id: i64,
    run_id: &str,
    depth: i64,
    call: &ToolCall,
    budget: &AtomicUsize,
    declared: &[ToolDefinition],
) -> ProjectToolResult {
    if let Err(error) = authorize(database, request, chat_id).await {
        return failed(error.to_string());
    }
    if crate::tools::codemode::scripting(request) == Codemode::Off {
        return failed("Scripting is off or unavailable for this run.");
    }
    if let Err(error) =
        crate::policy::access::require_bound(database, request, run_id, chat_id).await
    {
        return failed(error.to_string());
    }
    if let Err(error) = crate::tools::dispatch::late_effect_authority(
        database, handles, request, run_id, chat_id, call,
    )()
    .await
    {
        return crate::tools::presentation::failed_with_error(error);
    }
    let Some(args) = call.arguments.as_object() else {
        return failed("Script arguments must be an object.");
    };
    let Some(code) = args.get("code").and_then(Value::as_str) else {
        return missing("code");
    };
    if args
        .keys()
        .any(|key| key != "code" && key != "timeout_seconds")
        || code.is_empty()
        || code.len() > crate::codemode::MAX_CODE
    {
        return failed("JavaScript accepts code (1–131072 bytes) and optional timeout_seconds.");
    }
    let timeout = match args.get("timeout_seconds") {
        None => 1200,
        Some(value) => match value.as_u64().filter(|v| *v > 0) {
            Some(v) => v,
            None => return failed("timeout_seconds must be a positive integer."),
        },
    };
    let Some(deadline) = tokio::time::Instant::now().checked_add(Duration::from_secs(timeout))
    else {
        return failed("The requested timeout cannot be represented by this machine's clock.");
    };
    let deadline = crate::codemode::Deadline::from(deadline);
    // Scripts discover tools with tools.search. Each call keeps normal access checks.
    let mut callable = declared.to_vec();
    match crate::tools::registry::declared_tools(
        database,
        credentials,
        &handles.provider_operations,
        request,
    )
    .await
    {
        Ok(set) => callable.extend(
            set.callable()
                .into_iter()
                .filter(|tool| !declared.iter().any(|t| t.name == tool.name)),
        ),
        Err(error) => return failed(error.to_string()),
    }
    // A command can create a job after this catalog is built.
    for tool in crate::tools::registry::job_tools(request) {
        if !callable.iter().any(|existing| existing.name == tool.name) {
            callable.push(tool);
        }
    }
    let allowed: Vec<String> = callable
        .iter()
        .filter(|t| t.name != "exec")
        .map(|t| t.name.clone())
        .collect();
    let audit = Mutex::new(Vec::new());
    let result = crate::codemode::run(code, &allowed, deadline.clone(), |name, arguments| {
        let deadline = deadline.clone();
        let audit = &audit;
        let callable = &callable;
        async move {
            let index = budget.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| (n < 2048).then(|| n + 1))
                .map_err(|_| anyhow::anyhow!("Script run budget exhausted (2048 tool calls)"))?;
            ensure!(name != "exec" && callable.iter().any(|t| t.name == name), "Tool not available: {name}");
            ensure!(!deadline.expired(), "Script deadline expired; no new operation started.");
            ensure!(crate::runs::lifecycle::status(database, run_id).await? == Some(kanto_contracts::runs::RunLifecycleState::Running), "Script run stopped; no new operation started.");
            let nested = ToolCall {id:format!("{}:js:{index}", call.id), name, arguments};
            let hooks = crate::hooks::native::captured(database, handles, request, run_id).await?;
            let permit = crate::tools::invocation::before_tool_permit(hooks.as_ref(), run_id, &nested).await?;
            authorize(database, request, chat_id).await?;
            let mut presentation = crate::tools::presentation::for_request(&nested, request).await;
            presentation.parent_call_id = Some(call.id.clone());
            presentation.script_method = crate::tools::namespaces::script_name(&nested.name);
            let target = presentation.target.clone();
            let event = AgentEvent::ToolStarted {call_id:nested.id.clone(),name:nested.name.clone(),target:target.clone(),presentation_json:Some(serde_json::to_string(&presentation)?)};
            crate::runs::events::append_event(database, run_id, &event).await?;
            let started = Instant::now();
            // Recheck after preview/persistence awaits, before a new effect starts.
            let stopped = deadline.expired() || crate::runs::lifecycle::status(database, run_id).await? != Some(kanto_contracts::runs::RunLifecycleState::Running);
            // Same executor, authority, argument validation and effect policy.
            let site = crate::tools::invocation::ToolSite {
                database, data_dir, credential_store, credentials, handles, request, run_id, depth,
                script_calls: budget, declared: callable,
                web_fetch_addresses: crate::tools::web_fetch::public_only,
                tool_run: crate::tools::invocation::current_tool_run().unwrap_or(crate::tools::invocation::ToolRun {
                    model_turn: None, caller: None, dispatched: false,
                }),
            };
            let result = if stopped { failed("Run stopped before this operation started.") } else { match INNER.scope((), crate::tools::dispatch::scope_effect(script_authority(deadline.clone()), crate::tools::invocation::run_settled_with_stop(&site, &nested, permit, true,
                wait_for_stop(database, run_id, &deadline)))).await? {
                crate::execution::ToolCompletion::Settled(result) => result,
                crate::execution::ToolCompletion::Cancelled => failed("Read cancelled or timed out; no result was returned."),
            } };
            let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            // Events retain the normal bounded tool presentation and output even
            // when a later script instruction fails. Outer history keeps a small
            // call index plus the selected final result, not every raw read.
            let output = if result.output.len() <= 1024 * 1024 { result.output.clone() } else {
                format!("Tool returned {} bytes; output exceeded the 1 MiB script boundary and was not passed to the program. The tool's actual outcome was {}.",result.output.len(),if result.ok {"successful"} else {"failed"})
            };
            let oversized = result.output.len() > 1024 * 1024;
            crate::tools::invocation::finish_presentation(database, credentials, request, run_id, &nested, &mut presentation, &result, duration_ms).await?;
            let target = presentation.target.clone();
            // Nested calls have no matching provider tool-call row. The shared writer
            // keeps their full inspection result without adding unmatched provider replay.
            let persisted = crate::runs::events::record_tool_result(database, run_id, chat_id, &nested, &result, &result.output, &presentation, crate::tools::invocation::outcome(request, &nested, &result), duration_ms).await;
            let arguments = serde_json::to_string(&presentation.arguments)?;
            audit.lock().map_err(|_| anyhow::anyhow!("Script history unavailable"))?.push(json!({
                "call_id":nested.id,"name":nested.name,"method":presentation.script_method,"target":target,"ok":result.ok,"duration_ms":duration_ms,
                "outcome":crate::tools::invocation::outcome(request, &nested, &result),
                "arguments_preview":arguments.chars().take(1024).collect::<String>(),"arguments_omitted":arguments.chars().count()>1024,
                "output_preview":output.chars().take(2048).collect::<String>(),"output_omitted":oversized || output.chars().count()>2048,
                "output_bytes":result.output.len(),"event_recorded":persisted.is_ok(),"details":"Full available output is in the chat transcript and durable run tool event when event_recorded is true."
            }));
            persisted.map_err(|_| crate::codemode::Unsettled)?;
            if !crate::tools::invocation::is_project_effect(&nested) {
                if let Some(hooks) = &hooks {
                    if hooks.observe(crate::hooks::native::after_tool_event(run_id, &nested, crate::tools::invocation::outcome(request, &nested, &result))).await.is_err() {
                        tracing::warn!(run_id, "After-tool observation is unconfirmed; original tool result remains committed.");
                    }
                }
            }
            ensure!(!oversized, "{output}");
            ensure!(result.ok, "{output}");
            Ok(output)
        }
    }, wait_for_stop(database, run_id, &deadline)).await;
    let calls = match audit.into_inner() {
        Ok(calls) => calls,
        Err(_) => return failed("Script history unavailable."),
    };
    let failed_calls = calls.iter().filter(|v| v["ok"] == false).count();
    let (ok, model) = match result {
        Ok(output) => (
            true,
            json!({"text":crate::codemode::text(output),"host_calls":calls.len(),"failed_calls":failed_calls}),
        ),
        Err(error) => (
            false,
            json!({"error":format!("{error:#}").chars().take(4096).collect::<String>(),"host_calls":calls.len(),"failed_calls":failed_calls,"completed_work_retained":true}),
        ),
    };
    match serde_json::to_string(&Audit {
        version: 1,
        code: code.into(),
        timeout_seconds: timeout,
        model,
        calls,
    }) {
        Ok(output) => ProjectToolResult {
            ok,
            output,
            sources: None,
            project_details: None,
        },
        Err(_) => failed("Script history could not be serialized."),
    }
}

//! Normal Kanto tool surface; execution remains with task/run owners.
use crate::{
    runs::{context::AdmittedRunRequest, coordinator::RunContext},
    tools::presentation::{failed, ok},
};
use kanto_contracts::{
    providers::wire::{ToolCall, ToolDefinition},
    tools::ProjectToolResult,
};
use serde::Deserialize;
use serde_json::{json, Value};

pub(crate) fn definitions() -> Vec<ToolDefinition> {
    let reference = json!({"type":"object","properties":{"id":{"type":"string","maxLength":128},"revision":{"type":"integer","minimum":1}},"required":["id","revision"],"additionalProperties":false});
    vec![
        crate::tools::registry::tool("list_workflows", "List saved orchestration scripts. Use load_workflow to inspect an exact version before running or editing it.", json!({"type":"object","properties":{"after":{"type":"string"}},"additionalProperties":false})),
        crate::tools::registry::tool("load_workflow", "Read a saved JavaScript workflow version. Saving and loading never starts workers.", json!({"type":"object","properties":{"reference":reference},"required":["reference"],"additionalProperties":false})),
        crate::tools::registry::tool("save_workflow", "Save a reusable JavaScript subagent workflow. Use await agent({agent_id, prompt, schema?, label?, isolation:'worktree'}), await agents({specs:[...]}) or await parallel({jobs:[...]}), await phase({title}), await log({message}), and global args. Worker calls return objects with run_id, ok, result, output and error. The final expression is the consolidated result. No imports, files, shell, network or provider access from the script. Intermediate results stay in script variables. Saving is revision-checked: expected_revision=0 creates; edits use the revision read. After a lost reply, load the saved version before editing again.", json!({"type":"object","properties":{
            "id":{"type":"string","maxLength":128},"expected_revision":{"type":"integer","minimum":0},
            "definition":{"type":"object","properties":{"title":{"type":"string","maxLength":256},"description":{"type":"string","maxLength":8192},"code":{"type":"string","maxLength":131072}},"required":["title","description","code"],"additionalProperties":false}
        },"required":["id","expected_revision","definition"],"additionalProperties":false})),
        crate::tools::registry::tool("start_workflow", "Start an exact saved JavaScript workflow in the background and return an ordinary worker handle. Launch from an ordinary chat or task root; the script and all workers share that root's original accepted model/tool/deadline budget and authority. Any accepted worker cap also applies. Resource ceilings are 64 workers/batch and 512 script callbacks; workers share the accepted task budget. Worker dictionaries include nested reports and reports_omitted; only the final consolidated script result reports back automatically, even after your turn ends. Use subagent_list and subagent_stop to inspect and stop, including owned background commands. Nested scripts, steering and replay are unsupported. Users can pause new workers, resume or stop the workflow. Connector sender-scoped launch is unavailable.", json!({"type":"object","properties":{"reference":reference,"args":{"type":"object"}},"required":["reference","args"],"additionalProperties":false})),
    ]
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Load {
    reference: kanto_contracts::workflows::Reference,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct List {
    after: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Start {
    reference: kanto_contracts::workflows::Reference,
    args: Value,
}

pub(crate) async fn execute(
    context: &RunContext<'_>,
    request: &AdmittedRunRequest,
    run: &str,
    call: &ToolCall,
) -> ProjectToolResult {
    let result: anyhow::Result<String> = async {
        crate::runs::service::require_current_authority(context.database, run).await?;
        let principal_id = request
            .execution_principal
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("Workflow caller unavailable."))?;
        let role = crate::identity::IdentityService::new(context.database.clone())
            .user_role(principal_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Workflow caller unavailable."))?;
        let principal = crate::identity::Principal::verified(principal_id.into(), role);
        match call.name.as_str() {
            "list_workflows" => {
                let input: List = serde_json::from_value(call.arguments.clone())?;
                Ok(serde_json::to_string(
                    &super::list(context.database, &principal, input.after).await?,
                )?)
            }
            "load_workflow" => {
                let input: Load = serde_json::from_value(call.arguments.clone())?;
                Ok(serde_json::to_string(
                    &super::load(context.database, &principal, input.reference).await?,
                )?)
            }
            "save_workflow" => {
                let input = serde_json::from_value(call.arguments.clone())?;
                Ok(serde_json::to_string(
                    &super::save(context.database, &principal, input).await?,
                )?)
            }
            "start_workflow" => {
                let input: Start = serde_json::from_value(call.arguments.clone())?;
                super::launch_from_tool(context, run, input.reference, input.args).await
            }
            _ => anyhow::bail!("Unknown workflow tool."),
        }
    }
    .await;
    match result {
        Ok(output) => ok(output),
        Err(error) => failed(error.to_string()),
    }
}

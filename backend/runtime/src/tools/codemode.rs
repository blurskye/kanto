//! Codemode: the `exec` tool runs JavaScript on QuickJS and calls the run's tools.
//! This module owns the setting, what the model is offered, and the `exec` executor.
mod exec;
pub use exec::execute;
pub(crate) use exec::inner;

use kanto_contracts::providers::wire::ToolDefinition;

pub fn scripting(
    request: &crate::runs::context::AdmittedRunRequest,
) -> kanto_contracts::configuration::Codemode {
    use kanto_contracts::configuration::Codemode;
    // Planning keeps its short list of direct tools; exec is not one of them.
    if request.memory_worker || request.mode == kanto_contracts::runs::AgentRunMode::Plan {
        return Codemode::Off;
    }
    request
        .configuration
        .as_ref()
        .map_or(Codemode::Off, |c| c.preferences.codemode)
}

pub fn expose(
    request: &crate::runs::context::AdmittedRunRequest,
    mut tools: Vec<ToolDefinition>,
) -> Vec<ToolDefinition> {
    use kanto_contracts::configuration::Codemode;
    let mode = scripting(request);
    if mode == Codemode::Off {
        return tools;
    }
    if mode == Codemode::Only {
        tools.clear();
    }
    let description = format!("Run JavaScript with QuickJS.\n{}\nEach call starts fresh; keep what you need in files or in the call's output.\nTop-level await works; use Promise.all for parallel tool calls.\nPass an options object with the tool's JSON parameter names; a string fills its primary parameter.\nResults are text; errors throw. Console output and the final expression are returned (30000 characters).\nUse tools.search for more tools and arguments; only host tools can access the machine. Memory is limited to 256 MB; CPU budget is 60 seconds excluding waits.", super::namespaces::prompt(request.bot_id.is_some()));
    tools.push(super::registry::tool("exec", &description, serde_json::json!({
        "type":"object", "properties":{
            "code":{"type":"string","minLength":1,"maxLength":crate::codemode::MAX_CODE},
            "timeout_seconds":{"type":"integer","minimum":1,"default":1200,"description":"Overall deadline including host tools, in seconds."}
        },"required":["code"],"additionalProperties":false
    })));
    tools
}

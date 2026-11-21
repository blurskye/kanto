//! Tool presentation: display metadata only. Nothing here decides execution
//! permissions or cancellation.
#[cfg(test)]
mod tests;
use kanto_contracts::providers::wire::ToolCall;
use kanto_contracts::tools::{ProjectToolResult, ToolPresentation, ToolPresentationKind};
use serde_json::{json, Value};

pub(crate) async fn for_installed(
    call: &ToolCall,
    installed: &[crate::tools::installed::BoundInstalledTool],
) -> ToolPresentation {
    let mut view = presentation(call).await;
    if let Some(binding) = installed
        .iter()
        .find(|tool| tool.definition().name == call.name)
    {
        if !binding.source().is_empty() {
            view.title = binding.source().to_owned();
        }
    }
    view
}

pub(crate) async fn for_request(
    call: &ToolCall,
    request: &crate::runs::context::AdmittedRunRequest,
) -> ToolPresentation {
    let mut view = for_installed(call, &request.installed_tools).await;
    if let Some(tool) = crate::tools::exported::bound_presentation(request, &call.name) {
        view.title = tool.label;
        view.kind = tool.presentation;
        view.search_query = (view.kind == ToolPresentationKind::Search)
            .then(|| {
                call.arguments
                    .get("search_query")
                    .or_else(|| call.arguments.get("query"))
                    .and_then(Value::as_str)
                    .filter(|text| text.len() <= 256 * 1024)
                    .map(str::to_owned)
            })
            .flatten();
    }
    view
}

pub async fn presentation(call: &ToolCall) -> ToolPresentation {
    const MAX_DIFF_PREVIEW_BYTES: usize = 256 * 1024;

    let (kind, title) = match call.name.as_str() {
        "list_files" | "glob" | "list_projects" | "project_list" => {
            (ToolPresentationKind::List, "List".to_owned())
        }
        "grep" => (ToolPresentationKind::Search, "Search files".to_owned()),
        "web_search" => (ToolPresentationKind::Search, "Search web".to_owned()),
        "web_fetch" => (ToolPresentationKind::Fetch, "Fetch page".to_owned()),
        "generate_media" if crate::tools::generate_media::only_lists(&call.arguments) => {
            (ToolPresentationKind::Other, "List media models".to_owned())
        }
        "generate_media" => (ToolPresentationKind::Other, "Generate media".to_owned()),
        "file_read" | "read_attachment" => (ToolPresentationKind::Read, "Read".to_owned()),
        "file_patch" => (ToolPresentationKind::Edit, "Edit files".to_owned()),
        "file_write" => (ToolPresentationKind::Write, "Write".to_owned()),
        "lsp" => (ToolPresentationKind::Other, "Language server".to_owned()),
        "command_run" => (ToolPresentationKind::Command, "Run command".to_owned()),
        "exec" => (ToolPresentationKind::Command, "Run code".to_owned()),
        "command_output" => (
            ToolPresentationKind::Command,
            "Background output".to_owned(),
        ),
        "command_list" => (
            ToolPresentationKind::Command,
            "Background commands".to_owned(),
        ),
        "command_stop" => (
            ToolPresentationKind::Command,
            "Stop background command".to_owned(),
        ),
        "todo_write" | "todo_list" => (ToolPresentationKind::Todo, "Todo list".to_owned()),
        "propose_plan" => (ToolPresentationKind::Other, "Plan".to_owned()),
        "ask_user" => (ToolPresentationKind::Other, "Ask user".to_owned()),
        "show" => (ToolPresentationKind::Other, "Show".to_owned()),
        "memory" | "ask_memory" | "tell_memory" => {
            (ToolPresentationKind::Memory, "Memory".to_owned())
        }
        "subagent_start" | "subagent_list" | "subagent_message" | "subagent_stop" => {
            (ToolPresentationKind::Delegate, "Delegate".to_owned())
        }
        "browser" => (
            ToolPresentationKind::Other,
            crate::browser::tools::presentation(&call.arguments).0,
        ),
        _ => crate::tools::exported::presentation(&call.name)
            .await
            .map(|(label, kind)| (kind, label))
            .unwrap_or_else(|| (ToolPresentationKind::Other, display_tool_name(&call.name))),
    };
    let target = tool_target(call);
    let mut presentation = ToolPresentation {
        version: 1,
        parent_call_id: None,
        script_method: None,
        kind,
        title,
        target,
        arguments: presentation_arguments(&call.arguments),
        before: None,
        after: None,
        preview_omitted: None,
        duration_ms: None,
        sources: None,
        search_query: (kind == ToolPresentationKind::Search)
            .then(|| {
                call.arguments
                    .get("query")
                    .and_then(Value::as_str)
                    .filter(|text| text.len() <= 256 * 1024)
                    .map(str::to_owned)
            })
            .flatten(),
        project_details: None,
        question: None,
        bot_asks: Vec::new(),
        piece: None,
    };
    if call.name == "show" {
        // The checked piece is what reloads and redraws; a bad call keeps the generic row.
        if let Ok(piece) = crate::tools::show::parse(&call.arguments) {
            presentation.title = piece.title().into();
            presentation.piece = Some(piece);
            // The piece is the display; repeating it as arguments would double the row.
            presentation.arguments = json!({});
        }
    }
    if call.name == "propose_plan" {
        // The plan body survives reload for review; the tool result stays a short ack.
        if let Some(plan) = plan_markdown(&call.arguments) {
            if plan.len() <= MAX_DIFF_PREVIEW_BYTES {
                presentation.after = Some(plan);
            }
        }
    }
    presentation
}

pub fn outcome(result: &ProjectToolResult) -> kanto_contracts::runs::ToolOutcome {
    use kanto_contracts::{
        runs::ToolOutcome,
        tools::project::{CommandStatus, ProjectToolDetails},
    };

    if result.project_details == Some(ProjectToolDetails::BlockedByRule) {
        return ToolOutcome::BlockedByRule;
    }
    if matches!(
        result.project_details,
        Some(ProjectToolDetails::UnknownOutcome)
    ) {
        return ToolOutcome::Unknown;
    }
    if result.ok {
        return ToolOutcome::Success;
    }
    match &result.project_details {
        Some(ProjectToolDetails::Command(command))
            if command.status == CommandStatus::Exited
                && command.exit_code.is_some_and(|code| code != 0)
                && command.cleanup_confirmed =>
        {
            ToolOutcome::CommandExitNonzero
        }
        _ => ToolOutcome::Failure,
    }
}

pub fn complete_presentation(presentation: &mut ToolPresentation, result: &ProjectToolResult) {
    presentation.sources = result.sources.clone();
    presentation.project_details = result.project_details.clone();
    if presentation.kind == ToolPresentationKind::Edit {
        if let Some(kanto_contracts::tools::project::ProjectToolDetails::FileEdits {
            files,
            omitted_files,
        }) = &result.project_details
        {
            presentation.target = Some(match (files.as_slice(), omitted_files) {
                ([one], 0) => one.path.clone(),
                _ => format!("{} files", files.len() + omitted_files),
            });
        }
    }
}

pub fn plan_markdown(arguments: &Value) -> Option<String> {
    let objective = arguments
        .get("objective")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())?;
    let steps = arguments
        .get("steps")
        .and_then(Value::as_array)
        .filter(|steps| !steps.is_empty())?;
    let mut plan = format!("## Objective\n{objective}\n\n## Steps\n");
    let mut actions = 0;
    for (index, step) in steps.iter().enumerate() {
        let action = step
            .get("action")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if action.is_empty() {
            continue;
        }
        actions += 1;
        plan.push_str(&format!("{}. {action}\n", index + 1));
        let files = step
            .get("files")
            .and_then(Value::as_array)
            .map(|files| files.iter().filter_map(Value::as_str).collect::<Vec<_>>())
            .unwrap_or_default();
        if !files.is_empty() {
            plan.push_str(&format!("   - Files: {}\n", files.join(", ")));
        }
        if let Some(verification) = step
            .get("verification")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            plan.push_str(&format!("   - Verify: {verification}\n"));
        }
    }
    if let Some(risks) = arguments
        .get("risks")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        plan.push_str(&format!("\n## Risks / open decisions\n{risks}\n"));
    }
    (actions > 0 && plan.len() <= 256 * 1024).then_some(plan)
}

pub fn presentation_arguments(arguments: &Value) -> Value {
    const MAX_ARGUMENT_BYTES: usize = 16 * 1024;
    if serde_json::to_vec(arguments).map_or(usize::MAX, |value| value.len()) <= MAX_ARGUMENT_BYTES {
        return arguments.clone();
    }
    let Some(arguments) = arguments.as_object() else {
        return Value::String("Arguments omitted because they exceed 16 KB.".into());
    };
    Value::Object(
        arguments
            .iter()
            .map(|(key, value)| {
                let summary = match value {
                    Value::String(value) => Value::String(format!("<{} bytes>", value.len())),
                    Value::Array(value) => Value::String(format!("<{} items>", value.len())),
                    Value::Object(value) => Value::String(format!("<{} fields>", value.len())),
                    value => value.clone(),
                };
                (key.clone(), summary)
            })
            .collect(),
    )
}

pub fn display_tool_name(name: &str) -> String {
    let name = name.rsplit("__").next().unwrap_or(name);
    let mut words = name.replace(['_', '-'], " ");
    if let Some(first) = words.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    words
}

pub fn tool_target(call: &ToolCall) -> Option<String> {
    if call.name == "browser" {
        return crate::browser::tools::presentation(&call.arguments).1;
    }
    if matches!(call.name.as_str(), "file_read" | "file_write") {
        // File operations preserve the actual path, including valid filename spaces.
        return call.arguments["path"].as_str().map(str::to_owned);
    }
    if matches!(call.name.as_str(), "glob" | "grep") {
        return call.arguments["pattern"].as_str().map(str::to_owned);
    }
    if call.name == "file_patch" {
        let ops = crate::projects::edits::patch::parse(call.arguments["patch"].as_str()?).ok()?;
        return Some(match ops.as_slice() {
            [one] => one.path().to_owned(),
            many => format!("{} files", many.len()),
        });
    }
    if call.name == "exec" {
        return call.arguments["code"]
            .as_str()?
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(|line| line.chars().take(80).collect());
    }
    if call.name == "command_run" {
        return call.arguments["command"].as_str().map(|command| {
            let mut chars = command.chars();
            let mut label: String = chars.by_ref().take(160).collect();
            if chars.next().is_some() {
                label.push('…');
            }
            label
        });
    }
    [
        "path",
        "url",
        "query",
        "attachment_id",
        "agent_id",
        "project_title",
        "title",
        "task_id",
        "operation",
    ]
    .into_iter()
    .find_map(|key| string_arg(&call.arguments, key))
}

pub fn inference_output<'a>(
    call: &ToolCall,
    result: &'a ProjectToolResult,
) -> std::borrow::Cow<'a, str> {
    if call.name == "exec" {
        if let Some(output) = codemode_inference_output(&result.output) {
            return output.into();
        }
    }
    if call.name == "command_run" {
        return project_inference_output(&result.output);
    }
    if result.ok && call.name == "todo_write" {
        if let Ok(todos) = serde_json::from_str::<Vec<kanto_contracts::todos::Todo>>(&result.output)
        {
            return crate::todos::acknowledgment(&todos).into();
        }
    }
    result.output.as_str().into()
}

pub fn string_arg(arguments: &Value, key: &str) -> Option<String> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

pub fn unit_result(result: anyhow::Result<()>, message: String) -> ProjectToolResult {
    result
        .map(|_| ok(message))
        .unwrap_or_else(|error| failed(error.to_string()))
}

pub fn missing(name: &str) -> ProjectToolResult {
    failed(format!("Missing required argument: {name}"))
}

pub fn ok(output: impl Into<String>) -> ProjectToolResult {
    ProjectToolResult {
        ok: true,
        output: output.into(),
        sources: None,
        project_details: None,
    }
}

pub fn unknown(output: impl Into<String>) -> ProjectToolResult {
    ProjectToolResult {
        project_details: Some(kanto_contracts::tools::project::ProjectToolDetails::UnknownOutcome),
        ..failed(output)
    }
}

pub(crate) fn failed_with_error(error: anyhow::Error) -> ProjectToolResult {
    let mut result = failed(error.to_string());
    if error.is::<crate::execution::command_platform::SandboxUnavailable>() {
        use kanto_contracts::tools::project::{ProjectToolDetails, ToolRefusal};
        result.project_details = Some(ProjectToolDetails::Refused {
            refusal: ToolRefusal::SandboxUnavailable,
        });
    } else if error.is::<crate::policy::settings::BlockedByRule>() {
        result.project_details =
            Some(kanto_contracts::tools::project::ProjectToolDetails::BlockedByRule);
    }
    result
}

pub fn failed(output: impl Into<String>) -> ProjectToolResult {
    ProjectToolResult {
        ok: false,
        output: output.into(),
        sources: None,
        project_details: None,
    }
}

/// The exec audit's model-facing output, when the payload is a version-1 audit.
fn codemode_inference_output(output: &str) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Audit {
        version: u8,
        #[allow(dead_code)]
        code: String,
        #[allow(dead_code)]
        timeout_seconds: u64,
        model: serde_json::Value,
        #[allow(dead_code)]
        calls: Vec<serde_json::Value>,
    }
    let audit: Audit = serde_json::from_str(output).ok()?;
    (audit.version == 1).then(|| {
        audit
            .model
            .get("text")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| audit.model.to_string())
    })
}

/// Long command output keeps a bounded head and tail for the model.
fn project_inference_output(output: &str) -> std::borrow::Cow<'_, str> {
    const EDGE: usize = 8000;
    if output.chars().count() <= EDGE * 2 {
        return output.into();
    }
    let head: String = output.chars().take(EDGE).collect();
    let tail: String = output
        .chars()
        .rev()
        .take(EDGE)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!(
        "{head}\n... [{} bytes omitted] ...\n{tail}",
        output.len().saturating_sub(head.len() + tail.len())
    )
    .into()
}

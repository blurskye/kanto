//! Durable tool messages as tool calls. Graphical and terminal clients show the
//! same recorded outcome, so the mapping lives here once.

use super::run_projection::{ToolCall, ToolStatus};
use crate::presentation::tools::project_tool_outcome;
use kanto_contracts::conversations::sessions::StoredMessage;

/// The tool call a stored tool message recorded.
pub fn stored_tool_call(message: &StoredMessage, tool_call_id: Option<String>) -> ToolCall {
    let presentation = message
        .tool_presentation_json
        .as_deref()
        .and_then(|value| serde_json::from_str::<serde_json::Value>(value).ok());
    let success = message.tool_success.unwrap_or(false);
    let status = match message.tool_success {
        None => ToolStatus::Unknown,
        Some(_)
            if matches!(
                message.tool_name.as_deref(),
                Some("command_run" | "run_command")
            ) =>
        {
            ToolStatus::command_result(success, message.tool_presentation_json.as_deref())
        }
        Some(_) => stored_tool_status(success, &message.content),
    };
    let arguments_json = presentation
        .as_ref()
        .and_then(|value| value.get("arguments"))
        .and_then(|value| serde_json::to_string_pretty(value).ok())
        .unwrap_or_default();
    ToolCall {
        id: tool_call_id.unwrap_or_else(|| message.id.to_string()),
        name: message
            .tool_name
            .clone()
            .unwrap_or_else(|| "tool".to_owned()),
        title: message
            .tool_presentation_json
            .as_deref()
            .and_then(super::run_projection::bot_ask_lead)
            .or_else(|| {
                presentation
                    .as_ref()
                    .and_then(|value| value.get("title"))
                    .and_then(serde_json::Value::as_str)
            })
            .map(str::to_owned)
            .or_else(|| message.tool_title.clone())
            .unwrap_or_else(|| "Tool result".to_owned()),
        target: message.tool_target.clone(),
        presentation_json: message.tool_presentation_json.clone(),
        arguments_json,
        details: message.content.clone(),
        success,
        status,
        duration_ms: presentation
            .as_ref()
            .and_then(|value| value.get("duration_ms"))
            .and_then(serde_json::Value::as_u64),
    }
}

/// Settlement of a stored result. Only the recorded output and success flag are known.
pub fn stored_tool_status(success: bool, output: &str) -> ToolStatus {
    ToolStatus::from(project_tool_outcome("tool", success, output, None))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_filenames_are_failures_after_reload() {
        for name in ["cancel.rs", "interrupt.rs"] {
            assert_eq!(
                stored_tool_status(false, &format!("File not found: {name}.")),
                ToolStatus::Failed
            );
        }
    }
}

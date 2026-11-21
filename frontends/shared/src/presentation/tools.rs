//! One pure lifecycle projection for finished tool calls.
//!
//! Graphical and terminal clients render the same durable result facts with
//! different widgets. Deciding whether a result is success, failure,
//! interruption or cancellation is shared semantics; only the label, symbol
//! and layout differ per frontend.
//!
//! `command_run` carries typed supervisor facts in its presentation. A
//! cancelled or uncleanly-settled command is never reported as a plain failure,
//! and the cleanup state is read from the typed outcome rather than scraped
//! from prose. Ordinary error output is never evidence of cancellation.

use kanto_contracts::tools::{
    project::{CommandStatus, ProjectToolDetails},
    ToolPresentation,
};

/// Terminal outcome of one tool call as projected from durable result facts.
///
/// `Running`/`Pending` are live view states owned by the frontend; this enum
/// only classifies a result that actually settled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolResultOutcome {
    Succeeded,
    Failed,
    Interrupted,
    Cancelled,
}

/// Project the settled outcome of a tool call.
///
/// `command_details` is the typed project-command presentation when the caller
/// has one. When absent (older presentations), a `command_run` result is
/// classified from `ok` alone because prose output is not supervisor evidence.
#[must_use]
pub fn project_tool_outcome(
    name: &str,
    ok: bool,
    _output: &str,
    command_details: Option<&ProjectToolDetails>,
) -> ToolResultOutcome {
    if matches!(name, "command_run" | "run_command") {
        match command_details {
            Some(ProjectToolDetails::Command(outcome))
                if outcome.status == CommandStatus::Cancelled =>
            {
                ToolResultOutcome::Cancelled
            }
            Some(ProjectToolDetails::Command(outcome)) if !outcome.cleanup_confirmed => {
                ToolResultOutcome::Interrupted
            }
            _ if ok => ToolResultOutcome::Succeeded,
            _ => ToolResultOutcome::Failed,
        }
    } else if ok {
        ToolResultOutcome::Succeeded
    } else {
        ToolResultOutcome::Failed
    }
}

/// Parse command details from a durable presentation JSON payload.
///
/// Returns `None` for absent, malformed or unsupported presentations, matching
/// the conservative caller behavior of classifying from `ok` in that case.
#[must_use]
pub fn command_details(presentation_json: Option<&str>) -> Option<ProjectToolDetails> {
    presentation_json
        .and_then(|raw| serde_json::from_str::<ToolPresentation>(raw).ok())
        .and_then(|presentation| presentation.project_details)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command_json(status: CommandStatus, cleanup_confirmed: bool) -> String {
        serde_json::json!({
            "version": 1,
            "kind": "command",
            "title": "cargo test",
            "target": null,
            "arguments": {},
            "before": null,
            "after": null,
            "preview_omitted": null,
            "duration_ms": 12,
            "project_details": {
                "type": "command",
                "scope": "scope-1",
                "status": status,
                "exit_code": 1,
                "signal": null,
                "stdout_bytes": 0,
                "stderr_bytes": 0,
                "output_lossy": false,
                "output_truncated": false,
                "cleanup_confirmed": cleanup_confirmed,
            }
        })
        .to_string()
    }

    #[test]
    fn ordinary_tool_results_classify_from_the_durable_boolean() {
        assert_eq!(
            project_tool_outcome("file_read", true, "ok", None),
            ToolResultOutcome::Succeeded
        );
        assert_eq!(
            project_tool_outcome("file_read", false, "permission denied", None),
            ToolResultOutcome::Failed
        );
    }

    #[test]
    fn filenames_cannot_forge_cancellation_or_interruption() {
        for name in ["cancel.rs", "interrupt.rs"] {
            assert_eq!(
                project_tool_outcome(
                    "file_read",
                    false,
                    &format!("File not found: {name}."),
                    None
                ),
                ToolResultOutcome::Failed
            );
        }
    }

    #[test]
    fn run_command_uses_typed_supervisor_facts_not_prose() {
        let cancelled = command_json(CommandStatus::Cancelled, true);
        let details = command_details(Some(&cancelled));
        assert_eq!(
            project_tool_outcome("command_run", false, "cancel", details.as_ref()),
            ToolResultOutcome::Cancelled
        );

        let unclean = command_json(CommandStatus::Failed, false);
        let details = command_details(Some(&unclean));
        assert_eq!(
            project_tool_outcome("command_run", false, "interrupted", details.as_ref()),
            ToolResultOutcome::Interrupted
        );

        let exited = command_json(CommandStatus::Exited, true);
        let details = command_details(Some(&exited));
        assert_eq!(
            project_tool_outcome("command_run", true, "cancelled elsewhere", details.as_ref()),
            ToolResultOutcome::Succeeded
        );

        assert_eq!(
            project_tool_outcome("command_run", false, "cancel", None),
            ToolResultOutcome::Failed
        );
    }

    #[test]
    fn absent_or_malformed_presentations_do_not_fabricate_command_facts() {
        assert_eq!(command_details(None), None);
        assert_eq!(command_details(Some("not json")), None);
        assert_eq!(command_details(Some(r#"{"version":99}"#)), None);
        assert_eq!(
            project_tool_outcome("command_run", false, "Interrupted after restart", None),
            ToolResultOutcome::Failed
        );
    }
}

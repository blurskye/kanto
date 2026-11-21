//! The agent's `browser` tool: one tool whose `operation` argument selects the action, so
//! each operation gets its own grant check and cancellation rule. Parsing and
//! classification are pure. Only the effect needs a Linux runtime.
#[cfg(target_os = "linux")]
use super::{
    service::{agent_command, agent_discard_download, agent_list_downloads, agent_save_download},
    sessions::Outcome,
};
#[cfg(target_os = "linux")]
use crate::tools::presentation::ok;
use crate::{
    resources::RuntimeHandles,
    runs::context::AdmittedRunRequest,
    storage::db::Database,
    tools::{presentation::failed, registry::tool},
};
use kanto_contracts::browser::{
    valid_download_id, valid_profile, BrowserCommand, MAX_CHOSEN_FILES, MAX_REFERENCE,
};
#[cfg(target_os = "linux")]
use kanto_contracts::browser::{BrowserDownload, BrowserError};
use kanto_contracts::providers::wire::{ToolCall, ToolDefinition};
use kanto_contracts::tools::ProjectToolResult;
use serde_json::{json, Value};
use std::path::Path;

const DESCRIPTION: &str = "Use the owner's managed browser on this runtime. The owner can watch it and take over. Operations: navigate (url), snapshot (page text), click or fill (selector such as text=Sign in, role=button[name=\"Save\"] or a CSS selector), type (text into the focused element), press (key such as Enter), scroll (dx, dy), screenshot (saved as an attachment of this run's project and chat), tabs (action list, new with optional url, select or close with tab), downloads (files the browser downloaded, with their download ids), save_download (download_id: keep a ready download as an attachment), discard_download (download_id: remove an unsaved download), choose_files (attachment_ids, and the chooser id shown while a page's file chooser is open). Observation needs at least a read-only grant for the profile; navigation, input, saving, discarding and choosing files need a full grant. Only http and https addresses open, including local and private network sites. Input is refused while the owner holds control.";

pub fn definition() -> ToolDefinition {
    tool("browser", DESCRIPTION, schema())
}

fn schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "operation": {
                "type": "string",
                "enum": ["navigate", "snapshot", "click", "fill", "type", "press", "scroll", "screenshot", "tabs", "downloads", "save_download", "discard_download", "choose_files"]
            },
            "url": {"type": "string", "maxLength": 2048},
            "selector": {"type": "string", "maxLength": 512},
            "text": {"type": "string", "maxLength": 4096},
            "key": {"type": "string", "maxLength": 64},
            "dx": {"type": "integer", "minimum": -10000, "maximum": 10000},
            "dy": {"type": "integer", "minimum": -10000, "maximum": 10000},
            "action": {"type": "string", "enum": ["list", "new", "select", "close"]},
            "tab": {"type": "integer", "minimum": 1},
            "download_id": {"type": "string", "maxLength": 35, "description": "A download id from the downloads list."},
            "attachment_ids": {
                "type": "array",
                "minItems": 1,
                "maxItems": MAX_CHOSEN_FILES,
                "items": {"type": "string", "minLength": 1, "maxLength": MAX_REFERENCE},
                "description": "Attachments from this run's project to give the open file chooser."
            },
            "chooser": {"type": "string", "minLength": 1, "maxLength": MAX_REFERENCE, "description": "The id of the open file chooser."},
            "profile": {"type": "string", "maxLength": 32, "description": "Browser profile ID; if omitted, uses the saved agent profile or the sandbox."}
        },
        "required": ["operation"]
    })
}

/// What one call asks for. Page commands go to the browser. Downloads and file choosers
/// are attachment operations, which the runtime resolves for the calling run.
#[derive(Debug, PartialEq)]
pub(crate) enum Operation {
    Command(BrowserCommand),
    Downloads,
    SaveDownload(String),
    DiscardDownload(String),
}

/// The profile and operation one call names. Bounds are checked here, before any grant
/// lookup or browser effect.
pub fn parse(arguments: &Value) -> Result<(Option<String>, Operation), String> {
    let text = |key: &str| {
        arguments
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let profile = match arguments.get("profile") {
        None => None,
        Some(value) => Some(
            value
                .as_str()
                .filter(|id| valid_profile(id))
                .ok_or("The browser profile name is not valid.")?
                .to_owned(),
        ),
    };
    let operation = text("operation").ok_or("Choose a browser operation.")?;
    let operation = match operation.as_str() {
        "downloads" => Operation::Downloads,
        "save_download" => Operation::SaveDownload(download_id(arguments)?),
        "discard_download" => Operation::DiscardDownload(download_id(arguments)?),
        operation => {
            let mut fields = arguments.clone();
            let action = match operation {
                "tabs" => match text("action").as_deref().unwrap_or("list") {
                    "list" => "tabs",
                    "new" => "new_tab",
                    "select" => "select_tab",
                    "close" => "close_tab",
                    _ => return Err("Choose a tabs action: list, new, select or close.".into()),
                },
                "scroll" => {
                    fields["dx"] = json!(arguments.get("dx").and_then(Value::as_i64).unwrap_or(0));
                    fields["dy"] = json!(arguments.get("dy").and_then(Value::as_i64).unwrap_or(0));
                    "wheel"
                }
                "choose_files" => {
                    // The run's project replaces this before dispatch; callers cannot choose it.
                    fields["project_directory_id"] = json!("run");
                    "choose_files"
                }
                "navigate" | "snapshot" | "click" | "fill" | "type" | "press" | "screenshot" => {
                    operation
                }
                _ => return Err("Choose a browser operation.".into()),
            };
            fields["action"] = json!(action);
            Operation::Command(serde_json::from_value(fields).map_err(|error| error.to_string())?)
        }
    };
    if let Operation::Command(command) = &operation {
        command.validate().map_err(|error| error.to_string())?;
    }
    Ok((profile, operation))
}

/// The title and target a browser call shows in the transcript, in plain words:
/// "Open page https://…", "Fill field #email", "Save download dl_…".
pub fn presentation(arguments: &Value) -> (String, Option<String>) {
    let text = |key: &str| {
        arguments
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let (title, target) = match text("operation").as_deref().unwrap_or_default() {
        "navigate" => ("Open page", text("url")),
        "snapshot" => ("Read page", None),
        "click" => ("Click", text("selector")),
        "fill" => ("Fill field", text("selector")),
        "type" => ("Type text", None),
        "press" => ("Press key", text("key")),
        "scroll" => ("Scroll page", None),
        "screenshot" => ("Take screenshot", None),
        "tabs" => match text("action").as_deref().unwrap_or("list") {
            "new" => ("Open tab", text("url")),
            "select" => ("Switch tab", None),
            "close" => ("Close tab", None),
            _ => ("List tabs", None),
        },
        "downloads" => ("List downloads", None),
        "save_download" => ("Save download", text("download_id")),
        "discard_download" => ("Discard download", text("download_id")),
        "choose_files" => ("Upload files", None),
        _ => ("Browser", None),
    };
    (title.to_owned(), target)
}

fn download_id(arguments: &Value) -> Result<String, String> {
    arguments
        .get("download_id")
        .and_then(Value::as_str)
        .filter(|id| valid_download_id(id))
        .map(str::to_owned)
        .ok_or_else(|| "Give the download_id from the downloads list.".to_owned())
}

/// True when the operation only reads, so a cancelled run may drop it. Anything that acts
/// on a page or on a saved file settles first, so its outcome is recorded.
pub(crate) fn is_observation(arguments: &Value) -> bool {
    parse(arguments).is_ok_and(|(_, operation)| match operation {
        Operation::Command(command) => {
            !command.is_input() && !matches!(command, BrowserCommand::Screenshot)
        }
        Operation::Downloads => true,
        Operation::SaveDownload(_) | Operation::DiscardDownload(_) => false,
    })
}

/// Runs one accepted call for the owner of its run. The grant and the effect are checked by
/// the browser service, never by the model's arguments.
pub(crate) async fn execute(
    database: &Database,
    handles: &RuntimeHandles,
    data_dir: &Path,
    owner: &str,
    request: &AdmittedRunRequest,
    run_id: &str,
    call: &ToolCall,
) -> ProjectToolResult {
    let (profile, operation) = match parse(&call.arguments) {
        Ok(parsed) => parsed,
        Err(message) => return failed(message),
    };
    perform(
        database,
        handles,
        data_dir,
        owner,
        request,
        run_id,
        profile.as_deref(),
        operation,
    )
    .await
}

#[cfg(target_os = "linux")]
#[allow(clippy::too_many_arguments)]
async fn perform(
    database: &Database,
    handles: &RuntimeHandles,
    data_dir: &Path,
    owner: &str,
    request: &AdmittedRunRequest,
    run_id: &str,
    profile: Option<&str>,
    operation: Operation,
) -> ProjectToolResult {
    let profile =
        match super::service::resolve_profile(database, data_dir, owner, profile, true).await {
            Ok(id) => id,
            Err(error) => return browser_failed(error),
        };
    let profile = profile.as_str();
    match operation {
        Operation::Command(mut command) => {
            if let BrowserCommand::ChooseFiles {
                project_directory_id,
                ..
            } = &mut command
            {
                let Some(project) = request.project_directory_id.clone() else {
                    return failed("This run has no project for its attachments.");
                };
                *project_directory_id = project;
            }
            match agent_command(
                database, handles, data_dir, owner, run_id, request, profile, command,
            )
            .await
            {
                Ok(outcome) => ok(render(outcome)),
                Err(error) => browser_failed(error),
            }
        }
        Operation::Downloads => match agent_list_downloads(database, owner, profile).await {
            Ok(downloads) => ok(render_downloads(&downloads)),
            Err(error) => browser_failed(error),
        },
        Operation::SaveDownload(id) => match agent_save_download(
            database, data_dir, handles, owner, run_id, request, profile, &id,
        )
        .await
        {
            Ok(attachment) => ok(format!(
                "Saved download {id} as attachment {} ({}).",
                attachment.file.id, attachment.file.name
            )),
            Err(error) => browser_failed(error),
        },
        Operation::DiscardDownload(id) => {
            match agent_discard_download(database, data_dir, owner, profile, &id).await {
                Ok(()) => ok(format!("Discarded download {id}.")),
                Err(error) => browser_failed(error),
            }
        }
    }
}

#[cfg(not(target_os = "linux"))]
#[allow(clippy::too_many_arguments)]
async fn perform(
    database: &Database,
    handles: &RuntimeHandles,
    data_dir: &Path,
    owner: &str,
    request: &AdmittedRunRequest,
    run_id: &str,
    profile: Option<&str>,
    operation: Operation,
) -> ProjectToolResult {
    let _ = (
        database, handles, data_dir, owner, request, run_id, profile, operation,
    );
    failed("Browser automation runs on Linux runtimes only.")
}

/// The outcome recorded for a call. A browser call whose effect outcome is unknown
/// reports that, so the run does not treat a possibly acted-on call as a plain failure.
pub(crate) fn unknown_outcome(result: &ProjectToolResult) -> bool {
    !result.ok
        && matches!(
            serde_json::from_str::<kanto_contracts::browser::BrowserError>(&result.output),
            Ok(kanto_contracts::browser::BrowserError::UnknownOutcome { .. })
        )
}

/// A failed browser call. An unknown outcome travels as its typed error, which the common
/// invocation records as the canonical Unknown outcome.
#[cfg(target_os = "linux")]
fn browser_failed(error: BrowserError) -> ProjectToolResult {
    match error {
        error @ BrowserError::UnknownOutcome { .. } => {
            failed(serde_json::to_string(&error).expect("browser error serialization"))
        }
        error => failed(error.to_string()),
    }
}

/// The text the model reads back: any snapshot text, then the page address, the open tabs
/// with their ids for later `tabs` calls, and any file chooser waiting for files.
#[cfg(target_os = "linux")]
fn render(outcome: Outcome) -> String {
    let view = outcome.view;
    let mut lines: Vec<String> = Vec::new();
    if let Some(text) = outcome.text {
        lines.push(text);
    }
    lines.push(format!("URL: {}", view.url));
    lines.push(format!("Title: {}", view.title));
    for tab in &view.tabs {
        let marker = if tab.active { " (active)" } else { "" };
        lines.push(format!("tab {}{marker}: {} {}", tab.id, tab.url, tab.title));
    }
    if let Some(chooser) = &view.file_chooser {
        let mode = if chooser.multiple {
            "several files"
        } else {
            "one file"
        };
        lines.push(format!(
            "File chooser {} is open on tab {} for {mode}. Answer it with choose_files.",
            chooser.id, chooser.tab
        ));
    }
    lines.join("\n")
}

/// One line per download: its id, name, state and what is known about it.
#[cfg(target_os = "linux")]
fn render_downloads(downloads: &[BrowserDownload]) -> String {
    if downloads.is_empty() {
        return "No browser downloads.".into();
    }
    downloads
        .iter()
        .map(|download| {
            let mut line = format!(
                "download {} {} {}",
                download.id,
                download.name,
                download.state.as_str()
            );
            if let Some(size) = download.size {
                line.push_str(&format!(" {size} bytes"));
            }
            if let Some(id) = &download.attachment_id {
                line.push_str(&format!(" attachment {id}"));
            }
            if let Some(detail) = &download.detail {
                line.push_str(&format!(" ({detail})"));
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOWNLOAD: &str = "dl_0123456789abcdef0123456789abcdef";

    #[test]
    fn calls_show_plain_titles_and_targets() {
        let shown = |arguments: Value| presentation(&arguments);
        assert_eq!(
            shown(json!({"operation": "navigate", "url": "http://localhost/a"})),
            ("Open page".into(), Some("http://localhost/a".into()))
        );
        assert_eq!(
            shown(json!({"operation": "snapshot"})),
            ("Read page".into(), None)
        );
        assert_eq!(
            shown(json!({"operation": "fill", "selector": "#email", "text": "secret"})),
            ("Fill field".into(), Some("#email".into()))
        );
        assert_eq!(
            shown(json!({"operation": "save_download", "download_id": DOWNLOAD})),
            ("Save download".into(), Some(DOWNLOAD.into()))
        );
        assert_eq!(
            shown(json!({"operation": "tabs", "action": "close", "tab": 2})),
            ("Close tab".into(), None)
        );
        assert_eq!(shown(json!({})), ("Browser".into(), None));
    }

    #[test]
    fn operations_parse_to_the_commands_they_name() {
        let (profile, operation) = parse(&json!({"operation": "snapshot"})).unwrap();
        assert_eq!(profile, None);
        assert_eq!(operation, Operation::Command(BrowserCommand::Snapshot));
        let (_, operation) =
            parse(&json!({"operation": "tabs", "action": "select", "tab": 2})).unwrap();
        assert_eq!(
            operation,
            Operation::Command(BrowserCommand::SelectTab { tab: 2 })
        );
        let (_, operation) = parse(&json!({"operation": "scroll", "dy": 300})).unwrap();
        assert_eq!(
            operation,
            Operation::Command(BrowserCommand::Wheel { dx: 0, dy: 300 })
        );
    }

    #[test]
    fn missing_or_invalid_arguments_are_refused_before_any_effect() {
        assert!(parse(&json!({"operation": "navigate"})).is_err());
        assert!(parse(&json!({"operation": "fill", "selector": "text=Save"})).is_err());
        assert!(parse(&json!({"operation": "tabs", "action": "select", "tab": 0})).is_err());
        assert!(parse(&json!({"operation": "launch"})).is_err());
        assert!(parse(&json!({"operation": "snapshot", "profile": "../host"})).is_err());
        assert!(parse(&json!({"operation": "press", "key": "a;b"})).is_err());
    }

    #[test]
    fn only_reads_are_observation_so_cancellation_can_drop_them() {
        assert!(is_observation(&json!({"operation": "snapshot"})));
        assert!(is_observation(
            &json!({"operation": "tabs", "action": "list"})
        ));
        assert!(is_observation(&json!({"operation": "downloads"})));
        assert!(!is_observation(&json!({"operation": "screenshot"})));
        assert!(!is_observation(
            &json!({"operation": "tabs", "action": "select", "tab": 2})
        ));
        assert!(!is_observation(
            &json!({"operation": "click", "selector": "text=Go"})
        ));
        assert!(!is_observation(
            &json!({"operation": "tabs", "action": "new"})
        ));
        assert!(!is_observation(&json!({"operation": "unknown"})));
        assert!(!is_observation(
            &json!({"operation": "save_download", "download_id": DOWNLOAD})
        ));
        assert!(!is_observation(
            &json!({"operation": "choose_files", "attachment_ids": ["att_1"], "chooser": "c"})
        ));
    }

    #[test]
    fn download_and_chooser_operations_take_only_their_identifiers() {
        assert_eq!(
            parse(&json!({"operation": "save_download", "download_id": DOWNLOAD}))
                .unwrap()
                .1,
            Operation::SaveDownload(DOWNLOAD.into())
        );
        assert!(parse(&json!({"operation": "save_download", "download_id": "../etc"})).is_err());
        assert!(parse(&json!({"operation": "discard_download"})).is_err());
        assert_eq!(
            parse(
                &json!({"operation": "choose_files", "attachment_ids": ["att_1"], "chooser": "c1"})
            )
            .unwrap()
            .1,
            Operation::Command(BrowserCommand::ChooseFiles {
                project_directory_id: "run".into(),
                attachment_ids: vec!["att_1".into()],
                chooser: "c1".into(),
            })
        );
        assert!(parse(
            &json!({"operation": "choose_files", "attachment_ids": [], "chooser": "c1"})
        )
        .is_err());
        let too_many: Vec<String> = (0..=MAX_CHOSEN_FILES).map(|n| format!("att_{n}")).collect();
        assert!(parse(
            &json!({"operation": "choose_files", "attachment_ids": too_many, "chooser": "c1"})
        )
        .is_err());
        assert!(parse(&json!({"operation": "choose_files", "attachment_ids": ["att_1"]})).is_err());
    }
}

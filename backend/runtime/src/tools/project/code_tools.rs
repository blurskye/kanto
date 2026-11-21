//! The lsp tool, and the errors and warnings reported after an edit. Both ask
//! the editor's own language servers; nothing here starts one of its own.
use super::*;
use crate::identity::IdentityService;
use crate::integrations::lsp;
use crate::projects::language::{LanguageService, LiveLanguageCaller, CHAT_DOCUMENTS};
use anyhow::{Context, Result};
use futures_util::{stream::FuturesUnordered, StreamExt};
use kanto_contracts::projects::language::{
    LanguageDiagnostic, LanguageOperation, LanguageResult, LocateTarget, Place,
};
use kanto_contracts::tools::project::FileChange;
use serde::Deserialize;
use std::{sync::Arc, time::Duration};

/// A cold language server may need to index before it answers.
const TOOL_WAIT: Duration = Duration::from_secs(30);
/// After an edit, errors are worth a short wait and not more.
const DIAGNOSTICS_WAIT: Duration = Duration::from_secs(5);
const MAX_DIAGNOSTICS: usize = 20;
const MAX_PLACES: usize = 100;

pub(crate) const DESCRIPTION: &str = "Ask the project's language server about code. definition and references list where a symbol is defined or used, hover shows its type and documentation, and rename changes a symbol everywhere in the project in one step. Give the file and the position of the symbol: line and column both start at 1 and the column counts characters. Positions are those of the file as it is on disk.";

pub(crate) fn schema() -> Value {
    serde_json::json!({
        "type":"object",
        "additionalProperties":false,
        "properties":{
            "operation":{"type":"string","enum":["definition","references","hover","rename"]},
            "path":{"type":"string","description":"Project-relative file that contains the symbol."},
            "line":{"type":"integer","minimum":1},
            "column":{"type":"integer","minimum":1},
            "new_name":{"type":"string","description":"The new name; only for rename."}
        },
        "required":["operation","path","line","column"]
    })
}

/// The saved Code tools setting, frozen into the run when it was accepted.
fn switched_on(request: &AdmittedRunRequest) -> bool {
    request
        .configuration
        .as_ref()
        .is_some_and(|configuration| configuration.preferences.editor.code_tools)
}

/// Whether this run gets code tools. They read the project itself, so an
/// isolated worktree, a connector sender and a bot do not: a bot's copy is not
/// what these tools read yet, so they would see the owner's live folder instead.
pub(crate) fn enabled(request: &AdmittedRunRequest) -> bool {
    switched_on(request)
        && request
            .access_scope()
            .is_some_and(kanto_contracts::runs::access::AccessScope::permits_unconfined_tools)
        && request.worktree.is_none()
        && request.connector_delegation.is_none()
        && request.bot_id.is_none()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    operation: Operation,
    path: String,
    line: u32,
    column: u32,
    new_name: Option<String>,
}
#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Operation {
    Definition,
    References,
    Hover,
    Rename,
}

struct Servers {
    service: Arc<LanguageService>,
    caller: LiveLanguageCaller,
    project: String,
    user: String,
}
async fn servers(
    database: &Database,
    handles: &RuntimeHandles,
    request: &AdmittedRunRequest,
    chat_id: i64,
    run_id: &str,
) -> Result<Servers> {
    anyhow::ensure!(
        switched_on(request),
        "Code tools are off. Turn on Code tools in the editor settings to use them."
    );
    anyhow::ensure!(
        enabled(request),
        "Code tools require Full access and are unavailable in isolated worktrees or connector runs."
    );
    let service = handles
        .language
        .get()
        .cloned()
        .context("No language server is running here.")?;
    let user = authorize(database, request, chat_id).await?;
    let inherited = crate::tools::dispatch::current_effect_authority();
    let db = database.clone();
    let admitted = request.clone();
    let run = run_id.to_owned();
    let lifecycle = handles.lifecycle.clone();
    let live: crate::projects::effect::LiveAuthority = Arc::new(move || {
        let db = db.clone();
        let admitted = admitted.clone();
        let run = run.clone();
        let lifecycle = lifecycle.clone();
        let inherited = inherited.clone();
        Box::pin(async move {
            anyhow::ensure!(
                !lifecycle.is_stopping(),
                "Runtime stopped before language request."
            );
            crate::policy::access::require_bound(&db, &admitted, &run, chat_id).await?;
            if let Some(check) = inherited {
                check().await?;
            }
            Ok(())
        })
    });
    let caller = LiveLanguageCaller::for_run(
        service.runtime_id().to_owned(),
        IdentityService::new(database.clone()),
        user,
        request.access_scope(),
        live,
    )
    .await?;
    let project = crate::projects::lease::selected_id()?
        .context("Choose a project before using code tools.")?;
    Ok(Servers {
        service,
        caller,
        project,
        user: user.to_owned(),
    })
}

pub(super) async fn lsp(
    database: &Database,
    handles: &RuntimeHandles,
    request: &AdmittedRunRequest,
    chat_id: i64,
    run_id: &str,
    call: &ToolCall,
) -> Result<ProjectToolResult> {
    let arguments: Arguments = serde_json::from_value(call.arguments.clone())?;
    let servers = servers(database, handles, request, chat_id, run_id).await?;
    let (line, column, operation, new_name) = (
        arguments.line,
        arguments.column,
        arguments.operation,
        arguments.new_name,
    );
    // The saved lsp rules are read once for this call. A location they deny is
    // left out before its file is read; a rule change during the call fails it.
    let revision = request.tool_policy_revision.unwrap_or(0);
    let policies = crate::policy::settings::ToolPolicies::new(database.clone());
    let policy = policies
        .snapshot(&servers.user, Some(servers.project.as_str()), revision)
        .await?;
    let (_, answer) = servers
        .service
        .on_disk(
            &servers.caller,
            &servers.project,
            chat_id,
            &arguments.path,
            |text| {
                let offset = lsp::offset_at(text, line, column)?;
                Ok(match operation {
                    Operation::Definition => LanguageOperation::Locate {
                        target: LocateTarget::Definition,
                        offset,
                    },
                    Operation::References => LanguageOperation::Locate {
                        target: LocateTarget::References,
                        offset,
                    },
                    Operation::Hover => LanguageOperation::Hover { offset },
                    Operation::Rename => LanguageOperation::Rename {
                        offset,
                        new_name: new_name.context("rename needs new_name.")?,
                    },
                })
            },
            TOOL_WAIT,
            &|path: &str| lsp_location_allowed(&policy, &servers.project, path),
        )
        .await?;
    policies
        .snapshot(&servers.user, Some(servers.project.as_str()), revision)
        .await?;
    match answer {
        LanguageResult::Unavailable { reason } => Ok(failed(reason)),
        LanguageResult::Places(places) => Ok(text(describe_places(&places))),
        LanguageResult::Hover { contents, .. } if contents.is_empty() => {
            Ok(text("The server has nothing on this symbol.".into()))
        }
        LanguageResult::Hover { contents, .. } => Ok(text(contents.join("\n\n"))),
        LanguageResult::Rename(changes) => {
            rename(database, handles, request, chat_id, run_id, call, changes).await
        }
        _ => anyhow::bail!("The language server gave an unexpected answer."),
    }
}

/// Fails unless the person's tool rules let `tool` use this path.
async fn require_path(
    database: &Database,
    request: &AdmittedRunRequest,
    user: &str,
    tool: &str,
    path: &str,
) -> Result<()> {
    let project = crate::projects::lease::selected_id()?;
    crate::policy::settings::ToolPolicies::new(database.clone())
        .require(
            user,
            request.tool_policy_revision.unwrap_or(0),
            tool,
            &crate::policy::settings::MeasuredEffect {
                project: project.as_deref(),
                path: Some(path),
                program: None,
                host: None,
                path_confined: true,
                program_confined: false,
                network_confined: false,
            },
        )
        .await
}

/// Whether the saved lsp rules, as `snapshot` read them, let this call use a
/// location in `path`. A denied location is not an error; the caller leaves it out.
fn lsp_location_allowed(
    policy: &kanto_contracts::tools::policy::ToolPolicy,
    project: &str,
    path: &str,
) -> bool {
    crate::policy::settings::intersect(
        policy,
        "lsp",
        &crate::policy::settings::MeasuredEffect {
            project: Some(project),
            path: Some(path),
            program: None,
            host: None,
            path_confined: true,
            program_confined: false,
            network_confined: false,
        },
    )
    .is_ok()
}

/// A rename is written like `file_patch`: same path rules, hooks and publication.
async fn rename(
    database: &Database,
    handles: &RuntimeHandles,
    request: &AdmittedRunRequest,
    chat_id: i64,
    run_id: &str,
    call: &ToolCall,
    changes: Vec<FileChange>,
) -> Result<ProjectToolResult> {
    if changes.is_empty() {
        return Ok(text("Nothing to rename here.".into()));
    }
    let paths: Vec<String> = changes.iter().map(|change| change.path.clone()).collect();
    let user = authorize(database, request, chat_id).await?;
    // Every file it changes must be one the person lets both tools touch.
    for path in &paths {
        for tool in ["file_patch", "lsp"] {
            require_path(database, request, user, tool, path).await?;
        }
    }
    let gate = Box::pin(gates::before_files(
        database, handles, request, run_id, call, paths,
    ))
    .await?
    .map(Arc::new);
    let authority = crate::projects::lease::RunFileAuthority::capture(
        database, handles, request, chat_id, run_id,
    )?;
    publish(authority, gate, move |dir| {
        // Like file_patch, check every file before the first write.
        for change in &changes {
            crate::projects::Directory::writable_parts(&change.path)?;
            anyhow::ensure!(
                dir.read(&change.path)? == change.before,
                "{} changed while the rename was prepared. Nothing was renamed; try again.",
                change.path
            );
        }
        Ok(dir.publish_edits(changes))
    })
    .await
    .map(|(result, _)| result)
}

fn text(output: String) -> ProjectToolResult {
    ProjectToolResult {
        ok: true,
        output,
        sources: None,
        project_details: None,
    }
}

fn describe_places(places: &[Place]) -> String {
    if places.is_empty() {
        return "No results.".into();
    }
    let mut lines: Vec<String> = places
        .iter()
        .take(MAX_PLACES)
        .map(|place| {
            format!(
                "{}:{}:{}: {}",
                place.path,
                place.line,
                place
                    .column
                    .map(|column| column.to_string())
                    .unwrap_or_else(|| "?".into()),
                place.text.trim()
            )
        })
        .collect();
    if places.len() > MAX_PLACES {
        lines.push(format!("... and {} more", places.len() - MAX_PLACES));
    }
    lines.join("\n")
}

/// Adds the errors and warnings of every edited file to the result of the edit.
/// Files are checked a few at a time within one overall wait. A server that is
/// missing, slow or failing adds nothing.
pub(super) async fn with_diagnostics(
    database: &Database,
    handles: &RuntimeHandles,
    request: &AdmittedRunRequest,
    chat_id: i64,
    run_id: &str,
    call: &ToolCall,
    paths: Vec<String>,
    mut result: ProjectToolResult,
) -> ProjectToolResult {
    if !enabled(request) {
        return result;
    }
    let lsp_call = ToolCall {
        id: call.id.clone(),
        name: "lsp".into(),
        arguments: serde_json::json!({}),
    };
    if crate::policy::access::require_tool(request, &lsp_call).is_err() {
        return result;
    }
    if paths.is_empty() {
        return result;
    }
    let Ok(servers) = servers(database, handles, request, chat_id, run_id).await else {
        return result;
    };
    let mut allowed = Vec::new();
    for path in paths {
        if require_path(database, request, &servers.user, "lsp", &path)
            .await
            .is_ok()
        {
            allowed.push(path);
        }
    }
    let paths = allowed;
    // The wait covers getting the files ready for the servers too, not only their
    // answers. Files not answered by then add nothing; the rest are still reported.
    let mut reports = Vec::new();
    let _ = tokio::time::timeout(DIAGNOSTICS_WAIT + Duration::from_secs(2), async {
        // Each batch finishes before the next one opens its documents. A chat keeps
        // only CHAT_DOCUMENTS open, so a check still waiting for its lock could
        // otherwise have its document closed by the next batch.
        for (batch_index, batch) in paths.chunks(CHAT_DOCUMENTS).enumerate() {
            let index_base = batch_index * CHAT_DOCUMENTS;
            let mut checks: FuturesUnordered<_> = batch
                .iter()
                .enumerate()
                .map(|(offset, path)| {
                    check_file(
                        servers.service.clone(),
                        servers.caller.clone(),
                        servers.project.clone(),
                        chat_id,
                        index_base + offset,
                        path.clone(),
                    )
                })
                .collect();
            // Reports arrive as their checks finish, so a finished check is kept even
            // when an earlier one is still waiting.
            while let Some(report) = checks.next().await {
                reports.push(report);
            }
        }
    })
    .await;
    // Put the reports back in edit order.
    reports.sort_by_key(|(index, _)| *index);
    let mut lines: Vec<String> = reports.into_iter().flat_map(|(_, lines)| lines).collect();
    if lines.is_empty() {
        return result;
    }
    if lines.len() > MAX_DIAGNOSTICS {
        let more = lines.len() - MAX_DIAGNOSTICS;
        lines.truncate(MAX_DIAGNOSTICS);
        lines.push(format!("... and {more} more"));
    }
    result.output = format!(
        "{}\n\nErrors and warnings:\n{}",
        result.output,
        lines.join("\n")
    );
    result
}

/// The errors and warnings one edited file has, tagged with its edit index. The
/// check owns everything it needs, so its future borrows nothing.
async fn check_file(
    service: Arc<LanguageService>,
    caller: LiveLanguageCaller,
    project: String,
    chat_id: i64,
    index: usize,
    path: String,
) -> (usize, Vec<String>) {
    let answer = service
        .on_disk(
            &caller,
            &project,
            chat_id,
            &path,
            |_| Ok(LanguageOperation::Diagnostics),
            DIAGNOSTICS_WAIT,
            // Diagnostics answers carry no locations, so the location filter is never used.
            &|_: &str| false,
        )
        .await;
    let lines = match answer {
        Ok((file, LanguageResult::Diagnostics { items, .. })) => {
            describe_diagnostics(&path, &file, &items)
        }
        _ => Vec::new(),
    };
    (index, lines)
}

fn describe_diagnostics(path: &str, file: &str, items: &[LanguageDiagnostic]) -> Vec<String> {
    items
        .iter()
        // Information and hints are not what an edit needs to hear about.
        .filter(|item| matches!(item.severity, None | Some(1 | 2)))
        .map(|item| {
            let (line, column) = lsp::line_column(file, item.range.start);
            let kind = if item.severity == Some(2) {
                "warning"
            } else {
                "error"
            };
            let message: String = item.message.trim().chars().take(300).collect();
            let origin = [item.source.as_deref(), item.code.as_deref()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" ");
            let origin = if origin.is_empty() {
                origin
            } else {
                format!(" [{origin}]")
            };
            format!("{path}:{line}:{column} {kind}: {message}{origin}")
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_contracts::projects::language::ByteRange;

    fn diagnostic(start: u32, severity: Option<u8>, message: &str) -> LanguageDiagnostic {
        LanguageDiagnostic {
            range: ByteRange {
                start,
                end: start + 1,
            },
            severity,
            message: message.into(),
            source: Some("rustc".into()),
            code: Some("E0308".into()),
        }
    }

    #[test]
    fn errors_and_warnings_are_listed_with_positions_and_hints_are_not() {
        let lines = describe_diagnostics(
            "src/a.rs",
            "fn a() {}\nlet 🙂x = 1;\n",
            &[
                diagnostic(10, Some(1), "mismatched types"),
                diagnostic(18, Some(2), " unused \n"),
                diagnostic(0, Some(3), "info"),
                diagnostic(0, Some(4), "hint"),
                diagnostic(0, None, "no severity"),
            ],
        );
        assert_eq!(
            lines,
            [
                "src/a.rs:2:1 error: mismatched types [rustc E0308]",
                "src/a.rs:2:6 warning: unused [rustc E0308]",
                "src/a.rs:1:1 error: no severity [rustc E0308]",
            ]
        );
    }

    #[test]
    fn places_read_as_path_line_column_and_cap() {
        let place = |line| Place {
            path: "a.rs".into(),
            line,
            column: Some(2),
            text: "  let x;".into(),
        };
        assert_eq!(describe_places(&[]), "No results.");
        assert_eq!(describe_places(&[place(3)]), "a.rs:3:2: let x;");
        let many: Vec<_> = (1..=101).map(place).collect();
        assert!(describe_places(&many).ends_with("... and 1 more"));
    }
}

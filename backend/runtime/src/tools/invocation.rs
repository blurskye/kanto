//! The shared steps of one accepted tool call for native and MCP origins: the
//! before-tool gate, the engine caller that workers inherit, orchestrator dispatch,
//! cancellation settlement and presentation completion. Each origin keeps its own
//! transcript, persistence and authority scopes around these steps.
use crate::credentials::named::{NamedSecrets, SecretEnvironment};
use crate::credentials::store::CredentialStore;
use crate::credentials::CredentialCustody;
use crate::execution::{settle_tool, ToolCompletion};
use crate::hooks::native::{NativeEffectPermit, NativeHooks};
use crate::identity::caller::AuthenticatedCaller;
use crate::resources::RuntimeHandles;
use crate::runs::context::AdmittedRunRequest;
use crate::storage::db::queries::runs::questions;
use crate::storage::db::Database;
use crate::tools::orchestrator;
use crate::tools::presentation::failed;
use kanto_contracts::hooks::HookEventKind;
use kanto_contracts::providers::wire::{ToolCall, ToolDefinition};
use kanto_contracts::runs::ToolOutcome;
use kanto_contracts::tools::{ProjectToolResult, ToolPresentation};
use std::path::Path;
use std::sync::atomic::AtomicUsize;
use std::time::Instant;

/// Where one tool call runs. Each origin fills it from the owners it already
/// holds, so the shared steps read the same inputs for native and MCP calls.
pub(crate) struct ToolSite<'a> {
    pub(crate) database: &'a Database,
    pub(crate) data_dir: &'a Path,
    pub(crate) credential_store: &'a CredentialStore,
    pub(crate) credentials: &'a CredentialCustody,
    pub(crate) handles: &'a RuntimeHandles,
    pub(crate) request: &'a AdmittedRunRequest,
    pub(crate) run_id: &'a str,
    pub(crate) depth: i64,
    pub(crate) script_calls: &'a AtomicUsize,
    pub(crate) declared: &'a [ToolDefinition],
    pub(crate) web_fetch_addresses: fn(std::net::IpAddr) -> bool,
    pub(crate) tool_run: ToolRun,
}

/// The run a tool call belongs to. Its workers inherit the caller that may register
/// their engine route and whether the runtime started that run, which `dispatched` records.
#[derive(Clone)]
pub(crate) struct ToolRun {
    pub(crate) model_turn: Option<usize>,
    pub(crate) caller: Option<AuthenticatedCaller>,
    pub(crate) dispatched: bool,
}
tokio::task_local! { static TOOL_RUN: ToolRun; }

/// The run of the tool call this task is executing, when a tool started the current run.
pub(crate) fn current_tool_run() -> Option<ToolRun> {
    TOOL_RUN.try_with(Clone::clone).ok()
}

/// Project file edits and project commands. Their owner gates the exact target before
/// the project lease. A rename is a file edit too, so its file owner emits the file hooks.
pub(crate) fn is_project_effect(call: &ToolCall) -> bool {
    matches!(
        call.name.as_str(),
        "file_patch" | "file_write" | "command_run"
    ) || crate::policy::access::is_rename(call)
}

/// The BeforeTool permit for a call that is not a project effect. A saved gate that
/// observes the tool must pass before the call starts; a failed required gate stops it.
pub(crate) async fn before_tool_permit(
    hooks: Option<&NativeHooks>,
    run_id: &str,
    call: &ToolCall,
) -> anyhow::Result<Option<NativeEffectPermit>> {
    if is_project_effect(call) {
        return Ok(None);
    }
    match hooks {
        Some(hooks) if hooks.observes_tool(&call.name) => Ok(Some(
            hooks
                .gate(crate::hooks::native::fingerprint_event(
                    crate::hooks::native::event(
                        run_id,
                        HookEventKind::BeforeTool,
                        &call.id,
                        Some(&call.name),
                        None,
                        None,
                        false,
                        None,
                    ),
                    call,
                )?)
                .await?,
        )),
        _ => Ok(None),
    }
}

/// Runs an accepted call under its permit, through the run's engine caller and the
/// orchestrator. The cancellation policy decides whether an interrupted call is
/// dropped or settled first.
pub(crate) async fn run_settled(
    site: &ToolSite<'_>,
    call: &ToolCall,
    permit: Option<NativeEffectPermit>,
) -> anyhow::Result<ToolCompletion<ProjectToolResult>> {
    run_settled_with_stop(
        site,
        call,
        permit,
        false,
        crate::runs::cancellation::wait_for_cancellation(
            site.database,
            site.run_id,
            &site.handles.lifecycle,
        ),
    )
    .await
}

/// Scripts keep their own deadline and call ids, but use the same dispatch and settlement.
pub(crate) fn run_settled_with_stop<'a>(
    site: &'a ToolSite<'a>,
    call: &'a ToolCall,
    permit: Option<NativeEffectPermit>,
    nested: bool,
    stopped: impl std::future::Future<Output = anyhow::Result<()>> + Send + 'a,
) -> futures_util::future::BoxFuture<'a, anyhow::Result<ToolCompletion<ProjectToolResult>>> {
    Box::pin(async move {
        let cancellation = crate::policy::cancellation_policy(call).await;
        // This is the shared dynamic dispatch boundary. Erase its future as well as
        // boxing it: MCP/hook/cancellation wrappers must not carry every provider's
        // HTTP future through their Send proof or debug poll stack.
        let dispatch: futures_util::future::BoxFuture<'_, ProjectToolResult> = if nested {
            Box::pin(orchestrator::execute_in_store(
                site.database,
                site.data_dir,
                site.credential_store,
                site.credentials,
                site.handles,
                site.request,
                site.request.chat_id(),
                site.run_id,
                site.depth,
                call,
                site.web_fetch_addresses,
            ))
        } else {
            Box::pin(orchestrator::execute(
                site.database,
                site.data_dir,
                site.credential_store,
                site.credentials,
                site.handles,
                site.request,
                site.request.chat_id(),
                site.run_id,
                site.depth,
                call,
                site.script_calls,
                site.declared,
                site.web_fetch_addresses,
            ))
        };
        let operation = TOOL_RUN.scope(site.tool_run.clone(), dispatch);
        let completion = crate::hooks::native::scope_effect(
            permit,
            settle_tool(cancellation, operation, stopped),
        )
        .await?;
        Ok(match completion {
            ToolCompletion::Settled(result) => ToolCompletion::Settled(
                finalize_result(site.database, site.credentials, site.request, result).await,
            ),
            ToolCompletion::Cancelled => ToolCompletion::Cancelled,
        })
    })
}

/// The saved values a run could have been given: its frozen list, or every saved
/// secret for an unrestricted run. Empty when a run has no secrets at all.
pub(crate) async fn secret_redaction(
    database: &Database,
    credentials: &CredentialCustody,
    request: &AdmittedRunRequest,
) -> anyhow::Result<SecretEnvironment> {
    secret_redaction_for(
        database,
        credentials,
        request.execution_principal(),
        request.project_directory_id(),
        request
            .access_scope()
            .is_some_and(kanto_contracts::runs::access::AccessScope::permits_unconfined_tools),
        request.secret_names(),
    )
    .await
}

/// The same scope from its frozen fields, for a stored snapshot read field by field.
pub(crate) async fn secret_redaction_for(
    database: &Database,
    credentials: &CredentialCustody,
    principal: Option<&str>,
    project: Option<&str>,
    unrestricted: bool,
    names: &[String],
) -> anyhow::Result<SecretEnvironment> {
    if !unrestricted && names.is_empty() {
        return Ok(SecretEnvironment::none());
    }
    let principal = principal.ok_or_else(|| anyhow::anyhow!("Run has no verified principal."))?;
    let now = crate::storage::unix_timestamp()? as i64;
    NamedSecrets::new(database.clone(), credentials.clone())
        .redaction_environment(principal, project, (!unrestricted).then_some(names), now)
        .await
}

/// The ONE place a finished tool result is cleaned before the transcript, the
/// provider replay and the model see it. Every value a run could have been given
/// becomes `[secret NAME]`, including values written to files and read back. If
/// those values cannot be read, the result is withheld instead of shown raw.
pub(crate) async fn finalize_result(
    database: &Database,
    credentials: &CredentialCustody,
    request: &AdmittedRunRequest,
    result: ProjectToolResult,
) -> ProjectToolResult {
    match secret_redaction(database, credentials, request).await {
        Ok(values) => redact_result(&values, result),
        Err(_) => failed(WITHHELD_RESULT),
    }
}

const WITHHELD_RESULT: &str = "Saved-secret check failed, so this result was withheld.";

/// Replaces each value in the result's text, file diffs and JSON keys. The same
/// redacted value is what the transcript row stores and what the model receives.
pub(crate) fn redact_result(
    values: &SecretEnvironment,
    result: ProjectToolResult,
) -> ProjectToolResult {
    if values.is_empty() {
        return result;
    }
    let Ok(mut value) = serde_json::to_value(&result) else {
        return failed(WITHHELD_RESULT);
    };
    values.redact_named_json(&mut value);
    serde_json::from_value(value).unwrap_or_else(|_| failed(WITHHELD_RESULT))
}

/// The outcome recorded for a finished call. An installed external tool may already
/// have acted when it fails, so its failure is unknown rather than a plain failure.
pub(crate) fn outcome(
    request: &AdmittedRunRequest,
    call: &ToolCall,
    result: &ProjectToolResult,
) -> ToolOutcome {
    if result.project_details
        == Some(kanto_contracts::tools::project::ProjectToolDetails::BlockedByRule)
    {
        return ToolOutcome::BlockedByRule;
    }
    if call.name == "browser" && crate::browser::tools::unknown_outcome(result) {
        return ToolOutcome::Unknown;
    }
    if !result.ok
        && request
            .installed_tools
            .iter()
            .any(|binding| binding.definition().name == call.name && binding.is_external())
    {
        ToolOutcome::Unknown
    } else {
        crate::tools::presentation::outcome(result)
    }
}

/// Completes a finished call's presentation: its duration, the saved answer of a
/// question tool (`ask_user` and `show` both ask), and the result summary.
pub(crate) async fn finish_presentation(
    database: &Database,
    credentials: &CredentialCustody,
    request: &AdmittedRunRequest,
    run_id: &str,
    call: &ToolCall,
    presentation: &mut ToolPresentation,
    result: &ProjectToolResult,
    duration_ms: u64,
) -> anyhow::Result<()> {
    presentation.duration_ms = Some(duration_ms);
    if matches!(call.name.as_str(), "ask_user" | "show") {
        presentation.question = questions::for_call(database, run_id, &call.id).await?;
        // A stored answer is cleaned like a tool result, so a saved value typed into
        // an answer does not persist in the transcript as plain text.
        let values = secret_redaction(database, credentials, request).await?;
        if let Some(question) = presentation.question.take() {
            let mut value = serde_json::to_value(&question)?;
            values.redact_named_json(&mut value);
            presentation.question = Some(serde_json::from_value(value)?);
        }
    }
    crate::tools::presentation::complete_presentation(presentation, result);
    Ok(())
}

/// Milliseconds since `started`, saturated to the `u64` the presentation stores.
pub(crate) fn elapsed_ms(started: Instant) -> u64 {
    started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
}

use super::HookInstallation;
use anyhow::{ensure, Result};
use kanto_contracts::hooks::*;

pub(crate) fn id(value: &str) -> Result<()> {
    ensure!(
        !value.is_empty()
            && value.len() <= 128
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-.:".contains(&b)),
        "Invalid hook/operation identity."
    );
    Ok(())
}
fn relative(value: &str, allow_dot: bool) -> Result<()> {
    ensure!(
        !value.is_empty()
            && value.len() <= 4096
            && !value.contains('\0')
            && !value.starts_with('/')
            && !value.contains('\\')
            && (allow_dot && value == "."
                || value
                    .split('/')
                    .all(|p| !p.is_empty() && p != "." && p != "..")),
        "Choose a normalized project-relative path."
    );
    Ok(())
}
fn command(command: &HookCommand) -> Result<()> {
    ensure!(
        command.executable.starts_with('/')
            && command.executable.len() <= 4096
            && !command.executable.contains('\0')
            && !command.executable.split('/').any(|p| p == ".."),
        "Choose an exact absolute executable path."
    );
    ensure!(
        command.arguments.len() <= 64
            && command
                .arguments
                .iter()
                .all(|a| a.len() <= 4096 && !a.contains('\0'))
            && command.arguments.iter().map(String::len).sum::<usize>() <= 16 * 1024,
        "Command arguments exceed bounds."
    );
    id(&command.directory_id)?;
    relative(&command.cwd, true)?;
    ensure!(command.secrets.len() <= 16, "Too many secret bindings.");
    let mut names = std::collections::HashSet::new();
    for binding in &command.secrets {
        id(&binding.secret_id)?;
        ensure!(
            binding.expected_revision > 0,
            "Secret reference requires its exact positive revision."
        );
        ensure!(
            !binding.environment_name.is_empty()
                && binding.environment_name.len() <= 64
                && binding
                    .environment_name
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
                && !binding.environment_name.as_bytes()[0].is_ascii_digit()
                && names.insert(&binding.environment_name),
            "Invalid or duplicate secret environment name."
        );
    }
    Ok(())
}
pub(crate) fn validate(draft: &HookDraft) -> Result<()> {
    ensure!(
        draft.schema_version == HOOK_SCHEMA_VERSION,
        "Unsupported hook configuration version."
    );
    ensure!(
        !draft.name.trim().is_empty()
            && draft.name.len() <= 256
            && !draft.name.chars().any(char::is_control),
        "Choose a hook name of at most 256 bytes."
    );
    ensure!(
        draft.timeout_seconds > 0
            && draft.timeout_seconds
                <= if matches!(draft.action, HookAction::Check { .. }) {
                    300
                } else {
                    30
                },
        "Ordinary hooks allow 1–30 seconds; checks explicitly allow up to five minutes."
    );
    ensure!(
        draft.event.is_gate() || draft.failure_policy == HookFailurePolicy::Warn,
        "After-effect/terminal hooks are warning-only; original outcomes cannot be rolled back."
    );
    if let HookScope::Project { directory_id } = &draft.scope {
        id(directory_id)?;
    }
    if let HookScope::Bot { bot_id } = &draft.scope {
        id(bot_id)?;
    }
    ensure!(
        draft.filter.tool_kinds.len() <= 32
            && draft.filter.file_globs.len() <= 32
            && draft.filter.outcomes.len() <= 4,
        "Hook filter exceeds bounds."
    );
    for tool in &draft.filter.tool_kinds {
        id(tool)?;
    }
    for glob in &draft.filter.file_globs {
        relative(glob, false)?;
        globset::Glob::new(glob)?;
    }
    ensure!(
        draft.filter.file_globs.is_empty()
            || !draft.filter.tool_kinds.iter().any(|kind| kind == "file_read"),
        "File-filtered read hooks are not supported yet. Remove the file filter or choose file-edit tools."
    );
    ensure!(
        draft.filter.outcomes.is_empty() || !draft.event.is_gate(),
        "Pre-effect checks cannot filter on an outcome that has not happened."
    );
    ensure!(
        draft.filter.file_globs.is_empty()
            || matches!(
                draft.event,
                HookEventKind::BeforeTool | HookEventKind::AfterTool | HookEventKind::AfterFileEdit
            ),
        "File filters require an observable exact file target."
    );
    if draft.event == HookEventKind::NeedsYou {
        ensure!(
            matches!(draft.action, HookAction::Command { .. }),
            "A Needs you hook runs a command."
        );
        ensure!(
            draft.failure_policy == HookFailurePolicy::Warn,
            "A Needs you hook never blocks anything."
        );
        ensure!(
            draft.filter == HookFilter::default(),
            "A Needs you hook takes no filters."
        );
    }
    match &draft.action {
        HookAction::Command { command: c }
        | HookAction::ManagedFormatter { command: c }
        | HookAction::Check {
            check: HookCheck::Command { command: c },
        } => command(c)?,
        HookAction::Check {
            check: HookCheck::FileExists { directory_id, path },
        } => {
            id(directory_id)?;
            relative(path, false)?;
        }
        HookAction::Check {
            check: HookCheck::FileRevisionUnchanged,
        } => ensure!(
            matches!(
                draft.event,
                HookEventKind::BeforeTool | HookEventKind::AfterTool | HookEventKind::AfterFileEdit
            ),
            "Revision check requires an exact file event."
        ),
        HookAction::ConnectorNotification {
            bot_id,
            destination,
        } => {
            id(bot_id)?;
            id(&destination.source_id)?;
            id(&destination.conversation_id)?;
            if let Some(thread) = &destination.thread_id {
                id(thread)?;
            }
            ensure!(
                !draft.event.is_gate(),
                "Connector notifications cannot grant or gate an effect."
            );
        }
    }
    if matches!(draft.action, HookAction::ManagedFormatter { .. }) {
        ensure!(
            draft.event == HookEventKind::AfterFileEdit,
            "Managed formatter requires a committed file edit."
        );
    }
    Ok(())
}
pub(super) fn require_installation(
    draft: &HookDraft,
    installation: &HookInstallation,
) -> Result<()> {
    let supported = support(draft, installation);
    ensure!(
        supported.available,
        "Required hook cannot be admitted: {}",
        supported.reason
    );
    Ok(())
}
pub(super) fn require_attempt(
    draft: &HookDraft,
    request: &crate::runs::context::AdmittedRunRequest,
) -> Result<()> {
    let directory = match &draft.action {
        HookAction::Command { command }
        | HookAction::ManagedFormatter { command }
        | HookAction::Check {
            check: HookCheck::Command { command },
        } => Some(&command.directory_id),
        HookAction::Check {
            check: HookCheck::FileExists { directory_id, .. },
        } => Some(directory_id),
        _ => None,
    };
    if let Some(directory) = directory {
        ensure!(request.project_directory_id.as_ref() == Some(directory), "Required hook needs its exact admitted project binding; select that project or change the policy. No implicit scope expansion.");
    }
    Ok(())
}
pub fn support(draft: &HookDraft, installation: &HookInstallation) -> HookSupport {
    if !installation.events.contains(&draft.event) {
        return unavailable("This event can't run on this install yet.");
    }
    if !draft.filter.file_globs.is_empty()
        && draft
            .filter
            .tool_kinds
            .iter()
            .any(|kind| kind == "file_read")
    {
        return unavailable("File-filtered read hooks are not supported yet. Remove the file filter or choose file-edit tools.");
    }
    #[cfg(target_os = "linux")]
    if draft.failure_policy == HookFailurePolicy::Required
        && draft.event == HookEventKind::BeforeTool
        && (draft.filter.tool_kinds.is_empty()
            || draft
                .filter
                .tool_kinds
                .iter()
                .any(|kind| kind == "command_run"))
        && installation.native_command.is_none()
    {
        return unavailable("A required hook can't run shell commands on this install. Make it optional, or limit it to other tools.");
    }
    match &draft.action {
        HookAction::ManagedFormatter { command } if !command.secrets.is_empty() => unavailable("A formatter that uses secrets can't return edits. Remove its secrets to use it."),
        HookAction::Check { check: HookCheck::FileExists { .. } | HookCheck::FileRevisionUnchanged } => {
            if cfg!(unix) { HookSupport { available: true, reason: "Checks a file's state. It does not run linters or tests.".into() } }
            else { unavailable("File checks only work on Unix systems.") }
        }
        HookAction::Command { command } | HookAction::Check { check: HookCheck::Command { command } } | HookAction::ManagedFormatter { command } if !command.secrets.is_empty() && !installation.command_secrets => unavailable("Hooks can't use named secrets yet."),
        HookAction::Command { .. } | HookAction::Check { check: HookCheck::Command { .. } } if installation.command.is_some() => HookSupport { available: true, reason: "Runs the command without a sandbox, using Full access. The folder it starts in does not limit what it can touch.".into() },
        HookAction::Command { .. } | HookAction::Check { check: HookCheck::Command { .. } } => unavailable("Hook commands can't run on this install."),
        HookAction::ManagedFormatter { .. } if installation.formatter.is_some() => HookSupport { available: true, reason: "Formats file after agent edit; skips if changed again; unsaved editor changes never replaced. Output is limited to 256 KiB.".into() },
        HookAction::ManagedFormatter { .. } => unavailable("Formatter hooks can't run yet."),
        HookAction::ConnectorNotification { .. } if installation.notification.is_some() => HookSupport { available: true, reason: "Sends a short message through this bot's connector. Unconfirmed messages are not sent again.".into() },
        HookAction::ConnectorNotification { .. } => unavailable("This hook can't send messages to a connector yet."),
    }
}
fn unavailable(reason: &str) -> HookSupport {
    HookSupport {
        available: false,
        reason: reason.into(),
    }
}

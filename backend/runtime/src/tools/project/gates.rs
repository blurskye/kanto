//! Exact project-effect hooks. Prechecks run BEFORE the original lease so
//! commands do not recursively contend on that lease. Final eligibility plus
//! target CAS lives inside the original owned publication, never a second writer.
use super::*;
use crate::hooks::native::{self, NativeEffectPermit, NativeHooks};
use anyhow::{ensure, Result};
use kanto_contracts::{
    hooks::{HookEventKind, HookOriginalOutcome},
    projects::editor::{FileRevision, FileSnapshot, FileTarget},
};
use sha2::{Digest, Sha256};

struct CapturedFile {
    target: FileTarget,
    before: Option<String>,
    observed: bool,
}
pub(super) struct FileGate {
    hooks: NativeHooks,
    files: Vec<CapturedFile>,
    permits: Vec<NativeEffectPermit>,
    run: String,
    call: ToolCall,
}
pub(super) fn snapshot(target: FileTarget, content: String) -> FileSnapshot {
    FileSnapshot {
        target,
        revision: FileRevision(data_encoding::HEXLOWER.encode(&Sha256::digest(content.as_bytes()))),
        content,
    }
}
pub(super) async fn before_files(
    database: &Database,
    handles: &RuntimeHandles,
    request: &AdmittedRunRequest,
    run: &str,
    call: &ToolCall,
    paths: Vec<String>,
) -> Result<Option<FileGate>> {
    let hooks = native::captured(database, handles, request, run).await?;
    let Some(hooks) = hooks.filter(|hooks| hooks.observes_tool(&call.name)) else {
        return Ok(None);
    };
    ensure!(
        !paths.is_empty() && paths.len() <= 32,
        "Hook exact file targets exceed the existing edit bound."
    );
    let project = crate::projects::lease::selected_id()?
        .ok_or_else(|| anyhow::anyhow!("Hook file target requires frozen project."))?;
    let mut files = Vec::new();
    let mut permits = Vec::new();
    let mut unique = std::collections::HashSet::new();
    for path in paths {
        let normalized: std::path::PathBuf = crate::projects::Directory::writable_parts(&path)?
            .into_iter()
            .collect();
        let path = normalized.to_string_lossy().into_owned();
        if !unique.insert(path.clone()) {
            continue;
        }
        let target = FileTarget {
            project_directory_id: project.clone(),
            path: path.clone(),
        };
        ensure!(target.valid(), "Hook file target is invalid.");
        // An unavailable textual snapshot must not let a warning-only
        // registration prevent the original owner from executing. Required
        // revision checks refuse missing input, and required CAS refuses it at
        // publication; no unreadable bytes are invented as a real snapshot.
        let (before, observed) = match file_operation(move |dir| dir.read_optional(&path)).await {
            Ok(before) => (before, true),
            Err(_) => (None, false),
        };
        let file = before
            .clone()
            .map(|content| snapshot(target.clone(), content));
        let permit = hooks
            .gate(native::fingerprint_event(
                native::event(
                    run,
                    HookEventKind::BeforeTool,
                    &call.id,
                    Some(&call.name),
                    Some(target.clone()),
                    file,
                    true,
                    None,
                ),
                call,
            )?)
            .await?;
        files.push(CapturedFile {
            target,
            before,
            observed,
        });
        permits.push(permit);
    }
    Ok(Some(FileGate {
        hooks,
        files,
        permits,
        run: run.into(),
        call: call.clone(),
    }))
}
impl FileGate {
    pub(super) async fn recheck(&self) -> Result<()> {
        for permit in &self.permits {
            permit.recheck().await?;
        }
        Ok(())
    }
    /// This is a check in the EXISTING bounded owned mutator, not another lease
    /// or scheduler. The caller's abort cannot detach publication from its run
    /// claim. Live permit checks are part of RunFileAuthority BEFORE begin;
    /// only the original synchronous target CAS remains in begun publication.
    pub(super) fn check_locked(&self, directory: &crate::projects::Directory) -> Result<()> {
        if !self.permits.iter().any(NativeEffectPermit::required) {
            return Ok(());
        }
        for file in &self.files {
            ensure!(
                file.observed,
                "Required exact file snapshot is unavailable; no original publication."
            );
            ensure!(
                directory.read_optional(&file.target.path)? == file.before,
                "Exact file target changed while required hooks ran; no original edit published."
            );
        }
        Ok(())
    }
    pub(super) async fn after(&self, applied: &[(String, String)], outcome: HookOriginalOutcome) {
        for file in &self.files {
            let published = applied.iter().find(|(path, _)| path == &file.target.path);
            let (kind, captured, file_outcome) = match published {
                Some((_, content)) => (
                    HookEventKind::AfterFileEdit,
                    Some(snapshot(file.target.clone(), content.clone())),
                    HookOriginalOutcome::Succeeded,
                ),
                None => (HookEventKind::AfterTool, None, outcome),
            };
            let _ = self
                .hooks
                .observe(native::event(
                    &self.run,
                    kind,
                    &self.call.id,
                    Some(&self.call.name),
                    Some(file.target.clone()),
                    captured,
                    true,
                    Some(file_outcome),
                ))
                .await;
        }
    }
}

pub(super) async fn before_command(
    database: &Database,
    handles: &RuntimeHandles,
    request: &AdmittedRunRequest,
    run: &str,
    call: &ToolCall,
) -> Result<Option<(NativeHooks, NativeEffectPermit)>> {
    let hooks = native::captured(database, handles, request, run).await?;
    let Some(hooks) = hooks.filter(|hooks| hooks.observes_tool(&call.name)) else {
        return Ok(None);
    };
    let permit = hooks
        .gate(native::fingerprint_event(
            native::event(
                run,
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
        .await?;
    Ok(Some((hooks, permit)))
}

/// No successful project-owner post callback ran on this error branch. Join/
/// publication errors can leave effects uncertain, so never invent a failed
/// physical outcome merely from `ok == false`. Native cancellation stays distinct.
pub(super) async fn after_failure(
    database: &Database,
    handles: &RuntimeHandles,
    request: &AdmittedRunRequest,
    run: &str,
    call: &ToolCall,
    error: &anyhow::Error,
) {
    if let Ok(Some(hooks)) = native::captured(database, handles, request, run).await {
        let paths = match call.name.as_str() {
            "file_write" => call
                .arguments
                .get("path")
                .and_then(serde_json::Value::as_str)
                .map(|p| vec![p.to_owned()])
                .unwrap_or_default(),
            "file_patch" => serde_json::from_value::<EditFiles>(call.arguments.clone())
                .ok()
                .and_then(|edit| crate::projects::edits::patch::parse(&edit.patch).ok())
                .map(|ops| crate::projects::edits::patch::paths(&ops))
                .unwrap_or_default(),
            _ => vec![],
        };
        let mut targets = std::collections::BTreeSet::new();
        if let Some(project) = request.project_directory_id.as_ref() {
            for path in paths {
                if let Ok(parts) = crate::projects::Directory::writable_parts(&path) {
                    let normalized: std::path::PathBuf = parts.into_iter().collect();
                    let target = FileTarget {
                        project_directory_id: project.clone(),
                        path: normalized.to_string_lossy().into_owned(),
                    };
                    if target.valid() && targets.insert(target.path.clone()) {
                        let _ = hooks
                            .observe(native::event(
                                run,
                                HookEventKind::AfterTool,
                                &call.id,
                                Some(&call.name),
                                Some(target),
                                None,
                                true,
                                Some(failure_outcome(error)),
                            ))
                            .await;
                    }
                }
            }
        }
        if !targets.is_empty() {
            return;
        }
        let _ = hooks
            .observe(native::event(
                run,
                HookEventKind::AfterTool,
                &call.id,
                Some(&call.name),
                None,
                None,
                false,
                Some(failure_outcome(error)),
            ))
            .await;
    }
}
fn failure_outcome(error: &anyhow::Error) -> HookOriginalOutcome {
    if error
        .downcast_ref::<crate::runs::cancellation::RunCancelled>()
        .is_some()
    {
        HookOriginalOutcome::Cancelled
    } else if error.downcast_ref::<serde_json::Error>().is_some() {
        HookOriginalOutcome::Failed
    } else {
        HookOriginalOutcome::Unknown
    }
}
/// A background command that could not run or settle still ends its call.
pub(super) async fn after_command_failure(
    gate: &Option<(NativeHooks, NativeEffectPermit)>,
    run: &str,
    call: &ToolCall,
    error: &anyhow::Error,
) {
    if let Some((hooks, _)) = gate {
        let _ = hooks
            .observe(native::event(
                run,
                HookEventKind::AfterTool,
                &call.id,
                Some(&call.name),
                None,
                None,
                false,
                Some(failure_outcome(error)),
            ))
            .await;
    }
}
pub(super) async fn after_command(
    gate: &Option<(NativeHooks, NativeEffectPermit)>,
    run: &str,
    call: &ToolCall,
    result: &ProjectToolResult,
) {
    if let Some((hooks, _)) = gate {
        let _ = hooks
            .observe(native::event(
                run,
                HookEventKind::AfterTool,
                &call.id,
                Some(&call.name),
                None,
                None,
                false,
                Some(super::hook_outcome(result)),
            ))
            .await;
    }
}

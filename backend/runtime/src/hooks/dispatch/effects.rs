//! Builds bounded event metadata and invokes the installed command, formatter and connector owners.

use super::*;
use serde::Serialize;

#[derive(Serialize)]
struct Metadata<'a> {
    schema_version: u16,
    event_id: &'a str,
    event: HookEventKind,
    run_id: &'a Option<String>,
    tool_kind: &'a Option<String>,
    file: Option<FileMetadata<'a>>,
    original_outcome: Option<HookOriginalOutcome>,
    file_target: &'a Option<kanto_contracts::projects::editor::FileTarget>,
    intent_fingerprint: &'a Option<String>,
    file_targets_observable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    needs_you: &'a Option<NeedsYouPayload>,
}
#[derive(Serialize)]
struct FileMetadata<'a> {
    directory_id: &'a str,
    path: &'a str,
    disk_revision: &'a str,
}
pub(super) fn metadata(event: &HookEvent, capture: &q::CaptureRecord) -> Result<Vec<u8>> {
    let payload = serde_json::to_vec(&Metadata {
        schema_version: HOOK_SCHEMA_VERSION,
        event_id: &event.id,
        event: event.kind,
        run_id: &capture.run_id,
        tool_kind: &event.tool_kind,
        file_target: &event.file_target,
        intent_fingerprint: &event.intent_fingerprint,
        file: event.file.as_ref().map(|f| FileMetadata {
            directory_id: &f.target.project_directory_id,
            path: &f.target.path,
            disk_revision: &f.revision.0,
        }),
        original_outcome: event.original_outcome,
        file_targets_observable: event.file_targets_observable,
        needs_you: &event.needs_you,
    })?;
    ensure!(
        payload.len() <= MAX_METADATA_BYTES,
        "Hook metadata exceeds its byte bound."
    );
    Ok(payload)
}
pub(super) async fn execute(
    context: &HookContext,
    hook: &q::StoredHook,
    event: &HookEvent,
    invocation: &str,
    installation: &HookInstallation,
) -> Result<HookEffectResult> {
    current(context, hook).await?;
    let draft = &hook.definition.draft;
    let support = validation::support(draft, installation);
    ensure!(support.available, "Unsupported hook action.");
    let action_directory = match &draft.action {
        HookAction::Check {
            check: HookCheck::FileExists { directory_id, .. },
        } => Some(directory_id),
        HookAction::Command { command }
        | HookAction::ManagedFormatter { command }
        | HookAction::Check {
            check: HookCheck::Command { command },
        } => Some(&command.directory_id),
        _ => None,
    };
    // A Needs you hook is no part of an admitted run; its command's folder was authorized
    // when the hook was saved and is checked again by `current` above.
    if !context.capture.is_test && event.kind != HookEventKind::NeedsYou {
        if let Some(directory) = action_directory {
            ensure!(
                context.capture.directory_id.as_ref() == Some(directory),
                "Hook effect cannot expand the admitted run's exact project binding."
            );
        }
    }
    // Hooks are the person's own setup, so they run whatever access the chat has,
    // like hooks in other coding agents. The project binding above still applies.
    // Reserve before effects. No command, formatter or notification is exempt.
    (context.reserve)(draft.timeout_seconds).await?;
    current(context, hook).await?;
    let authority = effect_authority(context, hook);
    let stdin_metadata = metadata(event, &context.capture)?;
    match &draft.action {
        HookAction::Check {
            check: HookCheck::FileExists { directory_id, path },
        } => {
            #[cfg(unix)]
            {
                let projects =
                    crate::projects::Projects::new(context.resources.store.database.clone());
                let checkout = context.checkout_for(directory_id);
                let directory = super::effect_directory(
                    &projects,
                    context.principal.user_id(),
                    directory_id,
                    checkout.as_deref(),
                )
                .await?;
                current(context, hook).await?;
                let path = path.clone();
                let context_owned = context.clone();
                let hook_owned = hook.clone();
                let executor = tokio::runtime::Handle::current();
                let exists = tokio::task::spawn_blocking(move || {
                    executor.block_on(current(&context_owned, &hook_owned))?;
                    directory.file_exists(&path)
                })
                .await??;
                current(context, hook).await?;
                Ok(if exists {
                    HookEffectResult::Passed
                } else {
                    HookEffectResult::Denied
                })
            }
            #[cfg(not(unix))]
            {
                anyhow::bail!("File check unavailable.")
            }
        }
        HookAction::Check {
            check: HookCheck::FileRevisionUnchanged,
        } => {
            #[cfg(unix)]
            {
                let file = event
                    .file
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("No exact captured file target."))?;
                ensure!(
                    context.capture.directory_id.as_deref()
                        == Some(file.target.project_directory_id.as_str()),
                    "File event project differs from run."
                );
                let projects =
                    crate::projects::Projects::new(context.resources.store.database.clone());
                // An isolated worker's revision lives in its checkout, so read it there.
                let checkout = context.checkout_for(&file.target.project_directory_id);
                let latest = crate::projects::editor::open_in_checkout(
                    &projects,
                    &context.principal,
                    file.target.clone(),
                    checkout.as_deref(),
                )
                .await?;
                current(context, hook).await?;
                Ok(if latest.revision == file.revision {
                    HookEffectResult::Passed
                } else {
                    HookEffectResult::VersionConflict
                })
            }
            #[cfg(not(unix))]
            {
                anyhow::bail!("Revision check unavailable.")
            }
        }
        HookAction::Command { command }
        | HookAction::Check {
            check: HookCheck::Command { command },
        } => {
            let adapter = installation
                .command
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("Typed process owner unavailable."))?;
            adapter(HookCommandDispatch {
                invocation_id: invocation.into(),
                hook_id: hook.definition.id.clone(),
                principal: context.principal.clone(),
                command: command.clone(),
                stdin_metadata,
                timeout_seconds: draft.timeout_seconds,
                authority,
                checkout: context.checkout_for(&command.directory_id),
            })
            .await
        }
        HookAction::ManagedFormatter { command } => {
            let input = event
                .file
                .clone()
                .ok_or_else(|| anyhow::anyhow!("Formatter immutable input unavailable."))?;
            ensure!(
                context.capture.directory_id.as_deref()
                    == Some(input.target.project_directory_id.as_str()),
                "Formatter scope mismatch."
            );
            let adapter = installation
                .formatter
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("Guarded formatter publication unavailable."))?;
            // The adapter rechecks the captured disk revision under publication
            // custody; invoking an in-place formatter is forbidden.
            adapter(HookFormatterDispatch {
                invocation_id: invocation.into(),
                hook_id: hook.definition.id.clone(),
                principal: context.principal.clone(),
                command: command.clone(),
                stdin_metadata,
                input,
                timeout_seconds: draft.timeout_seconds,
                authority,
                checkout: context.checkout_for(&command.directory_id),
            })
            .await
        }
        HookAction::ConnectorNotification {
            bot_id,
            destination,
        } => {
            let binding = context.connectors.iter().find(|b| &b.bot_id == bot_id && &b.destination == destination && b.principal_id == context.principal.user_id() && context.capture.bot_id.as_ref() == Some(bot_id)).cloned()
                .ok_or_else(|| anyhow::anyhow!("Original permitted Bot connection binding unavailable. No current-mapping fallback."))?;
            let adapter = installation
                .notification
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("Connector owner unavailable."))?;
            adapter(HookNotificationDispatch {
                invocation_id: invocation.into(),
                principal: context.principal.clone(),
                binding,
                run_id: context.capture.run_id.clone(),
                event: event.kind,
                outcome: event.original_outcome,
                timeout_seconds: draft.timeout_seconds,
                authority,
            })
            .await
        }
    }
}

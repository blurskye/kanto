//! Connects Linux hooks to protected command execution, managed formatting and
//! connector notifications.
//! `command_installation`, `command_run` and `notification_adapter` build or run
//! these effects using the daemon's existing resources.
//! It does not define hook rules or run a separate command supervisor; `hooks`
//! owns the rules and `execution::command` owns subprocesses.
#![cfg(target_os = "linux")]
mod formatter;
mod notification;
use crate::{
    credentials::named::NamedSecrets,
    execution::command::{self, TypedInvocation},
    hooks::{effect_directory, HookCommandDispatch, HookEffectResult, HookInstallation},
    projects::Projects,
    resources::RuntimeResources,
};
use anyhow::{ensure, Result};
use kanto_contracts::{
    secrets::{SecretConsumerKind, SecretRef},
    tools::project::CommandStatus,
};
pub use notification::notification_adapter;
use std::{path::PathBuf, sync::Arc, time::Duration};

/// Installs the command, managed formatter and native command owners from the
/// daemon's existing resources. Connector notifications stay explicit: a hook
/// never opens one.
pub fn command_installation(resources: RuntimeResources) -> HookInstallation {
    let secrets = NamedSecrets::new(
        resources.store.database.clone(),
        resources.credentials.clone(),
    );
    let command_resources = resources.clone();
    let command_secrets = secrets.clone();
    let command = Arc::new(move |dispatch| {
        let resources = command_resources.clone();
        let secrets = command_secrets.clone();
        Box::pin(async move { run_command(&resources, secrets, dispatch).await })
            as crate::hooks::HookEffectFuture
    });
    let native_command: crate::hooks::NativeCommandAdapter =
        Arc::new(|dispatch: crate::hooks::NativeCommandDispatch| {
            Box::pin(async move {
                let authority = dispatch.authority;
                command::run_authorized(
                    &dispatch.owner,
                    dispatch.lease,
                    &dispatch.command,
                    authority,
                    dispatch.engine,
                    dispatch.cancelled,
                )
                .await
            })
        });
    HookInstallation {
        events: crate::hooks::installed_events(),
        command: Some(command),
        formatter: Some(formatter::adapter(resources, secrets)),
        notification: None,
        command_secrets: true,
        native_command: Some(native_command),
    }
}

pub async fn run_command(
    resources: &RuntimeResources,
    secrets: NamedSecrets,
    dispatch: HookCommandDispatch,
) -> Result<HookEffectResult> {
    match run_process(resources, secrets, dispatch).await {
        Ok(result) => Ok(classify(&result)),
        Err(error) if error.downcast_ref::<tokio::task::JoinError>().is_some() => {
            Ok(HookEffectResult::Unknown)
        }
        Err(error) => Err(error),
    }
}

/// Process output is PRIVATE and discarded by command/check hooks. Managed
/// formatter alone decodes its typed proposed-file response; no output, raw
/// errors, credentials or captured content is published to activity/events.
#[derive(Debug)]
pub(crate) enum HookSetupError {
    WorkingDirectory,
    FormatterProtocol,
}
impl std::fmt::Display for HookSetupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::WorkingDirectory => "Hook working directory is missing or unavailable; check the configured directory.",
            Self::FormatterProtocol => "Formatter must return schema_version=1 and formatted_content JSON within the output limit. Process output is withheld; no edit published.",
        })
    }
}
impl std::error::Error for HookSetupError {}

async fn run_process(
    resources: &RuntimeResources,
    secrets: NamedSecrets,
    dispatch: HookCommandDispatch,
) -> Result<command::CommandResult> {
    ensure!(
        !dispatch.hook_id.is_empty() && dispatch.hook_id.len() <= 128,
        "Accepted hook identity unavailable."
    );
    ensure!(
        !resources.handles.lifecycle.is_stopping(),
        "Runtime stopped; no hook command started."
    );
    (dispatch.authority)().await?;
    let principal = dispatch.principal;
    let checkout = dispatch.checkout;
    let project = dispatch.command.directory_id.clone();
    let projects = Projects::new(resources.store.database.clone());
    projects.authorize(&principal, &project).await?;
    let directory = Arc::new(
        effect_directory(
            &projects,
            principal.user_id(),
            &project,
            checkout.as_deref(),
        )
        .await?,
    );
    directory
        .check_directory(&dispatch.command.cwd)
        .map_err(|_| HookSetupError::WorkingDirectory)?;
    // Same physical lease, acquired before original effects take it. Never wait
    // recursively on a protected original effect and never create a second lock.
    let lease = directory.mutation_lease()?;
    let invocation = TypedInvocation::new(
        PathBuf::from(dispatch.command.executable),
        dispatch.command.arguments,
        dispatch.command.cwd,
        dispatch.stdin_metadata,
        u64::from(dispatch.timeout_seconds),
    )?;
    let bindings: Vec<_> = dispatch
        .command
        .secrets
        .into_iter()
        .map(|binding| {
            (
                binding.environment_name,
                SecretRef {
                    id: binding.secret_id,
                    revision: binding.expected_revision,
                },
            )
        })
        .collect();
    let hook_id = dispatch.hook_id;
    let authority = dispatch.authority;
    let before_spawn = {
        let authority = authority.clone();
        let lifecycle = resources.handles.lifecycle.clone();
        async move {
            ensure!(
                !lifecycle.is_stopping(),
                "Runtime stopped; no hook command started."
            );
            authority().await?;
            projects.authorize(&principal, &project).await?;
            let current = effect_directory(
                &projects,
                principal.user_id(),
                &project,
                checkout.as_deref(),
            )
            .await?;
            ensure!(
                directory.same_directory(&current)?,
                "Hook command project changed during preparation; no spawn."
            );
            let environment = if bindings.is_empty() {
                None
            } else {
                Some(
                    secrets
                        .resolve_environment(
                            principal.user_id(),
                            Some(&project),
                            SecretConsumerKind::HookEnvironment,
                            &hook_id,
                            &bindings,
                            crate::storage::unix_timestamp()? as i64,
                        )
                        .await?,
                )
            };
            authority().await?;
            ensure!(
                !lifecycle.is_stopping(),
                "Runtime stopped; no hook command started."
            );
            Ok(environment)
        }
    };
    let custody = authority.clone();
    let lifecycle = resources.handles.lifecycle.clone();
    let cancelled = async move {
        loop {
            tokio::select! { biased; _ = lifecycle.wait_for_stop() => return Ok(()), result = authority() => result?, }
            tokio::select! { biased; _ = lifecycle.wait_for_stop() => return Ok(()),
            _ = tokio::time::sleep(Duration::from_millis(25)) => {}, }
        }
    };
    command::run_typed(
        &resources.handles.lifecycle,
        lease,
        invocation,
        before_spawn,
        Some(custody),
        cancelled,
    )
    .await
}
fn classify(result: &command::CommandResult) -> HookEffectResult {
    if !result.outcome.cleanup_confirmed {
        return HookEffectResult::Unknown;
    }
    match result.outcome.status {
        CommandStatus::Exited if result.outcome.exit_code == Some(0) => HookEffectResult::Passed,
        CommandStatus::Exited
            if result.outcome.exit_code.is_some() || result.outcome.signal.is_some() =>
        {
            HookEffectResult::Denied
        }
        CommandStatus::TimedOut => HookEffectResult::TimedOut,
        CommandStatus::Cancelled => HookEffectResult::Cancelled,
        CommandStatus::OutputLimit | CommandStatus::Failed | CommandStatus::Exited => {
            HookEffectResult::Unknown
        }
    }
}
#[cfg(test)]
mod tests;

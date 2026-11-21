//! Captures and dispatches event hooks through the runtime's existing authority and effect owners.

use super::{configuration, filters, run_capture_id, validation};
use crate::{
    identity::Principal,
    projects::effect::LiveAuthority,
    resources::{OwnedWork, RuntimeResources},
    storage::db::{queries::hooks as q, Database, Transaction},
};
use anyhow::{ensure, Result};
use kanto_contracts::{hooks::*, projects::editor::FileSnapshot};
use std::{future::Future, pin::Pin, sync::Arc};

pub type HookEffectFuture = Pin<Box<dyn Future<Output = Result<HookEffectResult>> + Send>>;
pub type CommandAdapter = Arc<dyn Fn(HookCommandDispatch) -> HookEffectFuture + Send + Sync>;
pub type FormatterAdapter = Arc<dyn Fn(HookFormatterDispatch) -> HookEffectFuture + Send + Sync>;
pub type NotificationAdapter =
    Arc<dyn Fn(HookNotificationDispatch) -> HookEffectFuture + Send + Sync>;
/// Supplied only by daemon composition AFTER wiring every advertised event seam.
/// Default explicitly supports no enforcement path, not fabricated native coverage.
#[derive(Clone, Default)]
pub struct HookInstallation {
    pub events: Vec<HookEventKind>,
    pub command: Option<CommandAdapter>,
    pub formatter: Option<FormatterAdapter>,
    pub notification: Option<NotificationAdapter>,
    /// True only for the installed exact HookEnvironment consumer adapter.
    pub command_secrets: bool,
    #[cfg(target_os = "linux")]
    pub native_command: Option<super::NativeCommandAdapter>,
}
/// Output is classified by the EXISTING effect owner. No raw process output or
/// upstream body is accepted into public logs: malicious scripts can print secrets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HookEffectResult {
    Passed,
    Denied,
    TimedOut,
    Cancelled,
    Unknown,
    VersionConflict,
}
pub struct HookCommandDispatch {
    pub invocation_id: String,
    pub hook_id: String,
    pub principal: Principal,
    pub command: HookCommand,
    pub stdin_metadata: Vec<u8>,
    pub timeout_seconds: u16,
    pub authority: LiveAuthority,
    /// Isolated worker checkout (a path inside the project), or none for the project root.
    pub checkout: Option<String>,
}
pub struct HookFormatterDispatch {
    pub invocation_id: String,
    pub hook_id: String,
    pub principal: Principal,
    pub command: HookCommand,
    pub stdin_metadata: Vec<u8>,
    /// Exact immutable input, never a mutable file path for in-place formatting.
    pub input: FileSnapshot,
    pub timeout_seconds: u16,
    pub authority: LiveAuthority,
    /// Isolated worker checkout (a path inside the project), or none for the project root.
    pub checkout: Option<String>,
}
/// Captured from the connector owner at admission, never looked up by current Bot.
pub use crate::integrations::communication::BindingCapture as HookConnectorBinding;
pub struct HookNotificationDispatch {
    pub invocation_id: String,
    pub principal: Principal,
    pub binding: HookConnectorBinding,
    pub run_id: Option<String>,
    pub event: HookEventKind,
    pub outcome: Option<HookOriginalOutcome>,
    pub timeout_seconds: u16,
    pub authority: LiveAuthority,
}
// Backend adapters do not implement Debug: immutable input and commands can be private.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum HookOrigin {
    Native,
    Hook,
}
#[derive(Clone)]
pub(crate) struct HookEvent {
    pub id: String,
    pub kind: HookEventKind,
    pub origin: HookOrigin,
    pub tool_kind: Option<String>,
    pub file: Option<FileSnapshot>,
    /// Exact target exists even for a new file; absence is not an empty snapshot.
    pub file_target: Option<kanto_contracts::projects::editor::FileTarget>,
    pub intent_fingerprint: Option<String>,
    pub file_targets_observable: bool,
    pub original_outcome: Option<HookOriginalOutcome>,
    /// What a Needs you event is about; `None` for every other event.
    pub needs_you: Option<NeedsYouPayload>,
}
/// This is a reservation into the existing accepted work-tree limits, not a
/// second budget store. Timeout must fit the remaining accepted wall/CPU budget.
pub(crate) type HookBudgetReservation =
    Arc<dyn Fn(u16) -> crate::projects::effect::AuthorityFuture + Send + Sync>;
#[derive(Clone)]
pub(crate) struct HookContext {
    pub(super) resources: RuntimeResources,
    pub(super) principal: Principal,
    pub(super) capture: q::CaptureRecord,
    pub(super) live: LiveAuthority,
    pub(super) reserve: HookBudgetReservation,
    pub(super) tool_policy_revision: i64,
    pub(super) connectors: Vec<HookConnectorBinding>,
    pub(super) expected_event: Option<HookEventKind>,
    pub(super) background_job: bool,
    /// The isolated worker's checkout inside the run's project, when it has one.
    /// File checks and commands act on it instead of the project root.
    pub(super) checkout: Option<String>,
}

impl HookContext {
    /// An isolated worker's checkout applies only to effects on the run's own project.
    pub(super) fn checkout_for(&self, project: &str) -> Option<String> {
        self.checkout
            .clone()
            .filter(|_| self.capture.directory_id.as_deref() == Some(project))
    }
}

/// The folder a command runs in or a file check reads: the project root, or an
/// isolated worker's checkout inside it.
#[cfg(unix)]
pub(crate) async fn effect_directory(
    projects: &crate::projects::Projects,
    principal: &str,
    project: &str,
    checkout: Option<&str>,
) -> anyhow::Result<crate::projects::Directory> {
    let root = projects.open_frozen(principal, project).await?;
    match checkout {
        Some(path) => root.subdirectory(path, false),
        None => Ok(root),
    }
}

mod authority;
mod capture;
mod effects;
mod invocation;
mod needs_you;
mod notifications;
mod testing;

pub(crate) use capture::{for_run, freeze, freeze_delegated, freeze_installed, freeze_prepared};
pub(crate) use invocation::dispatch;
pub use invocation::recover;
pub use needs_you::needs_you;
pub use notifications::{require_notification_effect, require_notification_effect_in};
pub use testing::{test, TestRefused};

pub(super) use authority::current;
use authority::effect_authority;
use effects::{execute, metadata};
#[cfg(test)]
use invocation::settlement;

#[cfg(test)]
mod needs_you_tests;
#[cfg(test)]
mod notification_tests;
#[cfg(test)]
pub(crate) mod tests;

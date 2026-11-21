//! Native event orchestration, shared by the one loop and its exact effect owners.
//! Task-local scope is an explicitly captured per-attempt dependency, not global
//! selected-machine policy. Detached hook work receives owned copies explicitly.
use super::{
    dispatch::{self, HookContext},
    HookEvent, HookInstallation, HookOrigin,
};
use crate::{
    projects::effect::LiveAuthority,
    resources::{RuntimeHandles, RuntimeResources},
    runs::context::AdmittedRunRequest,
    storage::db::{queries::hooks as q, Database},
};
use anyhow::{ensure, Result};
use kanto_contracts::{
    hooks::*,
    projects::editor::{FileSnapshot, FileTarget},
};
use std::{future::Future, sync::Arc};

pub const NATIVE_EVENTS: [HookEventKind; 7] = [
    HookEventKind::BeforeRun,
    HookEventKind::BeforeTool,
    HookEventKind::AfterTool,
    HookEventKind::AfterFileEdit,
    HookEventKind::BeforeSuccess,
    HookEventKind::Finished,
    HookEventKind::Failed,
];

/// Every event an installation can run: the ones a run observes, and Needs you.
pub fn installed_events() -> Vec<HookEventKind> {
    let mut events = NATIVE_EVENTS.to_vec();
    events.push(HookEventKind::NeedsYou);
    events
}

pub fn run_capture_id(run_id: &str) -> String {
    format!("run:{run_id}")
}

#[derive(Debug)]
pub(crate) struct HookDenied;
impl std::fmt::Display for HookDenied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Required hook did not pass; original effect/success finalization was blocked. Earlier effects remain.")
    }
}
impl std::error::Error for HookDenied {}

#[derive(Clone)]
pub(crate) struct NativeHooks {
    resources: RuntimeResources,
    request: AdmittedRunRequest,
    run_id: String,
    installation: HookInstallation,
    owner: Option<Arc<crate::runs::coordinator::RunOwner>>,
    has_hooks: bool,
    tool_filters: Vec<Vec<String>>,
    events: Vec<HookEventKind>,
    #[cfg(unix)]
    directory: Option<Arc<crate::projects::Directory>>,
    /// Set on the after-command hooks of a background command, which can run
    /// after its starting run has ended.
    background_job: bool,
}
tokio::task_local! { static NATIVE: Option<NativeHooks>; static EFFECT: Option<NativeEffectPermit>; }

/// Carries the accepted pre-tool permit through the EXISTING dispatcher, not a
/// scheduler or grant. Each actual nonproject effect owner must consume this
/// callback at its LAST physical eligibility check. Merely carrying it is not
/// enforcement; detached bridges must explicitly propagate it as well.
pub(crate) fn scope_effect<T>(
    permit: Option<NativeEffectPermit>,
    future: impl Future<Output = T>,
) -> impl Future<Output = T> {
    // Box before building the scope, not inside an async wrapper's first poll.
    // Task-local installation/drop still occurs on each poll of the SAME task.
    EFFECT.scope(permit, Box::pin(future))
}
pub(crate) fn current_effect_authority() -> Option<LiveAuthority> {
    EFFECT
        .try_with(|permit| permit.as_ref().map(NativeEffectPermit::authority))
        .ok()
        .flatten()
}

pub(crate) fn scope<T>(
    hooks: Option<NativeHooks>,
    future: impl Future<Output = T>,
) -> impl Future<Output = T> {
    NATIVE.scope(hooks, Box::pin(future))
}

/// No fallback to today's definitions. Every installed attempt needs even its
/// empty captured set persisted at admission. Older direct entries with no hooks
/// remain valid; entries with saved policy but no scope fail before effects.
pub(crate) async fn load(
    resources: &RuntimeResources,
    request: &AdmittedRunRequest,
    run: &str,
    installation: &HookInstallation,
) -> Result<NativeHooks> {
    #[cfg(unix)]
    ensure!(request.connector_delegation.is_none(),
        "Connector hook capture requires the accepted protected Directory; ordinary capture cannot reopen it.");
    Box::pin(load_with_project(
        resources,
        request,
        run,
        installation,
        #[cfg(unix)]
        None,
    ))
    .await
}

/// Coordinator supplies the SAME accepted Arc, including its ProtectedFiles.
/// A reopened same-inode wrapper is not equivalent protection custody.
pub(crate) async fn load_with_project(
    resources: &RuntimeResources,
    request: &AdmittedRunRequest,
    run: &str,
    installation: &HookInstallation,
    #[cfg(unix)] accepted_project: Option<(String, Arc<crate::projects::Directory>)>,
) -> Result<NativeHooks> {
    ensure!(crate::runs::lifecycle::status(&resources.store.database, run).await? == Some(kanto_contracts::runs::RunLifecycleState::Running),
        "Native hook attempt scope must be captured from the live Running attempt, never a late terminal resource recapture.");
    let principal = request
        .execution_principal
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("Hook principal unavailable."))?;
    let mut tx = resources.store.database.transaction().await?;
    let capture = q::load_capture(&mut tx, principal, &run_capture_id(run)).await?
        .ok_or_else(|| anyhow::anyhow!("Native hooks were not captured at admission. No current-definition fallback is permitted."))?;
    ensure!(
        capture.run_id.as_deref() == Some(run) && !capture.is_test,
        "Hook run capture mismatch."
    );
    // Sender authority never becomes Principal::verified(owner,admin). Until
    // action-specific intersections exist, even warning effects are unsupported.
    ensure!(
        request.connector_delegation.is_none() || capture.hooks.is_empty(),
        "Delegated hook actions lack sealed action grants; reject before provider effects."
    );
    for hook in &capture.hooks {
        if hook.definition.draft.failure_policy == HookFailurePolicy::Required {
            super::validation::require_installation(&hook.definition.draft, installation)?;
            super::validation::require_attempt(&hook.definition.draft, request)?;
        }
    }
    tx.rollback().await?;
    if capture
        .hooks
        .iter()
        .any(|hook| hook.definition.draft.failure_policy == HookFailurePolicy::Required)
    {
        ensure!(crate::storage::db::queries::tasks::budget_eligible(&resources.store.database, run, false, crate::storage::unix_timestamp()? as i64).await?,
            "Required hook work-tree budget is unavailable; no provider dispatch. Admission must establish its real accepted shared budget.");
    }
    #[cfg(unix)]
    let directory = if let Some((id, directory)) = accepted_project {
        ensure!(
            request.project_directory_id.as_deref() == Some(id.as_str()),
            "Hook project differs from accepted protected custody."
        );
        ensure!(
            crate::projects::lease::selected_id()?.as_deref() == Some(id.as_str()),
            "Hook protected project is not the active physical run scope."
        );
        crate::projects::lease::with_project(|frozen| {
            ensure!(
                std::ptr::eq(frozen, directory.as_ref()),
                "Hook capture replaced the accepted protected Directory wrapper."
            );
            Ok(())
        })?;
        Some(directory)
    } else if let Some(authority) = &request.connector_delegation {
        ensure!(
            authority.restrictions.tools.is_empty(),
            "Connector file tools require original protected project custody."
        );
        None
    } else {
        match &request.project_directory_id {
            Some(id) => {
                let project = crate::projects::Projects::new(resources.store.database.clone())
                    .open_frozen(principal, id)
                    .await?;
                // An isolated worker runs in its checkout inside the project, so the
                // hook guards that same directory as the run's physical scope.
                let directory = Arc::new(match &request.worktree {
                    Some(tree) => project.subdirectory(&tree.path, false)?,
                    None => project,
                });
                if let Ok(Some(selected)) = crate::projects::lease::selected_id() {
                    ensure!(
                        &selected == id,
                        "Hook capture differs from physical run project."
                    );
                    crate::projects::lease::with_project(|frozen| {
                        ensure!(
                            frozen.same_directory(&directory)?,
                            "Hook project differs from physical run directory."
                        );
                        Ok(())
                    })?;
                }
                Some(directory)
            }
            None => None,
        }
    };
    Ok(NativeHooks {
        background_job: false,
        resources: resources.clone(),
        request: request.clone(),
        run_id: run.into(),
        installation: installation.clone(),
        owner: None,
        has_hooks: !capture.hooks.is_empty(),
        tool_filters: capture
            .hooks
            .iter()
            .filter(|hook| {
                matches!(
                    hook.definition.draft.event,
                    HookEventKind::BeforeTool
                        | HookEventKind::AfterTool
                        | HookEventKind::AfterFileEdit
                )
            })
            .map(|hook| hook.definition.draft.filter.tool_kinds.clone())
            .collect(),
        events: capture
            .hooks
            .iter()
            .map(|hook| hook.definition.draft.event)
            .collect(),
        #[cfg(unix)]
        directory,
    })
}

pub(crate) async fn absent(
    database: &Database,
    request: &AdmittedRunRequest,
    run: &str,
) -> Result<()> {
    let principal = request
        .execution_principal
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("Hook principal unavailable."))?;
    ensure!(
        !q::needs_scope(database, principal, run).await?,
        "Installed hook policy requires its frozen native event scope; no effect may bypass it."
    );
    Ok(())
}

pub(crate) async fn captured(
    database: &Database,
    handles: &RuntimeHandles,
    request: &AdmittedRunRequest,
    run: &str,
) -> Result<Option<NativeHooks>> {
    let hooks = NATIVE.try_with(Clone::clone).ok().flatten();
    if let Some(hooks) = &hooks {
        ensure!(
            hooks.belongs_to(handles, request, run),
            "Native hook scope belongs to another runtime/principal/attempt."
        );
    } else {
        absent(database, request, run).await?;
    }
    Ok(hooks)
}

/// Called BEFORE Git acquires its original mutation lease. Human Git cannot
/// bypass required saved gates by lacking a run/counter scope.
pub(crate) async fn before_git_mutation(
    resources: &RuntimeResources,
    principal: &crate::identity::Principal,
    request: &kanto_contracts::projects::git::GitApplyRequest,
) -> Result<Option<(NativeHooks, NativeEffectPermit)>> {
    let scope = &request.scope;
    let operation = &request.request_id;
    let captured = NATIVE.try_with(Clone::clone).ok().flatten();
    if let Some(hooks) = captured {
        ensure!(
            Arc::ptr_eq(
                &hooks.resources.handles.lifecycle,
                &resources.handles.lifecycle
            ) && crate::storage::db::queries::tasks::same_database(
                &hooks.resources.store.database,
                &resources.store.database
            ) && hooks.request.execution_principal.as_deref() == Some(principal.user_id())
                && hooks.request.project_directory_id.as_deref()
                    == Some(scope.project_directory_id.as_str())
                && scope
                    .chat_id
                    .is_none_or(|chat| chat == hooks.request.chat_id),
            "Git capture differs from runtime/principal/project."
        );
        if hooks.observes_tool("git_mutation") {
            let call = kanto_contracts::providers::wire::ToolCall {
                id: operation.clone(),
                name: "git_mutation".into(),
                arguments: serde_json::to_value(request)?,
            };
            let permit = hooks
                .gate(fingerprint_event(
                    event(
                        &hooks.run_id,
                        HookEventKind::BeforeTool,
                        operation,
                        Some("git_mutation"),
                        None,
                        None,
                        false,
                        None,
                    ),
                    &call,
                )?)
                .await?;
            return Ok(Some((hooks, permit)));
        }
        return Ok(None);
    }
    require_human_git(resources, principal, scope, operation).await?;
    Ok(None)
}
pub(crate) async fn require_human_git(
    resources: &RuntimeResources,
    principal: &crate::identity::Principal,
    scope: &kanto_contracts::projects::git::GitScope,
    operation: &str,
) -> Result<()> {
    let event = event(
        "human-git",
        HookEventKind::BeforeTool,
        operation,
        Some("git_mutation"),
        None,
        None,
        false,
        None,
    );
    for hook in q::applicable_git(
        &resources.store.database,
        principal.user_id(),
        &scope.project_directory_id,
        scope.chat_id,
    )
    .await?
    {
        if hook.definition.draft.failure_policy == HookFailurePolicy::Required
            && super::filters::matches(&hook.definition.draft, &event)?
        {
            anyhow::bail!("Required Git hook needs an accepted work/counter/event scope. Human Git has not installed that admission; no mutation started.");
        }
    }
    Ok(())
}

pub(crate) fn event_id(
    run: &str,
    kind: HookEventKind,
    operation: &str,
    path: Option<&str>,
) -> String {
    use sha2::{Digest, Sha256};
    let bytes = serde_json::to_vec(&(run, kind, operation, path)).expect("Primitive hook identity");
    data_encoding::HEXLOWER.encode(&Sha256::digest(bytes))
}
pub(crate) fn event(
    run: &str,
    kind: HookEventKind,
    operation: &str,
    tool: Option<&str>,
    target: Option<FileTarget>,
    file: Option<FileSnapshot>,
    observable: bool,
    outcome: Option<HookOriginalOutcome>,
) -> HookEvent {
    HookEvent {
        id: event_id(
            run,
            kind,
            operation,
            target.as_ref().map(|t| t.path.as_str()),
        ),
        kind,
        origin: HookOrigin::Native,
        tool_kind: tool.map(str::to_owned),
        file_target: target,
        file,
        intent_fingerprint: None,
        file_targets_observable: observable,
        original_outcome: outcome,
        needs_you: None,
    }
}

pub(crate) fn after_tool_event(
    run: &str,
    call: &kanto_contracts::providers::wire::ToolCall,
    outcome: kanto_contracts::runs::ToolOutcome,
) -> HookEvent {
    let outcome = match outcome {
        kanto_contracts::runs::ToolOutcome::Success => HookOriginalOutcome::Succeeded,
        kanto_contracts::runs::ToolOutcome::Failure
        | kanto_contracts::runs::ToolOutcome::BlockedByRule
        | kanto_contracts::runs::ToolOutcome::CommandExitNonzero => HookOriginalOutcome::Failed,
        kanto_contracts::runs::ToolOutcome::Unknown => HookOriginalOutcome::Unknown,
    };
    event(
        run,
        HookEventKind::AfterTool,
        &call.id,
        Some(&call.name),
        None,
        None,
        false,
        Some(outcome),
    )
}

pub(crate) fn fingerprint_event(
    mut event: HookEvent,
    call: &kanto_contracts::providers::wire::ToolCall,
) -> Result<HookEvent> {
    use sha2::{Digest, Sha256};
    event.intent_fingerprint =
        Some(data_encoding::HEXLOWER.encode(&Sha256::digest(serde_json::to_vec(&call.arguments)?)));
    Ok(event)
}

#[derive(Clone)]
pub(crate) struct NativeEffectPermit {
    context: HookContext,
    hooks: Vec<q::StoredHook>,
}
impl NativeEffectPermit {
    /// Only eligibility checks; NEVER executes another hook while the original
    /// effect holds its physical lease. Captured activation rejects disable-enable
    /// A-B-A. Frozen definition edits stay bound; no grants are added.
    pub(crate) async fn recheck(&self) -> Result<()> {
        (self.context.live)().await?;
        for hook in &self.hooks {
            Box::pin(dispatch::current(&self.context, hook)).await?;
        }
        (self.context.live)().await
    }
    /// Keep the accepted hook activations, but let a chat-owned command outlive its run.
    pub(crate) async fn for_background_command(self, hooks: &NativeHooks) -> Result<Self> {
        let context = hooks
            .for_background_command()
            .context(HookEventKind::BeforeTool)
            .await?;
        Ok(Self {
            context,
            hooks: self.hooks,
        })
    }
    pub(crate) fn required(&self) -> bool {
        !self.hooks.is_empty()
    }
    pub(crate) fn authority(&self) -> LiveAuthority {
        let permit = self.clone();
        Arc::new(move || {
            let permit = permit.clone();
            Box::pin(async move { permit.recheck().await })
        })
    }
}

impl NativeHooks {
    pub(crate) fn git_after_event(
        &self,
        operation: &str,
        outcome: HookOriginalOutcome,
    ) -> HookEvent {
        event(
            &self.run_id,
            HookEventKind::AfterTool,
            operation,
            Some("git_mutation"),
            None,
            None,
            false,
            Some(outcome),
        )
    }
    pub(crate) fn policy_revision(&self) -> i64 {
        self.request.tool_policy_revision.unwrap_or(0)
    }
    pub(crate) fn dependencies(&self) -> (RuntimeResources, HookInstallation) {
        (self.resources.clone(), self.installation.clone())
    }
    pub(crate) fn retain_owner(
        mut self,
        owner: Option<Arc<crate::runs::coordinator::RunOwner>>,
    ) -> Self {
        self.owner = owner;
        self
    }
    pub(crate) fn belongs_to(
        &self,
        handles: &RuntimeHandles,
        request: &AdmittedRunRequest,
        run: &str,
    ) -> bool {
        Arc::ptr_eq(&self.resources.handles.lifecycle, &handles.lifecycle)
            && self.run_id == run
            && self.request == *request
    }
    /// The same hooks for the after-command observation of a background command.
    pub(crate) fn for_background_command(&self) -> Self {
        Self {
            background_job: true,
            ..self.clone()
        }
    }
    pub(crate) fn observes_event(&self, event: HookEventKind) -> bool {
        self.events.contains(&event)
    }
    pub(crate) fn observes_tool(&self, kind: &str) -> bool {
        self.tool_filters
            .iter()
            .any(|kinds| kinds.is_empty() || kinds.iter().any(|tool| tool == kind))
    }
    #[cfg(target_os = "linux")]
    pub(crate) fn native_command_adapter(&self) -> Option<super::NativeCommandAdapter> {
        self.installation.native_command.clone()
    }
    async fn context(&self, kind: HookEventKind) -> Result<HookContext> {
        #[cfg(not(any(test, feature = "test-support")))]
        ensure!(
            !self.has_hooks || self.owner.is_some(),
            "Native hook execution requires the existing physical run-owner claim."
        );
        let terminal =
            matches!(kind, HookEventKind::Finished | HookEventKind::Failed) || self.background_job;
        let database = self.resources.store.database.clone();
        let run = self.run_id.clone();
        let reserve = Arc::new(move |seconds| {
            let database = database.clone();
            let run = run.clone();
            Box::pin(async move {
                ensure!(crate::storage::db::queries::tasks::reserve_budget(&database, &run, seconds, terminal, crate::storage::unix_timestamp()? as i64).await?,
                    "No remaining accepted work-tree tool/deadline budget; hook effect was not started. Chat-only unbounded budgets are not invented.");
                Ok(())
            }) as crate::projects::effect::AuthorityFuture
        });
        if !terminal {
            crate::runs::cancellation::ensure_not_cancelled(
                &self.resources.store.database,
                &self.run_id,
                &self.resources.handles.lifecycle,
            )
            .await?;
        }
        let mut context = Box::pin(dispatch::for_run(
            &self.resources,
            &self.request,
            &self.run_id,
            &run_capture_id(&self.run_id),
            kind,
            self.background_job,
            reserve,
        ))
        .await?;
        let original = context.live.clone();
        // Capture on the caller BEFORE detached invocation. Terminal events
        // have their own committed scope and must not inherit a closed tool.
        let inherited = if terminal {
            None
        } else {
            crate::tools::dispatch::current_effect_authority()
        };
        let database = self.resources.store.database.clone();
        let run = self.run_id.clone();
        let lifecycle = self.resources.handles.lifecycle.clone();
        let owner = self.owner.clone();
        #[cfg(unix)]
        let directory = self.directory.clone();
        let principal = self.request.execution_principal.clone();
        let project = self.request.project_directory_id.clone();
        #[cfg(unix)]
        let worktree = self.request.worktree.as_ref().map(|tree| tree.path.clone());
        // Finalization itself does not spend a slot; each actual hook does.
        context.live = Arc::new(move || {
            let original = original.clone();
            let inherited = inherited.clone();
            let database = database.clone();
            let run = run.clone();
            let lifecycle = lifecycle.clone();
            let owner = owner.clone();
            #[cfg(unix)]
            let directory = directory.clone();
            let principal = principal.clone();
            let project = project.clone();
            #[cfg(unix)]
            let worktree = worktree.clone();
            Box::pin(async move {
                let _physical_run_owner = owner;
                if let Some(authority) = &inherited {
                    authority().await?;
                }
                if !terminal {
                    crate::runs::cancellation::ensure_not_cancelled(&database, &run, &lifecycle)
                        .await?;
                }
                original().await?;
                #[cfg(unix)]
                if let (Some(directory), Some(principal), Some(project)) =
                    (directory, principal, project)
                {
                    let current = crate::projects::Projects::new(database.clone())
                        .open_frozen(&principal, &project)
                        .await?;
                    // An isolated worker's hook guards its checkout, so compare that folder.
                    let current = match &worktree {
                        Some(path) => current.subdirectory(path, false)?,
                        None => current,
                    };
                    ensure!(
                        directory.same_directory(&current)?,
                        "Frozen hook project grant changed; no effect may target its replacement."
                    );
                }
                original().await?;
                if let Some(authority) = inherited {
                    authority().await?;
                }
                Ok(())
            })
        });
        Ok(context)
    }
    pub(crate) async fn observe(&self, event: HookEvent) -> Result<HookGateView> {
        if !self.has_hooks {
            return Ok(HookGateView {
                allowed: true,
                invocations: vec![],
                explanation: "No hooks in the accepted capture.".into(),
            });
        }
        // The dispatcher embeds the installed action arms. Keep that original
        // borrowed leaf out of the enclosing file/native scope's concrete frame.
        let context = Box::pin(self.context(event.kind)).await?;
        Box::pin(dispatch::dispatch(&context, event, &self.installation)).await
    }
    pub(crate) async fn gate(&self, event: HookEvent) -> Result<NativeEffectPermit> {
        ensure!(
            self.request.connector_delegation.is_none(),
            "Delegated hook permit requires sealed grant intersection, not a Principal."
        );
        ensure!(
            event.kind.is_gate(),
            "Only a pre-effect event produces a permit."
        );
        let context = Box::pin(self.context(event.kind)).await?;
        let view = Box::pin(dispatch::dispatch(
            &context,
            event.clone(),
            &self.installation,
        ))
        .await?;
        crate::runs::cancellation::ensure_not_cancelled(
            &self.resources.store.database,
            &self.run_id,
            &self.resources.handles.lifecycle,
        )
        .await?;
        if !view.allowed {
            return Err(HookDenied.into());
        }
        let mut hooks = Vec::new();
        for hook in &context.capture.hooks {
            if hook.definition.draft.failure_policy == HookFailurePolicy::Required
                && super::filters::matches(&hook.definition.draft, &event)?
            {
                hooks.push(hook.clone());
            }
        }
        let permit = NativeEffectPermit { context, hooks };
        permit.recheck().await?;
        Ok(permit)
    }
    pub(crate) fn lifecycle_event(
        &self,
        kind: HookEventKind,
        outcome: Option<HookOriginalOutcome>,
    ) -> HookEvent {
        event(
            &self.run_id,
            kind,
            "lifecycle",
            None,
            None,
            None,
            true,
            outcome,
        )
    }
}

#[cfg(test)]
mod allocation_tests;

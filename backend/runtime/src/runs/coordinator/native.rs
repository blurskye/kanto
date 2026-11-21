//! The native model/tool loop and its run-context construction and captured dependencies.

use super::output::{
    batch_fingerprint, bounded, loop_recovery_prompt, promote_orphaned_thinking,
    repeated_tool_cycle,
};
use super::ownership::RunOwner;
use super::{persist_message, resolve_runtimes, RunContext};
use crate::credentials::store::CredentialStore;
use crate::hooks::native::NativeHooks;
use crate::runs::cancellation::RunCancelled;
use crate::runs::context::AdmittedRunRequest;
use crate::runs::execution::send_turn;
use crate::storage::db::Database;
use crate::tools::invocation;
use base64::Engine as _;
use futures_util::StreamExt;
use kanto_contracts::providers::wire::{
    ChatContentPart, ChatMessage, ChatRole, ToolCall, ToolDefinition,
};
use kanto_contracts::runs::{AgentEvent, ToolOutcome};
use kanto_contracts::tools::{ProjectToolResult, ToolPresentation};
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::Instant;

/// Most independent tool calls one model turn runs at once.
const MAX_PARALLEL_TOOL_CALLS: usize = 8;

impl<'a> RunContext<'a> {
    pub fn new(
        database: &'a Database,
        data_dir: &std::path::Path,
        credential_store: &CredentialStore,
        credentials: &crate::credentials::CredentialCustody,
        handles: crate::resources::RuntimeHandles,
    ) -> Self {
        Self {
            database,
            data_dir: data_dir.to_path_buf(),
            credential_store: credential_store.clone(),
            credentials: credentials.clone(),
            handles,
            run_owner: None,
            chat_budget_policy: None,
            admission_caller: None,
            engine_caller: None,
            dispatched: false,
            accepted_connector: None,
            hook_runtime: None,
            hook_attempts: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            web_fetch_addresses: crate::tools::web_fetch::public_only,
        }
    }

    pub fn with_hooks(
        mut self,
        resources: crate::resources::RuntimeResources,
        installation: crate::hooks::HookInstallation,
    ) -> Self {
        self.hook_runtime = Some((resources, installation));
        self
    }

    /// Installed by the actual chat product-policy owner. Missing policy is an
    /// explained admission refusal, never an implicit unlimited/default budget.
    pub fn with_chat_budget_policy(
        mut self,
        policy: crate::runs::admission::ChatBudgetPolicy,
    ) -> Self {
        self.chat_budget_policy = Some(policy);
        self
    }

    pub fn with_authenticated_admission(
        mut self,
        caller: crate::identity::caller::AuthenticatedCaller,
    ) -> Self {
        self.admission_caller = Some(caller);
        self
    }

    pub(crate) fn with_accepted_connector(
        mut self,
        accepted: Arc<crate::runs::admission::delegated_connectors::AcceptedConnectorRun>,
    ) -> Self {
        self.accepted_connector = Some(accepted);
        self
    }

    pub(crate) fn chat_budget_policy(
        &self,
    ) -> anyhow::Result<&crate::runs::admission::ChatBudgetPolicy> {
        self.chat_budget_policy.as_ref().ok_or_else(|| anyhow::anyhow!(
            "Ordinary chat budget policy is not installed. Configure the runtime's model/tool/elapsed limits before accepting work; no implicit unlimited budget was granted."
        ))
    }

    /// Retains this exact installed dependency set for the single occurrence
    /// timer's common acceptance callback. No provider loop or lazy root lookup.
    pub fn schedule_admission(
        &self,
    ) -> anyhow::Result<crate::schedules::admission::ScheduleAdmission> {
        self.admission_hook_installation()?;
        let database = self.database.clone();
        let data_dir = self.data_dir.clone();
        let credential_store = self.credential_store.clone();
        let credentials = self.credentials.clone();
        let handles = self.handles.clone();
        let hooks = self.hook_dependencies();
        Ok(Arc::new(move |principal, submission| {
            let database = database.clone();
            let data_dir = data_dir.clone();
            let credential_store = credential_store.clone();
            let credentials = credentials.clone();
            let handles = handles.clone();
            let hooks = hooks.clone();
            Box::pin(async move {
                let _admission = handles.lifecycle.try_admit().ok_or_else(|| {
                    anyhow::anyhow!("Runtime stopped before scheduled preparation.")
                })?;
                let context = RunContext::new(
                    &database,
                    &data_dir,
                    &credential_store,
                    &credentials,
                    handles,
                )
                .with_hook_dependencies(hooks);
                let prepared = match submission.scheduled_workflow() {
                    Some(pin) => {
                        crate::workflows::prepare_scheduled(
                            &context,
                            &principal,
                            submission.intent(),
                            pin,
                        )
                        .await?
                    }
                    None => {
                        crate::runs::admission::prepare_agent_chat(
                            &database,
                            &data_dir,
                            &credential_store,
                            &credentials,
                            &context.handles,
                            &principal,
                            submission.intent().request.clone(),
                            crate::runs::admission::AdmissionScope::Independent,
                        )
                        .await?
                        .request
                    }
                };
                crate::tasks::admit_scheduled(&context, &principal, &submission, prepared).await
            })
        }))
    }

    /// Admission freezes only this installation, never another store's policy.
    pub(crate) fn admission_hook_installation(
        &self,
    ) -> anyhow::Result<Option<&crate::hooks::HookInstallation>> {
        match &self.hook_runtime {
            Some((resources, installation)) => {
                anyhow::ensure!(
                    Arc::ptr_eq(&resources.handles.lifecycle, &self.handles.lifecycle)
                        && crate::storage::db::queries::tasks::same_database(
                            &resources.store.database,
                            self.database
                        )
                        && resources.data_dir == self.data_dir,
                    "Hook installation belongs to another runtime/store."
                );
                Ok(Some(installation))
            }
            None => Ok(None),
        }
    }
    /// Capture before child task spawn. Installation is not parent run authority.
    pub(crate) fn hook_dependencies(
        &self,
    ) -> Option<(
        crate::resources::RuntimeResources,
        crate::hooks::HookInstallation,
    )> {
        self.hook_runtime.clone()
    }
    pub(crate) fn with_hook_dependencies(
        mut self,
        dependencies: Option<(
            crate::resources::RuntimeResources,
            crate::hooks::HookInstallation,
        )>,
    ) -> Self {
        self.hook_runtime = dependencies;
        self
    }
    pub(crate) async fn inherit_active_hooks(
        mut self,
        request: &AdmittedRunRequest,
        run: &str,
    ) -> anyhow::Result<Self> {
        if let Some(hooks) =
            crate::hooks::native::captured(self.database, &self.handles, request, run).await?
        {
            self.hook_runtime = Some(hooks.dependencies());
        }
        self.admission_hook_installation()?;
        // A run started by a tool call keeps the engine caller and the dispatch state of
        // the run that called. Outside a tool call neither is known, so both stay unset.
        if let Some(calling) = invocation::current_tool_run() {
            if self.engine_caller.is_none() {
                self.engine_caller = calling.caller;
            }
            self.dispatched = calling.dispatched;
        }
        Ok(self)
    }

    /// Capture before preparation/credential waits or detached provider work.
    /// Actual provider owners consume this at EVERY physical request; model
    /// reservations remain with the existing effect owner, never this callback.
    pub(crate) fn provider_effect_authority(
        &self,
        request: &AdmittedRunRequest,
        run: &str,
    ) -> crate::projects::effect::LiveAuthority {
        let database = self.database.clone();
        let lifecycle = self.handles.lifecycle.clone();
        let request = request.clone();
        let run = run.to_owned();
        Arc::new(move || {
            let database = database.clone();
            let lifecycle = lifecycle.clone();
            let request = request.clone();
            let run = run.clone();
            Box::pin(async move {
                crate::runs::cancellation::ensure_not_cancelled(&database, &run, &lifecycle)
                    .await?;
                crate::policy::access::require_bound(&database, &request, &run, request.chat_id)
                    .await?;
                crate::extensions::bindings::require_captured_instructions(
                    &database, &request, &run,
                )
                .await?;
                // Recheck after instruction/authority reads: neither a revoked
                // run nor a fresh same-ID resource revives the captured effect.
                crate::policy::access::require_bound(&database, &request, &run, request.chat_id)
                    .await?;
                crate::runs::cancellation::ensure_not_cancelled(&database, &run, &lifecycle).await
            })
        })
    }

    pub(crate) fn remember_hook_attempt(
        &self,
        request: &AdmittedRunRequest,
        run: &str,
        hooks: crate::hooks::native::NativeHooks,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            hooks.belongs_to(&self.handles, request, run),
            "Hook attempt belongs to another runtime/principal/request."
        );
        let mut attempts = self
            .hook_attempts
            .lock()
            .map_err(|_| anyhow::anyhow!("Hook attempt custody unavailable."))?;
        anyhow::ensure!(
            !attempts.contains_key(run),
            "Native hook attempt is already retained; no replacement scope or automatic replay."
        );
        attempts.insert(run.to_owned(), hooks);
        Ok(())
    }

    /// Attach the run-owner authority the caller already acquired. The same
    /// `Arc` may be cloned into provider cleanup; the physical file lock stays
    /// held until the last clone drops.
    pub(crate) fn with_run_owner(mut self, owner: Option<Arc<RunOwner>>) -> Self {
        self.run_owner = owner;
        self
    }

    /// A borrowed view of this context that shares provider cleanup's physical
    /// owner. Used where the caller received the context by reference.
    pub(crate) fn with_owner_ref(&self, owner: Option<Arc<RunOwner>>) -> RunContext<'_> {
        RunContext {
            database: self.database,
            data_dir: self.data_dir.clone(),
            credential_store: self.credential_store.clone(),
            credentials: self.credentials.clone(),
            handles: self.handles.clone(),
            run_owner: owner,
            chat_budget_policy: self.chat_budget_policy.clone(),
            admission_caller: self.admission_caller.clone(),
            engine_caller: self.engine_caller.clone(),
            dispatched: self.dispatched,
            accepted_connector: self.accepted_connector.clone(),
            hook_runtime: self.hook_runtime.clone(),
            hook_attempts: self.hook_attempts.clone(),
            web_fetch_addresses: self.web_fetch_addresses,
        }
    }

    /// The physical owner handle this context may share with provider cleanup.
    pub(crate) fn run_owner(&self) -> Option<Arc<RunOwner>> {
        self.run_owner.clone()
    }
}

pub(super) async fn run_native<'run, 'db: 'run>(
    context: &'run RunContext<'db>,
    request: AdmittedRunRequest,
    run_id: &'run str,
    depth: i64,
) -> anyhow::Result<super::RunOutput> {
    // A stored snapshot without frozen pins/instructions/catalog/configuration
    // is not admitted authority. Fail closed here as well as at recovery so a
    // direct loop entry can never resolve today's defaults for a stored run.
    anyhow::ensure!(
        crate::runs::service::incomplete_snapshot_reason(&request).is_none(),
        "This run's saved settings are incomplete. Send a new message."
    );
    let forward = crate::runs::service::load_execution(context.database, run_id)
        .await?
        .and_then(|(_, _, parent, _, _)| parent)
        .zip(request.agent_id.clone());
    anyhow::ensure!(
        request
            .attachment_ids
            .iter()
            .all(|id| request.attachments.iter().any(|a| &a.file.id == id)),
        "Run has no authorized attachment manifest; submit a new explicit run."
    );
    let chat_id = request.chat_id;
    let access_scope = crate::policy::access::captured(&request)?;
    let mut context_parts = vec![if request.project_directory_id.is_none() {
        if request.bot_id.is_some() {
            "This run has no project folder yet. For file or command work, use list_projects and choose one with set_chat_project. The choice binds this run and is saved for later messages. Ask the user only if no suitable project exists.".to_owned()
        } else {
            "This run has no project folder, so file and command tools are unavailable. Ask the user to open a project if you need one.".to_owned()
        }
    } else if crate::storage::db::queries::conversations::chat_tools::scratch_workspace(
        context.database,
        chat_id,
    )
    .await?
    .as_deref()
        == request.project_directory_id.as_deref()
    {
        "This chat has no project, so file and command tools work in a private scratch folder for this chat. Paths are relative to it.".to_owned()
    } else {
        "This run has a selected project. Filesystem paths are relative to that directory. Keep that project; do not switch directories during this run.".to_owned()
    }];
    if let Some(goal) = request.goal.as_ref().filter(|goal| goal.value.is_some()) {
        context_parts.push(format!(
            "Current user goal (revision {}):\n{}\nKeep a todo list for this goal with todo_write. If you stop while todos are still pending or in progress, you are sent back to work; mark an item blocked, with a reason, only when you need the user.",
            goal.revision,
            goal.value.as_deref().unwrap_or_default()
        ));
    }
    context_parts.push(crate::policy::access::context(access_scope, &request).to_owned());
    // Only explicitly selected frozen bundles; exact text never replaced by a
    // current catalog load. Current eligibility is rechecked before inference.
    let bundle_context =
        crate::extensions::bindings::instruction_context(&request.instruction_bundles);
    if !bundle_context.is_empty() {
        context_parts.push(bundle_context);
    }
    // Context owner keeps disabled memory disabled and refuses delegated recall
    // without sealed memory grants. No synthetic sender Principal or downloads.
    if let Some(memory) =
        crate::memory::service::for_run(context, &request, run_id, request.memory_settings.as_ref())
            .await?
    {
        context_parts.push(memory);
    }

    let (mut messages, mut restored_native) = crate::runs::context::transcript(
        context.database,
        &context.data_dir,
        &context.handles.blobs,
        &request,
        context_parts.join("\n\n"),
    )
    .await?;
    if !request.attachment_ids.is_empty() {
        let attachments = request
            .attachments
            .iter()
            .filter(|a| request.attachment_ids.contains(&a.file.id))
            .map(|a| a.file.clone())
            .collect::<Vec<_>>();
        let references = attachments
            .iter()
            .map(|attachment| {
                format!(
                    "- {} ({}, {} bytes): {}",
                    attachment.name, attachment.content_type, attachment.size, attachment.id
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let mut attachment_message = ChatMessage::text(
            ChatRole::User,
            format!(
                "Uploaded files:\n{references}\nUse read_attachment for UTF-8 text, or encoding=base64 for bounded exact binary bytes. Only supported images are supplied as native image input. Audio, video, PDF and other binary files are not automatically transcribed or understood; use appropriate authorized tools and never claim to have inspected content from its filename alone."
            ),
        );
        attachment_message.injected = true;
        let mut persisted_attachment_message = attachment_message.clone();
        for attachment in attachments
            .iter()
            .filter(|attachment| attachment.is_image())
        {
            let bytes = crate::attachments::service::run_bytes(
                context.database,
                &context.data_dir,
                &context.handles.blobs,
                &request,
                &attachment.id,
            )
            .await?;
            attachment_message
                .content_parts
                .push(ChatContentPart::Image {
                    media_type: attachment.content_type.clone(),
                    data: base64::engine::general_purpose::STANDARD.encode(bytes),
                });
            persisted_attachment_message
                .content_parts
                .push(ChatContentPart::ImageUrl {
                    url: format!("attachment://{}", attachment.id),
                });
        }
        persist_message(
            context.database,
            chat_id,
            "provider_context",
            "",
            Some(&persisted_attachment_message),
        )
        .await?;
        messages.push(attachment_message);
    }
    let runtimes = resolve_runtimes(
        context,
        request
            .execution_principal
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("Run has no authenticated provider authority."))?,
        request.preferred_provider_id.as_deref(),
        request.preferred_model_id.as_deref(),
        request.preferred_account_id.as_deref(),
    )
    .await?;
    anyhow::ensure!(
        runtimes
            .iter()
            .all(|r| Some(r.catalog_revision) == request.catalog_revision),
        "Account catalog changed after submission; choose the current model explicitly."
    );
    let selected = runtimes
        .first()
        .ok_or_else(|| anyhow::anyhow!("Provider runtime unavailable."))?;
    if request.fresh_retry.is_none() {
        crate::storage::db::queries::runs::provider_sessions::require_selection(
            context.database,
            chat_id,
            &selected.principal_id,
            &selected.provider_id,
            &selected
                .accounts
                .first()
                .ok_or_else(|| anyhow::anyhow!("The selected account isn't available."))?
                .id,
            selected
                .model_ids
                .first()
                .ok_or_else(|| anyhow::anyhow!("The selected model isn't available."))?,
        )
        .await?;
    }
    let adapter = crate::providers::adapters::find_adapter(
        &selected.provider_id,
        &selected
            .accounts
            .first()
            .map(|a| a.method.as_str())
            .unwrap_or_default(),
    )
    .ok_or_else(|| anyhow::anyhow!("Selected provider is unavailable."))?;
    let model = selected
        .models
        .iter()
        .find(|m| selected.model_ids.first() == Some(&m.id))
        .ok_or_else(|| anyhow::anyhow!("The selected model isn't available."))?;
    if crate::providers::session::capability(adapter, model)?.is_some() {
        return super::session::run_session(context, &request, selected, messages, run_id, depth)
            .await;
    }
    let tool_set = crate::tools::registry::declared_tools(
        context.database,
        &context.credentials,
        &context.handles.provider_operations,
        &request,
    )
    .await?;
    let mut base_tools = tool_set.direct;
    let deferred_tools = tool_set.deferred;
    // A worker at the depth limit cannot start a memory agent, so it is not offered those tools.
    if depth >= crate::runs::children::MAX_SUBAGENT_DEPTH {
        base_tools.retain(|tool| !matches!(tool.name.as_str(), "ask_memory" | "tell_memory"));
    }
    if depth == 0
        && crate::storage::db::queries::runs::questions::eligible(context.database, run_id).await?
    {
        // Both wait on the person and keep their own tool permission.
        if crate::policy::access::permits_agent_tool(&request, "ask_user") {
            base_tools.push(crate::tools::ask_user::definition());
        }
        if crate::policy::access::permits_agent_tool(&request, "show") {
            base_tools.push(crate::tools::show::definition());
        }
    }
    let (_, mut tools) = turn_tools(context, &request, &base_tools, &deferred_tools).await?;
    if messages
        .iter()
        .any(|m| m.native.as_ref().is_some_and(|n| n.checkpoint.is_some()))
        && !crate::runs::compaction::replay_supported(
            context,
            &request,
            runtimes
                .first()
                .ok_or_else(|| anyhow::anyhow!("Compaction runtime unavailable."))?,
            &messages,
            &tools,
        )?
    {
        (messages, restored_native) = crate::runs::context::harness_transcript(
            context.database,
            &context.data_dir,
            &context.handles.blobs,
            &request,
        )
        .await?;
    }
    let mut tool_batch_history = Vec::new();
    let mut batches_since_loop_warning = 0usize;
    let runtime = runtimes
        .first()
        .ok_or_else(|| anyhow::anyhow!("Runtime unavailable."))?;
    let model_id = runtime
        .model_ids
        .first()
        .ok_or_else(|| anyhow::anyhow!("Model unavailable."))?;
    let model = runtime
        .models
        .iter()
        .find(|model| &model.id == model_id)
        .ok_or_else(|| anyhow::anyhow!("Model unavailable."))?;
    let context_window = Some(crate::runs::compaction::prompt_budget(
        model,
        request.model_settings.max_output_tokens,
    ));
    // Saved usage has no exact pending-prefix anchor (history/model/instructions
    // may have changed). Start with an estimate; anchor only this run's replies.
    let mut measured_context = None;
    let mut last_compaction = None;
    let mut tail = crate::runs::tail::Tail::load(context.database, &request).await?;
    let script_calls = std::sync::atomic::AtomicUsize::new(0);

    let provider_authority = context.provider_effect_authority(&request, run_id);
    let mut turn_number = 0usize;
    let mut todos_written = false;
    loop {
        crate::runs::cancellation::ensure_not_cancelled(
            context.database,
            run_id,
            &context.handles.lifecycle,
        )
        .await?;
        if let Some(note) =
            super::goal::stop_at_turn_limit(context, &request, run_id, depth, turn_number).await?
        {
            return Ok(note.into());
        }
        messages.extend(crate::tasks::steering::apply(context.database, run_id, false).await?);
        messages.extend(
            crate::runs::root_reports::apply_for_run(
                context.database,
                Some(&context.credentials),
                chat_id,
                request.fresh_retry.as_ref().map(|_| run_id),
            )
            .await?,
        );
        turn_number = turn_number.saturating_add(1);
        let turn_index = turn_number - 1;
        let declared_tools;
        (declared_tools, tools) =
            turn_tools(context, &request, &base_tools, &deferred_tools).await?;
        // Reading the tail file is an effect: the run's admitted grants, including its
        // project directory, must still hold before the file is read or saved to the chat.
        crate::runs::service::require_current_authority(context.database, run_id).await?;
        tail.inject(
            context,
            run_id,
            &request,
            chat_id,
            turn_index,
            &mut messages,
        )
        .await?;
        provider_authority().await?;
        // Fresh tool output may exceed the estimate right after compaction.
        // Let that turn reach the provider; definite rejection still has bounded recovery.
        if restored_native
            || last_compaction != Some(turn_index.saturating_sub(1))
                && crate::runs::compaction::needed_with_preferences(
                    Some(crate::runs::compaction::pending_tokens(
                        &messages,
                        &tools,
                        measured_context.as_ref(),
                    )),
                    context_window,
                    &request
                        .configuration
                        .as_ref()
                        .ok_or_else(|| anyhow::anyhow!("Captured configuration unavailable."))?
                        .preferences
                        .context,
                )
                && crate::runs::compaction::can_fit_compacted(
                    &messages,
                    &tools,
                    context_window.unwrap_or(crate::providers::DEFAULT_CONTEXT_WINDOW),
                )
        {
            messages = crate::runs::compaction::compact(
                context, &request, runtime, &tools, &messages, run_id,
            )
            .await?;
            restored_native = false;
            last_compaction = Some(turn_index);
        }
        let mut overflow_retried = false;
        let mut turn = loop {
            provider_authority().await?;
            let result = send_turn(
                context,
                &runtimes,
                &messages,
                &tools,
                request.thinking_variant,
                request.speed_variant,
                run_id,
                chat_id,
                turn_number,
                forward
                    .as_ref()
                    .map(|(parent, agent)| (parent.as_str(), agent.as_str())),
            )
            .await;
            match result {
                Err(error)
                    if !overflow_retried
                        && error
                            .downcast_ref::<crate::providers::inference::ProviderHttpError>()
                            .is_some_and(|e| e.context_too_long) =>
                {
                    overflow_retried = true;
                    messages = crate::runs::compaction::compact(
                        context, &request, runtime, &tools, &messages, run_id,
                    )
                    .await?;
                    last_compaction = Some(turn_index);
                }
                result => break result?,
            }
        };
        let promoted = promote_orphaned_thinking(&mut turn);
        let context_tokens = turn.context_tokens;
        let response = turn.response;

        if promoted {
            // The promotion decision alone is not proof that the received
            // reasoning was stored. The assistant row and completion markers commit
            // together, so a crash leaves either no marker (recovery reads the
            // durable deltas) or the text and its marker.
            let assistant_message = ChatMessage {
                injected: false,
                role: ChatRole::Assistant,
                content: response.text.clone(),
                content_parts: Vec::new(),
                tool_calls: Vec::new(),
                tool_call_id: None,
                tool_name: None,
                native: None,
            };
            messages.push(assistant_message.clone());
            crate::storage::db::queries::runs::reasoning::persist_promoted_answer(
                context.database,
                run_id,
                &response.text,
                &serde_json::to_string(&assistant_message)?,
            )
            .await?;
        } else {
            // The reasoning row and its segment receipt commit atomically; an
            // empty turn still records the boundary marker.
            crate::storage::db::queries::runs::reasoning::persist_thinking_segment(
                context.database,
                run_id,
                &turn.thinking,
            )
            .await?;
            if !response.text.trim().is_empty() || !response.tool_calls.is_empty() {
                let assistant_message = ChatMessage {
                    injected: false,
                    role: ChatRole::Assistant,
                    content: response.text.clone(),
                    content_parts: Vec::new(),
                    tool_calls: response.tool_calls.clone(),
                    tool_call_id: None,
                    tool_name: None,
                    native: turn.replay,
                };
                messages.push(assistant_message.clone());
                crate::storage::db::queries::runs::reasoning::persist_answer_segment(
                    context.database,
                    run_id,
                    &response.text,
                    Some(&serde_json::to_string(&assistant_message)?),
                )
                .await?;
            } else {
                crate::storage::db::queries::runs::reasoning::persist_answer_segment(
                    context.database,
                    run_id,
                    "",
                    None,
                )
                .await?;
            }
        }
        measured_context = context_tokens
            .filter(|tokens| *tokens > 0)
            .map(|tokens| (tokens, messages.len(), tools.clone()));
        crate::runs::events::append_event(
            context.database,
            run_id,
            &AgentEvent::TurnCompleted { turn: turn_number },
        )
        .await?;
        if response.text.trim().is_empty() && response.tool_calls.is_empty() {
            if request.voice_call.is_some() {
                // A press can cancel audio before any answer arrives. The media
                // owner waits for release's steering commit before ending that
                // response; consume it here before rejecting the empty answer.
                // The next native turn still passes every stop/budget/effect gate.
                let steering =
                    crate::tasks::steering::apply(context.database, run_id, false).await?;
                if !steering.is_empty() {
                    messages.extend(steering);
                    continue;
                }
            }
            anyhow::bail!("Provider stopped before producing a final answer.");
        }
        if response.tool_calls.is_empty() {
            match super::closing::after_answer(
                context,
                &request,
                run_id,
                depth,
                &response.text,
                todos_written,
            )
            .await?
            {
                super::closing::AfterAnswer::Finish(completed_goal) => {
                    if depth == 0 {
                        Box::pin(crate::runs::title::generate(
                            context, &request, runtime, run_id,
                        ))
                        .await;
                    }
                    return Ok(super::RunOutput {
                        answer: response.text,
                        completed_goal,
                    });
                }
                super::closing::AfterAnswer::Continue(updates) => {
                    messages.extend(updates);
                    continue;
                }
            }
        }

        tool_batch_history.push(batch_fingerprint(&response.tool_calls));
        if tool_batch_history.len() > 9 {
            tool_batch_history.remove(0);
        }
        batches_since_loop_warning = batches_since_loop_warning.saturating_add(1);
        let repeated_cycle = repeated_tool_cycle(&tool_batch_history);

        let turn = ToolTurn {
            context,
            request: &request,
            run_id,
            depth,
            turn: turn_number,
            script_calls: &script_calls,
            declared_tools: &declared_tools,
        };

        let mut calls = response.tool_calls.into_iter().peekable();
        while let Some(first) = calls.next() {
            let mut batch = vec![first];
            if crate::policy::access::parallel_safe(&batch[0]) {
                while batch.len() < MAX_PARALLEL_TOOL_CALLS
                    && calls
                        .peek()
                        .is_some_and(crate::policy::access::parallel_safe)
                {
                    batch.push(calls.next().expect("peeked tool call"));
                }
            }
            // Polled in this task to keep the task-local hook and effect scopes.
            // Each result is recorded once every earlier call in the batch is
            // recorded, so a finished call can wait for a slower earlier sibling.
            // Every call settles before an error or stop propagates.
            // The calls keep running while a result is recorded. A call can hold a
            // SQLite transaction across its own awaits, and the record's commit
            // waits for that transaction. If the calls stopped being polled here,
            // the record would wait out the busy timeout and fail.
            let mut settling: futures_util::stream::FuturesOrdered<_> =
                batch.into_iter().map(|call| turn.run_call(call)).collect();
            let (finished_tx, mut finished_rx) =
                tokio::sync::mpsc::unbounded_channel::<anyhow::Result<FinishedToolCall>>();
            let mut batch_error = None;
            let settle = async move {
                while let Some(finished) = settling.next().await {
                    if finished_tx.send(finished).is_err() {
                        break;
                    }
                }
            };
            // Boxed: joined inline, the record step's transaction and hook futures
            // make the batch future too large for a debug test thread's stack.
            let record = Box::pin(async {
                while let Some(finished) = finished_rx.recv().await {
                    let FinishedToolCall {
                        call,
                        result,
                        tool_message,
                        presentation,
                        outcome,
                        duration_ms,
                        project_effect,
                        hooks,
                    } = match finished {
                        Ok(finished) => finished,
                        Err(error) => {
                            batch_error.get_or_insert(error);
                            continue;
                        }
                    };
                    // The transcript row, its provider replay and the ToolResult event
                    // commit together, in model call order: a failed event write must
                    // not leave a result row that recovery would then answer a second time.
                    // A failed write must not drop the batch's other calls while they are
                    // still settling: keep recording them and return the first error after.
                    if let Err(error) = crate::runs::events::record_tool_result(
                        context.database,
                        run_id,
                        chat_id,
                        &call,
                        &result,
                        &tool_message.content,
                        &presentation,
                        outcome,
                        duration_ms,
                    )
                    .await
                    {
                        batch_error.get_or_insert(error);
                        continue;
                    }
                    messages.push(tool_message);
                    todos_written |= saved_todos(&call.name, &result.output, outcome);
                    if !project_effect {
                        if let Some(hooks) = &hooks {
                            // Original result is durable first. An after-event error
                            // cannot turn an accepted tool effect into a rollback.
                            if hooks
                                .observe(crate::hooks::native::after_tool_event(
                                    run_id, &call, outcome,
                                ))
                                .await
                                .is_err()
                            {
                                tracing::warn!(
                                    run_id,
                                    "After-tool observation is unconfirmed; original tool result remains committed."
                                );
                            }
                        }
                    }
                }
            });
            tokio::join!(settle, record);
            // A cancelled sibling must not discard results that already settled.
            if let Some(error) = batch_error {
                return Err(error);
            }
            crate::runs::cancellation::ensure_not_cancelled(
                context.database,
                run_id,
                &context.handles.lifecycle,
            )
            .await?;
        }
        if let Some(period) = repeated_cycle.filter(|period| batches_since_loop_warning >= *period)
        {
            let mut warning =
                ChatMessage::text(ChatRole::SystemUpdate, loop_recovery_prompt(period));
            warning.injected = true;
            messages.push(warning);
            batches_since_loop_warning = 0;
        }
    }
}

/// The tools this turn can call and the list sent to the model. Besides the
/// base set, it has the deferred tools this chat has loaded with `tool_search`,
/// and the job tools while this principal has commands or retained output in the chat.
pub(crate) async fn turn_tools(
    context: &RunContext<'_>,
    request: &AdmittedRunRequest,
    base: &[ToolDefinition],
    deferred: &[ToolDefinition],
) -> anyhow::Result<(Vec<ToolDefinition>, Vec<ToolDefinition>)> {
    let mut declared = base.to_vec();
    if request.chat_id > 0 {
        if !deferred.is_empty() {
            let loaded = crate::storage::db::queries::conversations::chat_tools::loaded_tools(
                context.database,
                request.chat_id,
            )
            .await?;
            declared.extend(
                deferred
                    .iter()
                    .filter(|tool| loaded.contains(&tool.name))
                    .cloned(),
            );
        }
        if let Some(principal) = request.execution_principal.as_deref() {
            if crate::storage::db::queries::background_jobs::has_owned(
                context.database,
                request.chat_id,
                principal,
            )
            .await?
            {
                declared.extend(crate::tools::registry::job_tools(request));
            }
        }
    }
    let mut sent = crate::tools::codemode::expose(request, declared.clone());
    sent.sort_by(|a, b| a.name.cmp(&b.name));
    Ok((declared, sent))
}

/// Borrowed values shared by one model turn's tool calls. Calls in a parallel
/// batch copy this; each still runs its own dispatch path.
#[derive(Clone, Copy)]
struct ToolTurn<'run, 'db> {
    context: &'run RunContext<'db>,
    request: &'run AdmittedRunRequest,
    run_id: &'run str,
    depth: i64,
    turn: usize,
    script_calls: &'run AtomicUsize,
    declared_tools: &'run [ToolDefinition],
}

/// A call whose dispatch has settled. The caller writes its transcript row and
/// events in model order, as soon as every earlier call in the batch is written.
/// Whether a finished call saved the todo list: directly, or inside an `exec` program.
fn saved_todos(tool: &str, output: &str, outcome: ToolOutcome) -> bool {
    match tool {
        "todo_write" => outcome == ToolOutcome::Success,
        "exec" => serde_json::from_str::<serde_json::Value>(output)
            .ok()
            .and_then(|audit| audit["calls"].as_array().cloned())
            .is_some_and(|calls| {
                calls
                    .iter()
                    .any(|c| c["name"] == "todo_write" && c["ok"] == true)
            }),
        _ => false,
    }
}

struct FinishedToolCall {
    call: ToolCall,
    result: ProjectToolResult,
    tool_message: ChatMessage,
    presentation: ToolPresentation,
    outcome: ToolOutcome,
    duration_ms: u64,
    project_effect: bool,
    hooks: Option<NativeHooks>,
}

impl ToolTurn<'_, '_> {
    /// Runs one call through the normal validation, hook, event, budget and
    /// cancellation path. It returns the result without recording it.
    async fn run_call(self, call: ToolCall) -> anyhow::Result<FinishedToolCall> {
        let ToolTurn {
            context,
            request,
            run_id,
            depth,
            turn,
            script_calls,
            declared_tools,
        } = self;

        // Effect-time revocation gate: the tool run may have lost its
        // principal, task, project or bot grant while the previous turn was
        // in flight. Nothing runs for a denied call; the loop returns an
        // error so lifecycle settles the attempt honestly.
        crate::runs::service::require_current_authority(context.database, run_id).await?;
        let mut presentation = crate::tools::presentation::for_request(&call, request).await;
        let target = presentation.target.clone();
        let started_presentation_json = serde_json::to_string(&presentation).ok();
        crate::runs::events::append_event(
            context.database,
            run_id,
            &AgentEvent::ToolStarted {
                call_id: call.id.clone(),
                name: call.name.clone(),
                target: target.clone(),
                presentation_json: started_presentation_json,
            },
        )
        .await?;
        crate::runs::lifecycle::update_phase(
            context.database,
            run_id,
            crate::runs::lifecycle::RunPhase::Tool,
            turn as i64,
        )
        .await?;
        crate::runs::cancellation::ensure_not_cancelled(
            context.database,
            run_id,
            &context.handles.lifecycle,
        )
        .await?;
        let started_at = Instant::now();
        let project_effect = invocation::is_project_effect(&call);
        let hooks =
            crate::hooks::native::captured(context.database, &context.handles, request, run_id)
                .await?;
        // Project effects gate inside their exact-target owner, before its
        // lease. Other native tools are conservatively unobservable files.
        let permit = invocation::before_tool_permit(hooks.as_ref(), run_id, &call).await?;
        let site = invocation::ToolSite {
            database: context.database,
            data_dir: &context.data_dir,
            credential_store: &context.credential_store,
            credentials: &context.credentials,
            handles: &context.handles,
            request,
            run_id,
            depth,
            script_calls,
            declared: declared_tools,
            web_fetch_addresses: context.web_fetch_addresses,
            tool_run: invocation::ToolRun {
                model_turn: Some(self.turn),
                caller: context.engine_caller.clone(),
                dispatched: context.dispatched,
            },
        };
        let result = match invocation::run_settled(&site, &call, permit).await? {
            crate::execution::ToolCompletion::Settled(result) => result,
            crate::execution::ToolCompletion::Cancelled => {
                return Err(RunCancelled.into());
            }
        };
        let duration_ms = invocation::elapsed_ms(started_at);
        invocation::finish_presentation(
            context.database,
            &context.credentials,
            request,
            run_id,
            &call,
            &mut presentation,
            &result,
            duration_ms,
        )
        .await?;
        let tool_message = ChatMessage {
            injected: false,
            role: ChatRole::Tool,
            content: if matches!(
                call.name.as_str(),
                "exec"
                    | "web_fetch"
                    | "file_read"
                    | "command_output"
                    | "ask_user"
                    | "show"
                    | "subagent_list"
            ) {
                // These tools already page or bound their output (file_read pages at
                // 50 KiB and gives the next offset); keep their JSON and every user
                // answer whole instead of cutting it mid-way.
                crate::tools::presentation::inference_output(&call, &result).into_owned()
            } else {
                bounded(&crate::tools::presentation::inference_output(
                    &call, &result,
                ))
            },
            content_parts: Vec::new(),
            tool_calls: Vec::new(),
            tool_call_id: Some(call.id.clone()),
            tool_name: Some(call.name.clone()),
            native: None,
        };
        let outcome = invocation::outcome(request, &call, &result);
        Ok(FinishedToolCall {
            call,
            result,
            tool_message,
            presentation,
            outcome,
            duration_ms,
            project_effect,
            hooks,
        })
    }
}

#[cfg(test)]
mod todo_tests {
    use super::*;

    #[test]
    fn a_todo_write_inside_a_program_counts_only_when_it_succeeded() {
        let ran = r#"{"calls":[{"name":"file_read","ok":true},{"name":"todo_write","ok":true}]}"#;
        let rejected = r#"{"calls":[{"name":"todo_write","ok":false}]}"#;
        assert!(saved_todos("exec", ran, ToolOutcome::Success));
        assert!(!saved_todos("exec", rejected, ToolOutcome::Success));
        assert!(!saved_todos("file_read", ran, ToolOutcome::Success));
        assert!(saved_todos("todo_write", "", ToolOutcome::Success));
        assert!(!saved_todos("todo_write", "", ToolOutcome::Failure));
    }
}

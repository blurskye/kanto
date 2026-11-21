//! A provider-driven session inside Kanto's common run lifecycle. The provider
//! owns its inference/context loop; the existing MCP lease is the only tool writer.
use super::{RunContext, RuntimeCandidate};
use crate::providers::adapters::claude::agent_sdk::input::{
    content, private_directory, sdk_environment,
};
use crate::providers::adapters::claude::{self as claude, AccessToken};
use crate::providers::{
    pools,
    session::{SessionCompletion, SessionEvent, SessionOpen},
};
use crate::runs::context::AdmittedRunRequest;
use crate::storage::db::queries::runs::provider_sessions as sessions;
use anyhow::{ensure, Context, Result};
use kanto_contracts::providers::{
    pools::ModelSelection,
    wire::{ChatContentPart, ChatMessage, ChatRole},
};
use kanto_contracts::runs::AgentEvent;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio::sync::oneshot;

pub(super) async fn run_session(
    context: &RunContext<'_>,
    request: &AdmittedRunRequest,
    runtime: &RuntimeCandidate,
    messages: Vec<ChatMessage>,
    run: &str,
    depth: i64,
) -> Result<super::RunOutput> {
    #[cfg(unix)]
    {
        let capture = context.capture_provider_context();
        let request = request.clone();
        let runtime = runtime.clone();
        let run = run.to_owned();
        let project = crate::projects::lease::captured_slot()?;
        let hooks =
            crate::hooks::native::captured(context.database, &context.handles, &request, &run)
                .await?;
        // An abandoned API/execution waiter requests cleanup; it never owns the
        // provider pump or releases the physical run-owner while it persists output.
        let (_waiter, abandoned) = oneshot::channel::<()>();
        let task = context
            .handles
            .lifecycle
            .spawn(
                crate::resources::OwnedWork::ProviderStream,
                Some(run.clone()),
                async move {
                    let context = capture.borrowed();
                    crate::projects::lease::scope_run_owner(
                        context.run_owner(),
                        crate::projects::lease::scope_retained(
                            project,
                            crate::hooks::native::scope(
                                hooks,
                                run_inner(
                                    &context, &request, &runtime, messages, &run, depth, abandoned,
                                ),
                            ),
                        ),
                    )
                    .await
                },
            )
            .context("Runtime stopped before provider session ownership registered.")?;
        task.await
            .context("Provider session owner did not join; its outcome is unconfirmed.")?
    }
    #[cfg(not(unix))]
    {
        let _ = (context, request, runtime, messages, run, depth);
        anyhow::bail!("Claude SDK sessions require the supported Linux runtime.")
    }
}

#[cfg(unix)]
async fn run_inner(
    context: &RunContext<'_>,
    request: &AdmittedRunRequest,
    runtime: &RuntimeCandidate,
    messages: Vec<ChatMessage>,
    run: &str,
    depth: i64,
    mut abandoned: oneshot::Receiver<()>,
) -> Result<super::RunOutput> {
    use crate::providers::adapters::claude::agent_sdk::packaging;
    let account = runtime
        .accounts
        .first()
        .context("Choose an account for this connection.")?;
    let adapter = crate::providers::adapters::find_adapter(&runtime.provider_id, &account.method)
        .context("Session adapter disappeared.")?;
    let model_id = runtime
        .model_ids
        .first()
        .context("Session exact model is missing.")?;
    let model = runtime
        .models
        .iter()
        .find(|m| &m.id == model_id)
        .context("Session catalog model is missing.")?;
    let provider = crate::providers::session::capability(adapter, model)?
        .context("Session capability disappeared.")?;
    let account = runtime
        .accounts
        .first()
        .context("Session API-key account is missing.")?;
    crate::storage::db::queries::tasks::require_session_budget(context.database, run).await?;
    crate::providers::model_settings::validate_selection(
        &runtime.provider_id,
        adapter.connection_method(),
        model,
        &request.model_settings,
        request.thinking_variant,
    )?;
    // Claude Code applies the run's effort with --effort; the SDK has no such control.
    let cli = account.method == "claude_code";
    let effort = if cli {
        crate::providers::adapters::claude::claude_code::effort(request.thinking_variant)?
    } else {
        ensure!(
            request
                .thinking_variant
                .is_none_or(|v| v == crate::providers::ThinkingVariant::Default),
            "SDK reasoning overrides are unavailable; choose the model default explicitly."
        );
        None
    };
    ensure!(
        request.speed_variant.is_none_or(|v| matches!(
            v,
            crate::providers::SpeedVariant::Default | crate::providers::SpeedVariant::Normal
        )),
        "SDK speed overrides are unavailable; choose the model default explicitly."
    );
    if cli {
        crate::providers::adapters::claude::claude_code::readiness().await?;
    } else {
        packaging::readiness(&context.data_dir).await?;
    }
    let authority = context.provider_effect_authority(request, run);
    (authority)().await?;
    let network = crate::providers::inference::network::capture(
        context.database,
        &context.credentials,
        &context.handles.provider_operations,
        &runtime.principal_id,
        &runtime.provider_id,
        Some(&account.id),
    )
    .await?;
    let environment = sdk_environment(&network)?;
    // Kanto tools own project access. Claude Code starts in the run's project
    // folder, so its environment note names that project. Auto has no project
    // until a turn selects one, so it keeps the chat's stable private folder,
    // the same one the SDK path uses, and a session never changes folder.
    let cwd = match request.project_directory_id().filter(|_| cli) {
        Some(project) => {
            crate::projects::Projects::new(context.database.clone())
                .frozen_root(&runtime.principal_id, project)
                .await?
        }
        None => {
            let private = context
                .data_dir
                .join("provider-session-workspaces")
                .join(request.chat_id.to_string());
            private_directory(&private)?;
            private
        }
    };
    // Every session method signs in through Kanto. The sign-in rotates first when it
    // is close to expiry, so the process starts with a token that lasts the launch margin.
    let sign_in = launch_sign_in(context, &account.id, adapter, &network, &authority).await?;
    let tools = SessionTools::open(context, request, run).await?;
    let system = request
        .instructions
        .as_deref()
        .context("Captured Kanto instructions are missing.")?
        .to_owned();
    let selected = if let Some(selected) = &request.selected_pool {
        selected.clone()
    } else {
        let give_up =
            std::time::Instant::now() + crate::runs::execution::stream::operation::CAPACITY_WAIT;
        loop {
            (authority)().await?;
            match pools::admit_selection(
                context.database,
                &runtime.principal_id,
                ModelSelection::Direct {
                    provider_id: runtime.provider_id.clone(),
                    account_id: account.id.clone(),
                    model_id: model.id.clone(),
                    protocol: model.protocol,
                },
                pools::EngineRouting::ExactOnly,
            )
            .await
            {
                Ok(selected) => break selected,
                Err(error) => {
                    crate::runs::execution::stream::operation::report_model_gone(
                        context, run, &error,
                    )
                    .await?;
                    crate::runs::execution::stream::operation::wait_or_fail(
                        context, run, give_up, error,
                    )
                    .await?
                }
            }
        }
    };
    selected.require_session_limits()?;
    let exact = pools::ExactRoute {
        provider_id: runtime.provider_id.clone(),
        account_id: account.id.clone(),
        model_id: model.id.clone(),
        protocol: model.protocol,
    };
    let mut required = selected.requirements();
    required.tools = true;
    if messages.iter().flat_map(|m| &m.content_parts).any(|p| {
        matches!(
            p,
            ChatContentPart::Image { .. } | ChatContentPart::ImageUrl { .. }
        )
    }) {
        if !required.input_modalities.iter().any(|m| m == "image") {
            required.input_modalities.push("image".into());
        }
    }
    let compatibility = data_hash(&json!({
        "principal":runtime.principal_id,"provider":runtime.provider_id,"account":account.id,"model":model.id,
        "cwd":cwd,"cwd_identity":crate::projects::Directory::identity(cwd.to_str().context("Session directory is not UTF-8.")?)?,
        "system":system,"runtime":provider.runtime_compatibility(),"key":data_hash(&account.id),
        "mode":request.mode,"access":request.access_scope,"agent":request.agent_id,"settings":request.model_settings,
        "instructions":request.project_context,"bundles":request.instruction_bundles,
        "tools":tools.tools.captured_tools(),"allowed":request.allowed_tools,
        "tool_accounts":request.tool_accounts,"installed_tools":request.installed_tools,
        "tool_policy_revision":request.tool_policy_revision,"scripting":crate::tools::codemode::scripting(request),
    }));
    // Validate the exact encoded prompt before changing a retained session.
    let retained_boundary = sessions::input_boundary(context.database, request).await?;
    let resume = retained_boundary.is_some();
    let (rows, input_boundary) = sessions::portable_since(
        context.database,
        request.chat_id,
        request
            .fresh_retry
            .as_ref()
            .map_or(retained_boundary.unwrap_or(0), |retry| {
                retry.user_message_id - 1
            }),
    )
    .await?;
    let mut input = portable_input(rows, resume);
    if let Some(update) = messages
        .iter()
        .rev()
        .find(|m| m.injected && m.content.starts_with("Current runtime context"))
    {
        input.push(update.clone());
    }
    if request.mode == kanto_contracts::runs::AgentRunMode::Plan {
        input.push(ChatMessage::text(
            ChatRole::SystemUpdate,
            super::mode_instructions(request.mode),
        ));
    }
    let mut images = ChatMessage::text(
        ChatRole::User,
        "Authorized conversation images supplied by Kanto:",
    );
    images.content_parts = image_parts(&messages, resume, !request.attachment_ids.is_empty());
    if !images.content_parts.is_empty() {
        input.push(images);
    }
    if let Some(attachments) = messages
        .last()
        .filter(|m| !request.attachment_ids.is_empty() && m.content.starts_with("Uploaded files:"))
    {
        input.push(ChatMessage::text(
            ChatRole::User,
            attachments.content.clone(),
        ));
    }
    // Refuse large attachment batches before applying pending reports, too.
    validate_input(&input)?;
    input.extend(
        crate::runs::root_reports::apply_for_run(
            context.database,
            Some(&context.credentials),
            request.chat_id,
            request.fresh_retry.as_ref().map(|_| run),
        )
        .await?,
    );
    input.extend(crate::tasks::steering::apply(context.database, run, false).await?);
    let mut tail = crate::runs::tail::Tail::load(context.database, request).await?;
    tail.inject(context, run, request, request.chat_id, 0, &mut input)
        .await?;
    validate_input(&input)?;
    let logical = uuid::Uuid::new_v4().to_string();
    let give_up = std::time::Instant::now()
        + selected.queue_wait(crate::runs::execution::stream::operation::CAPACITY_WAIT);
    let continuity = pools::Continuity::Opaque(exact);
    let reservation = loop {
        (authority)().await?;
        match pools::reserve_operation(
            context.database,
            &selected,
            run,
            &logical,
            &required,
            &continuity,
            crate::providers::usage_reporting::now(),
        )
        .await
        {
            Ok(reservation) => break reservation,
            Err(error) => {
                crate::runs::execution::stream::operation::report_model_gone(context, run, &error)
                    .await?;
                crate::runs::execution::stream::operation::wait_or_fail(
                    context, run, give_up, error,
                )
                .await?
            }
        }
    };
    // No later operation may swap from this protected session to another shape,
    // account or model. No tokens or hidden HTTP attempts are fabricated here.
    let claim = match sessions::claim(
        context.database,
        sessions::Binding {
            chat: request.chat_id,
            principal: &runtime.principal_id,
            provider: &runtime.provider_id,
            account: &account.id,
            model: &model.id,
            compatibility: &compatibility,
        },
        run,
    )
    .await
    {
        Ok(claim) => claim,
        Err(error) => {
            let settled = pools::settle_operation(
                context.database,
                &selected,
                &reservation,
                pools::AttemptOutcome::NotSent,
                crate::providers::usage_reporting::now(),
            )
            .await;
            let finished = tools.finish().await;
            ensure!(
                settled?,
                "SDK account reservation changed before setup cleanup."
            );
            finished?;
            return Err(error);
        }
    };
    // Claude Code keeps its session files in the account's own folder. The SDK keeps
    // a private folder per session, because its system prompt file is written there.
    let config_dir = if cli {
        claude::claude_code::config_dir(&context.data_dir, &account.id)?
    } else {
        context
            .data_dir
            .join("provider-session-data")
            .join(&claim.session)
    };
    let mut dispatched = false;
    let outcome = async {
        ensure!(claim.resume == resume && claim.last_message == retained_boundary.unwrap_or(0), "SDK input boundary changed before session claim.");
        private_directory(&config_dir)?;
        (authority)().await?;
        network.for_dispatch(crate::providers::usage_reporting::now()).await.map_err(|_| anyhow::anyhow!("Captured SDK egress/account authority changed before open."))?;
        let offered = tools.tools.offered_names();
        // Each process this run starts is built here; only the sign-in and the resume flag change.
        let open = |credential: String, resume: bool| -> Result<SessionOpen> {
            Ok(SessionOpen {
                model: model.id.clone(), cwd: cwd.clone(), config_dir: config_dir.clone(),
                system_prompt: system.clone(), session_id: claim.session.clone(), resume,
                credential, max_turns: None, endpoint: tools.endpoint.clone(),
                token: tools.tools.token().into(), tools: offered.clone(), effort: effort.clone(),
                environment: environment.clone(), helper_root: packaging::helper_root(&context.data_dir),
                physical_owner: context.run_owner().context("SDK physical owner is unavailable.")?,
                lifecycle: context.handles.lifecycle.clone(), run_id: run.into(),
            })
        };
        let opening = provider.open(open(sign_in.token.clone(), claim.resume)?);
        let mut session = tokio::select! {
            result = opening => result?,
            _ = &mut abandoned => anyhow::bail!("Provider session waiter ended before open; no prompt was sent."),
        };
        let mut prompts = 0_usize;
        let run_result = async {
            pools::begin_dispatch(context.database, &selected, &reservation, run).await?;
            dispatched = true;
            (authority)().await?;
            crate::runs::events::append_event(context.database, run, &AgentEvent::RuntimeSelected {
                provider_id:runtime.provider_id.clone(), model_id:model.id.clone(),
            }).await?;
            let mut received = Received::default();
            loop {
                if let Some(note) = super::goal::stop_at_turn_limit(context, request, run, depth, prompts).await? { return Ok(note.into()); }
                (authority)().await?;
                current(context, request, run, &selected, &reservation, &network).await?;
                ensure!(!input.is_empty(), "SDK continuation has no admitted portable input; no empty query was sent.");
                crate::runs::lifecycle::update_phase(context.database, run, crate::runs::lifecycle::RunPhase::Provider, 1).await?;
                session.control.send(content(&input)?).await?;
                input.clear();
                prompts += 1;
                received.last_answer.clear();
                let mut poll = tokio::time::interval(Duration::from_millis(250));
                poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                let result = loop {
                    tokio::select! {
                        biased;
                        _ = &mut abandoned => anyhow::bail!("Provider session waiter ended; execution interrupted without replay."),
                        _ = poll.tick() => {
                            current(context, request, run, &selected, &reservation, &network).await?;
                            // Steering is applied at the next SDK result boundary;
                            // never queue a prompt into a running SDK cycle.
                        },
                        event = session.events.recv() => {
                            match event.context("SDK event stream ended without an explicit result; EOF is not success.")?? {
                                SessionEvent::Completed(result) => break result,
                                event => received.record(context, request, run, event).await?,
                            }
                        },
                    }
                };
                received.flush(context, run).await?;
                tools.tools.drained().await?;
                record_result(context, request, run, prompts, &result).await?;
                ensure!(result.success, "Claude SDK stopped with {}. Reported SDK turns: {}. No hidden request count or automatic retry was inferred.", result.code, result.turns);
                crate::runs::events::append_event(context.database, run, &AgentEvent::TurnCompleted { turn:prompts }).await?;
                ensure!(!received.last_answer.trim().is_empty(), "SDK reported completion without received public answer text.");
                match super::closing::after_answer(context, request, run, depth, &received.last_answer, tools.tools.todos_written()).await? {
                    super::closing::AfterAnswer::Finish(completed_goal) => return Ok(super::RunOutput { answer: received.last_answer.clone(), completed_goal }),
                    super::closing::AfterAnswer::Continue(updates) => input = updates,
                }
                tail.inject(context, run, request, request.chat_id, prompts, &mut input).await?;
            }
        }.await;
        // Interrupt while the independent reader continues. On stop/error all
        // already queued public frames are persisted before physical cleanup.
        if run_result.is_err() { let _ = session.control.interrupt().await; }
        let closing = session.control.close();
        tokio::pin!(closing);
        let mut cleanup_error = None;
        let close_result = loop {
            tokio::select! {
                result = &mut closing => break result,
                event = session.events.recv() => match event {
                    Some(Ok(event)) => {
                        if let Err(error) = received_cleanup(context, request, run, prompts, event).await { cleanup_error.get_or_insert(error); }
                    },
                    Some(Err(error)) => { cleanup_error.get_or_insert(error); },
                    None => break closing.await,
                },
            }
        };
        while let Some(event) = session.events.recv().await {
            let recorded = match event {
                Ok(event) => received_cleanup(context, request, run, prompts, event).await,
                Err(error) => Err(error),
            };
            if let Err(error) = recorded { cleanup_error.get_or_insert(error); }
        }
        // A failed DB append must not abandon process cleanup or release its
        // capacity early. All physical owners have joined before returning it.
        crate::runs::events::materialize_received_text(context.database, run, true).await?;
        close_result?;
        if let Some(error) = cleanup_error { return Err(error); }
        run_result
    }.await;
    // Tool owners retain the same physical lease until their receipts join.
    // This does not release provider capacity at arbitrary MCP boundaries.
    let tool_result = tools.finish().await;
    let success = outcome.is_ok() && tool_result.is_ok();
    let binding_result = sessions::finish(
        context.database,
        request.chat_id,
        run,
        success,
        input_boundary,
    )
    .await;
    let settled = pools::settle_operation(
        context.database,
        &selected,
        &reservation,
        if !dispatched {
            pools::AttemptOutcome::NotSent
        } else if success {
            pools::AttemptOutcome::Completed {
                reported_tokens: None,
            }
        } else {
            pools::AttemptOutcome::Unknown
        },
        crate::providers::usage_reporting::now(),
    )
    .await?;
    ensure!(
        settled,
        "SDK account reservation changed before it could be released."
    );
    binding_result?;
    tool_result?;
    outcome
}

/// A subscription sign-in ready for a launch. The stored sign-in rotates first when
/// it is close to expiry, under the account's own locks, and the rotated sign-in is
/// stored before any other network I/O.
#[cfg(unix)]
async fn launch_sign_in(
    context: &RunContext<'_>,
    account: &str,
    adapter: &dyn crate::providers::ProviderAdapter,
    network: &crate::configuration::network::CapturedHttpClient,
    authority: &crate::projects::effect::LiveAuthority,
) -> Result<AccessToken> {
    ensure!(
        std::sync::Arc::ptr_eq(
            context.credentials.operations(),
            &context.handles.provider_operations
        ),
        "Session credential custody differs from the installed runtime."
    );
    let _operations = context.credentials.operations().lock().await;
    let _account = context.credentials.try_lock_account(account)?;
    let stored = crate::credentials::service::credential(
        context.database,
        context.credentials.store(),
        account,
    )
    .await?
    .unwrap_or_default();
    let client = crate::providers::data::AdapterClient::from_captured(
        network.clone(),
        context.database.clone(),
        adapter,
    )
    .with_dispatch_guard(std::sync::Arc::new(LaunchDispatch {
        authority: authority.clone(),
    }))
    .with_token_received(crate::credentials::service::rotation_callback(
        context.database,
        context.credentials.store(),
        Some(account),
    ));
    claude::access_token(&client, &stored, claude::LAUNCH_MARGIN_SECONDS).await
}

/// Sign-in refresh requests check the run's current authority, and nothing else.
#[cfg(unix)]
struct LaunchDispatch {
    authority: crate::projects::effect::LiveAuthority,
}
#[cfg(unix)]
impl crate::configuration::network::HttpDispatchGuard for LaunchDispatch {
    fn authorize(
        &self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + '_>> {
        Box::pin(async move { (self.authority)().await })
    }
    fn authorize_effect(
        &self,
        effect: crate::configuration::network::HttpDispatchEffect,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + '_>> {
        Box::pin(async move {
            ensure!(
                effect == crate::configuration::network::HttpDispatchEffect::Current,
                "A sign-in refresh cannot authorize that request; no request was sent."
            );
            (self.authority)().await
        })
    }
}

#[cfg(unix)]
struct SessionTools {
    _lease: crate::harness_mcp::http::Lease,
    tools: crate::harness_mcp::http::ToolLease,
    endpoint: String,
}
#[cfg(unix)]
impl SessionTools {
    async fn open(
        context: &RunContext<'_>,
        request: &AdmittedRunRequest,
        run: &str,
    ) -> Result<Self> {
        use crate::harness_mcp::http::PluginEngine;
        let endpoint = context.handles.engine_endpoint.get().context("Claude SDK requires the runtime-owned loopback Kanto MCP endpoint; start the daemon with its tool route installed.")?.clone();
        let owner = context
            .run_owner()
            .context("SDK requires the original physical RunOwner.")?;
        let mut lease = if let Some(caller) = &context.engine_caller {
            let resources = caller.resources();
            resources
                .handles
                .engine_plugins
                .register(
                    resources,
                    caller,
                    run,
                    request,
                    owner,
                    PluginEngine::ProviderSession,
                    "kanto-provider-tools",
                )
                .await?
        } else {
            ensure!(
                context.dispatched,
                "SDK MCP has no original caller or dispatched-run authority."
            );
            let (resources, _) = context
                .hook_dependencies()
                .context("Dispatched SDK MCP requires this runtime's retained resources.")?;
            resources
                .handles
                .engine_plugins
                .register_dispatched(
                    &resources,
                    run,
                    request,
                    owner,
                    PluginEngine::ProviderSession,
                    "kanto-provider-tools",
                )
                .await?
        };
        let tools = lease.enable_session_tools().await?;
        Ok(Self {
            _lease: lease,
            tools,
            endpoint,
        })
    }
    async fn finish(self) -> Result<()> {
        self.tools.finish().await
    }
}

#[cfg(unix)]
fn validate_input(input: &[ChatMessage]) -> Result<()> {
    crate::execution::json_process::validate_frame(
        &json!({"type":"send", "content":content(input)?}),
    )
}

fn image_parts(
    messages: &[ChatMessage],
    resume: bool,
    has_attachments: bool,
) -> Vec<ChatContentPart> {
    let input = if !resume {
        messages
    } else if has_attachments {
        // Native preparation appends this request's authorized attachment wrapper last.
        messages
            .last()
            .filter(|m| m.content.starts_with("Uploaded files:"))
            .map(std::slice::from_ref)
            .unwrap_or_default()
    } else {
        &[]
    };
    input
        .iter()
        .flat_map(|m| &m.content_parts)
        .filter(|part| {
            matches!(
                part,
                ChatContentPart::Image { .. } | ChatContentPart::ImageUrl { .. }
            )
        })
        .cloned()
        .collect()
}

fn data_hash(value: &impl serde::Serialize) -> String {
    // Only called with known serializable backend data; no secret Debug path.
    data_encoding::HEXLOWER.encode(&Sha256::digest(
        serde_json::to_vec(value).expect("session compatibility serialization"),
    ))
}
#[cfg(unix)]
async fn current(
    context: &RunContext<'_>,
    request: &AdmittedRunRequest,
    run: &str,
    selected: &pools::AcceptedSelection,
    reservation: &pools::ReservedOperation,
    network: &crate::configuration::network::CapturedHttpClient,
) -> Result<()> {
    (context.provider_effect_authority(request, run))().await?;
    ensure!(
        crate::storage::db::queries::tasks::budget_eligible(
            context.database,
            run,
            false,
            crate::providers::usage_reporting::now()
        )
        .await?,
        "Accepted SDK tool/time limits expired or authority was revoked."
    );
    crate::storage::db::queries::tasks::require_session_budget(context.database, run).await?;
    pools::require_current_session(context.database, selected, reservation, run).await?;
    network
        .for_dispatch(crate::providers::usage_reporting::now())
        .await
        .map_err(|_| {
            anyhow::anyhow!(
                "SDK egress/account policy changed; session interrupted before further Kanto work."
            )
        })?;
    Ok(())
}
#[derive(Default)]
struct Received {
    text: String,
    reasoning: String,
    last_answer: String,
}
impl Received {
    async fn record(
        &mut self,
        context: &RunContext<'_>,
        request: &AdmittedRunRequest,
        run: &str,
        event: SessionEvent,
    ) -> Result<()> {
        match event {
            SessionEvent::Text(text) => {
                crate::runs::events::append_event(
                    context.database,
                    run,
                    &AgentEvent::AssistantDelta { text: text.clone() },
                )
                .await?;
                self.text.push_str(&text);
            }
            SessionEvent::Reasoning(text) => {
                crate::runs::events::append_event(
                    context.database,
                    run,
                    &AgentEvent::ThinkingDelta { text: text.clone() },
                )
                .await?;
                self.reasoning.push_str(&text);
            }
            SessionEvent::MessageStarted => {
                self.flush(context, run).await?;
                self.last_answer.clear();
            }
            SessionEvent::MessageCompleted => self.flush(context, run).await?,
            SessionEvent::Compaction { input_tokens } => {
                record_compaction(context, request, run, input_tokens).await?
            }
            SessionEvent::Initialized => {}
            SessionEvent::Completed(_) => {}
        }
        Ok(())
    }
    async fn flush(&mut self, context: &RunContext<'_>, run: &str) -> Result<()> {
        if !self.reasoning.is_empty() {
            crate::storage::db::queries::runs::reasoning::persist_thinking_segment(
                context.database,
                run,
                &self.reasoning,
            )
            .await?;
            self.reasoning.clear();
        }
        if !self.text.is_empty() {
            let message = ChatMessage::text(ChatRole::Assistant, self.text.clone());
            crate::storage::db::queries::runs::reasoning::persist_answer_segment(
                context.database,
                run,
                &self.text,
                Some(&serde_json::to_string(&message)?),
            )
            .await?;
            self.last_answer.push_str(&std::mem::take(&mut self.text));
        }
        Ok(())
    }
}
async fn received_cleanup(
    context: &RunContext<'_>,
    request: &AdmittedRunRequest,
    run: &str,
    prompt: usize,
    event: SessionEvent,
) -> Result<()> {
    match event {
        SessionEvent::Text(text) => {
            crate::runs::events::append_event(
                context.database,
                run,
                &AgentEvent::AssistantDelta { text },
            )
            .await?;
        }
        SessionEvent::Reasoning(text) => {
            crate::runs::events::append_event(
                context.database,
                run,
                &AgentEvent::ThinkingDelta { text },
            )
            .await?;
        }
        SessionEvent::Compaction { input_tokens } => {
            record_compaction(context, request, run, input_tokens).await?
        }
        SessionEvent::Completed(result) => {
            record_result(context, request, run, prompt, &result).await?
        }
        _ => {}
    }
    Ok(())
}
async fn record_compaction(
    context: &RunContext<'_>,
    request: &AdmittedRunRequest,
    run: &str,
    input_tokens: Option<u64>,
) -> Result<()> {
    crate::runs::events::append_event(
        context.database,
        run,
        &AgentEvent::ContextCompaction { completed: true },
    )
    .await?;
    crate::conversations::inspection::record(context.database, request.chat_id, "Claude Agent SDK compaction", "provider session metadata", &format!("SDK compacted its private context. Reported pre-compaction tokens: {input_tokens:?}. Private replay remains with the bound official runtime.")).await
}
async fn record_result(
    context: &RunContext<'_>,
    request: &AdmittedRunRequest,
    run: &str,
    prompt: usize,
    result: &SessionCompletion,
) -> Result<()> {
    let metadata =
        crate::providers::adapters::claude::agent_sdk::input::result_metadata(prompt, result);
    sessions::observe(context.database, run, &metadata).await?;
    crate::conversations::inspection::record(
        context.database,
        request.chat_id,
        "Claude Agent SDK usage and terminal",
        "provider session metadata",
        &serde_json::to_string_pretty(&metadata)?,
    )
    .await?;
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[tokio::test]
    async fn fresh_retry_claim_never_reuses_the_chat_session() {
        use crate::runs::{
            admission::{self, original_authority::tests as original},
            lifecycle,
        };
        for ready in [false, true] {
            let f = original::fixture().await;
            let ctx = f.context();
            let first = f.queue("first-session").await;
            let binding = || sessions::Binding {
                chat: first.chat_id,
                principal: "owner",
                provider: "custom",
                account: "original-account",
                model: "original-model",
                compatibility: "fixture",
            };
            lifecycle::mark_running(ctx.database, &first.run_id)
                .await
                .unwrap();
            let old = sessions::claim(ctx.database, binding(), &first.run_id)
                .await
                .unwrap();
            sessions::finish(ctx.database, first.chat_id, &first.run_id, ready, 1)
                .await
                .unwrap();
            lifecycle::settle(
                ctx.database,
                &first.run_id,
                lifecycle::TerminalStatus::Failed,
                None,
            )
            .await
            .unwrap();
            let mut intent = original::intent();
            intent.chat_id = first.chat_id;
            let mut prepared = admission::prepare_agent_chat(
                ctx.database,
                &ctx.data_dir,
                &ctx.credential_store,
                &ctx.credentials,
                &ctx.handles,
                f.caller.principal(),
                intent,
                admission::AdmissionScope::Conversation,
            )
            .await
            .unwrap();
            prepared.request.fresh_retry = Some(crate::runs::context::FreshRetry {
                source_run_id: first.run_id.clone(),
                user_message_id: 2,
            });
            assert_eq!(
                sessions::input_boundary(ctx.database, &prepared.request)
                    .await
                    .unwrap(),
                None
            );
            let retry = admission::persist_queued_chat_fixture(
                &ctx,
                f.caller.principal(),
                prepared,
                "retry-session",
            )
            .await
            .unwrap();
            lifecycle::mark_running(ctx.database, &retry.run_id)
                .await
                .unwrap();
            let next = sessions::claim(ctx.database, binding(), &retry.run_id)
                .await
                .unwrap();
            assert!(!next.resume);
            assert_eq!(next.last_message, 0);
            assert_ne!(next.session, old.session);
            assert!(sessions::all_sessions(ctx.database)
                .await
                .unwrap()
                .contains(&old.session));
            assert!(sessions::claim(ctx.database, binding(), &retry.run_id)
                .await
                .is_err());
            f.close().await;
        }
    }

    #[tokio::test]
    async fn sdk_session_turns_reach_account_report_once_with_cumulative_deltas() {
        use crate::providers::usage_reporting::{now, UsageReporting};
        use crate::runs::{admission::original_authority::tests as original, lifecycle};
        for resume in [false, true] {
            let f = original::fixture().await;
            let database = &f.resources.store.database;
            let first = f.queue("sdk-usage-first").await;
            let mut run = first.run_id;
            lifecycle::mark_running(database, &run).await.unwrap();
            let mut request = crate::runs::service::load_execution(database, &run)
                .await
                .unwrap()
                .unwrap()
                .1;
            let chat = request.chat_id;
            let binding = || sessions::Binding {
                chat,
                principal: "owner",
                provider: "custom",
                account: "original-account",
                model: "original-model",
                compatibility: "sdk-usage-fixture",
            };
            sessions::claim(database, binding(), &run).await.unwrap();
            let context = f.context();
            let first_result = SessionCompletion {
                success: true,
                code: "completed".into(),
                turns: 4,
                input_tokens: Some(100),
                output_tokens: Some(20),
                cache_read_tokens: Some(30),
                cache_write_tokens: Some(40),
                estimated_cost_usd: Some(0.10),
            };
            record_result(&context, &request, &run, 1, &first_result)
                .await
                .unwrap();
            // A repeated save of the same terminal cannot charge it again.
            record_result(&context, &request, &run, 1, &first_result)
                .await
                .unwrap();
            if resume {
                sessions::finish(database, chat, &run, true, 0)
                    .await
                    .unwrap();
                lifecycle::settle(database, &run, lifecycle::TerminalStatus::Completed, None)
                    .await
                    .unwrap();
                let mut intent = original::intent();
                intent.chat_id = chat;
                let second = crate::configuration::chat_budget::queue_saved_chat_fixture(
                    &context,
                    intent,
                    "sdk-usage-second",
                )
                .await
                .unwrap();
                run = second.run_id;
                lifecycle::mark_running(database, &run).await.unwrap();
                request = crate::runs::service::load_execution(database, &run)
                    .await
                    .unwrap()
                    .unwrap()
                    .1;
                assert!(
                    sessions::claim(database, binding(), &run)
                        .await
                        .unwrap()
                        .resume
                );
            }
            let second_result = SessionCompletion {
                success: false,
                code: "sdk_terminal_error".into(),
                turns: 7,
                input_tokens: Some(160),
                output_tokens: Some(50),
                cache_read_tokens: Some(50),
                cache_write_tokens: Some(50),
                estimated_cost_usd: Some(0.16),
            };
            let prompt = if resume { 1 } else { 2 };
            record_result(&context, &request, &run, prompt, &second_result)
                .await
                .unwrap();
            // Cleanup uses the sent prompt's identity too, not a new turn.
            received_cleanup(
                &context,
                &request,
                &run,
                prompt,
                SessionEvent::Completed(second_result),
            )
            .await
            .unwrap();
            let mut query = crate::storage::db::queries::providers::usage_reporting::tests::query();
            query.from = now() - 60;
            query.until = now() + 60;
            query.account_id = Some("original-account".into());
            query.page_size = 10;
            let reporting = UsageReporting::new(database.clone());
            let report = reporting.report("owner", query.clone()).await.unwrap();
            assert_eq!(report.scanned_attempts, 2);
            assert_eq!(report.summary.logical_requests, 0);
            assert_eq!(report.summary.physical_attempts, 0);
            assert_eq!(report.summary.succeeded + report.summary.failed, 0);
            assert_eq!(report.summary.input.value, Some(160));
            assert_eq!(report.summary.output.value, Some(50));
            assert_eq!(report.summary.cached_input.value, Some(50));
            assert_eq!(report.summary.cache_write.value, Some(50));
            assert_eq!(report.summary.total_tokens.value, Some(310));
            assert_eq!(report.summary.costs[0].millionths, 160_000);
            assert_eq!(
                report.summary.costs[0].basis,
                kanto_contracts::providers::usage::reporting::CostBasis::EstimatedApi
            );
            assert_eq!(report.summary.input.reported, 2);
            let history = reporting.requests("owner", query.clone()).await.unwrap();
            assert_eq!(history.requests.len(), 2);
            let mut turns: Vec<_> = history
                .requests
                .iter()
                .map(|request| {
                    assert_eq!(request.attempts.len(), 1);
                    let row = &request.attempts[0];
                    assert!(row.is_sdk_session());
                    assert!(row.tokens.source.starts_with("claude-agent-sdk/"));
                    (
                        row.tokens.input,
                        row.tokens.output,
                        row.tokens.cached_input,
                        row.tokens.cache_write,
                        row.costs[0].millionths,
                    )
                })
                .collect();
            turns.sort();
            assert_eq!(
                turns,
                vec![
                    (Some(60), Some(30), Some(20), Some(10), 60_000),
                    (Some(100), Some(20), Some(30), Some(40), 100_000),
                ]
            );
            query.account_id = Some("another-account".into());
            assert!(reporting
                .requests("owner", query)
                .await
                .unwrap()
                .requests
                .is_empty());
            sessions::finish(database, chat, &run, false, 0)
                .await
                .unwrap();
            lifecycle::settle(
                database,
                &run,
                lifecycle::TerminalStatus::Interrupted,
                Some("fixture complete"),
            )
            .await
            .unwrap();
            assert_eq!(f.calls.load(std::sync::atomic::Ordering::SeqCst), 0);
            f.close().await;
        }
    }

    #[test]
    fn resume_supplies_only_images_selected_for_this_request() {
        let image = |name: &str| {
            let mut message = ChatMessage::text(ChatRole::User, "Uploaded files:\n");
            message.content_parts.push(ChatContentPart::Image {
                media_type: "image/png".into(),
                data: name.into(),
            });
            message
        };
        let history = vec![image("old"), ChatMessage::text(ChatRole::User, "follow-up")];
        assert!(image_parts(&history, true, false).is_empty());
        let mut next = history.clone();
        next.push(image("new"));
        assert_eq!(
            image_parts(&next, true, true),
            image_parts(&next[2..], false, true)
        );
        assert_eq!(image_parts(&next, false, true).len(), 2);
    }

    #[test]
    fn oversized_encoded_images_are_refused_before_session_claim() {
        let mut message = ChatMessage::text(ChatRole::User, "images");
        message.content_parts = (0..4)
            .map(|_| ChatContentPart::Image {
                media_type: "image/png".into(),
                data: "A".repeat(6 * 1024 * 1024),
            })
            .collect();
        assert!(validate_input(&[message])
            .unwrap_err()
            .to_string()
            .contains("nothing was sent"));
        assert!(validate_input(&[ChatMessage::text(ChatRole::User, "follow-up")]).is_ok());
    }

    #[tokio::test]
    async fn sdk_multiple_text_blocks_keep_the_complete_final_answer_and_exact_transcript_segments()
    {
        let f = crate::storage::db::test_support::Fixture::sqlite().await;
        let credential_store =
            crate::credentials::store::CredentialStore::open_in(&f.root).unwrap();
        let store = crate::storage::installed::DurableStore::from_test_database(
            f.database.clone(),
            f.root.clone(),
        );
        let resources = crate::resources::RuntimeResources::from_store_and_credential_store(
            store,
            credential_store.clone(),
            &f.root,
        )
        .unwrap();
        let context = RunContext::new(
            &f.database,
            &f.root,
            &credential_store,
            &resources.credentials,
            resources.handles.clone(),
        );
        crate::storage::db::queries::runs::submissions::fixture::insert_agent_run(
            &f.database,
            "sdk-public-blocks",
            1,
            "{}",
        )
        .await
        .unwrap();
        crate::runs::lifecycle::mark_running(&f.database, "sdk-public-blocks")
            .await
            .unwrap();
        let intent = serde_json::from_value::<kanto_contracts::runs::AgentChatIntent>(
            serde_json::json!({"chat_id":1,"prompt":"fixture","access_scope":"read_only"}),
        )
        .unwrap();
        let request = AdmittedRunRequest::from_intent(intent);
        let mut received = Received::default();
        for event in [
            SessionEvent::MessageStarted,
            SessionEvent::Text("First block 原文\r\n".into()),
            SessionEvent::MessageCompleted,
            SessionEvent::Text("Second block e\u{301} 👩‍💻".into()),
            SessionEvent::MessageCompleted,
        ] {
            received
                .record(&context, &request, "sdk-public-blocks", event)
                .await
                .unwrap();
        }
        assert_eq!(
            received.last_answer,
            "First block 原文\r\nSecond block e\u{301} 👩‍💻"
        );
        // A subsequent actual SDK message, rather than a content-block snapshot,
        // starts the next answer. Worker settlement receives all of that answer.
        received
            .record(
                &context,
                &request,
                "sdk-public-blocks",
                SessionEvent::MessageStarted,
            )
            .await
            .unwrap();
        received
            .record(
                &context,
                &request,
                "sdk-public-blocks",
                SessionEvent::Text("Final answer".into()),
            )
            .await
            .unwrap();
        received.flush(&context, "sdk-public-blocks").await.unwrap();
        assert_eq!(received.last_answer, "Final answer");
        let rows = crate::storage::db::queries::conversations::load_chat(&f.database, 1)
            .await
            .unwrap();
        let text: String = rows
            .iter()
            .filter(|row| row.role == "assistant")
            .map(|row| row.content.as_str())
            .collect();
        assert_eq!(
            text,
            "First block 原文\r\nSecond block e\u{301} 👩‍💻Final answer"
        );
    }
}

fn portable_input(rows: Vec<sessions::PortableMessage>, resume: bool) -> Vec<ChatMessage> {
    rows.into_iter()
        .filter(|row| {
            (row.role == "user" && (!resume || !row.applied_steering))
                || (!resume && matches!(row.role.as_str(), "assistant" | "tool"))
        })
        .map(|row| {
            ChatMessage::text(
                ChatRole::User,
                format!(
                    "Kanto conversation ({role}):\n{content}",
                    role = row.role,
                    content = row.content
                ),
            )
        })
        .collect()
}

#[cfg(test)]
mod portable_tests {
    use super::*;
    fn rows() -> Vec<sessions::PortableMessage> {
        [
            ("user", "New prompt", false),
            ("user", "Applied steering", true),
            ("assistant", "Prior answer", false),
            ("tool", "Result", false),
        ]
        .into_iter()
        .enumerate()
        .map(
            |(id, (role, content, applied_steering))| sessions::PortableMessage {
                id: id as i64,
                role: role.into(),
                content: content.into(),
                applied_steering,
            },
        )
        .collect()
    }
    #[test]
    fn resume_does_not_replay_steering_or_provider_output() {
        let resumed = portable_input(rows(), true);
        assert_eq!(resumed.len(), 1);
        assert_eq!(resumed[0].content, "Kanto conversation (user):\nNew prompt");
        assert_eq!(resumed[0].role, ChatRole::User);
        assert_eq!(portable_input(rows(), false).len(), 4);
    }
}

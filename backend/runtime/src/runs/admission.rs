//! Common execution preparation for every admission entry: chats, independent
//! tasks and delegated workers. Ingress supplies verified caller identity and a
//! public `AgentChatIntent`; this owner resolves authorized configuration, bot
//! identity, project binding, exact account/model pins, instructions and the
//! authorized attachment manifest into a private `AdmittedRunRequest`.
//!
//! Admission freezes selections but never freezes permission: execution and
//! children recheck current authority and revocation before effects.
use crate::credentials::store::CredentialStore;
use crate::identity::Principal;
use crate::runs::context::AdmittedRunRequest;
use crate::runs::coordinator::{self, RunContext};
use crate::storage::db::queries::configuration as configuration_queries;
use crate::storage::db::queries::runs::chat_admission;
use crate::storage::db::Database;
use kanto_contracts::runs::AgentChatIntent;
use kanto_contracts::tasks::{SubmitTask, TaskHandle};
use std::path::Path;
use std::{future::Future, pin::Pin, sync::Arc};
pub(crate) mod bot_turns;
pub(crate) mod continuation;
pub mod delegated_connectors;
pub(crate) mod original_authority;
pub mod resume;
pub mod retry;
pub mod submissions;
pub(crate) mod voice;

/// Backend-installed ordinary-chat policy, not public execution intent. The
/// resolver reads/rechecks the real saved policy in the SAME acceptance writer.
/// With no saved limits the resolver returns the unlimited budget.
pub type ChatBudgetFuture<'a> =
    Pin<Box<dyn Future<Output = anyhow::Result<ChatBudgetLimits>> + Send + 'a>>;
pub type ChatBudgetPolicy = Arc<
    dyn for<'a, 'db> Fn(
            &'a mut crate::storage::db::Transaction<'db>,
            &'a ChatBudgetScope,
        ) -> ChatBudgetFuture<'a>
        + Send
        + Sync,
>;

/// Runtime-constructed lookup scope. Transport never supplies these as grants.
pub struct ChatBudgetScope {
    pub principal_id: String,
    pub chat_id: i64,
    pub configuration_revision: Option<i64>,
    pub agent_id: Option<String>,
    pub bot_id: Option<String>,
    pub project_directory_id: Option<String>,
}

/// Product-policy output for a NEW root only. Children and recovery inherit the
/// existing root ledger; they must never run this resolver to acquire more.
pub struct ChatBudgetLimits {
    pub model_attempts: u32,
    pub tool_calls: u32,
    pub elapsed_seconds: u32,
}

impl ChatBudgetLimits {
    fn accepted_at(
        &self,
        now: i64,
    ) -> anyhow::Result<crate::storage::db::queries::tasks::AcceptedChatBudget> {
        anyhow::ensure!(
            self.model_attempts > 0 && self.elapsed_seconds > 0 && now > 0,
            "Resolved ordinary chat model/time limits must be positive."
        );
        Ok(crate::storage::db::queries::tasks::AcceptedChatBudget {
            model_attempts: self.model_attempts,
            tool_calls: self.tool_calls,
            deadline: now
                .checked_add(i64::from(self.elapsed_seconds))
                .ok_or_else(|| anyhow::anyhow!("Accepted chat deadline overflows."))?,
        })
    }
}

/// How much of the caller's conversation the admitted attempt owns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdmissionScope {
    /// Continue/bind the caller's conversation: its project, bot and already
    /// authorized history attachments are part of the attempt context.
    Conversation,
    /// Independent task/worker conversation: the caller chat is provenance for
    /// bot/project authority only. Its transcript and prior attachments are not
    /// copied into the new attempt.
    Independent,
}

/// Result of common preparation. `project_record` is the authorized project row
/// a new chat should join; it is not execution authority by itself.
pub struct PreparedChat {
    pub request: AdmittedRunRequest,
    pub project_record: Option<i64>,
}

/// Whether admission failed because of the request (no model chosen, an empty
/// message, an unavailable agent) rather than a storage or I/O fault. Those
/// refusals are plain messages; faults keep their own error types, so ingress can
/// answer a refusal with a 4xx and the message instead of a 500.
/// The chosen model, or the account or provider behind it, is gone; the person
/// has to pick another model. Clients show this as a dialog, not a notice.
#[derive(Debug)]
pub struct ModelUnavailable;
impl std::fmt::Display for ModelUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("This model isn't available anymore. Pick another model.")
    }
}
impl std::error::Error for ModelUnavailable {}

pub fn is_refusal(error: &anyhow::Error) -> bool {
    !error.chain().any(|cause| {
        crate::storage::db::is_driver_fault(cause)
            || cause.is::<std::io::Error>()
            || cause.is::<serde_json::Error>()
    })
}

/// Transport-independent validity check for public intent shape. Ingress maps
/// the message to its own error code; admission still revalidates on the way in.
pub fn validate_intent(intent: &AgentChatIntent) -> Result<(), String> {
    validate_selection_shape(intent).map_err(|error| error.to_string())
}

/// A chat worktree must be a linked Git worktree inside the chat's project.
async fn require_chat_worktree(
    database: &Database,
    principal: &Principal,
    request: &AdmittedRunRequest,
    path: &str,
) -> anyhow::Result<()> {
    let id = request
        .project_directory_id
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("Pick a project before picking a worktree."))?;
    anyhow::ensure!(
        !path.is_empty() && path.len() <= 512 && path != ".",
        "Pick a worktree inside the project."
    );
    let project = crate::projects::Projects::new(database.clone())
        .open_frozen(principal.user_id(), id)
        .await?;
    let checkout = project
        .subdirectory(path, false)
        .map_err(|_| anyhow::anyhow!("Worktree {path} is gone. Pick another one."))?;
    anyhow::ensure!(
        checkout
            .read_optional(".git")
            .ok()
            .flatten()
            .is_some_and(|text| text.starts_with("gitdir:")),
        "{path} is not a Git worktree."
    );
    Ok(())
}

/// Prepare a root chat/task attempt from verified caller intent.
pub(crate) async fn prepare_agent_chat(
    database: &Database,
    data_dir: &Path,
    credential_store: &CredentialStore,
    credentials: &crate::credentials::CredentialCustody,
    handles: &crate::resources::RuntimeHandles,
    principal: &Principal,
    intent: AgentChatIntent,
    scope: AdmissionScope,
) -> anyhow::Result<PreparedChat> {
    prepare_context(
        database,
        data_dir,
        credential_store,
        credentials,
        handles,
        principal,
        intent,
        scope,
        false,
        None,
        false,
    )
    .await
}

/// Prepare a later bot's turn in a group chat. It answers the message the run before it
/// answered, so it takes no new message and no routing: `intent.bot_id` is the bot.
pub(crate) async fn prepare_follow_up(
    context: &RunContext<'_>,
    principal: &Principal,
    intent: AgentChatIntent,
    answers: &str,
) -> anyhow::Result<PreparedChat> {
    prepare_context(
        context.database,
        &context.data_dir,
        &context.credential_store,
        &context.credentials,
        &context.handles,
        principal,
        intent,
        AdmissionScope::Conversation,
        false,
        Some(answers),
        false,
    )
    .await
}

/// Script tasks share ordinary project/bot/instruction preparation without
/// requiring an inference route for the orchestration process itself.
pub(crate) async fn prepare_workflow(
    context: &RunContext<'_>,
    principal: &Principal,
    intent: AgentChatIntent,
) -> anyhow::Result<PreparedChat> {
    prepare_context(
        context.database,
        &context.data_dir,
        &context.credential_store,
        &context.credentials,
        &context.handles,
        principal,
        intent,
        AdmissionScope::Independent,
        true,
        None,
        false,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn prepare_context(
    database: &Database,
    data_dir: &Path,
    credential_store: &CredentialStore,
    credentials: &crate::credentials::CredentialCustody,
    handles: &crate::resources::RuntimeHandles,
    principal: &Principal,
    intent: AgentChatIntent,
    scope: AdmissionScope,
    script: bool,
    answers: Option<&str>,
    exact_retry: bool,
) -> anyhow::Result<PreparedChat> {
    anyhow::ensure!(
        principal.is_admin(),
        "Only an administrator can start runs."
    );
    validate_intent(&intent).map_err(anyhow::Error::msg)?;
    let codemode = intent.codemode;
    let mut request = AdmittedRunRequest::from_intent(intent);
    request.answers_run = answers.map(str::to_owned);
    validate_pins(
        request.preferred_provider_id.as_deref(),
        request.preferred_model_id.as_deref(),
        request.preferred_account_id.as_deref(),
    )?;
    request.execution_principal = Some(principal.user_id().to_owned());
    let mut configuration = configuration_queries::load_configuration(database).await?;
    apply_run_codemode(&mut configuration, codemode);
    // Resolve the bot that answers before choosing its agent and inference route. In a
    // group chat the message may @mention several bots: the first answers now and the
    // rest are queued behind it, each with its own agent, model, engine and secrets.
    let routed =
        if scope == AdmissionScope::Conversation && !script && answers.is_none() && !exact_retry {
            crate::bots::route_turn(
                database,
                principal,
                request.chat_id,
                request.bot_id.as_deref(),
                &request.prompt,
            )
            .await?
        } else {
            crate::bots::Routed {
                bot: crate::bots::resolve_for_run(
                    database,
                    principal,
                    request.chat_id,
                    request.bot_id.as_deref(),
                )
                .await?,
                later: Vec::new(),
                group: answers.is_some(),
            }
        };
    let bot = routed.bot;
    request.bot_id = bot.as_ref().map(|bot| bot.id.clone());
    request.later_bots = routed.later;
    if routed.group {
        // The composer shows one model; each bot in a group answers on its own.
        request.agent_id = None;
        request.model_selection = None;
        request.preferred_provider_id = None;
        request.preferred_model_id = None;
        request.preferred_account_id = None;
        request.thinking_variant = None;
        request.speed_variant = None;
    }
    if let Some(bot) = &bot {
        if !exact_retry {
            apply_bot_selection(&mut request, bot, scope)?;
        }
    }
    // Explicit bot engines are checked at admission. A chat's access level
    // picks its command engine, and a missing bubblewrap only refuses the command.
    if let Some(bot) = &bot {
        crate::execution::engine::check(&bot.engine, Some(&bot.id), data_dir)?;
        request.engine = Some(bot.engine.clone());
    }
    if !script && !exact_retry {
        apply_saved_selection(&mut request, &configuration)?;
        apply_default_agent(&mut request, &configuration);
    }
    if scope == AdmissionScope::Conversation && request.chat_id > 0 {
        let mut tx = database.transaction().await?;
        require_local_chat(&mut tx, request.chat_id).await?;
        tx.rollback().await?;
    }
    // A stale/disconnected Auto frontend must not discard a backend-chosen chat project.
    if request.project_directory_id.is_none() && request.chat_id > 0 {
        let saved =
            crate::projects::selection::for_chat(database, principal.user_id(), request.chat_id)
                .await?;
        if saved.record.is_some() && saved.directory.is_none() {
            anyhow::bail!("This chat's project needs a registered directory. Open it in Project.");
        }
        request.project_directory_id = saved.directory.map(|d| d.id);
    }
    if let (Some(bot), Some(project_id)) = (&bot, request.project_directory_id.as_deref()) {
        crate::bots::grants::ensure_granted(database, principal, bot, project_id).await?;
    }
    let mut project_path = None;
    let project_record = if let Some(id) = request.project_directory_id.clone() {
        crate::projects::Projects::new(database.clone())
            .authorize(principal, &id)
            .await?;
        let directories = crate::projects::selection::directories(database, principal).await?;
        project_path = directories
            .iter()
            .find(|d| d.id == id)
            .map(|d| std::path::PathBuf::from(&d.path));
        let mut record = directories
            .iter()
            .find(|d| d.id == id)
            .and_then(|d| d.record_id);
        if record.is_none() && scope == AdmissionScope::Conversation && request.chat_id <= 0 {
            let mut tx = database.write_transaction().await?;
            let scratch = crate::storage::db::queries::runs::children::is_scratch_directory(
                &mut tx,
                &id,
                principal.user_id(),
            )
            .await?;
            if !scratch {
                if let Some(mut directory) = directories.iter().find(|d| d.id == id).cloned() {
                    record = Some(
                        crate::projects::selection::link(
                            &mut tx,
                            principal,
                            &mut directory,
                            None,
                            None,
                        )
                        .await?
                        .id,
                    );
                }
            }
            tx.commit().await?;
        }
        if let Some(record) = record {
            let records = crate::projects::selection::list(database, principal).await?;
            anyhow::ensure!(
                records.iter().any(|p| p.id == record),
                "You no longer have access to this project."
            );
        }
        record
    } else {
        None
    };
    // Saved secrets: a bot's own list, otherwise a project chat's project list. Frozen here.
    request.secret_names = match (&bot, project_record) {
        (Some(bot), _) => bot.secrets.clone(),
        (None, Some(project)) => {
            crate::storage::db::queries::projects::secret_names(database, project).await?
        }
        (None, None) => Vec::new(),
    };
    // Resolve once before persistence. Later account/default changes must reject
    // this exact intent, never fail over to a different account.
    let context = RunContext::new(
        database,
        data_dir,
        credential_store,
        credentials,
        handles.clone(),
    );
    let mut image_input = true;
    let mut available_models = Vec::new();
    let has_selection =
        request.model_selection.is_some() || request.preferred_provider_id.is_some();
    if !script || has_selection {
        let (selected, accepted_pool) = resolve_requested_selection(
            &context,
            principal.user_id(),
            request.model_selection.clone(),
            request.preferred_provider_id.as_deref(),
            request.preferred_model_id.as_deref(),
            request.preferred_account_id.as_deref(),
            request.thinking_variant,
            request.speed_variant,
        )
        .await?;
        request.selected_pool = accepted_pool;
        if request.selected_pool.is_none() {
            request.model_selection =
                Some(kanto_contracts::providers::pools::ModelSelection::Direct {
                    provider_id: selected.provider_id.clone(),
                    account_id: selected.accounts[0].id.clone(),
                    model_id: selected.model_ids[0].clone(),
                    protocol: selected
                        .models
                        .iter()
                        .find(|model| model.id == selected.model_ids[0])
                        .expect("resolved model")
                        .protocol,
                });
        }
        request.catalog_revision = Some(selected.catalog_revision);
        if let Some(pool) = &request.selected_pool {
            // Account/chat-specific model settings do not become cross-provider
            // defaults. Explicit alias ceiling remains a requested bound.
            let required = pool.requirements();
            request.model_settings.max_output_tokens =
                (required.output_tokens > 0).then_some(required.output_tokens);
        } else {
            (request.model_settings_revision, request.model_settings) =
                crate::configuration::model_settings::freeze(
                    database,
                    principal.user_id(),
                    kanto_contracts::providers::model_settings::ModelSettingsTarget {
                        provider_id: selected.provider_id.clone(),
                        account_id: selected.accounts[0].id.clone(),
                        model_id: selected.model_ids[0].clone(),
                        catalog_revision: selected.catalog_revision,
                        chat_id: (scope == AdmissionScope::Conversation && request.chat_id > 0)
                            .then_some(request.chat_id),
                    },
                    request.thinking_variant,
                )
                .await?;
        }
        request.preferred_provider_id = Some(selected.provider_id.clone());
        request.preferred_model_id = Some(selected.model_ids[0].clone());
        request.preferred_account_id = Some(selected.accounts[0].id.clone());
        available_models = selected
            .models
            .iter()
            .filter(|m| m.supports(crate::providers::ProviderOperation::Conversation))
            .map(|m| m.id.clone())
            .collect();
        image_input = selected
            .models
            .iter()
            .find(|m| m.id == selected.model_ids[0])
            .and_then(|m| m.capabilities.input_modalities.value())
            .is_some_and(|m| m.iter().any(|v| v == "image"));
    }
    let prompt = request.prompt.clone();
    if prompt.trim().is_empty() && request.attachment_ids.is_empty() {
        anyhow::bail!("Message cannot be empty.");
    }
    let mut agent_prompt = None;
    if let Some(agent_id) = request.agent_id.as_deref() {
        let agent = configuration
            .agents
            .iter()
            .find(|agent| agent.id == agent_id)
            .ok_or_else(|| {
                anyhow::anyhow!("The selected agent isn't available. Choose another.")
            })?;
        agent_prompt = Some(agent.prompt.clone());
        if !agent.is_main_agent {
            anyhow::bail!("This agent is only available for delegated work.");
        }
    }
    let preferences = &configuration.preferences;
    if scope == AdmissionScope::Independent {
        // Caller history and its private workspace are not task context.
        request.chat_id = 0;
    }
    // A chat or independent task with no project gets its own private folder.
    // A bot picks its project itself.
    if request.project_directory_id.is_none() && request.bot_id.is_none() {
        request.project_directory_id = Some(
            crate::projects::scratch::chat_folder(database, data_dir, principal, request.chat_id)
                .await?,
        );
    }
    let mut instructions = coordinator::system_prompt(
        &preferences.custom_instructions,
        agent_prompt,
        bot.as_ref().map(kanto_contracts::bots::Bot::prompt),
    );
    if let Some(line) = coordinator::secret_prompt_line(&request.secret_names) {
        instructions.push_str("\n\n");
        instructions.push_str(&line);
    }
    let locations = crate::skills::Locations::current(data_dir, project_path.clone());
    let disabled = crate::storage::db::queries::skills::disabled_skills(database).await?;
    let limit = (256 * 1024_usize).saturating_sub(instructions.len() + 2);
    let context = tokio::task::spawn_blocking(move || {
        let work = locations.project.clone();
        crate::instructions::project_context(&locations, work.as_deref(), &disabled, limit)
    })
    .await?;
    if !context.text.is_empty() {
        instructions.push_str("\n\n");
        instructions.push_str(&context.text);
    }
    request.project_context = context;
    anyhow::ensure!(
        instructions.len() <= 256 * 1024,
        "Runtime instructions exceed 256 KiB."
    );
    request.instructions = Some(instructions);
    request.tool_accounts =
        crate::tools::exported::capture_accounts(database, principal.user_id()).await?;
    request.attachments = crate::attachments::service::freeze(
        database,
        data_dir,
        &handles.blobs,
        principal,
        &request,
    )
    .await?;
    if request.selected_pool.is_none() && request.attachments.iter().any(|a| a.file.is_image()) {
        anyhow::ensure!(image_input, "This model doesn't accept images.");
    }
    // Agent files are delegable like saved agents; they are never saved.
    let locations = crate::skills::Locations::current(data_dir, project_path);
    let files = tokio::task::spawn_blocking(move || crate::agent_files::load(&locations)).await?;
    let provider = request.preferred_provider_id.clone().unwrap_or_default();
    let model = request.preferred_model_id.clone().unwrap_or_default();
    for file in files {
        if !configuration.agents.iter().any(|agent| agent.id == file.id) {
            configuration.agents.push(crate::agent_files::into_subagent(
                &file,
                &provider,
                &model,
                &available_models,
            ));
        }
    }
    if let (Some(provider), Some(account), Some(model)) = (
        request.preferred_provider_id.as_deref(),
        request.preferred_account_id.as_deref(),
        request.preferred_model_id.as_deref(),
    ) {
        if request.chat_id > 0 && !script && !exact_retry {
            crate::storage::db::queries::runs::provider_sessions::require_selection(
                database,
                request.chat_id,
                principal.user_id(),
                provider,
                account,
                model,
            )
            .await?;
        }
    }
    if let Some(tree) = &request.worktree {
        require_chat_worktree(database, principal, &request, &tree.path).await?;
    }
    request.configuration = Some(Box::new(configuration));
    Ok(PreparedChat {
        request,
        project_record,
    })
}

/// Freezes this run's codemode choice when the frontend made one. Only the
/// run's snapshot changes; the machine's saved setting is never written here.
fn apply_run_codemode(
    configuration: &mut kanto_contracts::configuration::Configuration,
    mode: Option<kanto_contracts::configuration::Codemode>,
) {
    if let Some(mode) = mode {
        configuration.preferences.codemode = mode;
    }
}

/// Result of durable chat-run admission. Ingress maps this to its public
/// `StartedAgentRun` view; execution was already signalled after the commit.
pub struct AdmittedChatRun {
    pub run_id: String,
    pub chat_id: i64,
    pub title: String,
}

/// Admit one conversation run: prepare authorized execution, then create or
/// bind its chat, user turn, runtime selection, frozen goal and queued attempt
/// in one transaction. The old endpoint-owned check-then-insert window is
/// owned here, so ingress only decodes intent, calls this and maps the result.
/// A failed or competing admission rolls back every row it wrote.
pub async fn admit_agent_chat(
    context: &RunContext<'_>,
    principal: &Principal,
    intent: AgentChatIntent,
    scope: AdmissionScope,
) -> anyhow::Result<AdmittedChatRun> {
    admit_agent_chat_with_draft(context, principal, intent, scope, None).await
}

pub async fn admit_agent_chat_with_draft(
    context: &RunContext<'_>,
    principal: &Principal,
    intent: AgentChatIntent,
    scope: AdmissionScope,
    composer_draft: Option<kanto_contracts::conversations::drafts::ComposerDraft>,
) -> anyhow::Result<AdmittedChatRun> {
    validate_intent(&intent).map_err(|message| anyhow::anyhow!(message))?;
    validate_composer_reference(&intent, composer_draft.as_ref())?;
    anyhow::ensure!(
        scope == AdmissionScope::Conversation,
        "Chat admission requires the conversation scope."
    );
    let _original_admission = original_authority::begin(context, principal).await?;
    let database = context.database;
    if intent.chat_id > 0
        && crate::tasks::authorize_chat(database, principal, intent.chat_id).await?
    {
        anyhow::bail!("Use the task controls to continue a task chat.");
    }
    let prepared = prepare_agent_chat(
        database,
        &context.data_dir,
        &context.credential_store,
        &context.credentials,
        &context.handles,
        principal,
        intent,
        scope,
    )
    .await?;
    let admitted =
        persist_chat_admission_with_draft(context, principal, prepared, composer_draft).await?;
    start_committed_chat(context, &admitted).await?;
    Ok(admitted)
}

fn validate_composer_reference(
    intent: &AgentChatIntent,
    composer_draft: Option<&kanto_contracts::conversations::drafts::ComposerDraft>,
) -> anyhow::Result<()> {
    if let Some(draft) = composer_draft {
        anyhow::ensure!(
            draft.chat_id == intent.chat_id
                && draft.chat_id >= 0
                && draft.revision < i64::MAX as u64
                && draft.text.len()
                    <= kanto_contracts::conversations::drafts::MAX_COMPOSER_DRAFT_BYTES,
            "Composer consumption reference is invalid."
        );
        let submitted = draft.text.as_str();
        let (prompt, mode) = if let Some(rest) = submitted
            .trim_start()
            .strip_prefix("/plan")
            .filter(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
        {
            let body = if rest.starts_with("\r\n") {
                &rest[2..]
            } else {
                rest.chars()
                    .next()
                    .map_or(rest, |separator| &rest[separator.len_utf8()..])
            };
            (body, kanto_contracts::runs::AgentRunMode::Plan)
        } else {
            (submitted, kanto_contracts::runs::AgentRunMode::Build)
        };
        anyhow::ensure!(
            prompt == intent.prompt.as_str() && mode == intent.mode,
            "Composer consumption does not match the submitted text."
        );
    }
    Ok(())
}

/// The one durable acceptance boundary, separate from postcommit coordinator
/// SQL/effects. Preparation stays outside the writer reservation; current
/// authority is checked only AFTER acquisition (including any writer wait).
async fn persist_chat_admission_with_draft(
    context: &RunContext<'_>,
    principal: &Principal,
    prepared: PreparedChat,
    composer_draft: Option<kanto_contracts::conversations::drafts::ComposerDraft>,
) -> anyhow::Result<AdmittedChatRun> {
    Ok(save_chat_run(
        context,
        principal,
        prepared,
        composer_draft,
        None,
        None,
        None,
    )
    .await?
    .admitted)
}

/// Test-only labels do not provide authority, spending limits or an executor.
/// This keeps original preparation and every acceptance write in the SAME core.
#[cfg(any(test, feature = "test-support"))]
pub(crate) async fn persist_queued_chat_fixture(
    context: &RunContext<'_>,
    principal: &Principal,
    prepared: PreparedChat,
    fixture_run_id: &str,
) -> anyhow::Result<AdmittedChatRun> {
    anyhow::ensure!(
        !fixture_run_id.is_empty()
            && fixture_run_id.len() <= 128
            && fixture_run_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
        "Invalid disposable run label."
    );
    let caller = context.admission_caller.as_ref().ok_or_else(|| {
        anyhow::anyhow!("Queued fixture requires its original authenticated caller.")
    })?;
    anyhow::ensure!(
        caller.principal() == principal && Arc::ptr_eq(caller.owner(), &context.handles.lifecycle),
        "Queued fixture belongs to another principal or lifecycle."
    );
    let _admission = caller
        .admit_for(context.database, principal.user_id(), &context.credentials)
        .await?;
    Ok(save_chat_run(
        context,
        principal,
        prepared,
        None,
        None,
        Some(fixture_run_id),
        None,
    )
    .await?
    .admitted)
}

async fn save_chat_run(
    context: &RunContext<'_>,
    principal: &Principal,
    prepared: PreparedChat,
    composer_draft: Option<kanto_contracts::conversations::drafts::ComposerDraft>,
    submission: Option<&submissions::SubmissionCapture>,
    fixture_run_id: Option<&str>,
    retry: Option<&retry::Capture>,
) -> anyhow::Result<submissions::PersistedChatAdmission> {
    // A later bot's turn has no caller of its own: it continues under the authority the
    // first turn of the message was accepted with, like an idle-root continuation.
    let follow_up = prepared.request.answers_run.clone();
    let _original_admission = if follow_up.is_some() {
        context
            .handles
            .lifecycle
            .try_admit()
            .ok_or_else(|| anyhow::anyhow!("Kanto is shutting down."))?
    } else {
        original_authority::begin(context, principal).await?
    };
    let PreparedChat {
        mut request,
        project_record,
    } = prepared;
    let prompt = request.prompt.clone();
    let title = if prompt.is_empty() && !request.attachment_ids.is_empty() {
        "Attachments".to_owned()
    } else {
        crate::storage::db::queries::conversations::chats::chat_title(&prompt)
    };
    let was_new = request.chat_id <= 0;
    let database = context.database;
    let mut tx = database.write_transaction().await?;
    // begin() already verified the sealed original. After a writer wait, report
    // the domain's current role/enable denial before its captured epoch denial;
    // both checks still precede reconciliation and every acceptance write.
    anyhow::ensure!(
        chat_admission::principal_enabled(&mut tx, principal.user_id()).await?,
        "Only an administrator can start runs."
    );
    if follow_up.is_none() {
        original_authority::require_in(context, &mut tx, principal).await?;
    }
    if let Some(submission) = submission {
        // Serialize identity reconciliation BEFORE every chat/message/budget/
        // capture/draft write. A competing winner is acknowledgement only.
        if let Some(receipt) = submissions::reconcile_in(&mut tx, principal, submission).await? {
            tx.rollback().await?;
            return Ok(submissions::PersistedChatAdmission::observed(receipt));
        }
    }
    if let Some(capture) = retry {
        if let Some(receipt) = retry::observe_in(&mut tx, principal, &capture.request).await? {
            tx.rollback().await?;
            return Ok(submissions::PersistedChatAdmission {
                admitted: AdmittedChatRun {
                    run_id: receipt.run.run_id,
                    chat_id: receipt.run.chat_id,
                    title: receipt.run.title,
                },
                receipt: None,
                first_acceptance: false,
            });
        }
        retry::require_current_inputs(&mut tx, principal, capture, &request).await?;
    }
    if let Some(pool) = &request.selected_pool {
        crate::providers::pools::recheck_admission(&mut tx, pool, principal.user_id()).await?;
    }
    if let Some(directory_id) = request.project_directory_id.as_deref() {
        anyhow::ensure!(
            chat_admission::project_available(
                &mut tx,
                principal.user_id(),
                directory_id,
                project_record,
            )
            .await?,
            "You no longer have access to this project."
        );
    }
    let chat_id = if was_new {
        chat_admission::insert_chat(&mut tx, &title, project_record).await?
    } else {
        let chat_id = request.chat_id;
        require_local_chat(&mut tx, chat_id).await?;
        // Locking the chat row serializes competing same-chat admissions; the
        // active-run check and the queued insert then share the lock.
        anyhow::ensure!(
            chat_admission::lock_chat(&mut tx, chat_id).await?,
            "Chat was not found."
        );
        anyhow::ensure!(
            !chat_admission::active_root_run_exists(&mut tx, chat_id).await?,
            "This chat already has a run in progress."
        );
        if retry.is_none() {
            crate::runs::context::require_replay_selection_in(&mut tx, &request, &context.data_dir)
                .await?;
        }
        chat_admission::name_placeholder_chat(&mut tx, chat_id, &title).await?;
        chat_id
    };
    if let Some(directory_id) = request.project_directory_id.as_deref() {
        // A scratch folder is tied to its chat here. If another folder was tied first,
        // this preparation is stale, so the run is refused and must be sent again.
        anyhow::ensure!(
            crate::storage::db::queries::conversations::chat_tools::attach_scratch(
                &mut tx,
                directory_id,
                chat_id,
            )
            .await?
                == directory_id,
            "This chat's scratch folder changed while the run was starting. Send the message again."
        );
    }
    if let Some(bot_id) = request.bot_id.as_deref() {
        anyhow::ensure!(
            chat_admission::bind_chat_bot(&mut tx, chat_id, bot_id, principal.user_id()).await?,
            "This chat's bot isn't available."
        );
    }
    let attachments = request.user_attachments()?;
    let request_label =
        (request.mode() == kanto_contracts::runs::AgentRunMode::Plan).then_some("Plan request");
    // The message a later bot answers is already saved by the turn before it, and the
    // chat keeps the selection its person last chose rather than this bot's own.
    let user_message_id = if follow_up.is_some() {
        0
    } else {
        let id = chat_admission::insert_user_message(
            &mut tx,
            chat_id,
            &prompt,
            request_label,
            &attachments,
        )
        .await?;
        if retry.is_none() {
            chat_admission::save_runtime_selection(
                &mut tx,
                chat_id,
                request.agent_id.as_deref().unwrap_or(""),
                request.preferred_provider_id.as_deref().unwrap_or_default(),
                request.preferred_model_id.as_deref().unwrap_or_default(),
                request
                    .thinking_variant
                    .unwrap_or(crate::providers::ThinkingVariant::Default)
                    .label(),
                request.model_selection.as_ref(),
            )
            .await?;
        }
        id
    };
    if retry.is_none() {
        chat_admission::save_access_scope(
            &mut tx,
            chat_id,
            crate::policy::access::captured(&request)?,
        )
        .await?;
        if let Some(tree) = request.worktree.as_mut() {
            // Chat-owned, so no run ever removes it when finishing.
            tree.owner = format!("chat-{chat_id}");
        }
        chat_admission::save_worktree(
            &mut tx,
            chat_id,
            request.worktree.as_ref().map(|tree| tree.path.as_str()),
        )
        .await?;
    }
    if let Some(capture) = retry {
        request.fresh_retry = Some(crate::runs::context::FreshRetry {
            source_run_id: capture.request.source_run_id.clone(),
            user_message_id,
        });
    }
    let mut goal = chat_admission::load_goal(&mut tx, chat_id).await?;
    if retry.is_some() {
        goal.value = None;
    }
    request.bind_chat(chat_id, prompt, goal);
    // Production always passes None. An existing fixture label is rejected by
    // the original unique INSERT below; no observation/replacement or regrant.
    let run_id = fixture_run_id
        .map(str::to_owned)
        .unwrap_or_else(crate::runs::service::new_run_id);
    request.memory_settings =
        crate::storage::db::queries::settings_context_memory::capture_for_admission(
            &mut tx,
            principal.user_id(),
            chat_id,
        )
        .await?;
    // The queued row, actual policy budget, hook/tool/instruction capture and
    // composer consumption are ONE acceptance. Required hook freeze can now
    // see the real root ledger, never an absent row or unbounded chat branch.
    let provisional = request.encode_snapshot()?;
    chat_admission::insert_run(&mut tx, &run_id, chat_id, &provisional).await?;
    if user_message_id > 0 && request.workflow.is_none() && request.voice_call.is_none() {
        crate::storage::db::queries::runs::retry::record_user_turn(
            &mut tx,
            &run_id,
            user_message_id,
        )
        .await?;
    }
    // Bots the message also named wait behind this run, in order. A later bot's own turn
    // leaves the queue here, in the same acceptance that starts it.
    if let Some(previous) = follow_up.as_deref() {
        anyhow::ensure!(
            crate::storage::db::queries::bots::start_turn_in(
                &mut tx,
                chat_id,
                request.bot_id.as_deref().unwrap_or_default(),
                previous,
                &run_id,
            )
            .await?,
            "This bot's turn is no longer waiting."
        );
    } else if retry.is_none() {
        crate::storage::db::queries::bots::clear_turns_in(&mut tx, chat_id).await?;
        crate::storage::db::queries::bots::queue_turns_in(
            &mut tx,
            chat_id,
            &run_id,
            &request.later_bots,
        )
        .await?;
    }
    if let (Some(call), Some(input)) = (&request.voice_call, &request.voice_input) {
        crate::storage::db::queries::conversations::calls::require_live(
            &mut tx,
            principal.user_id(),
            call,
            chat_id,
        )
        .await?;
        crate::storage::db::queries::conversations::calls::accept_turn(
            &mut tx,
            call,
            input,
            &run_id,
            false,
            Some(user_message_id),
            None,
        )
        .await?;
    }

    let scope = ChatBudgetScope {
        principal_id: principal.user_id().to_owned(),
        chat_id,
        configuration_revision: request.configuration.as_ref().map(|c| c.revision),
        agent_id: request.agent_id.clone(),
        bot_id: request.bot_id.clone(),
        project_directory_id: request.project_directory_id.clone(),
    };
    let limits = (context.chat_budget_policy()?)(&mut tx, &scope).await?;
    let method = match request.preferred_account_id.as_deref() {
        Some(id) => crate::storage::db::queries::providers::account_method_in(&mut tx, id)
            .await?
            .unwrap_or_default(),
        None => String::new(),
    };
    let provider_session = request
        .preferred_provider_id
        .as_deref()
        .and_then(|provider| crate::providers::adapters::find_adapter(provider, &method))
        .is_some_and(|adapter| adapter.session_provider().is_some());
    anyhow::ensure!(
        !provider_session || limits.model_attempts == u32::MAX,
        "The Claude Agent SDK can't enforce a model attempt limit. Use the Claude API, or remove the attempt limit."
    );
    let now = i64::try_from(crate::storage::unix_timestamp()?)?;
    crate::storage::db::queries::tasks::accept_chat_budget(
        &mut tx,
        principal.user_id(),
        &run_id,
        &limits.accepted_at(now)?,
    )
    .await?;
    freeze_prepared_in(&mut tx, context, principal, &run_id, &mut request).await?;
    anyhow::ensure!(
        chat_admission::freeze_queued_request(
            &mut tx,
            &run_id,
            principal.user_id(),
            &provisional,
            &request.encode_snapshot()?,
        )
        .await?,
        "The chat changed. Send the message again."
    );
    if let Some(previous) = follow_up.as_deref() {
        original_authority::continue_in(&mut tx, previous, &run_id, &request).await?;
    } else {
        original_authority::freeze_in(context, &mut tx, principal, &run_id, &request).await?;
    }
    if was_new {
        let event = kanto_contracts::runs::AgentEvent::ChatCreated {
            chat_id,
            title: title.clone(),
        };
        crate::storage::db::queries::runs::events::append_serialized_in(
            &mut tx,
            &run_id,
            &serde_json::to_string(&event)?,
        )
        .await?;
    }
    use kanto_contracts::runs::submissions::ComposerDraftDisposition;
    let draft_disposition = if let Some(draft) = &composer_draft {
        let consumed = crate::storage::db::queries::conversations::drafts::consume_submitted(
            &mut tx,
            principal.user_id(),
            draft,
        )
        .await?;
        if consumed {
            ComposerDraftDisposition::Consumed {
                chat_id: draft.chat_id,
                submitted_revision: draft.revision,
                resulting_revision: draft
                    .revision
                    .checked_add(1)
                    .ok_or_else(|| anyhow::anyhow!("Submitted composer revision exhausted."))?,
            }
        } else {
            ComposerDraftDisposition::Retained {
                chat_id: draft.chat_id,
                submitted_revision: draft.revision,
            }
        }
    } else {
        ComposerDraftDisposition::NotSubmitted
    };
    let admitted = AdmittedChatRun {
        run_id,
        chat_id,
        title,
    };
    let receipt = if let Some(submission) = submission {
        let receipt = submissions::receipt(
            submission,
            &admitted,
            user_message_id,
            now,
            draft_disposition,
        );
        crate::storage::db::queries::runs::submissions::record_original(
            &mut tx,
            crate::storage::db::queries::runs::submissions::ReceiptCapture {
                principal: principal.user_id(),
                original_chat_id: submission.original_chat_id,
                fingerprint: &submission.fingerprint,
                project_directory_id: request.project_directory_id.as_deref(),
                project_record,
                bot_id: request.bot_id.as_deref(),
                receipt: &receipt,
            },
        )
        .await?;
        Some(receipt)
    } else {
        None
    };
    original_authority::require_accepted_in(context, &mut tx, &admitted.run_id, &request).await?;
    if let Some(capture) = retry {
        crate::storage::db::queries::runs::retry::record(
            &mut tx,
            principal.user_id(),
            &capture.request,
            &kanto_contracts::runs::StartedAgentRun {
                run_id: admitted.run_id.clone(),
                chat_id: admitted.chat_id,
                title: admitted.title.clone(),
            },
        )
        .await?;
    }
    // Receipt, exact-draft disposition and all acceptance facts share ONE commit.
    // A commit error can be unknown: authenticated ORIGINAL status reconciles,
    // never replay, consume a newer draft or invent another execution owner.
    if let Err(error) = tx.commit().await {
        if retry.is_some() {
            return Err(retry::Unconfirmed.into());
        }
        if submission.is_some() {
            return Err(kanto_contracts::runs::submissions::ComposerSubmissionUnconfirmed.into());
        }
        return Err(error);
    }
    Ok(submissions::PersistedChatAdmission {
        admitted,
        receipt,
        first_acceptance: true,
    })
}

/// Starting failure is NOT failed admission: these exact identities already
/// committed. Preserve them for recovery, and keep the error honest rather than
/// returning success or blindly creating another chat/run.
async fn start_committed_chat(
    context: &RunContext<'_>,
    admitted: &AdmittedChatRun,
) -> anyhow::Result<()> {
    use anyhow::Context as _;
    coordinator::ensure_run_started(context, &admitted.run_id)
        .await
        .with_context(|| {
            format!(
                "Chat-run admission committed (chat {}, run {}); coordinator start failed; committed intent retained",
                admitted.chat_id, admitted.run_id
            )
        })
}

/// Admit an independent task through the same common preparation as chats and
/// workers. Ingress only supplies verified caller identity and public intent.
pub async fn admit_task(
    context: &RunContext<'_>,
    principal: &Principal,
    input: &SubmitTask,
) -> anyhow::Result<TaskHandle> {
    crate::tasks::validate(input)?;
    let _original_admission = original_authority::begin(context, principal).await?;
    let hash = crate::tasks::intent_hash(input)?;
    if let Some(existing) =
        crate::tasks::reconcile_submission(context.database, principal, &input.operation_id, &hash)
            .await?
    {
        return Ok(existing);
    }
    let prepared = prepare_agent_chat(
        context.database,
        &context.data_dir,
        &context.credential_store,
        &context.credentials,
        &context.handles,
        principal,
        input.request.clone(),
        AdmissionScope::Independent,
    )
    .await?;
    crate::tasks::admit(context, principal, input, prepared.request).await
}

/// Prepare a delegated worker attempt. The worker keeps its own role and
/// history: it receives the selected subagent prompt plus shared common rules,
/// never the parent's persona or private bot identity, and its pins are exact.
pub(crate) async fn prepare_worker(
    database: &Database,
    data_dir: &Path,
    credential_store: &CredentialStore,
    credentials: &crate::credentials::CredentialCustody,
    handles: &crate::resources::RuntimeHandles,
    parent: &AdmittedRunRequest,
    agent_id: &str,
    task: &str,
) -> anyhow::Result<AdmittedRunRequest> {
    anyhow::ensure!(
        parent.connector_delegation.is_none(),
        "Connector sender-scoped child enforcement is unavailable; no owner worker preparation."
    );
    let access_scope = crate::policy::access::captured(parent)?;
    let configuration = parent
        .configuration
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("Parent has no frozen configuration."))?;
    anyhow::ensure!(
        configuration.preferences.subagents_enabled,
        "Subagents are turned off for this run."
    );
    let principal = parent
        .execution_principal
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("Parent has no provider authority."))?;
    let agent = configuration
        .agents
        .iter()
        .find(|a| a.id == agent_id && a.is_subagent)
        .ok_or_else(|| anyhow::anyhow!("This subagent is turned off for this run."))?
        .clone();
    // A profile with its own model pin runs on that model. Otherwise the worker runs
    // on the model the parent chat uses.
    let pinned_model = agent.model_selection.is_some()
        || (!agent.provider.trim().is_empty() && !agent.model.trim().is_empty());
    let (model_selection, provider, model) = if pinned_model {
        (
            agent.model_selection.clone(),
            Some(agent.provider.clone()),
            Some(agent.model.clone()),
        )
    } else {
        (
            parent.model_selection.clone(),
            parent.preferred_provider_id.clone(),
            parent.preferred_model_id.clone(),
        )
    };
    let thinking = {
        let thinking =
            crate::providers::ThinkingVariant::from_label(&agent.default_thinking_variant);
        anyhow::ensure!(
            agent.default_thinking_variant == thinking.label(),
            "The subagent's reasoning level isn't available. Choose another."
        );
        Some(thinking)
    };
    let context = RunContext::new(
        database,
        data_dir,
        credential_store,
        credentials,
        handles.clone(),
    );
    if !pinned_model {
        anyhow::ensure!(
            parent.preferred_provider_id.is_some()
                && parent.preferred_model_id.is_some()
                && parent.preferred_account_id.is_some(),
            "This worker has no model. Choose one in its profile."
        );
    }
    let account = parent
        .preferred_account_id
        .as_deref()
        .filter(|_| parent.preferred_provider_id.as_deref() == provider.as_deref());
    let (selected, accepted_pool) = resolve_requested_selection(
        &context,
        principal,
        model_selection.clone(),
        provider.as_deref(),
        model.as_deref(),
        account,
        thinking,
        None,
    )
    .await?;
    let mut request = AdmittedRunRequest::from_intent(AgentChatIntent {
        codemode: None,
        project_directory_id: parent.project_directory_id.clone(),
        preferred_account_id: Some(selected.accounts[0].id.clone()),
        model_selection,
        chat_id: 0,
        bot_id: None,
        access_scope,
        mode: kanto_contracts::runs::AgentRunMode::Build,
        prompt: task.to_owned(),
        agent_id: Some(agent.id.clone()),
        preferred_provider_id: Some(selected.provider_id.clone()),
        preferred_model_id: Some(selected.model_ids[0].clone()),
        thinking_variant: thinking,
        speed_variant: None,
        attachment_ids: Vec::new(),
        worktree: None,
    });
    request.execution_principal = Some(principal.to_owned());
    request.selected_pool = accepted_pool;
    // Child policy cannot enable previously disabled/absent parent memory.
    // Current eligibility is still checked before recall/mutation.
    request.memory_settings = parent.memory_settings.clone();
    request.configuration = Some(configuration.clone());
    request.catalog_revision = Some(selected.catalog_revision);
    freeze_worker_model(database, principal, &selected, thinking, &mut request).await?;
    request.tool_accounts = parent.tool_accounts.clone();
    request.worktree = parent.worktree.clone();
    request.allowed_tools = Some(
        crate::tools::registry::grantable_names(
            database,
            credentials,
            &handles.provider_operations,
            parent,
        )
        .await?
        .into_iter()
        .filter(|name| {
            agent
                .tools
                .as_ref()
                .is_none_or(|tools| tools.contains(name))
        })
        .collect(),
    );
    // Inherit frozen common rules, not the lead's selected persona or private
    // bot identity. This conversation belongs to the worker.
    request.project_context = parent.project_context.clone();
    let project = if parent.project_context.text.is_empty() {
        String::new()
    } else {
        format!("\n\n{}", parent.project_context.text)
    };
    request.instructions = Some(format!(
        "{}{project}\n\nYou are a delegated worker. Complete only your assigned scope; the shared root goal is context, not permission to expand the assignment. Report observed evidence and blockers to the lead.",
        coordinator::system_prompt(
            &configuration.preferences.custom_instructions,
            Some(agent.prompt.clone()),
            None
        )
    ));
    request.goal = parent.goal.clone();
    // The parent manifest was frozen at admission; the worker reuses exactly
    // those authorized references and adds no caller-selected ids.
    request.attachments = parent.attachments.clone();
    inherit_voice_binding(parent, &mut request);
    crate::policy::access::require_child(parent, &request)?;
    Ok(request)
}

/// Freezes the exact model settings and pool requirements a worker runs with.
async fn freeze_worker_model(
    database: &Database,
    principal: &str,
    selected: &coordinator::RuntimeCandidate,
    thinking: Option<crate::providers::ThinkingVariant>,
    request: &mut AdmittedRunRequest,
) -> anyhow::Result<()> {
    (request.model_settings_revision, request.model_settings) =
        crate::configuration::model_settings::freeze(
            database,
            principal,
            kanto_contracts::providers::model_settings::ModelSettingsTarget {
                provider_id: selected.provider_id.clone(),
                account_id: selected.accounts[0].id.clone(),
                model_id: selected.model_ids[0].clone(),
                catalog_revision: selected.catalog_revision,
                chat_id: None,
            },
            thinking,
        )
        .await?;
    if let Some(pool) = &request.selected_pool {
        request.model_settings = Default::default();
        request.model_settings_revision = None;
        let required = pool.requirements();
        request.model_settings.max_output_tokens =
            (required.output_tokens > 0).then_some(required.output_tokens);
    }
    Ok(())
}

/// The memory agent runs on a model the chat can reach. When it cannot, the fix is a
/// choice in Settings, so the error says that.
fn memory_model_unavailable(error: anyhow::Error) -> anyhow::Error {
    anyhow::anyhow!(
        "The memory agent cannot run on its model ({error}). Choose a memory agent model in Settings."
    )
}

/// The model a memory agent run uses: the configured agent model, or the parent
/// chat's own model when none is configured.
pub(crate) fn memory_worker_model(
    settings: &kanto_contracts::memory::MemorySettings,
    parent: &AdmittedRunRequest,
) -> Option<kanto_contracts::providers::pools::ModelSelection> {
    settings
        .agent_model
        .clone()
        .or_else(|| parent.model_selection.clone())
}

/// The memory agent is a worker with fixed instructions and the `memory` tool
/// only. It runs on the configured agent model or, when none is set, on the
/// parent's own model, and it keeps the parent's captured memory policy.
pub(crate) async fn prepare_memory_worker(
    database: &Database,
    data_dir: &Path,
    credential_store: &CredentialStore,
    credentials: &crate::credentials::CredentialCustody,
    handles: &crate::resources::RuntimeHandles,
    parent: &AdmittedRunRequest,
    task: &str,
) -> anyhow::Result<AdmittedRunRequest> {
    anyhow::ensure!(
        parent.connector_delegation.is_none(),
        "Connector sender-scoped memory agent is unavailable; no owner worker preparation."
    );
    let access_scope = crate::policy::access::captured(parent)?;
    let captured = parent
        .memory_settings
        .as_ref()
        .filter(|captured| captured.settings.mode.enabled())
        .ok_or_else(|| anyhow::anyhow!("Memory is off."))?;
    let configuration = parent
        .configuration
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("Parent has no frozen configuration."))?;
    let principal = parent
        .execution_principal
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("Parent has no provider authority."))?;
    let context = RunContext::new(
        database,
        data_dir,
        credential_store,
        credentials,
        handles.clone(),
    );
    let model_selection = memory_worker_model(&captured.settings, parent);
    let (selected, accepted_pool) = match captured.settings.agent_model.clone() {
        Some(selection) => resolve_requested_selection(
            &context,
            principal,
            Some(selection),
            None,
            None,
            None,
            None,
            None,
        )
        .await
        .map_err(memory_model_unavailable)?,
        None => resolve_requested_selection(
            &context,
            principal,
            parent.model_selection.clone(),
            parent.preferred_provider_id.as_deref(),
            parent.preferred_model_id.as_deref(),
            parent.preferred_account_id.as_deref(),
            None,
            None,
        )
        .await
        .map_err(memory_model_unavailable)?,
    };
    let mut request = AdmittedRunRequest::from_intent(AgentChatIntent {
        codemode: None,
        project_directory_id: parent.project_directory_id.clone(),
        preferred_account_id: Some(selected.accounts[0].id.clone()),
        model_selection,
        chat_id: 0,
        bot_id: None,
        access_scope,
        mode: kanto_contracts::runs::AgentRunMode::Build,
        prompt: task.to_owned(),
        agent_id: None,
        preferred_provider_id: Some(selected.provider_id.clone()),
        preferred_model_id: Some(selected.model_ids[0].clone()),
        thinking_variant: None,
        speed_variant: None,
        attachment_ids: Vec::new(),
        worktree: None,
    });
    request.execution_principal = Some(principal.to_owned());
    request.selected_pool = accepted_pool;
    request.memory_settings = parent.memory_settings.clone();
    request.memory_worker = true;
    request.memory_chat = Some(parent.chat_id);
    request.configuration = Some(configuration.clone());
    request.catalog_revision = Some(selected.catalog_revision);
    freeze_worker_model(database, principal, &selected, None, &mut request).await?;
    request.tool_accounts = parent.tool_accounts.clone();
    request.instructions = Some(crate::memory::MEMORY_AGENT_INSTRUCTIONS.into());
    inherit_voice_binding(parent, &mut request);
    crate::policy::access::require_child(parent, &request)?;
    Ok(request)
}

/// Compatible workers keep their own model selection and text-only history.
fn inherit_voice_binding(parent: &AdmittedRunRequest, request: &mut AdmittedRunRequest) {
    // Inherited realtime inference uses the worker's own messages and run
    // authority. Only an identical frozen direct route may reuse the call ID.
    if request.selected_pool.is_none()
        && request.preferred_provider_id == parent.preferred_provider_id
        && request.preferred_account_id == parent.preferred_account_id
        && request.preferred_model_id == parent.preferred_model_id
        && request.preferred_provider_id.as_deref() == Some("openai")
        && request
            .preferred_model_id
            .as_deref()
            .is_some_and(crate::providers::operations::realtime::supported)
    {
        request.voice_call = parent.voice_call.clone();
    }
}

/// A run that names no agent takes the default main agent. The agent contributes
/// only its identity (prompt, tools and the agent the chat records). The model still
/// comes from the saved selection, so this runs after `apply_saved_selection`.
fn apply_default_agent(
    request: &mut AdmittedRunRequest,
    configuration: &kanto_contracts::configuration::Configuration,
) {
    if request.agent_id.is_none() {
        request.agent_id = kanto_contracts::configuration::default_main_agent_id(
            configuration
                .agents
                .iter()
                .map(|agent| (agent.id.as_str(), agent.is_main_agent)),
        )
        .map(str::to_owned);
    }
}

fn apply_bot_selection(
    request: &mut AdmittedRunRequest,
    bot: &kanto_contracts::bots::Bot,
    scope: AdmissionScope,
) -> anyhow::Result<()> {
    use kanto_contracts::providers::pools::ModelSelection;
    if request.agent_id.is_none() {
        request.agent_id = Some(bot.agent_id.clone());
    }
    let unselected = request.model_selection.is_none()
        && request.preferred_provider_id.is_none()
        && request.preferred_model_id.is_none()
        && request.preferred_account_id.is_none();
    if let Some(selection) = &bot.model_selection {
        let matches = match (&request.model_selection, selection) {
            (Some(requested), _) => requested == selection,
            (
                None,
                ModelSelection::Direct {
                    provider_id,
                    account_id,
                    model_id,
                    ..
                },
            ) => {
                request.preferred_provider_id.as_ref() == Some(provider_id)
                    && request.preferred_account_id.as_ref() == Some(account_id)
                    && request.preferred_model_id.as_ref() == Some(model_id)
            }
            _ => false,
        };
        // A scheduled/independent request must keep its own exact pin too.
        anyhow::ensure!(
            scope != AdmissionScope::Independent || unselected || matches,
            "Choose the bot's saved model or pool and try again."
        );
        request.model_selection = Some(selection.clone());
        request.preferred_provider_id = None;
        request.preferred_model_id = None;
        request.preferred_account_id = None;
        if !matches {
            request.thinking_variant = None;
            request.speed_variant = None;
        }
    }
    if unselected || bot.model_selection.is_some() {
        if bot.model_selection.is_none() && !bot.model.is_empty() {
            validate_pins(Some(&bot.provider), Some(&bot.model), None)?;
            request.preferred_provider_id = Some(bot.provider.clone());
            request.preferred_model_id = Some(bot.model.clone());
        }
        if request.thinking_variant.is_none() && !bot.thinking_variant.is_empty() {
            let thinking = crate::providers::ThinkingVariant::from_label(&bot.thinking_variant);
            anyhow::ensure!(
                thinking.label() == bot.thinking_variant,
                "The bot's reasoning level isn't available."
            );
            request.thinking_variant = Some(thinking);
        }
    }
    Ok(())
}

/// Explicit composer pins win. The selected Main profile supplies its saved
/// model only for unselected intent, then global future defaults. Recovery never
/// calls this resolver and cannot substitute today's configuration.
fn apply_saved_selection(
    request: &mut AdmittedRunRequest,
    configuration: &kanto_contracts::configuration::Configuration,
) -> anyhow::Result<()> {
    let agent = request
        .agent_id
        .as_deref()
        .map(|id| {
            configuration
                .agents
                .iter()
                .find(|a| a.id == id && a.is_main_agent)
                .ok_or_else(|| anyhow::anyhow!("The selected agent isn't available."))
        })
        .transpose()?;
    let unselected = request.model_selection.is_none()
        && request.preferred_provider_id.is_none()
        && request.preferred_model_id.is_none()
        && request.preferred_account_id.is_none();
    if !unselected {
        return Ok(());
    }
    if let Some(agent) = agent {
        if let Some(selection) = &agent.model_selection {
            request.model_selection = Some(selection.clone());
        } else if !agent.model.is_empty() {
            // A profile with no model (a fresh install's seeded one) pins nothing,
            // so the chat's default applies.
            validate_pins(Some(&agent.provider), Some(&agent.model), None)?;
            request.preferred_provider_id = Some(agent.provider.clone());
            request.preferred_model_id = Some(agent.model.clone());
        }
        if request.model_selection.is_some() || request.preferred_provider_id.is_some() {
            let thinking =
                crate::providers::ThinkingVariant::from_label(&agent.default_thinking_variant);
            anyhow::ensure!(
                thinking.label() == agent.default_thinking_variant,
                "The agent's reasoning level isn't available."
            );
            if request.thinking_variant.is_none() {
                request.thinking_variant = Some(thinking);
            }
            return Ok(());
        }
    }
    if let Some(defaults) = &configuration.default_runtime {
        request.model_selection = defaults.model_selection.clone();
        if request.model_selection.is_none() {
            validate_pins(Some(&defaults.provider_id), Some(&defaults.model_id), None)?;
            request.preferred_provider_id = Some(defaults.provider_id.clone());
            request.preferred_model_id = Some(defaults.model_id.clone());
        }
        if request.thinking_variant.is_none() {
            request.thinking_variant = Some(defaults.thinking_variant);
        }
    }
    Ok(())
}

async fn require_local_chat(
    tx: &mut crate::storage::db::Transaction<'_>,
    chat: i64,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        !crate::storage::db::queries::runs::connector_admission::chat_is_connector(tx, chat)
            .await?,
        "External connector conversations require isolated delegated admission; local chat cannot strip sender authority or continue their private history."
    );
    Ok(())
}

/// All local task/child/continuation writers call this AFTER binding the final
/// chat/project/budget and BEFORE snapshot encode. No commit or external effect;
/// a denial rolls back the whole writer. Delegated callers use their sealed owner.
pub(crate) async fn freeze_prepared_in(
    tx: &mut crate::storage::db::Transaction<'_>,
    context: &RunContext<'_>,
    principal: &Principal,
    run_id: &str,
    request: &mut AdmittedRunRequest,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        request.connector_delegation.is_none()
            && request.execution_principal.as_deref() == Some(principal.user_id()),
        "Local admission cannot capture delegated authority."
    );
    let method = match request.preferred_account_id.as_deref() {
        Some(id) => crate::storage::db::queries::providers::account_method_in(tx, id)
            .await?
            .unwrap_or_default(),
        None => String::new(),
    };
    if request
        .preferred_provider_id
        .as_deref()
        .and_then(|provider| crate::providers::adapters::find_adapter(provider, &method))
        .is_some_and(|a| a.session_provider().is_some())
    {
        crate::storage::db::queries::tasks::require_session_budget_in(tx, run_id).await?;
    }
    let access = crate::policy::access::captured(request)?;
    let tool_policy = crate::policy::settings::ToolPolicies::capture(
        tx,
        principal.user_id(),
        request.project_directory_id.as_deref(),
    )
    .await?;
    request.tool_policy_revision = Some(tool_policy.revision);
    request.internet = tool_policy.policy.internet;
    request.installed_tools = crate::tools::installed::capture(
        tx,
        principal.user_id(),
        request.project_directory_id.as_deref(),
        access,
    )
    .await?;
    let refs = request
        .configuration
        .as_ref()
        .map(|c| c.preferences.instruction_bundles.as_slice())
        .unwrap_or(&[]);
    request.instruction_bundles =
        crate::extensions::bindings::capture_instructions(tx, principal.user_id(), refs).await?;
    let uninstalled = crate::hooks::HookInstallation::default();
    let installed = context.admission_hook_installation()?;
    let installation = installed.unwrap_or(&uninstalled);
    let observable = if installed.is_some() {
        installation.events.as_slice()
    } else {
        &[]
    };
    crate::hooks::freeze_prepared(
        tx,
        principal,
        run_id,
        request,
        vec![],
        observable,
        installation,
    )
    .await?;
    anyhow::ensure!(
        !context.handles.lifecycle.is_stopping(),
        "The server stopped while starting the run."
    );
    // The existing child owner already verified equal/narrower scope and holds
    // root/parent writer locks. Inherit only from an actually accepted, current
    // original parent; never from this context's fresh caller or public root ID.
    crate::storage::db::queries::runs::original_authority::inherit_child_if_present_in(
        tx, run_id, request,
    )
    .await
}

fn validate_selection_shape(intent: &AgentChatIntent) -> anyhow::Result<()> {
    use kanto_contracts::providers::pools::ModelSelection;
    match &intent.model_selection {
        Some(ModelSelection::PoolAlias {
            pool_id,
            alias_id,
            revision,
        }) => {
            anyhow::ensure!(
                intent.preferred_provider_id.is_none()
                    && intent.preferred_model_id.is_none()
                    && intent.preferred_account_id.is_none(),
                "Choose a model or a pool, not both."
            );
            anyhow::ensure!(
                *revision > 0
                    && !pool_id.is_empty()
                    && !alias_id.is_empty()
                    && pool_id.len() <= 256
                    && alias_id.len() <= 256
                    && !pool_id
                        .chars()
                        .chain(alias_id.chars())
                        .any(char::is_control),
                "The saved pool isn't valid."
            );
            Ok(())
        }
        Some(ModelSelection::Direct {
            provider_id,
            account_id,
            model_id,
            ..
        }) => {
            validate_pins(Some(provider_id), Some(model_id), Some(account_id))?;
            anyhow::ensure!(
                intent
                    .preferred_provider_id
                    .as_ref()
                    .is_none_or(|id| id == provider_id)
                    && intent
                        .preferred_account_id
                        .as_ref()
                        .is_none_or(|id| id == account_id)
                    && intent
                        .preferred_model_id
                        .as_ref()
                        .is_none_or(|id| id == model_id),
                "The model choices conflict."
            );
            Ok(())
        }
        None => validate_pins(
            intent.preferred_provider_id.as_deref(),
            intent.preferred_model_id.as_deref(),
            intent.preferred_account_id.as_deref(),
        ),
    }
}

#[allow(clippy::too_many_arguments)]
async fn resolve_requested_selection(
    context: &RunContext<'_>,
    principal: &str,
    selection: Option<kanto_contracts::providers::pools::ModelSelection>,
    provider: Option<&str>,
    model: Option<&str>,
    account: Option<&str>,
    thinking: Option<crate::providers::ThinkingVariant>,
    speed: Option<crate::providers::SpeedVariant>,
) -> anyhow::Result<(
    coordinator::RuntimeCandidate,
    Option<crate::providers::pools::AcceptedSelection>,
)> {
    use kanto_contracts::providers::pools::ModelSelection;
    let Some(selection) = selection else {
        return Ok((
            resolve_selection(
                context, principal, provider, model, account, thinking, speed,
            )
            .await?,
            None,
        ));
    };
    let accepted = crate::providers::pools::admit_selection(
        context.database,
        principal,
        selection.clone(),
        crate::providers::pools::EngineRouting::NativePerOperation,
    )
    .await
    .map_err(
        |error| match error.downcast_ref::<crate::providers::pools::Failure>() {
            Some(crate::providers::pools::Failure::NoRoutes(routes))
                if crate::providers::pools::model_gone(routes) =>
            {
                if matches!(selection, ModelSelection::Direct { .. }) {
                    anyhow::Error::new(ModelUnavailable).context(error.to_string())
                } else {
                    ModelUnavailable.into()
                }
            }
            _ => error,
        },
    )?;
    let route = crate::providers::pools::admission_route(context.database, &accepted).await?;
    let selected = resolve_selection(
        context,
        principal,
        Some(&route.provider_id),
        Some(&route.model_id),
        Some(&route.account_id),
        thinking,
        speed,
    )
    .await?;
    anyhow::ensure!(
        selected.catalog_revision == route.model_revision
            && selected
                .models
                .iter()
                .any(|m| m.id == route.model_id && m.protocol == route.protocol),
        "The model list changed. Send the message again."
    );
    // Non-default speed has per-target semantics not present in alias policy.
    anyhow::ensure!(
        !accepted.is_pool() || speed.is_none_or(|s| s == crate::providers::SpeedVariant::Default),
        "Pools don't support a speed setting."
    );
    Ok((
        selected,
        matches!(selection, ModelSelection::PoolAlias { .. }).then_some(accepted),
    ))
}

fn validate_pins(
    provider: Option<&str>,
    model: Option<&str>,
    account: Option<&str>,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        !provider.is_some_and(|pin| pin.trim().is_empty())
            && !model.is_some_and(|pin| pin.trim().is_empty())
            && !account.is_some_and(|pin| pin.trim().is_empty())
            && !(provider.is_none() && (model.is_some() || account.is_some())),
        "Choose a provider, model and account."
    );
    Ok(())
}

/// Shared selection validation: exact pins, availability, reasoning/speed
/// capability. Both root and worker admission use this, so a delegated worker
/// is never admitted with a broader or different binding than requested.
#[allow(clippy::too_many_arguments)]
async fn resolve_selection(
    context: &RunContext<'_>,
    principal: &str,
    provider: Option<&str>,
    model: Option<&str>,
    account: Option<&str>,
    thinking: Option<crate::providers::ThinkingVariant>,
    speed: Option<crate::providers::SpeedVariant>,
) -> anyhow::Result<coordinator::RuntimeCandidate> {
    let selected = coordinator::resolve_runtimes(context, principal, provider, model, account)
        .await?
        .into_iter()
        .next()
        .ok_or(ModelUnavailable)?;
    let model_id = selected.model_ids.first().ok_or(ModelUnavailable)?;
    let selected_model = selected
        .models
        .iter()
        .find(|m| &m.id == model_id)
        .ok_or(ModelUnavailable)?;
    let selected_adapter = crate::providers::adapters::find_adapter(
        &selected.provider_id,
        &selected
            .accounts
            .first()
            .map(|a| a.method.as_str())
            .unwrap_or_default(),
    )
    .ok_or_else(|| anyhow::anyhow!("The selected provider isn't available."))?;
    if crate::providers::session::capability(selected_adapter, selected_model)?.is_none() {
        anyhow::ensure!(
            selected_model.supports_forced_tool_choice
                || selected_model
                    .metadata
                    .get("tool_call")
                    .or_else(|| selected_model.metadata.pointer("/models_dev/tool_call"))
                    .and_then(serde_json::Value::as_bool)
                    != Some(false),
            "The selected model does not support tool calling required by native runs. Choose a tool-capable conversation model."
        );
    }
    anyhow::ensure!(
        !selected.accounts.is_empty(),
        "The selected account isn't available."
    );
    if let Some(thinking) = thinking.filter(|v| *v != crate::providers::ThinkingVariant::Default) {
        if !crate::providers::inference::client::allows_thinking(selected_model, thinking) {
            anyhow::bail!("The selected reasoning level isn't available. Choose another.");
        }
    }
    if let Some(speed) = speed.filter(|v| *v != crate::providers::SpeedVariant::Default) {
        if !crate::providers::inference::client::allows_speed(selected_model, speed) {
            anyhow::bail!("The selected speed isn't available. Choose another.");
        }
    }
    Ok(selected)
}

#[cfg(test)]
#[path = "admission/tests.rs"]
mod tests;

//! Atomic task, independent conversation, objective and queued attempt admission.
use crate::identity::Principal;
use crate::runs::context::AdmittedRunRequest;
use crate::storage::db::queries::tasks::admission::{self as task_admission, NewTaskExecution};
use crate::storage::unix_timestamp;
use kanto_contracts::{
    runs::AgentRunMode,
    tasks::{SubmitTask, TaskHandle},
};
use sha2::{Digest, Sha256};
mod original_authority;

pub fn validate(input: &SubmitTask) -> anyhow::Result<()> {
    anyhow::ensure!(
        !input.operation_id.is_empty()
            && input.operation_id.len() <= 128
            && input
                .operation_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)),
        "Invalid task operation ID."
    );
    anyhow::ensure!(
        !input.request.prompt.trim().is_empty() && input.request.prompt.len() <= 8192,
        "Task objective must contain 1–8192 bytes, matching the conversation goal contract."
    );
    anyhow::ensure!(input.request.chat_id >= 0, "Invalid caller conversation.");
    anyhow::ensure!(
        input.request.mode == AgentRunMode::Build,
        "A task requires an explicit execution request, not planning mode."
    );
    // Criteria are optional: the objective alone defines the requested work.
    anyhow::ensure!(
        input.acceptance_criteria.len() <= 32
            && input
                .acceptance_criteria
                .iter()
                .all(|s| !s.trim().is_empty() && s.len() <= 4096),
        "Use at most 32 acceptance criteria, each nonempty and up to 4096 bytes."
    );
    anyhow::ensure!(
        input.limits.model_attempts > 0 && input.limits.elapsed_seconds > 0,
        "Choose positive model-attempt and elapsed-time limits explicitly."
    );
    Ok(())
}

/// Hash only submitted intent, not caller-forged backend fields or subsequently
/// changing configuration. Attachment ordering and exact pins remain significant.
pub fn intent_hash(input: &SubmitTask) -> anyhow::Result<String> {
    intent_hash_for_workflow(input, None)
}

pub(crate) fn intent_hash_for_workflow(
    input: &SubmitTask,
    workflow: Option<(&kanto_contracts::workflows::Reference, &serde_json::Value)>,
) -> anyhow::Result<String> {
    validate(input)?;
    let r = &input.request;
    let bytes = serde_json::to_vec(&(
        r.chat_id,
        &r.bot_id,
        &r.prompt,
        r.mode,
        r.access_scope,
        &r.agent_id,
        &r.project_directory_id,
        &r.preferred_provider_id,
        &r.preferred_model_id,
        &r.preferred_account_id,
        r.thinking_variant,
        r.speed_variant,
        &r.attachment_ids,
        &r.model_selection,
        &input.acceptance_criteria,
        &input.limits,
    ))?;
    let mut hash = Sha256::new();
    hash.update(bytes);
    if let Some(workflow) = workflow {
        hash.update(b"kanto-workflow-script-v1");
        hash.update(serde_json::to_vec(&workflow)?);
    }
    Ok(data_encoding::HEXLOWER.encode(&hash.finalize()))
}

/// `prepared` comes from the common run preparer, never directly from a wire
/// request. Current principal, bot and directory authority are checked again in
/// the write transaction. A dispatch acknowledgement cannot precede this commit.
pub async fn admit(
    context: &crate::runs::coordinator::RunContext<'_>,
    principal: &Principal,
    input: &SubmitTask,
    prepared: AdmittedRunRequest,
) -> anyhow::Result<TaskHandle> {
    admit_in(context, principal, input, prepared, None).await
}

/// Only the privately constructed occurrence custody can request scheduled
/// acceptance. Capture is committed with the same ordinary task/run writer.
pub async fn admit_scheduled(
    context: &crate::runs::coordinator::RunContext<'_>,
    principal: &Principal,
    submission: &crate::schedules::admission::ScheduledSubmission,
    prepared: AdmittedRunRequest,
) -> anyhow::Result<TaskHandle> {
    admit_in(
        context,
        principal,
        submission.intent(),
        prepared,
        Some(submission),
    )
    .await
}

async fn admit_in(
    context: &crate::runs::coordinator::RunContext<'_>,
    principal: &Principal,
    input: &SubmitTask,
    mut prepared: AdmittedRunRequest,
    schedule: Option<&crate::schedules::admission::ScheduledSubmission>,
) -> anyhow::Result<TaskHandle> {
    let _original_admission =
        original_authority::begin(context, principal, schedule.is_some()).await?;
    let database = context.database;
    let hash = intent_hash_for_workflow(
        input,
        prepared.workflow.as_ref().map(|w| (&w.reference, &w.args)),
    )?;
    anyhow::ensure!(
        principal.is_admin()
            && prepared.execution_principal.as_deref() == Some(principal.user_id()),
        "Task principal mismatch."
    );
    anyhow::ensure!(
        prepared.configuration.is_some()
            && prepared.instructions.is_some()
            && (prepared.workflow.is_some()
                || (prepared.catalog_revision.is_some()
                    && prepared.preferred_account_id.is_some()
                    && prepared.preferred_model_id.is_some()
                    && prepared.preferred_provider_id.is_some())),
        "Task execution context was not prepared."
    );
    anyhow::ensure!(
        prepared.mode == AgentRunMode::Build
            && prepared.access_scope == Some(input.request.access_scope)
            && prepared.prompt.trim() == input.request.prompt.trim(),
        "Task assignment changed during preparation."
    );
    let selected_files = input
        .request
        .attachment_ids
        .iter()
        .map(|id| {
            prepared
                .attachments
                .iter()
                .find(|a| &a.file.id == id)
                .map(|a| a.file.clone())
                .ok_or_else(|| anyhow::anyhow!("Task attachment was not authorized."))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    anyhow::ensure!(
        prepared.attachment_ids == input.request.attachment_ids,
        "Task attachment selection changed."
    );
    let attachments = serde_json::to_string(&selected_files)?;
    let caller = (input.request.chat_id > 0).then_some(input.request.chat_id);
    let deadline = (unix_timestamp()? as i64)
        .checked_add(i64::from(input.limits.elapsed_seconds))
        .ok_or_else(|| anyhow::anyhow!("Invalid task deadline."))?;
    let title = input
        .request
        .prompt
        .trim()
        .chars()
        .take(80)
        .collect::<String>();
    let criteria = serde_json::to_string(&input.acceptance_criteria)?;
    let limits = serde_json::to_string(&input.limits)?;
    // Preparation may validate a trimmed view, but the accepted task retains
    // submitted text exactly (Unicode, CRLF and final newlines included).
    prepared.prompt = input.request.prompt.clone();
    let instructions = prepared
        .instructions
        .as_mut()
        .ok_or_else(|| anyhow::anyhow!("Task instructions missing."))?;
    if !input.acceptance_criteria.is_empty() {
        instructions.push_str(&format!("\n\nTask acceptance criteria (report evidence; a completed attempt alone is not acceptance):\n{}", input.acceptance_criteria.iter().map(|s| format!("- {s}")).collect::<Vec<_>>().join("\n")));
    }
    let run_id = crate::runs::service::new_run_id();
    // Admission keeps the lock and authority checks in the same transaction as
    // every insert; only the domain decides which outcomes are acceptable.
    let mut tx = database.write_transaction().await?;
    if schedule.is_none() {
        crate::runs::admission::original_authority::require_in(context, &mut tx, principal).await?;
    }
    anyhow::ensure!(
        !context.handles.lifecycle.is_stopping(),
        "Runtime stopped before task acceptance."
    );
    let enabled = task_admission::principal_enabled(&mut tx, principal.user_id()).await?;
    anyhow::ensure!(enabled, "Task authority is unavailable.");
    let existing =
        task_admission::find_submission(&mut tx, principal.user_id(), &input.operation_id).await?;
    if let Some((task_id, old_hash, chat_id, run_id)) = existing {
        anyhow::ensure!(
            old_hash == hash,
            "Operation ID already belongs to different task intent."
        );
        if let Some(submission) = schedule {
            submission
                .require_committed_in(&mut tx, principal, &run_id)
                .await?;
        }
        // Observation of an existing operation never re-admits, debits,
        // restarts or attaches the observer's newer caller to the old run.
        tx.rollback().await?;
        return Ok(TaskHandle {
            task_id,
            chat_id,
            run_id,
        });
    }
    // Caller history never becomes task history. The binding is only
    // provenance and must not let an owned bot borrow a foreign thread.
    if let Some(chat) = caller {
        let foreign =
            task_admission::caller_has_foreign_task(&mut tx, chat, principal.user_id()).await?;
        anyhow::ensure!(!foreign, "Caller task is unavailable.");
        let exists = task_admission::chat_exists(&mut tx, chat).await?;
        anyhow::ensure!(exists, "Caller conversation is unavailable.");
        if let Some((bot, owner)) = task_admission::chat_bot(&mut tx, chat).await? {
            anyhow::ensure!(
                owner == principal.user_id() && prepared.bot_id.as_deref() == Some(bot.as_str()),
                "Caller bot authority changed."
            );
        } else {
            anyhow::ensure!(
                prepared.bot_id.is_none(),
                "Task cannot rebind its caller's identity."
            );
        }
    }
    if let Some(bot) = &prepared.bot_id {
        let owned = task_admission::bot_owned(&mut tx, bot, principal.user_id()).await?;
        anyhow::ensure!(owned, "Task bot authority is unavailable.");
    }
    let project: Option<i64> = if let Some(directory) = &prepared.project_directory_id {
        let project =
            task_admission::project_for_directory(&mut tx, directory, principal.user_id()).await?;
        anyhow::ensure!(
            crate::storage::db::queries::runs::chat_admission::project_available(
                &mut tx,
                principal.user_id(),
                directory,
                project,
            )
            .await?,
            "Task project grant is unavailable."
        );
        project
    } else {
        None
    };
    let chat_id: i64 =
        task_admission::insert_chat(&mut tx, &title, project, prepared.bot_id.as_deref()).await?;
    if let Some(directory) = &prepared.project_directory_id {
        let attached = crate::storage::db::queries::conversations::chat_tools::attach_scratch(
            &mut tx, directory, chat_id,
        )
        .await?;
        anyhow::ensure!(
            attached == *directory,
            "Task scratch workspace changed before acceptance."
        );
    }
    prepared.chat_id = chat_id;
    prepared.goal = Some(kanto_contracts::conversations::ChatGoal {
        chat_id,
        revision: 1,
        value: Some(prepared.prompt.clone()),
    });
    task_admission::insert_goal(&mut tx, chat_id, &prepared.prompt).await?;
    task_admission::insert_user_message(&mut tx, chat_id, &prepared.prompt, &attachments).await?;
    if let (Some(provider), Some(model)) = (
        &prepared.preferred_provider_id,
        &prepared.preferred_model_id,
    ) {
        crate::storage::db::queries::conversations::runtime_selections::save_runtime_selection(
            &mut tx,
            chat_id,
            prepared.agent_id.as_deref().unwrap_or(""),
            provider,
            model,
            prepared
                .thinking_variant
                .unwrap_or(crate::providers::ThinkingVariant::Default)
                .label(),
            prepared.model_selection.as_ref(),
        )
        .await?;
        crate::storage::db::queries::runs::chat_admission::save_access_scope(
            &mut tx,
            chat_id,
            crate::policy::access::captured(&prepared)?,
        )
        .await?;
    }
    // A model-free script has no next-send runtime preference. Its accepted
    // access remains in the run snapshot; choosing a model for a later chat
    // turn must establish that turn's preference instead of inventing one here.
    prepared.memory_settings =
        crate::storage::db::queries::settings_context_memory::capture_for_admission(
            &mut tx,
            principal.user_id(),
            chat_id,
        )
        .await?;
    let provisional = prepared.encode_snapshot()?;
    task_admission::insert_queued_run(&mut tx, &run_id, chat_id, &provisional).await?;
    let task_id: i64 = task_admission::insert_note(&mut tx, &title).await?;
    task_admission::insert_execution(
        &mut tx,
        &NewTaskExecution {
            task_id,
            principal_id: principal.user_id(),
            operation_id: &input.operation_id,
            intent_hash: &hash,
            objective: &prepared.prompt,
            criteria_json: &criteria,
            caller_chat_id: caller,
            bot_id: prepared.bot_id.as_deref(),
            run_id: &run_id,
            limits_json: &limits,
            model_limit: i64::from(input.limits.model_attempts),
            tool_limit: i64::from(input.limits.tool_calls),
            worker_limit: i64::from(input.limits.parallel_workers),
            deadline,
            chat_id,
        },
    )
    .await?;
    if let Some(workflow) = &prepared.workflow {
        crate::workflows::require_capture_in(&mut tx, principal, workflow).await?;
        if let Some(caller) = caller {
            crate::storage::db::queries::workflows::require_report_recipient_in(
                &mut tx,
                principal.user_id(),
                caller,
            )
            .await?;
            crate::storage::db::queries::runs::root_reports::expect_in(&mut tx, &run_id, caller)
                .await?;
        }
    }
    // Budget, hooks, tool policy, selected instructions and memory commit with
    // the SAME accepted task. The provisional row is never externally visible.
    crate::runs::admission::freeze_prepared_in(&mut tx, context, principal, &run_id, &mut prepared)
        .await?;
    if let Some(submission) = schedule {
        submission
            .freeze(&mut tx, principal, &prepared, &run_id)
            .await?;
    }
    anyhow::ensure!(
        crate::storage::db::queries::runs::chat_admission::freeze_queued_request(
            &mut tx,
            &run_id,
            principal.user_id(),
            &provisional,
            &prepared.encode_snapshot()?,
        )
        .await?,
        "Task snapshot changed before acceptance."
    );
    if schedule.is_some() {
        crate::runs::admission::original_authority::require_bot_engine_in(&mut tx, &prepared)
            .await?;
        crate::storage::db::queries::runs::original_authority::freeze_scheduled_in(
            &mut tx, &run_id, &prepared,
        )
        .await?;
    } else {
        crate::runs::admission::original_authority::freeze_in(
            context, &mut tx, principal, &run_id, &prepared,
        )
        .await?;
    }
    crate::runs::admission::original_authority::require_accepted_in(
        context, &mut tx, &run_id, &prepared,
    )
    .await?;
    if schedule.is_none() {
        crate::runs::admission::original_authority::require_in(context, &mut tx, principal).await?;
    }
    tx.commit().await?;
    Ok(TaskHandle {
        task_id,
        chat_id,
        run_id,
    })
}

//! Ordered, idempotent human steering. Application occurs only between model
//! turns, never by rewriting an outstanding provider request or tool operation.
use crate::identity::{caller::AuthenticatedCaller, Principal};
use crate::storage::db::queries::tasks::steering::{self as queries, SteeringRow};
use crate::storage::{
    db::{Database, Transaction},
    unix_timestamp,
};
use anyhow::Context;
use kanto_contracts::{
    attachments::Attachment,
    conversations::{sessions::StoredMessage, steering::SteerChat},
    providers::wire::{ChatMessage, ChatRole},
    runs::RunLifecycleState,
    tasks::controls::{SteerTask, SteeringReceipt},
};

fn receipt(task_id: i64, row: SteeringRow) -> SteeringReceipt {
    let (sequence, operation_id, message, received_at, applied_message_id) = row;
    SteeringReceipt {
        task_id,
        sequence,
        operation_id,
        message,
        received_at,
        applied_message_id,
    }
}

pub async fn submit(
    db: &Database,
    principal: &Principal,
    input: &SteerTask,
) -> anyhow::Result<SteeringReceipt> {
    let task = super::inspect(db, principal, input.task_id).await?;
    let row = submit_to_run(
        db,
        principal.user_id(),
        &task.handle.run_id,
        &input.operation_id,
        &input.message,
    )
    .await?;
    Ok(receipt(input.task_id, row))
}

/// The caller authorizes the target run before submitting; SQL also checks its owner.
pub(crate) async fn submit_to_run(
    db: &Database,
    principal: &str,
    run: &str,
    operation: &str,
    message: &str,
) -> anyhow::Result<SteeringRow> {
    submit_run_with_voice(db, principal, run, operation, message, None).await
}
pub(crate) async fn submit_voice(
    db: &Database,
    caller: &crate::identity::caller::AuthenticatedCaller,
    run: &str,
    call: &str,
    input: &crate::conversations::calls::VoiceInput,
) -> anyhow::Result<()> {
    submit_run_with_voice(
        db,
        caller.principal().user_id(),
        run,
        &format!("voice_{}", input.turn),
        &format!(
            "Voice message ({:.1} s) · not transcribed",
            f64::from(input.duration_ms) / 1000.0
        ),
        Some((caller, call, input)),
    )
    .await?;
    Ok(())
}
async fn submit_run_with_voice(
    db: &Database,
    principal: &str,
    run: &str,
    operation: &str,
    message: &str,
    voice: Option<(
        &crate::identity::caller::AuthenticatedCaller,
        &str,
        &crate::conversations::calls::VoiceInput,
    )>,
) -> anyhow::Result<SteeringRow> {
    anyhow::ensure!(
        !operation.is_empty()
            && operation.len() <= 128
            && operation
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)),
        "Invalid steering operation."
    );
    anyhow::ensure!(
        !message.trim().is_empty() && message.len() <= 8192,
        "Steering requires 1–8192 bytes of text."
    );
    let (_, original, _, _, _) = crate::storage::db::queries::runs::agent_run_execution(db, run)
        .await?
        .context("Run is unavailable.")?;
    let captured = crate::runs::context::AdmittedRunRequest::decode_stored_snapshot(&original)?;
    anyhow::ensure!(captured.workflow.is_none(), "Workflow scripts cannot consume steering or resume. Stop and inspect retained results before a new operation.");
    let mut tx = db.write_transaction().await?;
    let (row, inserted) = submit_run(&mut tx, principal, run, operation, message, None).await?;
    if let Some((caller, call, input)) = voice.filter(|_| inserted) {
        anyhow::ensure!(
            captured.voice_call.as_deref() == Some(call),
            "Voice steering belongs to another call."
        );
        caller.verify_in_transaction(&mut tx).await?;
        crate::storage::db::queries::conversations::calls::require_live(
            &mut tx,
            principal,
            call,
            captured.chat_id,
        )
        .await?;
        crate::storage::db::queries::conversations::calls::accept_turn(
            &mut tx,
            call,
            input,
            run,
            true,
            None,
            Some(row.0),
        )
        .await?;
        caller.verify_in_transaction(&mut tx).await?;
    }
    tx.commit().await?;
    Ok(row)
}

/// Queue a message for the current chat run. False means there's no run that
/// can take it. An accepted client ID remains idempotent after that run ends.
pub async fn submit_chat(
    caller: &AuthenticatedCaller,
    chat: i64,
    input: &SteerChat,
) -> anyhow::Result<bool> {
    anyhow::ensure!(chat > 0 && input.valid());
    let resources = caller.resources();
    let db = &resources.store.database;
    let principal = caller.principal();
    // Task, worker and voice operation IDs cannot contain a colon.
    let operation = format!("chat:{}", input.client_id);
    let mut prepared = None;
    loop {
        let mut tx = db.write_transaction().await?;
        caller.verify_in_transaction(&mut tx).await?;
        if let Some((text, json)) =
            queries::chat_submission(&mut tx, chat, principal.user_id(), &operation).await?
        {
            let files: Vec<Attachment> = serde_json::from_str(&json)?;
            anyhow::ensure!(
                text == input.text && files.iter().map(|a| &a.file.id).eq(&input.attachments)
            );
            return Ok(true);
        }
        let Some((run, raw)) = queries::active_chat_run(&mut tx, chat, principal.user_id()).await?
        else {
            return Ok(false);
        };
        let captured = crate::runs::context::AdmittedRunRequest::decode_stored_snapshot(&raw)?;
        anyhow::ensure!(captured.workflow.is_none());
        let attachments = if input.attachments.is_empty() {
            "[]".to_owned()
        } else if let Some((prepared_run, attachments)) = prepared {
            // Never follow an active-run change with files authorized for the old run.
            if run != prepared_run {
                return Ok(false);
            }
            attachments
        } else {
            let directory = captured
                .project_directory_id
                .as_deref()
                .ok_or(crate::attachments::Failure::Forbidden)?;
            drop(tx);
            let mut attachments = Vec::with_capacity(input.attachments.len());
            for id in &input.attachments {
                let file =
                    crate::attachments::service::scoped(db, principal, directory, id).await?;
                anyhow::ensure!(!file.retired, crate::attachments::Failure::Forbidden);
                attachments.push(file);
            }
            prepared = Some((run, serde_json::to_string(&attachments)?));
            continue;
        };
        submit_run(
            &mut tx,
            principal.user_id(),
            &run,
            &operation,
            &input.text,
            Some(&attachments),
        )
        .await?;
        caller.verify_in_transaction(&mut tx).await?;
        tx.commit().await?;
        return Ok(true);
    }
}

async fn submit_run(
    tx: &mut Transaction<'_>,
    principal: &str,
    run: &str,
    operation: &str,
    message: &str,
    attachments_json: Option<&str>,
) -> anyhow::Result<(SteeringRow, bool)> {
    queries::lock_run(tx, run).await?;
    let target = queries::target_for_run(tx, run)
        .await?
        .context("Run has no steering target.")?;
    let (status, phase) = queries::find_state(tx, run, principal)
        .await?
        .context("Run is unavailable.")?;
    if let Some(old) = queries::find_by_operation(tx, &target, operation).await? {
        anyhow::ensure!(
            old.2 == message,
            "Operation ID already belongs to different steering."
        );
        return Ok((old, false));
    }
    anyhow::ensure!(
        matches!(
            crate::runs::lifecycle::parse_status(&status)?,
            RunLifecycleState::Queued | RunLifecycleState::Running
        ) && !matches!(phase.as_str(), "settling" | "checks"),
        "This attempt is no longer accepting steering. Inspect its result before continuing."
    );
    anyhow::ensure!(
        queries::pending_count(tx, &target).await? < 64,
        "Pending steering queue is full; wait for application or stop the task."
    );
    let sequence = queries::next_sequence(tx, &target).await?;
    let now = unix_timestamp()? as i64;
    queries::insert(
        tx,
        &target,
        sequence,
        operation,
        message,
        principal,
        now,
        attachments_json,
    )
    .await?;
    Ok((
        (
            sequence,
            operation.to_owned(),
            message.to_owned(),
            now,
            None,
        ),
        true,
    ))
}

pub async fn list(
    db: &Database,
    principal: &Principal,
    task: i64,
    after: i64,
) -> anyhow::Result<Vec<SteeringReceipt>> {
    anyhow::ensure!(after >= 0, "Invalid steering cursor.");
    super::inspect(db, principal, task).await?;
    Ok(queries::list_steering(db, task, after, principal.user_id())
        .await?
        .into_iter()
        .map(|row| receipt(task, row))
        .collect())
}

/// With `closing`, an empty queue seals further admission
/// under the run lock; late messages cannot be acknowledged then lost in the gap
/// between a final model answer and terminal settlement.
pub(crate) async fn apply(
    db: &Database,
    run: &str,
    closing: bool,
) -> anyhow::Result<Vec<ChatMessage>> {
    let mut tx = db.write_transaction().await?;
    let Some(target) = queries::target_for_run(&mut tx, run).await? else {
        return Ok(Vec::new());
    };
    anyhow::ensure!(
        queries::lock_running(&mut tx, run).await? == 1,
        "Task is not running; steering was not applied."
    );
    let chat = queries::run_chat(&mut tx, run)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Task authority was revoked."))?;
    let rows = queries::pending_rows(&mut tx, &target).await?;
    if closing && rows.is_empty() {
        crate::runs::lifecycle::seal_steering_in(&mut tx, run).await?;
    }
    let mut messages = Vec::with_capacity(rows.len());
    for (sequence, text, attachments_json) in rows {
        let files: Vec<Attachment> = attachments_json
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default();
        let mut input = ChatMessage::text(ChatRole::User, text.clone());
        if !files.is_empty() {
            input.content.push_str("\n\nUploaded files:\n");
            for file in &files {
                use std::fmt::Write as _;
                writeln!(
                    input.content,
                    "- {} ({}, {} bytes, {})",
                    file.file.name, file.file.content_type, file.file.size, file.file.id
                )?;
            }
            input
                .content
                .push_str("Use read_attachment to read these files.");
        }
        let provider_payload_json = (!files.is_empty())
            .then(|| serde_json::to_string(&input))
            .transpose()?;
        let id = crate::storage::db::queries::conversations::save_message_in(
            &mut tx,
            &StoredMessage {
                steered: true,
                id: 0,
                chat_id: chat,
                role: "user".into(),
                content: text,
                attachments: files.into_iter().map(|file| file.file).collect(),
                provider_payload_json,
                tool_name: None,
                tool_title: None,
                tool_target: None,
                tool_success: None,
                tool_presentation_json: None,
                bot_id: None,
            },
        )
        .await?;
        queries::mark_applied(&mut tx, &target, sequence, id).await?;
        let voice = crate::storage::db::queries::conversations::calls::apply_steering(
            &mut tx, run, sequence, id,
        )
        .await?;
        messages.push(voice.unwrap_or(input));
    }
    tx.commit().await?;
    Ok(messages)
}

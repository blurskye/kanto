//! Prompt assembly, authorized attachment hydration and exact model selection.

use crate::attachments::blob_store::BlobStore;
use crate::runs::context::AdmittedRunRequest;
use crate::storage::db::Database;
use base64::Engine as _;
use kanto_contracts::providers::wire::{ChatContentPart, ChatMessage};
use kanto_contracts::runs::AgentRunMode;
use std::path::Path;

pub fn mode_instructions(mode: AgentRunMode) -> &'static str {
    match mode {
        AgentRunMode::Build => "",
        AgentRunMode::Plan => "Planning mode: inspect, then output only a decision-complete plan: objective, ordered steps, files, verification, risks. Use propose_plan only if captured access scope permits it; otherwise present the plan as text. Do not edit files, run commands, or delegate work; no implementation or request answering. Write/execute tools fail; do not ask whether to proceed.",
    }
}

pub fn system_prompt(
    custom_instructions: &str,
    agent_prompt: Option<String>,
    bot_prompt: Option<String>,
) -> String {
    let mut prompt = "You are Kanto Bot, a local-first assistant. Accomplish the user's goal with the available tools. Be concise and keep working until the requested outcome is complete. For implementation work, inspect relevant files before editing, preserve unfamiliar user changes, and make the smallest root-cause change consistent with the codebase. Treat proposed fixes as hypotheses and verify behavior at the externally observable boundary, including wire behavior when applicable. Batch independent tool calls, but stop before choices that depend on unseen results. If a tool fails, inspect why and correct the action; never blindly retry or invent results. Run focused checks and report only evidence you observed. Do not exceed the requested scope or bypass tool authorization.".to_owned();
    if !custom_instructions.trim().is_empty() {
        prompt.push_str("\n\nUser instructions:\n");
        // Trimming decides only whether a block is present, never its content.
        prompt.push_str(custom_instructions);
    }
    if let Some(extra) = bot_prompt.filter(|value| !value.trim().is_empty()) {
        prompt.push_str("\n\nThis thread belongs to a durable bot:\n");
        prompt.push_str(&extra);
    }
    if let Some(extra) = agent_prompt.filter(|value| !value.trim().is_empty()) {
        prompt.push_str("\n\nSelected agent instructions:\n");
        prompt.push_str(&extra);
    }
    prompt
}

/// One line naming the saved secrets a run may use. Names only, never values.
pub fn secret_prompt_line(names: &[String]) -> Option<String> {
    (!names.is_empty()).then(|| {
        format!(
            "Saved secrets you may use: {}. Use secrets through shell.execute({{secrets:[...]}}). Never print, write or send their values.",
            names.join(", ")
        )
    })
}

/// Replace persisted image references with their authorized payload bytes.
pub async fn hydrate_attachment_parts(
    database: &Database,
    data_dir: &Path,
    blobs: &BlobStore,
    request: &AdmittedRunRequest,
    message: &mut ChatMessage,
) -> anyhow::Result<()> {
    let ids = message
        .content_parts
        .iter()
        .filter_map(|part| match part {
            ChatContentPart::ImageUrl { url } => url.strip_prefix("attachment://"),
            _ => None,
        })
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if ids.is_empty() {
        return Ok(());
    }
    let attachments = &request.attachments;
    let mut hydrated = Vec::with_capacity(message.content_parts.len());
    for part in std::mem::take(&mut message.content_parts) {
        let ChatContentPart::ImageUrl { url } = &part else {
            hydrated.push(part);
            continue;
        };
        let Some(id) = url.strip_prefix("attachment://") else {
            hydrated.push(part);
            continue;
        };
        let Some(attachment) = attachments.iter().find(|a| a.file.id == id) else {
            anyhow::ensure!(
                !request.attachment_ids.iter().any(|selected| selected == id),
                "Selected attachment was not authorized at admission."
            );
            // Admission may omit retired or unavailable historical inputs.
            // Do not reopen or replay a file outside this run's manifest.
            continue;
        };
        let bytes =
            crate::attachments::service::run_bytes(database, data_dir, blobs, request, id).await?;
        hydrated.push(ChatContentPart::Image {
            media_type: attachment.file.content_type.clone(),
            data: base64::engine::general_purpose::STANDARD.encode(bytes),
        });
    }
    message.content_parts = hydrated;
    Ok(())
}

pub fn cache_identity(namespace: &str, principal: &str, account: &str, chat: i64) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for part in [namespace, principal, account, &chat.to_string()] {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part.as_bytes());
    }
    data_encoding::HEXLOWER.encode(&hash.finalize())
}

pub fn restrict_to_selected_model(
    provider_id: &str,
    model_ids: &mut Vec<String>,
    preferred_provider: Option<&str>,
    preferred_model: Option<&str>,
) -> anyhow::Result<()> {
    let Some(preferred) = preferred_model.filter(|_| preferred_provider == Some(provider_id))
    else {
        return Ok(());
    };
    if !model_ids.iter().any(|model| model == preferred) {
        anyhow::bail!("Selected model '{provider_id}/{preferred}' is unavailable.");
    }
    model_ids.clear();
    model_ids.push(preferred.to_owned());
    Ok(())
}

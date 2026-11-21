use crate::{
    identity::Principal,
    storage::db::{queries::conversations::transcript as transcript_queries, Database},
};
use kanto_contracts::conversations::{sessions::StoredMessage, transcript::*};
mod search_sources;
mod written_content;

pub async fn page(
    db: &Database,
    principal: &Principal,
    request: &TranscriptRequest,
    project: Option<kanto_contracts::projects::ProjectSelection>,
) -> anyhow::Result<TranscriptPage> {
    anyhow::ensure!(
        principal.is_admin() && request.valid(),
        "Transcript access denied"
    );
    let mut rows = transcript_queries::page_rows(
        db,
        request.chat_id,
        request.before.unwrap_or(i64::MAX),
        request.through,
        i64::from(request.limit) + 1,
    )
    .await?;
    let more = rows.len() > usize::from(request.limit);
    rows.truncate(usize::from(request.limit));
    let next_before = more.then(|| rows.last().expect("nonempty page").0);
    rows.reverse();
    let mut entries = rows
        .into_iter()
        .map(
            |(
                id,
                chat_id,
                role,
                content,
                total,
                tool_name,
                tool_title,
                tool_target,
                success,
                presentation,
                presentation_chars,
                tool_call_id,
                attachments_json,
                bot_id,
                steered,
            )|
             -> anyhow::Result<TranscriptEntry> {
                Ok(TranscriptEntry {
                    message: StoredMessage {
                        steered,
                        bot_id,
                        attachments: attachments_json
                            .as_deref()
                            .map(serde_json::from_str)
                            .transpose()?
                            .unwrap_or_default(),
                        id,
                        chat_id,
                        role,
                        content,
                        tool_name,
                        tool_title,
                        tool_target,
                        tool_success: success.map(|s| s != 0),
                        tool_presentation_json: presentation,
                        provider_payload_json: None,
                    },
                    content_chars: total.max(0) as u64,
                    tool_call_id,
                    presentation_deferred: presentation_chars > INLINE_PRESENTATION_CHARS as i64,
                    usage_limit: None,
                    failed_run: None,
                })
            },
        )
        .collect::<anyhow::Result<Vec<_>>>()?;
    for entry in &mut entries {
        if entry.message.role == "error" {
            entry.usage_limit = crate::storage::db::queries::runs::resume::transcript_notice(
                db,
                principal.user_id(),
                request.chat_id,
                entry.message.id,
            )
            .await?;
            if entry.usage_limit.is_none() {
                entry.failed_run = crate::storage::db::queries::runs::retry::transcript_notice(
                    db,
                    principal.user_id(),
                    request.chat_id,
                    entry.message.id,
                )
                .await?;
            }
        }
        if let Some(raw) = entry.message.tool_presentation_json.take() {
            let stored = raw.clone();
            let raw = search_sources::restore(db, request.chat_id, entry.message.id, raw).await?;
            let raw = if entry.message.tool_name.as_deref() == Some("write_file")
                && entry.message.tool_success == Some(true)
            {
                written_content::restore(db, request.chat_id, entry.message.id, raw).await?
            } else {
                raw
            };
            let raw = super::super::captured_syntax::annotate(
                &stored,
                raw,
                request.chat_id,
                entry.message.id,
            )?;
            if raw.chars().count() <= INLINE_PRESENTATION_CHARS {
                entry.message.tool_presentation_json = Some(raw);
            } else {
                entry.presentation_deferred = true;
            }
        }
    }
    Ok(TranscriptPage {
        project,
        entries,
        next_before,
    })
}

pub async fn content(
    db: &Database,
    principal: &Principal,
    request: &ContentRequest,
) -> anyhow::Result<Option<ContentPage>> {
    anyhow::ensure!(
        principal.is_admin() && request.valid(),
        "Transcript access denied"
    );
    let row = transcript_queries::content_slice(
        db,
        request.chat_id,
        request.message_id,
        request.offset as i32 + 1,
    )
    .await?;
    Ok(row.map(|(text, total)| ContentPage {
        text,
        total_chars: total.max(0) as u64,
    }))
}

pub async fn presentation(
    db: &Database,
    principal: &Principal,
    chat: i64,
    message: i64,
) -> anyhow::Result<Option<String>> {
    anyhow::ensure!(
        principal.is_admin() && chat > 0 && message > 0,
        "Transcript access denied"
    );
    let raw = transcript_queries::presentation_json(db, chat, message).await?;
    match raw {
        Some(raw) => {
            let stored = raw.clone();
            let raw = search_sources::restore(db, chat, message, raw).await?;
            let restored = written_content::restore(db, chat, message, raw).await?;
            let restored =
                super::super::captured_syntax::annotate(&stored, restored, chat, message)?;
            Ok((restored.chars().count() <= 524288).then_some(restored))
        }
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests;

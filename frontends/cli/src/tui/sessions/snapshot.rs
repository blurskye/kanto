//! Real read-only chat opening. No backend chat creation and no fake history.
use super::super::events::RequestOwner;
use crate::connection::Session;
use kanto_client::{connection::ClientError, conversations::ConversationConnection};
use kanto_contracts::{
    conversations::{
        sessions::ChatRuntimeSelection,
        transcript::{TranscriptPage, TranscriptRequest, PAGE_SIZE},
    },
    runs::ActiveAgentRun,
};

pub(crate) struct ChatSnapshot {
    pub owner: RequestOwner,
    pub runtime: Option<ChatRuntimeSelection>,
    pub active: Option<ActiveAgentRun>,
    pub todos: Vec<kanto_contracts::todos::Todo>,
    /// Includes the actual chat project. There is no chat_project client method
    /// in this source; do not substitute selected_project() or invocation cwd.
    pub history: TranscriptPage,
}
impl ChatSnapshot {
    pub(super) fn valid(&self) -> bool {
        let chat = self.owner.source_chat;
        chat > 0
            && self.runtime.as_ref().is_none_or(|row| row.chat_id == chat)
            && self.active.as_ref().is_none_or(|run| {
                run.chat_id == chat
                    && !run.run_id.is_empty()
                    && run.status.is_active()
                    && run.snapshot_sequence >= 0
                    && run.transcript_message_id >= 0
                    && run.replay_after >= 0
                    && run.replay_after <= run.snapshot_sequence
            })
            && valid_transcript_page(
                &TranscriptRequest {
                    chat_id: chat,
                    before: None,
                    through: self
                        .active
                        .as_ref()
                        .map_or(i64::MAX, |run| run.transcript_message_id),
                    limit: PAGE_SIZE,
                },
                &self.history,
            )
    }
}

/// Validate a page against its captured keyset request BEFORE changing any row.
/// Missing older pages/content remain explicit; never infer completion from text.
pub(crate) fn valid_transcript_page(request: &TranscriptRequest, page: &TranscriptPage) -> bool {
    request.valid()
        && page.entries.len() <= usize::from(request.limit)
        && page.entries.iter().all(|entry| {
            let message = &entry.message;
            let chars = message.content.chars().count() as u64;
            message.chat_id == request.chat_id
                && message.id > 0
                && message.id <= request.through
                && request.before.is_none_or(|before| message.id < before)
                && message.provider_payload_json.is_none()
                && message.role != "provider_context"
                && chars <= entry.content_chars
                && chars
                    == entry.content_chars.min(u64::from(
                        kanto_contracts::conversations::transcript::CONTENT_CHARS,
                    ))
        })
        && page
            .entries
            .windows(2)
            .all(|rows| rows[0].message.id < rows[1].message.id)
        && page.next_before.is_none_or(|cursor| {
            page.entries.len() == usize::from(request.limit)
                && page
                    .entries
                    .first()
                    .is_some_and(|entry| entry.message.id == cursor)
        })
        && page.project.as_ref().is_none_or(|project| {
            project.record.as_ref().is_none_or(|record| record.id > 0)
                && project.directory.as_ref().is_none_or(|directory| {
                    !directory.id.is_empty()
                        && directory.record_id == project.record.as_ref().map(|record| record.id)
                })
        })
}

/// Capture RequestOwner before spawn. install_snapshot must check this against
/// the retained owner's current actual epoch; comparing a capture with itself
/// here cannot establish that navigation/re-authentication has not occurred.
pub(crate) async fn load_chat_snapshot(owner: RequestOwner) -> Result<ChatSnapshot, ClientError> {
    if owner.source_chat <= 0 {
        return Err(ClientError::InvalidRequest);
    }
    let session: &Session = &owner.session;
    let runtime = session
        .connection()
        .load_chat_runtime(owner.source_chat)
        .await?;
    let active = session
        .active_run(owner.source_chat)
        .await
        .into_current(session)?;
    let through = active
        .as_ref()
        .map_or(i64::MAX, |run| run.transcript_message_id);
    let history = session
        .connection()
        .transcript_page(TranscriptRequest {
            chat_id: owner.source_chat,
            before: None,
            through,
            limit: PAGE_SIZE,
        })
        .await?;
    let todos = session.connection().load_todos(owner.source_chat).await?;
    let snapshot = ChatSnapshot {
        owner,
        runtime,
        active,
        todos,
        history,
    };
    if !snapshot.valid() {
        return Err(ClientError::InvalidResponse);
    }
    Ok(snapshot)
}

//! Canonical composer text over the captured authenticated application transport.
use crate::{
    connection::ClientError,
    service::{Body, FramedJson, ServiceConnection, Transport},
};
use kanto_contracts::conversations::drafts::{ComposerDraft, SaveComposerDraft};
use serde_json::json;
use std::future::Future;

/// UTF-8 bytes, not characters. No trimming, newline conversion or truncation.
pub use kanto_contracts::conversations::drafts::MAX_COMPOSER_DRAFT_BYTES;
// JSON can encode each input byte as a six-byte escape; leave space for IDs.
const MAX_DRAFT_FRAME_BYTES: usize = MAX_COMPOSER_DRAFT_BYTES * 6 + 128;

pub trait ComposerDrafts {
    /// Full snapshots, including empty tombstones. EOF requires reconnect, not a
    /// fabricated clear. Drop the reader to cancel this subscription only.
    fn next(&mut self) -> impl Future<Output = Result<Option<ComposerDraft>, ClientError>>;
}
pub trait ComposerDraftConnection {
    type Drafts: ComposerDrafts;
    fn load_composer_draft(
        &self,
        chat_id: i64,
    ) -> impl Future<Output = Result<ComposerDraft, ClientError>>;
    fn save_composer_draft(
        &self,
        request: SaveComposerDraft,
    ) -> impl Future<Output = Result<ComposerDraft, ClientError>>;
    fn subscribe_composer_draft(
        &self,
        chat_id: i64,
        after_revision: u64,
    ) -> impl Future<Output = Result<Self::Drafts, ClientError>>;
}

pub fn valid_snapshot(draft: &ComposerDraft, chat_id: i64) -> bool {
    chat_id >= 0
        && draft.chat_id == chat_id
        && draft.revision <= i64::MAX as u64
        && draft.text.len() <= MAX_COMPOSER_DRAFT_BYTES
        && (draft.revision != 0 || draft.text.is_empty())
}
impl<T: Transport> ComposerDraftConnection for ServiceConnection<T> {
    type Drafts = DraftSnapshots<T::Body>;
    async fn load_composer_draft(&self, chat_id: i64) -> Result<ComposerDraft, ClientError> {
        if chat_id < 0 {
            return Err(ClientError::InvalidRequest);
        }
        let draft = self
            .json("/api/conversations/draft/load", json!({"chat_id":chat_id}))
            .await?;
        if !valid_snapshot(&draft, chat_id) {
            return Err(ClientError::InvalidResponse);
        }
        Ok(draft)
    }
    async fn save_composer_draft(
        &self,
        request: SaveComposerDraft,
    ) -> Result<ComposerDraft, ClientError> {
        if request.chat_id < 0
            || request.expected_revision >= i64::MAX as u64
            || request.text.len() > MAX_COMPOSER_DRAFT_BYTES
        {
            return Err(ClientError::InvalidRequest);
        }
        let draft: ComposerDraft = self
            .json("/api/conversations/draft/save", json!({"request":request}))
            .await?;
        // Same text is idempotent even at a stale expected revision. It may
        // acknowledge a later revision, but never different or older bytes.
        if !valid_snapshot(&draft, request.chat_id)
            || draft.text != request.text
            || draft.revision < request.expected_revision
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(draft)
    }
    async fn subscribe_composer_draft(
        &self,
        chat_id: i64,
        after_revision: u64,
    ) -> Result<Self::Drafts, ClientError> {
        if chat_id < 0 || after_revision > i64::MAX as u64 {
            return Err(ClientError::InvalidRequest);
        }
        let body = self
            .0
            .post(
                "/api/conversations/draft/stream",
                json!({"chat_id":chat_id,"after_revision":after_revision}),
                crate::service::Deadline::Stream,
            )
            .await?;
        Ok(DraftSnapshots::new(body, chat_id, after_revision))
    }
}

pub struct DraftSnapshots<B> {
    frames: FramedJson<B, ComposerDraft>,
    chat_id: i64,
    after: u64,
    first: bool,
}
impl<B: Body> DraftSnapshots<B> {
    fn new(body: B, chat_id: i64, after: u64) -> Self {
        Self {
            frames: FramedJson::bounded(body, MAX_DRAFT_FRAME_BYTES),
            chat_id,
            after,
            first: true,
        }
    }
}
impl<B: Body> ComposerDrafts for DraftSnapshots<B> {
    async fn next(&mut self) -> Result<Option<ComposerDraft>, ClientError> {
        let Some(draft) = self.frames.next_item().await? else {
            return Ok(None);
        };
        if !valid_snapshot(&draft, self.chat_id)
            || draft.revision < self.after
            || (!self.first && draft.revision == self.after)
        {
            self.frames.close();
            return Err(ClientError::InvalidResponse);
        }
        self.first = false;
        self.after = draft.revision;
        Ok(Some(draft))
    }
}

#[cfg(test)]
mod tests;

//! Canonical private composer text. No settings, uploads, recovery copies or
//! editor/process effects. Closing a stream has no effect on accepted work.
use crate::{
    identity::Principal,
    storage::db::{queries::conversations::drafts as queries, Database},
};
use anyhow::Result;
use kanto_contracts::conversations::drafts::{
    ComposerDraft, SaveComposerDraft, MAX_COMPOSER_DRAFT_BYTES,
};
use std::{fmt, future::Future, time::Duration};
use tokio::time::Instant;

const MAX_DRAFT_SLOTS: i64 = 1024;
const MAX_DRAFT_BYTES: i64 = 8 * 1024 * 1024;
pub const STREAM_LIFETIME: Duration = Duration::from_secs(60);
const POLL_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftFailure {
    Invalid,
    Unauthorized,
    Unavailable,
    Conflict,
    Capacity,
}
impl fmt::Display for DraftFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Invalid => "Invalid composer scope, revision or text size.",
            Self::Unauthorized => "Composer session or paired device is no longer authorized.",
            Self::Unavailable => "This chat isn't available.",
            Self::Conflict => "Composer text changed; keep local text and reload before resolving.",
            Self::Capacity => {
                "Composer storage limit reached; keep local text. No save was acknowledged."
            }
        })
    }
}
impl std::error::Error for DraftFailure {}

fn validate(chat: i64, revision: u64, text: &str) -> Result<()> {
    if chat < 0 || revision > i64::MAX as u64 || text.len() > MAX_COMPOSER_DRAFT_BYTES {
        return Err(DraftFailure::Invalid.into());
    }
    Ok(())
}

// Ingress supplies a captured exact session/device revalidation operation,
// never a bool, principal label or permanent role check. The domain invokes it
// at every read/write/stream admission. Trusted backend callers use the same
// identity/device service; public DTOs cannot supply this authority.
async fn verify<G, F>(guard: &G) -> Result<()>
where
    G: Fn() -> F,
    F: Future<Output = Result<()>>,
{
    guard().await.map_err(|_| DraftFailure::Unauthorized.into())
}

pub async fn load<G, F>(
    db: &Database,
    principal: &Principal,
    chat: i64,
    guard: &G,
) -> Result<ComposerDraft>
where
    G: Fn() -> F,
    F: Future<Output = Result<()>>,
{
    validate(chat, 0, "")?;
    verify(guard).await?;
    let mut tx = db.transaction().await?;
    let snapshot = queries::authorized_snapshot(&mut tx, principal.user_id(), chat)
        .await?
        .ok_or(DraftFailure::Unavailable)?;
    tx.commit().await?;
    // Revoke during a read must not disclose another frame. No transaction or
    // resource lock is retained while waiting for the transport consumer.
    verify(guard).await?;
    Ok(snapshot)
}

pub async fn save<G, F>(
    db: &Database,
    principal: &Principal,
    request: SaveComposerDraft,
    guard: &G,
) -> Result<ComposerDraft>
where
    G: Fn() -> F,
    F: Future<Output = Result<()>>,
{
    validate(request.chat_id, request.expected_revision, &request.text)?;
    // Reserve SQLite's writer before authority/comparison reads. Revocation,
    // deletion and other writers that committed while waiting are seen here;
    // no deferred read-to-write upgrade or destructive blind overwrite.
    let mut tx = db.write_transaction().await?;
    verify(guard).await?;
    let current = queries::authorized_snapshot(&mut tx, principal.user_id(), request.chat_id)
        .await?
        .ok_or(DraftFailure::Unavailable)?;
    if current.text == request.text && request.expected_revision <= current.revision {
        tx.commit().await?;
        return Ok(current);
    }
    if request.expected_revision != current.revision {
        // The client retains its unsaved text and resolves against a fresh
        // snapshot. Do not archive losing copies with no recovery interface.
        tx.commit().await?;
        return Err(DraftFailure::Conflict.into());
    }
    if current.revision == i64::MAX as u64 {
        return Err(DraftFailure::Capacity.into());
    }
    let (slots, bytes) =
        queries::other_draft_usage(&mut tx, principal.user_id(), request.chat_id).await?;
    if (!request.text.is_empty() && slots >= MAX_DRAFT_SLOTS)
        || bytes + request.text.len() as i64 > MAX_DRAFT_BYTES
    {
        return Err(DraftFailure::Capacity.into());
    }
    queries::replace(&mut tx, principal.user_id(), &current, &request.text).await?;
    tx.commit().await?;
    // Commit is the only publication boundary. Empty text retains a revision
    // tombstone; a delayed pre-clear CAS cannot resurrect an accepted prompt.
    Ok(ComposerDraft {
        chat_id: current.chat_id,
        revision: current.revision + 1,
        text: request.text,
    })
}

#[cfg(test)]
fn auth_now() -> Result<i64> {
    Ok(std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs()
        .try_into()?)
}

/// Lazy latest-state subscription: no task, channel, unbounded queue or global
/// owner. A slow consumer may coalesce revisions, never splice/truncate bytes.
/// EOF requires reconnect; it is not an empty snapshot or a clear operation.
pub struct DraftSubscription<G> {
    db: Database,
    principal: Principal,
    chat: i64,
    guard: G,
    cursor: u64,
    initial: bool,
    ended: bool,
    deadline: Instant,
}
impl<G> DraftSubscription<G> {
    pub async fn open<F>(
        db: Database,
        principal: Principal,
        chat: i64,
        after_revision: u64,
        guard: G,
    ) -> Result<Self>
    where
        G: Fn() -> F,
        F: Future<Output = Result<()>>,
    {
        validate(chat, after_revision, "")?;
        // Fail as an HTTP error before a stream response is admitted. The first
        // actual frame is re-read/re-authorized, not stale prefetched text.
        load(&db, &principal, chat, &guard).await?;
        Ok(Self {
            db,
            principal,
            chat,
            guard,
            cursor: after_revision,
            initial: true,
            ended: false,
            deadline: Instant::now() + STREAM_LIFETIME,
        })
    }

    pub async fn next<F>(&mut self) -> Option<ComposerDraft>
    where
        G: Fn() -> F,
        F: Future<Output = Result<()>>,
    {
        // Bounds even a stalled DB read. Dropping/EOF never mutates storage.
        if self.ended || Instant::now() >= self.deadline {
            return None;
        }
        let snapshot = tokio::time::timeout_at(self.deadline, self.next_snapshot())
            .await
            .ok()
            .flatten();
        if snapshot.is_none() {
            self.ended = true;
        }
        snapshot
    }

    async fn next_snapshot<F>(&mut self) -> Option<ComposerDraft>
    where
        G: Fn() -> F,
        F: Future<Output = Result<()>>,
    {
        loop {
            if !self.initial {
                tokio::time::sleep(POLL_INTERVAL).await;
            }
            if verify(&self.guard).await.is_err() {
                return None;
            }
            let mut tx = self.db.transaction().await.ok()?;
            let revision =
                queries::authorized_revision(&mut tx, self.principal.user_id(), self.chat)
                    .await
                    .ok()??;
            let snapshot = if self.initial || revision > self.cursor {
                Some(
                    queries::authorized_snapshot(&mut tx, self.principal.user_id(), self.chat)
                        .await
                        .ok()??,
                )
            } else {
                None
            };
            tx.commit().await.ok()?;
            if verify(&self.guard).await.is_err() {
                return None;
            }
            if let Some(snapshot) = snapshot {
                self.initial = false;
                self.cursor = snapshot.revision;
                return Some(snapshot);
            }
            // Canonical revisions cannot regress without storage replacement.
            // Never reinterpret that as empty/clean; terminate and resnapshot.
            if revision < self.cursor {
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests;

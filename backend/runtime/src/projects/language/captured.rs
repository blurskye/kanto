//! Detached, digest-bound captured evidence cache sharing the runtime grammars.
//! Never touches Directory, editor documents, LSP or file effects.
use super::*;
use kanto_contracts::conversations::captured_syntax::*;
use std::collections::VecDeque;

const MAX_CAPTURED_DOCUMENTS: usize = 8;
pub(super) struct CapturedDocument {
    principal: String,
    evidence: CapturedEvidence,
    language: String,
    document: SyntaxDocument,
    used: Instant,
}
pub(super) type CapturedCache = VecDeque<CapturedDocument>;
impl LanguageService {
    pub async fn captured_syntax(
        &self,
        principal: &Principal,
        request: CapturedSyntaxRequest,
    ) -> Result<CapturedSyntaxView> {
        ensure!(
            request.valid() && request.runtime_id == self.runtime_id,
            "Invalid captured syntax runtime or range."
        );
        ensure!(
            !self.stopping.load(Ordering::Acquire) && !self.lifecycle.is_stopping(),
            "Language service is stopping."
        );
        // Existing canonical conversation authority is machine-admin read. Also
        // recheck current role, not an old Principal cached with the syntax tree.
        ensure!(
            principal.is_admin()
                && IdentityService::new(self.database.clone())
                    .user_role(principal.user_id())
                    .await?
                    .as_deref()
                    == Some("admin"),
            "Captured syntax access denied."
        );
        let captured =
            crate::conversations::captured_syntax::load(&self.database, principal, &request)
                .await?;
        ensure!(
            !self.stopping.load(Ordering::Acquire) && !self.lifecycle.is_stopping(),
            "Language service is stopping."
        );
        let grammar = self.grammar(&captured.language)?;
        let mut cache = self
            .captured
            .lock()
            .map_err(|_| anyhow::anyhow!("Captured syntax cache unavailable."))?;
        cache.retain(|d| d.used.elapsed() < IDLE);
        let found = cache.iter().position(|d| {
            d.principal == principal.user_id()
                && d.evidence == request.evidence
                && d.language == captured.language
        });
        let entry = match found {
            Some(index) => cache.remove(index).expect("located captured document"),
            None => CapturedDocument {
                principal: principal.user_id().into(),
                evidence: request.evidence.clone(),
                language: captured.language,
                document: SyntaxDocument::new(captured.text, 0, grammar)?,
                used: Instant::now(),
            },
        };
        // DocumentVersion is internal query vocabulary only; no editor handle
        // is created, returned or inserted in the active language document pool.
        let version = DocumentVersion {
            scope: LanguageScope {
                runtime_id: self.runtime_id.clone(),
                project_directory_id: String::new(),
                client_epoch: request.client_epoch.clone(),
                chat_id: Some(request.evidence.chat_id),
            },
            document_id: request.evidence.source_digest.clone(),
            revision: 0,
        };
        let result = entry.document.query(version, request.range)?;
        let queried_text = entry.document.text
            [request.range.start as usize..request.range.end as usize]
            .to_owned();
        let highlights = result
            .highlights
            .into_iter()
            .map(|mut s| {
                s.range.start = s.range.start.max(request.range.start);
                s.range.end = s.range.end.min(request.range.end);
                s
            })
            .collect();
        let view = CapturedSyntaxView {
            language: entry.language.clone(),
            request,
            support: result.support,
            queried_text,
            highlights,
        };
        ensure!(
            view.valid_for(&view.request),
            "Captured syntax response exceeded bounds."
        );
        cache.push_back(CapturedDocument {
            used: Instant::now(),
            ..entry
        });
        while cache.len() > MAX_CAPTURED_DOCUMENTS {
            cache.pop_front();
        }
        Ok(view)
    }
    pub(super) fn evict_captured(&self, all: bool) -> Result<()> {
        self.captured
            .lock()
            .map_err(|_| anyhow::anyhow!("Captured syntax cache unavailable."))?
            .retain(|d| !all && d.used.elapsed() < IDLE);
        Ok(())
    }
}

#[cfg(test)]
mod tests;

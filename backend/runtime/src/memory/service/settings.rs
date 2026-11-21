//! Verified Settings scope. A chat ID is a resource selection, never a grant.
use super::*;
use crate::{identity::Principal, storage::db::queries::settings_context_memory as queries};
use kanto_contracts::memory::{MemoryIndexState, MemoryPage, MemorySettingsSnapshot};

impl<'a> MemoryService<'a> {
    pub async fn for_principal(
        database: &'a Database,
        data_dir: &Path,
        credential_store: &'a CredentialStore,
        principal: &'a Principal,
        chat: Option<i64>,
    ) -> anyhow::Result<Self> {
        anyhow::ensure!(
            principal.is_admin(),
            "Memory Settings requires an enabled administrator."
        );
        let service = Self {
            database,
            data_dir: data_dir.into(),
            credential_store,
            principal,
            chat,
            captured_policy: None,
            accepted_run: None,
            model_turn: None,
            session_only: false,
            provider_credentials: None,
        };
        service.ensure_scope(chat).await?;
        Ok(service)
    }
    pub(super) async fn ensure_scope(&self, chat: Option<i64>) -> anyhow::Result<()> {
        anyhow::ensure!(
            chat.is_none() || chat == self.chat,
            "Captured memory scope changed."
        );
        let mut tx = self.database.transaction().await?;
        queries::authorize(&mut tx, self.principal.user_id(), chat.or(self.chat)).await?;
        if let Some(expected) = &self.captured_policy {
            queries::require_captured_settings(&mut tx, expected).await?;
        }
        tx.commit().await?;
        Ok(())
    }
    fn settings_principal(&self) -> anyhow::Result<&Principal> {
        Ok(self.principal)
    }
    pub async fn settings_snapshot(&self) -> anyhow::Result<MemorySettingsSnapshot> {
        queries::settings(self.database, self.settings_principal()?.user_id()).await
    }
    pub async fn save_settings_snapshot(
        &self,
        value: MemorySettingsSnapshot,
    ) -> anyhow::Result<MemorySettingsSnapshot> {
        let s = &value.settings;
        anyhow::ensure!(
            (256..=8192).contains(&s.context_budget_tokens),
            "Invalid memory Settings bounds."
        );
        anyhow::ensure!(
            s.embedding_descriptor
                .as_deref()
                .is_none_or(|v| embedding::dimensions(v).is_some()),
            "Embedding descriptor is not registered."
        );
        // Selection stores intent/queues only. It never downloads a model,
        // probes a provider or enables memory implicitly.
        queries::save_settings(self.database, self.settings_principal()?.user_id(), &value).await
    }
    pub async fn inspect(
        &self,
        query: &str,
        after: Option<&str>,
        limit: usize,
    ) -> anyhow::Result<MemoryPage> {
        self.ensure_records_mode().await?;
        queries::inspect(
            self.database,
            self.settings_principal()?.user_id(),
            self.chat
                .ok_or_else(|| anyhow::anyhow!("Choose a chat for scoped memory inspection."))?,
            query,
            after,
            limit,
        )
        .await
    }
    pub async fn index_state(&self) -> anyhow::Result<MemoryIndexState> {
        self.ensure_records_mode().await?;
        queries::index_state(
            self.database,
            self.settings_principal()?.user_id(),
            self.chat
                .ok_or_else(|| anyhow::anyhow!("Choose a chat for scoped index status."))?,
        )
        .await
    }
    /// Bounded exported page of EXACT authorized records; caller saves/copies it
    /// explicitly and continues with the last ID while `more` is true.
    pub async fn export_page(&self, after: Option<&str>) -> anyhow::Result<String> {
        Ok(serde_json::to_string_pretty(
            &self.inspect("", after, 100).await?,
        )?)
    }
}

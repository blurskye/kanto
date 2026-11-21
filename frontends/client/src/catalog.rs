//! Safe catalog views; discovery and extension installation remain daemon-owned.
use crate::connection::ClientError;
use crate::service::{ServiceConnection, Transport};
use serde_json::json;
impl<T: Transport> crate::providers::ProviderCatalogConnection for ServiceConnection<T> {
    async fn list_provider_models(
        &self,
        provider_id: String,
        account_id: String,
    ) -> Result<kanto_contracts::providers::catalog::AccountCatalog, ClientError> {
        let catalog: kanto_contracts::providers::catalog::AccountCatalog = self
            .json(
                "/api/provider/models",
                json!({"provider_id":provider_id,"account_id":account_id}),
            )
            .await?;
        let mut ids = std::collections::BTreeSet::new();
        if catalog.provider_id != provider_id
            || catalog.account_id != account_id
            || catalog.revision < 1
            || catalog
                .usage
                .as_ref()
                .is_some_and(|u| u.provider_id != provider_id || u.account_id != account_id)
            || catalog
                .models
                .iter()
                .any(|m| m.id.is_empty() || !ids.insert(&m.id))
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(catalog)
    }
}
impl<T: Transport> ServiceConnection<T> {
    pub async fn list_installed_extensions(
        &self,
    ) -> Result<Vec<kanto_contracts::extensions::InstalledExtensionSummary>, ClientError> {
        self.json("/api/extensions/list", json!({})).await
    }
}

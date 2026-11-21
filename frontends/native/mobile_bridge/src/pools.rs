//! The Pools & models page's calls: the pools a machine has, listed the way the
//! web's settings list them. The routing names come from the shared presentation.

use crate::api::PoolRow;
use crate::machines::{self, describe};
use kanto_client::providers::pools::PoolsConnection;
use kanto_contracts::providers::pools::ListPools;
use kanto_frontend_shared::presentation::pools::routing_strategy_label;

pub(crate) async fn form(machine_id: String) -> Result<String, String> {
    use kanto_client::providers::{ProviderAccountsConnection, ProviderCatalogConnection};
    let connection = machines::connection(&machine_id)?;
    let mut accounts = Vec::new();
    for provider in kanto_contracts::providers::inventory::all_providers() {
        for account in connection
            .list_provider_accounts(provider.id.into())
            .await
            .map_err(describe)?
        {
            let catalog = connection
                .list_provider_models(provider.id.into(), account.id.clone())
                .await
                .map_err(describe)?;
            accounts.push(serde_json::json!({"provider_id": provider.id, "id": account.id, "label": account.label, "models": catalog.models}));
        }
    }
    let pools = connection
        .list_pools(ListPools {
            after: None,
            limit: 100,
        })
        .await
        .map_err(describe)?;
    serde_json::to_string(&serde_json::json!({
        "draft": kanto_contracts::providers::pools::PoolDraft::default(), "accounts": accounts, "pools": pools.pools,
    })).map_err(|e| e.to_string())
}

pub(crate) async fn save(machine_id: String, request: String) -> Result<(), String> {
    let request = serde_json::from_str(&request).map_err(|e| e.to_string())?;
    machines::connection(&machine_id)?
        .save_pool(request)
        .await
        .map(|_| ())
        .map_err(describe)
}

pub(crate) async fn defaults(machine_id: String) -> Result<String, String> {
    use kanto_client::configuration::ConfigurationConnection;
    let configuration = machines::connection(&machine_id)?
        .load_configuration()
        .await
        .map_err(describe)?;
    serde_json::to_string(&serde_json::json!({"revision": configuration.revision, "selection": configuration.default_runtime})).map_err(|e| e.to_string())
}

pub(crate) async fn save_defaults(machine_id: String, request: String) -> Result<(), String> {
    use kanto_client::configuration::ConfigurationConnection;
    let value: serde_json::Value = serde_json::from_str(&request).map_err(|e| e.to_string())?;
    let revision = value["revision"]
        .as_i64()
        .ok_or("Missing configuration revision.")?;
    let selection =
        serde_json::from_value(value["selection"].clone()).map_err(|e| e.to_string())?;
    let connection = machines::connection(&machine_id)?;
    let mut configuration = connection.load_configuration().await.map_err(describe)?;
    if configuration.revision != revision {
        return Err("Defaults changed. Refresh before saving.".into());
    }
    configuration.default_runtime = Some(selection);
    connection
        .save_configuration(configuration)
        .await
        .map(|_| ())
        .map_err(describe)
}

/// Up to a hundred pools, in the order the machine lists them.
pub(crate) async fn list(machine_id: String) -> Result<Vec<PoolRow>, String> {
    let connection = machines::connection(&machine_id)?;
    let page = connection
        .list_pools(ListPools {
            after: None,
            limit: 100,
        })
        .await
        .map_err(describe)?;
    Ok(page
        .pools
        .iter()
        .map(|pool| PoolRow {
            id: pool.id.clone(),
            label: pool.configuration.label.clone(),
            routing: routing_strategy_label(pool.configuration.strategy).to_owned(),
            paused: pool.configuration.paused,
            retired: pool.retired,
            members: u32::try_from(pool.configuration.members.len()).unwrap_or(u32::MAX),
        })
        .collect())
}

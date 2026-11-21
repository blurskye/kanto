//! Principal-scoped provider account operations. Every function rechecks the
//! current role and row ownership; an account id in a request never grants
//! access by itself. `principal` is the verified principal's user id from the
//! ingress `Principal`, never model- or frontend-supplied scope.

use crate::providers::accounts::observation::Observation;
use crate::providers::accounts::{ProviderAccount, ProviderToolBinding};
use crate::storage::db::{queries, Database};
use std::collections::BTreeMap;

#[derive(Debug)]
pub struct ScopeDenied;
impl std::fmt::Display for ScopeDenied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Provider resource is not authorized.")
    }
}
impl std::error::Error for ScopeDenied {}

pub async fn provider_principal(
    database: &crate::storage::db::Database,
    principal: &str,
) -> anyhow::Result<()> {
    if !(crate::identity::IdentityService::new(database.clone())
        .user_role(principal)
        .await?
        .as_deref()
        == Some("admin"))
    {
        return Err(ScopeDenied.into());
    }
    Ok(())
}

pub async fn frozen_tool_accounts(
    database: &Database,
    principal: &str,
) -> anyhow::Result<BTreeMap<String, (String, String, i64)>> {
    provider_principal(database, principal).await?;
    queries::providers::frozen_tool_accounts(database, principal).await
}

pub async fn own_oauth(database: &Database, principal: &str, id: &str) -> anyhow::Result<()> {
    provider_principal(database, principal).await?;
    let owner = queries::providers::oauth_owner(database, id).await?;
    if owner.as_deref() != Some(principal) {
        return Err(ScopeDenied.into());
    }
    Ok(())
}

pub async fn own_account(
    database: &Database,
    principal: &str,
    provider: &str,
    id: &str,
) -> anyhow::Result<ProviderAccount> {
    provider_principal(database, principal).await?;
    let account = queries::providers::account(database, provider, id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Provider account was not found."))?;
    if queries::providers::account_owner(database, id)
        .await?
        .as_deref()
        != Some(principal)
    {
        return Err(ScopeDenied.into());
    }
    Ok(account)
}

pub async fn owned_accounts(
    database: &crate::storage::db::Database,
    principal: &str,
    provider: &str,
) -> anyhow::Result<Vec<crate::providers::accounts::ProviderAccount>> {
    provider_principal(database, principal).await?;
    let mut accounts = Vec::new();
    for account in crate::storage::db::queries::providers::list_accounts(database, provider).await?
    {
        if crate::storage::db::queries::providers::account_owner(database, &account.id)
            .await?
            .as_deref()
            == Some(principal)
        {
            accounts.push(account);
        }
    }
    Ok(accounts)
}

pub async fn account_observation(
    database: &Database,
    principal: &str,
    provider: &str,
    id: &str,
) -> anyhow::Result<(i64, Observation)> {
    let account = own_account(database, principal, provider, id).await?;
    anyhow::ensure!(account.enabled, "Selected account is disabled.");
    let row = queries::providers::account_observation_payload(database, principal, id).await?;
    let (revision, model_revision, payload) =
        row.ok_or_else(|| anyhow::anyhow!("Refresh this account after the credential change."))?;
    let payload = payload.ok_or_else(|| {
        anyhow::anyhow!("Refresh this account to discover its authorized models.")
    })?;
    anyhow::ensure!(
        payload.len() <= 4 * 1024 * 1024,
        "Account catalog exceeds 4 MiB."
    );
    let mut observation: Observation = serde_json::from_str(&payload)?;
    observation.model_revision = model_revision;
    Ok((revision, observation))
}

pub async fn publish_account_observation(
    database: &Database,
    principal: &str,
    provider: &str,
    id: &str,
    observation: &Observation,
) -> anyhow::Result<()> {
    own_account(database, principal, provider, id).await?;
    let mut tx = database.write_transaction().await?;
    publish_observation_in(&mut tx, principal, id, observation).await?;
    tx.commit().await
}

pub async fn advance_account_epoch(
    database: &Database,
    principal: &str,
    id: &str,
) -> anyhow::Result<()> {
    queries::providers::advance_account_epoch(database, principal, id).await
}

/// Read one exported-tool binding. Visibility only; callers that act on it must
/// still prove account ownership through [`own_account`].
pub async fn tool_binding(
    database: &Database,
    tool_name: &str,
) -> anyhow::Result<Option<ProviderToolBinding>> {
    queries::providers::tool_binding(database, tool_name).await
}

/// Publish an exported-tool binding without changing the account's model catalog.
/// Tool dispatch rechecks the captured binding before sending a request.
pub async fn set_tool_binding(
    database: &Database,
    principal: &str,
    binding: &ProviderToolBinding,
    now: i64,
) -> anyhow::Result<()> {
    own_account(
        database,
        principal,
        &binding.provider_id,
        &binding.account_id,
    )
    .await?;
    let mut tx = database.write_transaction().await?;
    queries::providers::upsert_tool_binding_in(&mut tx, binding, now).await?;
    tx.commit().await
}

pub(super) async fn publish_observation_in(
    tx: &mut crate::storage::db::Transaction<'_>,
    principal: &str,
    id: &str,
    observation: &Observation,
) -> anyhow::Result<()> {
    let payload = serde_json::to_string(observation)?;
    anyhow::ensure!(
        payload.len() <= 4 * 1024 * 1024,
        "Account catalog exceeds 4 MiB."
    );
    let (revision, _model_revision, previous) =
        queries::providers::publication_payload_in(tx, principal, id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Account changed before catalog publication."))?;
    let previous = previous
        .as_deref()
        .map(serde_json::from_str::<Observation>)
        .transpose()?;
    let changed_models = previous
        .as_ref()
        .is_none_or(|p| p.models != observation.models);
    queries::providers::publish_account_observation_in(
        tx,
        principal,
        id,
        &payload,
        revision,
        changed_models,
    )
    .await?;
    bind_unbound_tools_in(tx, id).await
}

/// Accounts signed in before their provider's tools were bound get them at startup.
pub async fn bind_signed_in_tools(database: &Database) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    for id in queries::providers::signed_in_accounts_in(&mut tx).await? {
        bind_unbound_tools_in(&mut tx, &id).await?;
    }
    tx.commit().await
}

/// A provider tool nobody has bound yet goes to this account, so signing in
/// brings the provider's web search along. A binding the person set stays.
async fn bind_unbound_tools_in(
    tx: &mut crate::storage::db::Transaction<'_>,
    id: &str,
) -> anyhow::Result<()> {
    let Some(provider) = queries::providers::account_provider_in(tx, id).await? else {
        return Ok(());
    };
    let method = queries::providers::account_method_in(tx, id)
        .await?
        .unwrap_or_default();
    if let Some(adapter) = crate::providers::adapters::find_adapter(&provider, &method) {
        let names: Vec<String> = adapter
            .exported_tools()
            .into_iter()
            .map(|tool| tool.definition.name)
            .collect();
        let now = crate::storage::unix_timestamp()? as i64;
        queries::providers::bind_unbound_tools_in(tx, &provider, id, &names, now).await?;
    }
    Ok(())
}

//! Provider account, credential-reference, catalog, usage and binding storage.
//! Honestly protected credentials are referenced, never returned. Account
//! authorization, credential protection and catalog typing stay with the
//! provider account domain owner; these functions perform explicit scoped
//! reads/writes and decode typed records.
pub(crate) mod account_effects;
pub(crate) mod inference;
pub(crate) mod pools;
pub(crate) mod reset_operations;
pub(crate) mod usage_reporting;

use crate::providers::accounts::{ConnectionAttempt, ProviderAccount, ProviderToolBinding};
use crate::storage::db::{Database, Transaction};
use anyhow::ensure;
use kanto_contracts::events::{AppEvent, ChangeDomain};
use std::collections::BTreeMap;

#[derive(sqlx::FromRow)]
struct ConnectionAttemptRow {
    method: String,
    id: String,
    provider_id: String,
    account_id: Option<String>,
    auth_kind: String,
    status: String,
    verification_uri: Option<String>,
    user_code: Option<String>,
    expires_at: Option<i64>,
    error: Option<String>,
}

impl From<ConnectionAttemptRow> for ConnectionAttempt {
    fn from(row: ConnectionAttemptRow) -> Self {
        Self {
            method: row.method,
            id: row.id,
            provider_id: row.provider_id,
            account_id: row.account_id,
            auth_kind: row.auth_kind,
            status: row.status,
            verification_uri: row.verification_uri,
            user_code: row.user_code,
            expires_at: row.expires_at,
            error: row.error,
        }
    }
}

#[derive(sqlx::FromRow)]
struct ProviderToolBindingRow {
    tool_name: String,
    provider_id: String,
    account_id: String,
    enabled: bool,
    authorization_policy: String,
}

impl From<ProviderToolBindingRow> for ProviderToolBinding {
    fn from(row: ProviderToolBindingRow) -> Self {
        Self {
            tool_name: row.tool_name,
            provider_id: row.provider_id,
            account_id: row.account_id,
            enabled: row.enabled,
            authorization_policy: row.authorization_policy,
        }
    }
}

#[derive(sqlx::FromRow)]
struct AccountRow {
    method: String,
    region: String,
    id: String,
    provider_id: String,
    label: String,
    enabled: bool,
    credential_present: bool,
}

/// Upsert account metadata and its backend-owned credential in one transaction.
/// The credential is already protected by the caller; this module never sees
/// plaintext.
pub async fn upsert_account(
    database: &Database,
    account: &ProviderAccount,
    protected_blob: Option<&str>,
    now: i64,
) -> anyhow::Result<()> {
    let mut tx = database.transaction().await?;
    upsert_account_in(&mut tx, account, protected_blob, now).await?;
    tx.commit().await
}

/// [`upsert_account`] inside the caller's transaction, for a domain that commits
/// the account with the other facts of one outcome.
pub async fn upsert_account_in(
    tx: &mut Transaction<'_>,
    account: &ProviderAccount,
    protected_blob: Option<&str>,
    now: i64,
) -> anyhow::Result<()> {
    let account_sql = "insert into provider_accounts (id,provider_id,label,enabled,created_at,updated_at,method,region) values ($1,$2,$3,$4,$5,$5,$6,$7) on conflict(id) do update set provider_id=excluded.provider_id,label=excluded.label,enabled=excluded.enabled,method=excluded.method,region=excluded.region,updated_at=excluded.updated_at";
    let credential_sql = "insert into provider_credentials (account_id,protected_blob,updated_at) values ($1,$2,$3) on conflict(account_id) do update set protected_blob=excluded.protected_blob,updated_at=excluded.updated_at";
    sqlx::query(account_sql)
        .bind(&account.id)
        .bind(&account.provider_id)
        .bind(&account.label)
        .bind(account.enabled)
        .bind(now)
        .bind(normalized_method(&account.provider_id, &account.method))
        .bind(&account.region)
        .execute(&mut **tx.transaction_mut())
        .await?;
    if let Some(blob) = protected_blob {
        sqlx::query(credential_sql)
            .bind(&account.id)
            .bind(blob)
            .bind(now)
            .execute(&mut **tx.transaction_mut())
            .await?;
    }
    Ok(())
}

/// The stored protected credential reference. Callers own unprotecting and the
/// legacy keyring migration.
pub async fn credential_blob(
    database: &Database,
    account_id: &str,
) -> anyhow::Result<Option<String>> {
    let sql = "select protected_blob from provider_credentials where account_id=$1";
    {
        let pool = database.pool();
        Ok(sqlx::query_scalar(sql)
            .bind(account_id)
            .fetch_optional(pool)
            .await?)
    }
}

/// Point an account's credential row at `new`, only while it still holds
/// `expected`. Returns whether it did: a row that changed meanwhile is left alone.
pub async fn replace_credential_blob(
    database: &Database,
    account_id: &str,
    expected: &str,
    new: &str,
) -> anyhow::Result<bool> {
    let sql = "update provider_credentials set protected_blob=$3 where account_id=$1 and protected_blob=$2";
    let changed = sqlx::query(sql)
        .bind(account_id)
        .bind(expected)
        .bind(new)
        .execute(database.pool())
        .await?
        .rows_affected();
    Ok(changed == 1)
}

/// Conditional legacy credential migration in the caller's proof-checked writer.
pub(crate) async fn replace_credential_blob_in(
    tx: &mut Transaction<'_>,
    account_id: &str,
    expected: &str,
    new: &str,
) -> anyhow::Result<bool> {
    Ok(sqlx::query("update provider_credentials set protected_blob=$3 where account_id=$1 and protected_blob=$2")
        .bind(account_id).bind(expected).bind(new).execute(&mut **tx.transaction_mut()).await?.rows_affected()==1)
}

/// Point an existing account's credential row at `reference` inside the caller's
/// transaction (adding the row when the account has none) and return the
/// reference it replaced. Nothing else about the account is written, and an
/// account that no longer exists is refused instead of being recreated, so a late
/// rotation can neither resurrect a deleted account nor overwrite its newer
/// metadata.
pub async fn set_credential_in(
    tx: &mut Transaction<'_>,
    account_id: &str,
    reference: &str,
    now: i64,
) -> anyhow::Result<Option<String>> {
    let previous: Option<String> =
        sqlx::query_scalar("select protected_blob from provider_credentials where account_id=$1")
            .bind(account_id)
            .fetch_optional(&mut **tx.transaction_mut())
            .await?;
    let stored = sqlx::query("insert into provider_credentials(account_id,protected_blob,updated_at) select $1,$2,$3 where exists(select 1 from provider_accounts where id=$1) on conflict(account_id) do update set protected_blob=excluded.protected_blob,updated_at=excluded.updated_at")
        .bind(account_id)
        .bind(reference)
        .bind(now)
        .execute(&mut **tx.transaction_mut())
        .await?
        .rows_affected();
    ensure!(stored == 1, "Provider account was not found.");
    Ok(previous)
}

/// Every credential value any account row stores, for the startup sweep to mark
/// the custody keys still in use.
pub async fn credential_references(database: &Database) -> anyhow::Result<Vec<String>> {
    let sql = "select protected_blob from provider_credentials";
    Ok(sqlx::query_scalar(sql).fetch_all(database.pool()).await?)
}

/// Whether some account's credential row stores `reference`. Installed databases
/// can hold two rows that name one custody key.
pub async fn credential_referenced(database: &Database, reference: &str) -> anyhow::Result<bool> {
    let sql = "select exists(select 1 from provider_credentials where protected_blob=$1)";
    Ok(sqlx::query_scalar(sql)
        .bind(reference)
        .fetch_one(database.pool())
        .await?)
}

/// Delete an account and its dependent rows in one transaction, so a failed
/// deletion leaves the account exactly as it was. The account's observation is
/// invalidated in that same transaction. Returns whether the account row was
/// removed; the caller owns removing the custody key its credential named.
pub async fn delete_account(
    database: &Database,
    provider_id: &str,
    account_id: &str,
) -> anyhow::Result<bool> {
    let mut tx = database.write_transaction().await?;
    let found: bool = sqlx::query_scalar(
        "select exists(select 1 from provider_accounts where provider_id=$1 and id=$2)",
    )
    .bind(provider_id)
    .bind(account_id)
    .fetch_one(&mut **tx.transaction_mut())
    .await?;
    if !found {
        return Ok(false);
    }
    // Capture ownership before the cascading delete removes it.
    let owner: Option<String> =
        sqlx::query_scalar("select principal_id from provider_account_scopes where account_id=$1")
            .bind(account_id)
            .fetch_optional(&mut **tx.transaction_mut())
            .await?;
    let statements = [
        "update provider_account_scopes set valid=false,revision=revision+1,model_revision=model_revision+1 where account_id=$2",
        "insert into provider_account_tombstones(id) select id from provider_accounts where provider_id=$1 and id=$2 on conflict(id) do nothing",
        "delete from provider_remote_usage where provider_id=$1 and account_id=$2",
        "delete from provider_connection_attempts where provider_id=$1 and account_id=$2",
        "delete from provider_credentials where account_id=$2",
        "delete from provider_quota_samples where account_id=$2",
        "delete from provider_reset_policies where account_id=$2",
        "delete from provider_accounts where provider_id=$1 and id=$2",
    ];
    for sql in statements {
        sqlx::query(sql)
            .bind(provider_id)
            .bind(account_id)
            .execute(&mut **tx.transaction_mut())
            .await?;
    }
    if let Some(owner) = owner {
        tx.publish(
            &owner,
            AppEvent::DataChanged {
                domain: ChangeDomain::Accounts,
            },
        );
        tx.publish(
            &owner,
            AppEvent::DataChanged {
                domain: ChangeDomain::Catalog,
            },
        );
    }
    tx.commit().await?;
    Ok(true)
}

/// Accounts this principal may use for exported tools, with their model
/// revision pin.
pub async fn frozen_tool_accounts(
    database: &Database,
    principal: &str,
) -> anyhow::Result<BTreeMap<String, (String, String, i64)>> {
    let sql = "select b.tool_name,b.provider_id,b.account_id,s.model_revision from provider_tool_bindings b join provider_account_scopes s on s.account_id=b.account_id join provider_accounts a on a.id=b.account_id where s.principal_id=$1 and s.valid=true and a.enabled=true and b.enabled=true and b.authorization_policy='account_enabled'";
    let rows: Vec<(String, String, String, i64)> = {
        let p = database.pool();
        sqlx::query_as(sql).bind(principal).fetch_all(p).await?
    };
    Ok(rows
        .into_iter()
        .map(|(name, provider, account, revision)| (name, (provider, account, revision)))
        .collect())
}

pub async fn oauth_owner(database: &Database, id: &str) -> anyhow::Result<Option<String>> {
    let sql = "select principal_id from provider_oauth_scopes where attempt_id=$1";
    {
        let p = database.pool();
        Ok(sqlx::query_scalar(sql).bind(id).fetch_optional(p).await?)
    }
}

pub async fn account_owner(database: &Database, account: &str) -> anyhow::Result<Option<String>> {
    let sql = "select principal_id from provider_account_scopes where account_id=$1";
    {
        let p = database.pool();
        Ok(sqlx::query_scalar(sql)
            .bind(account)
            .fetch_optional(p)
            .await?)
    }
}

/// Reserve account metadata and its owner in one transaction, before any
/// credential write. Callers own existence/retirement checks.
pub async fn reserve_account(
    database: &Database,
    principal: &str,
    account: &ProviderAccount,
    now: i64,
) -> anyhow::Result<()> {
    let mut tx = database.transaction().await?;
    reserve_account_in(&mut tx, principal, account, now).await?;
    tx.commit().await
}

/// [`reserve_account`] inside the caller's transaction, for a domain that commits
/// the new account with the other facts of one outcome. A retired identity is
/// refused here, in the same writer that would recreate it.
pub async fn reserve_account_in(
    tx: &mut Transaction<'_>,
    principal: &str,
    account: &ProviderAccount,
    now: i64,
) -> anyhow::Result<()> {
    let metadata = "insert into provider_accounts(id,provider_id,label,enabled,created_at,updated_at,method,region) select $1,$2,$3,$4,$5,$5,$6,$7 where not exists(select 1 from provider_account_tombstones where id=$1)";
    let owner = "insert into provider_account_scopes(account_id,principal_id) values($1,$2)";
    let reserved = sqlx::query(metadata)
        .bind(&account.id)
        .bind(&account.provider_id)
        .bind(&account.label)
        .bind(account.enabled)
        .bind(now)
        .bind(normalized_method(&account.provider_id, &account.method))
        .bind(&account.region)
        .execute(&mut **tx.transaction_mut())
        .await?
        .rows_affected();
    ensure!(
        reserved == 1,
        "Account identity was retired; create a new account ID."
    );
    sqlx::query(owner)
        .bind(&account.id)
        .bind(principal)
        .execute(&mut **tx.transaction_mut())
        .await?;
    Ok(())
}

/// One-winner ownership claim for an existing account. The caller verifies the
/// account exists and re-reads ownership afterwards. The insert itself requires
/// the principal to still be an enabled administrator, so a revoked principal
/// that waited for this write cannot take ownership.
pub async fn claim_account_scope(
    database: &Database,
    principal: &str,
    id: &str,
) -> anyhow::Result<()> {
    let sql = "insert into provider_account_scopes(account_id,principal_id,revision) select $1,$2,0 where exists(select 1 from users where id=$2 and enabled=true and role='admin') on conflict(account_id) do nothing";
    {
        let p = database.pool();
        sqlx::query(sql).bind(id).bind(principal).execute(p).await?;
    }
    Ok(())
}

/// Raw observation row: (revision, model_revision, payload). The payload is
/// opaque; the provider behaviour layer owns its type and validation.
pub async fn account_observation_payload(
    database: &Database,
    principal: &str,
    id: &str,
) -> anyhow::Result<Option<(i64, i64, Option<String>)>> {
    let sql = "select revision,model_revision,observation from provider_account_scopes where account_id=$1 and principal_id=$2 and valid=true";
    {
        let p = database.pool();
        Ok(sqlx::query_as(sql)
            .bind(id)
            .bind(principal)
            .fetch_optional(p)
            .await?)
    }
}

/// The scope payload for a publication: readable even while the scope is marked
/// invalid, because publication is what revalidates it. Execution paths use
/// `account_observation_payload`, which requires `valid=true`.
pub async fn publication_payload(
    database: &Database,
    principal: &str,
    id: &str,
) -> anyhow::Result<Option<(i64, i64, Option<String>)>> {
    let sql = "select revision,model_revision,observation from provider_account_scopes where account_id=$1 and principal_id=$2";
    {
        let p = database.pool();
        Ok(sqlx::query_as(sql)
            .bind(id)
            .bind(principal)
            .fetch_optional(p)
            .await?)
    }
}

/// [`publication_payload`] inside the writer that publishes against it.
pub async fn publication_payload_in(
    tx: &mut Transaction<'_>,
    principal: &str,
    id: &str,
) -> anyhow::Result<Option<(i64, i64, Option<String>)>> {
    let sql = "select revision,model_revision,observation from provider_account_scopes where account_id=$1 and principal_id=$2";
    Ok(sqlx::query_as(sql)
        .bind(id)
        .bind(principal)
        .fetch_optional(&mut **tx.transaction_mut())
        .await?)
}

/// Publish an observation payload with a revision CAS. `model_changed` advances
/// the model revision so execution intent is invalidated only on real changes.
pub async fn publish_account_observation(
    database: &Database,
    principal: &str,
    id: &str,
    payload: &str,
    expected_revision: i64,
    model_changed: bool,
) -> anyhow::Result<()> {
    let mut tx = database.transaction().await?;
    publish_account_observation_in(
        &mut tx,
        principal,
        id,
        payload,
        expected_revision,
        model_changed,
    )
    .await?;
    tx.commit().await
}

/// [`publish_account_observation`] inside the caller's transaction.
pub async fn publish_account_observation_in(
    tx: &mut Transaction<'_>,
    principal: &str,
    id: &str,
    payload: &str,
    expected_revision: i64,
    model_changed: bool,
) -> anyhow::Result<()> {
    let sql = "update provider_account_scopes set observation=$3,valid=true,revision=revision+1,model_revision=model_revision+$4 where account_id=$1 and principal_id=$2 and revision=$5 and revision<9223372036854775807 and model_revision<9223372036854775807 returning principal_id";
    let owner: Option<String> = sqlx::query_scalar(sql)
        .bind(id)
        .bind(principal)
        .bind(payload)
        .bind(i64::from(model_changed))
        .bind(expected_revision)
        .fetch_optional(&mut **tx.transaction_mut())
        .await?;
    ensure!(
        owner.is_some(),
        "Account changed before catalog publication."
    );
    if let Some(owner) = owner {
        tx.publish(
            &owner,
            AppEvent::DataChanged {
                domain: ChangeDomain::Accounts,
            },
        );
        if model_changed {
            tx.publish(
                &owner,
                AppEvent::DataChanged {
                    domain: ChangeDomain::Catalog,
                },
            );
        }
    }
    Ok(())
}

pub async fn advance_account_epoch(
    database: &Database,
    principal: &str,
    id: &str,
) -> anyhow::Result<()> {
    let mut tx = database.transaction().await?;
    advance_account_epoch_in(&mut tx, principal, id).await?;
    tx.commit().await
}

/// [`advance_account_epoch`] inside the caller's transaction.
pub async fn advance_account_epoch_in(
    tx: &mut Transaction<'_>,
    principal: &str,
    id: &str,
) -> anyhow::Result<()> {
    let sql = "update provider_account_scopes set revision=revision+1,model_revision=model_revision+1 where account_id=$1 and principal_id=$2 and revision<9223372036854775807 and model_revision<9223372036854775807 returning principal_id";
    let owner: Option<String> = sqlx::query_scalar(sql)
        .bind(id)
        .bind(principal)
        .fetch_optional(&mut **tx.transaction_mut())
        .await?;
    ensure!(owner.is_some(), "Account revision changed.");
    if let Some(owner) = owner {
        tx.publish(
            &owner,
            AppEvent::DataChanged {
                domain: ChangeDomain::Accounts,
            },
        );
        tx.publish(
            &owner,
            AppEvent::DataChanged {
                domain: ChangeDomain::Catalog,
            },
        );
    }
    Ok(())
}

pub async fn invalidate_account_observation(
    database: &Database,
    principal: &str,
    id: &str,
    identity_changed: bool,
) -> anyhow::Result<()> {
    let mut tx = database.transaction().await?;
    invalidate_account_observation_in(&mut tx, principal, id, identity_changed).await?;
    tx.commit().await
}

/// [`invalidate_account_observation`] inside the caller's transaction.
pub async fn invalidate_account_observation_in(
    tx: &mut Transaction<'_>,
    principal: &str,
    id: &str,
    identity_changed: bool,
) -> anyhow::Result<()> {
    let sql = "update provider_account_scopes set valid=false,revision=revision+1,model_revision=model_revision+$3 where account_id=$1 and principal_id=$2 returning principal_id";
    let owner: Option<String> = sqlx::query_scalar(sql)
        .bind(id)
        .bind(principal)
        .bind(i64::from(identity_changed))
        .fetch_optional(&mut **tx.transaction_mut())
        .await?;
    if let Some(owner) = owner {
        tx.publish(
            &owner,
            AppEvent::DataChanged {
                domain: ChangeDomain::Accounts,
            },
        );
        if identity_changed {
            tx.publish(
                &owner,
                AppEvent::DataChanged {
                    domain: ChangeDomain::Catalog,
                },
            );
        }
    }
    Ok(())
}

pub async fn ensure_account_id_available(database: &Database, id: &str) -> anyhow::Result<()> {
    let sql = "select exists(select 1 from provider_account_tombstones where id=$1)";
    let retired: bool = {
        let p = database.pool();
        sqlx::query_scalar(sql).bind(id).fetch_one(p).await?
    };
    anyhow::ensure!(
        !retired,
        "Account identity was retired; create a new account ID."
    );
    Ok(())
}

pub async fn connection_attempt(
    database: &Database,
    id: &str,
) -> anyhow::Result<Option<ConnectionAttempt>> {
    let sql = "select id,provider_id,account_id,auth_kind,status,verification_uri,user_code,expires_at,error,method from provider_connection_attempts where id=$1";
    let row: Option<ConnectionAttemptRow> = {
        let p = database.pool();
        sqlx::query_as(sql).bind(id).fetch_optional(p).await?
    };
    Ok(row.map(Into::into))
}

pub async fn owned_tool_bindings(
    database: &Database,
    principal: &str,
) -> anyhow::Result<Vec<ProviderToolBinding>> {
    let rows: Vec<ProviderToolBindingRow> = sqlx::query_as("select b.tool_name,b.provider_id,b.account_id,b.enabled,b.authorization_policy from provider_tool_bindings b join provider_account_scopes s on s.account_id=b.account_id where s.principal_id=$1 and s.valid=true")
        .bind(principal).fetch_all(database.pool()).await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

pub async fn tool_binding(
    database: &Database,
    tool_name: &str,
) -> anyhow::Result<Option<ProviderToolBinding>> {
    let sql = "select tool_name,provider_id,account_id,enabled,authorization_policy from provider_tool_bindings where tool_name=$1";
    let row: Option<ProviderToolBindingRow> = {
        let pool = database.pool();
        sqlx::query_as(sql)
            .bind(tool_name)
            .fetch_optional(pool)
            .await?
    };
    Ok(row.map(Into::into))
}

pub async fn upsert_tool_binding(
    database: &Database,
    binding: &ProviderToolBinding,
    now: i64,
) -> anyhow::Result<()> {
    let mut tx = database.transaction().await?;
    upsert_tool_binding_in(&mut tx, binding, now).await?;
    tx.commit().await
}

pub async fn account_provider_in(
    tx: &mut Transaction<'_>,
    account_id: &str,
) -> anyhow::Result<Option<String>> {
    Ok(
        sqlx::query_scalar("select provider_id from provider_accounts where id=$1")
            .bind(account_id)
            .fetch_optional(&mut **tx.transaction_mut())
            .await?,
    )
}

/// Enabled accounts with a published model catalog.
pub async fn signed_in_accounts_in(tx: &mut Transaction<'_>) -> anyhow::Result<Vec<String>> {
    let sql = "select distinct a.id from provider_accounts a join provider_account_scopes s on s.account_id=a.id where a.enabled=true and s.valid=true order by a.id";
    Ok(sqlx::query_scalar(sql)
        .fetch_all(&mut **tx.transaction_mut())
        .await?)
}

/// Binds each named tool that has no binding yet to this account, enabled.
pub async fn bind_unbound_tools_in(
    tx: &mut Transaction<'_>,
    provider_id: &str,
    account_id: &str,
    tool_names: &[String],
    now: i64,
) -> anyhow::Result<()> {
    let sql = "insert into provider_tool_bindings (tool_name,provider_id,account_id,enabled,authorization_policy,updated_at) values ($1,$2,$3,true,'account_enabled',$4) on conflict(tool_name) do nothing";
    for name in tool_names {
        sqlx::query(sql)
            .bind(name)
            .bind(provider_id)
            .bind(account_id)
            .bind(now)
            .execute(&mut **tx.transaction_mut())
            .await?;
    }
    Ok(())
}

/// [`upsert_tool_binding`] inside the caller's transaction.
pub async fn upsert_tool_binding_in(
    tx: &mut Transaction<'_>,
    binding: &ProviderToolBinding,
    now: i64,
) -> anyhow::Result<()> {
    let sql = "insert into provider_tool_bindings (tool_name,provider_id,account_id,enabled,authorization_policy,updated_at) values ($1,$2,$3,$4,$5,$6) on conflict(tool_name) do update set provider_id=excluded.provider_id,account_id=excluded.account_id,enabled=excluded.enabled,authorization_policy=excluded.authorization_policy,updated_at=excluded.updated_at";
    sqlx::query(sql)
        .bind(&binding.tool_name)
        .bind(&binding.provider_id)
        .bind(&binding.account_id)
        .bind(binding.enabled)
        .bind(&binding.authorization_policy)
        .bind(now)
        .execute(&mut **tx.transaction_mut())
        .await?;
    Ok(())
}

pub async fn account_by_id(
    database: &Database,
    account_id: &str,
) -> anyhow::Result<Option<ProviderAccount>> {
    let sql = "select a.id,a.provider_id,a.label,a.enabled,a.method,a.region, (c.account_id is not null and substr(c.protected_blob,1,12) != 'bootstrap://' and substr(c.protected_blob,1,10) != 'keyring://') as credential_present from provider_accounts a left join provider_credentials c on c.account_id=a.id where a.id=$1";
    let row: Option<AccountRow> = {
        let pool = database.pool();
        sqlx::query_as(sql)
            .bind(account_id)
            .fetch_optional(pool)
            .await?
    };
    Ok(row.map(|row| ProviderAccount {
        method: normalized_method(&row.provider_id, &row.method),
        region: row.region.clone(),
        id: row.id,
        provider_id: row.provider_id,
        label: row.label,
        enabled: row.enabled,
        credential_present: row.credential_present,
    }))
}

pub async fn account(
    database: &Database,
    provider_id: &str,
    account_id: &str,
) -> anyhow::Result<Option<ProviderAccount>> {
    let sql = "select a.id,a.provider_id,a.label,a.enabled,a.method,a.region, (c.account_id is not null and substr(c.protected_blob,1,12) != 'bootstrap://' and substr(c.protected_blob,1,10) != 'keyring://') as credential_present from provider_accounts a left join provider_credentials c on c.account_id=a.id where a.provider_id=$1 and a.id=$2";
    let row: Option<AccountRow> = {
        let pool = database.pool();
        sqlx::query_as(sql)
            .bind(provider_id)
            .bind(account_id)
            .fetch_optional(pool)
            .await?
    };
    Ok(row.map(|row| ProviderAccount {
        method: normalized_method(&row.provider_id, &row.method),
        region: row.region.clone(),
        id: row.id,
        provider_id: row.provider_id,
        label: row.label,
        enabled: row.enabled,
        credential_present: row.credential_present,
    }))
}

pub async fn list_accounts(
    database: &Database,
    provider_id: &str,
) -> anyhow::Result<Vec<ProviderAccount>> {
    let sql = "select a.id,a.provider_id,a.label,a.enabled,a.method,a.region, (c.account_id is not null and substr(c.protected_blob,1,12) != 'bootstrap://' and substr(c.protected_blob,1,10) != 'keyring://') as credential_present from provider_accounts a left join provider_credentials c on c.account_id=a.id where a.provider_id=$1 order by a.label";
    let rows: Vec<AccountRow> = {
        let p = database.pool();
        sqlx::query_as(sql).bind(provider_id).fetch_all(p).await?
    };
    Ok(rows
        .into_iter()
        .map(|r| ProviderAccount {
            method: normalized_method(&r.provider_id, &r.method),
            region: r.region.clone(),
            id: r.id,
            provider_id: r.provider_id,
            label: r.label,
            enabled: r.enabled,
            credential_present: r.credential_present,
        })
        .collect())
}

/// Adapter-scoped non-secret JSON. Keys are validated by the caller.
pub async fn migrate_adapter_data(database: &Database) -> anyhow::Result<()> {
    let sql = "create table if not exists provider_adapter_data (provider_id text not null, data_key text not null, payload_json text not null, revision bigint not null, primary key(provider_id,data_key))";
    {
        let pool = database.pool();
        sqlx::query(sql).execute(pool).await?;
    }
    Ok(())
}

pub async fn load_adapter_data(
    database: &Database,
    provider_id: &str,
    key: &str,
) -> anyhow::Result<Option<(i64, String)>> {
    let sql = "select revision,payload_json from provider_adapter_data where provider_id=$1 and data_key=$2";
    {
        let pool = database.pool();
        Ok(sqlx::query_as(sql)
            .bind(provider_id)
            .bind(key)
            .fetch_optional(pool)
            .await?)
    }
}

/// Publish only if the caller still owns the observed revision. `expected` of
/// None means create-if-absent.
pub async fn compare_exchange_adapter_data(
    database: &Database,
    provider_id: &str,
    key: &str,
    expected: Option<i64>,
    payload: &str,
) -> anyhow::Result<bool> {
    let sql = if expected.is_some() {
        "update provider_adapter_data set payload_json=$3,revision=revision+1 where provider_id=$1 and data_key=$2 and revision=$4"
    } else {
        "insert into provider_adapter_data(provider_id,data_key,payload_json,revision) select $1,$2,$3,1 where $4=0 on conflict(provider_id,data_key) do nothing"
    };
    let affected = {
        let pool = database.pool();
        sqlx::query(sql)
            .bind(provider_id)
            .bind(key)
            .bind(payload)
            .bind(expected.unwrap_or(0))
            .execute(pool)
            .await?
            .rows_affected()
    };
    Ok(affected == 1)
}

/// Provider account, credential-reference, catalog, usage and binding tables.
/// Created unconditionally at startup; the statements are dialect-neutral.
pub async fn create_provider_tables(database: &Database) -> anyhow::Result<()> {
    let statements = [
        "create table if not exists provider_accounts (id text primary key, provider_id text not null, label text not null, enabled boolean not null default true, created_at bigint not null, updated_at bigint not null)",
        "create table if not exists provider_credentials (account_id text primary key, protected_blob text not null, updated_at bigint not null)",
        "create table if not exists provider_account_scopes (account_id text primary key references provider_accounts(id) on delete cascade, principal_id text not null, revision bigint not null default 0, model_revision bigint not null default 0, observation text, valid boolean not null default false)",
        "create table if not exists provider_account_tombstones (id text primary key)",
        "create table if not exists provider_oauth_scopes (attempt_id text primary key, principal_id text not null)",
        "create table if not exists provider_model_catalog (provider_id text not null, model_id text not null, label text not null, payload_json text not null, cached_at bigint not null, primary key(provider_id, model_id))",
        "create table if not exists provider_catalog_order (provider_id text not null, model_id text not null, sort_order bigint not null, primary key(provider_id, model_id))",
        "create table if not exists provider_connection_attempts (id text primary key, provider_id text not null, account_id text, auth_kind text not null, status text not null, verification_uri text, user_code text, expires_at bigint, error text, updated_at bigint not null)",
        "create table if not exists provider_tool_bindings (tool_name text primary key, provider_id text not null, account_id text not null references provider_accounts(id) on delete cascade, enabled boolean not null default true, authorization_policy text not null default 'account_enabled', updated_at bigint not null)",
        "drop table if exists provider_native_tools",
        "create table if not exists provider_remote_usage (provider_id text not null, account_id text not null, usage_json text not null, cached_at bigint not null, primary key(provider_id, account_id))",
    ];
    for statement in statements {
        {
            let pool = database.pool();
            sqlx::query(statement).execute(pool).await?;
        }
    }
    let mut tx = database.write_transaction().await?;
    crate::storage::db::migrations::bookkeeping::add_column(
        &mut tx,
        "provider_accounts",
        "method",
        "alter table provider_accounts add column method text not null default ''",
    )
    .await?;
    crate::storage::db::migrations::bookkeeping::add_column(
        &mut tx,
        "provider_accounts",
        "region",
        "alter table provider_accounts add column region text not null default ''",
    )
    .await?;
    crate::storage::db::migrations::bookkeeping::add_column(
        &mut tx,
        "provider_connection_attempts",
        "method",
        "alter table provider_connection_attempts add column method text not null default ''",
    )
    .await?;
    crate::storage::db::migrations::bookkeeping::add_column(
        &mut tx,
        "provider_oauth_scopes",
        "expected_revision",
        "alter table provider_oauth_scopes add column expected_revision bigint",
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

fn normalized_method(provider: &str, method: &str) -> String {
    kanto_contracts::providers::inventory::find_provider(provider)
        .and_then(|spec| spec.method(method))
        .map_or_else(|| method.to_owned(), |method| method.id.to_owned())
}

pub(crate) async fn clear_method_credential_in(
    tx: &mut Transaction<'_>,
    account: &str,
) -> anyhow::Result<()> {
    sqlx::query("delete from provider_credentials where account_id=$1")
        .bind(account)
        .execute(&mut **tx.transaction_mut())
        .await?;
    Ok(())
}

pub(crate) async fn account_method_in(
    tx: &mut Transaction<'_>,
    id: &str,
) -> anyhow::Result<Option<String>> {
    Ok(
        sqlx::query_scalar("select method from provider_accounts where id=$1")
            .bind(id)
            .fetch_optional(&mut **tx.transaction_mut())
            .await?,
    )
}

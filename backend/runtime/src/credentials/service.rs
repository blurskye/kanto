//! Provider credentials are serialized plaintext stored in the account's SQLite row.
//! Rotations commit independently of observation publication: a failed follow-up
//! must never roll back a single-use refresh token the provider already replaced.
use crate::credentials::store::CredentialStore;
use crate::providers::accounts::ProviderAccount;
use crate::storage::db::{queries::providers as provider_queries, Database, Transaction};

fn now() -> i64 {
    crate::storage::unix_timestamp().unwrap_or_default() as i64
}

pub async fn credential(
    database: &Database,
    _store: &CredentialStore,
    account_id: &str,
) -> anyhow::Result<Option<String>> {
    Ok(provider_queries::credential_blob(database, account_id)
        .await?
        .filter(|value| !value.starts_with("bootstrap://") && !value.starts_with("keyring://")))
}
pub(crate) async fn credential_proven(
    database: &Database,
    store: &CredentialStore,
    account_id: &str,
    _proof: &dyn WriteProof,
) -> anyhow::Result<Option<String>> {
    credential(database, store, account_id).await
}

/// An unpublished credential, held only until the caller's SQLite transaction.
/// Same-account rotations must call `keep_saved` before further network I/O.
pub(crate) struct SavedSecret {
    plaintext: String,
}
impl SavedSecret {
    pub(crate) async fn swap_in(
        &self,
        tx: &mut Transaction<'_>,
        account_id: &str,
        now: i64,
    ) -> anyhow::Result<Option<String>> {
        provider_queries::set_credential_in(tx, account_id, &self.plaintext, now).await
    }
}
pub(crate) fn save_credential(
    _store: &CredentialStore,
    plaintext: &str,
) -> anyhow::Result<SavedSecret> {
    Ok(SavedSecret {
        plaintext: plaintext.to_owned(),
    })
}
pub(crate) async fn keep_saved(
    database: &Database,
    store: &CredentialStore,
    account_id: &str,
    saved: &SavedSecret,
) -> anyhow::Result<()> {
    swap_saved(database, store, account_id, saved, None).await
}

/// Original authority checked inside the write transaction, after acquiring the writer.
pub trait WriteProof: Send + Sync {
    fn verify_in_transaction<'a, 'd: 'a>(
        &'a self,
        tx: &'a mut Transaction<'d>,
    ) -> futures_util::future::BoxFuture<'a, anyhow::Result<()>>;
}
pub(crate) async fn keep_saved_proven(
    database: &Database,
    store: &CredentialStore,
    account_id: &str,
    saved: &SavedSecret,
    proof: &dyn WriteProof,
) -> anyhow::Result<()> {
    swap_saved(database, store, account_id, saved, Some(proof)).await
}
pub(crate) async fn rotate_credential_proven(
    database: &Database,
    store: &CredentialStore,
    account_id: &str,
    rotated: &str,
    proof: &dyn WriteProof,
) -> anyhow::Result<()> {
    // Receiving a single-use replacement is irreversible, even if the caller
    // lost permission while the provider was replying. Retain it before the
    // authority check; that check still refuses all subsequent work.
    rotate_credential(database, store, account_id, rotated).await?;
    let mut tx = database.write_transaction().await?;
    proof.verify_in_transaction(&mut tx).await?;
    tx.commit().await
}
async fn swap_saved(
    database: &Database,
    _store: &CredentialStore,
    account_id: &str,
    saved: &SavedSecret,
    proof: Option<&dyn WriteProof>,
) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    if let Some(proof) = proof {
        proof.verify_in_transaction(&mut tx).await?;
    }
    saved.swap_in(&mut tx, account_id, now()).await?;
    tx.commit().await?;
    Ok(())
}
pub(crate) async fn rotate_credential(
    database: &Database,
    store: &CredentialStore,
    account_id: &str,
    rotated: &str,
) -> anyhow::Result<()> {
    let saved = save_credential(store, rotated)?;
    keep_saved(database, store, account_id, &saved).await
}
pub(crate) fn rotation_callback(
    database: &Database,
    store: &CredentialStore,
    account_id: Option<&str>,
) -> impl Fn(String) -> futures_util::future::BoxFuture<'static, anyhow::Result<()>> + Send + Sync {
    let (database, store, account_id) = (
        database.clone(),
        store.clone(),
        account_id.map(str::to_owned),
    );
    move |credential| {
        let (database, store, account_id) = (database.clone(), store.clone(), account_id.clone());
        Box::pin(async move {
            let account_id =
                account_id.ok_or_else(|| anyhow::anyhow!("Sign in to this account again."))?;
            rotate_credential(&database, &store, &account_id, &credential).await
        })
    }
}
pub async fn upsert_account(
    database: &Database,
    _store: &CredentialStore,
    account: &ProviderAccount,
    plaintext: Option<&str>,
    now: i64,
) -> anyhow::Result<()> {
    if let Some(existing) = provider_queries::account_by_id(database, &account.id).await? {
        anyhow::ensure!(
            existing.provider_id == account.provider_id,
            "Account belongs to another provider."
        );
    } else {
        provider_queries::ensure_account_id_available(database, &account.id).await?;
    }
    provider_queries::upsert_account(database, account, plaintext, now).await
}
pub async fn delete_account(
    database: &Database,
    _store: &CredentialStore,
    provider_id: &str,
    account_id: &str,
) -> anyhow::Result<bool> {
    provider_queries::delete_account(database, provider_id, account_id).await
}

#[cfg(test)]
mod tests;

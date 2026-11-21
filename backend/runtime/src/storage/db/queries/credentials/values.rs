//! SQLite custody for named and connector secrets. Provider credentials live
//! directly in `provider_credentials` and use the same canonical database.
use rusqlite::OptionalExtension;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueSource {
    Environment,
    Sqlite,
    Default,
}

#[derive(Clone, PartialEq, Eq)]
pub struct EffectiveValue {
    pub value: String,
    pub source: ValueSource,
}
impl std::fmt::Debug for EffectiveValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EffectiveValue")
            .field("value", &"[REDACTED]")
            .field("source", &self.source)
            .finish()
    }
}

#[derive(Clone)]
pub struct CredentialStore {
    path: PathBuf,
    connection: Arc<Mutex<rusqlite::Connection>>,
    lease: Arc<OnceLock<Arc<crate::storage::db::StoreLease>>>,
}
impl std::fmt::Debug for CredentialStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CredentialStore")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}
impl CredentialStore {
    pub fn open(path: impl Into<PathBuf>) -> anyhow::Result<Self> {
        let path = path.into();
        let parent = path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("Database path has no parent."))?;
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)?;
        let connection = rusqlite::Connection::open(&path)?;
        restrict_file(&path)?;
        connection.busy_timeout(std::time::Duration::from_secs(10))?;
        // Disposable fixtures also use this entrypoint before canonical migration.
        connection.execute_batch("create table if not exists credential_values(key text primary key, value text not null)")?;
        Ok(Self {
            path,
            connection: Arc::new(Mutex::new(connection)),
            lease: Arc::new(OnceLock::new()),
        })
    }
    pub fn open_in(root: impl AsRef<Path>) -> anyhow::Result<Self> {
        Self::open(root.as_ref().join("kanto.sqlite3"))
    }
    pub(crate) fn attach_store_lease(&self, lease: Arc<crate::storage::db::StoreLease>) {
        let _ = self.lease.set(lease);
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub(crate) fn shares_lock_with(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.connection, &other.connection)
    }
    fn connection(&self) -> anyhow::Result<std::sync::MutexGuard<'_, rusqlite::Connection>> {
        self.connection
            .lock()
            .map_err(|_| anyhow::anyhow!("Credential store is unavailable."))
    }
    pub fn credential(&self, key: &str) -> anyhow::Result<Option<String>> {
        Ok(self
            .connection()?
            .query_row(
                "select value from credential_values where key=?1",
                [key],
                |row| row.get(0),
            )
            .optional()?)
    }
    pub(crate) fn credential_keys(&self, prefix: &str) -> anyhow::Result<Vec<String>> {
        let connection = self.connection()?;
        let mut statement = connection.prepare("select key from credential_values")?;
        let keys = statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(keys
            .into_iter()
            .filter(|key| key.starts_with(prefix))
            .collect())
    }
    pub fn set_credential(&self, key: &str, value: &str) -> anyhow::Result<()> {
        self.connection()?.execute("insert into credential_values(key,value) values(?1,?2) on conflict(key) do update set value=excluded.value", (key,value))?;
        Ok(())
    }
    pub fn delete_credential(&self, key: &str) -> anyhow::Result<()> {
        self.connection()?
            .execute("delete from credential_values where key=?1", [key])?;
        Ok(())
    }
    pub fn insert_credentials(&self, secrets: &[(String, String)]) -> anyhow::Result<Vec<String>> {
        let mut connection = self.connection()?;
        let tx = connection.transaction()?;
        let mut added = Vec::new();
        for (key, value) in secrets {
            let existing: Option<String> = tx
                .query_row(
                    "select value from credential_values where key=?1",
                    [key],
                    |row| row.get(0),
                )
                .optional()?;
            match existing {
                Some(existing) => anyhow::ensure!(
                    existing == *value,
                    "A different credential is already saved."
                ),
                None => {
                    tx.execute(
                        "insert into credential_values(key,value) values(?1,?2)",
                        (key, value),
                    )?;
                    added.push(key.clone());
                }
            }
        }
        tx.commit()?;
        Ok(added)
    }
    pub fn remove_credentials(&self, keys: &[String]) -> anyhow::Result<()> {
        let mut connection = self.connection()?;
        let tx = connection.transaction()?;
        for key in keys {
            tx.execute("delete from credential_values where key=?1", [key])?;
        }
        tx.commit()?;
        Ok(())
    }
    /// Installation-only options come from the environment, not a second settings map.
    pub fn effective_setting(
        &self,
        environment_key: &str,
        _database_key: &str,
        default: &str,
    ) -> anyhow::Result<EffectiveValue> {
        Ok(match environment_value(environment_key) {
            Some(value) => EffectiveValue {
                value,
                source: ValueSource::Environment,
            },
            None => EffectiveValue {
                value: default.into(),
                source: ValueSource::Default,
            },
        })
    }
}
fn environment_value(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}
pub fn restrict_file(path: &Path) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(())
}

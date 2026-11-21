//! Opens runtime resources over the single canonical SQLite database.
use super::*;

impl InstallationLease {
    pub fn try_lock(file: std::fs::File) -> anyhow::Result<Self> {
        match file.try_lock() {
            Ok(()) => Ok(Self { file }),
            Err(std::fs::TryLockError::WouldBlock) => {
                anyhow::bail!("Another runtime owns this installation.")
            }
            Err(std::fs::TryLockError::Error(error)) => Err(error.into()),
        }
    }
}
impl Drop for InstallationLease {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}
impl RuntimeHandles {
    pub fn new(blobs: BlobStore) -> Self {
        Self {
            mcp_stdio: Default::default(),
            #[cfg(target_os = "linux")]
            jobs: Default::default(),
            #[cfg(target_os = "linux")]
            browsers: Default::default(),
            #[cfg(target_os = "linux")]
            terminals: Default::default(),
            #[cfg(target_os = "linux")]
            engine_plugins: Default::default(),
            language: Default::default(),
            engine_endpoint: Default::default(),
            blobs,
            provider_sessions: Default::default(),
            provider_operations: Default::default(),
            running_runs: Default::default(),
            questions: Default::default(),
            lifecycle: RuntimeLifecycle::new_shared(),
            installation: None,
        }
    }
}
impl RuntimeResources {
    pub async fn open(data_dir: &Path) -> anyhow::Result<Self> {
        ensure_supported_installation_configuration(data_dir)?;
        let database_url = match environment_value("KANTO_DATABASE_URL") {
            Some(url) => url,
            None => crate::storage::installed::local_sqlite_url(data_dir)?,
        };
        crate::storage::installed::ensure_application_database_supported(&database_url)?;
        let store_lease = Arc::new(
            StoreLease::try_acquire(&database_url)
                .await
                .context("Another runtime owns the active database.")?,
        );
        let store =
            DurableStore::connect_at_with_store_lease(&database_url, data_dir, Some(&store_lease))
                .await?;
        if let Some(file) = store.sqlite_file() {
            anyhow::ensure!(
                store_lease.covers_sqlite_file(file),
                "The connected database is not the leased file."
            );
        }
        store.migrate().await?;
        #[cfg(target_os = "linux")]
        {
            crate::browser::downloads::interrupt(&store.database).await?;
            crate::browser::service::recover_profile_deletions(&store.database, data_dir).await?;
        }
        let credential_store = CredentialStore::open(
            store
                .sqlite_file()
                .ok_or_else(|| anyhow::anyhow!("Database file is unavailable."))?,
        )?;
        // A clone used by named/connector work must retain the canonical lease too.
        credential_store.attach_store_lease(Arc::clone(&store_lease));
        Self::compose(
            store,
            credential_store,
            data_dir,
            PhysicalResourceLeases {
                store: Some(store_lease),
                custody: Vec::new(),
            },
        )
    }
    pub async fn open_exclusive(
        data_dir: &Path,
        lease: Arc<InstallationLease>,
    ) -> anyhow::Result<Self> {
        let mut resources = Self::open(data_dir).await?;
        if let Err(error) = resources
            .credentials
            .sweep_unreferenced(&resources.store.database)
            .await
        {
            tracing::warn!(%error, "Unused connector credentials could not be removed.");
        }
        if let Err(error) = crate::credentials::named::NamedSecrets::new(
            resources.store.database.clone(),
            resources.credentials.clone(),
        )
        .reconcile()
        .await
        {
            tracing::warn!(%error, "Unused named secrets could not be removed.");
        }
        if let Err(error) =
            crate::providers::accounts::service::end_unfinished_oauth(&resources.store.database)
                .await
        {
            tracing::warn!(%error, "Sign-ins left open by the last run could not be ended.");
        }
        if let Err(error) =
            crate::providers::pools::end_abandoned_operations(&resources.store.database).await
        {
            tracing::warn!(%error, "Provider operations left open by the last run could not be closed.");
        }
        resources
            .handles
            .lifecycle
            .bind_installation(Arc::clone(&lease));
        resources.handles.installation = Some(lease);
        Ok(resources)
    }
    pub fn from_store(store: DurableStore, data_dir: &Path) -> anyhow::Result<Self> {
        ensure_supported_installation_configuration(data_dir)?;
        let credential_store = match store.sqlite_file() {
            Some(file) => CredentialStore::open(file)?,
            None => CredentialStore::open_in(data_dir)?,
        };
        Self::from_store_and_credential_store(store, credential_store, data_dir)
    }
    pub fn from_store_and_credential_store(
        store: DurableStore,
        credential_store: CredentialStore,
        data_dir: &Path,
    ) -> anyhow::Result<Self> {
        Self::compose(
            store,
            credential_store,
            data_dir,
            PhysicalResourceLeases::default(),
        )
    }
    fn compose(
        store: DurableStore,
        credential_store: CredentialStore,
        data_dir: &Path,
        leases: PhysicalResourceLeases,
    ) -> anyhow::Result<Self> {
        let workspace_root = environment_value("KANTO_WORKSPACE_ROOT").map(PathBuf::from);
        let blobs = BlobStore::from_effective_config(data_dir, &credential_store)?;
        let credentials =
            CredentialCustody::new(credential_store.clone(), store.provider_operations.clone());
        if let Some(lease) = &leases.store {
            store.attach_store_lease(Arc::clone(lease));
        }
        let handles = RuntimeHandles {
            mcp_stdio: Default::default(),
            #[cfg(target_os = "linux")]
            jobs: Arc::new(crate::execution::command::jobs::Jobs::new(data_dir)),
            #[cfg(target_os = "linux")]
            browsers: Arc::new(crate::browser::sessions::Sessions::new(
                crate::execution::browser::BrowserRuntime::from_installation(),
            )),
            #[cfg(target_os = "linux")]
            terminals: Default::default(),
            #[cfg(target_os = "linux")]
            engine_plugins: Default::default(),
            language: Default::default(),
            engine_endpoint: Default::default(),
            blobs,
            provider_sessions: store.provider_sessions.clone(),
            provider_operations: store.provider_operations.clone(),
            running_runs: Default::default(),
            questions: Default::default(),
            lifecycle: RuntimeLifecycle::new_shared(),
            installation: None,
        };
        handles.lifecycle.bind_physical(Arc::new(leases));
        Ok(Self {
            store,
            credential_store,
            credentials,
            data_dir: data_dir.to_owned(),
            workspace_root,
            handles,
            hook_installation: None,
        })
    }
}

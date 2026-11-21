//! Exposes protected infrastructure settings, including storage status and
//! vector-search configuration.
//! `load_infrastructure_settings` reports effective values, and
//! `save_infrastructure_settings` checks revisions and environment overrides before saving.
//! A save does not test connectivity, enable memory, migrate the database or move blobs;
//! runtime storage and memory owners apply their own lifecycle rules.
use dioxus::prelude::*;
pub use kanto_contracts::infrastructure::{InfrastructureSettings, SaveInfrastructureRequest};

#[post("/api/infrastructure/settings", principal:dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn load_infrastructure_settings() -> Result<InfrastructureSettings, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let owner = maintenance(&principal).await?;
        return load_inner(false, &owner, &principal).await;
    }
    #[cfg(not(feature = "server"))]
    unreachable!("generated authenticated transport")
}
#[post("/api/infrastructure/settings/save", principal:dioxus::server::axum::Extension<kanto_runtime::identity::Principal>, headers:dioxus::fullstack::HeaderMap, state:dioxus::server::axum::Extension<crate::auth::http::HttpState>, device:Option<dioxus::server::axum::Extension<crate::auth::http::VerifiedDevice>>)]
pub async fn save_infrastructure_settings(
    request: SaveInfrastructureRequest,
) -> Result<InfrastructureSettings, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let owner = maintenance(&principal).await?;
        let authority = crate::auth::http::ContinuationAuthority::capture(
            state.0,
            headers,
            principal.0.clone(),
            device.map(|d| d.0),
        );
        authority.revalidate().await.map_err(safe_error)?;
        let credential_store = crate::resources::credential_store().map_err(safe_error)?;
        validate(&request).map_err(safe_error)?;
        // Resolve every env override separately. All validation occurs before
        // accepted intent or ANY setting/credential write.
        changes(&request, &credential_store).map_err(safe_error)?;
        load_inner(false, &owner, &principal).await
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = request;
        unreachable!("generated authenticated transport")
    }
}
#[cfg(feature = "server")]
async fn maintenance(
    principal: &kanto_runtime::identity::Principal,
) -> Result<kanto_runtime::storage::maintenance::Maintenance, ServerFnError> {
    let resources = crate::resources::current().map_err(safe_error)?;
    crate::configuration::authorized(principal.user_id()).await?;
    Ok(kanto_runtime::storage::maintenance::Maintenance::new(
        resources.store.database,
        kanto_runtime::storage::maintenance::MaintenanceRoots {
            local_files: resources.data_dir.join("blobs"),
            data_dir: resources.data_dir,
        },
    ))
}
#[cfg(feature = "server")]
fn changes(
    request: &SaveInfrastructureRequest,
    credential_store: &kanto_runtime::credentials::store::CredentialStore,
) -> anyhow::Result<()> {
    use kanto_runtime::credentials::store::ValueSource;
    let default = crate::resources::data_dir()?
        .join("blobs")
        .display()
        .to_string();
    let storage =
        credential_store.effective_setting("KANTO_STORAGE_KIND", "storage.kind", "embedded")?;
    anyhow::ensure!(
        storage.value == "embedded",
        "Recorded external object storage is preserved and cannot be replaced by Settings."
    );
    let path =
        credential_store.effective_setting("KANTO_STORAGE_PATH", "storage.path", &default)?;
    anyhow::ensure!(
        request.storage_path.is_empty() || request.storage_path == path.value,
        "The storage folder can't be moved here."
    );
    let vector = credential_store.effective_setting("KANTO_VECTOR_KIND", "vector.kind", "edge")?;
    if request.vector_kind.is_empty() || vector.value == request.vector_kind {
        return Ok(());
    }
    anyhow::ensure!(
        vector.source != ValueSource::Environment,
        "The vector backend is managed by the environment and cannot be replaced."
    );
    anyhow::ensure!(
        vector.value == request.vector_kind,
        "The vector backend can't be changed here."
    );
    Ok(())
}
#[cfg(feature = "server")]
async fn load_inner(
    restart_required: bool,
    owner: &kanto_runtime::storage::maintenance::Maintenance,
    principal: &kanto_runtime::identity::Principal,
) -> Result<InfrastructureSettings, ServerFnError> {
    let credential_store = crate::resources::credential_store().map_err(safe_error)?;
    let data_dir = crate::resources::data_dir().map_err(safe_error)?;
    let default = data_dir.join("blobs").display().to_string();
    let (database_url, database_source) =
        kanto_runtime::storage::installed::database_url_and_source(&data_dir, &credential_store)
            .map_err(safe_error)?;
    let storage = credential_store
        .effective_setting("KANTO_STORAGE_KIND", "storage.kind", "embedded")
        .map_err(safe_error)?;
    let path = credential_store
        .effective_setting("KANTO_STORAGE_PATH", "storage.path", &default)
        .map_err(safe_error)?;
    let vector = credential_store
        .effective_setting("KANTO_VECTOR_KIND", "vector.kind", "edge")
        .map_err(safe_error)?;
    let (revision, write_state) = owner
        .infrastructure_revision(principal)
        .await
        .map_err(safe_error)?;
    Ok(InfrastructureSettings {
        database_kind: if kanto_runtime::storage::installed::is_postgres_url(&database_url) {
            "unsupported"
        } else {
            "sqlite"
        }
        .into(),
        database_source: source_label(database_source).into(),
        storage_kind: if storage.value == "embedded" {
            "embedded"
        } else {
            "unsupported"
        }
        .into(),
        storage_source: source_label(storage.source).into(),
        storage_path: path.value,
        vector_kind: if vector.value == "edge" {
            vector.value
        } else {
            "unsupported".into()
        },
        vector_source: source_label(vector.source).into(),
        storage_path_source: source_label(path.source).into(),
        restart_required,
        revision,
        write_state,
    })
}
#[cfg(feature = "server")]
fn validate(request: &SaveInfrastructureRequest) -> anyhow::Result<()> {
    anyhow::ensure!(
        request.storage_kind == "embedded",
        "Only SQLite and machine-owned local files are supported."
    );
    anyhow::ensure!(
        request.expected_revision > 0,
        "A current infrastructure revision is required."
    );
    anyhow::ensure!(
        request.vector_kind.is_empty() || request.vector_kind == "edge",
        "Only local vector storage is supported."
    );
    anyhow::ensure!(request.storage_path.len() <= 8192, "Input exceeds bounds.");
    Ok(())
}
#[cfg(feature = "server")]
fn source_label(source: kanto_runtime::credentials::store::ValueSource) -> &'static str {
    use kanto_runtime::credentials::store::ValueSource;
    match source {
        ValueSource::Environment => "environment",
        ValueSource::Sqlite => "sqlite",
        ValueSource::Default => "default",
    }
}
#[cfg(feature = "server")]
fn safe_error(error: impl std::fmt::Display) -> ServerFnError {
    // Never stringify a credential store, driver, protected URL or upstream error.
    let _ = error;
    ServerFnError::ServerError {code:409,message:"Couldn't confirm the change. Your edits were kept; reload before saving again. Fields set by the environment and the storage folder can't be changed here.".into(),details:None}
}

#[cfg(all(test, feature = "server"))]
mod preservation_tests;

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;
    #[test]
    fn errors_do_not_return_credentials() {
        let error = safe_error("https://u:secret@host.test raw-protected-body").to_string();
        assert!(!error.contains("secret"));
        assert!(!error.contains("host.test"));
        assert!(!error.contains("raw-protected-body"));
    }
}

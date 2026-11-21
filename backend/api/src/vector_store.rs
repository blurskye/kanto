//! Exposes vector-search backend status and an explicit backend health check.
//! `vector_backend_status` and `test_vector_backend` use the current runtime's
//! credential store settings and data directory.
//! It does not implement vector storage, indexing or search;
//! `kanto_runtime::memory::vector_store` owns those behaviors.
#[cfg(feature = "server")]
use dioxus::prelude::dioxus_server;
use dioxus::prelude::{dioxus_fullstack, post, ServerFnError};
pub use kanto_contracts::memory::VectorBackendStatus;
#[cfg(feature = "server")]
pub(crate) use kanto_runtime::memory::vector_store::VectorHit;

#[post("/api/vectors/status")]
pub async fn vector_backend_status() -> Result<VectorBackendStatus, ServerFnError> {
    let credential_store = current_credential_store()?;
    kanto_runtime::memory::vector_store::backend_status(&credential_store).map_err(server_error)
}

#[post("/api/vectors/health")]
pub async fn test_vector_backend() -> Result<VectorBackendStatus, ServerFnError> {
    let credential_store = current_credential_store()?;
    let resources = crate::resources::current().map_err(server_error)?;
    kanto_runtime::memory::vector_store::test_backend(
        &credential_store,
        &data_dir()?,
        &resources.handles.lifecycle,
    )
    .await
    .map_err(server_error)
}

#[cfg(feature = "server")]
fn current_credential_store(
) -> Result<kanto_runtime::credentials::store::CredentialStore, ServerFnError> {
    crate::resources::credential_store().map_err(server_error)
}

#[cfg(feature = "server")]
fn data_dir() -> Result<std::path::PathBuf, ServerFnError> {
    crate::resources::data_dir().map_err(server_error)
}

#[cfg(feature = "server")]
fn server_error(error: impl std::fmt::Display) -> ServerFnError {
    ServerFnError::new(error.to_string())
}

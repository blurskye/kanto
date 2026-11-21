//! Lists registered embedding-model descriptors and their readiness.
//! It does not download or run embedding models; `context_memory` exposes setup
//! and `kanto_runtime::memory::embedding` implements it.
#[cfg(feature = "server")]
use dioxus::prelude::dioxus_server;
use dioxus::prelude::{dioxus_fullstack, post, ServerFnError};
pub use kanto_contracts::memory::{EmbeddingDescriptor, LOCAL_MINILM_DIMENSIONS, LOCAL_MINILM_ID};

#[post("/api/embeddings/descriptors", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn list_embedding_descriptors() -> Result<Vec<EmbeddingDescriptor>, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let resources = crate::resources::current()
            .map_err(|_| ServerFnError::new("Memory runtime is unavailable."))?;
        kanto_runtime::memory::embedding::provider::descriptors(
            &resources.store.database,
            &data_dir()?,
            &principal,
        )
        .await
        .map_err(|_| ServerFnError::new("Owned embedding models could not be listed."))
    }
    #[cfg(not(feature = "server"))]
    unreachable!("generated authenticated transport")
}

#[cfg(feature = "server")]
fn data_dir() -> Result<std::path::PathBuf, ServerFnError> {
    crate::resources::data_dir().map_err(|error| ServerFnError::new(error.to_string()))
}

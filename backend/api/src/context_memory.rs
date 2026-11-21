//! Exposes scoped memory inspection, file editing and embedding setup.
//! Typed settings and record mutations are in `original`.
//! It does not implement memory storage, search or embedding jobs;
//! `kanto_runtime::memory` owns those operations and their access checks.
use dioxus::prelude::*;
pub mod original;
#[cfg(feature = "server")]
use dioxus::server::axum::Extension;
use kanto_contracts::memory::{MemoryIndexState, MemoryPage, MemorySettingsSnapshot};
#[cfg(feature = "server")]
use kanto_runtime::identity::caller::AuthenticatedCaller;
#[cfg(feature = "server")]
use kanto_runtime::identity::Principal;

#[post("/api/settings/context/memory/load", principal: Extension<Principal>)]
pub async fn context_memory_settings() -> Result<MemorySettingsSnapshot, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let r = crate::resources::current().map_err(|_| unavailable())?;
        let s = kanto_runtime::memory::service::MemoryService::for_principal(
            &r.store.database,
            &r.data_dir,
            &r.credential_store,
            &principal,
            None,
        )
        .await
        .map_err(|_| denied())?;
        s.settings_snapshot().await.map_err(|_| unavailable())
    }
    #[cfg(not(feature = "server"))]
    unreachable!("generated authenticated transport")
}
/// The user's memory file for the File-mode editor. Only File mode reads it.
#[post("/api/settings/context/memory/file/load", principal: Extension<Principal>)]
pub async fn load_memory_file() -> Result<String, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let r = crate::resources::current().map_err(|_| unavailable())?;
        let s = kanto_runtime::memory::service::MemoryService::for_principal(
            &r.store.database,
            &r.data_dir,
            &r.credential_store,
            &principal,
            None,
        )
        .await
        .map_err(|_| denied())?;
        s.memory_file_text().await.map_err(|_| unavailable())
    }
    #[cfg(not(feature = "server"))]
    unreachable!("generated authenticated transport")
}

/// Replaces the memory file with the editor's text, only while it still holds the
/// text the editor loaded; a stale buffer is refused, never written over.
#[post("/api/settings/context/memory/file/save", principal: Extension<Principal>, live: Extension<AuthenticatedCaller>)]
pub async fn save_memory_file(expected: String, text: String) -> Result<(), ServerFnError> {
    #[cfg(feature = "server")]
    {
        if text.len() > kanto_contracts::memory::MAX_FILE_BYTES || text.contains('\0') {
            return Err(ServerFnError::ServerError {
                code: 400,
                message: "Memory file must be at most 256 KiB and contain no NUL characters."
                    .into(),
                details: None,
            });
        }
        let r = crate::resources::current().map_err(|_| unavailable())?;
        let s = kanto_runtime::memory::service::MemoryService::for_principal(
            &r.store.database,
            &r.data_dir,
            &r.credential_store,
            &principal,
            None,
        )
        .await
        .map_err(|_| denied())?;
        s.replace_memory_file(&expected, &text, &live, &r.handles.lifecycle)
            .await
            .map_err(|error| {
                if error.is::<kanto_runtime::memory::file::FileChanged>() {
                    conflict()
                } else {
                    unavailable()
                }
            })
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = (expected, text);
        unreachable!("generated authenticated transport")
    }
}

#[post("/api/settings/context/memory/inspect", principal: Extension<Principal>)]
pub async fn inspect_context_memories(
    chat_id: i64,
    query: String,
    after: Option<String>,
) -> Result<MemoryPage, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let r = crate::resources::current().map_err(|_| unavailable())?;
        let s = kanto_runtime::memory::service::MemoryService::for_principal(
            &r.store.database,
            &r.data_dir,
            &r.credential_store,
            &principal,
            Some(chat_id),
        )
        .await
        .map_err(|_| denied())?;
        s.inspect(&query, after.as_deref(), 100)
            .await
            .map_err(|_| unavailable())
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = (chat_id, query, after);
        unreachable!("generated authenticated transport")
    }
}
#[post("/api/settings/context/memory/index", principal: Extension<Principal>)]
pub async fn context_memory_index(chat_id: i64) -> Result<MemoryIndexState, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let r = crate::resources::current().map_err(|_| unavailable())?;
        let s = kanto_runtime::memory::service::MemoryService::for_principal(
            &r.store.database,
            &r.data_dir,
            &r.credential_store,
            &principal,
            Some(chat_id),
        )
        .await
        .map_err(|_| denied())?;
        s.index_state().await.map_err(|_| unavailable())
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = chat_id;
        unreachable!("generated authenticated transport")
    }
}
#[post("/api/settings/context/memory/export", principal: Extension<Principal>)]
pub async fn export_context_memory(
    chat_id: i64,
    after: Option<String>,
) -> Result<String, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let r = crate::resources::current().map_err(|_| unavailable())?;
        let s = kanto_runtime::memory::service::MemoryService::for_principal(
            &r.store.database,
            &r.data_dir,
            &r.credential_store,
            &principal,
            Some(chat_id),
        )
        .await
        .map_err(|_| denied())?;
        s.export_page(after.as_deref())
            .await
            .map_err(|_| unavailable())
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = (chat_id, after);
        unreachable!("generated authenticated transport")
    }
}
#[post("/api/settings/context/memory/initialize-embedding", principal: Extension<Principal>, live: Extension<AuthenticatedCaller>)]
pub async fn initialize_context_embedding(
    operation_id: String,
    revision: i64,
    descriptor_id: String,
) -> Result<kanto_contracts::memory::EmbeddingInitialization, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let r = crate::resources::current().map_err(|_| unavailable())?;
        if live.principal() != &*principal {
            return Err(denied());
        }
        kanto_runtime::memory::embedding::initialize_for_settings(
            r.store.database.clone(),
            r.data_dir.clone(),
            (*live).clone(),
            r.credentials.clone(),
            r.handles.lifecycle.clone(),
            operation_id,
            revision,
            descriptor_id,
        )
        .await
        .map_err(|error| {
            if error.is::<kanto_runtime::memory::embedding::EmbeddingRevisionConflict>() {
                conflict()
            } else {
                unavailable()
            }
        })
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = (operation_id, revision, descriptor_id);
        unreachable!("generated authenticated transport")
    }
}
#[post("/api/settings/context/memory/embedding-status", principal: Extension<Principal>)]
pub async fn inspect_context_embedding(
    operation_id: String,
) -> Result<kanto_contracts::memory::EmbeddingInitialization, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let r = crate::resources::current().map_err(|_| unavailable())?;
        kanto_runtime::memory::embedding::inspect_initialization(
            &r.store.database,
            &r.data_dir,
            &principal,
            &operation_id,
            &r.handles.lifecycle,
        )
        .await
        .map_err(|_| unavailable())
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = operation_id;
        unreachable!("generated authenticated transport")
    }
}
#[cfg(feature = "server")]
fn denied() -> ServerFnError {
    ServerFnError::ServerError {
        code: 403,
        message: "Memory scope is not authorized by the current runtime.".into(),
        details: None,
    }
}
#[cfg(feature = "server")]
fn conflict() -> ServerFnError {
    ServerFnError::ServerError {
        code: 409,
        message:
            "Couldn't confirm the memory change. Your edits were kept; reload before trying again."
                .into(),
        details: None,
    }
}
#[cfg(feature = "server")]
fn unavailable() -> ServerFnError {
    ServerFnError::ServerError {
        code: 503,
        message: "Couldn't load memories.".into(),
        details: None,
    }
}

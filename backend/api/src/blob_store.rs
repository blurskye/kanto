//! Re-exports the runtime's immutable local blob-storage types for API callers.
//! `BlobStore` stores and reads payloads, and `BlobLocation` describes their location.
//! It does not open a separate store or implement storage behavior;
//! `kanto_runtime::attachments::blob_store` owns the implementation.
pub use kanto_runtime::attachments::blob_store::{BlobLocation, BlobStore};

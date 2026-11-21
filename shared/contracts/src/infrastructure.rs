//! Redacted infrastructure configuration shared by ingress and frontend clients.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InfrastructureSettings {
    pub database_kind: String,
    pub database_source: String,
    pub storage_kind: String,
    pub storage_source: String,
    pub storage_path: String,
    pub vector_kind: String,
    pub vector_source: String,
    pub restart_required: bool,
    /// Runtime-issued CAS generation; unknown writes cannot be replayed.
    #[serde(default)]
    pub revision: i64,
    #[serde(default)]
    pub write_state: String,
    #[serde(default)]
    pub storage_path_source: String,
}

/// Storage and vector configuration a settings save may change. Database
/// selection and external object storage are not part of this request: an
/// external backend is refused before any stored configuration is touched.
// Deliberately no Debug: write-only replacement values must never be logged.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SaveInfrastructureRequest {
    #[serde(default)]
    pub expected_revision: i64,
    pub storage_kind: String,
    pub storage_path: String,
    pub vector_kind: String,
}

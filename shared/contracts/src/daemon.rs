//! Managed installation protocol. Session credentials are never wire metadata.
use serde::{Deserialize, Serialize};
/// Exact managed attach/package version. Version 2 requires explicit access
/// intent and incompatible admission paths; read/control routes remain stable.
pub const API_VERSION: u32 = 2;

/// Access-aware mutation paths. These are the admission compatibility boundary,
/// not a capability probe: an older daemon has no execution handler here. Never
/// retry against an unversioned admission URL after a missing/rejected route.
pub mod admission {
    pub const START_RUN: &str = "/api/v2/agent/run/start";
    pub const SUBMIT_TASK: &str = "/api/v2/tasks/submit";
    /// Original-identity admission/read boundary. Missing support never falls
    /// back to legacy non-deduplicating admission.
    pub const RETRY_RUN: &str = "/api/v3/agent/run/retry";
    pub const RETRY_STATUS: &str = "/api/v3/agent/run/retry/status";
    pub const SUBMIT_COMPOSER: &str = "/api/v3/agent/composer/submit";
    pub const COMPOSER_STATUS: &str = "/api/v3/agent/composer/submission/status";
}
/// Read-only observation boundary. Older stream routes could recover/start
/// effects; these paths never fall back to those handlers.
pub mod observation {
    pub const RUN_SNAPSHOT: &str = "/api/v3/agent/run/snapshot";
    pub const RUN_EVENTS: &str = "/api/v3/agent/run/stream";
}
pub const DEFAULT_PORT: u16 = 8192;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DaemonReady {
    pub api_version: u32,
    pub installation_id: String,
    pub instance_id: String,
    pub origin: String,
    pub setup_required: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DaemonPrincipal {
    pub user_id: String,
}

/// A one-time browser sign-in link. Its URL carries the secret, so it has no
/// Debug output and should be handed straight to the browser.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebSignIn {
    pub url: String,
}

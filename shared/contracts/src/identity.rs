//! Safe identity views and owner initialization input. Sessions remain in adapters.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthStatus {
    pub setup_required: bool,
    pub authenticated: bool,
    #[serde(default)]
    pub principal_id: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    pub runtime_id: String,
    pub binding: Option<SessionBinding>,
    /// Whether the owner has a password for remote sign-in. Never a credential.
    #[serde(default)]
    pub has_password: bool,
}

/// Public expectations, never bearer credentials. Authentication is still required.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionBinding {
    pub runtime_id: String,
    pub principal_id: String,
    pub session_id: String,
}
impl SessionBinding {
    pub fn is_valid(&self) -> bool {
        self.runtime_id.len() == 32
            && self.runtime_id.bytes().all(|b| b.is_ascii_hexdigit())
            && !self.principal_id.is_empty()
            && self.principal_id.len() <= 256
            && self.session_id.len() == 64
            && self.session_id.bytes().all(|b| b.is_ascii_hexdigit())
    }
}

// No Debug: initialization contains a password and single-use owner proof.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InitializeRuntimeRequest {
    pub initialization_token: String,
    pub username: String,
    pub password: String,
}

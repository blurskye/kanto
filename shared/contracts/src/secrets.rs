//! Named references, safe metadata and protected write-only input. Provider
//! OAuth/account material has its own adapter owner and is not a named secret.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretRef {
    pub id: String,
    pub revision: i64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretConsumerKind {
    ToolEnvironment,
    HookEnvironment,
    ConnectorCredential,
    McpEnvironment,
    ProxyPassword,
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretConsumer {
    pub kind: SecretConsumerKind,
    /// Stable configured tool/hook/connector/MCP/proxy ID, never its label.
    pub id: String,
    /// Exact environment variable or adapter credential field.
    pub slot: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretDefinition {
    pub name: String,
    /// Registered project directory ID, owned by the verified principal.
    pub project_id: Option<String>,
    pub consumers: Vec<SecretConsumer>,
    pub expires_at: Option<i64>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretState {
    Configured,
    Expired,
    Revoked,
    Unavailable,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretSource {
    Stored,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretView {
    pub reference: SecretRef,
    pub definition: SecretDefinition,
    pub source: SecretSource,
    pub state: SecretState,
    pub updated_at: i64,
}
/// Values may enter only a protected authenticated write operation. Never
/// serialize this into generic frontend storage, diagnostics or events.
#[derive(Serialize, Deserialize)]
#[serde(transparent)]
pub struct SecretInput(String);
impl SecretInput {
    pub fn new(value: String) -> Self {
        Self(value)
    }
    pub fn expose_for_write(&self) -> &str {
        &self.0
    }
}
impl std::fmt::Debug for SecretInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretInput([REDACTED])")
    }
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveSecretRequest {
    /// New records accept a stable client-generated ID for lost-ACK inspection.
    pub id: String,
    /// None creates; Some replaces metadata under an exact revision.
    pub expected_revision: Option<i64>,
    pub definition: SecretDefinition,
    /// None or empty means Keep, NOT revoke. Never prefill a saved value.
    pub replacement: Option<SecretInput>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeSecretRequest {
    pub reference: SecretRef,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretAuditAction {
    Created,
    Replaced,
    MetadataChanged,
    Revoked,
    Deleted,
    Resolved,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretAuditView {
    pub sequence: i64,
    pub reference: SecretRef,
    pub action: SecretAuditAction,
    pub consumer: Option<SecretConsumer>,
    pub at: i64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretAuditPage {
    pub entries: Vec<SecretAuditView>,
    pub next_before: Option<i64>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretList {
    pub items: Vec<SecretView>,
    pub next_after: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn input_debug_and_safe_views_never_expose_values() {
        let value = SecretInput::new("private-🗝\r\nvalue".into());
        assert_eq!(format!("{value:?}"), "SecretInput([REDACTED])");
        assert_eq!(value.expose_for_write(), "private-🗝\r\nvalue");
        let safe = serde_json::json!({
            "reference": {"id": "secret", "revision": 1},
            "definition": {"name": "Name", "project_id": null, "consumers": [], "expires_at": null},
            "source": "stored", "state": "configured", "updated_at": 1
        });
        let view: SecretView = serde_json::from_value(safe.clone()).unwrap();
        let serialized = serde_json::to_value(&view).unwrap();
        let mut keys: Vec<_> = serialized
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            ["definition", "reference", "source", "state", "updated_at"]
        );
        assert_eq!(serialized, safe);
        let mut injected = safe;
        injected["value"] = "leak".into();
        assert!(serde_json::from_value::<SecretView>(injected).is_err());
    }
    #[test]
    fn write_intent_cannot_carry_verified_principal_or_grants() {
        let base = serde_json::json!({"id":"secret", "expected_revision":null, "definition":{"name":"Name","project_id":null,"consumers":[],"expires_at":null}, "replacement":"write-only"});
        assert!(serde_json::from_value::<SaveSecretRequest>(base.clone()).is_ok());
        for field in ["principal_id", "grants", "runtime", "permission_snapshot"] {
            let mut value = base.clone();
            value[field] = serde_json::json!("forged");
            assert!(serde_json::from_value::<SaveSecretRequest>(value).is_err());
        }
    }
}

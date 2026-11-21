//! One original configuration intent. References describe identity, never grants.
use super::Configuration;
use serde::{Deserialize, Serialize};

pub const SUBMIT: &str = "/api/app/configuration/operations/submit";
pub const STATUS: &str = "/api/app/configuration/operations/status";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigurationOperationReference {
    pub runtime_id: String,
    pub nonce: String,
    pub fingerprint: String,
}
impl ConfigurationOperationReference {
    pub fn valid(&self) -> bool {
        hex(&self.runtime_id, 32) && hex(&self.nonce, 64) && hex(&self.fingerprint, 64)
    }
}
fn hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

// No Debug: original text belongs in its explicit editor/review, not diagnostics.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubmitConfigurationOperation {
    pub reference: ConfigurationOperationReference,
    pub configuration: Configuration,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigurationOperationReceipt {
    pub reference: ConfigurationOperationReference,
    pub expected_revision: i64,
    pub configuration: Configuration,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigurationOperationRejection {
    Conflict,
    Invalid,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum ConfigurationOperationStatus {
    /// Absence is not proof that a lost submit was refused, nor replay permission.
    NotObserved {
        reference: ConfigurationOperationReference,
    },
    Accepted(ConfigurationOperationReceipt),
    Rejected {
        reference: ConfigurationOperationReference,
        expected_revision: i64,
        reason: ConfigurationOperationRejection,
    },
}
impl ConfigurationOperationStatus {
    pub fn reference(&self) -> &ConfigurationOperationReference {
        match self {
            Self::NotObserved { reference } | Self::Rejected { reference, .. } => reference,
            Self::Accepted(receipt) => &receipt.reference,
        }
    }
    /// Receipt publication checks the retained original intent, not today's draft.
    pub fn matches(&self, submitted: &SubmitConfigurationOperation) -> bool {
        if !self.valid_for(&submitted.reference) {
            return false;
        }
        match self {
            Self::Accepted(receipt) => {
                if receipt.expected_revision != submitted.configuration.revision {
                    return false;
                }
                let mut expected = submitted.configuration.clone();
                expected.revision = receipt.configuration.revision;
                expected.machine_name = match &expected.machine_name {
                    Some(name) => Some(name.trim().to_owned()),
                    None => receipt.configuration.machine_name.clone(),
                };
                expected == receipt.configuration
            }
            Self::Rejected {
                expected_revision, ..
            } => *expected_revision == submitted.configuration.revision,
            Self::NotObserved { .. } => true,
        }
    }
    pub fn valid_for(&self, reference: &ConfigurationOperationReference) -> bool {
        if !reference.valid() || self.reference() != reference {
            return false;
        }
        match self {
            Self::Accepted(receipt) => {
                receipt.expected_revision > 0
                    && receipt.expected_revision.checked_add(1)
                        == Some(receipt.configuration.revision)
            }
            // Invalid revisions may themselves be the original recorded refusal.
            Self::Rejected { .. } | Self::NotObserved { .. } => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strict_original_reference_and_status_never_accept_grants_or_other_identity() {
        let reference = ConfigurationOperationReference {
            runtime_id: "a".repeat(32),
            nonce: "b".repeat(64),
            fingerprint: "c".repeat(64),
        };
        let status = ConfigurationOperationStatus::NotObserved {
            reference: reference.clone(),
        };
        assert!(status.valid_for(&reference));
        let mut other = reference.clone();
        other.nonce = "d".repeat(64);
        assert!(!status.valid_for(&other));
        let mut wire = serde_json::to_value(&reference).unwrap();
        wire["principal"] = "admin".into();
        assert!(serde_json::from_value::<ConfigurationOperationReference>(wire).is_err());
        let mut wire = serde_json::to_value(status).unwrap();
        wire["NotObserved"]["grant"] = true.into();
        assert!(serde_json::from_value::<ConfigurationOperationStatus>(wire).is_err());
    }
}

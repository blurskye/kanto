//! How a stored secret's state reads in the settings lists.

use kanto_contracts::secrets::SecretState;

/// The words for a secret's state. A secret's value is never part of this.
pub fn state_label(state: SecretState) -> &'static str {
    match state {
        SecretState::Configured => "Configured",
        SecretState::Expired => "Expired",
        SecretState::Revoked => "Revoked",
        SecretState::Unavailable => "Unavailable",
    }
}

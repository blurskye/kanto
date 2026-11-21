//! Safe machine/pairing projections. Device credentials are never part of these DTOs.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineConnectionInfo {
    pub endpoint_id: String,
    pub address: String,
    pub protocol_version: u16,
}

// An intentionally copyable, short-lived invitation, not a stored device credential.
// No Debug implementation: normal diagnostic formatting must not expose the ticket.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingOffer {
    pub ticket: String,
    pub expires_at: i64,
    pub endpoint_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairedDevice {
    pub id: String,
    pub name: String,
    pub endpoint_id: String,
    pub enabled: bool,
    pub last_seen_at: i64,
}

/// A device display name is metadata, never an account name or credential.
pub fn valid_device_name(name: &str) -> bool {
    !name.trim().is_empty() && name.chars().count() <= 64 && !name.chars().any(char::is_control)
}

/// Remote onboarding projections. Tickets stay opaque to the browser; parsing,
/// endpoint identity and credential storage stay in the Iroh-native backend.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IrohTicketInspection {
    pub server_name: String,
    pub endpoint_id: String,
    pub endpoint_fingerprint: String,
    pub purpose: String,
    pub expires_at: i64,
    pub owner_configured: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClaimRemoteOwnerRequest {
    pub ticket: String,
    pub username: String,
    pub password: String,
    pub device_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RemoteServerProfile {
    pub id: String,
    pub label: String,
    pub endpoint_id: String,
    pub endpoint_fingerprint: String,
    pub device_id: String,
    pub user_id: String,
    pub role: String,
}

/// A machine this client has paired with, as stored on the device.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SavedMachine {
    pub profile: RemoteServerProfile,
    pub is_default: bool,
}

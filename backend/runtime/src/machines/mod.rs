//! Owns runtime pairing invitations, registered devices and checks for revoked device access.
//! `MachineService::create_pairing_invitation`, `pair_device`, `devices` and
//! `revoke_device` manage pairing; `DeviceAuthority::revalidate` checks current access.
//! It does not open network listeners or select a frontend's runtime; the API
//! handles connections and frontend clients handle selection.

mod authority;
mod pairing;
mod profile;
pub use authority::DeviceAuthority;
pub use pairing::secret_hash;
#[cfg(test)]
mod tests;

use crate::{
    identity::IdentityService,
    storage::db::{queries::machines as machine_queries, Database},
};

#[derive(Clone)]
pub struct MachineService {
    database: Database,
    identity: IdentityService,
}

impl MachineService {
    pub fn new(database: Database, identity: IdentityService) -> Self {
        Self { database, identity }
    }

    /// Create the machine schema. Safe to run repeatedly against real records.
    pub async fn migrate(&self) -> anyhow::Result<()> {
        machine_queries::migrate(&self.database).await
    }

    pub async fn create_iroh_invitation(&self, invitation: &IrohInvitation) -> anyhow::Result<()> {
        machine_queries::create_invitation(&self.database, invitation).await
    }

    pub async fn iroh_invitation(&self, id: &str) -> anyhow::Result<Option<IrohInvitation>> {
        machine_queries::invitation(&self.database, id).await
    }

    pub async fn claim_initial_admin_via_iroh(
        &self,
        invitation_id: &str,
        invitation_secret: &[u8; 32],
        endpoint_id: &str,
        device_id: &str,
        device_name: &str,
        device_secret: &[u8; 32],
        username: &str,
        password: &str,
        now: i64,
    ) -> anyhow::Result<String> {
        anyhow::ensure!(
            (2..=64).contains(&username.trim().len()),
            "Username must contain 2–64 bytes."
        );
        anyhow::ensure!(
            device_id.strip_prefix("dev_").is_some_and(|suffix| {
                (20..=32).contains(&suffix.len())
                    && suffix
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            }),
            "Device identity is invalid."
        );
        anyhow::ensure!(
            kanto_contracts::machines::valid_device_name(device_name.trim()),
            "Device name must contain 1–64 printable characters."
        );
        anyhow::ensure!(*device_secret != [0; 32], "Device proof is invalid.");
        self.valid_invitation(invitation_id, invitation_secret, now)
            .await?;
        let password_hash = self.identity.hash_password(password).await?;
        let user_id = format!("usr_{}", uuid::Uuid::new_v4().simple());
        let device = IrohDevice {
            id: device_id.into(),
            endpoint_id: endpoint_id.into(),
            user_id: user_id.clone(),
            device_name: device_name.trim().into(),
            auth_secret_hash: secret_hash(device_secret),
            enabled: true,
            created_at: now,
            last_seen_at: now,
            revoked_at: None,
        };
        machine_queries::claim_initial_admin_via_iroh(
            &self.database,
            invitation_id,
            &secret_hash(invitation_secret),
            endpoint_id,
            &device,
            username.trim(),
            &password_hash,
            now,
        )
        .await?;
        Ok(user_id)
    }

    pub async fn valid_invitation(
        &self,
        id: &str,
        secret: &[u8; 32],
        now: i64,
    ) -> anyhow::Result<IrohInvitation> {
        let invitation = self.iroh_invitation(id).await?.ok_or_else(|| {
            anyhow::anyhow!("The invitation is invalid, expired, or already used.")
        })?;
        anyhow::ensure!(
            invitation.consumed_at.is_none()
                && invitation.expires_at > now
                && crate::identity::secrets_match(
                    invitation.secret_hash.as_bytes(),
                    secret_hash(secret).as_bytes()
                ),
            "The invitation is invalid, expired, or already used."
        );
        Ok(invitation)
    }

    pub async fn list_iroh_devices(&self) -> anyhow::Result<Vec<IrohDevice>> {
        machine_queries::list_devices(&self.database).await
    }

    pub async fn iroh_device(&self, id: &str) -> anyhow::Result<Option<IrohDevice>> {
        machine_queries::device(&self.database, id).await
    }

    pub async fn touch_iroh_device(&self, id: &str, now: i64) -> anyhow::Result<()> {
        machine_queries::touch_device(&self.database, id, now).await
    }

    pub async fn revoke_iroh_device(&self, id: &str, now: i64) -> anyhow::Result<bool> {
        machine_queries::revoke_device(&self.database, id, now).await
    }

    pub(super) async fn rename_device_record(
        &self,
        user_id: &str,
        device_id: &str,
        expected: &str,
        name: &str,
    ) -> anyhow::Result<bool> {
        machine_queries::rename_device(&self.database, user_id, device_id, expected, name).await
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IrohInvitation {
    pub id: String,
    pub secret_hash: String,
    pub purpose: String,
    pub target_user_id: Option<String>,
    pub expires_at: i64,
    pub consumed_at: Option<i64>,
    pub consumed_by_endpoint_id: Option<String>,
    pub created_by_user_id: Option<String>,
    pub created_at: i64,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IrohDevice {
    pub id: String,
    pub endpoint_id: String,
    pub user_id: String,
    pub device_name: String,
    pub auth_secret_hash: String,
    pub enabled: bool,
    pub created_at: i64,
    pub last_seen_at: i64,
    pub revoked_at: Option<i64>,
}

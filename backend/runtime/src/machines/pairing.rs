//! Existing-owner pairing. A public endpoint address alone grants no access.

use super::{IrohDevice, IrohInvitation, MachineService};
use crate::identity::{secrets_match, Principal};
use base64::Engine;
use sha2::{Digest, Sha256};

pub fn secret_hash(secret: &[u8; 32]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(secret))
}

impl MachineService {
    pub async fn require_admin(&self, principal: &Principal) -> anyhow::Result<()> {
        anyhow::ensure!(
            principal.is_admin()
                && self
                    .identity
                    .user_role(principal.user_id())
                    .await?
                    .as_deref()
                    == Some("admin"),
            "Administrator access is required."
        );
        Ok(())
    }

    pub async fn create_bootstrap_invitation(
        &self,
        id: &str,
        hash: &str,
        expires_at: i64,
        now: i64,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            !self.identity.owner_configured().await?,
            "The runtime is already initialized."
        );
        anyhow::ensure!(
            now >= 0 && expires_at > now && expires_at.saturating_sub(now) <= 900,
            "Pairing invitations expire within 15 minutes."
        );
        self.create_iroh_invitation(&IrohInvitation {
            id: id.into(),
            secret_hash: hash.into(),
            purpose: "bootstrap_owner".into(),
            target_user_id: None,
            expires_at,
            consumed_at: None,
            consumed_by_endpoint_id: None,
            created_by_user_id: None,
            created_at: now,
        })
        .await
    }

    pub async fn create_pairing_invitation(
        &self,
        principal: &Principal,
        id: &str,
        hash: &str,
        expires_at: i64,
        now: i64,
    ) -> anyhow::Result<()> {
        self.require_admin(principal).await?;
        anyhow::ensure!(
            now >= 0 && expires_at > now && expires_at.saturating_sub(now) <= 900,
            "Pairing invitations expire within 15 minutes."
        );
        anyhow::ensure!(
            (20..=64).contains(&id.len()) && hash.len() == 43,
            "Invalid invitation identity."
        );
        self.create_iroh_invitation(&IrohInvitation {
            id: id.into(),
            secret_hash: hash.into(),
            purpose: "pair_device".into(),
            target_user_id: Some(principal.user_id().into()),
            expires_at,
            consumed_at: None,
            consumed_by_endpoint_id: None,
            created_by_user_id: Some(principal.user_id().into()),
            created_at: now,
        })
        .await
    }

    /// Checks the transport-authenticated peer, device proof and current user state on EVERY call.
    pub async fn authenticate_device(
        &self,
        endpoint_id: &str,
        device_id: &str,
        secret: &[u8; 32],
        now: i64,
    ) -> anyhow::Result<Principal> {
        anyhow::ensure!(
            device_id.len() <= 80 && endpoint_id.len() <= 128 && now >= 0,
            "Invalid device proof."
        );
        let device = self
            .iroh_device(device_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Device is not authorized."))?;
        anyhow::ensure!(
            device.enabled
                && device.revoked_at.is_none()
                && device.endpoint_id == endpoint_id
                && secrets_match(
                    device.auth_secret_hash.as_bytes(),
                    secret_hash(secret).as_bytes()
                ),
            "Device is not authorized."
        );
        let role = self
            .identity
            .user_role(&device.user_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("User is not authorized."))?;
        self.touch_iroh_device(device_id, now).await?;
        Ok(Principal::verified(device.user_id, role))
    }

    pub async fn revoke_device(
        &self,
        principal: &Principal,
        device_id: &str,
        now: i64,
    ) -> anyhow::Result<bool> {
        self.require_admin(principal).await?;
        anyhow::ensure!(
            now >= 0 && device_id.len() <= 80,
            "Invalid device identity."
        );
        self.revoke_iroh_device(device_id, now).await
    }

    /// Consumes the invitation and creates its device in one transaction. Replays never re-enroll.
    /// A lost successful response is recovered by authenticate_device using the saved client proof.
    pub async fn pair_device(
        &self,
        invitation_id: &str,
        invitation_secret: &[u8; 32],
        endpoint_id: &str,
        device_id: &str,
        device_name: &str,
        device_secret: &[u8; 32],
        now: i64,
    ) -> anyhow::Result<Principal> {
        anyhow::ensure!(
            now >= 0 && (20..=64).contains(&invitation_id.len()),
            "Invalid invitation."
        );
        anyhow::ensure!(
            endpoint_id.len() == 64 && endpoint_id.bytes().all(|c| c.is_ascii_hexdigit()),
            "Invalid endpoint identity."
        );
        anyhow::ensure!(
            (20..=80).contains(&device_id.len())
                && device_id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-'),
            "Invalid device identity."
        );
        let name = device_name.trim();
        anyhow::ensure!(
            kanto_contracts::machines::valid_device_name(name),
            "Device name must contain 1–64 printable characters."
        );
        anyhow::ensure!(*device_secret != [0; 32], "Invalid device proof.");
        let claim_secret_hash = secret_hash(invitation_secret);
        let device_secret_hash = secret_hash(device_secret);
        // One atomic claim/insert; the domain then re-authenticates the saved proof.
        crate::storage::db::queries::machines::consume_pairing_invitation(
            &self.database,
            invitation_id,
            &claim_secret_hash,
            endpoint_id,
            device_id,
            name,
            &device_secret_hash,
            now,
        )
        .await?;
        self.authenticate_device(endpoint_id, device_id, device_secret, now)
            .await
    }

    pub async fn devices(&self, principal: &Principal) -> anyhow::Result<Vec<IrohDevice>> {
        self.require_admin(principal).await?;
        self.list_iroh_devices().await
    }
}

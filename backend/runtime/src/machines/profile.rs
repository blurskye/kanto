//! Display metadata for a transport-authenticated device; never changes its proof.
use super::MachineService;
use crate::identity::Principal;

impl MachineService {
    pub async fn device_name(
        &self,
        principal: &Principal,
        device_id: &str,
    ) -> anyhow::Result<String> {
        self.require_admin(principal).await?;
        let device = self
            .iroh_device(device_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Device is unavailable."))?;
        anyhow::ensure!(
            device.enabled && device.revoked_at.is_none() && device.user_id == principal.user_id(),
            "Device is unavailable."
        );
        Ok(device.device_name)
    }

    /// The ingress supplies the device ID from verified transport proof, not JSON.
    pub async fn rename_device(
        &self,
        principal: &Principal,
        device_id: &str,
        expected: &str,
        name: &str,
    ) -> anyhow::Result<String> {
        self.require_admin(principal).await?;
        anyhow::ensure!(
            kanto_contracts::machines::valid_device_name(name),
            "Use 1–64 characters without control characters."
        );
        let name = name.trim();
        anyhow::ensure!(
            self.rename_device_record(principal.user_id(), device_id, expected, name)
                .await?,
            "Device changed or is no longer authorized. Reload before saving."
        );
        Ok(name.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::db::Database;
    #[tokio::test]
    async fn rename_preserves_pairing_and_rejects_stale_foreign_and_revoked_writes() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        let (service, owner) = super::super::tests::fixture(db).await;
        let id = "dev_AAAAAAAAAAAAAAAAAAAAAA";
        service
            .create_pairing_invitation(
                &owner,
                "invite_AAAAAAAAAAAAAAAAAAAAAA",
                &super::super::secret_hash(&[1; 32]),
                100,
                10,
            )
            .await
            .unwrap();
        service
            .pair_device(
                "invite_AAAAAAAAAAAAAAAAAAAAAA",
                &[1; 32],
                &"a".repeat(64),
                id,
                "Phone",
                &[3; 32],
                11,
            )
            .await
            .unwrap();
        let before = service.iroh_device(id).await.unwrap().unwrap();
        assert_eq!(
            service
                .rename_device(&owner, id, "Phone", "My phone")
                .await
                .unwrap(),
            "My phone"
        );
        assert_eq!(service.device_name(&owner, id).await.unwrap(), "My phone");
        let after = service.iroh_device(id).await.unwrap().unwrap();
        assert_eq!(after.auth_secret_hash, before.auth_secret_hash);
        assert_eq!(after.endpoint_id, before.endpoint_id);
        assert_eq!(after.user_id, before.user_id);
        assert!(service
            .rename_device(&owner, id, "Phone", "Stale")
            .await
            .is_err());
        assert!(service
            .rename_device(&owner, id, "My phone", "\ninvalid")
            .await
            .is_err());
        assert!(service
            .rename_device(&owner, "another-device", "My phone", "Other")
            .await
            .is_err());
        service.revoke_device(&owner, id, 20).await.unwrap();
        assert!(service
            .rename_device(&owner, id, "My phone", "Revoked")
            .await
            .is_err());
        assert!(service.device_name(&owner, id).await.is_err());
    }
}

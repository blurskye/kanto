//! Backend-only proof minted from the installed runtime's ACTUAL authenticated
//! session/device. No public JSON grants, Debug, serialization or raw-token view.
use crate::{
    configuration::network::HttpDispatchGuard,
    credentials::CredentialCustody,
    identity::Principal,
    machines::DeviceAuthority,
    resources::{Admission, RuntimeResources},
    storage::db::queries::{credentials::named::http_identity as queries, machines},
};
use std::{future::Future, pin::Pin};

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

#[derive(Clone)]
pub struct AuthenticatedCaller {
    resources: RuntimeResources,
    principal: Principal,
    authority: Authority,
    epochs: queries::NetworkAuthorityEpochs,
}
#[derive(Clone)]
enum Authority {
    Session {
        token: String,
        epoch: i64,
    },
    Device {
        authority: DeviceAuthority,
        epoch: i64,
    },
}

/// Backend-only, non-replayable provenance. Only an actually verified caller
/// can construct it; no raw token/device secret, Debug or serialization.
pub(crate) struct OriginalAuthorityCapture {
    principal: String,
    owner_epoch: i64,
    origin: OriginalAuthorityOrigin,
}
pub(crate) enum OriginalAuthorityOrigin {
    Session {
        hash: String,
        epoch: i64,
    },
    Device {
        id: String,
        endpoint: String,
        hash: String,
        epoch: i64,
    },
}
impl OriginalAuthorityCapture {
    pub(crate) fn principal(&self) -> &str {
        &self.principal
    }
    pub(crate) fn owner_epoch(&self) -> i64 {
        self.owner_epoch
    }
    pub(crate) fn origin(&self) -> &OriginalAuthorityOrigin {
        &self.origin
    }
}
impl AuthenticatedCaller {
    pub async fn from_session(resources: RuntimeResources, token: String) -> anyhow::Result<Self> {
        let now = i64::try_from(crate::storage::unix_timestamp()?)?;
        let principal = resources
            .store
            .identity()
            .authenticate(&token, now)
            .await?
            .filter(Principal::is_admin)
            .ok_or_else(|| anyhow::anyhow!("Session is not authenticated."))?;
        let mut tx = resources.store.database.transaction().await?;
        let epoch = queries::session_epoch(
            &mut tx,
            principal.user_id(),
            &crate::identity::token_hash(&token),
            now,
        )
        .await?;
        let epochs = queries::authority_epochs(&mut tx, principal.user_id(), None, None).await?;
        drop(tx);
        let caller = Self {
            resources,
            principal,
            authority: Authority::Session { token, epoch },
            epochs,
        };
        caller.verify().await?;
        Ok(caller)
    }
    pub async fn from_device(
        resources: RuntimeResources,
        authority: DeviceAuthority,
    ) -> anyhow::Result<Self> {
        anyhow::ensure!(
            authority.connector_grant_runtime_matches(&resources.store.database),
            "Paired-device proof belongs to another installed runtime."
        );
        authority.revalidate().await?;
        let principal = authority.principal().clone();
        anyhow::ensure!(
            principal.is_admin(),
            "Request requires current administrator authority."
        );
        let mut tx = resources.store.database.transaction().await?;
        let epochs = queries::authority_epochs(&mut tx, principal.user_id(), None, None).await?;
        let (device, endpoint, hash) = authority.connector_grant_origin();
        let epoch =
            machines::device_epoch(&mut tx, principal.user_id(), &device, &endpoint, &hash).await?;
        drop(tx);
        let caller = Self {
            resources,
            principal,
            authority: Authority::Device { authority, epoch },
            epochs,
        };
        caller.verify().await?;
        Ok(caller)
    }
    /// Stable opaque origin binding for an accepted call. Capture contains
    /// hashes/epochs only; raw session/device secrets are never serialized.
    pub(crate) async fn origin_fingerprint_in(
        &self,
        tx: &mut crate::storage::db::Transaction<'_>,
    ) -> anyhow::Result<String> {
        use sha2::{Digest, Sha256};
        let capture = self.capture_original_in(tx).await?;
        let origin = match capture.origin() {
            OriginalAuthorityOrigin::Session { hash, epoch } => {
                serde_json::json!(["session", hash, epoch])
            }
            OriginalAuthorityOrigin::Device {
                id,
                endpoint,
                hash,
                epoch,
            } => serde_json::json!(["device", id, endpoint, hash, epoch]),
        };
        Ok(
            data_encoding::HEXLOWER.encode(&Sha256::digest(serde_json::to_vec(&(
                capture.principal(),
                capture.owner_epoch(),
                origin,
            ))?)),
        )
    }
    /// Compare sealed ingress origin without exposing a token/device secret.
    pub(crate) fn same_origin(&self, other: &Self) -> bool {
        self.principal == other.principal
            && self.epochs == other.epochs
            && match (&self.authority, &other.authority) {
                (
                    Authority::Session {
                        token: a,
                        epoch: ae,
                    },
                    Authority::Session {
                        token: b,
                        epoch: be,
                    },
                ) => a == b && ae == be,
                (
                    Authority::Device {
                        authority: a,
                        epoch: ae,
                    },
                    Authority::Device {
                        authority: b,
                        epoch: be,
                    },
                ) => a.connector_grant_origin() == b.connector_grant_origin() && ae == be,
                _ => false,
            }
    }
    pub fn principal(&self) -> &Principal {
        &self.principal
    }
    pub(crate) fn resources(&self) -> &RuntimeResources {
        &self.resources
    }
    pub(crate) fn custody(&self) -> CredentialCustody {
        self.resources.credentials.clone()
    }
    pub async fn verify(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            !self.resources.handles.lifecycle.is_stopping(),
            "Runtime is stopping."
        );
        let now = i64::try_from(crate::storage::unix_timestamp()?)?;
        let current = match &self.authority {
            Authority::Session { token, .. } => self
                .resources
                .store
                .identity()
                .authenticate(token, now)
                .await?
                .ok_or_else(|| anyhow::anyhow!("Session was revoked or expired."))?,
            Authority::Device { authority, .. } => {
                authority.revalidate().await?;
                authority.principal().clone()
            }
        };
        anyhow::ensure!(
            current == self.principal && current.is_admin(),
            "Caller authority changed."
        );
        let mut tx = self.resources.store.database.transaction().await?;
        self.verify_in_transaction(&mut tx).await
    }
    /// A local metadata writer checks original authority in the SAME transaction
    /// as its conditional mutation. No provider/device network request occurs here.
    pub(crate) async fn verify_in_transaction(
        &self,
        tx: &mut crate::storage::db::Transaction<'_>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            !self.resources.handles.lifecycle.is_stopping(),
            "Runtime is stopping."
        );
        self.verify_retained_observation_in_transaction(tx).await?;
        anyhow::ensure!(
            !self.resources.handles.lifecycle.is_stopping(),
            "Runtime is stopping."
        );
        Ok(())
    }
    /// Original epoch predicate for previously sealed readers and the owned
    /// publication of already-received engine evidence during shutdown. SAME
    /// resources/session/device/owner; stopping admission is not logout. This
    /// check alone grants no mutation: the retained writer also requires the
    /// original run binding, physical owner and queued evidence. Never permits
    /// a reservation, tool, Generation or fresh observation admission.
    pub(crate) async fn verify_retained_observation_in_transaction(
        &self,
        tx: &mut crate::storage::db::Transaction<'_>,
    ) -> anyhow::Result<()> {
        self.require_resources(
            &self.resources.store.database,
            self.principal.user_id(),
            &self.resources.credentials,
        )?;
        anyhow::ensure!(
            queries::authority_epochs(tx, self.principal.user_id(), None, None).await?
                == self.epochs,
            "Captured caller authority changed."
        );
        match &self.authority {
            Authority::Session { token, epoch } => {
                anyhow::ensure!(
                    queries::session_epoch(
                        tx,
                        self.principal.user_id(),
                        &crate::identity::token_hash(token),
                        i64::try_from(crate::storage::unix_timestamp()?)?
                    )
                    .await?
                        == *epoch,
                    "Captured session changed."
                );
            }
            Authority::Device { authority, epoch } => {
                let (device, endpoint, hash) = authority.connector_grant_origin();
                anyhow::ensure!(
                    machines::device_epoch(tx, self.principal.user_id(), &device, &endpoint, &hash)
                        .await?
                        == *epoch,
                    "Captured paired device changed."
                );
            }
        }
        Ok(())
    }
    pub(crate) async fn admit_for(
        &self,
        database: &crate::storage::db::Database,
        principal: &str,
        custody: &CredentialCustody,
    ) -> anyhow::Result<Admission> {
        self.require_resources(database, principal, custody)?;
        self.verify().await?;
        self.resources
            .handles
            .lifecycle
            .try_admit()
            .ok_or_else(|| anyhow::anyhow!("Runtime stopped before admission."))
    }
    /// Backend composition identity check; not authority or a public wire grant.
    pub fn runtime_matches(&self, resources: &RuntimeResources) -> bool {
        self.resources
            .store
            .database
            .same_instance(&resources.store.database)
            && std::sync::Arc::ptr_eq(
                &self.resources.handles.lifecycle,
                &resources.handles.lifecycle,
            )
            && self
                .resources
                .credentials
                .store()
                .shares_lock_with(resources.credentials.store())
            && std::sync::Arc::ptr_eq(
                self.resources.credentials.operations(),
                resources.credentials.operations(),
            )
            && std::sync::Arc::ptr_eq(
                &self.resources.handles.provider_operations,
                &resources.handles.provider_operations,
            )
            && std::sync::Arc::ptr_eq(
                &self.resources.store.provider_operations,
                &resources.store.provider_operations,
            )
    }
    pub(crate) fn require_resources(
        &self,
        database: &crate::storage::db::Database,
        principal: &str,
        custody: &CredentialCustody,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.resources.store.database.same_instance(database)
                && self.principal.user_id() == principal
                && self
                    .resources
                    .credentials
                    .store()
                    .shares_lock_with(custody.store())
                && std::sync::Arc::ptr_eq(
                    self.resources.credentials.operations(),
                    custody.operations()
                )
                && std::sync::Arc::ptr_eq(
                    &self.resources.store.provider_operations,
                    custody.operations()
                )
                && std::sync::Arc::ptr_eq(
                    &self.resources.handles.provider_operations,
                    custody.operations()
                ),
            "Request and captured runtime resources do not match."
        );
        Ok(())
    }
    pub(crate) fn owner(&self) -> &std::sync::Arc<crate::resources::RuntimeLifecycle> {
        &self.resources.handles.lifecycle
    }

    /// Exact installed execution/custody identity, not merely equal principal.
    pub(crate) fn require_original_context(
        &self,
        context: &crate::runs::coordinator::RunContext<'_>,
        principal: &Principal,
    ) -> anyhow::Result<()> {
        self.require_resources(context.database, principal.user_id(), &context.credentials)?;
        anyhow::ensure!(
            self.principal() == principal
                && std::sync::Arc::ptr_eq(self.owner(), &context.handles.lifecycle)
                && std::sync::Arc::ptr_eq(
                    &self.resources.handles.provider_operations,
                    &context.handles.provider_operations
                )
                && std::sync::Arc::ptr_eq(
                    &self.resources.handles.provider_sessions,
                    &context.handles.provider_sessions
                )
                && std::sync::Arc::ptr_eq(
                    &self.resources.handles.running_runs,
                    &context.handles.running_runs
                )
                && self.resources.data_dir == context.data_dir
                && self
                    .resources
                    .credential_store
                    .shares_lock_with(&context.credential_store),
            "Original run caller belongs to another installed execution owner."
        );
        Ok(())
    }

    /// Capture ONLY after the acceptance writer has acquired its reservation.
    /// Verifies the original epochs rather than borrowing a newer equal login.
    pub(crate) async fn capture_original_in(
        &self,
        tx: &mut crate::storage::db::Transaction<'_>,
    ) -> anyhow::Result<OriginalAuthorityCapture> {
        self.verify_in_transaction(tx).await?;
        let owner_epoch = crate::storage::db::queries::runs::original_authority::owner_epoch_in(
            tx,
            self.principal.user_id(),
        )
        .await?
        .ok_or_else(|| anyhow::anyhow!("Original run principal is unavailable."))?;
        let origin = match &self.authority {
            Authority::Session { token, epoch } => OriginalAuthorityOrigin::Session {
                hash: crate::identity::token_hash(token),
                epoch: *epoch,
            },
            Authority::Device { authority, epoch } => {
                let (id, endpoint, hash) = authority.connector_grant_origin();
                OriginalAuthorityOrigin::Device {
                    id,
                    endpoint,
                    hash,
                    epoch: *epoch,
                }
            }
        };
        Ok(OriginalAuthorityCapture {
            principal: self.principal.user_id().to_owned(),
            owner_epoch,
            origin,
        })
    }
}
impl HttpDispatchGuard for AuthenticatedCaller {
    fn authorize(&self) -> Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send + '_>> {
        Box::pin(self.verify())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn actual_paired_device_epoch_denies_disable_enable_aba_and_another_runtime() {
        let root =
            std::env::temp_dir().join(format!("kanto-caller-device-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let store = crate::storage::installed::DurableStore::connect_at("sqlite::memory:", &root)
            .await
            .unwrap();
        store
            .identity()
            .create_initial_admin("owner", "owner", "fixture", 1)
            .await
            .unwrap();
        let resources = RuntimeResources::from_store(store.clone(), &root).unwrap();
        let session = store
            .identity()
            .issue_session(
                "owner",
                i64::try_from(crate::storage::unix_timestamp().unwrap()).unwrap(),
            )
            .await
            .unwrap();
        let principal = store
            .identity()
            .authenticate(
                &session.token,
                i64::try_from(crate::storage::unix_timestamp().unwrap()).unwrap(),
            )
            .await
            .unwrap()
            .unwrap();
        let machines = store.machines();
        let invite = "invite_AAAAAAAAAAAAAAAAAAAAAA";
        let device = "dev_AAAAAAAAAAAAAAAAAAAAAA";
        let endpoint = "a".repeat(64);
        machines
            .create_pairing_invitation(
                &principal,
                invite,
                &crate::machines::secret_hash(&[1; 32]),
                100,
                10,
            )
            .await
            .unwrap();
        machines
            .pair_device(
                invite,
                &[1; 32],
                &endpoint,
                device,
                "Fixture phone",
                &[3; 32],
                11,
            )
            .await
            .unwrap();
        let authority = machines
            .authenticate_device_authority(&endpoint, device, &[3; 32], 12)
            .await
            .unwrap();
        let caller = AuthenticatedCaller::from_device(resources.clone(), authority.clone())
            .await
            .unwrap();
        machines::fixture_device_enabled(&store.database, device, false).await;
        machines::fixture_device_enabled(&store.database, device, true).await;
        authority.revalidate().await.unwrap(); // Equal current bytes, but epoch differs.
        assert!(caller.verify().await.is_err());
        let other_root = std::env::temp_dir().join(format!(
            "kanto-caller-device-other-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir(&other_root).unwrap();
        let other_store =
            crate::storage::installed::DurableStore::connect_at("sqlite::memory:", &other_root)
                .await
                .unwrap();
        other_store
            .identity()
            .create_initial_admin("owner", "owner", "fixture", 1)
            .await
            .unwrap();
        let other = RuntimeResources::from_store(other_store, &other_root).unwrap();
        assert!(AuthenticatedCaller::from_device(other, authority)
            .await
            .is_err());
        std::fs::remove_dir_all(other_root).unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn owner_disable_enable_aba_does_not_revive_a_captured_session() {
        let root =
            std::env::temp_dir().join(format!("kanto-caller-owner-aba-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let store = crate::storage::installed::DurableStore::connect_at("sqlite::memory:", &root)
            .await
            .unwrap();
        store
            .identity()
            .create_initial_admin("owner", "owner", "fixture", 1)
            .await
            .unwrap();
        let resources = RuntimeResources::from_store(store.clone(), &root).unwrap();
        let session = store
            .identity()
            .issue_session(
                "owner",
                i64::try_from(crate::storage::unix_timestamp().unwrap()).unwrap(),
            )
            .await
            .unwrap();
        let caller = AuthenticatedCaller::from_session(resources.clone(), session.token)
            .await
            .unwrap();
        assert!(caller.runtime_matches(&resources));
        queries::fixture_admin_enabled(&store.database, "owner", false).await;
        queries::fixture_admin_enabled(&store.database, "owner", true).await;
        assert!(
            caller.verify().await.is_err(),
            "equal final role/enablement is not the captured owner epoch"
        );
        std::fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn original_session_revocation_new_login_and_runtime_stop_do_not_revive_caller() {
        let root =
            std::env::temp_dir().join(format!("kanto-caller-caller-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let store = crate::storage::installed::DurableStore::connect_at("sqlite::memory:", &root)
            .await
            .unwrap();
        store
            .identity()
            .create_initial_admin("owner", "owner", "fixture", 1)
            .await
            .unwrap();
        let resources = RuntimeResources::from_store(store.clone(), &root).unwrap();
        let now = i64::try_from(crate::storage::unix_timestamp().unwrap()).unwrap();
        let session = store.identity().issue_session("owner", now).await.unwrap();
        let caller = AuthenticatedCaller::from_session(resources.clone(), session.token.clone())
            .await
            .unwrap();
        caller.verify().await.unwrap();
        store
            .identity()
            .revoke_session(&session.token)
            .await
            .unwrap();
        let second = store.identity().issue_session("owner", now).await.unwrap();
        let fresh = AuthenticatedCaller::from_session(resources.clone(), second.token)
            .await
            .unwrap();
        assert!(caller.verify().await.is_err());
        fresh.verify().await.unwrap();
        resources.handles.lifecycle.request_stop();
        assert!(fresh.verify().await.is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}

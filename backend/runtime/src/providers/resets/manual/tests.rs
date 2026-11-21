use super::*;
use crate::{credentials::service::WriteProof, resources::RuntimeResources};

#[tokio::test]
async fn revoked_caller_is_refused_before_any_reset_is_claimed() {
    let root = std::env::temp_dir().join(format!("kanto-reset-caller-{}", uuid::Uuid::new_v4()));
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
    let now = crate::providers::usage_reporting::now();
    let session = store.identity().issue_session("owner", now).await.unwrap();
    let caller = AuthenticatedCaller::from_session(resources.clone(), session.token.clone())
        .await
        .unwrap();
    store
        .identity()
        .revoke_session(&session.token)
        .await
        .unwrap();
    let request = RedeemReset {
        provider_id: "openai".into(),
        account_id: "account-a".into(),
        operation_id: "revoked".into(),
        expected_quota_revision: 1,
    };
    // Neither the redeem nor the refresh may reach the bridge or the claim with a revoked session.
    assert!(redeem(&caller, request).await.is_err());
    assert!(refresh_quota(&caller, "openai", "account-a").await.is_err());
    assert!(ResetOwner::new(store.database.clone())
        .inspect("owner", "revoked")
        .await
        .unwrap()
        .is_none());
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn revoked_session_is_refused_inside_the_writer() {
    let root = std::env::temp_dir().join(format!("kanto-reset-writer-{}", uuid::Uuid::new_v4()));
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
    let now = crate::providers::usage_reporting::now();
    let session = store.identity().issue_session("owner", now).await.unwrap();
    let caller = AuthenticatedCaller::from_session(resources.clone(), session.token.clone())
        .await
        .unwrap();
    store
        .identity()
        .revoke_session(&session.token)
        .await
        .unwrap();
    let fresh_session = store.identity().issue_session("owner", now).await.unwrap();
    let fresh = AuthenticatedCaller::from_session(resources.clone(), fresh_session.token.clone())
        .await
        .unwrap();
    // The writer's own transaction refuses the revoked proof and accepts the live one.
    let mut tx = store.database.write_transaction().await.unwrap();
    assert!(ResetProof::Manual(caller)
        .verify_in_transaction(&mut tx)
        .await
        .is_err());
    tx.rollback().await.unwrap();
    let mut tx = store.database.write_transaction().await.unwrap();
    assert!(ResetProof::Manual(fresh)
        .verify_in_transaction(&mut tx)
        .await
        .is_ok());
    tx.rollback().await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

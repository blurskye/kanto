//! Ported preservation coverage for the hardened, revisioned infrastructure owner.
use super::*;
use crate::resources::{RuntimeResourceScope, RuntimeResources};
use kanto_runtime::{
    identity::Principal,
    storage::{
        installed::DurableStore,
        maintenance::{Maintenance, MaintenanceRoots},
    },
};

fn request(path: &str) -> SaveInfrastructureRequest {
    SaveInfrastructureRequest {
        expected_revision: 1,
        storage_kind: "embedded".into(),
        storage_path: path.into(),
        vector_kind: "edge".into(),
    }
}
async fn fixture() -> (RuntimeResources, std::path::PathBuf, Maintenance, Principal) {
    let root = std::env::temp_dir().join(format!(
        "kanto-infrastructure-preservation-{:032x}",
        rand::random::<u128>()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let store = DurableStore::connect("sqlite::memory:").await.unwrap();
    store
        .identity()
        .create_initial_admin("owner", "owner", "opaque-test-hash", 1)
        .await
        .unwrap();
    let session = store.identity().issue_session("owner", 2).await.unwrap();
    let principal = store
        .identity()
        .authenticate(&session.token, 2)
        .await
        .unwrap()
        .unwrap();
    let owner = Maintenance::new(
        store.database.clone(),
        MaintenanceRoots {
            local_files: root.join("blobs"),
            data_dir: root.clone(),
        },
    );
    let resources = RuntimeResources::from_store(store, &root).unwrap();
    (resources, root, owner, principal)
}
#[test]
fn rejects_external_or_malformed_storage_and_caller_authority_fields() {
    assert!(validate(&request("/fixture/blobs")).is_ok());
    for kind in ["s3", "garbage"] {
        let mut r = request("/fixture/blobs");
        r.storage_kind = kind.into();
        assert!(validate(&r).is_err());
    }
    let mut r = request("/fixture/blobs");
    r.vector_kind = "hosted".into();
    assert!(validate(&r).is_err());
    let mut r = request("/fixture/blobs");
    r.expected_revision = 0;
    assert!(validate(&r).is_err());
    let mut value = serde_json::to_value(request("/fixture/blobs")).unwrap();
    for (key, extra) in [
        ("database_kind", serde_json::json!("postgres")),
        (
            "database_url",
            serde_json::json!("postgresql://reader:secret@example.test/kanto"),
        ),
        ("s3_bucket", serde_json::json!("legacy")),
        ("qdrant_url", serde_json::json!("https://example.test")),
        ("qdrant_collection_prefix", serde_json::json!("legacy")),
        ("qdrant_api_key", serde_json::json!("fixture-secret")),
        ("principal", serde_json::json!("owner")),
    ] {
        value[key] = extra;
        assert!(serde_json::from_value::<SaveInfrastructureRequest>(value.clone()).is_err());
        value.as_object_mut().unwrap().remove(key);
    }
}

//! Authenticated registered requests; fixture SQL never enters production ingress.
use super::*;
use crate::{auth::http::HttpState, host, resources::RuntimeResources};
use dioxus::server::axum::{
    body::Body,
    http::{Request, StatusCode},
};
use kanto_contracts::{
    conversations::sessions::ChatRuntimeSelection, providers::ThinkingVariant,
    runs::access::AccessScope,
};
use kanto_runtime::storage::installed::DurableStore;
use serde_json::json;
use tower::ServiceExt;

struct Root(std::path::PathBuf);
impl Drop for Root {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn request(token: Option<&str>, body: serde_json::Value) -> Request<Body> {
    let mut builder = Request::builder()
        .method("POST")
        .uri("/api/conversations/access")
        .header("host", "access.test")
        .header("content-type", "application/json");
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    builder.body(Body::from(body.to_string())).unwrap()
}

#[tokio::test]
async fn access_requests_preserve_model_agent_effort_and_reject_foreign_revoked_or_forged_choices()
{
    let root =
        Root(std::env::temp_dir().join(format!("kanto-access-ingress-{}", uuid::Uuid::new_v4())));
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir(&root.0).unwrap();
    std::fs::set_permissions(&root.0, std::fs::Permissions::from_mode(0o700)).unwrap();
    let store = DurableStore::connect("sqlite::memory:").await.unwrap();
    store.migrate().await.unwrap();
    store
        .identity()
        .create_initial_admin("owner", "Owner", "unused-fixture-hash", 1)
        .await
        .unwrap();
    let pool = store.database.sqlite_pool().unwrap();
    sqlx::query("insert into users(id,username,role,enabled,created_at,updated_at) values('other','other','admin',true,1,1),('member','member','member',true,1,1)").execute(pool).await.unwrap();
    sqlx::query("insert into bots(id,principal_id,name,icon,agent_id,created_at) values('owned-bot','owner','Bot','B','agent',1)").execute(pool).await.unwrap();
    let chat_id = store.create_chat("Owned chat").await.unwrap();
    let fresh = store.create_chat("No saved runtime").await.unwrap();
    sqlx::query("insert into chat_bots(chat_id,bot_id,position) values($1,'owned-bot',0)")
        .bind(chat_id)
        .execute(pool)
        .await
        .unwrap();
    let mut selection = ChatRuntimeSelection {
        chat_id,
        model_selection: None,
        agent_id: "selected-agent".into(),
        provider_id: "fixture-provider".into(),
        model_id: "selected-model".into(),
        thinking_variant: ThinkingVariant::High,
        access_scope: None,
        worktree: None,
    };
    kanto_runtime::conversations::service::save_chat_runtime(&store.database, &selection)
        .await
        .unwrap();
    let now = crate::auth::http::now().unwrap();
    let owner = store.identity().issue_session("owner", now).await.unwrap();
    let other = store.identity().issue_session("other", now).await.unwrap();
    let member = store.identity().issue_session("member", now).await.unwrap();
    let resources =
        RuntimeResources::from_store(store.clone(), &root.0.join("installation")).unwrap();
    let state = HttpState::new(&store, resources.data_dir.clone(), "https://access.test").unwrap();
    let app = host::router(host::headless_frontend(), resources, state);
    let body =
        json!({"request": ChatAccessChoice { chat_id, access_scope: AccessScope::ReadOnly }});
    assert_eq!(
        app.clone()
            .oneshot(request(None, body.clone()))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        app.clone()
            .oneshot(request(Some(&member.token), body.clone()))
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert!(!app
        .clone()
        .oneshot(request(Some(&other.token), body.clone()))
        .await
        .unwrap()
        .status()
        .is_success());
    assert_eq!(
        app.clone()
            .oneshot(request(Some(&owner.token), body.clone()))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let saved = kanto_runtime::conversations::service::load_chat_runtime(&store.database, chat_id)
        .await
        .unwrap()
        .unwrap();
    selection.access_scope = Some(AccessScope::ReadOnly);
    assert_eq!(saved, selection, "only access_scope changed");
    for forged in [
        json!({"request": {"chat_id": chat_id, "access_scope": "full_access", "principal": "owner"}}),
        json!({"request": {"chat_id": chat_id, "access_scope": "full_access", "model_id": "stale-model"}}),
        json!({"request": {"chat_id": chat_id, "access_scope": "admin"}}),
        json!({"request": {"chat_id": chat_id}}),
        json!({"request": {"chat_id": 0, "access_scope": "read_only"}}),
        json!({"request": {"chat_id": fresh, "access_scope": "read_only"}}),
    ] {
        assert!(!app
            .clone()
            .oneshot(request(Some(&owner.token), forged))
            .await
            .unwrap()
            .status()
            .is_success());
    }
    assert!(
        kanto_runtime::conversations::service::load_chat_runtime(&store.database, fresh)
            .await
            .unwrap()
            .is_none()
    );
    store.identity().revoke_session(&owner.token).await.unwrap();
    assert_eq!(
        app.clone()
            .oneshot(request(Some(&owner.token), body.clone()))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let renewed = store.identity().issue_session("owner", now).await.unwrap();
    sqlx::query("update users set enabled=false where id='owner'")
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(
        app.oneshot(request(Some(&renewed.token), body))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        kanto_runtime::conversations::service::load_chat_runtime(&store.database, chat_id)
            .await
            .unwrap()
            .unwrap(),
        saved
    );
}

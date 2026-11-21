use super::*;
use crate::{auth::http::HttpState, host, resources::RuntimeResources};
use dioxus::server::axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
};
use kanto_runtime::storage::installed::DurableStore;
use serde_json::{json, Value};
use tower::ServiceExt;

fn request(route: &str, token: Option<&str>, body: Value) -> Request<Body> {
    let mut builder = Request::builder()
        .method("POST")
        .uri(route)
        .header("host", "jobs.test")
        .header("content-type", "application/json");
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    builder.body(Body::from(body.to_string())).unwrap()
}

async fn send(
    app: &dioxus::server::axum::Router,
    route: &str,
    token: Option<&str>,
    body: Value,
) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(request(route, token, body))
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 128 * 1024).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn background_jobs_http_each_principal_lists_and_stops_only_its_own_commands() {
    let root = std::env::temp_dir().join(format!("kanto-jobs-http-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    let store = DurableStore::connect("sqlite::memory:").await.unwrap();
    store.migrate().await.unwrap();
    store
        .identity()
        .create_initial_admin("owner", "Owner", "fixture-hash", 1)
        .await
        .unwrap();
    let pool = store.database.sqlite_pool().unwrap();
    sqlx::query("insert into users(id,username,role,enabled,created_at,updated_at) values('other','other','admin',true,1,1)")
        .execute(pool)
        .await
        .unwrap();
    let chat = store.create_chat("Commands").await.unwrap();
    let other_chat = store.create_chat("Other chat").await.unwrap();
    // Two admins take turns in one chat. Each command belongs to the principal
    // whose run started it.
    for (run, principal) in [("owner-run", "owner"), ("other-run", "other")] {
        sqlx::query("insert into agent_runs(id,chat_id,request_json,status,lifecycle_status,phase) values($1,$2,$3,'completed','completed','completed')")
            .bind(run)
            .bind(chat)
            .bind(json!({"execution_principal": principal}).to_string())
            .execute(pool)
            .await
            .unwrap();
    }
    for (job, run, principal, output) in [
        ("job-owner", "owner-run", "owner", "owner output\n"),
        ("job-other", "other-run", "other", "other output\n"),
    ] {
        let path = root.join(format!("{job}.log"));
        std::fs::write(&path, output).unwrap();
        sqlx::query("insert into background_jobs(id,chat_id,started_by_run_id,principal,command,cwd,notify,status,exit_code,started_at,ended_at,output_path) values($1,$2,$3,$4,'echo hello','.','exit','exited',0,1,2,$5)")
            .bind(job)
            .bind(chat)
            .bind(run)
            .bind(principal)
            .bind(path.to_string_lossy().as_ref())
            .execute(pool)
            .await
            .unwrap();
    }
    let now = crate::auth::http::now().unwrap();
    let owner = store.identity().issue_session("owner", now).await.unwrap();
    let other = store.identity().issue_session("other", now).await.unwrap();
    let resources =
        RuntimeResources::from_store(store.clone(), &root.join("installation")).unwrap();
    let state = HttpState::new(&store, resources.data_dir.clone(), "https://jobs.test").unwrap();
    let app = host::router(host::headless_frontend(), resources, state);

    for (token, own, foreign, own_output) in [
        (&owner.token, "job-owner", "job-other", "owner output\n"),
        (&other.token, "job-other", "job-owner", "other output\n"),
    ] {
        let token = Some(token.as_str());
        let (status, body) = send(
            &app,
            "/api/conversations/jobs",
            token,
            json!({"chat_id":chat}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let jobs: Vec<BackgroundJob> = serde_json::from_value(body).unwrap();
        assert_eq!(
            jobs.iter().map(|job| job.id.as_str()).collect::<Vec<_>>(),
            [own]
        );

        let (status, _) = send(
            &app,
            "/api/conversations/jobs/stop",
            token,
            json!({"chat_id":chat,"job_id":foreign}),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "another admin's command is refused"
        );
        let (status, body) = send(
            &app,
            "/api/conversations/jobs/stop",
            token,
            json!({"chat_id":chat,"job_id":own}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let result: JobOutput = serde_json::from_value(body).unwrap();
        assert_eq!(result.status, "exited");
        assert_eq!(result.exit_code, Some(0));
        assert_eq!(result.output, own_output);
    }

    let (status, _) = send(
        &app,
        "/api/conversations/jobs/stop",
        Some(&owner.token),
        json!({"chat_id":other_chat,"job_id":"job-owner"}),
    )
    .await;
    assert!(
        !status.is_success(),
        "a command is not reachable from another chat"
    );
    let (status, _) = send(
        &app,
        "/api/conversations/jobs",
        None,
        json!({"chat_id":chat}),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    store.identity().revoke_session(&owner.token).await.unwrap();
    let (status, _) = send(
        &app,
        "/api/conversations/jobs",
        Some(&owner.token),
        json!({"chat_id":chat}),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    std::fs::remove_dir_all(root).unwrap();
}

//! Protocol checks over a real private Unix socket; not a backend lifecycle fixture.
use super::*;
use dioxus::server::axum::{http::HeaderMap, routing::post, Json, Router};
use std::{
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    sync::atomic::{AtomicBool, Ordering},
};
#[test]
fn definitive_identity_rejections_allow_correction_but_transport_failures_are_uncertain() {
    for code in [400, 401, 403, 409, 422, 429] {
        let error =
            require_identity_success(reqwest::StatusCode::from_u16(code).unwrap()).unwrap_err();
        assert_eq!(
            error.downcast_ref::<AuthenticationRejected>().unwrap().0,
            code
        );
    }
    for code in [408, 500, 503] {
        let error =
            require_identity_success(reqwest::StatusCode::from_u16(code).unwrap()).unwrap_err();
        assert!(error.downcast_ref::<AuthenticationRejected>().is_none());
    }
    assert!(require_identity_success(reqwest::StatusCode::OK).is_ok());
}

#[test]
fn configured_port_is_explicit_and_invalid_values_never_fall_back() {
    const CHILD: &str = "KANTO_LOCAL_PORT_EXPECTED";
    if let Ok(expected) = std::env::var(CHILD) {
        let installation = LocalInstallation::default_installation();
        if expected == "error" {
            assert!(installation.is_err());
            assert!(!default_data_dir().unwrap().exists());
        } else {
            assert_eq!(installation.unwrap().origin(), expected);
        }
        return;
    }
    let root =
        std::env::temp_dir().join(format!("kanto-local-port-{:032x}", rand::random::<u128>()));
    for (index, (configured, expected)) in [
        (None, "http://localhost:8192"),
        (Some("18192"), "http://localhost:18192"),
        (Some("0"), "error"),
        (Some("65536"), "error"),
        (Some("invalid"), "error"),
        (Some(""), "error"),
    ]
    .into_iter()
    .enumerate()
    {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "local::tests::configured_port_is_explicit_and_invalid_values_never_fall_back",
                "--nocapture",
            ])
            .env(CHILD, expected)
            .env("KANTO_DATA_DIR", root.join(index.to_string()))
            .env_remove("KANTO_DAEMON_PORT");
        if let Some(port) = configured {
            command.env("KANTO_DAEMON_PORT", port);
        }
        let result = command.output().unwrap();
        assert!(
            result.status.success(),
            "configured port {configured:?}: {}{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
    }
    std::fs::remove_dir_all(root).unwrap();
}
#[tokio::test]
async fn incompatible_private_daemon_is_rejected_before_session_disclosure() {
    for mismatch in ["old_version", "future_version", "installation", "port"] {
        let path = std::env::temp_dir().join(format!(
            "kanto-local-protocol-{:032x}",
            rand::random::<u128>()
        ));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .unwrap();
        let installation = LocalInstallation::open(&path, DEFAULT_PORT).unwrap();
        let directory = &installation.directory;
        let lock = directory.file("daemon.lock", true).unwrap();
        lock.try_lock().unwrap();
        let id = directory.identity().unwrap();
        directory
            .write(
                "native-session.json",
                &serde_json::to_vec(&SavedSession {
                    installation_id: id.clone(),
                    user_id: "fixture".into(),
                    token: "never-disclose-this-fixture-token".into(),
                })
                .unwrap(),
            )
            .unwrap();
        let socket = tokio::net::UnixListener::bind(directory.socket_path()).unwrap();
        std::fs::set_permissions(
            directory.socket_path(),
            std::fs::Permissions::from_mode(0o600),
        )
        .unwrap();
        let leaked = Arc::new(AtomicBool::new(false));
        let seen = leaked.clone();
        let ready = DaemonReady {
            api_version: match mismatch {
                "old_version" => 1,
                "future_version" => API_VERSION + 1,
                _ => API_VERSION,
            },
            installation_id: if mismatch == "installation" {
                "other-installation".into()
            } else {
                id
            },
            instance_id: "fixture-instance".into(),
            origin: if mismatch == "port" {
                format!("http://localhost:{}", DEFAULT_PORT + 1)
            } else {
                installation.origin()
            },
            setup_required: false,
        };
        let app = Router::new().route(
            "/api/daemon/ready",
            post(move |headers: HeaderMap| {
                seen.store(headers.contains_key("authorization"), Ordering::SeqCst);
                let ready = ready.clone();
                async { Json(ready) }
            }),
        );
        let server = tokio::spawn(async move {
            axum::serve(socket, app).await.unwrap();
        });
        assert!(installation.connect().await.is_err());
        assert!(!leaked.load(Ordering::SeqCst));
        server.abort();
        let _ = server.await;
        std::fs::remove_dir_all(path).unwrap();
    }
}

#[tokio::test]
async fn access_protocol_exact_attach_and_post_attach_downgrade_fail_closed() {
    use crate::connection::{ClientError, RunSubmissionConnection};
    use crate::tasks::TaskConnection;
    use axum::response::IntoResponse;
    use kanto_contracts::{daemon::admission, runs::AgentChatIntent, tasks::SubmitTask};
    use serde_json::json;
    use std::sync::Mutex;

    let path = std::env::temp_dir().join(format!(
        "kanto-local-access-{:032x}",
        rand::random::<u128>()
    ));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&path)
        .unwrap();
    let installation = LocalInstallation::open(&path, DEFAULT_PORT).unwrap();
    let directory = &installation.directory;
    let id = directory.identity().unwrap();
    directory
        .write(
            "native-session.json",
            &serde_json::to_vec(&SavedSession {
                installation_id: id.clone(),
                user_id: "fixture".into(),
                token: "fixture-token".into(),
            })
            .unwrap(),
        )
        .unwrap();
    let socket = tokio::net::UnixListener::bind(directory.socket_path()).unwrap();
    std::fs::set_permissions(
        directory.socket_path(),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    let old = Arc::new(AtomicBool::new(false));
    let ready_old = old.clone();
    let ready = DaemonReady {
        api_version: API_VERSION,
        installation_id: id.clone(),
        instance_id: "fixture-instance".into(),
        origin: installation.origin(),
        setup_required: false,
    };
    let calls = Arc::new(Mutex::new(Vec::<String>::new()));
    let legacy_runs = calls.clone();
    let legacy_tasks = calls.clone();
    let new_runs = calls.clone();
    let new_tasks = calls.clone();
    let run_old = old.clone();
    let task_old = old.clone();
    let router = Router::new()
        .route("/api/daemon/ready", post(move || {
            let mut ready = ready.clone();
            if ready_old.load(Ordering::SeqCst) { ready.api_version = 1; }
            async { Json(ready) }
        }))
        .route("/api/auth/status", post(move |headers: HeaderMap| {
            assert_eq!(headers["authorization"], "Bearer fixture-token");
            let id = id.clone();
            async move { Json(json!({"setup_required":false,"authenticated":true,"runtime_id":id,"principal_id":"fixture","username":"Fixture","binding":{"runtime_id":id,"principal_id":"fixture","session_id":"ab".repeat(32)}})) }
        }))
        .route("/api/agent/run/start", post(move || {
            legacy_runs.lock().unwrap().push("/api/agent/run/start".into());
            async { Json(json!({"run_id":"legacy-run","chat_id":7,"title":"Broader execution"})) }
        }))
        .route("/api/tasks/submit", post(move || {
            legacy_tasks.lock().unwrap().push("/api/tasks/submit".into());
            async { Json(json!({"task_id":1,"run_id":"legacy-task","chat_id":8})) }
        }))
        .route(admission::START_RUN, post(move || {
            new_runs.lock().unwrap().push(admission::START_RUN.into());
            let old = run_old.load(Ordering::SeqCst);
            async move {
                if old { axum::http::StatusCode::NOT_FOUND.into_response() }
                else { Json(json!({"run_id":"v2-run","chat_id":7,"title":"Captured"})).into_response() }
            }
        }))
        .route(admission::SUBMIT_TASK, post(move || {
            new_tasks.lock().unwrap().push(admission::SUBMIT_TASK.into());
            let old = task_old.load(Ordering::SeqCst);
            async move {
                if old { axum::http::StatusCode::NOT_FOUND.into_response() }
                else { Json(json!({"task_id":1,"run_id":"v2-task","chat_id":8})).into_response() }
            }
        }));
    let server = tokio::spawn(async move {
        axum::serve(socket, router).await.unwrap();
    });
    let daemon = installation.connect().await.unwrap();
    assert_eq!(daemon.ready.api_version, API_VERSION);
    assert_eq!(API_VERSION, 2);
    let (_, connection) = daemon.connection().await.unwrap();
    let input: AgentChatIntent = serde_json::from_value(
        json!({"chat_id":7,"prompt":"inspect","access_scope":"read_only","mode":"build"}),
    )
    .unwrap();
    let task: SubmitTask = serde_json::from_value(json!({"operation_id":"captured-operation","request":input,"acceptance_criteria":["Exact captured evidence"],"limits":{"model_attempts":1,"tool_calls":0,"parallel_workers":0,"elapsed_seconds":60}})).unwrap();
    // Current version is accepted, but the captured connection does not assume
    // a readiness probe remains true when the daemon is later downgraded.
    old.store(true, Ordering::SeqCst);
    assert!(installation.connect().await.is_err());
    assert_eq!(
        connection.start_run(input).await,
        Err(ClientError::Incompatible)
    );
    assert_eq!(
        connection.submit_task(task).await,
        Err(ClientError::Incompatible)
    );
    assert_eq!(
        *calls.lock().unwrap(),
        vec![admission::START_RUN, admission::SUBMIT_TASK],
        "ZERO legacy executions, exactly one request for each admission"
    );
    server.abort();
    let _ = server.await;
    std::fs::remove_dir_all(path).unwrap();
}

#[tokio::test]
async fn failed_start_names_the_last_useful_log_line_and_the_log() {
    let path =
        std::env::temp_dir().join(format!("kanto-local-start-{:032x}", rand::random::<u128>()));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&path)
        .unwrap();
    // A free port of this test's own; the default port is never touched here.
    let port = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let installation = LocalInstallation::open(&path, port).unwrap();
    let executable = path.join("refusing-daemon");
    std::fs::write(
        &executable,
        "#!/bin/sh\necho '      ▀▀▄ █▄█' >&2\necho 'Error: fixture refused to start' >&2\nexit 1\n",
    )
    .unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
    let error = installation
        .ensure_running(&executable)
        .await
        .err()
        .expect("a daemon that exits 1 must not count as started");
    let log = path.join("daemon.log");
    assert_eq!(
        error.to_string(),
        format!(
            "Kanto daemon failed to start: Error: fixture refused to start\n{}",
            log.display()
        )
    );
    std::fs::remove_dir_all(path).unwrap();
}

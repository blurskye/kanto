//! Real registered HTTP ingress, isolated SQL, no live provider requests.
use super::*;
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Extension,
};
use kanto_runtime::identity::Principal;
use kanto_runtime::storage::installed::DurableStore;
use tower::ServiceExt;

#[cfg(target_os = "linux")]
mod access_protocol;
mod assets;
mod client_ingress;
mod configuration;
mod development_proxy;
#[cfg(feature = "iroh")]
mod device_profile;
#[cfg(target_os = "linux")]
mod harness_mcp;
mod mcp_settings;
mod skills;

async fn app() -> (crate::test_directory::TestDirectory, DurableStore, Router) {
    app_with_assets(Router::new().route("/assets/public.css", get(|| async { "body{}" }))).await
}

async fn app_with_assets(
    assets: Router,
) -> (crate::test_directory::TestDirectory, DurableStore, Router) {
    let store = DurableStore::connect("sqlite::memory:").await.unwrap();
    let hash = store
        .identity()
        .hash_password("long test password")
        .await
        .unwrap();
    store
        .identity()
        .create_initial_admin("owner", "owner", &hash, 1)
        .await
        .unwrap();
    let root = crate::test_directory::TestDirectory::new("kanto-http");
    let resources = RuntimeResources::from_store(store.clone(), &root).unwrap();
    let state = HttpState::new(&store, root.to_path_buf(), "https://kanto.test").unwrap();
    let mut frontend = headless_frontend();
    frontend.assets = assets;
    frontend.application = frontend
        .application
        .route(
            "/api/test/principal",
            get(|Extension(principal): Extension<Principal>| async move {
                principal.user_id().to_owned()
            }),
        )
        .fallback(|| async { "private SSR document" });
    (root, store.clone(), router(frontend, resources, state))
}

fn request(path: &str, method: &str, token: Option<&str>, body: &str) -> Request<Body> {
    let mut request = Request::builder()
        .uri(path)
        .method(method)
        .header("host", "kanto.test")
        .header("content-type", "application/json");
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    request.body(Body::from(body.to_owned())).unwrap()
}

#[tokio::test]
async fn password_write_rechecks_the_session_after_reading_a_delayed_body() {
    for first in [false, true] {
        let (_root, store, app) = app().await;
        if first {
            sqlx::query("delete from password_credentials")
                .execute(store.database.sqlite_pool().unwrap())
                .await
                .unwrap();
        }
        let now = crate::auth::http::now().unwrap();
        let token = store
            .identity()
            .issue_session("owner", now)
            .await
            .unwrap()
            .token;
        let other = store.identity().issue_session("owner", now).await.unwrap();
        let (reading, started) = tokio::sync::oneshot::channel();
        let (send, receive) = tokio::sync::oneshot::channel::<String>();
        let body = Body::from_stream(futures_util::stream::once(async move {
            let _ = reading.send(());
            Ok::<_, std::io::Error>(receive.await.unwrap())
        }));
        let mut req = request("/api/auth/password", "POST", Some(&token), "");
        *req.body_mut() = body;
        let pending = tokio::spawn(app.oneshot(req));
        started.await.unwrap();
        store.identity().revoke_session(&token).await.unwrap();
        send.send(serde_json::json!({"password":"revoked chosen password","current_password":"long test password"}).to_string()).unwrap();
        assert!(!pending.await.unwrap().unwrap().status().is_success());
        assert!(store
            .identity()
            .authenticate(&other.token, now)
            .await
            .unwrap()
            .is_some());
        assert_eq!(
            store.identity().has_password("owner").await.unwrap(),
            !first
        );
        assert!(store
            .identity()
            .login("owner", "revoked chosen password", now)
            .await
            .is_err());
        if !first {
            assert!(store
                .identity()
                .login("owner", "long test password", now)
                .await
                .is_ok());
        }
    }
}

#[tokio::test]
async fn configured_owner_does_not_authenticate_any_http_route() {
    let (_root, _, app) = app().await;
    for path in [
        "/v1/models",
        "/v1beta/models",
        "/api/provider/accounts/list",
        "/api/conversations/goal",
        "/api/agent/context/inspect",
        "/api/memory/settings",
        "/api/setup/complete",
        "/api/provider/oauth/status",
        "/api/test/principal",
    ] {
        let response = app
            .clone()
            .oneshot(request(path, "POST", None, "{}"))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
    }
    for path in ["/", "/anything"] {
        let response = app
            .clone()
            .oneshot(request(path, "GET", None, ""))
            .await
            .unwrap();
        assert!(
            response.status().is_redirection(),
            "{path} must not bypass SSR auth by omitting Accept"
        );
        assert_eq!(response.headers()["location"], "/enter");
    }
    for path in ["/assets/not-registered", "/wasm/not-registered.js"] {
        assert_eq!(
            app.clone()
                .oneshot(request(path, "GET", None, ""))
                .await
                .unwrap()
                .status(),
            StatusCode::NOT_FOUND
        );
    }
    let response = app
        .oneshot(request("/assets/public.css", "GET", None, ""))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn provider_accounts_oauth_start_round_trips_a_bound_attempt() {
    use kanto_client::{
        in_process::{InProcessBody, InProcessConnection},
        providers::ProviderAccountsConnection,
    };
    use kanto_contracts::{
        events::{AppEvent, ChangeDomain},
        providers::accounts::{OAuthFlow, OAuthStartIntent, OAuthTarget},
    };
    use kanto_runtime::storage::{db::queries::providers, installed::ProviderAccount};

    let (_root, store, app) = app().await;
    let now = crate::auth::http::now().unwrap();
    let token = store
        .identity()
        .issue_session("owner", now)
        .await
        .unwrap()
        .token;
    providers::reserve_account(
        &store.database,
        "owner",
        &ProviderAccount {
            id: "original".into(),
            provider_id: "google".into(),
            method: "gemini_signin".into(),
            region: String::new(),
            label: "Fixture".into(),
            enabled: true,
            credential_present: false,
        },
        now,
    )
    .await
    .unwrap();

    let client = InProcessConnection::from_dispatch(move |path, body, _| {
        let router = app.clone();
        let req = request(path, "POST", Some(&token), &body.to_string());
        Box::pin(async move {
            let res = router.oneshot(req).await.unwrap();
            let status = res.status();
            let bytes = to_bytes(res.into_body(), 256 * 1024).await.unwrap();
            if status.is_success() {
                Ok(InProcessBody::from_bytes(bytes.to_vec()))
            } else {
                Err(kanto_client::service::refusal_from_bytes(
                    status.as_u16(),
                    &bytes,
                ))
            }
        })
    });
    let mut events = store.database.signals().subscribe();
    // Gemini's browser start only opens an ephemeral loopback listener; no
    // request goes to the provider without an approved callback.
    let ack = client
        .start_provider_oauth(OAuthStartIntent {
            provider_id: "google".into(),
            method: "gemini_signin".into(),
            attempt_id: "retained".into(),
            flow: OAuthFlow::Browser,
            target: Some(OAuthTarget {
                account_id: "original".into(),
                expected_revision: 0,
            }),
        })
        .await
        .unwrap();
    assert_eq!(ack.id, "retained");
    assert_eq!(ack.account_id.as_deref(), Some("original"));
    assert_eq!(ack.status, "browser_authorization_required");
    let committed = events.try_recv().unwrap();
    assert_eq!(committed.principal, "owner");
    assert_eq!(
        committed.event,
        AppEvent::DataChanged {
            domain: ChangeDomain::Accounts
        }
    );
}

#[tokio::test]
async fn account_status_exposes_username_only_to_the_authenticated_session() {
    let (_root, store, app) = app().await;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let session = store.identity().issue_session("owner", now).await.unwrap();
    for token in [None, Some(session.token.as_str())] {
        let response = app
            .clone()
            .oneshot(request("/api/auth/status", "POST", token, "{}"))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let status: kanto_contracts::identity::AuthStatus =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(status.authenticated, token.is_some());
        assert_eq!(status.username.as_deref(), token.map(|_| "owner"));
        assert_eq!(status.principal_id.as_deref(), token.map(|_| "owner"));
    }
}

// Registered infrastructure routes save local storage settings, reject
// crafted external database or object-storage selections, and keep recorded
// values untouched unless a real local save is requested.

// A revoked cookie with matching caller expectations must not keep private
// authority, while public status still reports the current truth.
#[tokio::test]
async fn revoked_cookie_expectations_report_public_status_and_reject_private_calls() {
    let (_root, store, app) = app().await;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let session = store.identity().issue_session("owner", now).await.unwrap();
    let response = app
        .clone()
        .oneshot(request(
            "/api/auth/status",
            "POST",
            Some(&session.token),
            "{}",
        ))
        .await
        .unwrap();
    let status: kanto_contracts::identity::AuthStatus =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    let binding = status
        .binding
        .expect("an authenticated status exposes the binding");
    store
        .identity()
        .revoke_session(&session.token)
        .await
        .unwrap();
    let public = app
        .clone()
        .oneshot(stale_cookie_request(
            "/api/auth/status",
            &session.token,
            &binding,
        ))
        .await
        .unwrap();
    assert_eq!(public.status(), StatusCode::OK);
    let status: kanto_contracts::identity::AuthStatus =
        serde_json::from_slice(&to_bytes(public.into_body(), 4096).await.unwrap()).unwrap();
    assert!(!status.authenticated);
    assert!(status.binding.is_none());
    let private = app
        .oneshot(stale_cookie_request(
            "/api/test/principal",
            &session.token,
            &binding,
        ))
        .await
        .unwrap();
    assert_eq!(private.status(), StatusCode::UNAUTHORIZED);
}

fn stale_cookie_request(
    path: &str,
    token: &str,
    binding: &kanto_contracts::identity::SessionBinding,
) -> Request<Body> {
    let mut request = request(path, "POST", None, "{}");
    request
        .headers_mut()
        .insert("origin", "https://kanto.test".parse().unwrap());
    request
        .headers_mut()
        .insert("cookie", format!("kanto_session={token}").parse().unwrap());
    for (name, value) in [
        ("x-kanto-runtime", binding.runtime_id.as_str()),
        ("x-kanto-principal", binding.principal_id.as_str()),
        ("x-kanto-session", binding.session_id.as_str()),
    ] {
        request.headers_mut().insert(name, value.parse().unwrap());
    }
    request
}

#[tokio::test]
async fn login_cookie_csrf_logout_and_revocation_use_real_server_functions() {
    let (_root, store, app) = app().await;
    let response = app
        .clone()
        .oneshot(request(
            "/api/auth/login",
            "POST",
            None,
            r#"{"username":"owner","password":"long test password"}"#,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let cookie = response.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .to_owned();
    for flag in [
        "kanto_session=",
        "HttpOnly",
        "SameSite=Strict",
        "Secure",
        "Path=/",
    ] {
        assert!(cookie.contains(flag), "{flag}");
    }
    let binding: kanto_contracts::identity::SessionBinding =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert!(binding.is_valid());
    assert_eq!(binding.principal_id, "owner");
    let cookie_pair = cookie.split(';').next().unwrap();
    let token = cookie_pair.split_once('=').unwrap().1;
    let response = app
        .clone()
        .oneshot(request("/api/test/principal", "GET", Some(token), ""))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(to_bytes(response.into_body(), 1024).await.unwrap(), "owner");
    let mut missing_origin = request("/api/auth/logout", "POST", None, "{}");
    missing_origin
        .headers_mut()
        .insert("cookie", cookie_pair.parse().unwrap());
    assert_eq!(
        app.clone().oneshot(missing_origin).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    let mut logout = request("/api/auth/logout", "POST", None, "{}");
    logout
        .headers_mut()
        .insert("cookie", cookie_pair.parse().unwrap());
    logout
        .headers_mut()
        .insert("origin", "https://kanto.test".parse().unwrap());
    for (name, value) in [
        ("x-kanto-runtime", &binding.runtime_id),
        ("x-kanto-principal", &binding.principal_id),
        ("x-kanto-session", &binding.session_id),
    ] {
        logout.headers_mut().insert(name, value.parse().unwrap());
    }
    let response = app.clone().oneshot(logout).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(response.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .contains("Max-Age=0"));
    assert!(store
        .identity()
        .authenticate(token, 1)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        app.oneshot(request("/api/test/principal", "GET", Some(token), ""))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn wrong_origin_host_ambiguous_credentials_and_nonadmins_fail_closed() {
    let (_root, store, app) = app().await;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let session = store.identity().issue_session("owner", now).await.unwrap();
    for (header, value, expected) in [
        ("origin", "https://attacker.test", StatusCode::FORBIDDEN),
        ("origin", "null", StatusCode::FORBIDDEN),
        ("host", "attacker.test", StatusCode::MISDIRECTED_REQUEST),
        ("sec-fetch-site", "cross-site", StatusCode::FORBIDDEN),
        ("cookie", "kanto_session=other", StatusCode::UNAUTHORIZED),
    ] {
        let mut req = request("/api/test/principal", "GET", Some(&session.token), "");
        req.headers_mut().insert(header, value.parse().unwrap());
        assert_eq!(
            app.clone().oneshot(req).await.unwrap().status(),
            expected,
            "{header}"
        );
    }
    let pool = store.database.sqlite_pool().expect("sqlite fixture");
    sqlx::query("update users set role='member'")
        .execute(pool)
        .await
        .unwrap();
    for path in ["/api/test/principal", "/v1/models", "/"] {
        assert_eq!(
            app.clone()
                .oneshot(request(path, "GET", Some(&session.token), ""))
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
    }
    sqlx::query("update users set enabled=false")
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(
        app.oneshot(request(
            "/api/test/principal",
            "GET",
            Some(&session.token),
            ""
        ))
        .await
        .unwrap()
        .status(),
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn login_is_bounded_and_obsolete_setup_no_longer_exists() {
    let (_root, store, app) = app().await;
    let response = app
        .clone()
        .oneshot(request(
            "/api/auth/login",
            "POST",
            None,
            &"x".repeat(16 * 1024 + 1),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let token = store
        .identity()
        .issue_session("owner", now)
        .await
        .unwrap()
        .token;
    assert_eq!(
        app.clone()
            .oneshot(request("/api/setup/complete", "POST", Some(&token), "{}"))
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    let response = app
        .oneshot(request(
            "/api/auth/login",
            "POST",
            None,
            r#"{"username":"owner","password":"wrong"}"#,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[test]
fn public_deployment_requires_explicit_secure_origin() {
    for origin in [
        "http://0.0.0.0:4587",
        "http://kanto.test",
        "https://user:pass@kanto.test",
        "https://kanto.test/path",
        "https://kanto.test/?query",
    ] {
        assert!(
            crate::auth::http::HttpPolicy::new(origin).is_err(),
            "{origin}"
        );
    }
    let local = crate::auth::http::HttpPolicy::new("http://127.0.0.1:4587").unwrap();
    assert!(!local.cookie("token", 1).contains("Secure"));
    assert!(crate::auth::http::HttpPolicy::new("http://[::1]:4587").is_ok());
}

#[tokio::test]
async fn chat_seen_mark_advances_and_exposes_the_next_answer() {
    use kanto_contracts::{
        conversations::{browse::ChatPage, sessions::StoredChatSummary},
        events::{AppEvent, ChangeDomain},
    };
    let (_root, store, app) = app().await;
    let chat = store.create_chat("Chat").await.unwrap();
    let pool = store.database.sqlite_pool().unwrap();
    let append = |role: &'static str| async move {
        sqlx::query_scalar::<_, i64>(
            "insert into messages(chat_id,role,content) values($1,$2,'Message') returning id",
        )
        .bind(chat)
        .bind(role)
        .fetch_one(pool)
        .await
        .unwrap()
    };
    let earlier = append("user").await;
    let seen = append("assistant").await;
    let token = store
        .identity()
        .issue_session("owner", crate::auth::http::now().unwrap())
        .await
        .unwrap()
        .token;
    let mut changes = store.database.signals().subscribe();
    for through in [seen, earlier] {
        let res = app
            .clone()
            .oneshot(request(
                &format!("/api/chats/{chat}/seen"),
                "PUT",
                Some(&token),
                &format!(r#"{{"through":{through}}}"#),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }
    let change = changes.try_recv().unwrap();
    assert_eq!(change.principal, "owner");
    assert_eq!(
        change.event,
        AppEvent::DataChanged {
            domain: ChangeDomain::Sidebar
        }
    );
    assert!(changes.try_recv().is_err());

    let answer = append("assistant").await;
    let res = app
        .clone()
        .oneshot(request(
            "/api/conversations/page",
            "POST",
            Some(&token),
            r#"{"request":{"group":"All","query":"","after":null,"limit":10}}"#,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let page: ChatPage =
        serde_json::from_slice(&to_bytes(res.into_body(), 4096).await.unwrap()).unwrap();
    let res = app
        .oneshot(request("/api/app/chats", "POST", Some(&token), "{}"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let legacy: Vec<StoredChatSummary> =
        serde_json::from_slice(&to_bytes(res.into_body(), 4096).await.unwrap()).unwrap();
    for summary in [&page.chats[0], &legacy[0]] {
        assert_eq!(summary.seen_through, Some(seen));
        assert_eq!(summary.last_message_id, Some(answer));
    }
}

#[tokio::test]
async fn chat_steering_without_an_active_run_returns_typed_conflict() {
    use kanto_contracts::conversations::steering::ChatSteerConflict;
    let (_root, store, app) = app().await;
    let chat = store.create_chat("Chat").await.unwrap();
    let token = store
        .identity()
        .issue_session("owner", crate::auth::http::now().unwrap())
        .await
        .unwrap()
        .token;
    let res = app
        .oneshot(request(
            &format!("/api/chats/{chat}/steer"),
            "POST",
            Some(&token),
            r#"{"text":"Use the notes","attachments":[],"client_id":"send-now"}"#,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CONFLICT);
    let body = to_bytes(res.into_body(), 1024).await.unwrap();
    assert_eq!(
        serde_json::from_slice::<ChatSteerConflict>(&body).unwrap(),
        ChatSteerConflict::NoActiveRun
    );
}

//! Verified request extraction only. Runtime owns role, epochs and effects.
use dioxus::server::axum::http::{HeaderMap, StatusCode};
use kanto_runtime::identity::caller::AuthenticatedCaller;
use kanto_runtime::{identity::Principal, machines::DeviceAuthority, resources::RuntimeResources};

/// Called by auth/http AFTER its origin/session/expectation checks. A principal
/// extension alone cannot mint continuation authority. Device proof is the
/// opaque authority from ApplicationRpc, not a Principal extension.
pub(crate) async fn capture(
    resources: RuntimeResources,
    expected: &Principal,
    headers: &HeaderMap,
    device: Option<DeviceAuthority>,
) -> Result<AuthenticatedCaller, StatusCode> {
    // Even opaque device ingress must reject duplicate/mixed HTTP credentials.
    let credential = super::http::credential(headers)?;
    let caller = if let Some(device) = device {
        if credential.is_some() {
            return Err(StatusCode::UNAUTHORIZED);
        }
        AuthenticatedCaller::from_device(resources.clone(), device).await
    } else {
        let credential = credential.ok_or(StatusCode::UNAUTHORIZED)?;
        AuthenticatedCaller::from_session(resources.clone(), credential.token().to_owned()).await
    }
    .map_err(|_| {
        // A stopping runtime is an outage, not a sign-in failure: observers keep
        // the run instead of treating the session as revoked.
        if resources.handles.lifecycle.is_stopping() {
            StatusCode::SERVICE_UNAVAILABLE
        } else {
            StatusCode::UNAUTHORIZED
        }
    })?;
    if caller.principal() != expected || !caller.runtime_matches(&resources) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(caller)
}

pub(crate) fn requires_caller(path: &str) -> bool {
    matches!(
        path,
        "/api/auth/password"
            | "/api/settings/mcp/discover"
            | "/api/workspaces/chat/read"
            | "/api/workspaces/chat/prepare"
            | "/api/attachments/copy"
            | "/api/provider/accounts/connect"
            | "/api/provider/accounts/refresh"
            | "/api/provider/accounts/update"
            | "/api/provider/reset/redeem"
            | "/api/provider/reset/refresh"
            | "/api/provider/reset/check"
            | "/api/provider/oauth/start"
            | "/api/provider/oauth/redirect"
            | "/api/provider/chat"
            | "/api/provider/chat/stream"
            | "/api/projects/forget"
            | "/api/app/model-settings/account/load"
            | "/api/app/model-settings/account/save"
            | "/api/app/configuration/save"
            | "/api/app/configuration/operations/submit"
            | "/api/app/configuration/operations/status"
            | "/api/settings/context/memory/operations/submit"
            | "/api/settings/context/memory/operations/status"
            | "/api/settings/context/memory/file/save"
            | "/api/settings/context/memory/initialize-embedding"
            | "/api/memory/remember"
            | "/api/memory/update"
            | "/api/memory/invalidate"
            | "/api/memory/forget"
            | "/api/v2/tasks/submit"
            | "/api/workflows/runs/start"
            | "/api/v2/agent/run/start"
            | "/api/v3/agent/composer/submit"
            | "/api/v3/agent/composer/submission/status"
            | "/api/v3/agent/run/retry"
            | "/api/v3/agent/run/retry/status"
            | "/api/v3/agent/run/snapshot"
            | "/api/v3/agent/run/stream"
            | "/api/agent/run/question/answer"
            | "/api/agent/run/question/dismiss"
            | "/api/browser/downloads/save"
            | "/api/media/start"
            | "/api/calls/start"
            | "/api/calls/view"
            | "/api/calls/turn"
            | "/api/calls/interrupt"
            | "/api/calls/release"
            | "/api/calls/end"
            | "/api/calls/stream"
            | "/v1/chat/completions"
            | "/v1/responses"
            | "/v1/messages"
    ) || path.starts_with("/v1beta/models/")
        || (path.starts_with("/api/chats/")
            && (path.ends_with("/steer") || path.ends_with("/seen")))
        || path.strip_prefix("/api/runs/").is_some_and(|path| {
            path.split_once('/')
                .is_some_and(|(_, action)| matches!(action, "resume-at-reset" | "resume"))
        })
        || path
            .strip_prefix("/api/bots/asks/")
            .is_some_and(|id| !id.is_empty() && !id.contains('/'))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actual_effect_routes_request_original_caller_proof() {
        for path in [
            "/api/auth/password",
            "/api/settings/mcp/discover",
            "/api/v2/tasks/submit",
            "/api/v2/agent/run/start",
            "/api/runs/run-1/resume-at-reset",
            "/api/runs/run-1/resume",
            "/api/v3/agent/composer/submit",
            "/api/v3/agent/composer/submission/status",
            "/api/v3/agent/run/retry",
            "/api/v3/agent/run/retry/status",
            "/api/v3/agent/run/snapshot",
            "/api/v3/agent/run/stream",
            "/api/agent/run/question/answer",
            "/api/agent/run/question/dismiss",
            "/api/browser/downloads/save",
            "/api/media/start",
            "/api/app/configuration/operations/submit",
            "/api/app/configuration/operations/status",
            "/api/projects/forget",
            "/api/app/model-settings/account/load",
            "/api/app/model-settings/account/save",
            "/api/app/configuration/save",
            "/api/provider/accounts/connect",
            "/api/provider/accounts/update",
            "/api/provider/reset/redeem",
            "/api/provider/reset/refresh",
            "/api/provider/reset/check",
            "/api/provider/accounts/refresh",
            "/api/provider/oauth/start",
            "/api/provider/oauth/redirect",
            "/api/provider/chat",
            "/api/provider/chat/stream",
            "/v1/chat/completions",
            "/v1/responses",
            "/v1/messages",
            "/v1beta/models/fixture:generateContent",
        ] {
            assert!(requires_caller(path), "{path}");
        }
        for path in [
            "/api/settings/context/memory/operations/submit",
            "/api/settings/context/memory/operations/status",
            "/api/settings/context/memory/file/save",
            "/api/settings/context/memory/initialize-embedding",
            "/api/memory/remember",
            "/api/memory/update",
            "/api/memory/invalidate",
            "/api/memory/forget",
        ] {
            assert!(requires_caller(path), "{path}");
        }
        for path in [
            "/api/app/configuration/load",
            "/api/provider/accounts/list",
            "/api/provider/accounts/operations",
            "/api/provider/usage",
            "/v1/models",
            "/v1beta/models",
            "/api/auth/login",
        ] {
            assert!(!requires_caller(path), "{path}");
        }
    }
    #[tokio::test]
    async fn principal_extension_is_not_authentication_and_original_session_stays_revocable() {
        let root = std::env::temp_dir().join(format!(
            "kanto-caller-ingress-{:032x}",
            rand::random::<u128>()
        ));
        std::fs::create_dir(&root).unwrap();
        let store =
            kanto_runtime::storage::installed::DurableStore::connect_at("sqlite::memory:", &root)
                .await
                .unwrap();
        store
            .identity()
            .create_initial_admin("owner", "owner", "fixture", 1)
            .await
            .unwrap();
        let resources = RuntimeResources::from_store(store.clone(), &root).unwrap();
        let now = kanto_runtime::storage::unix_timestamp().unwrap() as i64;
        let session = store.identity().issue_session("owner", now).await.unwrap();
        let principal = store
            .identity()
            .authenticate(&session.token, now)
            .await
            .unwrap()
            .unwrap();
        assert!(
            capture(resources.clone(), &principal, &HeaderMap::new(), None)
                .await
                .is_err()
        );
        let mut headers = HeaderMap::new();
        headers.insert(
            "authorization",
            format!("Bearer {}", session.token).parse().unwrap(),
        );
        let caller = capture(resources.clone(), &principal, &headers, None)
            .await
            .unwrap();
        assert!(caller.runtime_matches(&resources));
        let mut mixed = headers.clone();
        mixed.insert(
            "cookie",
            format!("{}={}", super::super::http::SESSION_COOKIE, session.token)
                .parse()
                .unwrap(),
        );
        assert!(capture(resources.clone(), &principal, &mixed, None)
            .await
            .is_err());
        let mut duplicate = headers.clone();
        duplicate.append(
            "authorization",
            format!("Bearer {}", session.token).parse().unwrap(),
        );
        assert!(capture(resources.clone(), &principal, &duplicate, None)
            .await
            .is_err());
        store
            .identity()
            .revoke_session(&session.token)
            .await
            .unwrap();
        store.identity().issue_session("owner", now).await.unwrap();
        assert!(caller.verify().await.is_err());
        assert!(capture(resources, &principal, &headers, None)
            .await
            .is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}

//! Owns the in-process API connection used while server-rendering the shared graphical app.
//! `attach` captures the authenticated router for render requests, and
//! `in_process_connection` forwards calls and session cookies through that router.
//! It does not bypass authentication or read storage directly; API guards verify
//! every call and runtime domain modules perform the requested work.

use dioxus::fullstack::FullstackContext;
use dioxus::server::axum::{
    self,
    body::Body,
    http::{header::SET_COOKIE, HeaderValue, Method, Request},
    Router,
};
use kanto_api::auth::http::{HttpState, SESSION_COOKIE};
use kanto_client::connection::ClientError;
use kanto_client::in_process::{InProcessBody, InProcessConnection};
use kanto_client::service::{check_response, refusal_from_bytes, MAX_RESPONSE};
use kanto_runtime::identity::Principal;
use serde_json::Value;
use tower::ServiceExt;

/// Authenticated router captured for request-scoped in-process dispatch.
#[derive(Clone)]
pub(crate) struct InProcessRouter(Router);

/// Install the request extension that lets SSR composition reach the router.
/// The captured router excludes this layer, so dispatch re-runs the real gate.
pub(crate) fn attach(app: Router) -> Router {
    let in_process = InProcessRouter(app.clone());
    app.layer(axum::Extension(in_process))
}

/// Build the connection for the current render request. Every call carries the
/// forwarded credential and the expected runtime/principal/session labels; no
/// canonical state is read here and no principal captured at render start is
/// accepted without the gate re-authenticating the actual session.
pub fn in_process_connection() -> Result<InProcessConnection, ClientError> {
    let context = FullstackContext::current().ok_or(ClientError::Offline)?;
    let router = context
        .extension::<InProcessRouter>()
        .ok_or(ClientError::Offline)?;
    let state = context
        .extension::<HttpState>()
        .ok_or(ClientError::Offline)?;
    let principal = context.extension::<Principal>();
    let (host, cookie) = {
        let parts = context.parts_mut();
        // HTTP allows one Cookie field per cookie; forward them all as one header
        // so the gate sees the same session the browser sent.
        let cookies: Vec<&str> = parts
            .headers
            .get_all("cookie")
            .iter()
            .filter_map(|value| value.to_str().ok())
            .collect();
        let cookie = (!cookies.is_empty())
            .then(|| HeaderValue::from_str(&cookies.join("; ")).ok())
            .flatten();
        (parts.headers.get("host").cloned(), cookie)
    };
    // A navigation GET may omit Host in synthetic fixtures; derive it from the
    // deployment origin so the gate still verifies a real same-origin request.
    let host = host
        .or_else(|| {
            state
                .origin()
                .split_once("://")
                .map(|(_, rest)| rest.split('/').next().unwrap_or_default())
                .filter(|host| !host.is_empty())
                .and_then(|host| HeaderValue::from_str(host).ok())
        })
        .ok_or(ClientError::Offline)?;
    let origin = HeaderValue::from_str(state.origin()).map_err(|_| ClientError::Offline)?;
    let runtime_id = HeaderValue::from_str(&state.runtime_id).map_err(|_| ClientError::Offline)?;
    let session = cookie
        .as_ref()
        .and_then(session_binding)
        .and_then(|binding| HeaderValue::from_str(&binding).ok());
    let dispatch_context = context.clone();
    Ok(InProcessConnection::from_http_dispatch(
        move |method: &str, path: &str, body: Value, streaming: bool| {
            let method =
                Method::from_bytes(method.as_bytes()).map_err(|_| ClientError::InvalidRequest);
            let router = router.clone();
            let principal = principal.clone();
            let host = host.clone();
            let origin = origin.clone();
            let runtime_id = runtime_id.clone();
            let cookie = cookie.clone();
            let session = session.clone();
            let context = dispatch_context.clone();
            let path = path.to_owned();
            Box::pin(async move {
                let payload = serde_json::to_vec(&body).map_err(|_| ClientError::InvalidRequest)?;
                let mut request = Request::builder()
                    .method(method?)
                    .uri(path)
                    .header("host", host)
                    .header("origin", origin)
                    .header("content-type", "application/json")
                    .body(Body::from(payload))
                    .map_err(|_| ClientError::InvalidRequest)?;
                if let Some(cookie) = cookie {
                    request.headers_mut().insert("cookie", cookie);
                }
                request.headers_mut().insert("x-kanto-runtime", runtime_id);
                if let Some(principal) = principal {
                    request
                        .headers_mut()
                        .insert("x-kanto-principal", principal_header(&principal)?);
                }
                if let Some(session) = session {
                    request.headers_mut().insert("x-kanto-session", session);
                }
                // Browser sessions stay cookie-backed: the dispatched router runs its
                // real authentication gate for this request, re-checking the forwarded
                // credential and current grants on every dispatch. No in-process
                // verified-device bypass is attached here, so a revoked, expired or
                // logged-out session fails closed instead of reusing the principal
                // captured at render start.
                let response = router
                    .0
                    .clone()
                    .oneshot(request)
                    .await
                    .map_err(|_| ClientError::Offline)?;
                // Login/setup responses commit cookies on the SSR response, exactly
                // as the browser transport commits them through the cookie store.
                for value in response.headers().get_all("set-cookie") {
                    if let Ok(value) = value.to_str() {
                        if let Ok(header) = value.parse::<HeaderValue>() {
                            context.add_response_header(SET_COOKIE, header);
                        }
                    }
                }
                let content_type = response
                    .headers()
                    .get("content-type")
                    .and_then(|value| value.to_str().ok())
                    .map(str::to_owned);
                let status = response.status().as_u16();
                if let Err(error) = check_response(status, content_type.as_deref(), streaming) {
                    return Err(match error {
                        ClientError::InvalidRequest => {
                            let bytes = axum::body::to_bytes(response.into_body(), MAX_RESPONSE)
                                .await
                                .unwrap_or_default();
                            refusal_from_bytes(status, &bytes)
                        }
                        other => other,
                    });
                }
                let body = response.into_body();
                {
                    let (sender, streamed) = InProcessBody::channel(16);
                    tokio::spawn(async move {
                        use futures_util::{SinkExt, StreamExt};
                        let mut sender = sender;
                        let mut stream = body.into_data_stream();
                        // A quiet run sends nothing for long stretches, so also notice
                        // a reader that has gone. Dropping `stream` then stops the run
                        // subscription instead of keeping it polled until the next event.
                        let mut reader_check =
                            tokio::time::interval(std::time::Duration::from_secs(1));
                        loop {
                            tokio::select! {
                                chunk = stream.next() => {
                                    let Some(chunk) = chunk else { break };
                                    let failed = chunk.is_err();
                                    let item = chunk
                                        .map(|bytes| bytes.to_vec())
                                        .map_err(|_| ClientError::Offline);
                                    if sender.send(item).await.is_err() || failed {
                                        break;
                                    }
                                }
                                _ = reader_check.tick() => {
                                    if sender.is_closed() {
                                        break;
                                    }
                                }
                            }
                        }
                    });
                    Ok(streamed)
                }
            })
        },
    ))
}

fn principal_header(principal: &Principal) -> Result<HeaderValue, ClientError> {
    HeaderValue::from_str(principal.user_id()).map_err(|_| ClientError::InvalidRequest)
}

/// Session fingerprint for the expectation header; the raw token stays in the
/// cookie header and is never copied into UI state or logs.
fn session_binding(cookie: &HeaderValue) -> Option<String> {
    cookie
        .to_str()
        .ok()?
        .split(';')
        .filter_map(|part| part.trim().split_once('='))
        .find_map(|(key, value)| {
            (key == SESSION_COOKIE && !value.is_empty() && value.len() <= 512)
                .then(|| kanto_runtime::identity::session_binding(value))
        })
}

#[cfg(test)]
mod tests;

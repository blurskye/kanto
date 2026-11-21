//! HTTP-only authentication extraction and deployment/CSRF policy.

use dioxus::server::axum::{
    extract::{Request, State},
    http::{HeaderMap, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Redirect, Response},
};
use kanto_runtime::identity::{IdentityService, Principal};
use kanto_runtime::storage::installed::DurableStore;
use std::path::PathBuf;

pub const SESSION_COOKIE: &str = "kanto_session";

#[cfg(all(test, unix))]
mod language_tests;

/// Trusted ingress proof minted only by runtime device authentication.
#[derive(Clone)]
pub struct VerifiedDevice(
    pub(crate) Principal,
    kanto_runtime::machines::DeviceAuthority,
);

impl VerifiedDevice {
    pub(crate) fn from_device(authority: kanto_runtime::machines::DeviceAuthority) -> Self {
        Self(authority.principal().clone(), authority)
    }

    /// The paired device behind this request, as a stable client label. Without device
    /// authority there is none, so callers refuse rather than guess one.
    #[cfg(all(feature = "server", target_os = "linux"))]
    pub(crate) fn device_binding(&self) -> Option<String> {
        Some(self.1.device_binding())
    }

    async fn revalidate(&self, state: &HttpState) -> Result<(), StatusCode> {
        self.1
            .revalidate()
            .await
            .map_err(|_| StatusCode::UNAUTHORIZED)?;
        let role = state
            .identity
            .user_role(self.0.user_id())
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        if role.is_none() {
            return Err(StatusCode::UNAUTHORIZED);
        }
        if self.0.is_admin() && role.as_deref() != Some("admin") {
            return Err(StatusCode::FORBIDDEN);
        }
        Ok(())
    }
}

/// Capture this value before leaving the request. Every effect guard rechecks
/// the exact paired device or live HTTP session, plus the captured principal.
#[derive(Clone)]
pub(crate) struct ContinuationAuthority {
    state: HttpState,
    headers: HeaderMap,
    expected: Principal,
    device: Option<VerifiedDevice>,
}
impl ContinuationAuthority {
    pub(crate) fn capture(
        state: HttpState,
        headers: HeaderMap,
        expected: Principal,
        device: Option<VerifiedDevice>,
    ) -> Self {
        Self {
            state,
            headers,
            expected,
            device,
        }
    }

    pub(crate) async fn revalidate(&self) -> anyhow::Result<()> {
        if let Some(device) = &self.device {
            anyhow::ensure!(
                device.0 == self.expected,
                "This request came from a different device."
            );
            device
                .revalidate(&self.state)
                .await
                .map_err(|_| anyhow::anyhow!("This device is no longer paired."))?;
            return Ok(());
        }
        let current = principal(&self.state, &self.headers)
            .await
            .map_err(|_| anyhow::anyhow!("HTTP session could not be verified."))?;
        anyhow::ensure!(
            current.as_ref() == Some(&self.expected),
            "A live revocable HTTP session or verified paired device is required."
        );
        Ok(())
    }
}

#[derive(Clone)]
pub struct HttpState {
    pub identity: IdentityService,
    pub data_dir: PathBuf,
    pub policy: HttpPolicy,
    pub runtime_id: String,
}

impl HttpState {
    pub fn new(store: &DurableStore, data_dir: PathBuf, origin: &str) -> anyhow::Result<Self> {
        let policy = HttpPolicy::new(origin)?;
        #[cfg(unix)]
        let runtime_id = kanto_platform::installation::Directory::open(&data_dir)?.identity()?;
        #[cfg(not(unix))]
        let runtime_id: String =
            anyhow::bail!("Protected runtime identity requires a supported installation adapter.");
        Ok(Self {
            runtime_id,
            identity: store.identity().clone(),
            data_dir,
            policy,
        })
    }

    /// Deployment origin used for same-origin policy, never a request header.
    pub fn origin(&self) -> &str {
        &self.policy.origin
    }
}

#[cfg(test)]
mod engine_policy_tests {
    use super::*;

    #[test]
    fn sdk_endpoint_is_numeric_loopback_independently_of_public_origin() {
        for origin in ["http://localhost:4178", "https://kanto.example"] {
            let mut policy = HttpPolicy::new(origin).unwrap();
            let endpoint = policy
                .engine_endpoint("127.0.0.1:4178".parse().unwrap())
                .unwrap();
            assert_eq!(endpoint, "http://127.0.0.1:4178/api/harness_mcp/mcp");
            let request = Request::builder()
                .method(Method::POST)
                .uri(crate::host::ENGINE_MCP_PATH)
                .header("host", "127.0.0.1:4178")
                .header("authorization", "Bearer fixture-capability")
                .body(Default::default())
                .unwrap();
            assert!(policy.check(&request).is_ok());
            let ordinary = Request::builder()
                .uri("/api/auth/status")
                .header("host", "127.0.0.1:4178")
                .body(Default::default())
                .unwrap();
            assert!(policy.check(&ordinary).is_err());
        }
    }
}

#[derive(Clone)]
pub struct HttpPolicy {
    origin: String,
    scheme: String,
    secure: bool,
    development_host_origin: Option<String>,
    engine_host: Option<String>,
}

impl HttpPolicy {
    pub fn new(origin: &str) -> anyhow::Result<Self> {
        let url = url::Url::parse(origin)?;
        anyhow::ensure!(
            url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none()
                && url.path() == "/",
            "KANTO_PUBLIC_ORIGIN must be an origin without credentials, path, query or fragment."
        );
        let local = url.host_str().is_some_and(|host| {
            host == "localhost"
                || host
                    .trim_matches(['[', ']'])
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
        });
        anyhow::ensure!(
            url.scheme() == "https" || (url.scheme() == "http" && local),
            "Non-loopback HTTP requires TLS termination and an explicit HTTPS KANTO_PUBLIC_ORIGIN."
        );
        Ok(Self {
            origin: url.origin().ascii_serialization(),
            scheme: url.scheme().into(),
            secure: url.scheme() == "https",
            development_host_origin: None,
            engine_host: None,
        })
    }

    pub(crate) fn allow_development_proxy(
        &mut self,
        listener: std::net::SocketAddr,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            listener.ip().is_loopback(),
            "The development proxy must run on localhost."
        );
        self.development_host_origin = Some(format!("{}://{listener}", self.scheme));
        Ok(())
    }

    /// Composition supplies the actual listener, independently of the public origin.
    /// Only the bearer-protected MCP route accepts this numeric loopback Host.
    pub fn engine_endpoint(
        &mut self,
        mut listener: std::net::SocketAddr,
    ) -> anyhow::Result<String> {
        if listener.ip().is_unspecified() {
            listener.set_ip(if listener.is_ipv4() {
                std::net::Ipv4Addr::LOCALHOST.into()
            } else {
                std::net::Ipv6Addr::LOCALHOST.into()
            });
        }
        anyhow::ensure!(
            listener.ip().is_loopback(),
            "SDK MCP requires a listener reachable on numeric loopback."
        );
        self.engine_host = Some(listener.to_string());
        Ok(format!("http://{listener}{}", crate::host::ENGINE_MCP_PATH))
    }

    pub fn cookie(&self, token: &str, max_age: i64) -> String {
        format!(
            "{SESSION_COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}{}",
            if self.secure { "; Secure" } else { "" }
        )
    }

    fn check(&self, request: &Request) -> Result<(), StatusCode> {
        let host = request
            .headers()
            .get("host")
            .and_then(|v| v.to_str().ok())
            .or_else(|| request.uri().authority().map(|v| v.as_str()))
            .ok_or(StatusCode::BAD_REQUEST)?;
        let host_origin = url::Url::parse(&format!("{}://{host}", self.scheme))
            .map_err(|_| StatusCode::BAD_REQUEST)?;
        let normalized_host = host_origin.origin().ascii_serialization();
        let engine = request.uri().path() == crate::host::ENGINE_MCP_PATH
            && request.method() == Method::POST
            && self.engine_host.as_deref() == Some(host)
            && matches!(
                credential(request.headers()),
                Ok(Some(Credential::Bearer(_)))
            );
        if (!engine
            && normalized_host != self.origin
            && self.development_host_origin.as_deref() != Some(normalized_host.as_str()))
            || !host_origin.username().is_empty()
            || host_origin.password().is_some()
            || host_origin.path() != "/"
            || host_origin.query().is_some()
            || host_origin.fragment().is_some()
        {
            return Err(StatusCode::MISDIRECTED_REQUEST);
        }
        if let Some(origin) = request.headers().get("origin") {
            if origin.to_str().ok() != Some(self.origin.as_str()) {
                return Err(StatusCode::FORBIDDEN);
            }
        }
        if request
            .headers()
            .get("sec-fetch-site")
            .is_some_and(|v| v == "cross-site")
        {
            return Err(StatusCode::FORBIDDEN);
        }
        let cookie_authenticated = matches!(
            credential(request.headers()),
            Ok(Some(Credential::Cookie(_)))
        );
        if !matches!(
            *request.method(),
            Method::GET | Method::HEAD | Method::OPTIONS
        ) && cookie_authenticated
            && !request.headers().contains_key("origin")
        {
            return Err(StatusCode::FORBIDDEN);
        }
        Ok(())
    }
}

/// The browser client a session belongs to: its session credential, named by a session
/// binding rather than the token itself. Request bodies cannot choose it.
#[cfg(all(feature = "server", target_os = "linux"))]
pub(crate) fn session_client(headers: &HeaderMap) -> Option<String> {
    match credential(headers) {
        Ok(Some(value)) => Some(kanto_runtime::identity::session_binding(value.token())),
        _ => None,
    }
}

pub(super) enum Credential<'a> {
    Cookie(&'a str),
    Bearer(&'a str),
}
impl Credential<'_> {
    pub(super) fn token(&self) -> &str {
        match self {
            Self::Cookie(v) | Self::Bearer(v) => v,
        }
    }
}

pub(super) fn credential(headers: &HeaderMap) -> Result<Option<Credential<'_>>, StatusCode> {
    let authorization = headers.get_all("authorization").iter().collect::<Vec<_>>();
    if authorization.len() > 1 {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let mut cookies = headers
        .get_all("cookie")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|part| part.trim().split_once('='))
        .filter_map(|(key, value)| (key == SESSION_COOKIE).then_some(value));
    let cookie = cookies.next();
    if cookies.next().is_some() || (cookie.is_some() && !authorization.is_empty()) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    if let Some(value) = authorization.first() {
        let value = value.to_str().map_err(|_| StatusCode::UNAUTHORIZED)?;
        let (scheme, token) = value.split_once(' ').ok_or(StatusCode::UNAUTHORIZED)?;
        if !scheme.eq_ignore_ascii_case("bearer")
            || token.is_empty()
            || token.contains(char::is_whitespace)
        {
            return Err(StatusCode::UNAUTHORIZED);
        }
        return Ok(Some(Credential::Bearer(token)));
    }
    Ok(cookie.map(Credential::Cookie))
}

pub(crate) async fn principal(
    state: &HttpState,
    headers: &HeaderMap,
) -> Result<Option<Principal>, StatusCode> {
    match credential(headers)? {
        Some(value) => state
            .identity
            .authenticate(value.token(), now()?)
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE),
        None => Ok(None),
    }
}

/// Media elements cannot add expectation headers. Their URL carries this
/// non-secret session fingerprint; the actual credential remains HttpOnly.
pub(crate) fn session_matches(headers: &HeaderMap, expected: &str) -> bool {
    credential(headers)
        .ok()
        .flatten()
        .is_some_and(|c| kanto_runtime::identity::session_binding(c.token()) == expected)
}

pub(crate) fn now() -> Result<i64, StatusCode> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|v| i64::try_from(v.as_secs()).ok())
        .ok_or(StatusCode::SERVICE_UNAVAILABLE)
}

/// Applied only to registered static services, never to the application/SSR fallback.
pub(crate) async fn asset_gate(
    State(state): State<HttpState>,
    request: Request,
    next: Next,
) -> Response {
    if let Err(status) = state.policy.check(&request) {
        return status.into_response();
    }
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let mut response = next.run(request).await;
    response.headers_mut().insert(
        "x-content-type-options",
        "nosniff".parse().expect("static header"),
    );
    response
}

pub async fn gate(State(state): State<HttpState>, mut request: Request, next: Next) -> Response {
    if let Err(status) = state.policy.check(&request) {
        return status.into_response();
    }
    let path = request.uri().path().to_owned();
    let is_api =
        path.starts_with("/api/") || path.starts_with("/v1/") || path.starts_with("/v1beta/");
    let public = matches!(
        path.as_str(),
        "/api/auth/status"
            | "/api/auth/login"
            | "/api/auth/logout"
            | "/api/provider/setup/status"
            | "/api/provider/setup/complete"
            | "/api/daemon/ready"
            // Each of these checks its own transport: the local session route is
            // private-socket only, and the link route trusts only its single-use secret.
            | "/api/daemon/local-session"
            | "/api/auth/link"
    );
    // These namespaces belong to the static router. Missing assets must not redirect
    // to /enter and return HTML to a script/module loader, including in release builds
    // where Dioxus registers individual files instead of dynamic directory services.
    if matches!(path.as_str(), "/assets" | "/wasm")
        || path.starts_with("/assets/")
        || path.starts_with("/wasm/")
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    if path == "/health" {
        return next.run(request).await;
    }
    // Origin/Host/CSRF checks above still apply. Only this exact route accepts
    // an engine-owner-issued capability instead of an account login. The
    // observation and MCP purposes are separate; neither installs a Principal
    // or an AuthenticatedCaller extension or issues a capability from HTTP.
    #[cfg(target_os = "linux")]
    if path == crate::host::harness_mcp::MCP {
        let token = match credential(request.headers()) {
            Ok(Some(Credential::Bearer(token))) => token.to_owned(),
            _ => return StatusCode::UNAUTHORIZED.into_response(),
        };
        return crate::host::harness_mcp::gate(request, next, token).await;
    }
    // Only an in-process, verified transport adapter can install this extension.
    // HTTP headers/JSON can never construct it. Never accept a client-supplied user ID.
    let authenticated = if let Some(verified) = request.extensions().get::<VerifiedDevice>() {
        if let Err(status) = verified.revalidate(&state).await {
            return status.into_response();
        }
        Some(verified.0.clone())
    } else {
        match principal(&state, request.headers()).await {
            Ok(value) => value,
            Err(status) => return status.into_response(),
        }
    };
    // Runtime expectations also protect pre-authentication login/setup intent.
    for name in ["x-kanto-runtime", "x-kanto-session", "x-kanto-principal"] {
        if request.headers().get_all(name).iter().count() > 1 {
            return StatusCode::BAD_REQUEST.into_response();
        }
    }
    if let Some(expected) = request.headers().get("x-kanto-runtime") {
        if expected.to_str().ok() != Some(state.runtime_id.as_str()) {
            return StatusCode::PRECONDITION_FAILED.into_response();
        }
    }
    if let Some(expected) = request.headers().get("x-kanto-session") {
        if expected == "anonymous"
            && matches!(
                path.as_str(),
                "/api/auth/login" | "/api/provider/setup/complete"
            )
        {
            if authenticated.is_some() {
                return StatusCode::PRECONDITION_FAILED.into_response();
            }
        } else {
            let Some(credential) = credential(request.headers()).ok().flatten() else {
                return StatusCode::UNAUTHORIZED.into_response();
            };
            let binding = kanto_runtime::identity::session_binding(credential.token());
            if expected.to_str().ok() != Some(binding.as_str()) {
                return StatusCode::PRECONDITION_FAILED.into_response();
            }
            // A matching fingerprint with no live principal means the session was
            // revoked or expired. Public routes continue anonymously and report
            // current truth; effectful routes fail closed below.
            if authenticated.is_none() && !public {
                return StatusCode::UNAUTHORIZED.into_response();
            }
        }
    }
    // This is an expectation, never an authentication credential. A request
    // captured by user A must not acquire user B's ambient browser cookie.
    if let Some(expected) = request.headers().get("x-kanto-principal") {
        if let Some(principal) = &authenticated {
            if expected.to_str().ok() != Some(principal.user_id()) {
                return StatusCode::PRECONDITION_FAILED.into_response();
            }
        } else if !public {
            // No live principal: public routes continue anonymously; private
            // routes fail closed rather than trusting the stale expectation.
            return StatusCode::UNAUTHORIZED.into_response();
        }
    }
    if is_api
        && !public
        && matches!(
            credential(request.headers()),
            Ok(Some(Credential::Cookie(_)))
        )
    {
        if ["x-kanto-runtime", "x-kanto-principal", "x-kanto-session"]
            .iter()
            .any(|name| !request.headers().contains_key(*name))
        {
            return StatusCode::PRECONDITION_REQUIRED.into_response();
        }
    }
    if path == "/api/auth/logout"
        && matches!(
            credential(request.headers()),
            Ok(Some(Credential::Cookie(_)))
        )
        && ["x-kanto-runtime", "x-kanto-principal", "x-kanto-session"]
            .iter()
            .any(|name| !request.headers().contains_key(*name))
    {
        return StatusCode::PRECONDITION_REQUIRED.into_response();
    }
    if is_api && !public {
        let Some(principal) = &authenticated else {
            return StatusCode::UNAUTHORIZED.into_response();
        };
        // Resource sharing is not implemented by a role label. Fail closed until scoped grants
        // authorize those operations; never expose installation-wide state to other roles.
        if !principal.is_admin() {
            return StatusCode::FORBIDDEN.into_response();
        }
    }
    if is_api
        && request
            .extensions()
            .get::<dioxus::server::axum::extract::MatchedPath>()
            .is_none()
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    if !is_api {
        if authenticated
            .as_ref()
            .is_some_and(|principal| !principal.is_admin())
        {
            return StatusCode::FORBIDDEN.into_response();
        }
        let configured = match state.identity.owner_configured().await {
            Ok(v) => v,
            Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
        };
        if configured && authenticated.is_none() && path != "/enter" {
            return Redirect::temporary("/enter").into_response();
        }
        if path == "/enter" && (authenticated.is_some() || !configured) {
            return Redirect::temporary("/").into_response();
        }
    }
    let signed_in = authenticated.is_some();
    if let Some(principal) = authenticated {
        // Never inherit caller proof across requests or infer it from a role or
        // session fingerprint. Capture from the original revocable credential
        // and SAME installation resources after all ingress expectations.
        request
            .extensions_mut()
            .remove::<kanto_runtime::identity::caller::AuthenticatedCaller>();
        if crate::auth::caller::requires_caller(&path) {
            let Some(resources) = request
                .extensions()
                .get::<crate::resources::RuntimeResources>()
                .cloned()
            else {
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            };
            // Transport authentication/origin/expectations have already passed.
            // Compat's stopped-owner refusal must not masquerade as a bad login:
            // no new caller proof or handler admission is constructed here.
            if resources.handles.lifecycle.is_stopping()
                && (matches!(
                    path.as_str(),
                    "/v1/chat/completions" | "/v1/responses" | "/v1/messages"
                ) || path.starts_with("/v1beta/models/"))
            {
                return (
                    StatusCode::BAD_REQUEST,
                    dioxus::server::axum::Json(
                        serde_json::json!({"error":"provider caller is no longer authenticated"}),
                    ),
                )
                    .into_response();
            }
            let device = request
                .extensions()
                .get::<VerifiedDevice>()
                .map(|value| value.1.clone());
            match crate::auth::caller::capture(resources, &principal, request.headers(), device)
                .await
            {
                Ok(caller) => {
                    request.extensions_mut().insert(caller);
                }
                Err(status) => return status.into_response(),
            }
        }
        if crate::auth::connector_grants::is_grant_request(&path) {
            let Some(runtime) = request
                .extensions()
                .get::<kanto_runtime::integrations::communication::ConnectorRuntime>()
                .cloned()
            else {
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            };
            let device = request
                .extensions()
                .get::<VerifiedDevice>()
                .map(|value| value.1.clone());
            if let Err(status) =
                crate::auth::connector_grants::inject(&mut request, &runtime, &principal, device)
                    .await
            {
                return status.into_response();
            }
        }
        #[cfg(unix)]
        if path == "/api/projects/language/lsp" {
            use kanto_runtime::projects::language::LiveLanguageCaller;
            let device = request
                .extensions()
                .get::<VerifiedDevice>()
                .map(|value| value.1.clone());
            let caller = if let Some(proof) = device {
                LiveLanguageCaller::from_device(state.runtime_id.clone(), proof).await
            } else if let Ok(Some(value)) = credential(request.headers()) {
                LiveLanguageCaller::from_session(
                    state.runtime_id.clone(),
                    state.identity.clone(),
                    value.token().to_owned(),
                )
                .await
            } else {
                return StatusCode::UNAUTHORIZED.into_response();
            };
            match caller {
                Ok(caller) if caller.principal() == &principal => {
                    request.extensions_mut().insert(caller);
                }
                _ => return StatusCode::UNAUTHORIZED.into_response(),
            }
        }
        request.extensions_mut().insert(principal);
        request
            .extensions_mut()
            .insert(crate::device_notifications::NotificationIngress {
                runtime_id: state.runtime_id.clone(),
            });
    }
    request.extensions_mut().insert(state);
    // Authentication endpoints must not allocate arbitrary-sized passwords/JSON bodies.
    if matches!(
        path.as_str(),
        "/api/auth/login" | "/api/provider/setup/complete"
    ) {
        // A client that stops sending must not hold this unauthenticated task open.
        let (parts, body) = request.into_parts();
        let read = dioxus::server::axum::body::to_bytes(body, 16 * 1024);
        let body = match tokio::time::timeout(std::time::Duration::from_secs(10), read).await {
            Ok(Ok(value)) => value,
            Ok(Err(_)) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
            Err(_) => return StatusCode::REQUEST_TIMEOUT.into_response(),
        };
        request = Request::from_parts(parts, body.into());
    }
    let mut response = next.run(request).await;
    if is_api {
        response
            .headers_mut()
            .insert("cache-control", "no-store".parse().expect("static header"));
    } else if signed_in {
        // Rendered pages carry this session's bootstrap state, so shared caches must not keep them.
        response.headers_mut().insert(
            "cache-control",
            "private, no-store".parse().expect("static header"),
        );
    }
    response
}

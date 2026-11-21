//! Thin typed ingress. Runtime rechecks authority at every local Git command/effect.
#[cfg(feature = "server")]
use crate::auth::http::{ContinuationAuthority, HttpState, VerifiedDevice};
use dioxus::prelude::*;
#[cfg(feature = "server")]
use dioxus::server::axum::{http::HeaderMap, Extension};
use kanto_contracts::projects::git::*;
#[cfg(feature = "server")]
use kanto_runtime::identity::Principal;

/// A folder without a repository is a choice the user can correct, so it is a bad request.
#[cfg(all(feature = "server", target_os = "linux"))]
fn git_error(error: anyhow::Error) -> ServerFnError {
    if error
        .downcast_ref::<kanto_runtime::execution::git::workbench::NotARepository>()
        .is_some()
    {
        return ServerFnError::ServerError {
            message: format!("{error:#}"),
            code: 400,
            details: None,
        };
    }
    super::error(error)
}

#[post("/api/projects/git/query", principal: Extension<Principal>, state: Extension<HttpState>, headers: HeaderMap, device: Option<Extension<VerifiedDevice>>)]
pub async fn query_git(request: GitQueryRequest) -> Result<GitQueryResult, ServerFnError> {
    #[cfg(all(feature = "server", target_os = "linux"))]
    {
        let resources = crate::resources::current().map_err(super::error)?;
        let runtime_id = state.runtime_id.clone();
        let guard = authority(
            state.0,
            headers,
            principal.0.clone(),
            device.map(|value| value.0),
        );
        kanto_runtime::execution::git::workbench::query(
            &resources,
            &runtime_id,
            &principal,
            request,
            guard,
        )
        .await
        .map_err(git_error)
    }
    #[cfg(not(all(feature = "server", target_os = "linux")))]
    Err(ServerFnError::new(
        "Local Git requires the supported Linux runtime.",
    ))
}
#[post("/api/projects/git/preview", principal: Extension<Principal>, state: Extension<HttpState>, headers: HeaderMap, device: Option<Extension<VerifiedDevice>>)]
pub async fn preview_git(request: GitPreviewRequest) -> Result<GitPreview, ServerFnError> {
    #[cfg(all(feature = "server", target_os = "linux"))]
    {
        let resources = crate::resources::current().map_err(super::error)?;
        let runtime_id = state.runtime_id.clone();
        let guard = authority(
            state.0,
            headers,
            principal.0.clone(),
            device.map(|value| value.0),
        );
        kanto_runtime::execution::git::workbench::preview(
            &resources,
            &runtime_id,
            &principal,
            request,
            guard,
        )
        .await
        .map_err(git_error)
    }
    #[cfg(not(all(feature = "server", target_os = "linux")))]
    Err(ServerFnError::new(
        "Local Git requires the supported Linux runtime.",
    ))
}
#[post("/api/projects/git/apply", principal: Extension<Principal>, state: Extension<HttpState>, headers: HeaderMap, device: Option<Extension<VerifiedDevice>>)]
pub async fn apply_git(request: GitApplyRequest) -> Result<GitApplyResult, ServerFnError> {
    #[cfg(all(feature = "server", target_os = "linux"))]
    {
        let resources = crate::resources::current().map_err(super::error)?;
        let runtime_id = state.runtime_id.clone();
        let guard = authority(
            state.0,
            headers,
            principal.0.clone(),
            device.map(|value| value.0),
        );
        kanto_runtime::execution::git::workbench::apply(
            &resources,
            &runtime_id,
            &principal,
            request,
            guard,
        )
        .await
        .map_err(git_error)
    }
    #[cfg(not(all(feature = "server", target_os = "linux")))]
    Err(ServerFnError::new(
        "Local Git requires the supported Linux runtime.",
    ))
}

#[cfg(all(feature = "server", target_os = "linux"))]
fn authority(
    state: HttpState,
    headers: HeaderMap,
    expected: Principal,
    device: Option<VerifiedDevice>,
) -> impl Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = anyhow::Result<()>> + Send>> {
    let captured = ContinuationAuthority::capture(state, headers, expected, device);
    move || {
        let captured = captured.clone();
        Box::pin(async move { captured.revalidate().await })
    }
}

#[cfg(all(test, feature = "server", target_os = "linux"))]
mod tests;

//! One registered listing route shared by HTTP, Iroh and SSR dispatch.
#[cfg(feature = "server")]
use crate::auth::http::{ContinuationAuthority, HttpState, VerifiedDevice};
use dioxus::prelude::*;
#[cfg(feature = "server")]
use dioxus::server::axum::{http::HeaderMap, Extension};
use kanto_contracts::projects::file_tree::{DirectoryListing, ListDirectory};
#[cfg(feature = "server")]
use kanto_runtime::identity::Principal;

#[post("/api/projects/files/list", principal: Extension<Principal>, state: Extension<HttpState>, headers: HeaderMap, device: Option<Extension<VerifiedDevice>>)]
pub async fn list_directory(request: ListDirectory) -> Result<DirectoryListing, ServerFnError> {
    #[cfg(all(feature = "server", unix))]
    {
        if !request.valid() {
            return Err(reject(400, "Choose a bounded relative project directory."));
        }
        let resources = crate::resources::current().map_err(super::error)?;
        let role = resources
            .store
            .identity()
            .user_role(principal.user_id())
            .await
            .map_err(|_| reject(503, "Project identity is unavailable."))?;
        if !principal.is_admin() || role.as_deref() != Some("admin") {
            return Err(reject(403, "Project file access is not authorized."));
        }
        let projects = kanto_runtime::projects::Projects::new(resources.store.database.clone());
        projects
            .authorize(&principal, &request.target.project_directory_id)
            .await
            .map_err(|_| reject(403, "Project file access is not authorized."))?;
        let captured = ContinuationAuthority::capture(
            state.0,
            headers,
            principal.0.clone(),
            device.map(|value| value.0),
        );
        let continuation: kanto_runtime::projects::effect::LiveAuthority =
            std::sync::Arc::new(move || {
                let captured = captured.clone();
                Box::pin(async move { captured.revalidate().await })
            });
        kanto_runtime::projects::listing::list(&resources, &principal, request, continuation)
            .await
            .map_err(super::error)
    }
    #[cfg(not(all(feature = "server", unix)))]
    Err(ServerFnError::new(
        "Project file listing requires a supported Unix runtime.",
    ))
}
#[cfg(all(feature = "server", unix))]
fn reject(code: u16, message: &str) -> ServerFnError {
    ServerFnError::ServerError {
        code,
        message: message.into(),
        details: None,
    }
}
#[cfg(all(test, feature = "server", unix))]
mod tests;

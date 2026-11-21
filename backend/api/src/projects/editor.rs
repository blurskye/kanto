//! Revision-bound editor ingress shared by HTTP, Iroh and verified in-process calls.
//! There is intentionally no fallback to the legacy unconditional file writer.
#[cfg(feature = "server")]
use crate::auth::http::{ContinuationAuthority, HttpState, VerifiedDevice};
use dioxus::prelude::*;
#[cfg(feature = "server")]
use dioxus::server::axum::{http::HeaderMap, Extension};
use kanto_contracts::projects::editor::{FileSnapshot, FileTarget, SaveFile, SaveOutcome};
#[cfg(feature = "server")]
use kanto_runtime::identity::Principal;

#[post("/api/projects/editor/open", principal: Extension<Principal>)]
pub async fn open_file(target: FileTarget) -> Result<FileSnapshot, ServerFnError> {
    #[cfg(all(feature = "server", unix))]
    {
        if !target.valid() {
            return Err(reject(400, "Choose a relative project file path."));
        }
        let projects = authorized(&principal, &target).await?;
        kanto_runtime::projects::editor::open(&projects, &principal, target)
            .await
            .map_err(super::error)
    }
    #[cfg(not(all(feature = "server", unix)))]
    Err(ServerFnError::new(
        "Revision-bound editor files require a supported Unix runtime.",
    ))
}

#[post("/api/projects/editor/save", principal: Extension<Principal>, state: Extension<HttpState>, headers: HeaderMap, device: Option<Extension<VerifiedDevice>>)]
pub async fn save_file(request: SaveFile) -> Result<SaveOutcome, ServerFnError> {
    #[cfg(all(feature = "server", unix))]
    {
        if !request.target.valid()
            || !request.expected_revision.valid()
            || request.content.len() > kanto_contracts::projects::editor::MAX_FILE_BYTES
        {
            return Err(reject(400, "Invalid editor target, revision or file size."));
        }
        let resources = crate::resources::current().map_err(super::error)?;
        // Preserve ingress's typed forbidden response; runtime repeats live
        // authority after every wait and never treats this as an effect permit.
        authorized(&principal, &request.target).await?;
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
        kanto_runtime::projects::editor::save(&resources, &principal, request, continuation)
            .await
            .map_err(super::error)
    }
    #[cfg(not(all(feature = "server", unix)))]
    Err(ServerFnError::new(
        "Revision-bound editor files require a supported Unix runtime.",
    ))
}

#[cfg(all(feature = "server", unix))]
async fn authorized(
    principal: &Principal,
    target: &FileTarget,
) -> Result<kanto_runtime::projects::Projects, ServerFnError> {
    let resources = crate::resources::current().map_err(super::error)?;
    let role = resources
        .store
        .identity()
        .user_role(principal.user_id())
        .await
        .map_err(|_| reject(503, "Editor identity is unavailable."))?;
    if !principal.is_admin() || role.as_deref() != Some("admin") {
        return Err(reject(403, "Editor access is not authorized."));
    }
    let projects = kanto_runtime::projects::Projects::new(resources.store.database.clone());
    projects
        .authorize(principal, &target.project_directory_id)
        .await
        .map_err(|_| reject(403, "Project file access is not authorized."))?;
    Ok(projects)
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

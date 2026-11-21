//! Authenticated project-file read routes. Runtime dispatch owns tool execution.
use dioxus::prelude::*;
#[cfg(feature = "server")]
use dioxus::server::axum::Extension;
#[cfg(feature = "server")]
use kanto_runtime::identity::Principal;
#[cfg(all(test, feature = "server", unix))]
pub(crate) use kanto_runtime::projects::lease::{bind_selected, selected_id};

pub use kanto_contracts::tools::ProjectToolResult;

#[cfg(all(test, feature = "server", unix))]
pub(crate) async fn scope<T>(
    resources: &crate::resources::RuntimeResources,
    request: &crate::agent_runtime::AdmittedRunRequest,
    future: impl std::future::Future<Output = anyhow::Result<T>>,
) -> anyhow::Result<T> {
    let directory = match (
        request.execution_principal(),
        request.project_directory_id(),
    ) {
        (Some(principal), Some(id)) => Some((
            id.to_owned(),
            std::sync::Arc::new(
                kanto_runtime::projects::Projects::new(resources.store.database.clone())
                    .open_frozen(principal, id)
                    .await?,
            ),
        )),
        (_, None) => None,
        _ => anyhow::bail!("This run has no project."),
    };
    kanto_runtime::projects::lease::scope(directory, future).await
}
#[cfg(feature = "server")]
pub(crate) async fn run_read_file(path: String) -> Result<ProjectToolResult, ServerFnError> {
    kanto_runtime::tools::dispatch::run_read_file(path)
        .await
        .map_err(|error| ServerFnError::new(error.to_string()))
}
#[post("/api/workspace/read-file", principal: Extension<Principal>)]
pub async fn read_project_file(
    project_directory_id: String,
    path: String,
) -> Result<ProjectToolResult, ServerFnError> {
    #[cfg(all(feature = "server", unix))]
    {
        let service = crate::projects::service().await?;
        service
            .authorize(&principal, &project_directory_id)
            .await
            .map_err(|e| ServerFnError::new(e.to_string()))?;
        let directory = service
            .open_frozen(principal.user_id(), &project_directory_id)
            .await
            .map_err(|e| ServerFnError::new(e.to_string()))?;
        kanto_runtime::projects::lease::scope(
            Some((project_directory_id, std::sync::Arc::new(directory))),
            run_read_file(path),
        )
        .await
    }
    #[cfg(not(all(feature = "server", unix)))]
    Err(ServerFnError::new(
        "Project execution requires the supported backend.",
    ))
}
#[post("/api/workspace/write-file", principal: Extension<Principal>)]
pub async fn write_project_file(
    project_directory_id: String,
    path: String,
    content: String,
) -> Result<ProjectToolResult, ServerFnError> {
    // This obsolete request has no expected revision or physical run owner.
    // Never synthesize either from today's file/selection to forward a write.
    let _ = (project_directory_id, path, content);
    #[cfg(feature = "server")]
    let _ = principal;
    Err(ServerFnError::new(
        "Unrevisioned writes are unsupported. Reopen the file and save through /api/projects/editor/save.",
    ))
}

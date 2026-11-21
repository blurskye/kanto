//! Authenticated workflow definition transport. Runtime owners validate and
//! publish script versions; saving never executes an orchestration.
#![cfg(feature = "server")]
use dioxus::prelude::*;
use kanto_contracts::workflows::*;

#[post("/api/workflows/definitions/list", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn list_workflow_definitions(
    after: Option<String>,
) -> Result<WorkflowPage, ServerFnError> {
    let resources = crate::resources::current().map_err(|_| unavailable())?;
    kanto_runtime::workflows::list(&resources.store.database, &principal, after)
        .await
        .map_err(error)
}

#[post("/api/workflows/definitions/load", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn load_workflow_definition(reference: Reference) -> Result<WorkflowView, ServerFnError> {
    let resources = crate::resources::current().map_err(|_| unavailable())?;
    kanto_runtime::workflows::load(&resources.store.database, &principal, reference)
        .await
        .map_err(error)
}

#[post("/api/workflows/definitions/save", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn save_workflow_definition(
    request: SaveWorkflow,
) -> Result<WorkflowView, ServerFnError> {
    let resources = crate::resources::current().map_err(|_| unavailable())?;
    kanto_runtime::workflows::save(&resources.store.database, &principal, request)
        .await
        .map_err(error)
}

#[post("/api/workflows/definitions/retire", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn retire_workflow_definition(
    reference: Reference,
) -> Result<WorkflowView, ServerFnError> {
    let resources = crate::resources::current().map_err(|_| unavailable())?;
    kanto_runtime::workflows::retire(&resources.store.database, &principal, reference)
        .await
        .map_err(error)
}

/// Newest-first captured runs. Ownership is checked by the runtime query; a page
/// never widens scope.
#[post("/api/workflows/runs/list", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn list_workflow_runs(
    before: Option<WorkflowRunCursor>,
) -> Result<WorkflowRunPage, ServerFnError> {
    let resources = crate::resources::current().map_err(|_| unavailable())?;
    kanto_runtime::workflows::list_runs(&resources.store.database, &principal, before)
        .await
        .map_err(error)
}

fn unavailable() -> ServerFnError {
    error(kanto_runtime::workflows::Failure::Unavailable)
}
fn error(failure: kanto_runtime::workflows::Failure) -> ServerFnError {
    use kanto_runtime::workflows::Failure;
    let code = match &failure {
        Failure::Invalid(_) => 400,
        Failure::Forbidden => 403,
        Failure::Conflict => 409,
        Failure::Unavailable => 503,
    };
    ServerFnError::ServerError {
        code,
        message: failure.to_string(),
        details: None,
    }
}

/// Returns the ordinary task handle after durable acceptance. The host's
/// existing dispatcher owns background startup; a lost reply never resubmits.
#[post("/api/workflows/runs/start", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>, caller: dioxus::server::axum::Extension<kanto_runtime::identity::caller::AuthenticatedCaller>)]
pub async fn start_workflow(
    input: StartWorkflow,
) -> Result<kanto_contracts::tasks::TaskHandle, ServerFnError> {
    kanto_runtime::tasks::validate(&input.task).map_err(|e| ServerFnError::ServerError {
        code: 400,
        message: e.to_string(),
        details: None,
    })?;
    let resources = crate::agent_runtime::run_context().await?;
    if caller.principal() != &*principal || !caller.runtime_matches(&resources) {
        return Err(ServerFnError::new(
            "This request is for a different machine.",
        ));
    }
    let context = resources
        .run_context()
        .with_authenticated_admission(caller.0);
    kanto_runtime::workflows::start(&context, &principal, input)
        .await
        .map_err(|e| ServerFnError::new(e.to_string()))
}

#[post("/api/workflows/runs/inspect", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn inspect_workflow_run(run_id: String) -> Result<WorkflowRunView, ServerFnError> {
    let resources = crate::resources::current().map_err(|_| unavailable())?;
    kanto_runtime::workflows::inspect(&resources.store.database, &principal, &run_id)
        .await
        .map_err(|e| ServerFnError::new(e.to_string()))
}

/// Pause and resume share one persisted flag on the existing run.
#[post("/api/workflows/runs/pause", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn pause_workflow_run(
    run_id: String,
    paused: bool,
) -> Result<WorkflowRunView, ServerFnError> {
    let resources = crate::resources::current().map_err(|_| unavailable())?;
    kanto_runtime::workflows::set_paused(&resources.store.database, &principal, &run_id, paused)
        .await
        .map_err(|e| ServerFnError::new(e.to_string()))
}

#[post("/api/workflows/runs/stop", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn stop_workflow_run(run_id: String) -> Result<WorkflowRunView, ServerFnError> {
    let resources = crate::agent_runtime::run_context().await?;
    kanto_runtime::workflows::stop(&resources.run_context(), &principal, &run_id)
        .await
        .map_err(|e| ServerFnError::new(e.to_string()))
}

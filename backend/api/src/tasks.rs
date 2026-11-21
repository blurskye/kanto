//! Exposes authenticated submission, listing, inspection and cancellation of executable tasks.
//! `submit_task`, `list_tasks`, `inspect_task` and `cancel_task` are the main entry points.
//! It does not prepare execution settings or run a dispatcher;
//! `kanto_runtime::runs::admission` prepares tasks and runtime task owners dispatch them.
pub mod controls;
#[cfg(feature = "server")]
use dioxus::prelude::dioxus_server;
use dioxus::prelude::{dioxus_fullstack, post, ServerFnError};
use kanto_contracts::tasks::{SubmitTask, TaskHandle, TaskPage, TaskView};

#[cfg(feature = "server")]
fn error(e: impl std::fmt::Display) -> ServerFnError {
    ServerFnError::new(e.to_string())
}

// Keep this literal aligned with contracts::daemon::admission::SUBMIT_TASK.
#[post("/api/v2/tasks/submit", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>, caller: dioxus::server::axum::Extension<kanto_runtime::identity::caller::AuthenticatedCaller>)]
pub async fn submit_task(input: SubmitTask) -> Result<TaskHandle, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let resources = crate::agent_runtime::run_context().await?;
        if caller.principal() != &*principal || !caller.runtime_matches(&resources) {
            return Err(ServerFnError::ServerError {
                code: 403,
                message: "Task caller does not match this installed runtime.".into(),
                details: None,
            });
        }
        // Common runtime admission owns the original caller/lifecycle
        // reservation; the atomic task writer independently rechecks it.
        let context = resources
            .run_context()
            .with_authenticated_admission(caller.0);
        kanto_runtime::runs::admission::validate_intent(&input.request).map_err(|message| {
            ServerFnError::ServerError {
                message,
                code: 400,
                details: None,
            }
        })?;
        // Common runtime preparation resolves the caller's bot and project
        // authority and freezes them; task admission then creates an independent
        // conversation, never copying the caller's transcript or all its files.
        let handle = kanto_runtime::runs::admission::admit_task(&context, &principal, &input)
            .await
            .map_err(error)?;
        // Dispatch is discovered from durable state by the host. A lost reply or
        // dropped frontend neither removes that intent nor starts a second run.
        return Ok(handle);
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = input;
        Err(ServerFnError::new("Backend unavailable."))
    }
}

#[post("/api/tasks/list", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn list_tasks(before_task_id: Option<i64>) -> Result<TaskPage, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let c = crate::agent_runtime::run_context().await?;
        let c = c.run_context();
        return kanto_runtime::tasks::list(c.database, &principal, before_task_id)
            .await
            .map_err(error);
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = before_task_id;
        Err(ServerFnError::new("Backend unavailable."))
    }
}

#[post("/api/tasks/inspect", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn inspect_task(task_id: i64) -> Result<TaskView, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let c = crate::agent_runtime::run_context().await?;
        let c = c.run_context();
        return kanto_runtime::tasks::inspect(c.database, &principal, task_id)
            .await
            .map_err(error);
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = task_id;
        Err(ServerFnError::new("Backend unavailable."))
    }
}

#[post("/api/tasks/cancel", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn cancel_task(task_id: i64) -> Result<TaskView, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let c = crate::agent_runtime::run_context().await?;
        let c = c.run_context();
        return kanto_runtime::tasks::cancel(c.database, &principal, task_id)
            .await
            .map_err(error);
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = task_id;
        Err(ServerFnError::new("Backend unavailable."))
    }
}

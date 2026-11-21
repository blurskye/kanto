//! Authenticated chat-owned background command controls.
use dioxus::prelude::*;
use kanto_contracts::tools::project::{BackgroundJob, JobOutput};

#[post("/api/conversations/jobs", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn list_background_jobs(chat_id: i64) -> Result<Vec<BackgroundJob>, ServerFnError> {
    #[cfg(all(feature = "server", target_os = "linux"))]
    {
        let resources =
            crate::resources::current().map_err(|e| ServerFnError::new(e.to_string()))?;
        kanto_runtime::execution::command::jobs::list(
            &resources.store.database,
            &principal,
            chat_id,
        )
        .await
        .map_err(|_| ServerFnError::ServerError {
            code: 403,
            message: "Background commands are not authorized for this chat.".into(),
            details: None,
        })
    }
    #[cfg(not(all(feature = "server", target_os = "linux")))]
    {
        let _ = chat_id;
        Err(ServerFnError::new(
            "Background commands are unavailable on this runtime.",
        ))
    }
}

#[post("/api/conversations/jobs/stop", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn stop_background_job(chat_id: i64, job_id: String) -> Result<JobOutput, ServerFnError> {
    #[cfg(all(feature = "server", target_os = "linux"))]
    {
        let resources =
            crate::resources::current().map_err(|e| ServerFnError::new(e.to_string()))?;
        kanto_runtime::execution::command::jobs::authorize_job(
            &resources.store.database,
            &principal,
            chat_id,
            &job_id,
        )
        .await
        .map_err(|_| ServerFnError::ServerError {
            code: 403,
            message: "You can't control this background command.".into(),
            details: None,
        })?;
        kanto_runtime::execution::command::jobs::stop(
            &resources.store.database,
            &resources.handles,
            &principal,
            chat_id,
            &job_id,
        )
        .await
        .map_err(|e| ServerFnError::new(e.to_string()))
    }
    #[cfg(not(all(feature = "server", target_os = "linux")))]
    {
        let _ = (chat_id, job_id);
        Err(ServerFnError::new(
            "Background commands are unavailable on this runtime.",
        ))
    }
}

#[cfg(all(test, feature = "server", target_os = "linux"))]
mod tests;

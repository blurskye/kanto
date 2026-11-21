//! Authenticated original composer identity. Only runtime's winning admission
//! starts execution; receipt/status observations never start or retransmit.
#[cfg(feature = "server")]
use crate::auth::http::HttpState;
use dioxus::prelude::*;
#[cfg(feature = "server")]
use dioxus::server::axum::Extension;
use kanto_contracts::runs::submissions::{
    ComposerAdmission, ComposerSubmissionReference, ComposerSubmissionStatus, RetryOutcome,
    RetryRequest, SubmitComposerRun,
};
#[cfg(feature = "server")]
use kanto_runtime::{identity::caller::AuthenticatedCaller, identity::Principal};

// Keep literals aligned with contracts::daemon::admission. Missing support must
// never fall back to the historical non-deduplicating start route.
#[post("/api/v3/agent/composer/submit", principal: Extension<Principal>, state: Extension<HttpState>, caller: Extension<AuthenticatedCaller>)]
pub async fn submit_original_composer(
    submitted: SubmitComposerRun,
) -> Result<ComposerAdmission, ServerFnError> {
    #[cfg(feature = "server")]
    {
        if !submitted.reference.is_valid() {
            return Err(reject(400, "Invalid composer submission identity."));
        }
        kanto_runtime::runs::admission::validate_intent(&submitted.intent)
            .map_err(|message| reject(400, &message))?;
        let resources = crate::resources::current().map_err(super::server_error)?;
        if !caller.runtime_matches(&resources)
            || caller.principal() != &principal.0
            || state.data_dir != resources.data_dir
            || submitted.reference.runtime_id != state.runtime_id
        {
            return Err(reject(403, "Composer caller no longer owns this runtime."));
        }
        // Runtime freezes the real saved installed instruction/tool bundles in its writer.
        let context = resources
            .run_context()
            .with_authenticated_admission(caller.0);
        kanto_runtime::runs::admission::submissions::admit_original_composer_submission(
            &context,
            &principal,
            &state.runtime_id,
            submitted,
        )
        .await
        .map_err(admission_error)
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = submitted;
        Err(ServerFnError::new("Backend unavailable."))
    }
}

#[post("/api/v3/agent/composer/submission/status", principal: Extension<Principal>, state: Extension<HttpState>, caller: Extension<AuthenticatedCaller>)]
pub async fn original_composer_status(
    reference: ComposerSubmissionReference,
) -> Result<ComposerSubmissionStatus, ServerFnError> {
    #[cfg(feature = "server")]
    {
        if !reference.is_valid() {
            return Err(reject(400, "Invalid composer submission identity."));
        }
        let resources = crate::resources::current().map_err(super::server_error)?;
        if !caller.runtime_matches(&resources)
            || caller.principal() != &principal.0
            || state.data_dir != resources.data_dir
            || reference.runtime_id != state.runtime_id
        {
            return Err(reject(403, "Composer caller no longer owns this runtime."));
        }
        let context = resources
            .run_context()
            .with_authenticated_admission(caller.0);
        kanto_runtime::runs::admission::submissions::original_composer_submission_status(
            &context,
            &principal,
            &state.runtime_id,
            &reference,
        )
        .await
        .map_err(admission_error)
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = reference;
        Err(ServerFnError::new("Backend unavailable."))
    }
}

#[cfg(feature = "server")]
fn reject(status: u16, message: &str) -> ServerFnError {
    if let Ok(code) = dioxus::fullstack::StatusCode::from_u16(status) {
        dioxus::fullstack::FullstackContext::commit_http_status(code, Some(message.to_owned()));
    }
    ServerFnError::ServerError {
        message: message.to_owned(),
        code: status,
        details: None,
    }
}
#[cfg(feature = "server")]
pub(super) fn admission_error(error: anyhow::Error) -> ServerFnError {
    use kanto_contracts::runs::submissions::{
        ComposerSubmissionConflict, ComposerSubmissionUnconfirmed,
    };
    if error.is::<ComposerSubmissionConflict>() {
        return reject(409, &ComposerSubmissionConflict.to_string());
    }
    if error.is::<ComposerSubmissionUnconfirmed>() {
        return reject(503, &ComposerSubmissionUnconfirmed.to_string());
    }
    if error.is::<kanto_runtime::runs::admission::ModelUnavailable>() {
        return reject(410, &error.to_string());
    }
    if kanto_runtime::runs::admission::is_refusal(&error) {
        return reject(400, &error.to_string());
    }
    super::server_error(error)
}

#[post("/api/v3/agent/run/retry", principal: Extension<Principal>, state: Extension<HttpState>, caller: Extension<AuthenticatedCaller>)]
pub async fn retry_run(request: RetryRequest) -> Result<RetryOutcome, ServerFnError> {
    #[cfg(feature = "server")]
    {
        retry_operation(request, principal, state, caller, false).await
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = request;
        Err(ServerFnError::new("Backend unavailable."))
    }
}

#[post("/api/v3/agent/run/retry/status", principal: Extension<Principal>, state: Extension<HttpState>, caller: Extension<AuthenticatedCaller>)]
pub async fn retry_status(request: RetryRequest) -> Result<RetryOutcome, ServerFnError> {
    #[cfg(feature = "server")]
    {
        retry_operation(request, principal, state, caller, true).await
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = request;
        Err(ServerFnError::new("Backend unavailable."))
    }
}

#[cfg(feature = "server")]
async fn retry_operation(
    request: RetryRequest,
    principal: Extension<Principal>,
    state: Extension<HttpState>,
    caller: Extension<AuthenticatedCaller>,
    read_only: bool,
) -> Result<RetryOutcome, ServerFnError> {
    use kanto_runtime::runs::admission::retry;
    let resources = crate::resources::current().map_err(super::server_error)?;
    if !caller.runtime_matches(&resources)
        || caller.principal() != &principal.0
        || state.data_dir != resources.data_dir
        || request.runtime_id != state.runtime_id
    {
        return Err(reject(403, "Open this chat on the right machine."));
    }
    let context = resources
        .run_context()
        .with_authenticated_admission(caller.0);
    let result = if read_only {
        retry::status(&context, &principal, &state.runtime_id, &request).await
    } else {
        retry::admit(&context, &principal, &state.runtime_id, request).await
    };
    result.map_err(|error| {
        if error.is::<retry::Unconfirmed>() {
            reject(503, &error.to_string())
        } else {
            super::server_error(error)
        }
    })
}

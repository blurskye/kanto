//! Exposes authenticated hook configuration, activity and explicit test requests.
//! `list_hooks`, `save_hook`, `enable_hook`, `preview_hook_test` and `test_hook`
//! pass verified callers and installed effect adapters to the runtime.
//! It does not expose raw commands or implement hook dispatch;
//! `kanto_runtime::hooks` and `hooks_effects` own the rules and effects.
#[cfg(feature = "server")]
use crate::auth::http::{ContinuationAuthority, HttpState, VerifiedDevice};
use dioxus::prelude::*;
#[cfg(feature = "server")]
use dioxus::server::axum::{http::HeaderMap, Extension};
use kanto_contracts::hooks::*;
#[cfg(feature = "server")]
use kanto_runtime::{hooks::HookInstallation, identity::Principal};

#[post("/api/hooks/identity", principal: Extension<Principal>)]
pub async fn hook_identity() -> Result<String, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = crate::resources::store().await.map_err(error)?;
        kanto_runtime::hooks::list(&store.database, &principal)
            .await
            .map_err(error)?;
        Ok(kanto_runtime::hooks::new_identity())
    }
    #[cfg(not(feature = "server"))]
    unreachable!("authenticated backend operation")
}

#[post("/api/hooks/list", principal: Extension<Principal>)]
pub async fn list_hooks() -> Result<Vec<HookDefinition>, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = crate::resources::store().await.map_err(error)?;
        kanto_runtime::hooks::list(&store.database, &principal)
            .await
            .map_err(error)
    }
    #[cfg(not(feature = "server"))]
    unreachable!("authenticated backend operation")
}
#[post("/api/hooks/save", principal: Extension<Principal>)]
pub async fn save_hook(request: HookSaveRequest) -> Result<HookDefinition, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = crate::resources::store().await.map_err(error)?;
        kanto_runtime::hooks::save(&store.database, &principal, request)
            .await
            .map_err(error)
    }
    #[cfg(not(feature = "server"))]
    unreachable!("authenticated backend operation")
}
#[post("/api/hooks/enable", principal: Extension<Principal>, installation: Option<Extension<HookInstallation>>)]
pub async fn enable_hook(request: HookEnableRequest) -> Result<HookDefinition, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = crate::resources::store().await.map_err(error)?;
        let installation = installation.map(|v| v.0).unwrap_or_default();
        kanto_runtime::hooks::enable(&store.database, &principal, request, &installation)
            .await
            .map_err(error)
    }
    #[cfg(not(feature = "server"))]
    unreachable!("authenticated backend operation")
}
#[post("/api/hooks/delete", principal: Extension<Principal>)]
pub async fn delete_hook(request: HookDeleteRequest) -> Result<(), ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = crate::resources::store().await.map_err(error)?;
        kanto_runtime::hooks::delete(&store.database, &principal, request)
            .await
            .map_err(error)
    }
    #[cfg(not(feature = "server"))]
    unreachable!("authenticated backend operation")
}
#[post("/api/hooks/duplicate", principal: Extension<Principal>)]
pub async fn duplicate_hook(
    request: HookDuplicateRequest,
) -> Result<HookDefinition, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = crate::resources::store().await.map_err(error)?;
        kanto_runtime::hooks::duplicate(&store.database, &principal, request)
            .await
            .map_err(error)
    }
    #[cfg(not(feature = "server"))]
    unreachable!("authenticated backend operation")
}
#[post("/api/hooks/import", principal: Extension<Principal>)]
pub async fn import_hooks(
    request: HookImportRequest,
) -> Result<Vec<HookDefinition>, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = crate::resources::store().await.map_err(error)?;
        kanto_runtime::hooks::import(&store.database, &principal, request)
            .await
            .map_err(error)
    }
    #[cfg(not(feature = "server"))]
    unreachable!("authenticated backend operation")
}
#[post("/api/hooks/activity", principal: Extension<Principal>)]
pub async fn hook_activity(
    request: HookActivityRequest,
) -> Result<HookActivityPage, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = crate::resources::store().await.map_err(error)?;
        kanto_runtime::hooks::activity(&store.database, &principal, request)
            .await
            .map_err(error)
    }
    #[cfg(not(feature = "server"))]
    unreachable!("authenticated backend operation")
}
#[post("/api/hooks/test/preview", principal: Extension<Principal>, installation: Option<Extension<HookInstallation>>)]
pub async fn preview_hook_test(
    id: String,
    expected_revision: i64,
) -> Result<HookTestPreview, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = crate::resources::store().await.map_err(error)?;
        let installation = installation.map(|v| v.0).unwrap_or_default();
        kanto_runtime::hooks::preview_test(
            &store.database,
            &principal,
            id,
            expected_revision,
            &installation,
        )
        .await
        .map_err(error)
    }
    #[cfg(not(feature = "server"))]
    unreachable!("authenticated backend operation")
}
#[post("/api/hooks/test", principal: Extension<Principal>, state: Extension<HttpState>, headers: HeaderMap, device: Option<Extension<VerifiedDevice>>, installation: Option<Extension<HookInstallation>>)]
pub async fn test_hook(request: HookTestRequest) -> Result<HookGateView, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let resources = crate::resources::current().map_err(error)?;
        let captured = ContinuationAuthority::capture(
            state.0,
            headers,
            principal.0.clone(),
            device.map(|v| v.0),
        );
        let live: kanto_runtime::projects::effect::LiveAuthority = std::sync::Arc::new(move || {
            let captured = captured.clone();
            Box::pin(async move { captured.revalidate().await })
        });
        let installation = installation.map(|v| v.0).unwrap_or_default();
        kanto_runtime::hooks::test(&resources, &principal, request, &installation, live)
            .await
            .map_err(|error| {
                let refused = error
                    .downcast_ref::<kanto_runtime::hooks::TestRefused>()
                    .is_some();
                ServerFnError::ServerError {
                    code: if refused { 409 } else { 503 },
                    message: if refused {
                        error.to_string()
                    } else {
                        "Couldn't confirm the hook test. Inspect Activity before testing again."
                            .into()
                    },
                    details: None,
                }
            })
    }
    #[cfg(not(feature = "server"))]
    unreachable!("authenticated backend operation")
}
#[cfg(feature = "server")]
fn error(_: anyhow::Error) -> ServerFnError {
    // Driver/process bodies are never rendered/logged. Typed support preview is
    // the safe explanatory path; retained forms survive conflicts and denials.
    ServerFnError::ServerError {
        code: 409,
        message: "Couldn't save the hook. Your edits were kept; reload and try again.".into(),
        details: None,
    }
}

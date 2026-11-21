//! Exposes saved options for a selected model-settings target.
//! `load_model_settings` and `save_model_settings` pass the verified user and
//! target or revision-checked request to the runtime.
//! It does not validate provider options or persist them itself;
//! `kanto_runtime::configuration::model_settings` owns those rules.
use dioxus::prelude::*;
use kanto_contracts::providers::model_settings::*;

#[post("/api/app/model-settings/load", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn load_model_settings(
    target: ModelSettingsTarget,
) -> Result<ModelSettingsView, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = crate::resources::store().await.map_err(public_error)?;
        kanto_runtime::configuration::model_settings::load(
            &store.database,
            principal.user_id(),
            target,
        )
        .await
        .map_err(public_error)
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = target;
        unreachable!("generated transport")
    }
}
#[post("/api/app/model-settings/save", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn save_model_settings(
    request: SaveModelSettings,
) -> Result<ModelSettingsView, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = crate::resources::store().await.map_err(public_error)?;
        kanto_runtime::configuration::model_settings::save(
            &store.database,
            principal.user_id(),
            request,
        )
        .await
        .map_err(public_error)
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = request;
        unreachable!("generated transport")
    }
}
#[post("/api/app/model-settings/account/load", caller: dioxus::server::axum::Extension<kanto_runtime::identity::caller::AuthenticatedCaller>)]
pub async fn load_account_model_settings(
    target: AccountModelSettingsTarget,
) -> Result<AccountModelSettingsView, ServerFnError> {
    #[cfg(feature = "server")]
    {
        kanto_runtime::configuration::model_settings::load_account(&caller, target)
            .await
            .map_err(public_error)
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = target;
        unreachable!("generated transport")
    }
}

#[post("/api/app/model-settings/account/save", caller: dioxus::server::axum::Extension<kanto_runtime::identity::caller::AuthenticatedCaller>)]
pub async fn save_account_model_settings(
    request: SaveAccountModelSettings,
) -> Result<AccountModelSettingsView, ServerFnError> {
    #[cfg(feature = "server")]
    {
        kanto_runtime::configuration::model_settings::save_account(&caller, request)
            .await
            .map_err(public_error)
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = request;
        unreachable!("generated transport")
    }
}

#[cfg(feature = "server")]
fn public_error(error: anyhow::Error) -> ServerFnError {
    use kanto_runtime::configuration::model_settings::Failure;
    let (code, message) = match error.downcast_ref::<Failure>() {
        Some(Failure::Conflict) => (409, error.to_string()),
        Some(Failure::Invalid(_)) => (400, error.to_string()),
        Some(Failure::Unavailable) => (409, "Model settings target is unavailable.".into()),
        None if error.is::<kanto_runtime::providers::accounts::scoped::ScopeDenied>() => {
            (403, "Model settings are not authorized.".into())
        }
        None => (
            503,
            "Couldn't confirm the model settings. Your edits were kept.".into(),
        ),
    };
    ServerFnError::ServerError {
        code,
        message,
        details: None,
    }
}

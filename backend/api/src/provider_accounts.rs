//! Exposes provider account connection, OAuth, catalog refresh, usage and first-start owner setup.
//! `connect_provider_account`, `start_provider_oauth`, `list_provider_accounts`,
//! `refresh_provider_account` and `complete_provider_setup` are the main entry points.
//! It does not implement provider authentication protocols or credential storage;
//! runtime provider, identity and credential owners perform those operations.

#[cfg(feature = "server")]
use dioxus::prelude::dioxus_server;
use dioxus::prelude::{dioxus_fullstack, post, ServerFnError};
use kanto_contracts::providers::catalog::AccountCatalog;

use kanto_contracts::providers::{accounts::ProviderAccountView, usage::ProviderUsageView};

pub use kanto_contracts::providers::accounts::{
    AccountOperationPage, AccountOperationView, AccountRefreshView, ConnectProviderAccountRequest,
    OAuthAttemptView, OAuthStartIntent, RefreshProviderAccountRequest,
    UpdateProviderAccountRequest,
};

pub use kanto_contracts::identity::InitializeRuntimeRequest;

#[post("/api/provider/oauth/start", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>, caller: dioxus::server::axum::Extension<kanto_runtime::identity::caller::AuthenticatedCaller>)]
pub async fn start_provider_oauth(
    request: OAuthStartIntent,
) -> Result<OAuthAttemptView, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = ready_store(&principal).await?;
        let credentials = crate::resources::credentials().map_err(server_error)?;
        let attempt = kanto_runtime::providers::accounts::service::start_oauth(
            &store.database,
            &credentials,
            store.provider_operations.clone(),
            principal.user_id(),
            request.clone(),
            caller.0,
        )
        .await
        .map_err(server_error)?;
        if !request.matches_acknowledgement(&attempt) {
            return Err(provider_change_unconfirmed());
        }
        return Ok(attempt);
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = request;
        unreachable!("the generated client invokes the backend")
    }
}

#[post("/api/provider/oauth/redirect", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>, caller: dioxus::server::axum::Extension<kanto_runtime::identity::caller::AuthenticatedCaller>)]
pub async fn submit_provider_oauth_redirect(
    attempt_id: String,
    redirect_url: String,
) -> Result<(), ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = ready_store(&principal).await?;
        return kanto_runtime::providers::accounts::service::submit_oauth_redirect(
            &store.database,
            principal.user_id(),
            &attempt_id,
            &redirect_url,
            &caller,
        )
        .await
        .map_err(server_error);
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = (attempt_id, redirect_url);
        unreachable!("the generated client invokes the backend")
    }
}

#[post("/api/provider/oauth/status", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn provider_oauth_status(attempt_id: String) -> Result<OAuthAttemptView, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = ready_store(&principal).await?;
        return kanto_runtime::providers::accounts::service::oauth_status(
            &store.database,
            principal.user_id(),
            &attempt_id,
        )
        .await
        .map_err(server_error);
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = attempt_id;
        unreachable!("the generated client invokes the backend")
    }
}

#[post("/api/provider/accounts/list", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn list_provider_accounts(
    provider_id: String,
) -> Result<Vec<ProviderAccountView>, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = ready_store(&principal).await?;
        return kanto_runtime::providers::accounts::service::list_account_views(
            &store.database,
            principal.user_id(),
            &provider_id,
        )
        .await
        .map_err(server_error);
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = provider_id;
        unreachable!("the generated client invokes the backend")
    }
}

#[post("/api/provider/accounts/connect", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>, caller: dioxus::server::axum::Extension<kanto_runtime::identity::caller::AuthenticatedCaller>)]
pub async fn connect_provider_account(
    request: ConnectProviderAccountRequest,
) -> Result<ProviderAccountView, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = ready_store(&principal).await?;
        let credentials = crate::resources::credentials().map_err(server_error)?;
        if !std::sync::Arc::ptr_eq(credentials.operations(), &store.provider_operations) {
            return Err(ServerFnError::new(
                "This provider sign-in belongs to a different account.",
            ));
        }
        // Runtime captures proxy custody BEFORE taking this shared rotation lock.
        let connected = kanto_runtime::providers::accounts::service::connect_account(
            &store.database,
            &credentials,
            principal.user_id(),
            &request,
            &caller,
        )
        .await
        .map_err(server_error)?;
        return Ok(ProviderAccountView {
            region: connected.region,
            method: connected.method,
            connection_message: None,
            revision: Some(connected.revision),
            operation_id: Some(connected.operation_id),
            claim_required: false,
            id: connected.id,
            provider_id: connected.provider_id,
            label: connected.label,
            enabled: connected.enabled,
            credential_present: connected.credential_present,
            signed_in_as: None,
            plan: None,
        });
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = request;
        unreachable!("the generated client invokes the backend")
    }
}

#[post("/api/provider/accounts/update", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>, caller: dioxus::server::axum::Extension<kanto_runtime::identity::caller::AuthenticatedCaller>)]
pub async fn update_provider_account(
    request: UpdateProviderAccountRequest,
) -> Result<ProviderAccountView, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = ready_store(&principal).await?;
        // Runtime owns the SAME custody mutex and scoped metadata writer.
        return kanto_runtime::providers::accounts::service::update_account(
            &store.database,
            principal.user_id(),
            &request,
            &caller,
        )
        .await
        .map_err(server_error);
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = request;
        unreachable!("the generated client invokes the backend")
    }
}

#[post("/api/provider/accounts/delete", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn delete_provider_account(
    provider_id: String,
    account_id: String,
) -> Result<(), ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = ready_store(&principal).await?;
        let _operation = operation(&store)?;
        let credentials = crate::resources::credentials().map_err(server_error)?;
        let data_dir = crate::resources::data_dir().map_err(server_error)?;
        return kanto_runtime::providers::accounts::service::delete_account(
            &store.database,
            &credentials,
            principal.user_id(),
            &provider_id,
            &account_id,
            &data_dir,
        )
        .await
        .map_err(server_error);
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = (provider_id, account_id);
        unreachable!("the generated client invokes the backend")
    }
}

#[post("/api/provider/accounts/refresh", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>, caller: dioxus::server::axum::Extension<kanto_runtime::identity::caller::AuthenticatedCaller>)]
pub async fn refresh_provider_account(
    request: RefreshProviderAccountRequest,
) -> Result<AccountRefreshView, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = ready_store(&principal).await?;
        let credentials = crate::resources::credentials().map_err(server_error)?;
        if !std::sync::Arc::ptr_eq(credentials.operations(), &store.provider_operations) {
            return Err(ServerFnError::new(
                "This provider sign-in belongs to a different account.",
            ));
        }
        return kanto_runtime::providers::accounts::service::refresh_account(
            &store.database,
            &credentials,
            principal.user_id(),
            &request.provider_id,
            &request.account_id,
            &request.operation_id,
            request.expected_revision,
            &caller,
        )
        .await
        .map_err(server_error);
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = request;
        unreachable!("the generated client invokes the backend")
    }
}

#[post("/api/provider/accounts/operation", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn provider_account_operation_status(
    id: String,
) -> Result<AccountOperationView, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = ready_store(&principal).await?;
        return kanto_runtime::providers::accounts::service::account_operation_status(
            &store.database,
            principal.user_id(),
            &id,
        )
        .await
        .map_err(server_error);
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = id;
        unreachable!("the generated client invokes the backend")
    }
}

#[post("/api/provider/accounts/operations", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn pending_provider_account_operations() -> Result<AccountOperationPage, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = ready_store(&principal).await?;
        return kanto_runtime::providers::accounts::service::pending_account_operations(
            &store.database,
            principal.user_id(),
        )
        .await
        .map_err(server_error);
    }
    #[cfg(not(feature = "server"))]
    unreachable!("the generated client invokes the backend")
}

#[post("/api/provider/models", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn list_provider_models(
    provider_id: String,
    account_id: String,
) -> Result<AccountCatalog, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = ready_store(&principal).await?;
        return kanto_runtime::providers::accounts::service::list_models(
            &store.database,
            principal.user_id(),
            &provider_id,
            &account_id,
        )
        .await
        .map_err(server_error);
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = (provider_id, account_id);
        unreachable!("the generated client invokes the backend")
    }
}

#[post("/api/provider/usage", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn load_provider_usage(
    provider_id: String,
    account_id: String,
) -> Result<ProviderUsageView, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = ready_store(&principal).await?;
        return kanto_runtime::providers::accounts::service::load_usage(
            &store.database,
            principal.user_id(),
            &provider_id,
            &account_id,
        )
        .await
        .map_err(server_error);
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = (provider_id, account_id);
        unreachable!("the generated client invokes the backend")
    }
}

#[post("/api/provider/setup/status", state: dioxus::server::axum::Extension<crate::auth::http::HttpState>)]
pub async fn provider_setup_status() -> Result<bool, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let initialized = state
            .identity
            .owner_configured()
            .await
            .map_err(server_error)?;
        if !initialized {
            state
                .identity
                .ensure_initialization_token(&state.data_dir)
                .map_err(server_error)?;
        }
        return Ok(initialized);
    }
    #[cfg(not(feature = "server"))]
    unreachable!("the generated client invokes the backend")
}

#[post("/api/provider/setup/complete", state: dioxus::server::axum::Extension<crate::auth::http::HttpState>)]
pub async fn complete_provider_setup(
    request: InitializeRuntimeRequest,
) -> Result<crate::auth::LoginResponse, ServerFnError> {
    #[cfg(feature = "server")]
    {
        // First-owner setup has no provider operation to inspect, so its own
        // validation messages are shown as they are.
        let user_id = state
            .identity
            .initialize(
                &state.data_dir,
                &request.initialization_token,
                &request.username,
                &request.password,
                now(),
            )
            .await
            .map_err(setup_error)?;
        let session = state
            .identity
            .issue_session(&user_id, now())
            .await
            .map_err(|_| ServerFnError::new("Account created. Sign in with it."))?;
        return crate::auth::session_response(&state, session);
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = request;
        unreachable!("the generated client invokes the backend")
    }
}

#[cfg(feature = "server")]
async fn ready_store(
    principal: &kanto_runtime::identity::Principal,
) -> Result<kanto_runtime::storage::installed::DurableStore, ServerFnError> {
    let store = crate::resources::store().await.map_err(server_error)?;
    kanto_runtime::providers::accounts::scoped::provider_principal(
        &store.database,
        principal.user_id(),
    )
    .await
    .map_err(server_error)?;
    if !store
        .identity()
        .owner_configured()
        .await
        .map_err(server_error)?
    {
        return Err(ServerFnError::new("Finish setup first."));
    }
    Ok(store)
}

#[cfg(feature = "server")]
fn operation(
    store: &kanto_runtime::storage::installed::DurableStore,
) -> Result<tokio::sync::MutexGuard<'_, ()>, ServerFnError> {
    store
        .provider_operations
        .try_lock()
        .map_err(|_| ServerFnError::ServerError {
            code: 409,
            message: "A provider credential operation is in progress; cached data was kept.".into(),
            details: None,
        })
}
#[post("/api/provider/accounts/claim", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn claim_provider_account(
    provider_id: String,
    account_id: String,
) -> Result<(), ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = ready_store(&principal).await?;
        let _operation = operation(&store)?;
        return kanto_runtime::providers::accounts::service::claim_account(
            &store.database,
            principal.user_id(),
            &provider_id,
            &account_id,
        )
        .await
        .map_err(server_error);
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = (provider_id, account_id);
        unreachable!("the generated client invokes the backend")
    }
}

#[cfg(feature = "server")]
fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

/// Setup validation messages are shown as they are. Filesystem failures carry path
/// detail, so they get a generic message. The API crate has no sqlx dependency, so
/// database driver text is not filtered here.
#[cfg(feature = "server")]
fn setup_error(error: anyhow::Error) -> ServerFnError {
    if error.is::<kanto_runtime::identity::SetupCodeRejected>() {
        ServerFnError::ServerError {
            code: 401,
            message: error.to_string(),
            details: None,
        }
    } else if error.downcast_ref::<std::io::Error>().is_some() {
        ServerFnError::new("Setup could not be completed. Try again.")
    } else {
        ServerFnError::new(error.to_string())
    }
}

#[cfg(feature = "server")]
fn server_error(error: impl Into<anyhow::Error>) -> ServerFnError {
    let error = error.into();
    if let Some(refusal) =
        error.downcast_ref::<kanto_runtime::providers::accounts::service::AccountRefused>()
    {
        return ServerFnError::ServerError {
            code: 422,
            message: refusal.to_string(),
            details: None,
        };
    }
    if error.is::<kanto_runtime::providers::accounts::scoped::ScopeDenied>() {
        return ServerFnError::ServerError {
            code: 403,
            message: "Provider resource is not authorized.".into(),
            details: None,
        };
    }
    provider_change_unconfirmed()
}

#[cfg(feature = "server")]
fn provider_change_unconfirmed() -> ServerFnError {
    ServerFnError::new("Couldn't confirm the provider change. Reload to check before trying again.")
}

#[cfg(all(test, feature = "server", feature = "native-client", unix))]
mod scope_tests;

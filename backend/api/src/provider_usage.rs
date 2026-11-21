//! Exposes provider usage reports, request pages, account summaries and banked-reset operations.
//! `usage_report`, `usage_requests`, `usage_accounts` and `inspect_reset` read
//! the authenticated user's runtime records. Reset refresh, redemption and check are caller-bound
//! runtime flows in `providers::resets::manual`; this module only maps their typed refusals.
#[cfg(feature = "server")]
use dioxus::prelude::dioxus_server;
use dioxus::prelude::{dioxus_fullstack, post, ServerFnError};
use kanto_contracts::providers::usage::reporting::*;

#[post("/api/provider/usage/report", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn usage_report(query: UsageQuery) -> Result<UsageReport, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = crate::resources::store().await.map_err(error)?;
        return report_for(&store.database, &principal, query).await;
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = query;
        unreachable!("generated client invokes backend")
    }
}
#[post("/api/provider/usage/requests", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn usage_requests(query: UsageQuery) -> Result<RequestPage, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = crate::resources::store().await.map_err(error)?;
        return requests_for(&store.database, &principal, query).await;
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = query;
        unreachable!("generated client invokes backend")
    }
}
#[post("/api/provider/usage/accounts", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn usage_accounts() -> Result<Vec<AccountUsage>, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = crate::resources::store().await.map_err(error)?;
        return accounts_for(&store.database, &principal).await;
    }
    #[cfg(not(feature = "server"))]
    {
        unreachable!("generated client invokes backend")
    }
}
#[post("/api/provider/reset/inspect", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn inspect_reset(operation_id: String) -> Result<Option<ResetOperation>, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = crate::resources::store().await.map_err(error)?;
        scope(&store.database, &principal).await?;
        return kanto_runtime::providers::resets::ResetOwner::new(store.database)
            .inspect(principal.user_id(), &operation_id)
            .await
            .map_err(error);
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = operation_id;
        unreachable!("generated client invokes backend")
    }
}
#[post("/api/provider/reset/refresh", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>, caller: dioxus::server::axum::Extension<kanto_runtime::identity::caller::AuthenticatedCaller>)]
pub async fn refresh_reset_quota(
    request: RefreshResetQuota,
) -> Result<kanto_contracts::providers::quota::SubjectSnapshot, ServerFnError> {
    #[cfg(feature = "server")]
    {
        reset_caller(&*principal, &*caller).await?;
        return kanto_runtime::providers::resets::manual::refresh_quota(
            &*caller,
            &request.provider_id,
            &request.account_id,
        )
        .await
        .map_err(reset_error);
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = request;
        unreachable!("generated client invokes backend")
    }
}
#[post("/api/provider/reset/redeem", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>, caller: dioxus::server::axum::Extension<kanto_runtime::identity::caller::AuthenticatedCaller>)]
pub async fn redeem_reset(request: RedeemReset) -> Result<ResetOperation, ServerFnError> {
    #[cfg(feature = "server")]
    {
        reset_caller(&*principal, &*caller).await?;
        return kanto_runtime::providers::resets::manual::redeem(&*caller, request)
            .await
            .map_err(reset_error);
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = request;
        unreachable!("generated client invokes backend")
    }
}
#[post("/api/provider/reset/check", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>, caller: dioxus::server::axum::Extension<kanto_runtime::identity::caller::AuthenticatedCaller>)]
pub async fn check_reset(operation_id: String) -> Result<ResetOperation, ServerFnError> {
    #[cfg(feature = "server")]
    {
        reset_caller(&*principal, &*caller).await?;
        return kanto_runtime::providers::resets::manual::check(&*caller, &operation_id)
            .await
            .map_err(reset_error);
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = operation_id;
        unreachable!("generated client invokes backend")
    }
}

#[cfg(feature = "server")]
pub async fn report_for(
    database: &kanto_runtime::storage::db::Database,
    principal: &kanto_runtime::identity::Principal,
    query: UsageQuery,
) -> Result<UsageReport, ServerFnError> {
    scope(database, principal).await?;
    kanto_runtime::providers::usage_reporting::validate_query(&query).map_err(|_| {
        ServerFnError::ServerError {
            code: 422,
            message: "Use a valid bounded range (up to 90 days / 744 buckets) and filters.".into(),
            details: None,
        }
    })?;
    kanto_runtime::providers::usage_reporting::UsageReporting::new(database.clone())
        .report(principal.user_id(), query)
        .await
        .map_err(error)
}
#[cfg(feature = "server")]
pub async fn requests_for(
    database: &kanto_runtime::storage::db::Database,
    principal: &kanto_runtime::identity::Principal,
    query: UsageQuery,
) -> Result<RequestPage, ServerFnError> {
    scope(database, principal).await?;
    kanto_runtime::providers::usage_reporting::validate_query(&query).map_err(|_| {
        ServerFnError::ServerError {
            code: 422,
            message: "Use a valid bounded range and page cursor.".into(),
            details: None,
        }
    })?;
    kanto_runtime::providers::usage_reporting::UsageReporting::new(database.clone())
        .requests(principal.user_id(), query)
        .await
        .map_err(error)
}
#[cfg(feature = "server")]
pub async fn accounts_for(
    database: &kanto_runtime::storage::db::Database,
    principal: &kanto_runtime::identity::Principal,
) -> Result<Vec<AccountUsage>, ServerFnError> {
    scope(database, principal).await?;
    kanto_runtime::providers::usage_reporting::UsageReporting::new(database.clone())
        .accounts(principal.user_id())
        .await
        .map_err(error)
}
/// The reset flows run only for the verified caller of this runtime, never for a principal extension
/// alone. The original caller proof is rechecked again inside the runtime before each provider effect.
#[cfg(feature = "server")]
async fn reset_caller(
    principal: &kanto_runtime::identity::Principal,
    caller: &kanto_runtime::identity::caller::AuthenticatedCaller,
) -> Result<(), ServerFnError> {
    let resources = crate::agent_runtime::run_context().await?;
    if caller.principal() != principal || !caller.runtime_matches(&resources) {
        return Err(ServerFnError::ServerError {
            code: 403,
            message: "Reset caller does not match this runtime request.".into(),
            details: None,
        });
    }
    Ok(())
}
/// Typed refusals become status codes with their safe message. Any other error stays hidden.
#[cfg(feature = "server")]
fn reset_error(source: anyhow::Error) -> ServerFnError {
    use kanto_runtime::providers::resets::Failure;
    match source.downcast_ref::<Failure>().copied() {
        Some(failure) => {
            let code = match failure {
                Failure::NotFound => 404,
                Failure::RefreshNeeded | Failure::Conflict => 409,
                Failure::NotEligible | Failure::Reserved | Failure::Unavailable => 422,
            };
            ServerFnError::ServerError {
                code,
                message: failure.to_string(),
                details: None,
            }
        }
        None => error(source),
    }
}
#[cfg(feature = "server")]
async fn scope(
    database: &kanto_runtime::storage::db::Database,
    principal: &kanto_runtime::identity::Principal,
) -> Result<(), ServerFnError> {
    let role = kanto_runtime::identity::IdentityService::new(database.clone())
        .user_role(principal.user_id())
        .await
        .map_err(error)?;
    if role.as_deref() != Some("admin") {
        return Err(ServerFnError::ServerError {
            code: 403,
            message: "Provider resource is not authorized.".into(),
            details: None,
        });
    }
    Ok(())
}
#[cfg(feature = "server")]
fn error(_: impl Into<anyhow::Error>) -> ServerFnError {
    // SQL/provider diagnostic payloads never enter public logs or error strings.
    ServerFnError::new("Couldn't load usage.")
}

//! Exposes named-secret metadata, write-only secret updates, revocation and audit pages.
//! `list_secrets`, `save_secret`, `revoke_secret`, `delete_secret` and `secret_audit`
//! pass the verified user and revision-checked requests to the runtime.
//! It does not return secret values or resolve them for tools;
//! `kanto_runtime::credentials::named` owns protection and consumer access checks.
use dioxus::prelude::*;
use kanto_contracts::secrets::*;

#[post("/api/settings/secrets/list", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn list_secrets(
    project_id: Option<String>,
    after: Option<String>,
) -> Result<SecretList, ServerFnError> {
    #[cfg(feature = "server")]
    {
        owner()
            .await?
            .list(&principal, project_id.as_deref(), after.as_deref(), now()?)
            .await
            .map_err(public_error)
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = (project_id, after);
        unreachable!("generated transport")
    }
}
#[post("/api/settings/secrets/save", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn save_secret(request: SaveSecretRequest) -> Result<SecretView, ServerFnError> {
    #[cfg(feature = "server")]
    {
        owner()
            .await?
            .save(&principal, request, now()?)
            .await
            .map_err(public_error)
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = request;
        unreachable!("generated transport")
    }
}
#[post("/api/settings/secrets/revoke", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn revoke_secret(request: ChangeSecretRequest) -> Result<SecretView, ServerFnError> {
    #[cfg(feature = "server")]
    {
        owner()
            .await?
            .revoke(&principal, &request.reference, now()?)
            .await
            .map_err(public_error)
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = request;
        unreachable!("generated transport")
    }
}
#[post("/api/settings/secrets/delete", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn delete_secret(request: ChangeSecretRequest) -> Result<SecretView, ServerFnError> {
    #[cfg(feature = "server")]
    {
        owner()
            .await?
            .delete(&principal, &request.reference, now()?)
            .await
            .map_err(public_error)
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = request;
        unreachable!("generated transport")
    }
}
#[post("/api/settings/secrets/audit", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn secret_audit(
    id: String,
    before: Option<i64>,
) -> Result<SecretAuditPage, ServerFnError> {
    #[cfg(feature = "server")]
    {
        owner()
            .await?
            .audit(&principal, &id, before)
            .await
            .map_err(public_error)
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = (id, before);
        unreachable!("generated transport")
    }
}
#[cfg(feature = "server")]
pub(crate) async fn owner() -> Result<kanto_runtime::credentials::named::NamedSecrets, ServerFnError>
{
    let store = crate::resources::store().await.map_err(|_| unavailable())?;
    let custody = crate::resources::credentials().map_err(|_| unavailable())?;
    Ok(kanto_runtime::credentials::named::NamedSecrets::new(
        store.database.clone(),
        custody,
    ))
}
#[cfg(feature = "server")]
fn now() -> Result<i64, ServerFnError> {
    kanto_runtime::storage::unix_timestamp()
        .ok()
        .and_then(|n| i64::try_from(n).ok())
        .ok_or_else(unavailable)
}
#[cfg(feature = "server")]
fn unavailable() -> ServerFnError {
    ServerFnError::ServerError {
        code: 503,
        message: "Couldn't confirm the secret was saved.".into(),
        details: None,
    }
}
#[cfg(feature = "server")]
pub(crate) fn public_error(error: kanto_runtime::credentials::named::Failure) -> ServerFnError {
    use kanto_runtime::credentials::named::Failure;
    ServerFnError::ServerError {
        code: match error {
            Failure::Invalid => 400,
            Failure::Forbidden => 403,
            Failure::Conflict => 409,
            Failure::Unavailable => 503,
        },
        message: error.to_string(),
        details: None,
    }
}

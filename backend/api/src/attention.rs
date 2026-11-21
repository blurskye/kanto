//! Exposes the list of things that need the owner, and marking one seen.
//! `attention_list` gathers the connector and secret views only this layer can
//! reach and hands them to the runtime feed; `dismiss_attention` records a seen mark.
//! It does not decide what needs attention or answer anything;
//! `kanto_runtime::attention` owns the rows and each domain owns its own action.
use dioxus::prelude::*;
#[cfg(feature = "server")]
use dioxus::server::axum::Extension;
use kanto_contracts::attention::*;
#[cfg(feature = "server")]
use kanto_runtime::{identity::Principal, integrations::communication::ConnectorRuntime};

#[post("/api/attention/list", principal: Extension<Principal>, connectors: Extension<ConnectorRuntime>)]
pub async fn attention_list() -> Result<AttentionFeed, ServerFnError> {
    #[cfg(feature = "server")]
    {
        current_feed(&principal, Some(&connectors)).await
    }
    #[cfg(not(feature = "server"))]
    unreachable!("generated transport")
}
/// The list as this person sees it now. Shared with the event stream, whose first
/// event on every connection is built from it.
#[cfg(feature = "server")]
pub(crate) async fn current_feed(
    principal: &Principal,
    connectors: Option<&ConnectorRuntime>,
) -> Result<AttentionFeed, ServerFnError> {
    let store = crate::resources::store().await.map_err(unavailable)?;
    let now = now()?;
    // Custody can be locked or missing; that must not hide an approval that waits.
    // Settings > Secrets shows the fault itself.
    let secrets = crate::secrets::owner().await.ok();
    let outside = outside(principal, connectors, secrets.as_ref(), now).await?;
    kanto_runtime::attention::feed(&store.database, principal, outside, now)
        .await
        .map_err(unavailable)
}
/// The connector and secret views for one person, as only this layer can read them.
#[cfg(feature = "server")]
async fn outside(
    principal: &Principal,
    connectors: Option<&ConnectorRuntime>,
    secrets: Option<&kanto_runtime::credentials::named::NamedSecrets>,
    now: i64,
) -> Result<kanto_runtime::attention::Outside, ServerFnError> {
    let mut outside = kanto_runtime::attention::Outside::default();
    if principal.is_admin() {
        if let Some(connectors) = connectors {
            outside.connectors = connectors.list(principal).await.map_err(unavailable)?;
        }
        if let Some(secrets) = secrets {
            outside.secrets = secrets.list_every(principal, now).await.unwrap_or_default();
        }
    }
    Ok(outside)
}
/// What the machine's attention watcher reads for each person it checks. It owns its
/// handles because no request is running; a read that fails counts as nothing to
/// report, so a missing connector never hides a question.
#[cfg(feature = "server")]
pub fn outside_source(
    resources: &kanto_runtime::resources::RuntimeResources,
    connectors: Option<std::sync::Arc<ConnectorRuntime>>,
) -> kanto_runtime::attention::OutsideSource {
    let secrets = std::sync::Arc::new(kanto_runtime::credentials::named::NamedSecrets::new(
        resources.store.database.clone(),
        resources.credentials.clone(),
    ));
    std::sync::Arc::new(move |principal: Principal| {
        let (connectors, secrets) = (connectors.clone(), secrets.clone());
        Box::pin(async move {
            let Ok(now) = now() else {
                return Default::default();
            };
            outside(&principal, connectors.as_deref(), Some(&secrets), now)
                .await
                .unwrap_or_default()
        })
    })
}
#[post("/api/attention/dismiss", principal: Extension<Principal>)]
pub async fn dismiss_attention(event_id: String) -> Result<(), ServerFnError> {
    #[cfg(feature = "server")]
    {
        let store = crate::resources::store().await.map_err(unavailable)?;
        kanto_runtime::attention::dismiss(&store.database, &principal, &event_id, now()?)
            .await
            .map_err(
                |error| match error.downcast_ref::<kanto_runtime::attention::NotAnEvent>() {
                    Some(refusal) => ServerFnError::ServerError {
                        code: 400,
                        message: refusal.to_string(),
                        details: None,
                    },
                    None => unavailable(error),
                },
            )
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = event_id;
        unreachable!("generated transport")
    }
}
#[cfg(feature = "server")]
fn now() -> Result<i64, ServerFnError> {
    kanto_runtime::storage::unix_timestamp()
        .ok()
        .and_then(|n| i64::try_from(n).ok())
        .ok_or_else(|| unavailable(()))
}
#[cfg(feature = "server")]
fn unavailable(_: impl std::fmt::Debug) -> ServerFnError {
    // Driver and domain diagnostics stay out of the reply.
    ServerFnError::ServerError {
        code: 503,
        message: "Couldn't load what needs you.".into(),
        details: None,
    }
}

//! Authenticated typed composer ingress. The runtime owns scope/CAS/durability.
#[cfg(feature = "server")]
use crate::auth::http::{ContinuationAuthority, HttpState, VerifiedDevice};
#[cfg(feature = "server")]
use dioxus::server::axum::{http::HeaderMap, Extension};
use dioxus::{fullstack::JsonStream, prelude::*};
use kanto_contracts::conversations::drafts::{ComposerDraft, SaveComposerDraft};
#[cfg(feature = "server")]
use kanto_runtime::{conversations::drafts, identity::Principal};

#[post("/api/conversations/draft/load", principal: Extension<Principal>, state: Extension<HttpState>, headers: HeaderMap, device: Option<Extension<VerifiedDevice>>)]
pub async fn load_composer_draft(chat_id: i64) -> Result<ComposerDraft, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let resources = crate::resources::current().map_err(error)?;
        let guard = authority(
            state.0,
            headers,
            principal.0.clone(),
            device.map(|value| value.0),
        );
        drafts::load(&resources.store.database, &principal, chat_id, &guard)
            .await
            .map_err(error)
    }
    #[cfg(not(feature = "server"))]
    unreachable!("the generated client invokes the backend")
}

#[post("/api/conversations/draft/save", principal: Extension<Principal>, state: Extension<HttpState>, headers: HeaderMap, device: Option<Extension<VerifiedDevice>>)]
pub async fn save_composer_draft(
    request: SaveComposerDraft,
) -> Result<ComposerDraft, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let resources = crate::resources::current().map_err(error)?;
        let guard = authority(
            state.0,
            headers,
            principal.0.clone(),
            device.map(|value| value.0),
        );
        drafts::save(&resources.store.database, &principal, request, &guard)
            .await
            .map_err(error)
    }
    #[cfg(not(feature = "server"))]
    unreachable!("the generated client invokes the backend")
}

#[post("/api/conversations/draft/stream", principal: Extension<Principal>, state: Extension<HttpState>, headers: HeaderMap, device: Option<Extension<VerifiedDevice>>)]
pub async fn stream_composer_draft(
    chat_id: i64,
    after_revision: u64,
) -> Result<JsonStream<ComposerDraft>, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let resources = crate::resources::current().map_err(error)?;
        let lifecycle = resources.handles.lifecycle.clone();
        let guard = authority(
            state.0,
            headers,
            principal.0.clone(),
            device.map(|value| value.0),
        );
        let subscription = drafts::DraftSubscription::open(
            resources.store.database,
            principal.0,
            chat_id,
            after_revision,
            guard,
        )
        .await
        .map_err(error)?;
        // JsonStream::spawn uses an unbounded sender. A lazy stream instead
        // inherits transport backpressure and holds at most one full snapshot.
        // The stream also ends when shutdown starts: an open tab would otherwise
        // keep ingress from draining until the stream's own lifetime runs out.
        Ok(JsonStream::new(futures_util::StreamExt::take_until(
            futures_util::stream::unfold(subscription, |mut subscription| async move {
                subscription
                    .next()
                    .await
                    .map(|snapshot| (snapshot, subscription))
            }),
            async move { lifecycle.wait_for_stop().await },
        )))
    }
    #[cfg(not(feature = "server"))]
    unreachable!("the generated client invokes the backend")
}

#[cfg(feature = "server")]
fn authority(
    state: HttpState,
    headers: HeaderMap,
    expected: Principal,
    device: Option<VerifiedDevice>,
) -> impl Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = anyhow::Result<()>> + Send>>
       + Send
       + Sync {
    let captured = ContinuationAuthority::capture(state, headers, expected, device);
    move || {
        let captured = captured.clone();
        Box::pin(async move { captured.revalidate().await })
    }
}

#[cfg(feature = "server")]
fn error(error: anyhow::Error) -> ServerFnError {
    use drafts::DraftFailure;
    let (code, message) = match error.downcast_ref::<DraftFailure>() {
        Some(failure) => (
            match failure {
                DraftFailure::Invalid => 400,
                DraftFailure::Unauthorized => 401,
                DraftFailure::Unavailable => 404,
                DraftFailure::Conflict => 409,
                DraftFailure::Capacity => 503,
            },
            failure.to_string(),
        ),
        None => (
            503,
            "Composer storage is unavailable; keep local text. No save was acknowledged.".into(),
        ),
    };
    ServerFnError::ServerError {
        code,
        message,
        details: None,
    }
}

#[cfg(all(test, feature = "server"))]
mod tests;

//! The machine's live event stream: one per connected app or device, scoped to the
//! signed-in person. The first event of every connection is the current attention
//! count followed by an all-data invalidation, so reconnecting clients reread missed
//! state. After that it hears of each change as it commits, with a quiet heartbeat.
//! It decides nothing; `kanto_runtime::attention::Watcher` and the writers raise events.
#[cfg(feature = "server")]
use crate::auth::http::{ContinuationAuthority, HttpState, VerifiedDevice};
#[cfg(feature = "server")]
use dioxus::server::axum::{http::HeaderMap, Extension};
use dioxus::{fullstack::JsonStream, prelude::*};
use kanto_contracts::events::AppEvent;
#[cfg(feature = "server")]
use kanto_contracts::events::ChangeDomain;
#[cfg(feature = "server")]
use kanto_runtime::{identity::Principal, integrations::communication::ConnectorRuntime};
#[cfg(feature = "server")]
use tokio::sync::broadcast::error::RecvError;

#[post("/api/events", principal: Extension<Principal>, connectors: Option<Extension<ConnectorRuntime>>, state: Extension<HttpState>, headers: HeaderMap, device: Option<Extension<VerifiedDevice>>)]
pub async fn app_events() -> Result<JsonStream<AppEvent>, ServerFnError> {
    #[cfg(feature = "server")]
    {
        let resources = crate::resources::current().map_err(unavailable)?;
        let lifecycle = resources.handles.lifecycle.clone();
        let context =
            dioxus::fullstack::FullstackContext::current().ok_or_else(|| unavailable(()))?;
        // Listen before reading the count: a change between the two is heard, not lost.
        let receiver = resources.store.database.signals().subscribe();
        let connectors = connectors.map(|value| value.0);
        let first = count(&principal, connectors.as_ref()).await?;
        let guard = ContinuationAuthority::capture(
            state.0,
            headers,
            principal.0.clone(),
            device.map(|value| value.0),
        );
        let stream = Live {
            receiver,
            person: principal.0.user_id().to_owned(),
            principal: principal.0,
            connectors,
            guard,
            beat: heartbeat(std::time::Duration::from_secs(
                kanto_contracts::events::HEARTBEAT_SECONDS,
            )),
            pending: [
                first,
                AppEvent::DataChanged {
                    domain: ChangeDomain::All,
                },
            ]
            .into(),
            context,
        };
        Ok(JsonStream::new(futures_util::StreamExt::take_until(
            futures_util::stream::unfold(stream, |mut stream| async move {
                stream.next().await.map(|event| (event, stream))
            }),
            async move { lifecycle.wait_for_stop().await },
        )))
    }
    #[cfg(not(feature = "server"))]
    unreachable!("the generated client invokes the backend")
}

#[cfg(feature = "server")]
struct Live {
    receiver: tokio::sync::broadcast::Receiver<kanto_runtime::storage::db::signals::Scoped>,
    person: String,
    principal: Principal,
    connectors: Option<ConnectorRuntime>,
    guard: ContinuationAuthority,
    beat: tokio::time::Interval,
    pending: std::collections::VecDeque<AppEvent>,
    context: dioxus::fullstack::FullstackContext,
}

#[cfg(feature = "server")]
fn heartbeat(period: std::time::Duration) -> tokio::time::Interval {
    let mut beat = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
    beat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    beat
}

#[cfg(feature = "server")]
impl Live {
    /// The next event for this person, or `None` once the stream must end.
    async fn next(&mut self) -> Option<AppEvent> {
        if let Some(first) = self.pending.pop_front() {
            return Some(first);
        }
        loop {
            tokio::select! {
                heard = self.receiver.recv() => match heard {
                    Ok(scoped) if scoped.principal == self.person => return Some(scoped.event),
                    Ok(_) => {}
                    // Events were missed: say the list may differ, so the client rereads it.
                    Err(RecvError::Lagged(_)) => {
                        // Stream reads outlive the request task; retain its resources for the reread.
                        let attention = self.context.clone()
                            .scope(count(&self.principal, self.connectors.as_ref())).await.ok()?;
                        self.pending.push_back(AppEvent::DataChanged { domain: ChangeDomain::All });
                        return Some(attention);
                    }
                    Err(RecvError::Closed) => return None,
                },
                _ = self.beat.tick() => {
                    // A revoked session or device stops hearing at the next beat.
                    if self.guard.revalidate().await.is_err() {
                        return None;
                    }
                    return Some(AppEvent::Heartbeat);
                }
            }
        }
    }
}

#[cfg(feature = "server")]
async fn count(
    principal: &Principal,
    connectors: Option<&ConnectorRuntime>,
) -> Result<AppEvent, ServerFnError> {
    let feed = crate::attention::current_feed(principal, connectors).await?;
    Ok(AppEvent::AttentionChanged { count: feed.count })
}

#[cfg(feature = "server")]
fn unavailable(_: impl std::fmt::Debug) -> ServerFnError {
    ServerFnError::ServerError {
        code: 503,
        message: "Couldn't open the live updates.".into(),
        details: None,
    }
}

#[cfg(all(test, feature = "server"))]
mod tests;

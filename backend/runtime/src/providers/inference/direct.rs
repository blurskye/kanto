//! Owned direct inference tasks, recording, cancellation and subscriber delivery.
use super::{provider_error_retryable, session};
use futures_util::Sink;
use kanto_contracts::providers::wire::{ChatRequest, ChatResponse, ChatStreamEvent};
use std::sync::Arc;

/// The runtime's admission gate refused a direct provider request or owned
/// shutdown dropped its in-flight future. A concrete type keeps that stop
/// reason distinguishable at the ingress boundary instead of flattening it
/// into a generic upstream failure.
#[derive(Debug)]
pub struct ProviderStopped(&'static str);

impl std::fmt::Display for ProviderStopped {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.0)
    }
}

impl std::error::Error for ProviderStopped {}

/// One direct provider request as actual runtime-owned work. The admission
/// slot and the real upstream future travel together: a stopped runtime
/// refuses before registration, and an accepted request stays registered
/// until its future settles or owned shutdown physically drops it. The caller
/// awaits the owned operation itself, so a still-racing stop either aborts
/// that same future or rejects the call, never leaving an unowned effect.
pub async fn send_chat(
    resources: &crate::resources::RuntimeResources,
    caller: &crate::identity::caller::AuthenticatedCaller,
    operation_id: &str,
    elapsed_seconds: u32,
    request: ChatRequest,
) -> anyhow::Result<ChatResponse> {
    let lifecycle = &resources.handles.lifecycle;
    if lifecycle.is_stopping() {
        return Err(ProviderStopped("Runtime is stopping; no provider request was sent.").into());
    }
    let (accepted, admission) = crate::providers::inference::admission::accept(
        resources,
        caller,
        operation_id,
        elapsed_seconds,
        &request,
    )
    .await?;
    let owned = resources.clone();
    let principal = caller.principal().user_id().to_owned();
    let settle = accepted.clone();
    let Some(joined) = lifecycle.spawn(
        crate::resources::OwnedWork::ProviderStream,
        None,
        async move {
            let _admission = admission;
            let control = crate::providers::inference::client::OperationControl::new();
            let (done, observed) = tokio::sync::oneshot::channel();
            let sending = async {
                let result = crate::providers::inference::client::send_chat_controlled(
                    &owned.store.database,
                    &owned.credentials,
                    &owned.store.provider_operations,
                    request,
                    &principal,
                    &control,
                    Arc::new(accepted.clone()),
                )
                .await;
                let _ = done.send(());
                result
            };
            let (result, ()) = futures_util::future::join(
                sending,
                watch_provider_stop(&owned.handles.lifecycle, &accepted, &control, observed),
            )
            .await;
            let recorded = match &result {
                Ok(response) => accepted.record_response(response).await,
                Err(_) => Ok(()),
            };
            // Recording failure must not strand the durable dispatch/capacity slot.
            accepted
                .settle(
                    result.as_ref().is_ok_and(ChatResponse::completed)
                        && recorded.is_ok()
                        && !control.is_cancelled(),
                )
                .await?;
            recorded?;
            if owned.handles.lifecycle.is_stopping() && control.is_cancelled() {
                return Err(
                    ProviderStopped("The server stopped during the provider request.").into(),
                );
            }
            result
        },
    ) else {
        settle.settle(false).await?;
        return Err(ProviderStopped(
            "Runtime stopped before the provider request could be registered.",
        )
        .into());
    };
    match joined.await {
        Ok(result) => result,
        Err(error) if error.is_cancelled() => {
            settle.settle(false).await?;
            Err(ProviderStopped("The server stopped during the provider request.").into())
        }
        Err(_) => {
            settle.settle(false).await?;
            Err(anyhow::anyhow!("Couldn't finish."))
        }
    }
}

/// Stop the SAME control without dropping credential rotation. The owning
/// future still joins that client and records the received/unknown outcome.
async fn watch_provider_stop(
    lifecycle: &Arc<crate::resources::RuntimeLifecycle>,
    accepted: &crate::providers::inference::admission::AcceptedOperation,
    control: &Arc<crate::providers::inference::client::OperationControl>,
    mut done: tokio::sync::oneshot::Receiver<()>,
) {
    loop {
        if lifecycle.is_stopping()
            || crate::storage::unix_timestamp()
                .ok()
                .and_then(|now| i64::try_from(now).ok())
                .is_none_or(|now| now >= accepted.deadline())
        {
            control.cancel();
            let _ = accepted.cancel().await;
            return;
        }
        tokio::select! { _ = &mut done => return, _ = tokio::time::sleep(INGRESS_CANCEL_POLL) => {} }
    }
}

/// The SAME runtime framing used by native HTTP/WebSocket, not a separate
/// ingress completion interpretation. EOF/errors never fabricate Done.
use super::framing::StreamFraming;

/// The subscriber-facing error frame for one failed provider stream. Adapter
/// classification is preserved; the message never includes a retry hint
/// because none was sent.
fn provider_failure_event(error: &anyhow::Error) -> ChatStreamEvent {
    let retryable = provider_error_retryable(error);
    let message = if error.downcast_ref::<session::SessionFailure>().is_some()
        || error.downcast_ref::<super::ProviderHttpError>().is_some()
        || error
            .downcast_ref::<crate::providers::protocols::IncompatibleWindow>()
            .is_some()
    {
        error.to_string()
    } else {
        "The provider request failed; the account or model may have changed.".into()
    };
    ChatStreamEvent::Error { message, retryable }
}

/// How long the ingress relay may wait for another provider frame before
/// re-checking whether its subscriber is still connected or the runtime has
/// stopped. `futures-channel` exposes no awaitable receiver-close
/// notification, so this mirrors the provider client's own 75 ms cancellation
/// poll. Dropping `provider_rx` on the next check lets the provider client
/// observe the closed channel and release its upstream body even when no
/// further frame ever arrives.
const INGRESS_CANCEL_POLL: std::time::Duration = std::time::Duration::from_millis(75);

async fn subscriber_stopped(
    lifecycle: &crate::resources::RuntimeLifecycle,
    accepted: Option<&super::admission::AcceptedOperation>,
) -> bool {
    if lifecycle.is_stopping() {
        return true;
    }
    if let Some(scope) = accepted {
        if crate::storage::unix_timestamp()
            .ok()
            .and_then(|now| i64::try_from(now).ok())
            .is_none_or(|now| now >= scope.deadline())
            || scope.verify_caller().await.is_err()
        {
            return true;
        }
    }
    false
}

async fn deliver(
    lifecycle: &crate::resources::RuntimeLifecycle,
    accepted: Option<&super::admission::AcceptedOperation>,
    tx: &mut futures_channel::mpsc::Sender<ChatStreamEvent>,
    event: ChatStreamEvent,
) -> bool {
    let mut event = Some(event);
    loop {
        if tx.is_closed() || subscriber_stopped(lifecycle, accepted).await {
            return false;
        }
        // poll_ready is cancellation-safe: keep the received event until there
        // is capacity, while still checking stop, deadline and original caller.
        let ready = tokio::select! {
            ready = futures_util::future::poll_fn(|cx| std::pin::Pin::new(&mut *tx).poll_ready(cx)) => ready,
            _ = tokio::time::sleep(INGRESS_CANCEL_POLL) => continue,
        };
        if ready.is_err() || subscriber_stopped(lifecycle, accepted).await {
            return false;
        }
        return std::pin::Pin::new(&mut *tx)
            .start_send(event.take().unwrap())
            .is_ok();
    }
}

async fn forward_accepted_provider_events(
    lifecycle: &Arc<crate::resources::RuntimeLifecycle>,
    accepted: &crate::providers::inference::admission::AcceptedOperation,
    control: &Arc<crate::providers::inference::client::OperationControl>,
    tx: futures_channel::mpsc::Sender<ChatStreamEvent>,
    provider_rx: tokio::sync::mpsc::Receiver<ChatStreamEvent>,
) -> StreamFraming {
    forward_provider_events(lifecycle, Some((accepted, control)), tx, provider_rx).await
}

pub async fn forward_provider_events(
    lifecycle: &Arc<crate::resources::RuntimeLifecycle>,
    accepted: Option<(
        &crate::providers::inference::admission::AcceptedOperation,
        &Arc<crate::providers::inference::client::OperationControl>,
    )>,
    mut tx: futures_channel::mpsc::Sender<ChatStreamEvent>,
    mut provider_rx: tokio::sync::mpsc::Receiver<ChatStreamEvent>,
) -> StreamFraming {
    let mut framing = StreamFraming::default();
    let mut cancelled = false;
    loop {
        // Local cancellation only: a closed subscriber means the HTTP body is
        // gone, and a stopping runtime means this owned provider task must
        // release its body now. The upstream body drop is cleanup, never a
        // fabricated remote cancel or a retry.
        if !cancelled
            && (tx.is_closed()
                || subscriber_stopped(lifecycle, accepted.map(|(scope, _)| scope)).await)
        {
            let Some((scope, control)) = accepted else {
                break;
            };
            control.cancel();
            cancelled = true;
            if scope.cancel().await.is_err() {
                framing.fail();
            }
            // Keep draining received facts after cancellation. The same control
            // stops physical transport while credential rotation still persists.
        }
        let next = tokio::select! {
            next = provider_rx.recv() => next,
            _ = tokio::time::sleep(INGRESS_CANCEL_POLL) => continue,
        };
        let Some(event) = next else { break };
        if matches!(event, ChatStreamEvent::NativeReplay { .. }) {
            continue;
        }
        let event = match event {
            ChatStreamEvent::Error { retryable, .. } => ChatStreamEvent::Error {
                message: "Couldn't finish.".into(),
                retryable,
            },
            event => event,
        };
        if let Some((scope, control)) = accepted {
            if scope.record(&event).await.is_err() {
                control.cancel();
                framing.fail();
                let _ = deliver(
                    lifecycle,
                    Some(scope),
                    &mut tx,
                    ChatStreamEvent::Error {
                        message: "Couldn't save the provider's reply.".into(),
                        retryable: false,
                    },
                )
                .await;
                break;
            }
        }
        framing.observe(&event);
        if !cancelled && !deliver(lifecycle, accepted.map(|(scope, _)| scope), &mut tx, event).await
        {
            if let Some((scope, control)) = accepted {
                control.cancel();
                cancelled = true;
                if scope.cancel().await.is_err() {
                    framing.fail();
                }
            } else {
                break;
            }
        }
    }
    framing
}

/// Streaming ingress: takes the caller's admission slot, registers the
/// provider task with the same runtime lifecycle before returning the
/// subscriber side, and fails closed when the runtime is already stopping.
/// The registered future observes both the subscriber channel and the stop
/// request, so the lifecycle that admitted it also joins it.
pub async fn stream_chat(
    resources: crate::resources::RuntimeResources,
    caller: crate::identity::caller::AuthenticatedCaller,
    operation_id: String,
    elapsed_seconds: u32,
    request: ChatRequest,
) -> anyhow::Result<futures_channel::mpsc::Receiver<ChatStreamEvent>> {
    let lifecycle = resources.handles.lifecycle.clone();
    if lifecycle.is_stopping() {
        anyhow::bail!("Runtime is stopping; no provider stream was started.");
    }
    let (accepted, admission) = crate::providers::inference::admission::accept(
        &resources,
        &caller,
        &operation_id,
        elapsed_seconds,
        &request,
    )
    .await?;
    let principal = caller.principal().user_id().to_owned();
    let revision = Some(accepted.catalog_revision());
    let settle = accepted.clone();
    let (mut tx, rx) = futures_channel::mpsc::channel(super::client::STREAM_QUEUE);
    let producer = lifecycle.clone();
    let Some(_owned) = lifecycle.spawn(
        crate::resources::OwnedWork::ProviderStream,
        None,
        async move {
            // Keep the admission slot while the provider task lives so owned
            // shutdown observes this effect until its upstream body is gone.
            let _admission = admission;
            let (provider_tx, provider_rx) =
                tokio::sync::mpsc::channel(crate::providers::inference::client::STREAM_QUEUE);
            let control = crate::providers::inference::client::OperationControl::new();
            let (result, framing) = futures_util::future::join(
                crate::providers::inference::client::stream_chat_inner(
                    &resources.store.database,
                    &resources.credentials,
                    &resources.store.provider_sessions,
                    &resources.store.provider_operations,
                    request,
                    &principal,
                    revision,
                    &control,
                    provider_tx,
                    Arc::new(accepted.clone()),
                ),
                forward_accepted_provider_events(
                    &producer,
                    &accepted,
                    &control,
                    tx.clone(),
                    provider_rx,
                ),
            )
            .await;
            if accepted
                .settle(result.is_ok() && framing.successful() && !control.is_cancelled())
                .await
                .is_err()
            {
                let _ = deliver(
                    &producer,
                    Some(&accepted),
                    &mut tx,
                    ChatStreamEvent::Error {
                        message: "Couldn't save the provider's reply.".into(),
                        retryable: false,
                    },
                )
                .await;
                return;
            }
            match result {
                // Only an observed upstream terminal frame is framed as a closed
                // turn; EOF after partial output ends the stream without `Done`.
                Ok(()) => {
                    if let Some(closing) = framing.closing() {
                        let _ = deliver(&producer, Some(&accepted), &mut tx, closing).await;
                    }
                }
                Err(error) => {
                    let _ = deliver(
                        &producer,
                        Some(&accepted),
                        &mut tx,
                        provider_failure_event(&error),
                    )
                    .await;
                }
            }
        },
    ) else {
        settle.settle(false).await?;
        anyhow::bail!("Runtime stopped before the provider stream could be registered.");
    };
    Ok(rx)
}

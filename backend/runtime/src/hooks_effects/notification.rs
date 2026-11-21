//! Minimal status-only notifications through the ORIGINAL permitted binding.
//! Existing ConnectorRuntime owns enqueue, dispatch, grants, custody and unknown
//! send reconciliation. This adapter never creates a listener or sends directly.
use super::*;
use crate::{
    hooks::{HookNotificationDispatch, NotificationAdapter},
    integrations::communication::ConnectorRuntime,
};
use kanto_contracts::{
    connectors::{ConnectorDeliveryRequest, DeliveryState},
    hooks::{HookEventKind, HookOriginalOutcome},
};

/// Install only after ConnectorRuntime's actual pre-send eligibility check is wired to
/// `hooks::require_notification_effect(resources, invocation_id)`. The outbox must retain
/// this exact invocation ID, not a late current-Bot lookup.
pub fn notification_adapter(connector: Arc<ConnectorRuntime>) -> NotificationAdapter {
    Arc::new(move |dispatch| {
        let connector = connector.clone();
        Box::pin(async move { notify(&connector, dispatch).await })
    })
}
fn text(event: HookEventKind, outcome: Option<HookOriginalOutcome>) -> Result<&'static str> {
    match (event, outcome) {
        (HookEventKind::Finished, Some(HookOriginalOutcome::Succeeded)) => Ok("Kanto work completed."),
        (HookEventKind::Failed, Some(HookOriginalOutcome::Failed)) => Ok("Kanto work failed. Inspect Kanto for details."),
        (HookEventKind::AfterTool | HookEventKind::AfterFileEdit, Some(HookOriginalOutcome::Succeeded)) => Ok("Kanto action completed."),
        (HookEventKind::AfterTool, Some(HookOriginalOutcome::Failed)) => Ok("Kanto action failed. Earlier effects may remain."),
        (HookEventKind::AfterTool, Some(HookOriginalOutcome::Cancelled)) => Ok("Kanto action was cancelled. Earlier effects may remain."),
        (HookEventKind::AfterTool, Some(HookOriginalOutcome::Unknown)) => Ok("Kanto action outcome is not confirmed. Inspect Kanto before retrying."),
        _ => anyhow::bail!("Notification requires a factual after-effect outcome; cancellation is not run failure."),
    }
}
async fn notify(
    connector: &ConnectorRuntime,
    dispatch: HookNotificationDispatch,
) -> Result<HookEffectResult> {
    ensure!(
        dispatch.run_id.is_some()
            && dispatch.binding.work_run_id == dispatch.run_id
            && dispatch.binding.principal_id == dispatch.principal.user_id(),
        "Notification lacks its captured permitted work binding."
    );
    (dispatch.authority)().await?;
    let message = text(dispatch.event, dispatch.outcome)?;
    let receipt = connector
        .enqueue_notification(&dispatch.invocation_id, &dispatch.binding, message)
        .await?;
    if let Some(result) = classify(receipt.state) {
        return Ok(result);
    }
    let deadline =
        tokio::time::Instant::now() + Duration::from_secs(u64::from(dispatch.timeout_seconds));
    loop {
        // Only enqueue/inspection has occurred here, never a dropped external
        // send future. If it remains pending after stop/deadline, keep Unknown;
        // ConnectorRuntime must reconcile its durable delivery, never replay it.
        if (dispatch.authority)().await.is_err() {
            return Ok(HookEffectResult::Unknown);
        }
        let receipt = connector
            .inspect_delivery(
                &dispatch.principal,
                ConnectorDeliveryRequest {
                    operation_id: dispatch.invocation_id.clone(),
                },
            )
            .await?;
        if let Some(result) = receipt.and_then(|view| classify(view.state)) {
            return Ok(result);
        }
        if tokio::time::Instant::now() >= deadline {
            return Ok(HookEffectResult::Unknown);
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}
fn classify(state: DeliveryState) -> Option<HookEffectResult> {
    match state {
        DeliveryState::Sent => Some(HookEffectResult::Passed),
        DeliveryState::Blocked | DeliveryState::Rejected => Some(HookEffectResult::Denied),
        DeliveryState::Unknown => Some(HookEffectResult::Unknown),
        DeliveryState::Pending | DeliveryState::Claimed => None,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn notification_never_calls_pending_success_or_cancellation_run_failure() {
        assert_eq!(classify(DeliveryState::Pending), None);
        assert_eq!(classify(DeliveryState::Claimed), None);
        assert_eq!(
            classify(DeliveryState::Unknown),
            Some(HookEffectResult::Unknown)
        );
        assert!(text(HookEventKind::Failed, Some(HookOriginalOutcome::Cancelled)).is_err());
        assert_eq!(
            text(
                HookEventKind::Finished,
                Some(HookOriginalOutcome::Succeeded)
            )
            .unwrap(),
            "Kanto work completed."
        );
    }
}

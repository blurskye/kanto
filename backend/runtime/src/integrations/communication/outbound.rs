//! Captured binding delivery for replies, explicit tests and hook notifications.
//! Durable claim precedes send; ambiguous send/restart never authorizes replay.
use super::inbound::digest;
use super::*;

/// Resolve a notification destination inside the run's admission transaction.
pub(crate) async fn capture_notification_in(
    tx: &mut crate::storage::db::Transaction<'_>,
    principal: &Principal,
    bot_id: &str,
    destination: ExternalDestination,
    run: Option<&str>,
) -> anyhow::Result<BindingCapture> {
    db::authority(tx, principal.user_id(), Some(bot_id)).await?;
    let binding = db::binding(tx, principal.user_id(), bot_id).await?;
    let id = binding
        .connection_id
        .ok_or_else(|| anyhow::anyhow!("This bot has no active external connection."))?;
    let record = db::get(tx, principal.user_id(), &id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Connector is unavailable."))?;
    db::capture_current(
        tx,
        principal.user_id(),
        &id,
        record.definition.revision,
        binding.revision,
    )
    .await?;
    validate_destination(record.definition.draft.service, &destination)?;
    anyhow::ensure!(
        permits(
            &record.definition.draft.access,
            &destination,
            ConnectorAction::SendText
        ),
        "Destination/send action is not permitted."
    );
    Ok(BindingCapture {
        principal_id: principal.user_id().into(),
        bot_id: bot_id.into(),
        connection_id: id,
        connection_revision: record.definition.revision,
        binding_revision: binding.revision,
        service: record.definition.draft.service,
        destination,
        work_run_id: run.map(str::to_owned),
    })
}

/// Pages one delivery pass walks. Later passes continue, so a long backlog cannot
/// hold the connector effects owner and starve inbound work and recovery.
const DELIVERY_PAGES_PER_PASS: usize = 8;

#[derive(Clone, Serialize, Deserialize)]
struct OutboundIntent {
    capture: BindingCapture,
    text: String,
    #[serde(default)]
    hook_invocation_id: Option<String>,
    /// Private accepted effect epochs. Historical payloads without this capture
    /// deny dispatch, never acquire today's restored owner/Bot authority.
    #[serde(default)]
    transport_epochs: Option<(i64, i64)>,
}
impl ConnectorRuntime {
    /// Terminal composition calls after winning durable settlement. Restart
    /// owner also uses this same capture/outbox path, never provider inference.
    pub async fn enqueue_committed_reply(&self, run: &str) -> anyhow::Result<Option<DeliveryView>> {
        use crate::storage::db::queries::runs::connector_admission as replies;
        let mut tx = self.database.write_transaction().await?;
        let text = replies::capture_reply(&mut tx, run).await?;
        tx.commit().await?;
        let Some(text) = text else {
            return Ok(None);
        };
        let capture =
            crate::runs::admission::delegated_connectors::reply_binding(&self.database, run)
                .await?;
        let operation = format!("reply_{}", digest(run.as_bytes()));
        let too_long = text.chars().count() > capture.service.message_limit();
        let text = if too_long {
            "The answer is too long for this service. Open this Bot's chat in Kanto to read the full answer."
        } else {
            &text
        };
        let view = self.enqueue_reply(&operation, &capture, text).await?;
        let mut tx = self.database.write_transaction().await?;
        replies::record_reply_delivery(&mut tx, run, &view.id).await?;
        if too_long {
            db::audit(&mut tx, &capture.connection_id, "reply_too_long", now()?,
                "Canonical answer exceeded the service message limit. A short notice was queued; the full answer remains in Kanto.", Some(run)).await?;
        }
        tx.commit().await?;
        Ok(Some(view))
    }
    pub(crate) async fn enqueue_completed_replies(&self) -> anyhow::Result<()> {
        use crate::storage::db::queries::runs::connector_admission as replies;
        for run in replies::completed_replies(&self.database).await? {
            if self.lifecycle.is_stopping()
                || self
                    .owner_stopping
                    .load(std::sync::atomic::Ordering::SeqCst)
            {
                break;
            }
            if let Err(error) = self.enqueue_committed_reply(&run).await {
                if error.downcast_ref::<db::DeliveryQueueFull>().is_some() {
                    // No send was attempted. Retry this same reply when capacity returns.
                    continue;
                }
                // Never loop indefinitely or post a shortened/private/error
                // reconstruction. Durable support failure is visible activity.
                let mut tx = self.database.write_transaction().await?;
                if let Some(bound) = replies::bound(&mut tx, &run).await? {
                    db::audit(&mut tx, &bound.authority.connection_id, "reply_unconfirmed", now()?, "Canonical reply admission/output was not confirmed. Existing delivery receipts remain authoritative; no new operation or automatic replay is issued.", Some(&run)).await?;
                }
                replies::block_reply(&mut tx, &run).await?;
                tx.commit().await?;
            }
        }
        Ok(())
    }
    /// Capture this once at hook/normal run admission, never at late completion.
    /// Bot identity comes from the actual admitted run, not a caller-selected
    /// different bot with a more permissive external connection.
    pub async fn capture_notification(
        &self,
        principal: &Principal,
        run_id: &str,
        destination: ExternalDestination,
    ) -> anyhow::Result<BindingCapture> {
        let execution =
            crate::runs::service::load_authorized_execution(&self.database, principal, run_id)
                .await?
                .ok_or_else(|| anyhow::anyhow!("Original work run is unavailable."))?;
        let bot = execution.1.bot_id.as_deref().ok_or_else(|| {
            anyhow::anyhow!("This run has no durable bot identity for notification.")
        })?;
        let capture = self.capture_for_test(principal, bot, destination).await?;
        self.bind_reply_to_run(&capture, run_id).await
    }
    /// Attach the actual admitted normal run to an ORIGINAL inbound capture.
    /// The normal admission owner calls this only after durable acceptance; it
    /// does not re-resolve today's bot connector or mint new sender authority.
    pub async fn bind_reply_to_run(
        &self,
        capture: &BindingCapture,
        run_id: &str,
    ) -> anyhow::Result<BindingCapture> {
        let mut guarded = capture.clone();
        guarded.work_run_id = Some(run_id.into());
        self.authorize_captured_work(&guarded).await?;
        Ok(guarded)
    }
    pub(super) async fn authorize_delegated_claim(
        &self,
        tx: &mut crate::storage::db::Transaction<'_>,
        capture: &BindingCapture,
    ) -> anyhow::Result<()> {
        if let Some(run) = &capture.work_run_id {
            if let Some(bound) =
                crate::storage::db::queries::runs::connector_admission::bound(tx, run).await?
            {
                let a = &bound.authority;
                anyhow::ensure!(
                    !bound.stopped
                        && a.owner_id == capture.principal_id
                        && a.bot_id == capture.bot_id
                        && a.connection_id == capture.connection_id
                        && a.connection_revision == capture.connection_revision
                        && a.binding_revision == capture.binding_revision
                        && a.restrictions.destination == capture.destination,
                    "Original delegated reply authority changed before claim."
                );
                crate::policy::connector_delegation::require_current(tx, a).await?;
                anyhow::ensure!(
                    crate::storage::db::queries::runs::connector_admission::thread_current(
                        tx,
                        a,
                        bound.chat_id
                    )
                    .await?,
                    "Original delegated reply thread changed before claim."
                );
            }
        }
        Ok(())
    }
    pub(super) async fn authorize_captured_work(
        &self,
        capture: &BindingCapture,
    ) -> anyhow::Result<()> {
        if let Some(run) = &capture.work_run_id {
            let loaded = crate::runs::service::load_recovered_execution(&self.database, run)
                .await?
                .ok_or_else(|| anyhow::anyhow!("Original work run is unavailable."))?;
            anyhow::ensure!(
                loaded.denial.is_none()
                    && loaded.execution.1.execution_principal.as_deref()
                        == Some(capture.principal_id.as_str())
                    && loaded.execution.1.bot_id.as_deref() == Some(capture.bot_id.as_str()),
                "Original work authority was revoked or belongs to a different bot."
            );
            if let Some(authority) = &loaded.execution.1.connector_delegation {
                // Replies may be sent after Completed, but never to another
                // grant/thread or after sender/session/resource revocation.
                let mut tx = self.database.transaction().await?;
                crate::policy::connector_delegation::require_current(&mut tx, authority).await?;
                anyhow::ensure!(
                    authority.connection_id == capture.connection_id
                        && authority.connection_revision == capture.connection_revision
                        && authority.binding_revision == capture.binding_revision
                        && authority.restrictions.destination == capture.destination,
                    "Original delegated work cannot notify a different connector thread."
                );
                tx.commit().await?;
            }
            anyhow::ensure!(
                !matches!(
                    loaded.execution.0,
                    kanto_contracts::runs::RunLifecycleState::Cancelling
                        | kanto_contracts::runs::RunLifecycleState::Cancelled
                        | kanto_contracts::runs::RunLifecycleState::Interrupted
                ),
                "Original work was cancelled/interrupted before external delivery."
            );
        }
        Ok(())
    }
    pub(super) async fn capture_for_test(
        &self,
        principal: &Principal,
        bot_id: &str,
        destination: ExternalDestination,
    ) -> anyhow::Result<BindingCapture> {
        let mut tx = self.database.transaction().await?;
        let capture =
            capture_notification_in(&mut tx, principal, bot_id, destination, None).await?;
        tx.commit().await?;
        Ok(capture)
    }
    pub async fn inspect_delivery(
        &self,
        principal: &Principal,
        request: ConnectorDeliveryRequest,
    ) -> anyhow::Result<Option<DeliveryView>> {
        validate_id(&request.operation_id)?;
        let id = format!(
            "send_{}",
            digest(&serde_json::to_vec(&(
                principal.user_id(),
                &request.operation_id
            ))?)
        );
        db::delivery(&self.database, principal.user_id(), &id).await
    }
    pub async fn test_message(
        &self,
        principal: &Principal,
        request: TestConnectorMessage,
    ) -> anyhow::Result<DeliveryView> {
        let mut tx = self.database.transaction().await?;
        let record = db::get(&mut tx, principal.user_id(), &request.connection.id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Connector is unavailable."))?;
        tx.commit().await?;
        let capture = BindingCapture {
            principal_id: principal.user_id().into(),
            bot_id: record.definition.draft.bot_id,
            connection_id: request.connection.id,
            connection_revision: request.connection.expected_revision,
            binding_revision: request.expected_binding_revision,
            service: record.definition.draft.service,
            destination: request.destination,
            work_run_id: None,
        };
        self.enqueue_intent(&request.operation_id, &capture, &request.text)
            .await
    }
    /// Same exact binding path for an accepted reply and a minimal hook status.
    /// The caller must also enforce current accepted-work cancellation/budgets;
    /// this integration enforces current connector/principal/Bot/platform grants.
    pub async fn enqueue_notification(
        &self,
        operation_id: &str,
        capture: &BindingCapture,
        text: &str,
    ) -> anyhow::Result<DeliveryView> {
        anyhow::ensure!(
            capture.work_run_id.is_some(),
            "Original work must be bound before a hook notification."
        );
        let gate = self.notification_gate.as_ref().ok_or_else(|| {
            anyhow::anyhow!(
                "Current hook notification authority is not installed; no message accepted."
            )
        })?;
        gate(operation_id.into()).await?;
        self.enqueue_guarded(operation_id, capture, text, Some(operation_id))
            .await
    }
    pub async fn enqueue_reply(
        &self,
        operation_id: &str,
        capture: &BindingCapture,
        text: &str,
    ) -> anyhow::Result<DeliveryView> {
        anyhow::ensure!(capture.work_run_id.is_some(),"Original normal work run must be bound before a reply/hook effect; external input does not grant authority.");
        self.enqueue_intent(operation_id, capture, text).await
    }
    pub(super) async fn enqueue_intent(
        &self,
        operation_id: &str,
        capture: &BindingCapture,
        text: &str,
    ) -> anyhow::Result<DeliveryView> {
        self.enqueue_guarded(operation_id, capture, text, None)
            .await
    }
    async fn enqueue_guarded(
        &self,
        operation_id: &str,
        capture: &BindingCapture,
        text: &str,
        hook_invocation_id: Option<&str>,
    ) -> anyhow::Result<DeliveryView> {
        validate_id(operation_id)?;
        anyhow::ensure!(
            !self.lifecycle.is_stopping(),
            "Runtime is stopping; no new external delivery was accepted."
        );
        self.authorize_captured_work(capture).await?;
        validate_destination(capture.service, &capture.destination)?;
        anyhow::ensure!(
            !text.trim().is_empty() && text.chars().count() <= capture.service.message_limit(),
            "Message exceeds the service text limit; no automatic splitting or posts occur."
        );
        let id = format!(
            "send_{}",
            digest(&serde_json::to_vec(&(&capture.principal_id, operation_id))?)
        );
        let mut tx = self.database.write_transaction().await?;
        self.authorize_delegated_claim(&mut tx, capture).await?;
        if let Some(invocation) = hook_invocation_id {
            let gate = self.notification_claim_gate.as_ref().ok_or_else(|| {
                anyhow::anyhow!(
                    "Connector final writer-bound hook notification gate is not installed."
                )
            })?;
            gate(&mut tx, invocation).await?;
        }
        let record = db::capture_current(
            &mut tx,
            &capture.principal_id,
            &capture.connection_id,
            capture.connection_revision,
            capture.binding_revision,
        )
        .await?;
        anyhow::ensure!(
            record.definition.draft.bot_id == capture.bot_id
                && record.definition.draft.service == capture.service,
            "Original bot/service binding is unavailable."
        );
        anyhow::ensure!(
            permits(
                &record.definition.draft.access,
                &capture.destination,
                ConnectorAction::SendText
            ) && (capture.destination.thread_id.is_none()
                || record
                    .definition
                    .draft
                    .access
                    .actions
                    .contains(&ConnectorAction::ReplyInThread)),
            "Destination/send/thread action is not permitted."
        );
        let epochs = db::transport::epochs(&mut tx, &capture.principal_id, &capture.bot_id).await?;
        let payload = serde_json::to_string(&OutboundIntent {
            capture: capture.clone(),
            text: text.into(),
            hook_invocation_id: hook_invocation_id.map(str::to_owned),
            transport_epochs: Some(epochs),
        })?;
        let hash = digest(payload.as_bytes());
        let result = db::enqueue(
            &mut tx,
            &id,
            &capture.principal_id,
            &capture.connection_id,
            capture.connection_revision,
            capture.binding_revision,
            &capture.bot_id,
            &payload,
            &hash,
            now()?,
        )
        .await?;
        tx.commit().await?;
        self.wake.notify_one();
        Ok(result)
    }
    pub(crate) async fn deliver_pending(&self) -> anyhow::Result<()> {
        // Continue the bounded scan next pass rather than restarting behind a
        // failed connection's older rows. Reaching the end wraps to the oldest.
        let mut position = self.delivery_position.lock().await;
        let mut after = position.take();
        let mut pages = 0usize;
        let mut deferred: std::collections::HashSet<String> = std::collections::HashSet::new();
        loop {
            let page = db::pending_deliveries(&self.database, after.as_ref()).await?;
            pages += 1;
            let Some((last_created, last)) = page.last() else {
                *position = None;
                return Ok(());
            };
            after = Some((*last_created, last.id.clone()));
            *position = after.clone();
            for (_, row) in page {
                if self.lifecycle.is_stopping()
                    || self
                        .owner_stopping
                        .load(std::sync::atomic::Ordering::SeqCst)
                {
                    return Ok(());
                }
                let intent: OutboundIntent = serde_json::from_str(&row.payload)?;
                let capture = &intent.capture;
                if deferred.contains(&capture.connection_id) {
                    continue;
                }
                if self.authorize_captured_work(capture).await.is_err() {
                    self.settle_delivery(&row.id,DeliveryState::Blocked,None,"Original work was cancelled or its current grants were revoked; no message sent.").await?;
                    continue;
                }
                let mut tx = self.database.write_transaction().await?;
                let epochs =
                    db::transport::epochs(&mut tx, &capture.principal_id, &capture.bot_id).await;
                if epochs.ok() != intent.transport_epochs || intent.transport_epochs.is_none() {
                    db::settle_delivery(&mut tx, &row.id, DeliveryState::Blocked, None,
                    "Original owner/Bot transport authority changed or was not captured; no dispatch or replay.", now()?).await?;
                    tx.commit().await?;
                    continue;
                }
                let record = db::capture_current(
                    &mut tx,
                    &row.principal_id,
                    &capture.connection_id,
                    capture.connection_revision,
                    capture.binding_revision,
                )
                .await;
                let record = match record {
                    Ok(record)
                        if permits(
                            &record.definition.draft.access,
                            &capture.destination,
                            ConnectorAction::SendText,
                        ) =>
                    {
                        record
                    }
                    _ => {
                        db::settle_delivery(
                            &mut tx,
                            &row.id,
                            DeliveryState::Blocked,
                            None,
                            "Original binding or permission was revoked before send.",
                            now()?,
                        )
                        .await?;
                        tx.commit().await?;
                        continue;
                    }
                };
                tx.commit().await?;
                let credentials = match self.resolve(&record).await {
                    Ok(credentials) => credentials,
                    Err(_) => {
                        self.settle_delivery(
                            &row.id,
                            DeliveryState::Blocked,
                            None,
                            "Original credential was revoked before send.",
                        )
                        .await?;
                        continue;
                    }
                };
                // Metadata checks do not send/read history. Actual platform grants
                // are an upper bound on saved checkboxes and are checked each time.
                let captured = async {
                    let guard = network::CurrentConnector::capture(
                        self,
                        &record,
                        Some(capture.binding_revision),
                        None,
                        Some((
                            capture.clone(),
                            intent.hook_invocation_id.clone(),
                            intent.transport_epochs.ok_or_else(|| {
                                anyhow::anyhow!("Original delivery epochs are unavailable.")
                            })?,
                        )),
                    )
                    .await?;
                    self.http
                        .capture(&record.principal_id, &record.definition.id, guard)
                        .await
                }
                .await;
                let http = match captured {
                    Ok(http) => http,
                    Err(_) => {
                        self.settle_delivery(
                            &row.id,
                            DeliveryState::Blocked,
                            None,
                            "Captured connector egress policy is unavailable; no message sent.",
                        )
                        .await?;
                        continue;
                    }
                };
                let metadata =
                    match adapters::credential_check(&http, capture.service, &credentials).await {
                        Ok(metadata) => metadata,
                        Err(error) => {
                            self.failed_delivery_check(
                                &row.id,
                                &capture.connection_id,
                                &error,
                                false,
                            )
                            .await?;
                            deferred.insert(capture.connection_id.clone());
                            continue;
                        }
                    };
                if Some(&metadata.identity) != record.identity.as_ref() {
                    self.settle_delivery(
                        &row.id,
                        DeliveryState::Blocked,
                        None,
                        "Platform identity could not be reverified; no message sent.",
                    )
                    .await?;
                    continue;
                }
                if let Err(error) = adapters::permit_send(
                    &http,
                    capture.service,
                    &credentials,
                    &metadata,
                    &capture.destination,
                )
                .await
                {
                    self.failed_delivery_check(&row.id, &capture.connection_id, &error, true)
                        .await?;
                    deferred.insert(capture.connection_id.clone());
                    continue;
                }
                if self.authorize_captured_work(capture).await.is_err() {
                    self.settle_delivery(
                        &row.id,
                        DeliveryState::Blocked,
                        None,
                        "Original work stopped while checking platform grants; no message sent.",
                    )
                    .await?;
                    continue;
                }
                if let Some(invocation) = &intent.hook_invocation_id {
                    let allowed = match &self.notification_gate {
                        Some(gate) => gate(invocation.clone()).await.is_ok(),
                        None => false,
                    };
                    if !allowed {
                        self.settle_delivery(&row.id,DeliveryState::Blocked,None,"Original current hook permission/budget/activation was revoked or unavailable; no notification sent.").await?;
                        continue;
                    }
                }
                if self.lifecycle.is_stopping()
                    || self
                        .owner_stopping
                        .load(std::sync::atomic::Ordering::SeqCst)
                {
                    return Ok(());
                }
                let mut tx = self.database.write_transaction().await?;
                if db::transport::epochs(&mut tx, &capture.principal_id, &capture.bot_id)
                    .await
                    .ok()
                    != intent.transport_epochs
                    || db::capture_current(
                        &mut tx,
                        &row.principal_id,
                        &capture.connection_id,
                        capture.connection_revision,
                        capture.binding_revision,
                    )
                    .await
                    .is_err()
                {
                    db::settle_delivery(
                        &mut tx,
                        &row.id,
                        DeliveryState::Blocked,
                        None,
                        "Original binding was revoked while checking platform grants.",
                        now()?,
                    )
                    .await?;
                    tx.commit().await?;
                    continue;
                }
                let delegated = self.authorize_delegated_claim(&mut tx, capture).await;
                let hook = if let Some(invocation) = &intent.hook_invocation_id {
                    match &self.notification_claim_gate {
                        Some(gate) => gate(&mut tx, invocation).await,
                        None => Err(anyhow::anyhow!(
                            "Writer-bound hook claim authority is unavailable."
                        )),
                    }
                } else {
                    Ok(())
                };
                if delegated.is_err() || hook.is_err() {
                    db::settle_delivery(&mut tx, &row.id, DeliveryState::Blocked, None, "Original sender/hook authority changed while waiting for the final physical claim; no send started.", now()?).await?;
                    tx.commit().await?;
                    continue;
                }
                let claimed = db::claim_delivery(&mut tx, &row.id, now()?).await?;
                tx.commit().await?;
                if !claimed {
                    continue;
                }
                // Nothing after the durable claim looks up a replacement connection.
                // A swap can block queued sends but cannot move this accepted effect.
                let outcome = adapters::send(
                    &http,
                    capture.service,
                    &credentials,
                    &capture.destination,
                    &intent.text,
                    &row.id,
                )
                .await;
                match outcome {
                adapters::SendOutcome::Sent(id) => self.settle_delivery(&row.id, DeliveryState::Sent, Some(&id), "Platform confirmed the external message.").await?,
                adapters::SendOutcome::RateLimited(delay) => {
                    let mut tx = self.database.write_transaction().await?;
                    db::retry_rate_limited_delivery(&mut tx, &row.id, delay, now()?).await?;
                    tx.commit().await?;
                    deferred.insert(capture.connection_id.clone());
                }
                adapters::SendOutcome::Rejected => self.settle_delivery(&row.id, DeliveryState::Rejected, None, "Platform rejected the message; no automatic retry.").await?,
                adapters::SendOutcome::Unknown => self.settle_delivery(&row.id, DeliveryState::Unknown, None, "External send outcome is unknown; never blindly replayed. Platform-specific reconciliation is required.").await?,
            }
            }
            if pages >= DELIVERY_PAGES_PER_PASS {
                return Ok(());
            }
        }
    }
    /// Reconcile a claimed/unknown send using an authenticated live echo, never
    /// by reading unrelated history or posting again. Telegram has no bot-send
    /// echo/idempotent query, so its unknown outcome remains explicitly unknown.
    pub(crate) async fn observe_delivery(
        &self,
        record: &db::ConnectionRecord,
        binding: i64,
        destination: &ExternalDestination,
        wire_id: &str,
        external_id: &str,
        text: &str,
    ) -> anyhow::Result<()> {
        let mut matching = vec![];
        for row in db::uncertain_deliveries(&self.database, &record.definition.id).await? {
            let intent: OutboundIntent = serde_json::from_str(&row.payload)?;
            let expected = match intent.capture.service {
                ConnectorService::Discord => row.id[row.id.len().saturating_sub(24)..].to_owned(),
                ConnectorService::Slack => {
                    uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_URL, row.id.as_bytes()).to_string()
                }
                ConnectorService::Telegram => continue,
            };
            if expected == wire_id
                && intent.capture.service == record.definition.draft.service
                && intent.capture.principal_id == record.principal_id
                && intent.capture.connection_revision == record.definition.revision
                && intent.capture.binding_revision == binding
                && intent.capture.destination == *destination
                && intent.text == text
            {
                matching.push(row.id);
            }
        }
        // A nonce collision is not proof of which effect happened.
        if matching.len() == 1 {
            let mut tx = self.database.write_transaction().await?;
            db::confirm_observed_delivery(&mut tx, &matching[0], external_id, now()?).await?;
            tx.commit().await?;
        }
        Ok(())
    }
    async fn failed_delivery_check(
        &self,
        delivery: &str,
        connection: &str,
        error: &anyhow::Error,
        permission_check: bool,
    ) -> anyhow::Result<()> {
        use adapters::CheckError;
        let rejected = matches!(
            error.downcast_ref::<CheckError>(),
            Some(CheckError::Rejected)
        ) || (permission_check && error.downcast_ref::<CheckError>().is_none());
        let delay = match error.downcast_ref::<CheckError>() {
            Some(CheckError::RetryAfter(delay)) => *delay,
            _ => 30,
        };
        let reason = if rejected {
            "Platform rejected credentials or destination permissions. Check credentials, membership and scopes, then reconnect; no message sent."
        } else {
            "Platform metadata is unavailable or rate limited; queued for a delayed retry. No message sent."
        };
        let mut tx = self.database.write_transaction().await?;
        if rejected {
            db::settle_delivery(
                &mut tx,
                delivery,
                DeliveryState::Blocked,
                None,
                reason,
                now()?,
            )
            .await?;
        }
        db::defer_delivery_checks(&mut tx, connection, delay, reason, now()?).await?;
        tx.commit().await
    }

    async fn settle_delivery(
        &self,
        id: &str,
        state: DeliveryState,
        external: Option<&str>,
        reason: &'static str,
    ) -> anyhow::Result<()> {
        let mut tx = self.database.write_transaction().await?;
        db::settle_delivery(&mut tx, id, state, external, reason, now()?).await?;
        tx.commit().await
    }
}

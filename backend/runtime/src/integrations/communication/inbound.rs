//! Verified deliveries enter one durable ledger before ACK/cursor advancement.
//! No unsolicited history fetch and no external text interpreted as authority.
use super::*;
use sha2::{Digest, Sha256};

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct VerifiedMessage {
    pub event_id: String,
    pub sender_id: String,
    pub destination: ExternalDestination,
    pub text: String,
    pub mentioned: bool,
}
#[derive(Clone, Serialize, Deserialize)]
struct SavedInbound {
    message: VerifiedMessage,
    capture: BindingCapture,
}
impl ConnectorRuntime {
    /// Called only by authenticated platform transport adapters. Ledger + cursor
    /// commit precedes Slack ACK and the next Telegram offset/Gateway resume seq.
    pub(crate) async fn receive(
        &self,
        connection: &db::ConnectionRecord,
        binding_revision: i64,
        message: Option<VerifiedMessage>,
        cursor: &str,
    ) -> anyhow::Result<()> {
        let mut tx = self.database.write_transaction().await?;
        let current = db::capture_current(
            &mut tx,
            &connection.principal_id,
            &connection.definition.id,
            connection.definition.revision,
            binding_revision,
        )
        .await?;
        if let Some(message) = message {
            anyhow::ensure!(
                message.event_id.len() <= 128 && message.sender_id.len() <= 128,
                "Platform event exceeds bounded input."
            );
            validate_destination(current.definition.draft.service, &message.destination)?;
            let access = &current.definition.draft.access;
            let oversized = message.text.len() > 32768;
            let allowed = !oversized
                && access.sender_ids.contains(&message.sender_id)
                && !message.text.trim().is_empty()
                && permits(access, &message.destination, ConnectorAction::ReceiveText)
                && (access.response_mode == ResponseMode::AllPermitted
                    || message.mentioned
                    || message.destination.direct);
            let capture = BindingCapture {
                principal_id: current.principal_id.clone(),
                bot_id: current.definition.draft.bot_id.clone(),
                connection_id: current.definition.id.clone(),
                connection_revision: current.definition.revision,
                binding_revision,
                service: current.definition.draft.service,
                destination: message.destination.clone(),
                work_run_id: None,
            };
            // The sender is part of the thread: one sender's private tool results and
            // memory must not be replayed into another sender's inference.
            let conversation_key = digest(&serde_json::to_vec(&(
                &capture.connection_id,
                capture.connection_revision,
                capture.binding_revision,
                &capture.bot_id,
                &capture.destination,
                &message.sender_id,
            ))?);
            let id = format!(
                "inbound_{}",
                digest(&serde_json::to_vec(&(
                    &current.definition.id,
                    &message.event_id
                ))?)
            );
            let sender = message.sender_id.clone();
            let event_id = message.event_id.clone();
            // Denied messages retain only dedupe/source facts, never message text.
            let payload = if allowed {
                serde_json::to_string(&SavedInbound { message, capture })?
            } else {
                "{}".into()
            };
            let inserted = db::receive(
                &mut tx,
                &id,
                &current.definition.id,
                current.definition.revision,
                binding_revision,
                &event_id,
                &conversation_key,
                &sender,
                &payload,
                allowed,
                now()?,
            )
            .await?;
            if inserted {
                db::audit(
                    &mut tx,
                    &current.definition.id,
                    if allowed {
                        "inbound_received"
                    } else {
                        "inbound_denied"
                    },
                    now()?,
                    if allowed {
                        "Verified text saved for normal scoped admission."
                    } else if oversized {
                        "External text exceeds the 32768-byte limit; body discarded."
                    } else {
                        "External event denied by explicit access policy."
                    },
                    None,
                )
                .await?;
            }
        }
        db::cursor(
            &mut tx,
            &current.definition.id,
            current.definition.revision,
            cursor,
        )
        .await?;
        tx.commit().await?;
        self.wake.notify_one();
        Ok(())
    }
    pub(crate) async fn admit_pending(&self) -> anyhow::Result<()> {
        let mut after = self.inbound_after.lock().await;
        for row in db::pending_inbound(&self.database, &after).await? {
            if self.lifecycle.is_stopping()
                || self
                    .owner_stopping
                    .load(std::sync::atomic::Ordering::SeqCst)
            {
                break;
            }
            // Advance even when this conversation cannot make progress.
            *after = row.id.clone();
            if row.state != "received" {
                // Reconcile claims; None is not permission to replay an unknown
                // admission. Keep the record for manual/engine reconciliation.
                if let Some(outcome) = self.admission.reconcile(&row.id).await? {
                    anyhow::ensure!(
                        outcome.chat_id > 0 && !outcome.work_id.is_empty(),
                        "Admission reconciliation returned no durable work handle."
                    );
                    let mut tx = self.database.write_transaction().await?;
                    db::settle_inbound(
                        &mut tx,
                        &row.id,
                        "admitted",
                        Some(&outcome.work_id),
                        Some(outcome.chat_id),
                        "Normal work admission reconciled.",
                        now()?,
                    )
                    .await?;
                    tx.commit().await?;
                }
                continue;
            }
            let input: SavedInbound = serde_json::from_str(&row.payload)?;
            let capture = &input.capture;
            let mut tx = self.database.write_transaction().await?;
            let authority = db::capture_current(
                &mut tx,
                &row.principal_id,
                &capture.connection_id,
                capture.connection_revision,
                capture.binding_revision,
            )
            .await;
            if authority.is_err() {
                db::settle_inbound(
                    &mut tx,
                    &row.id,
                    "blocked",
                    None,
                    None,
                    "Original bot/connector authority was revoked before admission.",
                    now()?,
                )
                .await?;
                tx.commit().await?;
                continue;
            }
            if let Err(reason) = self.admission.support() {
                db::settle_inbound(&mut tx, &row.id, "blocked", None, None, reason, now()?).await?;
                tx.commit().await?;
                continue;
            }
            // A subsequent event on a busy isolated thread has not reached
            // admission. Keep it RECEIVED, not an uncertain claimed operation;
            // the same event may be claimed once the ordinary run settles.
            if crate::storage::db::queries::runs::connector_admission::conversation_busy(
                &mut tx,
                &row.conversation_key,
            )
            .await?
            {
                tx.commit().await?;
                continue;
            }
            let claimed = db::claim_inbound(&mut tx, &row.id).await?;
            tx.commit().await?;
            if !claimed {
                continue;
            }
            // Admission adapter rechecks current Bot/tool/project authority at
            // its own normal atomic admission boundary, not just this check.
            match self.admission.admit(&row.id).await {
                Ok(outcome) => {
                    anyhow::ensure!(
                        outcome.chat_id > 0 && !outcome.work_id.is_empty(),
                        "Admission returned no durable work handle."
                    );
                    let mut tx = self.database.write_transaction().await?;
                    db::settle_inbound(
                        &mut tx,
                        &row.id,
                        "admitted",
                        Some(&outcome.work_id),
                        Some(outcome.chat_id),
                        "Normal scoped work admitted.",
                        now()?,
                    )
                    .await?;
                    tx.commit().await?;
                }
                // An adapter failure can be a lost ACK after commit. Persisted
                // claim stays reconcilable, never converted to fresh admission.
                Err(_) => {}
            }
        }
        Ok(())
    }
}
pub(crate) struct VerifiedInput {
    pub bot_id: String,
    pub sender_id: String,
    pub text: String,
    pub reply_binding: BindingCapture,
}

pub(crate) fn verified_input(
    event: &str,
    row: &db::delegation::VerifiedInbound,
) -> anyhow::Result<VerifiedInput> {
    // JSON can expand every accepted ASCII control byte to six bytes. This
    // separate stored-read bound includes the COMPLETE 32 KiB verified text
    // plus captured IDs, never a silently omitted/truncated body.
    anyhow::ensure!(
        row.payload.len() <= 256 * 1024,
        "Stored connector event exceeds its bound."
    );
    let saved: SavedInbound = serde_json::from_str(&row.payload)?;
    let c = &saved.capture;
    anyhow::ensure!(
        c.principal_id == row.owner_id
            && c.connection_id == row.connection_id
            && c.connection_revision == row.connection_revision
            && c.binding_revision == row.binding_revision
            && saved.message.sender_id == row.sender_id
            && saved.message.destination == c.destination
            && c.work_run_id.is_none(),
        "Stored verified connector event binding differs from its ledger."
    );
    let conversation_key = digest(&serde_json::to_vec(&(
        &c.connection_id,
        c.connection_revision,
        c.binding_revision,
        &c.bot_id,
        &c.destination,
        &saved.message.sender_id,
    ))?);
    anyhow::ensure!(
        row.conversation_key == conversation_key
            && !saved.message.text.trim().is_empty()
            && saved.message.text.len() <= 32768,
        "Stored verified connector thread or text is invalid."
    );
    let id = format!(
        "inbound_{}",
        digest(&serde_json::to_vec(&(
            &c.connection_id,
            &saved.message.event_id
        ))?)
    );
    anyhow::ensure!(
        event == id,
        "Stored connector event identity differs from its verified delivery."
    );
    Ok(VerifiedInput {
        bot_id: c.bot_id.clone(),
        sender_id: row.sender_id.clone(),
        text: saved.message.text,
        reply_binding: saved.capture,
    })
}
pub(crate) fn digest(bytes: &[u8]) -> String {
    data_encoding::HEXLOWER.encode(&Sha256::digest(bytes))
}

//! Ordered transport facts, shared snapshot-tail projection, durable settlement.
//! Losing this reader never stops or settles backend work.
use super::events::RunTicket;
use super::observation::RunSnapshot;
use super::RuntimeEvent;
use crate::connection::Session;
use kanto_client::connection::{RunEvents, Subscription};
use kanto_client::conversations::ConversationConnection;
use kanto_contracts::conversations::transcript::{TranscriptRequest, PAGE_SIZE};
use kanto_contracts::runs::SequencedAgentEvent;
use kanto_frontend_shared::conversations::ending::{ending_from_event, RunEnding};
use kanto_frontend_shared::conversations::replay::{unsettled_replay_frames, ReplayWindow};
use std::sync::mpsc::{SyncSender, TrySendError};

pub(super) async fn forward_stream(
    session: &Session,
    sender: &SyncSender<RuntimeEvent>,
    generation: u64,
    ticket: RunTicket,
    applied_cursor: i64,
) -> anyhow::Result<()> {
    // DISTINCT exact v3 read API, including terminal runs. 404 is Incompatible
    // in the client owner; never fall back to inspect/active/latest/start.
    let run = session
        .run_snapshot(&ticket.run_id)
        .await
        .into_current(session)?;
    anyhow::ensure!(
        run.run_id == ticket.run_id
            && run.chat_id == ticket.chat_id
            && ticket.accepted_sequence >= 0
            && applied_cursor >= ticket.accepted_sequence
            && run.snapshot_sequence >= applied_cursor,
        "Couldn't load the run. Nothing was sent again."
    );
    let request = TranscriptRequest {
        chat_id: ticket.chat_id,
        before: None,
        through: run.transcript_message_id,
        limit: PAGE_SIZE,
    };
    let history = session.connection().transcript_page(request).await?;
    let todos = session.connection().load_todos(ticket.chat_id).await?;
    let snapshot = RunSnapshot {
        todos,
        ticket,
        applied_cursor,
        run,
        history,
    };
    anyhow::ensure!(
        snapshot.valid(),
        "Couldn't load the run. Nothing was sent again."
    );
    let expected = snapshot.run.clone();
    let (installed, ready) = tokio::sync::oneshot::channel();
    publish(
        sender,
        RuntimeEvent::RunSnapshot {
            generation,
            snapshot,
            installed,
        },
    )
    .await?;
    // SAME reducer must install canonical history and the coherent projection
    // floor before subscribing. Replaced/stale reader rejection cannot race
    // ahead and project a tail onto a different owner's snapshot.
    let resume = ready
        .await
        .map_err(|_| anyhow::anyhow!("Stopped following the run. Nothing was sent again."))?
        .map_err(anyhow::Error::msg)?;
    anyhow::ensure!(
        resume.ticket.run_id == expected.run_id
            && resume.ticket.chat_id == expected.chat_id
            && resume.ticket.accepted_sequence == expected.snapshot_sequence
            && resume.after_sequence == expected.replay_after
            && resume.replay_through == expected.snapshot_sequence,
        "The run's updates were out of order. Reconnect to continue."
    );
    let events = session
        .subscribe_run(&resume.ticket.run_id, resume.after_sequence)
        .await
        .into_current(session)?;
    let ending = forward_events(
        SessionRunStream { session, events },
        sender,
        generation,
        resume.ticket,
        resume.after_sequence,
    )
    .await?;
    anyhow::ensure!(
        ending.is_some(),
        "Lost the run's updates before it finished. Reconnect to check on it."
    );
    Ok(())
}

trait RunStream {
    async fn next_event(&mut self) -> anyhow::Result<Option<SequencedAgentEvent>>;
}
struct SessionRunStream<'a, E: RunEvents> {
    session: &'a Session,
    events: Subscription<E>,
}
impl<E: RunEvents> RunStream for SessionRunStream<'_, E> {
    async fn next_event(&mut self) -> anyhow::Result<Option<SequencedAgentEvent>> {
        Ok(self.events.next().await.into_current(self.session)?)
    }
}

/// Keep sequence from the original envelope, including sparse retained replay
/// frames. Shared replay owns the boundary/call semantics, not a second reducer.
pub(super) async fn publish(
    sender: &SyncSender<RuntimeEvent>,
    mut event: RuntimeEvent,
) -> anyhow::Result<()> {
    loop {
        match sender.try_send(event) {
            Ok(()) => return Ok(()),
            // Bounded backpressure retains this exact observation, not a paid
            // retry or a dropped prefix. No thread/lock blocks the executor.
            Err(TrySendError::Full(retained)) => {
                event = retained;
                tokio::time::sleep(std::time::Duration::from_millis(2)).await;
            }
            Err(TrySendError::Disconnected(_)) => {
                anyhow::bail!("Stopped following the run. It keeps running.")
            }
        }
    }
}

async fn forward_replay(
    replay: Vec<SequencedAgentEvent>,
    sender: &SyncSender<RuntimeEvent>,
    generation: u64,
    ticket: &RunTicket,
) -> anyhow::Result<()> {
    for frame in unsettled_replay_frames(&replay) {
        publish(
            sender,
            RuntimeEvent::SequencedAgent(generation, ticket.clone(), frame),
        )
        .await?;
    }
    Ok(())
}

async fn forward_events(
    mut stream: impl RunStream,
    sender: &SyncSender<RuntimeEvent>,
    generation: u64,
    ticket: RunTicket,
    after_sequence: i64,
) -> anyhow::Result<Option<RunEnding>> {
    anyhow::ensure!(
        after_sequence >= 0 && after_sequence <= ticket.accepted_sequence,
        "Couldn't replay the run. Reconnect to continue."
    );
    let mut replay = ReplayWindow::default();
    let mut cursor = after_sequence;
    let mut replaying = ticket.accepted_sequence > after_sequence;
    while let Some(envelope) = stream.next_event().await? {
        // Subscription validates monotonicity; additionally reject missing facts
        // before projecting a sparse replay. Never renumber a gap away.
        anyhow::ensure!(
            cursor.checked_add(1) == Some(envelope.sequence),
            "Missed updates after {} (got {}). Reconnect to continue.",
            cursor,
            envelope.sequence
        );
        cursor = envelope.sequence;
        let ending = ending_from_event(&envelope.event);
        if replaying {
            replay.push(envelope)?;
            // Runtime may persist cosmetic Done AFTER its durable terminal.
            // The exact terminal sequence wins without reading later cosmetics
            // or inventing an event at snapshot_sequence.
            if cursor >= ticket.accepted_sequence || ending.is_some() {
                forward_replay(
                    std::mem::take(&mut replay).into_frames(),
                    sender,
                    generation,
                    &ticket,
                )
                .await?;
                replaying = false;
            }
        } else {
            publish(
                sender,
                RuntimeEvent::SequencedAgent(generation, ticket.clone(), envelope),
            )
            .await?;
        }
        // Terminal is already durable. Do not await EOF/Done or let a later read
        // error downgrade it to RuntimeEvent::Failed/Disconnected.
        if ending.is_some() {
            return Ok(ending);
        }
    }
    anyhow::ensure!(
        !replaying,
        "Couldn't replay the run. Reconnect to continue."
    );
    Ok(None)
}

#[cfg(test)]
mod tests;

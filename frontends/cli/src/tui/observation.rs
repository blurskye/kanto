//! Read-only exact-run snapshot handoff into the existing retained owner.
//! There is no execution/retry owner or second transcript projection here.
use super::events::RunTicket;
use kanto_contracts::{
    conversations::transcript::{TranscriptPage, TranscriptRequest, PAGE_SIZE},
    runs::ActiveAgentRun,
};

#[derive(Debug)]
pub(crate) struct RunSnapshot {
    pub ticket: RunTicket,
    /// Captured retained projection cursor, not a newly observed event count.
    pub applied_cursor: i64,
    pub run: ActiveAgentRun,
    pub history: TranscriptPage,
    pub todos: Vec<kanto_contracts::todos::Todo>,
}
impl RunSnapshot {
    pub(crate) fn request(&self) -> TranscriptRequest {
        TranscriptRequest {
            chat_id: self.ticket.chat_id,
            before: None,
            through: self.run.transcript_message_id,
            limit: PAGE_SIZE,
        }
    }
    pub(crate) fn valid(&self) -> bool {
        !self.ticket.run_id.is_empty()
            && self.ticket.chat_id > 0
            && self.ticket.accepted_sequence >= 0
            && self.applied_cursor >= self.ticket.accepted_sequence
            && self.run.run_id == self.ticket.run_id
            && self.run.chat_id == self.ticket.chat_id
            && self.run.snapshot_sequence >= self.applied_cursor
            && self.run.transcript_message_id >= 0
            && self.run.replay_after >= 0
            && self.run.replay_after <= self.run.snapshot_sequence
            && super::sessions::valid_transcript_page(&self.request(), &self.history)
    }
}

#[derive(Debug)]
pub(crate) struct RunResume {
    pub ticket: RunTicket,
    pub after_sequence: i64,
    pub replay_through: i64,
}
impl RunResume {
    pub(crate) fn valid_for(&self, snapshot: &RunSnapshot) -> bool {
        self.ticket.run_id == snapshot.ticket.run_id
            && self.ticket.chat_id == snapshot.ticket.chat_id
            && self.ticket.accepted_sequence == snapshot.run.snapshot_sequence
            && self.after_sequence == snapshot.run.replay_after
            && self.replay_through == snapshot.run.snapshot_sequence
    }
}

impl super::TuiApp {
    pub(super) fn install_run_observation(
        &mut self,
        owner: &super::events::RequestOwner,
        snapshot: RunSnapshot,
    ) -> anyhow::Result<RunResume> {
        anyhow::ensure!(
            snapshot.valid(),
            "Couldn't load the run. Nothing was sent again."
        );
        let resume = self.sessions.install_run_observation(
            owner,
            &snapshot.ticket,
            snapshot.applied_cursor,
            |chat| {
                let resume = chat.transcript.transcript.install_observation(&snapshot)?;
                chat.transcript
                    .transcript
                    .load_todos(snapshot.todos.clone());
                chat.transcript.through = snapshot.run.transcript_message_id;
                // Re-traverse from the new tail to cover any intervening pages;
                // known canonical IDs upsert in place. Keeping the older cursor
                // could silently skip a newly committed middle page. No retained
                // row/reading anchor is discarded by this keyset read frontier.
                chat.transcript.next_before = snapshot.history.next_before;
                for entry in &snapshot.history.entries {
                    let id = chat.transcript.transcript.upsert_entry(entry.clone())?;
                    chat.transcript.content.insert(entry.message.id, id);
                }
                chat.chat_project = snapshot.history.project.clone();
                super::refresh_inspector(&mut chat.transcript);
                if chat
                    .run()
                    .is_none_or(|run| run.ending.is_none_or(|ending| !ending.is_durable()))
                {
                    chat.transcript.running = snapshot.run.status.is_active();
                    chat.transcript.status = if snapshot.run.status.is_active() {
                        if chat.transcript.cancel_requested {
                            "Stopping…".into()
                        } else {
                            "Following the run".into()
                        }
                    } else {
                        "Finishing…".into()
                    };
                }
                Ok(resume)
            },
        )?;
        Ok(resume)
    }
}

//! What needs you and what is running, on this computer and on every paired machine. Each
//! machine's event stream (kanto-client `events::subscribe`) keeps it live: an attention change
//! reads that machine's list again, a run change moves its running set. Nothing polls.

pub(crate) mod notifications;

use crate::{net, session::Session};
use futures_util::StreamExt;
use gpui::{Context, EventEmitter, Task};
use kanto_client::{
    attention::AttentionConnection,
    bots::BotConnection,
    configuration::ConfigurationConnection,
    connection::ClientError,
    events::{subscribe, tokio_sleeper, Update},
    machines_client,
    native::NativeConnection,
};
use kanto_contracts::attention::{AttentionFeed, AttentionKind};
use kanto_contracts::bots::BotChange;
use kanto_contracts::events::{AppEvent, ChangeDomain};
use kanto_contracts::{conversations::sessions::StoredChatSummary, runs::RunLifecycleState};
use kanto_frontend_shared::presentation::row_status::{
    due_at, facts_from, row_status, settle, RowStatus, Shown, StatusFacts,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A machine: `None` is this computer, `Some(id)` a paired machine.
pub type MachineKey = Option<String>;

fn chat_facts(
    feed: Option<&AttentionFeed>,
    chat: &StoredChatSummary,
    running: bool,
) -> StatusFacts {
    facts_from(
        feed.unwrap_or(&AttentionFeed {
            rows: Vec::new(),
            count: 0,
        }),
        chat,
        running,
    )
}

struct ChatMark {
    chat: StoredChatSummary,
    shown: Option<Shown>,
    wake: Option<Task<()>>,
}

/// A bot needs you when its newest chat waits on you or failed unseen, or, while it is not
/// working, when the dashboard has a row about it or a copy of it waits (the web's sidebar
/// `needs_you` and `bot_needs_you`). Its eyes lift.
pub fn bot_attention(
    feed: Option<&AttentionFeed>,
    changes: &[BotChange],
    bot_id: &str,
    status: RowStatus,
) -> bool {
    matches!(
        status,
        RowStatus::Ask | RowStatus::Question | RowStatus::Failed
    ) || (status != RowStatus::Working
        && (feed.is_some_and(|feed| {
            feed.rows
                .iter()
                .any(|row| row.bot_id.as_deref() == Some(bot_id) && !row.seen)
        }) || changes.iter().any(|change| change.bot_id == bot_id)))
}

/// The count beside Dashboard: rows plus waiting bot copies, `None` at zero and while the list
/// is unknown.
pub fn badge(feed: Option<&AttentionFeed>, changes: usize) -> Option<u32> {
    feed.map(|feed| feed.count.saturating_add(changes as u32))
        .filter(|count| *count > 0)
}

/// The machine's saved name, or a plain fallback before it loads.
pub fn machine_label(name: &str) -> String {
    if name.trim().is_empty() {
        "This machine".into()
    } else {
        name.to_owned()
    }
}

/// One machine's live state.
pub struct Machine {
    pub key: MachineKey,
    pub label: String,
    /// `None` until it loads or when it cannot be read.
    feed: Option<AttentionFeed>,
    changes: Vec<BotChange>,
    /// `None` until the stream first answers or fails.
    pub online: Option<bool>,
    /// Run id to its chat, for runs that are queued, running or stopping.
    running: HashMap<String, i64>,
    runtime_id: Option<String>,
    marks: HashMap<i64, ChatMark>,
    _watch: Task<()>,
}

impl Machine {
    fn badge(&self) -> Option<u32> {
        badge(self.feed.as_ref(), self.changes.len())
    }
}

/// Something the stream told one machine's watch.
enum Push {
    Feed(AttentionFeed, Vec<BotChange>),
    Online(bool),
    Run {
        run_id: String,
        chat_id: i64,
        live: bool,
    },
    Settled(String),
    Workers(i64),
}

pub enum LiveEvent {
    /// Attention or running work changed on this machine, so its lists may have changed.
    Lists(MachineKey),
}

pub(crate) struct WorkersEvent(pub MachineKey, pub i64);

pub struct Live {
    local: Session,
    machines: Vec<Machine>,
    started: Instant,
    _name: Option<Task<()>>,
}

impl EventEmitter<LiveEvent> for Live {}
impl EventEmitter<WorkersEvent> for Live {}

type Connect = Arc<dyn Fn() -> Result<NativeConnection, ClientError> + Send + Sync>;

impl Live {
    pub fn new(local: Session, cx: &mut Context<Self>) -> Self {
        let mut live = Self {
            local,
            machines: Vec::new(),
            started: Instant::now(),
            _name: None,
        };
        live.refresh_machines(cx);
        live
    }

    /// Read the paired machines and this machine's name again, keeping the watches of machines
    /// that are still saved. Called when the machine menu opens.
    pub fn refresh_machines(&mut self, cx: &mut Context<Self>) {
        let mut wanted: Vec<(MachineKey, String)> = vec![(None, String::new())];
        if let Ok(saved) = machines_client::list_machines() {
            wanted.extend(
                saved
                    .into_iter()
                    .map(|machine| (Some(machine.profile.id), machine.profile.label)),
            );
        }
        let mut kept = std::mem::take(&mut self.machines);
        for (key, label) in wanted {
            match kept.iter().position(|machine| machine.key == key) {
                Some(index) => {
                    let mut machine = kept.swap_remove(index);
                    if key.is_some() {
                        machine.label = label;
                    }
                    self.machines.push(machine);
                }
                None => {
                    let watch = self.watch(key.clone(), cx);
                    self.machines.push(Machine {
                        label: if key.is_some() {
                            label
                        } else {
                            machine_label("")
                        },
                        runtime_id: key.is_none().then(|| self.local.runtime_id.clone()),
                        key,
                        feed: None,
                        changes: Vec::new(),
                        online: None,
                        running: HashMap::new(),
                        marks: HashMap::new(),
                        _watch: watch,
                    });
                }
            }
        }
        let connection = self.local.connection.clone();
        let name = net::spawn(cx, async move {
            connection
                .load_configuration()
                .await
                .map(|configuration| configuration.machine_name)
        });
        self._name = Some(cx.spawn(async move |this, cx| {
            if let Ok(name) = name.await {
                this.update(cx, |live, cx| {
                    if let Some(local) = live.machines.iter_mut().find(|m| m.key.is_none()) {
                        local.label = machine_label(name.as_deref().unwrap_or_default());
                        cx.notify();
                    }
                })
                .ok();
            }
        }));
        cx.notify();
    }

    /// Follow one machine's event stream. Dropping the task drops the stream.
    fn watch(&self, key: MachineKey, cx: &mut Context<Self>) -> Task<()> {
        let connect: Connect = match key.clone() {
            None => {
                let connection = self.local.connection.clone();
                Arc::new(move || Ok(connection.clone()))
            }
            Some(id) => Arc::new(move || {
                // A machine that is no longer paired will not come back on a retry.
                machines_client::saved_connection(&id)
                    .map(NativeConnection::from)
                    .map_err(|error| ClientError::Refused {
                        status: 404,
                        message: error.to_string(),
                    })
            }),
        };
        let (sender, mut pushes) = futures_channel::mpsc::unbounded();
        let stream = net::spawn(cx, follow(connect, sender));
        cx.spawn(async move |this, cx| {
            let _stream = stream;
            while let Some(push) = pushes.next().await {
                if this
                    .update(cx, |live, cx| live.apply(&key, push, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
    }

    fn apply(&mut self, key: &MachineKey, push: Push, cx: &mut Context<Self>) {
        let Some(machine) = self.machines.iter_mut().find(|m| &m.key == key) else {
            return;
        };
        match push {
            Push::Feed(feed, changes) => {
                machine.feed = Some(feed);
                machine.changes = changes;
                cx.emit(LiveEvent::Lists(key.clone()));
            }
            Push::Online(online) => {
                machine.online = Some(online);
                // Runs that ended while the stream was away would stay lit forever.
                if !online && !machine.running.is_empty() {
                    machine.running.clear();
                    cx.emit(LiveEvent::Lists(key.clone()));
                }
            }
            Push::Run {
                run_id,
                chat_id,
                live,
            } => {
                let changed = if live {
                    machine.running.insert(run_id, chat_id).is_none()
                } else {
                    machine.running.remove(&run_id).is_some()
                };
                if changed {
                    cx.emit(LiveEvent::Lists(key.clone()));
                }
            }
            Push::Workers(chat) => {
                cx.emit(WorkersEvent(key.clone(), chat));
                return;
            }
            Push::Settled(run_id) => {
                machine.running.remove(&run_id);
                cx.emit(LiveEvent::Lists(key.clone()));
            }
        }
        self.refresh_marks(key, cx);
    }

    pub fn update_chats(
        &mut self,
        key: &MachineKey,
        runtime_id: &str,
        chats: &[StoredChatSummary],
        cx: &mut Context<Self>,
    ) {
        let Some(machine) = self.machines.iter_mut().find(|machine| &machine.key == key) else {
            return;
        };
        if machine.runtime_id.as_deref() != Some(runtime_id) {
            machine.runtime_id = Some(runtime_id.to_owned());
            machine.marks.clear();
        }
        let mut previous = std::mem::take(&mut machine.marks);
        machine.marks = chats
            .iter()
            .map(|chat| {
                let old = previous.remove(&chat.id);
                let (shown, wake) = old.map_or((None, None), |mark| (mark.shown, mark.wake));
                (
                    chat.id,
                    ChatMark {
                        chat: chat.clone(),
                        shown,
                        wake,
                    },
                )
            })
            .collect();
        self.refresh_marks(key, cx);
    }

    fn refresh_marks(&mut self, key: &MachineKey, cx: &mut Context<Self>) {
        let now = self.started.elapsed().as_millis() as u64;
        let Some(machine) = self.machines.iter_mut().find(|machine| &machine.key == key) else {
            return;
        };
        for (id, mark) in &mut machine.marks {
            let running = machine.running.values().any(|chat_id| chat_id == id);
            let mut facts = chat_facts(machine.feed.as_ref(), &mark.chat, running);
            facts.bot_ask = false;
            let next = settle(mark.shown, row_status(&facts), now);
            if mark.shown.as_ref().and_then(due_at) != due_at(&next) {
                mark.wake = due_at(&next).map(|due| {
                    let key = key.clone();
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(due.saturating_sub(now)))
                            .await;
                        this.update(cx, |live, cx| live.refresh_marks(&key, cx))
                            .ok();
                    })
                });
            }
            mark.shown = Some(next);
        }
        cx.notify();
    }

    fn machine(&self, key: &MachineKey) -> Option<&Machine> {
        self.machines.iter().find(|machine| &machine.key == key)
    }

    pub fn machines(&self) -> &[Machine] {
        &self.machines
    }

    /// Everything that needs you, on every machine; hidden at zero and while unknown.
    pub fn count(&self) -> Option<u32> {
        self.machines
            .iter()
            .filter_map(Machine::badge)
            .reduce(u32::saturating_add)
    }

    /// The last attention feed received from this machine's push watch.
    pub fn feed(&self, key: &MachineKey) -> Option<&AttentionFeed> {
        self.machine(key)?.feed.as_ref()
    }

    pub fn running(&self, key: &MachineKey, chat_id: i64) -> bool {
        self.machine(key)
            .is_some_and(|machine| machine.running.values().any(|chat| *chat == chat_id))
    }

    pub fn status(&self, runtime_id: &str, chat_id: i64) -> RowStatus {
        self.machines
            .iter()
            .find(|machine| machine.runtime_id.as_deref() == Some(runtime_id))
            .map_or(RowStatus::Idle, |machine| {
                if let Some(shown) = machine.marks.get(&chat_id).and_then(|mark| mark.shown) {
                    shown.status
                } else if machine.running.values().any(|id| *id == chat_id) {
                    RowStatus::Working
                } else {
                    RowStatus::Idle
                }
            })
    }

    pub fn bot_status(
        &self,
        key: &MachineKey,
        bot_id: &str,
        chat_id: Option<i64>,
    ) -> (RowStatus, bool) {
        let Some(machine) = self.machine(key) else {
            return (RowStatus::Idle, false);
        };
        let chat_status = machine
            .runtime_id
            .as_deref()
            .zip(chat_id)
            .map_or(RowStatus::Idle, |(runtime, chat)| {
                self.status(runtime, chat)
            });
        let mut facts = StatusFacts::default();
        if let Some(feed) = &machine.feed {
            for row in feed.rows.iter().filter(|row| {
                !row.seen
                    && (row.bot_id.as_deref() == Some(bot_id)
                        || chat_id.is_some() && row.chat_id == chat_id)
            }) {
                facts.bot_ask |= matches!(row.kind, AttentionKind::BotAsk { .. });
                facts.question |= matches!(row.kind, AttentionKind::Question { .. });
            }
        }
        let waiting = row_status(&facts);
        let status = if waiting == RowStatus::Idle {
            chat_status
        } else {
            waiting
        };
        (
            status,
            bot_attention(machine.feed.as_ref(), &machine.changes, bot_id, status),
        )
    }

    pub fn offline(&self, key: &MachineKey) -> bool {
        self.machine(key)
            .is_some_and(|machine| machine.online == Some(false))
    }
}

/// Read the stream until the machine refuses this device, telling the view what changed.
async fn follow(connect: Connect, sender: futures_channel::mpsc::UnboundedSender<Push>) {
    let (changes, mut changed) = tokio::sync::watch::channel(());
    let notification_connect = connect.clone();
    tokio::select! {
        _ = follow_events(connect, sender, changes) => {},
        _ = async move {
            let mut inbox = notifications::Inbox::default();
            while changed.changed().await.is_ok() {
                if let Ok(connection) = notification_connect() {
                    inbox.changed(&connection).await;
                }
            }
        } => {},
    }
}

async fn follow_events(
    connect: Connect,
    sender: futures_channel::mpsc::UnboundedSender<Push>,
    changes: tokio::sync::watch::Sender<()>,
) {
    let opener = connect.clone();
    let mut events = subscribe(move || opener(), tokio_sleeper());
    let send = |push: Push| sender.unbounded_send(push).is_ok();
    while let Some(update) = events.next().await {
        let alive = match update {
            Update::Event(event) => {
                if matches!(
                    &event,
                    AppEvent::DataChanged {
                        domain: ChangeDomain::All | ChangeDomain::Notifications,
                    }
                ) {
                    // Coalesce while reading durable pages; notification I/O cannot hold up the sidebar.
                    let _ = changes.send(());
                }
                send(Push::Online(true))
                    && match event {
                        // A fresh stream starts with this, so the list loads as it opens.
                        AppEvent::AttentionChanged { .. }
                        | AppEvent::DataChanged {
                            domain:
                                ChangeDomain::All | ChangeDomain::Sidebar | ChangeDomain::Notifications,
                        } => read_feed(&connect).await.is_none_or(&send),
                        AppEvent::DataChanged { .. } => true,
                        AppEvent::WorkersChanged { chat_id } => send(Push::Workers(chat_id)),
                        AppEvent::RunChanged {
                            run_id,
                            chat_id,
                            status,
                            ..
                        } => send(Push::Run {
                            run_id,
                            chat_id,
                            live: matches!(
                                status,
                                RunLifecycleState::Queued
                                    | RunLifecycleState::Running
                                    | RunLifecycleState::Cancelling
                            ),
                        }),
                        // A bot run that ended may have left changes in its copy.
                        AppEvent::RunSettled { run_id } => {
                            send(Push::Settled(run_id))
                                && read_feed(&connect).await.is_none_or(&send)
                        }
                        AppEvent::Heartbeat => true,
                    }
            }
            Update::Reconnecting { .. } => send(Push::Online(false)),
            Update::Ended(_) => {
                send(Push::Online(false));
                return;
            }
        };
        if !alive {
            return;
        }
    }
}

/// The machine's attention list and its waiting bot copies. A missed read does
/// not change reachability; only the event stream can mark a machine offline.
async fn read_feed(connect: &Connect) -> Option<Push> {
    let connection = connect().ok()?;
    let (feed, changes) = futures_util::join!(connection.attention(), connection.bot_changes());
    Some(Push::Feed(feed.ok()?, changes.unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_contracts::attention::AttentionRow;

    fn row(chat_id: i64, kind: AttentionKind, seen: bool) -> AttentionRow {
        AttentionRow {
            event_id: format!("e:{chat_id}:{seen}"),
            kind,
            bot_id: None,
            project_id: None,
            chat_id: Some(chat_id),
            since: 0,
            seen,
        }
    }

    fn failed() -> AttentionKind {
        AttentionKind::FailedRun {
            run_id: "r".into(),
            title: "t".into(),
            message: "m".into(),
            settled_at: 0,
        }
    }

    #[test]
    fn sidebar_status_prefers_working_and_clears_when_seen() {
        let chat = StoredChatSummary {
            id: 1,
            title: String::new(),
            updated_at: String::new(),
            seen_through: Some(1),
            last_message_id: Some(2),
            project_id: None,
            bot_ids: Vec::new(),
            limited: false,
            resets_at: None,
            stop: None,
        };
        let mut feed = AttentionFeed {
            rows: vec![row(1, failed(), false)],
            count: 1,
        };
        let raw = |chat: &StoredChatSummary, feed: &AttentionFeed, running| {
            row_status(&chat_facts(Some(feed), chat, running))
        };
        let working = settle(None, raw(&chat, &feed, true), 0);
        assert_eq!(working.status, RowStatus::Working);
        let failed = raw(&chat, &feed, false);
        let pending = settle(Some(working), failed, 1);
        assert_eq!(
            settle(Some(pending), failed, 5000).status,
            RowStatus::Working
        );
        assert_eq!(
            settle(Some(pending), failed, 5001).status,
            RowStatus::Failed
        );
        feed.rows[0].seen = true;
        assert_eq!(raw(&chat, &feed, false), RowStatus::Done);
        let chat = StoredChatSummary {
            seen_through: chat.last_message_id,
            ..chat
        };
        assert_eq!(raw(&chat, &feed, false), RowStatus::Idle);
    }

    #[test]
    fn a_bot_needs_you_for_its_chat_or_its_dashboard_rows_unless_it_is_working() {
        let mut waiting = row(1, failed(), false);
        waiting.chat_id = Some(9);
        waiting.bot_id = Some("juno".into());
        let feed = AttentionFeed {
            rows: vec![row(1, failed(), false), waiting],
            count: 2,
        };
        // Its newest chat failed unseen.
        assert!(bot_attention(Some(&feed), &[], "kanto", RowStatus::Failed));
        // A dashboard row about it, while it is idle; not while it works.
        assert!(bot_attention(Some(&feed), &[], "juno", RowStatus::Idle));
        assert!(!bot_attention(Some(&feed), &[], "juno", RowStatus::Working));
        assert!(!bot_attention(Some(&feed), &[], "quill", RowStatus::Idle));
        assert!(!bot_attention(None, &[], "juno", RowStatus::Idle));
    }

    #[test]
    fn sidebar_count_adds_bot_copies_and_hides_at_zero() {
        let feed = AttentionFeed {
            rows: Vec::new(),
            count: 2,
        };
        assert_eq!(badge(Some(&feed), 1), Some(3));
        assert_eq!(badge(None, 4), None);
        let empty = AttentionFeed {
            rows: Vec::new(),
            count: 0,
        };
        assert_eq!(badge(Some(&empty), 0), None);
    }

    #[test]
    fn sidebar_machine_row_names_an_unnamed_machine() {
        assert_eq!(machine_label("  "), "This machine");
        assert_eq!(machine_label("desync"), "desync");
    }
}

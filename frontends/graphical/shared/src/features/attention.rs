//! What needs the owner, from the runtime's one attention list: the count beside
//! Dashboard, the glyph on a chat row that waits for you or failed, and the rows
//! the dashboard lists. Fetched on load and whenever the chat list, the running
//! chat or the signed-in owner changes; the machine's event stream keeps it live.
use crate::models::AppState;
use dioxus::prelude::*;
use kanto_client::{attention::AttentionConnection, bots::BotConnection};
use kanto_contracts::attention::{AttentionFeed, AttentionKind};
use kanto_contracts::bots::BotChange;
use kanto_frontend_shared::presentation::row_status::{facts_from, row_status, RowStatus};

pub(crate) mod needs;
pub(crate) mod reset;

pub(crate) fn sidebar_status(
    app: &AppState,
    live: Option<Live>,
    feed: Option<&AttentionFeed>,
    id: usize,
    bot: Option<&str>,
) -> RowStatus {
    let running = id > 0
        && (app.chat.pending_run_chat_id == Some(id as i64)
            || live
                .is_some_and(|live| live.running.read().values().any(|chat| *chat == id as i64)));
    let blank = AttentionFeed {
        rows: Vec::new(),
        count: 0,
    };
    let fallback = kanto_contracts::conversations::sessions::StoredChatSummary {
        id: id as i64,
        title: String::new(),
        updated_at: String::new(),
        project_id: None,
        bot_ids: Vec::new(),
        limited: false,
        resets_at: None,
        stop: None,
        last_message_id: None,
        seen_through: None,
    };
    let summary = app
        .projects
        .chat_activity
        .get(&id)
        .and_then(|activity| activity.summary.as_ref())
        .unwrap_or(&fallback);
    let mut facts = facts_from(feed.unwrap_or(&blank), summary, running);
    if let Some((chat, ending)) = app.chat.last_run_ending {
        if chat == id as i64 {
            facts.working = false;
            facts.question = false;
            facts.failed_unseen |=
                ending == crate::features::conversations::state::RunEnding::Failed;
        }
    }
    facts.bot_ask = facts.bot_ask
        || bot.is_some_and(|bot| {
            feed.is_some_and(|feed| {
                feed.rows.iter().any(|row| {
                    !row.seen
                        && row.bot_id.as_deref() == Some(bot)
                        && matches!(&row.kind, AttentionKind::BotAsk { .. })
                })
            })
        });
    row_status(&facts)
}

/// What needs the owner, kept for the whole window: the attention list, the bot
/// copies waiting to be merged, and a counter that moves whenever a run changes.
/// The machine's event stream drives all three; nothing polls.
#[derive(Clone, Copy)]
pub(crate) struct Live {
    /// `None` until it loads or when it cannot be read: the count then stays
    /// hidden rather than showing zero.
    pub feed: Memo<Option<AttentionFeed>>,
    pub changes: Memo<Vec<BotChange>>,
    /// Moves on every run event, so run lists read again.
    pub runs: Signal<u64>,
    pub accounts: Signal<u64>,
    pub catalog: Signal<u64>,
    running: Signal<std::collections::BTreeMap<String, i64>>,
    workers: Signal<std::collections::BTreeMap<i64, u64>>,
    pub resets: reset::Owner,
    refresh: Signal<u64>,
    menu: Option<crate::features::conversations::menu::Menu>,
}

impl Live {
    pub(crate) fn worker_revision(self, chat_id: i64) -> u64 {
        self.workers.read().get(&chat_id).copied().unwrap_or(0)
    }

    /// Read the list again now, after acting on a row.
    pub(crate) fn reload(mut self) {
        self.refresh += 1;
    }
    /// Apply an invalidation from the window's existing push subscription.
    pub(crate) fn changed(mut self, event: kanto_contracts::events::AppEvent) {
        use kanto_contracts::events::{AppEvent, ChangeDomain};
        if matches!(
            event,
            AppEvent::DataChanged {
                domain: ChangeDomain::All | ChangeDomain::Sidebar
            } | AppEvent::RunSettled { .. }
        ) {
            if let Some(menu) = self.menu {
                menu.refresh_inspection();
            }
        }
        match event {
            AppEvent::AttentionChanged { .. }
            | AppEvent::DataChanged {
                domain: ChangeDomain::All | ChangeDomain::Sidebar | ChangeDomain::Notifications,
            } => {
                self.refresh += 1;
                if matches!(
                    event,
                    AppEvent::DataChanged {
                        domain: ChangeDomain::All
                    }
                ) {
                    self.runs += 1;
                    self.accounts += 1;
                    self.catalog += 1;
                }
            }
            AppEvent::DataChanged {
                domain: ChangeDomain::Accounts,
            } => self.accounts += 1,
            AppEvent::DataChanged {
                domain: ChangeDomain::Catalog,
            } => self.catalog += 1,
            AppEvent::WorkersChanged { chat_id } => {
                let mut workers = self.workers.write();
                let revision = workers.entry(chat_id).or_default();
                *revision = revision.wrapping_add(1);
            }
            AppEvent::RunChanged {
                run_id,
                chat_id,
                status,
                ..
            } => {
                if status.is_active() {
                    self.running.write().insert(run_id, chat_id);
                } else {
                    self.running.write().remove(&run_id);
                }
                self.runs += 1;
            }
            AppEvent::RunSettled { run_id } => {
                self.running.write().remove(&run_id);
                self.runs += 1;
                self.refresh += 1;
            }
            _ => {}
        }
    }
    /// How many things need you, bot copies included; hidden at zero.
    pub(crate) fn count(&self) -> Option<u32> {
        badge(self.feed.read().as_ref(), self.changes.read().len())
    }
}

/// The badge beside Dashboard: rows plus waiting bot copies, `None` at zero and
/// while the list is unknown.
pub(crate) fn badge(feed: Option<&AttentionFeed>, changes: usize) -> Option<u32> {
    feed.map(|feed| {
        let typed = feed
            .rows
            .iter()
            .filter(|row| matches!(row.kind, AttentionKind::Changes { .. }))
            .count();
        feed.count
            .saturating_sub(typed as u32)
            .saturating_add(changes as u32)
    })
    .filter(|count| *count > 0)
}

/// One truth for the Bots list too: does this bot have a row that needs you?
pub(crate) fn bot_needs_you(
    feed: Option<&AttentionFeed>,
    changes: &[BotChange],
    bot_id: &str,
) -> bool {
    feed.is_some_and(|feed| {
        feed.rows
            .iter()
            .any(|row| row.bot_id.as_deref() == Some(bot_id) && !row.seen)
    }) || changes.iter().any(|change| change.bot_id == bot_id)
}

/// Mounted once above both wide and narrow shells. Reads on load, when the owner,
/// chat list or running chat changes, and whenever the machine says so.
pub(crate) fn provide(app: Signal<AppState>) -> Live {
    let refresh = use_signal(|| 0_u64);
    let runs = use_signal(|| 0_u64);
    let accounts = use_signal(|| 0_u64);
    let catalog = use_signal(|| 0_u64);
    let running = use_signal(std::collections::BTreeMap::new);
    let workers = use_signal(std::collections::BTreeMap::new);
    let resets = reset::provide(app, refresh);
    let key = use_memo(move || {
        let state = app.read();
        (
            state.auth.owner_identity(),
            state.projects.chat_list_epoch.clone(),
            state.chat.pending_run_chat_id,
        )
    });
    let loaded = use_resource(move || {
        let _ = key();
        let _ = refresh();
        let source = crate::features::run_view::capture(app);
        async move {
            let endpoint = source.endpoint().ok()?;
            let (feed, changes) = futures_util::join!(endpoint.attention(), endpoint.bot_changes());
            let feed = feed.ok()?;
            source
                .authority_current()
                .then(|| (feed, changes.unwrap_or_default()))
        }
    });
    let feed = use_memo(move || loaded.read().clone().flatten().map(|(feed, _)| feed));
    let changes = use_memo(move || {
        loaded
            .read()
            .clone()
            .flatten()
            .map(|(_, changes)| changes)
            .unwrap_or_default()
    });
    let owner = use_memo(move || app.read().auth.owner_identity());
    let live = Live {
        feed,
        changes,
        runs,
        accounts,
        catalog,
        running,
        workers,
        resets,
        refresh,
        menu: try_consume_context(),
    };
    use_effect(move || {
        let _ = owner();
        let mut running = running;
        running.write().clear();
        let mut workers = workers;
        workers.write().clear();
    });
    let _stream = use_resource(move || {
        let _ = owner();
        let source = crate::features::run_view::capture(app);
        listen(source, live)
    });
    use_context_provider(|| live)
}

/// The shared list; a surface mounted outside the shells reads its own.
/// Whether to inherit is decided on the first render: once this scope provides
/// its own list it would find it, and skipping `provide`'s hooks then breaks hook order.
pub(crate) fn use_live(app: Signal<AppState>) -> Live {
    match use_hook(try_consume_context::<Live>) {
        Some(live) => live,
        None => provide(app),
    }
}

/// The attention list for the signed-in owner, as the sidebar reads it.
pub(crate) fn use_feed(app: Signal<AppState>) -> Memo<Option<AttentionFeed>> {
    use_live(app).feed
}

/// Follows the machine's event stream: attention changes read the list again,
/// run changes move the run counter. Ends when the owner changes or the machine
/// refuses this device. Server rendering and tests have no stream.
#[cfg(any(
    target_arch = "wasm32",
    all(
        target_os = "linux",
        feature = "desktop-client",
        not(feature = "server")
    )
))]
async fn listen(source: crate::features::run_view::Source, live: Live) {
    use kanto_client::events::{subscribe, Sleeper, Update};
    let Ok(endpoint) = source.owner_endpoint().cloned() else {
        return;
    };
    let sleep: Sleeper = Box::new(|wait| Box::pin(futures_timer::Delay::new(wait)));
    let mut events = subscribe(move || Ok(endpoint.clone()), sleep);
    while let Some(update) = events.next().await {
        if source.owner_endpoint().is_err() {
            return;
        }
        match update {
            Update::Event(event) => live.changed(event),
            Update::Reconnecting { .. } => {}
            Update::Ended(_) => return,
        }
    }
}
#[cfg(not(any(
    target_arch = "wasm32",
    all(
        target_os = "linux",
        feature = "desktop-client",
        not(feature = "server")
    )
)))]
async fn listen(_source: crate::features::run_view::Source, _live: Live) {}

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
    fn worker_events_only_invalidate_the_matching_chat() {
        use kanto_contracts::events::AppEvent;
        VirtualDom::new(|| {
            let live = provide(use_signal(AppState::default));
            live.changed(AppEvent::WorkersChanged { chat_id: 8 });
            assert_eq!(live.worker_revision(7), 0);
            live.changed(AppEvent::WorkersChanged { chat_id: 7 });
            live.changed(AppEvent::WorkersChanged { chat_id: 7 });
            assert_eq!(live.worker_revision(7), 2);
            assert_eq!(live.worker_revision(8), 1);
            VNode::empty()
        })
        .rebuild_in_place();
    }

    #[test]
    fn sidebar_limits_take_priority_and_seen_answers_lose_the_new_dot() {
        let mut app = AppState::default();
        let mut chat = kanto_contracts::conversations::sessions::StoredChatSummary {
            id: 7,
            title: "Chat".into(),
            updated_at: String::new(),
            project_id: None,
            bot_ids: vec![],
            limited: true,
            resets_at: None,
            stop: None,
            seen_through: Some(5),
            last_message_id: Some(6),
        };
        let status = |app: &AppState| sidebar_status(app, None, None, 7, None);
        crate::features::conversations::browse::record_activity(&mut app, &chat);
        assert_eq!(status(&app), RowStatus::Limited);
        chat.limited = false;
        crate::features::conversations::browse::record_activity(&mut app, &chat);
        assert_eq!(status(&app), RowStatus::Done);
        chat.seen_through = Some(6);
        crate::features::conversations::browse::record_activity(&mut app, &chat);
        assert_eq!(status(&app), RowStatus::Idle);
    }

    #[test]
    fn rows_show_a_glyph_only_while_something_is_happening() {
        let feed = AttentionFeed {
            rows: vec![
                row(1, failed(), false),
                row(2, failed(), true),
                row(
                    3,
                    AttentionKind::AccountSignIn {
                        account_id: "a".into(),
                        label: "A".into(),
                    },
                    false,
                ),
            ],
            count: 3,
        };
        let mut app = AppState::default();
        let status = |app: &AppState, id| sidebar_status(app, None, Some(&feed), id, None);
        assert_eq!(status(&app, 1), RowStatus::Failed);
        assert_eq!(status(&app, 2), RowStatus::Idle, "seen");
        assert_eq!(status(&app, 3), RowStatus::Idle, "not a chat state");
        assert_eq!(status(&app, 4), RowStatus::Idle);
        app.chat.pending_run_chat_id = Some(1);
        assert_eq!(
            status(&app, 1),
            RowStatus::Working,
            "a new run replaces the old failure"
        );
    }

    #[test]
    fn attention_badge_and_bot_faces_read_one_list() {
        let mut waiting = row(1, failed(), false);
        waiting.bot_id = Some("kanto".into());
        let mut seen = row(2, failed(), true);
        seen.bot_id = Some("old".into());
        let feed = AttentionFeed {
            rows: vec![waiting, seen],
            count: 1,
        };
        let change = BotChange {
            bot_id: "copier".into(),
            project_id: "p".into(),
            path: "/copy".into(),
            method: kanto_contracts::bots::CopyMethod::Worktree,
            branch: Some("bot/copier".into()),
            files: 1,
            added: 1,
            removed: 0,
            paths: vec![],
            chat_id: None,
            updated_at: 0,
        };
        let changes = [change];
        assert_eq!(badge(Some(&feed), changes.len()), Some(2));
        assert_eq!(badge(None, 1), None);
        assert!(bot_needs_you(Some(&feed), &changes, "kanto"));
        assert!(bot_needs_you(Some(&feed), &changes, "copier"));
        assert!(!bot_needs_you(Some(&feed), &changes, "old"), "seen");
        assert!(!bot_needs_you(None, &[], "kanto"));
    }
}

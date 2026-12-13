//! A subagent's chat shown in place of its main chat (owner design change: subagents open in the
//! chat, mock `workspace.svelte.ts` openSubagent, showInPlace and upLevel). The tab and the left
//! sidebar keep the main chat; the trail above the transcript reads "Main chat › Atlas › Probe",
//! each part a way back to that level, after the up-one-level button. Alt+Up goes up, and so does
//! Esc with focus in the transcript. The composer writes to the subagent: while it works the
//! message steers it, after it settled the message starts its next turn.
use super::*;
use kanto_contracts::runs::{
    workers::{Worker, WorkerChatAction, WorkerChatOutcome, WorkerChatTurn},
    RunLifecycleState,
};

/// The trail's first part, whatever the main chat is called (mock SubagentCrumbs.svelte).
pub(super) const MAIN_CHAT: &str = "Main chat";
pub(super) const UP_TIP: &str = "Up one level (Alt+Up)";
/// A level the worker tree hasn't named yet.
const UNNAMED: &str = "Agent";
const OPEN_FAILURE: &str = "Couldn't open the agent.";

/// One level under the main chat: a subagent's chat and the name it goes by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Level {
    pub(super) chat_id: i64,
    pub(super) name: String,
}

/// The levels from the main chat's own subagent down to `shown`, read from the main chat's worker
/// tree. A chat continued in a later turn has one row per attempt; any of them names it and its
/// parent. A level the tree doesn't have yet ends the walk, so the trail is never invented.
pub(super) fn chain(
    workers: &[Worker],
    main: i64,
    shown: i64,
    names: &HashMap<i64, String>,
) -> Vec<Level> {
    let mut levels: Vec<Level> = Vec::new();
    let mut at = shown;
    while at != main && levels.len() < 32 && !levels.iter().any(|level| level.chat_id == at) {
        let worker = workers
            .iter()
            .filter(|worker| worker.chat_id == at && worker.parent_run_id.is_some())
            .last();
        let name = worker
            .map(|worker| worker.name.clone())
            .or_else(|| names.get(&at).cloned())
            .unwrap_or_else(|| UNNAMED.to_owned());
        levels.push(Level { chat_id: at, name });
        let parent = worker
            .and_then(|worker| worker.parent_run_id.as_deref())
            .and_then(|parent| workers.iter().find(|worker| worker.run_id == parent));
        match parent {
            Some(parent) => at = parent.chat_id,
            None => break,
        }
    }
    levels.reverse();
    levels
}

/// Where up goes from the last level: the level above it, else the main chat.
pub(super) fn up_from(levels: &[Level], main: i64) -> i64 {
    levels
        .len()
        .checked_sub(2)
        .map_or(main, |above| levels[above].chat_id)
}

/// The newest attempt of a worker's chat, when that attempt failed: the run Retry asks for again.
/// The tree lists live attempts first and the rest oldest first, so the last row is the newest.
pub(super) fn failed_attempt(workers: &[Worker], chat_id: i64) -> Option<String> {
    let rows = || workers.iter().filter(|worker| worker.chat_id == chat_id);
    if rows().any(|worker| worker.status.is_active()) {
        return None;
    }
    rows()
        .last()
        .filter(|worker| worker.status == RunLifecycleState::Failed)
        .map(|worker| worker.run_id.clone())
}

/// One turn to a worker's chat. A lost reply is settled by asking what became of the same
/// operation, never by sending it again.
pub(super) async fn worker_turn(
    connection: &NativeConnection,
    request: WorkerChatTurn,
) -> Result<WorkerChatOutcome, ClientError> {
    let sent = connection.worker_chat_turn(&request).await;
    match sent {
        Err(error) if !error.definitely_rejected() => {
            let observe = WorkerChatTurn {
                read_only: true,
                ..request
            };
            for _ in 0..5 {
                tokio::time::sleep(Duration::from_secs(2)).await;
                match connection.worker_chat_turn(&observe).await {
                    Ok(WorkerChatOutcome::NotObserved) => return Err(error),
                    Ok(outcome) => return Ok(outcome),
                    Err(_) => {}
                }
            }
            Err(error)
        }
        result => result,
    }
}

pub(super) fn operation_id(kind: &str) -> String {
    format!(
        "{kind}-desktop-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    )
}

impl ChatView {
    /// The chat on screen is one of its main chat's subagents.
    pub(crate) fn on_subagent(&self) -> bool {
        self.subagent_main().is_some()
    }

    /// The main chat while a subagent of it is on screen.
    pub(super) fn subagent_main(&self) -> Option<i64> {
        let (main, shown) = self.main_chat.zip(self.chat_id)?;
        (main != shown && self.viewing.get(&main) == Some(&shown)).then_some(main)
    }

    /// The levels under the main chat down to the chat on screen; empty on the main chat.
    pub(super) fn levels(&self, cx: &gpui::App) -> Vec<Level> {
        match self.subagent_main().zip(self.chat_id) {
            Some((main, shown)) => {
                let mut levels = chain(self.bar_workers(cx), main, shown, &self.level_names);
                if levels.is_empty() {
                    levels.push(Level {
                        chat_id: shown,
                        name: self
                            .level_names
                            .get(&shown)
                            .cloned()
                            .unwrap_or_else(|| UNNAMED.to_owned()),
                    });
                }
                levels
            }
            None => Vec::new(),
        }
    }

    /// The subagent on screen, by name, for the composer's placeholder.
    pub(super) fn subagent_name(&self, cx: &gpui::App) -> Option<String> {
        self.levels(cx).pop().map(|level| level.name)
    }

    /// The worker row of the subagent on screen, newest attempt last.
    pub(super) fn subagent_worker<'a>(&self, cx: &'a gpui::App) -> Option<&'a Worker> {
        let shown = self.chat_id.filter(|_| self.on_subagent())?;
        self.bar_workers(cx)
            .iter()
            .filter(|worker| worker.chat_id == shown && worker.parent_run_id.is_some())
            .last()
    }

    /// Shows another level of this tab's chat in its place: the main chat or one of its subagents
    /// at any depth. The tab keeps the main chat.
    pub(crate) fn show_level(&mut self, target: i64, cx: &mut Context<Self>) {
        // The chat on screen is the main chat unless it is one of its subagents.
        let Some(main) = self.subagent_main().or(self.chat_id) else {
            return;
        };
        if self.chat_id == Some(target) {
            return;
        }
        self.main_chat = Some(main);
        if target == main {
            self.viewing.remove(&main);
        } else {
            self.viewing.insert(main, target);
        }
        let name = self.level_names.get(&target).cloned();
        if let Some(bar) = &self.subagent_bar {
            bar.update(cx, |bar, cx| {
                bar.view_chat((target != main).then_some(target), name, cx)
            });
        }
        self.open(target, cx);
        cx.notify();
    }

    /// Up one level: from a subagent to the chat that spawned it. False on the main chat.
    pub(crate) fn up_level(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(main) = self.subagent_main() else {
            return false;
        };
        let up = up_from(&self.levels(cx), main);
        self.show_level(up, cx);
        true
    }

    /// Back to the main chat, when a tab showing one of its subagents is opened as that chat.
    pub(crate) fn show_main(&mut self, cx: &mut Context<Self>) {
        if let Some(main) = self.subagent_main() {
            self.show_level(main, cx);
        }
    }

    /// A transcript's spawned-agent row, in any state, opens that agent in the chat.
    pub(super) fn open_agent(&mut self, run_id: String, cx: &mut Context<Self>) {
        fn found(workers: &[Worker], run_id: &str) -> Option<(i64, String)> {
            workers
                .iter()
                .find(|worker| worker.parent_run_id.is_some() && worker.run_id == run_id)
                .map(|worker| (worker.chat_id, worker.name.clone()))
        }
        // The transcript takes focus, so Esc goes back up from where the row was.
        self.focus_transcript = true;
        if let Some((chat, name)) = found(self.bar_workers(cx), &run_id) {
            self.level_names.insert(chat, name);
            self.show_level(chat, cx);
            return;
        }
        // The tree hasn't read this agent yet (it just spawned): read it once, then open it.
        let Some(main) = self.subagent_main().or(self.chat_id) else {
            return;
        };
        let epoch = self.epoch;
        let connection = self.session.connection.clone();
        let read = net::spawn(cx, async move { connection.workers(main).await });
        self.level_read = Some(cx.spawn(async move |this, cx| {
            let result = read.await;
            this.update(cx, |chat, cx| {
                chat.level_read = None;
                if chat.epoch != epoch {
                    return;
                }
                match result.ok().and_then(|tree| found(&tree.workers, &run_id)) {
                    Some((id, name)) => {
                        chat.level_names.insert(id, name);
                        chat.show_level(id, cx);
                    }
                    None => crate::toast::show(OPEN_FAILURE, cx),
                }
            })
            .ok();
        }));
    }

    /// Alt+Up anywhere in the chat goes up a level from a subagent. The side panel keeps its
    /// own Alt+arrows (its tabs move with them).
    pub(super) fn level_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = &event.keystroke;
        let alt_up = key.key == "up"
            && key.modifiers.alt
            && !key.modifiers.control
            && !key.modifiers.shift
            && !key.modifiers.platform;
        if !alt_up || !self.on_subagent() || self.panel_focus.contains_focused(window, cx) {
            return false;
        }
        if !event.is_held {
            self.up_level(cx);
        }
        true
    }

    /// While a subagent shows, its main chat counts as seen: what the main chat says meanwhile is
    /// marked read up to its newest message.
    pub(super) fn mark_main_seen(&mut self, cx: &mut Context<Self>) {
        let Some(main) = self.subagent_main() else {
            return;
        };
        let Some(last) = self.bar_last_message(main, cx) else {
            return;
        };
        if self.main_seen.is_some_and(|seen| seen >= last) {
            return;
        }
        self.main_seen = Some(last);
        let connection = self.session.connection.clone();
        net::spawn(cx, async move { connection.mark_read(main, last).await }).detach();
    }

    /// Sends the composer's text to the subagent on screen.
    pub(super) fn send_to_subagent(&mut self, cx: &mut Context<Self>) {
        let Some(chat_id) = self.chat_id else { return };
        if self.loading || self.load_failed || self.sending() {
            return;
        }
        let text = self.composer.read(cx).text(cx);
        if text.trim().is_empty() {
            return;
        }
        if text.len() > MAX_COMPOSER_DRAFT_BYTES {
            crate::toast::show(DRAFT_TOO_LONG, cx);
            return;
        }
        if !self.drafts.get(&chat_id).is_some_and(|draft| draft.loaded) {
            crate::toast::show("This chat is still loading.", cx);
            return;
        }
        if self.drafts[&chat_id].text != text {
            self.set_draft_text(chat_id, text.clone(), cx);
        }
        let request = WorkerChatTurn {
            chat_id,
            operation_id: operation_id("turn"),
            action: WorkerChatAction::Send { text: text.clone() },
            read_only: false,
        };
        if !request.valid() {
            crate::toast::show(SEND_FAILURE, cx);
            return;
        }
        if let Some(draft) = self.drafts.get_mut(&chat_id) {
            draft.sending = true;
        }
        self.sync_composer(cx);
        let epoch = self.epoch;
        let connection = self.session.connection.clone();
        let job = net::spawn(cx, async move { worker_turn(&connection, request).await });
        // Detached, so the reply still lands after the user goes up a level.
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |chat, cx| {
                chat.on_subagent_sent(epoch, chat_id, text, result, cx)
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn on_subagent_sent(
        &mut self,
        epoch: u64,
        chat_id: i64,
        sent: String,
        result: Result<WorkerChatOutcome, ClientError>,
        cx: &mut Context<Self>,
    ) {
        let visible = self.epoch == epoch && self.chat_id == Some(chat_id);
        if let Some(draft) = self.drafts.get_mut(&chat_id) {
            draft.sending = false;
        }
        match result {
            Ok(outcome) => {
                // The sent text leaves the draft; anything typed after Enter stays.
                if let Some(draft) = self.drafts.get_mut(&chat_id) {
                    if draft.text == sent {
                        draft.text.clear();
                    } else if let Some(rest) = draft.text.strip_prefix(&sent) {
                        draft.text = rest.trim_start_matches('\n').to_owned();
                    }
                    draft.dirty = true;
                }
                if visible {
                    let text = self.drafts.get(&chat_id).map(|d| d.text.clone());
                    if let Some(text) = text.filter(|text| *text != self.composer.read(cx).text(cx))
                    {
                        self.composer
                            .update(cx, |composer, cx| composer.set_text(&text, cx));
                    }
                    // A steered message shows where it went in; the run carries on below it.
                    self.push_row(Row::User {
                        text: sent,
                        files: Vec::new(),
                        bot: None,
                    });
                    if let WorkerChatOutcome::Started { run_id, .. } = outcome {
                        self.follow_run(chat_id, run_id, cx);
                    }
                    self.relayout_folds();
                }
                self.save_draft(chat_id, cx);
            }
            Err(_) if visible => crate::toast::show(SEND_FAILURE, cx),
            Err(_) => {}
        }
        self.sync_composer(cx);
        cx.notify();
    }

    /// The trail above a subagent's transcript, after the up-one-level button.
    pub(super) fn level_trail(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let main = self.subagent_main()?;
        let levels = self.levels(cx);
        let up = crate::motion::feedback(
            div().id("subagent-up"),
            gpui::transparent_black(),
            theme.hover,
            theme.hover,
            theme.motion,
        )
        .foreground(theme.muted, theme.text, theme.text)
        .debug_selector(|| "subagent-up".into())
        .flex_none()
        .size(px(28.))
        .rounded(px(7.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .face(1., |color, _| {
            icons::icon(icons::LU_ARROW_LEFT_TO_LINE, px(15.), color).into_any_element()
        })
        .tooltip(crate::tooltip::text(UP_TIP))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.focus_transcript = true;
            this.up_level(cx);
        }));
        let link = |id: i64, label: String| {
            div()
                .id(("subagent-level", id as usize))
                .min_w_0()
                .px(px(4.))
                .py(px(2.))
                .rounded(px(5.))
                .text_color(theme.secondary)
                .hover(move |style| style.bg(theme.hover).text_color(theme.text))
                .cursor_pointer()
                .truncate()
                .child(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.focus_transcript = true;
                    this.show_level(id, cx);
                }))
        };
        let separator = || {
            div().flex_none().flex().items_center().child(icons::icon(
                icons::LU_CHEVRON_RIGHT,
                px(12.),
                theme.muted,
            ))
        };
        let last = levels.len() - 1;
        let mut path = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .min_w_0()
            .overflow_hidden()
            .child(link(main, MAIN_CHAT.to_owned()).flex_none());
        for (index, level) in levels.into_iter().enumerate() {
            let part = if index == last {
                div()
                    .min_w_0()
                    .px(px(4.))
                    .py(px(2.))
                    .text_color(theme.text)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .truncate()
                    .child(level.name)
                    .into_any_element()
            } else {
                link(level.chat_id, level.name).into_any_element()
            };
            path = path.child(separator()).child(part);
        }
        Some(
            div()
                .debug_selector(|| "subagent-trail".into())
                .flex_none()
                .h(px(36.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(6.))
                .min_w_0()
                .border_b_1()
                .border_color(theme.line)
                .bg(theme.bg)
                .text_size(px(13.))
                .child(up)
                .child(path)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_contracts::runs::RunPhase;

    fn worker(run: &str, chat: i64, parent: &str, name: &str, status: RunLifecycleState) -> Worker {
        Worker {
            run_id: run.into(),
            root_run_id: "root".into(),
            chat_id: chat,
            parent_run_id: Some(parent.into()),
            depth: 1,
            agent_id: None,
            name: name.into(),
            bot_id: None,
            provider_id: None,
            model_id: None,
            status,
            phase: RunPhase::Terminal,
            created_at: None,
            started_at: None,
            ended_at: None,
            assignment: String::new(),
            assignment_truncated: false,
            error: None,
        }
    }

    fn tree() -> Vec<Worker> {
        use RunLifecycleState::*;
        let mut root = worker("root", 1, "", "Lead", Running);
        root.parent_run_id = None;
        root.depth = 0;
        vec![
            root,
            worker("atlas", 2, "root", "Atlas", Running),
            worker("sol", 5, "root", "Sol", Completed),
            worker("probe", 3, "atlas", "Probe", Running),
            worker("deep", 4, "probe", "Deep", Failed),
        ]
    }

    #[test]
    fn the_trail_walks_from_the_main_chat_down_to_the_level_on_screen() {
        let names = HashMap::new();
        let level = |chat_id, name: &str| Level {
            chat_id,
            name: name.into(),
        };
        assert_eq!(chain(&tree(), 1, 1, &names), []);
        assert_eq!(chain(&tree(), 1, 2, &names), [level(2, "Atlas")]);
        assert_eq!(
            chain(&tree(), 1, 4, &names),
            [level(2, "Atlas"), level(3, "Probe"), level(4, "Deep")]
        );
        // A level the tree hasn't read keeps the name it was opened by, and nothing above it.
        let names = HashMap::from([(9, "Vega".to_owned())]);
        assert_eq!(chain(&tree(), 1, 9, &names), [level(9, "Vega")]);
        assert_eq!(chain(&[], 1, 8, &names), [level(8, UNNAMED)]);
    }

    #[test]
    fn a_looping_tree_ends_the_trail() {
        let tree = vec![
            worker("a", 2, "b", "A", RunLifecycleState::Running),
            worker("b", 3, "a", "B", RunLifecycleState::Running),
        ];
        let levels = chain(&tree, 1, 2, &HashMap::new());
        assert_eq!(levels.len(), 2);
    }

    #[test]
    fn up_goes_to_the_level_above_then_the_main_chat() {
        let levels = chain(&tree(), 1, 4, &HashMap::new());
        assert_eq!(up_from(&levels, 1), 3);
        assert_eq!(up_from(&levels[..2], 1), 2);
        assert_eq!(up_from(&levels[..1], 1), 1);
        assert_eq!(up_from(&[], 1), 1);
    }

    #[test]
    fn retry_asks_again_only_for_a_failed_newest_attempt() {
        use RunLifecycleState::*;
        assert_eq!(failed_attempt(&tree(), 4).as_deref(), Some("deep"));
        assert_eq!(failed_attempt(&tree(), 2), None);
        assert_eq!(failed_attempt(&tree(), 5), None);
        // A later attempt in the same chat answers for it.
        let mut later = tree();
        later.push(worker("deep-2", 4, "probe", "Deep", Completed));
        assert_eq!(failed_attempt(&later, 4), None);
        let mut again = later.clone();
        again.push(worker("deep-3", 4, "probe", "Deep", Failed));
        assert_eq!(failed_attempt(&again, 4).as_deref(), Some("deep-3"));
        again.insert(0, worker("deep-4", 4, "probe", "Deep", Running));
        assert_eq!(failed_attempt(&again, 4), None);
    }

    #[test]
    fn worker_operations_are_valid_ids() {
        assert!(kanto_contracts::operation_id::valid(&operation_id("turn")));
        assert!(kanto_contracts::operation_id::valid(&operation_id("retry")));
    }

    #[gpui::test]
    fn a_level_is_shown_in_place_and_up_returns_to_the_main_chat(cx: &mut gpui::TestAppContext) {
        static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
            std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
        cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
        super::super::tests::toasts(cx);
        let view = cx.new(|cx| ChatView::new(super::super::tests::session(), cx));
        view.update(cx, |view, cx| {
            view.open(1, cx);
            assert_eq!(view.main_chat, Some(1));
            assert!(!view.on_subagent());
            view.level_names.insert(3, "Probe".into());
            view.show_level(2, cx);
            assert_eq!(view.current_chat_id(), Some(2));
            assert_eq!(view.subagent_main(), Some(1));
            view.show_level(3, cx);
            assert_eq!(view.current_chat_id(), Some(3));
            assert_eq!(view.subagent_name(cx).as_deref(), Some("Probe"));
            // Without the tree, up has nothing above the level but the main chat.
            assert!(view.up_level(cx));
            assert_eq!(view.current_chat_id(), Some(1));
            assert!(!view.on_subagent());
            assert!(!view.up_level(cx));
            // Another chat opened in the tab is a main chat of its own.
            view.show_level(2, cx);
            view.open(7, cx);
            assert_eq!(view.main_chat, Some(7));
            assert!(!view.on_subagent());
        });
    }

    #[gpui::test]
    fn a_message_to_a_subagent_shows_and_a_settled_one_starts_its_next_turn(
        cx: &mut gpui::TestAppContext,
    ) {
        static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
            std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
        cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
        super::super::tests::toasts(cx);
        let view = cx.new(|cx| ChatView::new(super::super::tests::session(), cx));
        view.update(cx, |view, cx| {
            view.open(1, cx);
            view.show_level(2, cx);
            let epoch = view.epoch;
            view.drafts.entry(2).or_default().text = "Check 2025 too".into();
            view.on_subagent_sent(
                epoch,
                2,
                "Check 2025 too".into(),
                Ok(WorkerChatOutcome::Steered {
                    chat_id: 2,
                    run_id: "atlas".into(),
                }),
                cx,
            );
            assert!(
                matches!(view.rows.last(), Some(Row::User { text, .. }) if text == "Check 2025 too")
            );
            assert!(view.run.is_none());
            assert_eq!(view.drafts[&2].text, "");
            view.on_subagent_sent(
                epoch,
                2,
                "And the notes".into(),
                Ok(WorkerChatOutcome::Started {
                    chat_id: 2,
                    run_id: "atlas-2".into(),
                    user_message_id: 4,
                }),
                cx,
            );
            assert_eq!(view.rows.len(), 2);
            assert_eq!(view.run.as_ref().unwrap().run_id, "atlas-2");
            view.on_subagent_sent(epoch, 2, "Lost".into(), Err(ClientError::Offline), cx);
            assert_eq!(view.rows.len(), 2);
            assert_eq!(crate::toast::shown(cx).as_deref(), Some(SEND_FAILURE));
        });
    }
}

//! The composer's background-work panel (owner design change, after OpenCode's; mock
//! `composer/BackgroundWork.svelte` and `backend/background.ts`). Down on the draft's last line
//! turns the composer box itself into this panel: its height morphs in place (220 ms, anchored to
//! its bottom edge, so it grows and shrinks upward) while the old content fades out in 140 ms and
//! the new fades in over the morph. Esc, or Up on the first row, turns it back with the draft and
//! its caret as they were (the draft's field is never dropped, only not drawn).
//!
//! Tabs: Subagents (a tree from the main chat), Shells (commands the chat and its subagents left
//! running), Scripts (code the agents ran in the sandboxed QuickJS runtime). Live items first;
//! Show retired (Ctrl+A) adds finished, failed and stopped ones. A search filters the tab and
//! typing goes to it. Enter opens a row (a subagent in the chat, a shell's live output, a script's
//! source, calls and result), Ctrl+D or a running row's square Stop stops it.
use super::input::{InputEvent, TextInput};
use crate::{
    icons, net,
    session::Session,
    theme::{px, Theme},
};
use gpui::{
    canvas, div, prelude::*, AnyElement, ClickEvent, Context, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, KeyDownEvent, MouseButton, ScrollHandle, SharedString, StyledText,
    Subscription, Task, TextRun, Window,
};
use kanto_client::{
    background_jobs::{BackgroundJobOutputConnection, BackgroundJobOutputEvents},
    connection::{ClientError, RuntimeConnection},
};
use kanto_contracts::{
    runs::{workers::Worker, RunLifecycleState},
    tools::project::{
        BackgroundJob, BackgroundScript, JobOutputRequest, ScriptState, StopScriptRequest,
    },
};
use kanto_frontend_shared::{
    conversations::activity::duration,
    presentation::tool_views::{highlight, Syntax},
};
use std::{
    cell::Cell,
    collections::{HashSet, VecDeque},
    rc::Rc,
    time::{Duration, Instant},
};

mod morph;
mod rows;
mod view;

pub(super) use morph::Morph;
use rows::*;

/// The morph of the box's height, both ways.
const MORPH: Duration = Duration::from_millis(220);
/// The old content's fade while the new one fades in over the morph.
const FADE_OUT: Duration = Duration::from_millis(140);
/// Past this many at one level, the tree ends that level with "+N more".
const LEVEL_ROWS: usize = 4;
/// The rows' list is this tall at most; it scrolls past it.
const ROWS_MAX: f32 = 240.;
/// A detail's code and output blocks.
const BLOCK_MAX: f32 = 160.;
/// A shell's output keeps its newest lines.
const KEPT_LINES: usize = 400;
/// The sandbox the scripts run in, as Code Mode's.
const RUNTIME: &str = "QuickJS";
const STOP_FAILED: &str = "Couldn't stop the command.";
const SCRIPT_STOP_FAILED: &str = "Couldn't stop the script.";
const OUTPUT_GONE: &str = "The output of this command is no longer available.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum BackgroundTab {
    #[default]
    Subagents,
    Shells,
    Scripts,
}

const TABS: [(BackgroundTab, &str); 3] = [
    (BackgroundTab::Subagents, "Subagents"),
    (BackgroundTab::Shells, "Shells"),
    (BackgroundTab::Scripts, "Scripts"),
];

impl BackgroundTab {
    fn step(self, right: bool) -> Self {
        let at = TABS.iter().position(|(tab, _)| *tab == self).unwrap_or(0);
        let next = if right { at + 1 } else { at + TABS.len() - 1 };
        TABS[next % TABS.len()].0
    }

    fn placeholder(self) -> &'static str {
        match self {
            Self::Subagents => "Search subagents",
            Self::Shells => "Search commands",
            Self::Scripts => "Search scripts",
        }
    }
}

/// What the chat does for the panel: show a level of the chat, or stop a subagent's run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BackgroundEvent {
    Close,
    /// Show this chat in the chat view: the main chat or one of its subagents at any depth.
    Open {
        chat_id: i64,
        name: String,
    },
    StopAgent {
        run_id: String,
    },
}

/// The panel's keys, from a key press or from the search field's bindings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PanelKey {
    Down,
    Up,
    Left,
    Right,
    Open,
    Stop,
    Retired,
    Back,
}

/// A shell's live output, read from the last offset; a stream that drops is read again.
struct ShellOutput {
    id: String,
    lines: VecDeque<String>,
    status: String,
    exit_code: Option<i32>,
    missing: bool,
    _read: Task<()>,
}

impl ShellOutput {
    fn append(&mut self, output: &str) {
        let mut parts = output.split('\n');
        if let (Some(first), Some(last)) = (parts.next(), self.lines.back_mut()) {
            last.push_str(first);
        }
        self.lines.extend(parts.map(str::to_owned));
        while self.lines.len() > KEPT_LINES {
            self.lines.pop_front();
        }
    }
}

enum Detail {
    Shell(ShellOutput),
    /// A script's source, coloured once as it opens.
    Script {
        request: StopScriptRequest,
        source: Vec<Vec<(Option<Syntax>, String)>>,
    },
}

pub(crate) struct BackgroundPanel {
    session: Session,
    main: Option<i64>,
    shown: Option<i64>,
    main_title: String,
    workers: Vec<Worker>,
    shells: Vec<BackgroundJob>,
    scripts: Vec<BackgroundScript>,
    tab: BackgroundTab,
    search: Entity<TextInput>,
    query: String,
    selected: usize,
    retired: bool,
    expanded: HashSet<i64>,
    detail: Option<Detail>,
    stopping: HashSet<String>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    output_scroll: ScrollHandle,
    reveal: bool,
    open: bool,
    reading: Option<Task<()>>,
    refresh_pending: bool,
    _search_events: Subscription,
}

impl EventEmitter<BackgroundEvent> for BackgroundPanel {}

impl BackgroundPanel {
    pub(crate) fn new(session: Session, cx: &mut Context<Self>) -> Self {
        let search =
            cx.new(|cx| TextInput::new(cx, BackgroundTab::Subagents.placeholder(), false, false));
        let search_events = cx.subscribe(
            &search,
            |this: &mut Self, search, event: &InputEvent, cx| {
                if *event == InputEvent::Changed {
                    this.query = search.read(cx).text().to_owned();
                    this.selected = 0;
                    cx.notify();
                }
            },
        );
        Self {
            session,
            main: None,
            shown: None,
            main_title: String::new(),
            workers: Vec::new(),
            shells: Vec::new(),
            scripts: Vec::new(),
            tab: BackgroundTab::Subagents,
            search,
            query: String::new(),
            selected: 0,
            retired: false,
            expanded: HashSet::new(),
            detail: None,
            stopping: HashSet::new(),
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            output_scroll: ScrollHandle::new(),
            reveal: false,
            open: false,
            reading: None,
            refresh_pending: false,
            _search_events: search_events,
        }
    }

    pub(crate) fn main(&self) -> Option<i64> {
        self.main
    }

    /// The chat the panel belongs to and its worker tree, as the agents bar reads them. Another
    /// main chat drops what was read for the last one.
    pub(crate) fn set_tree(
        &mut self,
        session: &Session,
        main: i64,
        shown: i64,
        main_title: String,
        workers: &[Worker],
        cx: &mut Context<Self>,
    ) {
        if self.main != Some(main) {
            self.session = session.clone();
            self.main = Some(main);
            self.shells.clear();
            self.scripts.clear();
            self.detail = None;
            self.stopping.clear();
            self.reading = None;
            self.refresh_pending = false;
            self.background_changed(Some(main), cx);
        }
        if self.shown == Some(shown) && self.main_title == main_title && self.workers == workers {
            return;
        }
        self.shown = Some(shown);
        self.main_title = main_title;
        self.workers = workers.to_vec();
        self.stopping.retain(|id| {
            workers
                .iter()
                .any(|worker| worker.run_id == *id && worker.status.is_active())
        });
        cx.notify();
    }

    /// The panel opens as new, on `tab`, and reads the chat's commands and scripts while open.
    fn opened(&mut self, tab: BackgroundTab, cx: &mut Context<Self>) {
        self.tab = tab;
        self.selected = 0;
        self.retired = false;
        self.expanded.clear();
        self.detail = None;
        self.query.clear();
        self.search.update(cx, |search, cx| {
            search.set_text("", cx);
            search.set_placeholder(tab.placeholder(), cx);
        });
        self.open = true;
        self.background_changed(None, cx);
        cx.notify();
    }

    fn closed(&mut self) {
        self.open = false;
        self.reading = None;
        self.refresh_pending = false;
        self.detail = None;
    }

    fn set_tab(&mut self, tab: BackgroundTab, cx: &mut Context<Self>) {
        if self.tab != tab {
            self.tab = tab;
            self.selected = 0;
            self.reveal = true;
            self.search.update(cx, |search, cx| {
                search.set_placeholder(tab.placeholder(), cx)
            });
            cx.notify();
        }
    }

    /// An event for this chat, or a baseline after opening or reconnecting.
    pub(crate) fn background_changed(&mut self, chat: Option<i64>, cx: &mut Context<Self>) {
        let Some(main) = self
            .main
            .filter(|_| self.open && (chat.is_none() || chat == self.main))
        else {
            return;
        };
        if self.reading.is_some() {
            self.refresh_pending = true;
            return;
        }
        let connection = self.session.connection.clone();
        self.reading = Some(cx.spawn(async move |this, cx| loop {
            let connection = connection.clone();
            let Ok(read) = this.update(cx, |_, cx| {
                net::spawn(cx, async move {
                    tokio::join!(
                        connection.background_jobs(main, None),
                        connection.background_scripts(main, None)
                    )
                })
            }) else {
                return;
            };
            let (jobs, scripts) = read.await;
            let Ok(again) = this.update(cx, |panel, cx| {
                if !panel.open || panel.main != Some(main) {
                    return false;
                }
                match jobs {
                    Ok(jobs) => panel.shells = jobs,
                    Err(ClientError::Incompatible | ClientError::Forbidden) => panel.shells.clear(),
                    // A dropped read keeps the last list; the next read replaces it.
                    Err(_) => {}
                }
                match scripts {
                    Ok(page) => panel.scripts = page.scripts,
                    Err(ClientError::Incompatible | ClientError::Forbidden) => {
                        panel.scripts.clear()
                    }
                    Err(_) => {}
                }
                panel.stopping.retain(|id| {
                    panel
                        .shells
                        .iter()
                        .any(|job| job.id == *id && job.status == "running")
                        || panel.scripts.iter().any(|script| {
                            script.call_id == *id && script.state == ScriptState::Running
                        })
                        || panel.workers.iter().any(|worker| worker.run_id == *id)
                });
                cx.notify();
                if std::mem::take(&mut panel.refresh_pending) {
                    true
                } else {
                    panel.reading = None;
                    false
                }
            }) else {
                return;
            };
            if !again {
                return;
            }
        }));
    }

    fn rows(&self) -> Vec<Row> {
        let now = unix_seconds();
        match self.tab {
            BackgroundTab::Subagents => match self.main {
                Some(main) => agent_rows(
                    &self.workers,
                    main,
                    self.shown.unwrap_or(main),
                    self.retired,
                    &self.query,
                    &self.expanded,
                    now,
                    &self.main_title,
                ),
                None => Vec::new(),
            },
            BackgroundTab::Shells => shell_rows(&self.shells, self.retired, &self.query, now),
            BackgroundTab::Scripts => script_rows(&self.scripts, self.retired, &self.query, now),
        }
    }

    /// The live count on each tab.
    fn counts(&self) -> [usize; 3] {
        let mut agents = HashSet::new();
        for worker in &self.workers {
            if worker.parent_run_id.is_some()
                && Some(worker.chat_id) != self.main
                && worker.status.is_active()
            {
                agents.insert(worker.chat_id);
            }
        }
        [
            agents.len(),
            self.shells
                .iter()
                .filter(|job| job.status == "running")
                .count(),
            self.scripts
                .iter()
                .filter(|script| script.state == ScriptState::Running)
                .count(),
        ]
    }

    fn open_row(&mut self, row: Row, cx: &mut Context<Self>) {
        match row.kind {
            RowKind::Main => {
                if let Some(main) = self.main {
                    cx.emit(BackgroundEvent::Open {
                        chat_id: main,
                        name: String::new(),
                    });
                }
            }
            RowKind::Agent { chat_id, .. } => cx.emit(BackgroundEvent::Open {
                chat_id,
                name: row.title,
            }),
            RowKind::More { parent, .. } => {
                self.expanded.insert(parent);
                cx.notify();
            }
            RowKind::Shell { chat_id, id } => self.open_shell(chat_id, id, cx),
            RowKind::Script(request) => {
                let source = self
                    .scripts
                    .iter()
                    .find(|script| script.call_id == request.call_id)
                    .and_then(|script| script.source.as_deref())
                    .map(|source| highlight(source, "script.js"))
                    .unwrap_or_default();
                self.detail = Some(Detail::Script { request, source });
                cx.notify();
            }
        }
    }

    fn open_shell(&mut self, chat_id: i64, id: String, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        let (mut send, mut frames) = futures_channel::mpsc::channel(16);
        let job_id = id.clone();
        let stream = net::spawn(cx, async move {
            use futures_util::SinkExt;
            let mut after = None;
            let mut delay = Duration::from_millis(500);
            loop {
                let request = JobOutputRequest {
                    chat_id,
                    job_id: job_id.clone(),
                    after_offset: after,
                };
                match connection.stream_background_job_output(request).await {
                    Ok(mut events) => {
                        while let Ok(Some(frame)) = events.next().await {
                            delay = Duration::from_millis(500);
                            after = Some(frame.next_offset);
                            let last = frame.status != "running";
                            if send.send(Some(frame)).await.is_err() || last {
                                return;
                            }
                        }
                    }
                    Err(
                        ClientError::Unauthorized
                        | ClientError::Forbidden
                        | ClientError::InvalidRequest
                        | ClientError::Incompatible
                        | ClientError::Rejected(404),
                    ) => {
                        let _ = send.send(None).await;
                        return;
                    }
                    Err(_) => {}
                }
                tokio::time::sleep(delay).await;
                delay = (delay * 2).min(Duration::from_secs(8));
            }
        });
        let shown = id.clone();
        let read = cx.spawn(async move |this, cx| {
            use futures_util::StreamExt;
            let _stream = stream;
            while let Some(frame) = frames.next().await {
                let applied = this.update(cx, |panel, cx| {
                    let Some(Detail::Shell(output)) = &mut panel.detail else {
                        return false;
                    };
                    if output.id != shown {
                        return false;
                    }
                    match frame {
                        Some(frame) => {
                            output.append(&frame.output);
                            output.status = frame.status;
                            output.exit_code = frame.exit_code;
                        }
                        None => output.missing = true,
                    }
                    panel.output_scroll.scroll_to_bottom();
                    cx.notify();
                    true
                });
                if !applied.unwrap_or(false) {
                    return;
                }
            }
        });
        self.detail = Some(Detail::Shell(ShellOutput {
            id,
            lines: VecDeque::from([String::new()]),
            status: "running".to_owned(),
            exit_code: None,
            missing: false,
            _read: read,
        }));
        cx.notify();
    }

    fn stop_row(&mut self, row: &Row, cx: &mut Context<Self>) {
        if !row.running() {
            return;
        }
        match &row.kind {
            RowKind::Agent {
                run_id: Some(run_id),
                ..
            } => {
                if self.stopping.insert(run_id.clone()) {
                    cx.emit(BackgroundEvent::StopAgent {
                        run_id: run_id.clone(),
                    });
                    cx.notify();
                }
            }
            RowKind::Shell { chat_id, id } => self.stop_shell(*chat_id, id.clone(), cx),
            RowKind::Script(request) => self.stop_script(request.clone(), cx),
            _ => {}
        }
    }

    /// The command gets SIGTERM, then SIGKILL if it lingers; the list follows on its next read.
    fn stop_shell(&mut self, chat_id: i64, id: String, cx: &mut Context<Self>) {
        if !self.stopping.insert(id.clone()) {
            return;
        }
        cx.notify();
        let connection = self.session.connection.clone();
        let stopped = id.clone();
        net::run(
            cx,
            async move {
                connection
                    .stop_background_job(chat_id, &id)
                    .await
                    .map_err(|error| error.details())
            },
            move |panel, result, cx| {
                if result.is_err() {
                    panel.stopping.remove(&stopped);
                    crate::toast::show(STOP_FAILED, cx);
                }
                if let Ok(output) = result {
                    if let Some(job) = panel.shells.iter_mut().find(|job| job.id == stopped) {
                        job.status = output.status;
                        job.exit_code = output.exit_code;
                    }
                }
                cx.notify();
            },
        );
    }

    fn stop_script(&mut self, request: StopScriptRequest, cx: &mut Context<Self>) {
        if !self.stopping.insert(request.call_id.clone()) {
            return;
        }
        cx.notify();
        let connection = self.session.connection.clone();
        let stopped = request.call_id.clone();
        net::run(
            cx,
            async move {
                connection
                    .stop_background_script(request)
                    .await
                    .map_err(|error| error.details())
            },
            move |panel, result, cx| {
                if result.is_err() {
                    panel.stopping.remove(&stopped);
                    crate::toast::show(SCRIPT_STOP_FAILED, cx);
                }
                cx.notify();
            },
        );
    }

    /// The opened shell or script as a row, for its header and its Stop.
    fn detail_row(&self) -> Option<Row> {
        let now = unix_seconds();
        match self.detail.as_ref()? {
            Detail::Shell(output) => {
                // The stream knows first that the command ended.
                let mut job = self.shells.iter().find(|job| job.id == output.id)?.clone();
                if output.status != "running" {
                    job.status = output.status.clone();
                    job.exit_code = output.exit_code;
                }
                shell_rows(&[job], true, "", now).pop()
            }
            Detail::Script { request, .. } => {
                script_rows(&self.scripts, true, "", now).into_iter().find(
                    |row| matches!(&row.kind, RowKind::Script(r) if r.call_id == request.call_id),
                )
            }
        }
    }

    fn close_detail(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.detail = None;
        window.focus(&self.focus);
        cx.notify();
    }

    /// One of the panel's keys, wherever its focus is (the panel or its search): ↑↓ select (Down
    /// stops at the last row, Up on the first goes back to the message), ←→ tabs while the search
    /// is empty, Enter opens, Ctrl+D stops, Ctrl+A shows retired, Esc goes back from a detail, then
    /// closes. False leaves the key to the search field (its caret, say).
    fn act(&mut self, key: PanelKey, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if key == PanelKey::Back {
            if self.detail.is_some() {
                self.close_detail(window, cx);
            } else {
                cx.emit(BackgroundEvent::Close);
            }
            return true;
        }
        if self.detail.is_some() {
            if key == PanelKey::Stop {
                if let Some(row) = self.detail_row() {
                    self.stop_row(&row, cx);
                }
                return true;
            }
            return false;
        }
        let rows = self.rows();
        match key {
            PanelKey::Down => {
                if !rows.is_empty() {
                    self.selected = (self.selected + 1).min(rows.len() - 1);
                    self.reveal = true;
                    cx.notify();
                }
            }
            PanelKey::Up => {
                if self.selected == 0 || rows.is_empty() {
                    cx.emit(BackgroundEvent::Close);
                } else {
                    self.selected -= 1;
                    self.reveal = true;
                    cx.notify();
                }
            }
            PanelKey::Left | PanelKey::Right => {
                if !self.query.is_empty() {
                    return false;
                }
                self.set_tab(self.tab.step(key == PanelKey::Right), cx);
            }
            PanelKey::Open => {
                if let Some(row) = rows.get(self.selected).cloned() {
                    self.open_row(row, cx);
                }
            }
            PanelKey::Stop => {
                if let Some(row) = rows.get(self.selected) {
                    self.stop_row(row, cx);
                }
            }
            PanelKey::Retired => {
                self.retired = !self.retired;
                self.selected = 0;
                cx.notify();
            }
            PanelKey::Back => {}
        }
        true
    }

    /// Keys with the panel itself focused, and the ones the search field has no binding for (Esc,
    /// Ctrl+D). Other typing goes to the search.
    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let mods = keystroke.modifiers;
        let ctrl = (mods.control || mods.platform) && !mods.alt && !mods.shift;
        let plain = !(mods.control || mods.platform || mods.alt || mods.shift);
        let key = match keystroke.key.as_str() {
            "escape" if plain => Some(PanelKey::Back),
            "down" if plain => Some(PanelKey::Down),
            "up" if plain => Some(PanelKey::Up),
            "left" if plain => Some(PanelKey::Left),
            "right" if plain => Some(PanelKey::Right),
            "enter" if plain => Some(PanelKey::Open),
            "d" if ctrl => Some(PanelKey::Stop),
            "a" if ctrl => Some(PanelKey::Retired),
            _ => None,
        };
        if let Some(key) = key {
            if self.act(key, window, cx) {
                cx.stop_propagation();
            }
            return;
        }
        let search = self.search.read(cx).focus_handle(cx);
        let typed = keystroke
            .key_char
            .as_deref()
            .filter(|text| !text.is_empty() && !text.chars().any(char::is_control));
        if let (Some(text), false, false, None) = (
            typed,
            mods.control || mods.platform || mods.alt,
            search.is_focused(window),
            &self.detail,
        ) {
            cx.stop_propagation();
            let query = format!("{}{text}", self.query);
            self.search
                .update(cx, |search, cx| search.set_text(&query, cx));
            self.query = query;
            self.selected = 0;
            window.focus(&search);
            cx.notify();
        }
    }

    /// The search field's own bindings (arrows, Enter, Ctrl+A) run before any key listener, so
    /// the panel takes them first, as the mock's panel does.
    fn capture_key(&mut self, key: PanelKey, window: &mut Window, cx: &mut Context<Self>) {
        if self.act(key, window, cx) {
            cx.stop_propagation();
        }
    }
}

impl Focusable for BackgroundPanel {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

#[cfg(test)]
mod tests;

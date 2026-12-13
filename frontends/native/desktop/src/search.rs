//! The search palette the sidebar's Search chats row and Ctrl+F open (the mock's
//! `SearchSurface`; DESIGN DEVIATION, owner-approved): a centred palette 640px wide and 16% from
//! the top over the dimmed scrim. The field is its header; chips under it filter All, Chats,
//! Bots, Projects or Messages (Tab and Shift+Tab cycle them); results come in groups of five
//! with "Show all N", matches marked; an empty query shows Recent and Quick actions; a row of
//! key hints closes it. The grouping itself is `results`.

mod messages;
mod results;
#[cfg(test)]
mod tests;

use crate::avatar::{self, Look};
use crate::live::Live;
use crate::single_line::SingleLine;
use crate::theme::{px, RADIUS_PANEL, TEXT_BASE, TEXT_CAPTION, TEXT_SMALL};
use crate::{
    composer::input::{InputEvent, InputTooLarge, TextInput},
    icons, net,
    session::Session,
    theme::Theme,
};
use gpui::{
    div, hsla, point, prelude::*, AnyElement, App, ClickEvent, Context, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, HighlightStyle, Hsla, IntoElement, KeyDownEvent,
    MouseButton, Render, ScrollHandle, ScrollWheelEvent, SharedString, StyledText, Task, Window,
};
use kanto_client::bots::BotConnection;
use kanto_client::connection::ClientError;
use kanto_client::conversations::drafts::ComposerDraftConnection;
use kanto_client::conversations::ConversationConnection;
use kanto_client::native::NativeConnection;
use kanto_contracts::bots::Bot;
use kanto_contracts::conversations::browse::{ChatGroup, ChatPageRequest, MAX_CHAT_QUERY_BYTES};
use kanto_contracts::conversations::sessions::{StoredChatSummary, StoredProject};
use kanto_frontend_shared::commands::shortcuts::ShortcutAction;
use messages::Messages;
use results::{Action, Filter, Hit, Lead, Lists, Shown, Target, FILTERS};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

/// The daemon's largest page, and how many a typed query reads (the groups count what is read).
const PAGE: u16 = 100;
const QUERY_PAGES: usize = 5;
const QUIET_RETRIES: u32 = 2;
/// Typing settles this long before the daemon is asked; the shown results narrow at once.
const DEBOUNCE: Duration = Duration::from_millis(100);
/// How close to the end of the list (in pixels or rows) the next page of messages is read.
const MORE_AHEAD: f32 = 160.;
const MORE_ROWS_AHEAD: usize = 5;
const RECONNECT_DELAY: Duration = Duration::from_secs(30);
/// The mock's `.search-palette`: 640 wide, 16% down, at most min(620px, 76vh) tall.
const WIDTH: f32 = 640.;
const TOP: f32 = 0.16;
const MAX_HEIGHT: f32 = 620.;
const MAX_HEIGHT_SHARE: f32 = 0.76;
/// The header row, the chip strip and the key hints, each with its hairline.
const HEAD: f32 = 52.;
const CHIPS: f32 = 41.;
const FOOT: f32 = 35.;
const ROW: f32 = 32.;
/// The palette drops 6px into place as it fades in, and back out.
const DROP: f32 = -6.;

fn loading_rows(pending: bool) -> &'static [f32] {
    if pending {
        &[0.68, 0.47, 0.58]
    } else {
        &[]
    }
}

fn retry_delay(error: &ClientError, failures: u32) -> Option<Duration> {
    net::is_transient(error).then(|| {
        if failures <= QUIET_RETRIES {
            Duration::from_secs(u64::from(failures))
        } else {
            RECONNECT_DELAY
        }
    })
}

fn now_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_secs() as i64)
        .unwrap_or(0)
}

pub enum SearchEvent {
    Open(i64, String),
    /// A bot with no thread yet: a new chat that is made with it.
    NewChatWithBot(Bot),
    /// A new chat in this project.
    NewChatIn(i64),
    NewChat,
    NewBot,
    Settings,
    /// The Recovered drafts dialog.
    DraftRecovery,
    Close,
}

/// What the palette knows from the sidebar: its projects and bots, the live runs that say what
/// each bot is doing, and the mark that keeps the Search chats row pressed while it is open.
#[derive(Clone, Default)]
pub struct Names {
    projects: Vec<StoredProject>,
    bots: Vec<Bot>,
    live: Option<Entity<Live>>,
    /// Held while the palette lives; the sidebar counts the holders.
    _open: Option<Rc<()>>,
}

impl Names {
    pub fn new(projects: &[StoredProject], bots: &[Bot]) -> Self {
        Self {
            projects: projects.to_vec(),
            bots: bots.to_vec(),
            ..Self::default()
        }
    }

    pub fn with_live(mut self, live: Entity<Live>) -> Self {
        self.live = Some(live);
        self
    }

    /// The sidebar's open-search mark, held for as long as the palette is.
    pub fn holding(mut self, open: &Rc<()>) -> Self {
        self._open = Some(open.clone());
        self
    }

    fn look(&self, id: &str) -> Look {
        self.bots
            .iter()
            .find(|bot| bot.id == id)
            .map_or_else(|| Look::face(id.to_owned()), Look::of)
    }

    /// "Running · <title>" for each bot with a run, as its sidebar row says it.
    fn running(&self, session: &Session, cx: &App) -> HashMap<String, String> {
        let Some(live) = &self.live else {
            return HashMap::new();
        };
        let live = live.read(cx);
        self.bots
            .iter()
            .filter_map(|bot| {
                live.bot_running_line(&session.machine, &bot.id)
                    .map(|line| (bot.id.clone(), line))
            })
            .collect()
    }
}

/// The chats the daemon matches for `query`: one page for Recent, a few for a typed query.
async fn read_chats(
    connection: NativeConnection,
    query: String,
) -> Result<Vec<StoredChatSummary>, ClientError> {
    let pages = if query.is_empty() { 1 } else { QUERY_PAGES };
    let mut chats = Vec::new();
    let mut after = None;
    for _ in 0..pages {
        let page = connection
            .chat_page(ChatPageRequest {
                group: ChatGroup::All,
                query: query.clone(),
                after,
                limit: PAGE,
            })
            .await?;
        chats.extend(page.chats);
        match page.next {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    Ok(chats)
}

pub struct Search {
    session: Session,
    names: Names,
    input: Entity<TextInput>,
    focus: FocusHandle,
    query: String,
    filter: Filter,
    /// Groups shown whole after their "Show all N".
    expanded: HashSet<&'static str>,
    /// The daemon's chats for the query, or for the last one while it loads.
    chats: Vec<StoredChatSummary>,
    /// The daemon's message hits, likewise.
    messages: Messages,
    /// A first read has answered: from then on the last results stay up while new ones load.
    loaded: bool,
    /// The messages are shown whole with more pages to read.
    messages_page_on: bool,
    drafts_waiting: bool,
    error: Option<&'static str>,
    input_too_long: bool,
    _debounce: Option<Task<()>>,
    _search: Option<Task<()>>,
    _messages: Option<Task<()>>,
    _more_messages: Option<Task<()>>,
    _drafts: Option<Task<()>>,
    _bot: Option<Task<()>>,
    /// The query's chats are loading.
    pending: bool,
    highlight: usize,
    /// The rows the keys move through, as last drawn, with their places in the list.
    rows: Vec<(Target, usize)>,
    scroll: ScrollHandle,
    now: i64,
    /// The initial render starts the first load and focuses the field.
    opened: bool,
    focus_pending: bool,
    presence: crate::motion::Presence,
    /// Closing: the palette eases out, then says so once.
    closing: bool,
    closed: bool,
}

impl EventEmitter<SearchEvent> for Search {}

impl Search {
    pub fn new(session: Session, names: Names, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            TextInput::new(
                cx,
                "Search chats, bots, projects and messages",
                false,
                false,
            )
            .max_bytes(MAX_CHAT_QUERY_BYTES)
            .tab_stop()
        });
        cx.subscribe(&input, |this: &mut Self, _, _: &InputTooLarge, cx| {
            this.input_too_long = true;
            cx.notify();
        })
        .detach();
        cx.subscribe(&input, |this: &mut Self, _input, event: &InputEvent, cx| {
            if this.closing {
                return;
            }
            match event {
                InputEvent::Changed => {
                    this.query = this.input.read(cx).text().to_owned();
                    this.input_too_long = false;
                    this.queue_search(cx);
                }
                InputEvent::Submit => {
                    if !this.input_too_long {
                        if let Some((target, _)) = this.rows.get(this.highlight).cloned() {
                            this.activate(target, cx);
                        }
                    }
                }
                InputEvent::Up => this.move_highlight(-1, cx),
                InputEvent::Down => this.move_highlight(1, cx),
            }
        })
        .detach();
        Self {
            session,
            names,
            input,
            focus: cx.focus_handle(),
            query: String::new(),
            filter: Filter::All,
            expanded: HashSet::new(),
            chats: Vec::new(),
            messages: Messages::default(),
            loaded: false,
            messages_page_on: false,
            drafts_waiting: false,
            error: None,
            input_too_long: false,
            _debounce: None,
            _search: None,
            _messages: None,
            _more_messages: None,
            _drafts: None,
            _bot: None,
            pending: false,
            highlight: 0,
            rows: Vec::new(),
            scroll: ScrollHandle::new(),
            now: now_seconds(),
            opened: true,
            focus_pending: false,
            presence: crate::motion::Presence::new(false),
            closing: false,
            closed: false,
        }
    }

    /// A changed query: the shown results narrow to it at once, and the daemon is asked once
    /// typing settles. A newer keystroke replaces the wait, and the reads cancel theirs.
    fn queue_search(&mut self, cx: &mut Context<Self>) {
        self.highlight = 0;
        self.scroll.set_offset(point(px(0.), px(0.)));
        self._debounce = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DEBOUNCE).await;
            this.update(cx, |search, cx| search.search(cx)).ok();
        }));
        cx.notify();
    }

    /// Reads the query's chats and messages. A new read cancels the one in flight; the last
    /// results stay up until it answers.
    fn search(&mut self, cx: &mut Context<Self>) {
        self._debounce = None;
        self.highlight = 0;
        self.pending = true;
        self.read_messages(cx);
        let query = self.query.trim().to_owned();
        let connection = self.session.connection.clone();
        self._search = Some(cx.spawn(async move |this, cx| {
            let mut failures = 0_u32;
            loop {
                let read = {
                    let connection = connection.clone();
                    let query = query.clone();
                    let Ok(read) =
                        this.update(cx, |_, cx| net::spawn(cx, read_chats(connection, query)))
                    else {
                        return;
                    };
                    read
                };
                let result = read.await;
                let delay = match &result {
                    Ok(_) => None,
                    // The sidebar order changed under the pages: read them again.
                    Err(ClientError::Conflict) => {
                        failures = failures.saturating_add(1);
                        (failures <= QUIET_RETRIES).then_some(Duration::ZERO)
                    }
                    Err(error) => {
                        failures = failures.saturating_add(1);
                        retry_delay(error, failures)
                    }
                };
                let quiet = failures <= QUIET_RETRIES && delay.is_some();
                if this
                    .update(cx, |search, cx| match result {
                        Ok(chats) => {
                            search.pending = false;
                            search.loaded = true;
                            search.error = None;
                            search.now = now_seconds();
                            search.chats = chats;
                            cx.notify();
                        }
                        Err(_) if quiet => {}
                        Err(_) => {
                            search.pending = false;
                            search.error = Some(if delay.is_some() {
                                "Can't reach Kanto."
                            } else {
                                "Could not load chats."
                            });
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    return;
                }
                let Some(delay) = delay else { return };
                cx.background_executor().timer(delay).await;
            }
        }));
        cx.notify();
    }

    /// Whether recovered drafts wait, for Quick actions' Open draft recovery. Quiet on failure.
    fn read_drafts(&mut self, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        let request = net::spawn(cx, async move { connection.recovered_drafts(None).await });
        self._drafts = Some(cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |search, cx| {
                if let Ok(page) = result {
                    search.drafts_waiting = page.total > 0;
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// The first page of the query's messages; an empty query has none to read.
    fn read_messages(&mut self, cx: &mut Context<Self>) {
        self._more_messages = None;
        let query = self.query.trim().to_owned();
        if query.is_empty() {
            self._messages = None;
            self.messages = Messages::default();
            return;
        }
        self._messages = Some(self.read_message_page(query, None, cx));
    }

    /// The next page of messages, while they are shown whole and the list nears its end.
    fn more_messages(&mut self, cx: &mut Context<Self>) {
        let query = self.query.trim();
        if !self.messages_page_on
            || self._more_messages.is_some()
            || self._messages.is_some()
            || self.messages.query != query
        {
            return;
        }
        if let Some(after) = self.messages.next {
            let query = query.to_owned();
            self._more_messages = Some(self.read_message_page(query, Some(after), cx));
        }
    }

    /// One page of message hits. A failed read leaves the rows shown as they are.
    fn read_message_page(
        &mut self,
        query: String,
        after: Option<kanto_contracts::conversations::message_search::MessageSearchCursor>,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let connection = self.session.connection.clone();
        let request = net::spawn(cx, messages::read_page(connection, query.clone(), after));
        cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |search, cx| {
                if after.is_some() {
                    search._more_messages = None;
                } else {
                    search._messages = None;
                }
                if let Ok(page) = result {
                    if search.query.trim() == query {
                        search.messages.take(&query, after, page);
                    }
                }
                cx.notify();
            })
            .ok();
        })
    }

    /// Whether the list is scrolled within reach of its end.
    fn near_end(&self) -> bool {
        let left = self.scroll.max_offset().height + self.scroll.offset().y;
        left < px(MORE_AHEAD)
    }

    fn move_highlight(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.rows.len() as isize;
        if len == 0 {
            return;
        }
        self.highlight = (self.highlight as isize + delta).clamp(0, len - 1) as usize;
        if let Some((_, child)) = self.rows.get(self.highlight) {
            self.scroll.scroll_to_item(*child);
        }
        if self.highlight + MORE_ROWS_AHEAD >= self.rows.len() {
            self.more_messages(cx);
        }
        cx.notify();
    }

    fn set_filter(&mut self, filter: Filter, cx: &mut Context<Self>) {
        self.filter = filter;
        self.highlight = 0;
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    /// Leaves with the overlay motion, then says `Close`.
    fn close(&mut self, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.closing = true;
        cx.notify();
    }

    /// Opens what a row leads to. A bot opens its own thread, or a new chat with it.
    fn activate(&mut self, target: Target, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        let event = match target {
            Target::Chat { id, title } => SearchEvent::Open(id, title),
            Target::Project(id) => SearchEvent::NewChatIn(id),
            Target::Action(Action::NewChat) => SearchEvent::NewChat,
            Target::Action(Action::NewBot) => SearchEvent::NewBot,
            Target::Action(Action::Settings) => SearchEvent::Settings,
            Target::Action(Action::DraftRecovery) => SearchEvent::DraftRecovery,
            Target::Bot(id) => return self.open_bot(id, cx),
        };
        cx.emit(event);
    }

    fn open_bot(&mut self, id: String, cx: &mut Context<Self>) {
        let bot = self.names.bots.iter().find(|bot| bot.id == id).cloned();
        let connection = self.session.connection.clone();
        let request = net::spawn(cx, async move { connection.bot_thread(id).await });
        self._bot = Some(cx.spawn(async move |this, cx| {
            // As the sidebar's bot rows: a failed lookup leaves the palette as it is.
            let Ok(thread) = request.await else { return };
            this.update(cx, |search, cx| {
                if search.closing {
                    return;
                }
                cx.emit(match (thread, bot) {
                    (Some(chat_id), bot) => {
                        SearchEvent::Open(chat_id, bot.map(|bot| bot.name).unwrap_or_default())
                    }
                    (None, Some(bot)) => SearchEvent::NewChatWithBot(bot),
                    (None, None) => SearchEvent::NewChat,
                });
            })
            .ok();
        }));
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                cx.stop_propagation();
                self.close(cx);
            }
            "tab" => {
                cx.stop_propagation();
                let filter = self.filter.cycle(event.keystroke.modifiers.shift);
                self.set_filter(filter, cx);
            }
            _ => {}
        }
    }

    /// The groups for the query as the chip lets them through.
    fn groups(&self, cx: &App) -> Vec<Shown> {
        let running = self.names.running(&self.session, cx);
        let lists = Lists {
            projects: &self.names.projects,
            bots: &self.names.bots,
            running: &running,
            now: self.now,
            new_chat_keys: crate::settings::shortcut_label(ShortcutAction::NewChat),
            settings_keys: crate::settings::shortcut_label(ShortcutAction::OpenSettings),
        };
        let typed = !self.query.trim().is_empty();
        let groups = if typed {
            results::found(&self.query, &self.chats, &self.messages, &lists)
        } else {
            results::recent(&self.chats, self.drafts_waiting, &lists)
        };
        results::shown(groups, self.filter, typed, &self.expanded)
    }

    fn lead(&self, hit: &Hit, theme: Theme) -> AnyElement {
        match &hit.lead {
            Lead::Icon(path) => icons::icon(*path, px(15.), theme.muted).into_any_element(),
            Lead::Bots(ids) => match ids.as_slice() {
                [id] => avatar::avatar(
                    SharedString::from(format!("search-face-{}", hit.key)),
                    self.names.look(id),
                    18.,
                    theme,
                )
                .into_any_element(),
                ids => {
                    let looks: Vec<Look> = ids.iter().map(|id| self.names.look(id)).collect();
                    avatar::cluster(&looks, 18., theme, None)
                }
            },
        }
    }

    /// One result, 32px: its lead, the title with the matches marked, a chat's project chip,
    /// and its time, role, path or chat at the right.
    fn row(&self, index: usize, hit: Hit, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let active = index == self.highlight;
        let lead = self.lead(&hit, theme);
        let Hit {
            key,
            title,
            marks,
            snippet,
            chip,
            meta,
            target,
            ..
        } = hit;
        let marked = HighlightStyle {
            background_color: Some(theme.accent.opacity(0.22)),
            color: Some(theme.text),
            ..Default::default()
        };
        let title_el = div()
            .min_w_0()
            .single_line()
            .text_color(if snippet { theme.secondary } else { theme.text })
            .child(
                StyledText::new(SharedString::from(title))
                    .with_highlights(marks.into_iter().map(|range| (range, marked))),
            );
        crate::motion::feedback(
            div().id(SharedString::from(format!("search-row-{key}"))),
            if active {
                theme.hover
            } else {
                gpui::transparent_black()
            },
            theme.hover,
            theme.hover,
            theme.motion,
        )
        .foreground(
            if active { theme.text } else { theme.secondary },
            theme.text,
            theme.text,
        )
        .w_full()
        .h(px(ROW))
        .flex_none()
        .px(px(10.))
        .rounded(px(7.))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.))
        .text_size(px(TEXT_BASE))
        .line_height(px(19.5))
        .cursor_pointer()
        .on_mouse_move(cx.listener(move |this, _, _, cx| {
            if this.highlight != index {
                this.highlight = index;
                cx.notify();
            }
        }))
        .child(lead_slot(lead))
        // The title and its chip share the free width, so the meta sits at the right edge. (An
        // auto margin on the meta made GPUI's layout drop the row's gaps.)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.))
                .child(title_el)
                .when_some(chip, |title, chip| {
                    title.child(
                        div()
                            .flex_none()
                            .max_w(px(140.))
                            .px(px(7.))
                            .py(px(1.))
                            .rounded_full()
                            .bg(theme.text.opacity(0.07))
                            .text_size(px(TEXT_CAPTION))
                            .line_height(px(16.))
                            .text_color(theme.secondary)
                            .single_line()
                            .child(chip),
                    )
                }),
        )
        .when(!meta.is_empty(), |row| {
            row.child(
                div()
                    .flex_none()
                    .max_w(px(200.))
                    .single_line()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.muted)
                    .child(meta),
            )
        })
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.activate(target.clone(), cx)))
        .into_any_element()
    }

    /// "Show all N": the group's whole list, under All; "Show all 50+" reads on as it scrolls.
    fn show_all(
        &self,
        name: &'static str,
        count: String,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        crate::motion::feedback(
            div().id(SharedString::from(format!("search-more-{name}"))),
            gpui::transparent_black(),
            theme.hover,
            theme.hover,
            theme.motion,
        )
        .foreground(theme.secondary, theme.text, theme.text)
        .w_full()
        .h(px(ROW))
        .flex_none()
        .px(px(10.))
        .rounded(px(7.))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.))
        .text_size(px(TEXT_BASE))
        .cursor_pointer()
        .child(div().flex_none().size(px(20.)))
        .child(format!("Show all {count}"))
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.expanded.insert(name);
            cx.notify();
        }))
        .into_any_element()
    }

    fn chips(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let mut strip = div()
            .flex_none()
            .flex()
            .flex_row()
            .gap(px(4.))
            .px(px(12.))
            .py(px(8.))
            .border_b_1()
            .border_color(theme.line);
        for filter in FILTERS {
            let on = filter == self.filter;
            strip = strip.child(
                crate::motion::feedback(
                    div().id(SharedString::from(format!(
                        "search-chip-{}",
                        filter.label()
                    ))),
                    if on {
                        theme.selected
                    } else {
                        gpui::transparent_black()
                    },
                    if on { theme.selected } else { theme.hover },
                    if on { theme.selected } else { theme.hover },
                    theme.motion,
                )
                .foreground(
                    if on { theme.text } else { theme.secondary },
                    theme.text,
                    theme.text,
                )
                .h(px(24.))
                .px(px(9.))
                .flex()
                .items_center()
                .rounded_full()
                .border_1()
                .border_color(if on {
                    theme.line_strong
                } else {
                    gpui::transparent_black()
                })
                .text_size(px(TEXT_SMALL))
                .cursor_pointer()
                .child(filter.label())
                .on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.set_filter(filter, cx)),
                ),
            );
        }
        strip
    }

    fn head(&self, theme: Theme) -> impl IntoElement {
        div()
            .flex_none()
            .h(px(HEAD))
            .pl(px(16.))
            .pr(px(14.))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(12.))
            .border_b_1()
            .border_color(theme.line)
            .child(icons::icon(icons::SB_SEARCH, px(18.), theme.muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(15.))
                    .line_height(px(22.))
                    .text_color(theme.text)
                    .child(self.input.clone()),
            )
            .child(key_cap("Esc", 20., theme))
    }

    fn foot(&self, theme: Theme) -> impl IntoElement {
        let hint = |keys: &[&'static str], word: &'static str| {
            let mut hint = div().flex().flex_row().items_center().gap(px(4.));
            for key in keys {
                hint = hint.child(key_cap(key, 18., theme));
            }
            hint.child(word)
        };
        div()
            .flex_none()
            .flex()
            .flex_row()
            .gap(px(14.))
            .px(px(14.))
            .py(px(8.))
            .border_t_1()
            .border_color(theme.line)
            .text_size(px(TEXT_CAPTION))
            .text_color(theme.muted)
            .child(hint(&["\u{2191}", "\u{2193}"], "navigate"))
            .child(hint(&["\u{21b5}"], "open"))
            .child(hint(&["Tab"], "filter"))
            .child(hint(&["Esc"], "close"))
    }
}

/// The 20px slot that leads every row, its icon or face centred.
fn lead_slot(lead: AnyElement) -> impl IntoElement {
    div()
        .flex_none()
        .size(px(20.))
        .flex()
        .items_center()
        .justify_center()
        .child(lead)
}

/// A key in the hints and the header: 11px on a faint text tint.
fn key_cap(label: &'static str, height: f32, theme: Theme) -> impl IntoElement {
    div()
        .flex_none()
        .h(px(height))
        .min_w(px(18.))
        .px(px(5.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .bg(theme.text.opacity(0.09))
        .text_size(px(TEXT_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.secondary)
        .child(label)
}

/// The theme's scrim: black at half in the dark, a warm grey at a third in the light.
fn scrim(theme: Theme) -> Hsla {
    if theme.bg.l < 0.5 {
        hsla(0., 0., 0., 0.5)
    } else {
        gpui::rgba(0x16161452).into()
    }
}

impl Render for Search {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        if std::mem::take(&mut self.opened) {
            self.focus_pending = true;
            self.search(cx);
            self.read_drafts(cx);
        }
        if std::mem::take(&mut self.focus_pending) {
            window.focus(&self.input.read(cx).focus_handle(cx));
        }
        let Some(progress) = self.presence.draw(!self.closing, theme.motion, window) else {
            if !std::mem::replace(&mut self.closed, true) {
                cx.emit(SearchEvent::Close);
            }
            return div().into_any_element();
        };
        let viewport = window.viewport_size();
        let card_max = if viewport.height * MAX_HEIGHT_SHARE < px(MAX_HEIGHT) {
            viewport.height * MAX_HEIGHT_SHARE
        } else {
            px(MAX_HEIGHT)
        };
        let list_max = card_max - px(HEAD + CHIPS + FOOT + 2.);

        // Until the first read answers there is nothing to show; after it, the last results
        // stay up, narrowed to the query, while a newer read is on its way.
        let shown = if !self.loaded || self.error.is_some() {
            Vec::new()
        } else {
            self.groups(cx)
        };
        self.messages_page_on = shown.iter().any(Shown::pages_on);
        if self.near_end() {
            self.more_messages(cx);
        }

        let mut list = div()
            .id("search-results")
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .max_h(list_max)
            .flex()
            .flex_col()
            .pt(px(4.))
            .px(px(6.))
            .pb(px(8.))
            .on_scroll_wheel(cx.listener(|this, _: &ScrollWheelEvent, _, cx| {
                if this.near_end() {
                    this.more_messages(cx);
                }
            }));
        let mut rows = Vec::new();
        let mut child = 0;
        for (index, shown) in shown.into_iter().enumerate() {
            let count = shown.count();
            let Shown { group, more, .. } = shown;
            list = list.child(
                div()
                    .flex_none()
                    .h(px(28.))
                    .when(index > 0, |head| head.mt(px(6.)))
                    .pt(px(6.))
                    .px(px(10.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(TEXT_SMALL))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.muted)
                    .child(group.name)
                    .when(group.counted(), |head| {
                        head.child(div().opacity(0.8).child(count.clone()))
                    }),
            );
            child += 1;
            for hit in group.hits {
                rows.push((hit.target.clone(), child));
                let row = self.row(rows.len() - 1, hit, theme, cx);
                list = list.child(row);
                child += 1;
            }
            if more {
                list = list.child(self.show_all(group.name, count, theme, cx));
                child += 1;
            }
        }
        if self.highlight >= rows.len() {
            self.highlight = rows.len().saturating_sub(1);
        }
        let empty = rows.is_empty();
        self.rows = rows;
        if !self.loaded && self.error.is_none() {
            let mut skeleton = div().flex().flex_col().p(px(12.));
            for width in loading_rows(self.pending) {
                skeleton = skeleton.child(
                    div()
                        .h(px(36.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(
                            div()
                                .size(px(16.))
                                .flex_none()
                                .rounded(px(4.))
                                .bg(theme.selected),
                        )
                        .child(
                            div()
                                .h(px(8.))
                                .w(gpui::relative(*width))
                                .rounded(px(4.))
                                .bg(theme.selected),
                        ),
                );
            }
            list = list.child(skeleton);
        } else if let Some(error) = self.error {
            list = list.child(
                div()
                    .mx(px(10.))
                    .my(px(12.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(TEXT_BASE))
                    .text_color(theme.muted)
                    .child(error)
                    .child(
                        div()
                            .id("search-refresh")
                            .px(px(8.))
                            .py(px(4.))
                            .rounded(px(4.))
                            .text_size(px(TEXT_SMALL))
                            .text_color(theme.text)
                            .hover(|style| style.underline())
                            .cursor_pointer()
                            .child("Refresh")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.focus_pending = true;
                                this.search(cx);
                            })),
                    ),
            );
        } else if empty {
            list = list.child(
                div()
                    .mx(px(10.))
                    .my(px(12.))
                    .text_size(px(TEXT_BASE))
                    .text_color(theme.muted)
                    .child(results::empty_words(&self.query)),
            );
        }

        let card = div()
            .id("search-palette")
            .w(px(WIDTH))
            .max_w(viewport.width - px(32.))
            .max_h(card_max)
            .flex()
            .flex_col()
            .rounded(px(RADIUS_PANEL))
            .border_1()
            .border_color(theme.line_strong)
            .bg(theme.raised)
            .text_color(theme.text)
            .overflow_hidden()
            .shadow(crate::theme::shadow(theme))
            // A press inside the card is not a press on the scrim behind it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.head(theme))
            .child(self.chips(theme, cx))
            .when(self.input_too_long, |card| {
                card.child(
                    div()
                        .px(px(16.))
                        .py(px(4.))
                        .text_size(px(TEXT_SMALL))
                        .text_color(theme.danger)
                        .child("Search text is too long. Shorten it and try again."),
                )
            })
            .child(list)
            .child(self.foot(theme));
        div()
            .id("search-overlay")
            .track_focus(&self.focus)
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .occlude()
            .font_family(theme.sans)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if !matches!(event, ClickEvent::Keyboard(_)) {
                    this.close(cx);
                }
            }))
            .child(
                div()
                    .absolute()
                    .top(px(0.))
                    .left(px(0.))
                    .size_full()
                    .bg(scrim(theme))
                    .opacity(progress),
            )
            .child(
                div()
                    .absolute()
                    .top(px(0.))
                    .left(px(0.))
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .pt(viewport.height * TOP)
                    .child(crate::motion::popped(card, progress, DROP)),
            )
            .into_any_element()
    }
}

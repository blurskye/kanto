//! The sidebar, as the mock's crisp desktop sidebar: New chat, Search and Scheduled; the
//! Bots | Projects | Chats switcher with its sliding panes; and the footer with the machine
//! row, Dashboard (with how many things need you) and Settings. Lists are read on open, when
//! the view changes, and when the machine's event stream says a run started or ended.

mod project;
use project::ProjectDraft;

use crate::live::{Live, LiveEvent, MachineKey};
use crate::navigation::Command;
use crate::settings::layout::{outline_button, primary_button};
use crate::single_line::SingleLine;
use crate::theme::{px, RADIUS};
use crate::{avatar, dropdown, icons, net, session::Session, theme::Theme};
use gpui::{
    div, hsla, point, prelude::*, AnyElement, BoxShadow, ClickEvent, Context, Entity, EventEmitter,
    FontWeight, IntoElement, Render, SharedString, Subscription, Task, Window,
};
use kanto_client::bots::BotConnection;
use kanto_client::conversations::ConversationConnection;
use kanto_contracts::bots::Bot;
use kanto_contracts::conversations::browse::{ChatGroup, ChatPage, ChatPageRequest, ChatPlacement};
use kanto_contracts::conversations::sessions::{StoredChatSummary, StoredProject};
use kanto_contracts::conversations::transcript::{TranscriptEntry, TranscriptRequest, PAGE_SIZE};
use kanto_frontend_shared::presentation::{
    relative_time::{parse_timestamp, relative_time},
    row_status::{waiting_first, RowStatus},
};
use std::{collections::HashMap, rc::Rc, time::Duration};

/// Width of the sidebar column, which the workspace places.
pub const SIDEBAR_WIDTH: f32 = crate::theme::RAIL;
/// The aside's padding: 4px top, 8px right, 8px bottom, 10px left.
const PAD_LEFT: f32 = 10.;
const PAD_RIGHT: f32 = 8.;
/// The width the rows share inside the aside's padding.
const CONTENT: f32 = SIDEBAR_WIDTH - PAD_LEFT - PAD_RIGHT;
/// Sidebar rows only (`--sb-row`, `--sb-text`, `--sb-pad`); menus keep the shared 28px row.
const ROW: f32 = 36.;
const TEXT: f32 = 14.5;
const ROW_PAD: f32 = 10.;
/// The relative times move on this clock. It reads nothing from the machine.
const CLOCK: Duration = Duration::from_secs(30);
/// How many of a project's newest chats sit under it, and how many outside any project.
const PREVIEW: u16 = 2;
const RECENT: u16 = 40;
/// An opened project lists up to the most a page holds.
const PROJECT_PAGE: u16 = 100;

/// The three views the switcher slides between.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    Bots,
    #[default]
    Projects,
    Chats,
}

impl Mode {
    const ALL: [Mode; 3] = [Mode::Bots, Mode::Projects, Mode::Chats];

    fn tab_key(self, key: &str) -> Option<Self> {
        let at = self.index() as usize;
        Some(match key {
            "right" => Self::ALL[(at + 1).min(Self::ALL.len() - 1)],
            "left" => Self::ALL[at.saturating_sub(1)],
            "home" => Self::Bots,
            "end" => Self::Chats,
            "enter" | "space" => self,
            _ => return None,
        })
    }

    fn label(self) -> &'static str {
        match self {
            Mode::Bots => "Bots",
            Mode::Projects => "Projects",
            Mode::Chats => "Chats",
        }
    }

    fn index(self) -> f32 {
        match self {
            Mode::Bots => 0.,
            Mode::Projects => 1.,
            Mode::Chats => 2.,
        }
    }
}

/// Where a chat row sits. Rows in the project tree show no time; Recent chats and the Chats
/// view do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Place {
    /// One of a project's newest chats, under its name in the overview.
    ProjectPreview,
    /// A chat on an opened project's page.
    ProjectPage,
    /// Recent chats, outside any project, under the project list.
    Recent,
    Chats,
}

impl Place {
    fn nested(self) -> bool {
        self == Place::ProjectPreview
    }

    fn timed(self) -> bool {
        matches!(self, Place::Recent | Place::Chats)
    }

    fn key(self) -> &'static str {
        match self {
            Place::ProjectPreview => "preview",
            Place::ProjectPage => "page",
            Place::Recent => "recent",
            Place::Chats => "chats",
        }
    }
}

fn move_plan(page: &ChatPage, chat_id: i64, down: bool) -> Option<ChatPlacement> {
    let index = page.chats.iter().position(|chat| chat.id == chat_id)?;
    let next = if down {
        index.checked_add(1)?
    } else {
        index.checked_sub(1)?
    };
    Some(ChatPlacement {
        chat_id,
        anchor_id: page.chats.get(next)?.id,
        after: down,
        revision: page.revision,
    })
}

/// The label a chat shows in lists: its title, or a placeholder when it has none.
pub fn display_title(title: &str) -> String {
    if title.trim().is_empty() {
        "Untitled chat".to_owned()
    } else {
        title.to_owned()
    }
}

/// One line of plain text: markdown marks dropped, whitespace collapsed.
fn one_line(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, '#' | '*' | '_' | '`' | '>' | '[' | ']'))
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The newest message you or a bot wrote, ignoring tools, thinking and errors.
fn last_words(entries: &[TranscriptEntry]) -> String {
    entries
        .iter()
        .rev()
        .map(|entry| &entry.message)
        .filter(|message| matches!(message.role.as_str(), "user" | "assistant"))
        .map(|message| one_line(&message.content))
        .find(|text| !text.is_empty())
        .unwrap_or_default()
}

/// A bot row's second line: what it is doing, else the last thing said, else that it has none.
fn bot_detail(thread: Option<&Thread>, running: bool) -> String {
    if running {
        return "Working…".into();
    }
    thread
        .map(|thread| thread.preview.clone())
        .filter(|preview| !preview.is_empty())
        .unwrap_or_else(|| "No chats yet".into())
}

/// Chats with more than one bot, newest first.
fn groups(chats: &[StoredChatSummary]) -> Vec<&StoredChatSummary> {
    let mut groups: Vec<_> = chats.iter().filter(|chat| chat.bot_ids.len() > 1).collect();
    groups.sort_by_key(|chat| {
        std::cmp::Reverse((parse_timestamp(&chat.updated_at).unwrap_or(0), chat.id))
    });
    groups
}

fn now_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_secs() as i64)
        .unwrap_or(0)
}

/// A chat a bot row or group row opens, with the last thing said in it.
#[derive(Clone)]
struct Thread {
    chat: StoredChatSummary,
    preview: String,
}

/// One read of the sidebar's lists.
#[derive(Clone, Default)]
struct Listing {
    projects: Vec<StoredProject>,
    chats: ChatPage,
    project_chats: HashMap<i64, ChatPage>,
    recent: ChatPage,
    bots: Vec<Bot>,
    threads: HashMap<String, Thread>,
    groups: Vec<Thread>,
}

pub enum SidebarEvent {
    Open(i64),
    NewChat,
    NewBot,
    EditBot(String),
    Search,
    FindProject,
    NewProject,
    Settings,
    Dashboard,
    Chat,
    Scheduled,
    Usage,
    Machines,
    Machine(MachineKey),
}

struct RemoveConfirmation {
    bot: Rc<str>,
    name: String,
    sending: bool,
    error: Option<&'static str>,
}

pub struct Sidebar {
    session: Session,
    machine: MachineKey,
    live: Entity<Live>,
    mode: Mode,
    hovered_mode: Option<Mode>,
    mode_focus: Option<[gpui::FocusHandle; 3]>,
    mode_slide: crate::motion::Transition,
    mode_colors: [crate::motion::ColorTransition; 3],
    projects: Vec<StoredProject>,
    chats: ChatPage,
    /// Each project's two newest chats, for the overview.
    project_chats: HashMap<i64, ChatPage>,
    recent: ChatPage,
    bots: Vec<Bot>,
    /// Bot id to its own newest chat.
    threads: HashMap<String, Thread>,
    groups: Vec<Thread>,
    loaded: bool,
    /// The opened project, and its chats once they are read.
    browsing: Option<i64>,
    browse_chats: Option<ChatPage>,
    chat_focus: HashMap<(Place, i64), gpui::FocusHandle>,
    chat_scroll: [gpui::ScrollHandle; 3],
    placing: bool,
    moved: Option<(Place, i64)>,
    reveal: Option<(Place, i64)>,
    _place: Option<Task<()>>,
    selected: Option<i64>,
    scheduled: bool,
    dashboard: bool,
    machine_menu: bool,
    removing: Option<RemoveConfirmation>,
    creating: Option<ProjectDraft>,
    project_return_focus: Option<gpui::FocusHandle>,
    /// Counts the bot opens and the sidebar's own navigation, so a bot reply that they
    /// overtook is dropped.
    bot_request: u64,
    now: i64,
    _load: Option<Task<()>>,
    _browse: Option<Task<()>>,
    _clock: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SidebarEvent> for Sidebar {}

impl Sidebar {
    pub(crate) fn close_menu(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.machine_menu {
            return false;
        }
        self.machine_menu = false;
        cx.notify();
        true
    }

    pub fn new(session: Session, live: Entity<Live>, cx: &mut Context<Self>) -> Self {
        let clock = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(CLOCK).await;
            let ticked = this.update(cx, |sidebar, cx| {
                sidebar.now = now_seconds();
                cx.notify();
            });
            if ticked.is_err() {
                break;
            }
        });
        let subscriptions = vec![
            cx.observe(&live, |_, _, cx| cx.notify()),
            cx.subscribe(&live, |sidebar: &mut Self, _, event: &LiveEvent, cx| {
                let LiveEvent::Lists(machine) = event;
                if *machine == sidebar.machine {
                    sidebar.reload(cx);
                }
            }),
        ];
        let mut sidebar = Self {
            session,
            machine: None,
            live,
            mode: Mode::default(),
            hovered_mode: None,
            mode_focus: None,
            mode_slide: crate::motion::Transition::new(
                Mode::default().index(),
                crate::motion::SIDEBAR,
            ),
            mode_colors: std::array::from_fn(|_| {
                crate::motion::ColorTransition::new(crate::motion::SLOW, crate::motion::ease)
            }),
            projects: Vec::new(),
            chats: ChatPage::default(),
            project_chats: HashMap::new(),
            recent: ChatPage::default(),
            bots: Vec::new(),
            threads: HashMap::new(),
            groups: Vec::new(),
            loaded: false,
            browsing: None,
            browse_chats: None,
            chat_focus: HashMap::new(),
            chat_scroll: std::array::from_fn(|_| gpui::ScrollHandle::new()),
            placing: false,
            moved: None,
            reveal: None,
            _place: None,
            selected: None,
            scheduled: false,
            dashboard: false,
            machine_menu: false,
            removing: None,
            creating: None,
            project_return_focus: None,
            bot_request: 0,
            now: now_seconds(),
            _load: None,
            _browse: None,
            _clock: clock,
            _subscriptions: subscriptions,
        };
        sidebar.reload(cx);
        sidebar
    }

    /// The machine the sidebar shows.
    pub fn machine(&self) -> MachineKey {
        self.machine.clone()
    }

    /// The machines this app knows, with whether each is reachable.
    pub fn live(&self) -> Entity<Live> {
        self.live.clone()
    }

    /// Show another machine's lists. Its old lists go at once, so nothing from the last machine
    /// is shown under the new name.
    pub fn set_machine(&mut self, session: Session, machine: MachineKey, cx: &mut Context<Self>) {
        self.creating = None;
        self.session = session;
        self.machine = machine;
        self.projects.clear();
        self.chats = ChatPage::default();
        self.chat_focus.clear();
        self._place = None;
        self.placing = false;
        self.moved = None;
        self.reveal = None;
        self.project_chats.clear();
        self.recent = ChatPage::default();
        self.bots.clear();
        self.threads.clear();
        self.groups.clear();
        self.loaded = false;
        self.browsing = None;
        self.browse_chats = None;
        self._browse = None;
        self.selected = None;
        self.reload(cx);
    }

    /// Read the lists again. Replacing `_load` drops the read still in flight, which
    /// cancels it, so an older reply can never overwrite a newer one.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let request = self.fetch(cx);
        self._load = Some(cx.spawn(async move |this, cx| {
            let mut result = request.await;
            // Retry a missed read once; later refreshes come from the existing push watch.
            if result.is_err() {
                let Ok(retry) = this.update(cx, |sidebar, cx| sidebar.fetch(cx)) else {
                    return;
                };
                result = retry.await;
            }
            this.update(cx, |sidebar, cx| sidebar.on_loaded(result, cx))
                .ok();
        }));
        if let Some(project) = self.browsing {
            self.read_project(project, cx);
        }
    }

    /// Read the projects, chats and bots on the tokio runtime, with each bot's newest chat and
    /// the last thing said in it.
    fn fetch(&self, cx: &gpui::App) -> Task<Result<Listing, String>> {
        use futures_util::future::try_join_all;
        let connection = self.session.connection.clone();
        net::spawn(cx, async move {
            let connection = &connection;
            let (projects, chats, bots) = futures_util::join!(
                connection.list_projects(),
                async {
                    let mut all = ChatPage::default();
                    loop {
                        let page = connection
                            .chat_page(ChatPageRequest {
                                group: ChatGroup::All,
                                query: String::new(),
                                after: all.next.clone(),
                                limit: 100,
                            })
                            .await?;
                        if all.next.is_some()
                            && (all.revision != page.revision || all.next == page.next)
                        {
                            return Err(kanto_client::connection::ClientError::StaleContext);
                        }
                        all.revision = page.revision;
                        all.chats.extend(page.chats);
                        all.next = page.next;
                        if all.next.is_none() {
                            return Ok(all);
                        }
                    }
                },
                connection.bots()
            );
            let projects = projects.map_err(|error| error.to_string())?;
            let chats = chats.map_err(|error| error.to_string())?;
            let bots = bots.map_err(|error| error.to_string())?;
            let page = move |group: ChatGroup, limit: u16| async move {
                connection
                    .chat_page(ChatPageRequest {
                        group,
                        query: String::new(),
                        after: None,
                        limit,
                    })
                    .await
                    .map_err(|error| error.to_string())
            };
            let words = move |chat_id: i64| async move {
                connection
                    .transcript_page(TranscriptRequest {
                        chat_id,
                        before: None,
                        through: i64::MAX,
                        limit: PAGE_SIZE,
                    })
                    .await
                    .map(|page| last_words(&page.entries))
                    .map_err(|error| error.to_string())
            };
            let previews = try_join_all(
                projects
                    .iter()
                    .map(|project| page(ChatGroup::Project(project.id), PREVIEW)),
            )
            .await?;
            let project_chats = projects
                .iter()
                .map(|project| project.id)
                .zip(previews)
                .collect();
            let recent = page(ChatGroup::Unassigned, RECENT).await?;
            let owned = try_join_all(bots.iter().map(|bot| {
                let id = bot.id.clone();
                async move {
                    let chat_id = connection
                        .bot_thread(id.clone())
                        .await
                        .map_err(|error| error.to_string())?;
                    let Some(chat_id) = chat_id else {
                        return Ok::<_, String>(None);
                    };
                    Ok(Some((id, chat_id, words(chat_id).await?)))
                }
            }))
            .await?;
            let mut threads = HashMap::new();
            for (id, chat_id, preview) in owned.into_iter().flatten() {
                if let Some(chat) = chats.chats.iter().find(|chat| chat.id == chat_id) {
                    let chat = chat.clone();
                    threads.insert(id, Thread { chat, preview });
                }
            }
            let grouped: Vec<StoredChatSummary> =
                groups(&chats.chats).into_iter().cloned().collect();
            let said = try_join_all(grouped.iter().map(|chat| words(chat.id))).await?;
            let groups = grouped
                .into_iter()
                .zip(said)
                .map(|(chat, preview)| Thread { chat, preview })
                .collect();
            Ok::<_, String>(Listing {
                projects,
                chats,
                project_chats,
                recent,
                bots,
                threads,
                groups,
            })
        })
    }

    fn on_loaded(&mut self, result: Result<Listing, String>, cx: &mut Context<Self>) {
        self.placing = false;
        match result {
            Ok(listing) => {
                self.projects = listing.projects;
                self.live.update(cx, |live, cx| {
                    live.update_chats(
                        &self.machine,
                        &self.session.runtime_id,
                        &listing.chats.chats,
                        cx,
                    );
                });
                self.chats = listing.chats;
                self.project_chats = listing.project_chats;
                self.recent = listing.recent;
                self.bots = listing.bots;
                self.threads = listing.threads;
                self.groups = listing.groups;
                if self
                    .moved
                    .is_some_and(|(place, _)| place != Place::ProjectPage)
                {
                    self.reveal = self.moved.take();
                    self.placing = false;
                }
                self.loaded = true;
            }
            // A background miss leaves every last good list and preview on screen.
            Err(_) => {}
        }
        cx.notify();
    }

    /// Open a project's page and read every chat in it.
    fn browse(&mut self, project: i64, cx: &mut Context<Self>) {
        self.browsing = Some(project);
        self.browse_chats = None;
        self.read_project(project, cx);
        cx.notify();
    }

    fn read_project(&mut self, project: i64, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        let request = net::spawn(cx, async move {
            connection
                .chat_page(ChatPageRequest {
                    group: ChatGroup::Project(project),
                    query: String::new(),
                    after: None,
                    limit: PROJECT_PAGE,
                })
                .await
        });
        self._browse = Some(cx.spawn(async move |this, cx| {
            let Ok(chats) = request.await else { return };
            this.update(cx, |sidebar, cx| {
                if sidebar.browsing == Some(project) {
                    sidebar.browse_chats = Some(chats);
                    if sidebar
                        .moved
                        .is_some_and(|(place, _)| place == Place::ProjectPage)
                    {
                        sidebar.reveal = sidebar.moved.take();
                        sidebar.placing = false;
                    }
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    pub fn set_scheduled(&mut self, scheduled: bool, cx: &mut Context<Self>) {
        self.scheduled = scheduled;
        self.dashboard = false;
        cx.notify();
    }

    pub fn set_dashboard(&mut self, cx: &mut Context<Self>) {
        self.dashboard = true;
        self.scheduled = false;
        cx.notify();
    }

    pub fn set_selected(&mut self, chat_id: Option<i64>, cx: &mut Context<Self>) {
        self.dashboard = false;
        self.scheduled = false;
        self.selected = chat_id;
        cx.notify();
    }

    /// The saved title of a chat, for the tab strip and the top bar.
    pub fn title_of(&self, chat_id: i64) -> Option<String> {
        self.chats
            .chats
            .iter()
            .find(|chat| chat.id == chat_id)
            .map(|chat| chat.title.clone())
    }

    /// Bots belong to the runtime whose lists are currently shown.
    pub fn bots_on(&self, runtime: &str) -> Option<&[Bot]> {
        (self.session.runtime_id == runtime).then_some(self.bots.as_slice())
    }

    /// The looks of the bots in a chat, in order; empty for a plain chat.
    pub fn faces_of(&self, chat_id: i64) -> Vec<avatar::Look> {
        let Some(chat) = self.chats.chats.iter().find(|chat| chat.id == chat_id) else {
            return Vec::new();
        };
        chat.bot_ids
            .iter()
            .map(|id| {
                self.bots
                    .iter()
                    .find(|bot| &bot.id == id)
                    .map_or_else(|| avatar::Look::face(id.clone()), avatar::Look::of)
            })
            .collect()
    }

    fn set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        if self.mode != mode {
            self.mode = mode;
            // A view shows what is there now: bots or projects made elsewhere appear.
            self.reload(cx);
        }
        cx.notify();
    }

    /// A bot opens its thread. A bot with no thread yet opens a new chat. A reply that
    /// a later click, or another navigation from the sidebar, has overtaken is dropped.
    fn open_bot(&mut self, bot_id: String, cx: &mut Context<Self>) {
        self.bot_request += 1;
        let request_id = self.bot_request;
        let connection = self.session.connection.clone();
        let request = net::spawn(cx, async move {
            connection
                .bot_thread(bot_id)
                .await
                .map_err(|error| error.to_string())
        });
        cx.spawn(async move |this, cx| {
            if let Ok(thread) = request.await {
                this.update(cx, |sidebar, cx| {
                    if sidebar.bot_request != request_id {
                        return;
                    }
                    match thread {
                        Some(chat_id) => cx.emit(SidebarEvent::Open(chat_id)),
                        None => cx.emit(SidebarEvent::NewChat),
                    }
                })
                .ok();
            }
        })
        .detach();
    }

    fn open_chat(&mut self, chat_id: i64, cx: &mut Context<Self>) {
        self.bot_request += 1;
        cx.emit(SidebarEvent::Open(chat_id));
    }

    fn close_remove(&mut self, cx: &mut Context<Self>) {
        self.removing = None;
        cx.notify();
    }

    /// Remove the bot the dialog names. Its chats stay.
    fn remove_bot(&mut self, cx: &mut Context<Self>) {
        let Some(confirm) = self.removing.as_mut().filter(|confirm| !confirm.sending) else {
            return;
        };
        confirm.sending = true;
        let token = confirm.bot.clone();
        let id = token.to_string();
        let connection = self.session.connection.clone();
        net::run(
            cx,
            async move {
                connection
                    .delete_bot(id)
                    .await
                    .map_err(|error| error.to_string())
            },
            move |sidebar, result, cx| sidebar.finish_remove(&token, result, cx),
        );
    }

    fn finish_remove(
        &mut self,
        token: &Rc<str>,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(confirm) = self
            .removing
            .as_mut()
            .filter(|confirm| Rc::ptr_eq(&confirm.bot, token))
        {
            if result.is_ok() {
                self.close_remove(cx);
            } else {
                confirm.sending = false;
                confirm.error = Some("Couldn't remove the bot. Try again.");
                cx.notify();
            }
        }
        if result.is_ok() {
            self.reload(cx);
        }
    }

    /// New chat, Search with its shortcut, and Scheduled.
    fn nav(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(1.))
            .mb(px(14.))
            .child(
                nav_row("sidebar-new-chat", theme)
                    .text_color(theme.text)
                    .colored_child(
                        theme.secondary,
                        theme.secondary,
                        theme.secondary,
                        move |color| icons::icon(icons::SB_EDIT, px(16.), color).into_any_element(),
                    )
                    .child("New chat")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.bot_request += 1;
                        cx.emit(SidebarEvent::NewChat);
                    })),
            )
            .child(
                nav_row("sidebar-search", theme)
                    .colored_child(
                        theme.muted,
                        theme.secondary,
                        theme.secondary,
                        move |color| {
                            icons::icon(icons::SB_SEARCH, px(16.), color).into_any_element()
                        },
                    )
                    .child(div().flex_1().min_w_0().single_line().child("Search"))
                    .child(kbd(Command::Search.shortcut(), theme))
                    .on_click(
                        cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(SidebarEvent::Search)),
                    ),
            )
            .child({
                let active = self.scheduled;
                nav_row("sidebar-scheduled", theme)
                    .when(active, |row| row.bg(theme.hover).text_color(theme.text))
                    .colored_child(
                        if active { theme.secondary } else { theme.muted },
                        theme.secondary,
                        theme.secondary,
                        move |color| {
                            icons::icon(icons::SB_CALENDAR, px(16.), color).into_any_element()
                        },
                    )
                    .child("Scheduled")
                    .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                        cx.emit(if active {
                            SidebarEvent::Chat
                        } else {
                            SidebarEvent::Scheduled
                        })
                    }))
            })
    }

    /// The 38px track with the raised tab that slides under the chosen view.
    fn segments(
        &mut self,
        position: f32,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        if self.mode_focus.is_none() {
            let handles = std::array::from_fn(|_| cx.focus_handle().tab_index(0));
            for handle in &handles {
                self._subscriptions
                    .push(cx.on_focus_in(handle, window, |_, _, cx| cx.notify()));
                self._subscriptions
                    .push(cx.on_focus_out(handle, window, |_, _, _, cx| cx.notify()));
            }
            self.mode_focus = Some(handles);
        }
        let handles = self.mode_focus.as_ref().unwrap().clone();
        let segment = (CONTENT - 6.) / 3.;
        let mut track = div()
            .id("sidebar-segments")
            .relative()
            .flex_none()
            .h(px(38.))
            .mb(px(12.))
            .p(px(3.))
            .flex()
            .flex_row()
            .rounded(px(8.))
            .bg(theme.segment_track)
            .child(
                div()
                    .absolute()
                    .top(px(3.))
                    .bottom(px(3.))
                    .left(px(3. + segment * position))
                    .w(px(segment))
                    .rounded(px(RADIUS))
                    .bg(theme.segment_active)
                    .shadow(vec![
                        BoxShadow {
                            color: theme.line,
                            offset: point(px(0.), px(0.)),
                            blur_radius: px(0.),
                            spread_radius: px(1.),
                        },
                        BoxShadow {
                            color: hsla(0., 0., 0., 0.2),
                            offset: point(px(0.), px(1.)),
                            blur_radius: px(2.),
                            spread_radius: px(0.),
                        },
                    ]),
            );
        for (index, mode) in Mode::ALL.into_iter().enumerate() {
            let selected = mode == self.mode;
            let focus = handles[index].clone().tab_stop(selected);
            let focused = focus.is_focused(window);
            let lit = selected || focused || self.hovered_mode == Some(mode);
            let color = self.mode_colors[index].draw(
                if lit { theme.text } else { theme.secondary },
                theme.motion,
                window,
            );
            track = track.child(
                div()
                    .id(SharedString::from(format!("sidebar-tab-{}", mode.label())))
                    .track_focus(&focus)
                    .when(focused && !selected, |tab| tab.bg(theme.hover))
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(RADIUS))
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(color)
                    .cursor_pointer()
                    .on_hover(cx.listener(move |this, hovered, _, cx| {
                        if *hovered {
                            this.hovered_mode = Some(mode);
                        } else if this.hovered_mode == Some(mode) {
                            this.hovered_mode = None;
                        }
                        cx.notify();
                    }))
                    .child(mode.label())
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.set_mode(mode, cx);
                        this.mode_focus.as_ref().unwrap()[index].focus(window);
                    }))
                    .on_key_down(cx.listener(
                        move |this, event: &gpui::KeyDownEvent, window, cx| {
                            if event.is_held {
                                return;
                            }
                            if let Some(next) = mode.tab_key(&event.keystroke.key) {
                                cx.stop_propagation();
                                this.set_mode(next, cx);
                                this.mode_focus.as_ref().unwrap()[next.index() as usize]
                                    .focus(window);
                            }
                        },
                    )),
            );
        }
        track
    }

    /// One chat: a status glyph only while something is happening, the title, and in Recent
    /// chats and the Chats view a quiet time at the right.
    fn reorder_chat(&mut self, chat_id: i64, place: Place, down: bool, cx: &mut Context<Self>) {
        if self.placing {
            return;
        }
        let page = match place {
            Place::Chats => Some(&self.chats),
            Place::Recent => Some(&self.recent),
            Place::ProjectPage => self.browse_chats.as_ref(),
            Place::ProjectPreview => self
                .chats
                .chats
                .iter()
                .find(|chat| chat.id == chat_id)
                .and_then(|chat| chat.project_id)
                .and_then(|id| self.project_chats.get(&id)),
        };
        let Some(plan) = page.and_then(|page| move_plan(page, chat_id, down)) else {
            return;
        };
        self.placing = true;
        let connection = self.session.connection.clone();
        let request = net::spawn(cx, async move { connection.place_chat(plan).await });
        self._place = Some(cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |sidebar, cx| {
                if result.is_ok() {
                    sidebar.moved = Some((place, chat_id));
                    sidebar.reload(cx);
                } else {
                    // A rejected revision never changes the visible order.
                    sidebar.placing = false;
                }
            })
            .ok();
        }));
    }

    fn chat_row(
        &self,
        chat: &StoredChatSummary,
        place: Place,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let chat_id = chat.id;
        let selected = self.selected == Some(chat_id);
        let visible = match place {
            Place::Chats => self.mode == Mode::Chats,
            Place::ProjectPage => self.mode == Mode::Projects && self.browsing.is_some(),
            _ => self.mode == Mode::Projects && self.browsing.is_none(),
        };
        let focus = self.chat_focus[&(place, chat_id)].clone().tab_stop(visible);
        let clicked_focus = focus.clone();
        let reveal = self.reveal == Some((place, chat_id));
        let scroll = self.chat_scroll[match place {
            Place::Chats => 2,
            Place::ProjectPage => 1,
            _ => 0,
        }]
        .clone();
        let entity = cx.entity().downgrade();
        let when = place
            .timed()
            .then(|| relative_time(parse_timestamp(&chat.updated_at), self.now))
            .filter(|when| !when.is_empty());
        let status = self.live.read(cx).status(&self.session.runtime_id, chat_id);
        let glyph = status_glyph(status, theme, format!("{}-{chat_id}", place.key()));
        crate::motion::feedback(
            div().id(SharedString::from(format!(
                "sidebar-chat-{}-{chat_id}",
                place.key()
            ))),
            if selected {
                theme.selected
            } else {
                gpui::transparent_black()
            },
            if selected {
                theme.selected
            } else {
                theme.hover
            },
            if selected {
                theme.selected
            } else {
                theme.hover
            },
            theme.motion,
        )
        .timing(std::time::Duration::from_millis(140), |progress| {
            crate::motion::bezier(progress, 0., 0.58, 0., 1.)
        })
        .flex_none()
        .w_full()
        .h(px(ROW))
        .pl(px(if place.nested() { 30. } else { ROW_PAD }))
        .pr(px(4.))
        .flex()
        .flex_row()
        .items_center()
        .rounded(px(RADIUS))
        .text_size(px(TEXT))
        .font_weight(FontWeight(450.))
        .text_color(if selected {
            theme.text
        } else {
            theme.secondary
        })
        .hover(move |style| {
            if selected {
                style
            } else {
                style.text_color(theme.text)
            }
        })
        .cursor_pointer()
        .track_focus(&focus)
        .focus(move |style| {
            style
                .bg(theme.hover)
                .text_size(px(TEXT))
                .font_weight(FontWeight(450.))
                .text_color(theme.text)
        })
        .relative()
        .when(reveal, |row| {
            row.child(
                gpui::canvas(
                    move |bounds, window, cx| {
                        let viewport = scroll.bounds();
                        let delta = if bounds.top() < viewport.top() {
                            viewport.top() - bounds.top()
                        } else if bounds.bottom() > viewport.bottom() {
                            viewport.bottom() - bounds.bottom()
                        } else {
                            px(0.)
                        };
                        let mut offset = scroll.offset();
                        offset.y += delta;
                        scroll.set_offset(offset);
                        entity
                            .update(cx, |sidebar, cx| {
                                sidebar.reveal = None;
                                cx.notify();
                            })
                            .ok();
                        window.refresh();
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
        })
        .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
            if !visible || event.is_held {
                return;
            }
            let key = &event.keystroke;
            if key.modifiers.alt
                && !key.modifiers.control
                && !key.modifiers.platform
                && matches!(key.key.as_str(), "up" | "down")
            {
                cx.stop_propagation();
                this.reorder_chat(chat_id, place, key.key == "down", cx);
            } else if key.modifiers == gpui::Modifiers::default()
                && matches!(key.key.as_str(), "enter" | "space")
            {
                cx.stop_propagation();
                this.open_chat(chat_id, cx);
            }
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .pr(px(6.))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .single_line()
                        .child(display_title(&chat.title)),
                )
                .children(glyph)
                .children(when.map(|when| {
                    div()
                        .flex_none()
                        .font_family(theme.mono)
                        .text_size(px(12.))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(theme.muted)
                        .child(when)
                })),
        )
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            clicked_focus.focus(window);
            this.open_chat(chat_id, cx);
        }))
        .into_any_element()
    }

    /// One 60px bot or group row: the face slot, the name and when it last moved, then what it
    /// is doing or last said. A bot's row removes it on hover.
    #[allow(clippy::too_many_arguments)]
    fn bot_row(
        &self,
        id: SharedString,
        host: avatar::Host,
        face: AnyElement,
        name: String,
        thread: Option<&Thread>,
        status: RowStatus,
        running: bool,
        remove: Option<(String, String)>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = thread.is_some_and(|thread| self.selected == Some(thread.chat.id));
        let when = thread
            .map(|thread| relative_time(parse_timestamp(&thread.chat.updated_at), self.now))
            .filter(|when| !when.is_empty());
        let detail = bot_detail(thread, running);
        let glyph = status_glyph(status, theme, id.to_string());
        let group = SharedString::from(format!("{id}-row"));
        let target = thread.map(|thread| thread.chat.id);
        let bot_id = remove.as_ref().map(|(id, _)| id.clone());
        let mut row = div()
            .id(id.clone())
            .group(group.clone())
            .relative()
            .flex_none()
            .w_full()
            .h(px(60.))
            .mb(px(2.))
            .rounded(px(8.))
            .flex()
            .flex_row()
            .items_center()
            .when(selected, |row| row.bg(theme.selected))
            .when(!selected, |row| {
                row.hover(move |style| style.bg(theme.hover))
            })
            .child(host.layer())
            .child(
                div()
                    .id(SharedString::from(format!("{id}-open")))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pl(px(7.))
                    .pr(px(ROW_PAD))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(12.))
                    .cursor_pointer()
                    .child(face)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.))
                                    .min_w_0()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .single_line()
                                            .text_size(px(TEXT))
                                            .line_height(px(19.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.text)
                                            .child(name),
                                    )
                                    .children(glyph)
                                    .children(when.map(|when| {
                                        div()
                                            .flex_none()
                                            .text_size(px(12.))
                                            .text_color(theme.muted)
                                            .group_hover(group.clone(), |style| style.opacity(0.))
                                            .child(when)
                                    })),
                            )
                            .child(
                                div()
                                    .single_line()
                                    .text_size(px(13.))
                                    .line_height(px(18.))
                                    .text_color(theme.secondary)
                                    .child(detail),
                            ),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        match (&bot_id, target) {
                            (Some(bot), _) => this.open_bot(bot.clone(), cx),
                            (None, Some(chat)) => this.open_chat(chat, cx),
                            (None, None) => {}
                        }
                    })),
            );
        if let Some((bot, name)) = remove {
            let edit_bot = bot.clone();
            row = row.child(
                div()
                    .absolute()
                    .top(px(8.))
                    .right(px(6.))
                    .flex()
                    .flex_row()
                    .gap(px(0.))
                    .child(
                        crate::motion::feedback(
                            div().id(SharedString::from(format!("{id}-edit"))),
                            gpui::transparent_black(),
                            theme.hover,
                            theme.hover,
                            theme.motion,
                        )
                        .focus_hover()
                        .size(px(22.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .cursor_pointer()
                        .opacity(0.)
                        .focus(|style| style.opacity(1.))
                        .group_hover(group.clone(), |style| style.opacity(1.))
                        .colored_child(theme.muted, theme.text, theme.text, move |color| {
                            icons::icon(icons::SB_SETTINGS, px(14.), color).into_any_element()
                        })
                        .tooltip(|_, cx| {
                            cx.new(|_| crate::chat::transcript::CopyTooltip("Edit bot"))
                                .into()
                        })
                        .on_click(cx.listener(
                            move |_, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                cx.emit(SidebarEvent::EditBot(edit_bot.clone()));
                            },
                        )),
                    )
                    .child(
                        crate::motion::feedback(
                            div().id(SharedString::from(format!("{id}-remove"))),
                            gpui::transparent_black(),
                            theme.hover,
                            theme.hover,
                            theme.motion,
                        )
                        .size(px(22.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .focus_hover()
                        .group(SharedString::from(format!("{id}-remove")))
                        .rounded(px(4.))
                        .cursor_pointer()
                        .opacity(0.)
                        .focus(|style| style.opacity(1.))
                        .group_hover(group.clone(), |style| style.opacity(1.))
                        .colored_child(theme.muted, theme.text, theme.text, move |color| {
                            icons::icon(icons::SB_X, px(14.), color).into_any_element()
                        })
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.removing = Some(RemoveConfirmation {
                                    bot: Rc::from(bot.as_str()),
                                    name: name.clone(),
                                    sending: false,
                                    error: None,
                                });
                                cx.notify();
                            },
                        )),
                    ),
            );
        }
        row.into_any_element()
    }

    /// The Bots view: one row per bot, then the group chats with their faces together.
    fn bots_view(&self, theme: Theme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let live = self.live.read(cx);
        let mut rows: Vec<AnyElement> = Vec::new();
        if self.loaded && self.bots.is_empty() {
            rows.push(empty("No bots yet.".into(), theme));
        }
        let mut bots: Vec<_> = self
            .bots
            .iter()
            .map(|bot| {
                let thread = self.threads.get(&bot.id).cloned();
                let running = thread
                    .as_ref()
                    .is_some_and(|thread| live.running(&self.machine, thread.chat.id));
                let (status, attention) =
                    live.bot_status(&self.machine, &bot.id, thread.as_ref().map(|t| t.chat.id));
                (bot.clone(), thread, running, status, attention)
            })
            .collect();
        waiting_first(&mut bots, |(_, _, _, status, _)| *status);
        let groups: Vec<_> = self
            .groups
            .iter()
            .map(|thread| {
                let running = live.running(&self.machine, thread.chat.id);
                let status = live.status(&self.session.runtime_id, thread.chat.id);
                (thread.clone(), status, running)
            })
            .collect();
        for (bot, thread, running, status, attention) in bots {
            let id = SharedString::from(format!("sidebar-bot-{}", bot.id));
            let host = avatar::Host::new(SharedString::from(format!("{id}-gaze")), window, cx);
            let face = avatar::avatar("face", avatar::Look::of(&bot), 44., theme)
                .working(running)
                .attention(attention)
                .host(&host)
                .into_any_element();
            rows.push(self.bot_row(
                id,
                host,
                face,
                bot.name.clone(),
                thread.as_ref(),
                status,
                running,
                Some((bot.id.clone(), bot.name.clone())),
                theme,
                cx,
            ));
        }
        for (thread, status, running) in groups {
            let looks = self.faces_of(thread.chat.id);
            let id = SharedString::from(format!("sidebar-group-{}", thread.chat.id));
            let host = avatar::Host::new(SharedString::from(format!("{id}-gaze")), window, cx);
            let face = avatar::cluster(&looks, 44., theme, Some(&host));
            rows.push(self.bot_row(
                id,
                host,
                face,
                display_title(&thread.chat.title),
                Some(&thread),
                status,
                running,
                None,
                theme,
                cx,
            ));
        }
        rows.push(
            nav_row("sidebar-new-bot", theme)
                .focus_hover()
                .mt(px(4.))
                .text_color(theme.muted)
                .child(icon_slot(
                    "sidebar-new-bot",
                    icons::SB_PLUS,
                    16.,
                    theme.muted,
                    theme.secondary,
                ))
                .child("New bot")
                .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(SidebarEvent::NewBot)))
                .into_any_element(),
        );
        pane_scroll("sidebar-bots")
            .children(rows)
            .into_any_element()
    }

    /// The Projects view: each project with its two newest chats, Find a project, then the
    /// recent chats outside any project. An opened project replaces it with its own page.
    fn projects_view(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        if let Some(project) = self.browsing {
            return self.project_page(project, theme, cx);
        }
        let mut list = pane_scroll("sidebar-projects").track_scroll(&self.chat_scroll[0]);
        for project in &self.projects {
            let project_id = project.id;
            let mut branch = div().flex_none().mb(px(6.)).flex().flex_col().child(
                div()
                    .id(SharedString::from(format!("sidebar-project-{project_id}")))
                    .group(SharedString::from(format!("sidebar-project-{project_id}")))
                    .flex_none()
                    .h(px(ROW))
                    .pr(px(2.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .rounded(px(RADIUS))
                    .hover(move |style| style.bg(theme.hover))
                    .cursor_pointer()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .px(px(ROW_PAD))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .text_size(px(TEXT))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text)
                            .child(icons::icon(icons::SB_FOLDER, px(16.), theme.muted))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .single_line()
                                    .child(project.title.clone()),
                            ),
                    )
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.browse(project_id, cx)),
                    ),
            );
            let chats = self
                .project_chats
                .get(&project_id)
                .cloned()
                .unwrap_or_default();
            if !chats.chats.is_empty() {
                branch = branch.child(
                    chat_list().mt(px(1.)).mb(px(4.)).children(
                        chats
                            .chats
                            .iter()
                            .map(|chat| self.chat_row(chat, Place::ProjectPreview, theme, cx)),
                    ),
                );
            }
            list = list.child(branch);
        }
        for section in project_sections(!self.recent.chats.is_empty()) {
            match section {
                ProjectSection::New => {
                    list = list.child(
                        nav_row("sidebar-new-project", theme)
                            .focus_hover()
                            .text_color(theme.muted)
                            .child(icon_slot(
                                "sidebar-new-project",
                                icons::SB_PLUS,
                                16.,
                                theme.muted,
                                theme.secondary,
                            ))
                            .child("New project")
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                cx.emit(SidebarEvent::NewProject)
                            })),
                    );
                }
                ProjectSection::Find => {
                    list = list.child(
                        nav_row("sidebar-find-project", theme)
                            .focus_hover()
                            .text_color(theme.muted)
                            .child(icon_slot(
                                "sidebar-find-project",
                                icons::SB_SEARCH,
                                16.,
                                theme.muted,
                                theme.secondary,
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .single_line()
                                    .child("Find a project"),
                            )
                            .child(kbd(Command::Projects.shortcut(), theme))
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                cx.emit(SidebarEvent::FindProject)
                            })),
                    );
                }
                ProjectSection::Recent => {
                    list = list
                        .child(
                            div()
                                .flex_none()
                                .pt(px(18.))
                                .px(px(ROW_PAD))
                                .pb(px(6.))
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.muted)
                                .child("Recent chats"),
                        )
                        .child(
                            chat_list().children(
                                self.recent
                                    .chats
                                    .iter()
                                    .map(|chat| self.chat_row(chat, Place::Recent, theme, cx)),
                            ),
                        );
                }
            }
        }
        list.into_any_element()
    }

    /// An opened project: "← Projects / name", then every chat in it.
    fn project_page(&self, project: i64, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let name = self
            .projects
            .iter()
            .find(|candidate| candidate.id == project)
            .map(|project| project.title.clone())
            .unwrap_or_default();
        let mut list = pane_scroll("sidebar-project-page").track_scroll(&self.chat_scroll[1]);
        match &self.browse_chats {
            None => {}
            Some(chats) if chats.chats.is_empty() => {
                list = list.child(empty("No chats in this project yet.".into(), theme));
            }
            Some(chats) => {
                list = list.child(
                    chat_list().children(
                        chats
                            .chats
                            .iter()
                            .map(|chat| self.chat_row(chat, Place::ProjectPage, theme, cx)),
                    ),
                );
            }
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .h(px(34.))
                    .px(px(4.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.))
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.muted)
                    .child(
                        div()
                            .id("sidebar-back")
                            .group("sidebar-back")
                            .flex_none()
                            .h(px(26.))
                            .px(px(6.))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.))
                            .rounded(px(4.))
                            .text_color(theme.muted)
                            .hover(move |style| style.bg(theme.hover).text_color(theme.text))
                            .cursor_pointer()
                            .child(icon_slot(
                                "sidebar-back",
                                icons::SB_BACK,
                                12.,
                                theme.muted,
                                theme.text,
                            ))
                            .child("Projects")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.browsing = None;
                                this.browse_chats = None;
                                this._browse = None;
                                cx.notify();
                            })),
                    )
                    .child(div().flex_none().text_color(theme.line_strong).child("/"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .single_line()
                            .text_size(px(13.))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(theme.secondary)
                            .child(name),
                    ),
            )
            .child(list)
            .into_any_element()
    }

    /// The Chats view: every chat, newest first, with its time.
    fn chats_view(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut list = pane_scroll("sidebar-chats").track_scroll(&self.chat_scroll[2]);
        if self.loaded && self.chats.chats.is_empty() {
            list = list.child(empty("No chats yet.".into(), theme));
        }
        list.child(
            chat_list().children(
                self.chats
                    .chats
                    .iter()
                    .map(|chat| self.chat_row(chat, Place::Chats, theme, cx)),
            ),
        )
        .into_any_element()
    }

    /// The machine this window shows, with its menu; Dashboard with its count; Settings.
    fn footer(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let live = self.live.read(cx);
        let open = self.machine_menu;
        let label = live
            .machines()
            .iter()
            .find(|machine| machine.key == self.machine)
            .map(|machine| machine.label.clone())
            .unwrap_or_else(|| crate::live::machine_label(""));
        let offline = live.offline(&self.machine);
        let count = live.count();
        let lit = |on: bool| if on { theme.text } else { theme.secondary };
        let trigger = crate::motion::feedback(
            div().id("sidebar-machine"),
            if open {
                theme.hover
            } else {
                gpui::transparent_black()
            },
            theme.hover,
            theme.hover,
            theme.motion,
        )
        .foreground(lit(open), theme.text, theme.text)
        .group("sidebar-machine")
        .w_full()
        .h(px(ROW))
        .px(px(ROW_PAD))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.))
        .rounded(px(RADIUS))
        .text_size(px(TEXT))
        .cursor_pointer()
        .child(icons::icon(
            if self.machine.is_none() {
                icons::SB_LAPTOP
            } else {
                icons::SB_MONITOR
            },
            px(14.),
            theme.muted,
        ))
        .child(div().flex_1().min_w_0().single_line().child(label))
        .when(offline, |button| {
            button.child(
                div()
                    .flex_none()
                    .size(px(6.))
                    .rounded_full()
                    .bg(theme.warning),
            )
        })
        .child(icons::icon(icons::SB_UPDOWN, px(12.), theme.muted))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.machine_menu = !this.machine_menu;
            if this.machine_menu {
                this.live.update(cx, |live, cx| live.refresh_machines(cx));
            }
            cx.notify();
        }));
        let menu = open.then(|| self.machine_menu_surface(theme, cx));
        let dismiss = cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| {
            this.machine_menu = false;
            cx.notify();
        });
        div()
            .flex_none()
            .pt(px(8.))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.))
            .child(
                // The mock's machine button keeps a 2px margin from the base footer rule.
                div()
                    .flex_1()
                    .min_w_0()
                    .ml(px(2.))
                    .flex()
                    .flex_col()
                    .child(dropdown::floating(
                        trigger,
                        menu,
                        dropdown::Placement::Above { end: false },
                        px(4.),
                        dismiss,
                    )),
            )
            .child(
                tool_button(
                    "sidebar-dashboard",
                    icons::SB_DASHBOARD,
                    self.dashboard,
                    theme,
                )
                .children(count.map(|count| needs_count(count, theme)))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    cx.emit(if this.dashboard {
                        SidebarEvent::Chat
                    } else {
                        SidebarEvent::Dashboard
                    })
                })),
            )
            .child(
                tool_button("sidebar-settings", icons::SB_SETTINGS, false, theme).on_click(
                    cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(SidebarEvent::Settings)),
                ),
            )
    }

    /// Every machine, the one shown checked; then Add machine and Usage & quota.
    /// Background reachability reads never add a status label.
    fn machine_menu_surface(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let live = self.live.read(cx);
        // Footer wide, from the footer's own left edge (the trigger sits 2px in).
        let mut menu = dropdown::surface(theme).w(px(CONTENT)).ml(px(-2.));
        let machines: Vec<(MachineKey, String)> = live
            .machines()
            .iter()
            .map(|machine| (machine.key.clone(), machine.label.clone()))
            .collect();
        for (index, (key, label)) in machines.into_iter().enumerate() {
            let current = key == self.machine;
            let icon = if key.is_none() {
                icons::SB_LAPTOP
            } else {
                icons::SB_MONITOR
            };
            let mut row = dropdown::row(SharedString::from(format!("machine-{index}")), theme)
                .child(dropdown::row_icon(icon, theme))
                .child(dropdown::label(label, None, theme));
            row = if current {
                row.child(dropdown::row_check(theme))
            } else {
                row
            };
            menu = menu.child(
                row.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.machine_menu = false;
                    cx.emit(SidebarEvent::Machine(key.clone()));
                    cx.notify();
                })),
            );
        }
        menu.child(dropdown::separator(theme))
            .child(
                dropdown::row("machine-add", theme)
                    .child(dropdown::row_icon(icons::SB_PLUS, theme))
                    .child("Add machine")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.machine_menu = false;
                        cx.emit(SidebarEvent::Machines);
                        cx.notify();
                    })),
            )
            .child(
                dropdown::row("machine-usage", theme)
                    .child(dropdown::row_icon(icons::SB_USAGE, theme))
                    .child("Usage & quota")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.machine_menu = false;
                        cx.emit(SidebarEvent::Usage);
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    /// "Remove {name}?": its chats stay, it stops answering.
    fn remove_dialog(
        &self,
        confirm: &RemoveConfirmation,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .text_size(px(13.))
            .text_color(theme.secondary)
            .child("Its chats stay. It stops answering.");
        if let Some(error) = confirm.error {
            body = body.child(div().text_color(theme.danger).child(error));
        }
        let footer = div()
            .flex()
            .flex_row()
            .justify_end()
            .gap(px(8.))
            .child(
                outline_button("sidebar-remove-cancel", "Cancel", theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close_remove(cx))),
            )
            .child(
                primary_button("sidebar-remove-confirm", "Remove", theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.remove_bot(cx))),
            );
        crate::settings::modal::render(
            &format!("Remove {}?", confirm.name),
            body,
            footer,
            theme,
            window,
            cx,
            Self::close_remove,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProjectSection {
    New,
    Find,
    Recent,
}

fn project_sections(recent: bool) -> impl Iterator<Item = ProjectSection> {
    [ProjectSection::New, ProjectSection::Find]
        .into_iter()
        .chain(recent.then_some(ProjectSection::Recent))
}

/// A 36px sidebar row: 10px in, a 16px icon, 14.5px text at 450; the hover pill lights it.
fn nav_row(id: &'static str, theme: Theme) -> crate::motion::Feedback {
    crate::motion::feedback(
        div().id(id),
        gpui::transparent_black(),
        theme.hover,
        theme.hover,
        theme.motion,
    )
    .foreground(theme.secondary, theme.text, theme.text)
    .group(id)
    .flex_none()
    .w_full()
    .h(px(ROW))
    .px(px(ROW_PAD))
    .flex()
    .flex_row()
    .items_center()
    .gap(px(10.))
    .rounded(px(RADIUS))
    .text_size(px(TEXT))
    .font_weight(FontWeight(450.))
    .cursor_pointer()
}

/// An icon that takes another colour while its row, the `group`, is hovered.
fn icon_slot(
    group: &str,
    path: &'static str,
    size: f32,
    color: gpui::Hsla,
    hover: gpui::Hsla,
) -> impl IntoElement {
    gpui::svg()
        .path(path)
        .flex_none()
        .size(px(size))
        .text_color(color)
        .group_hover(SharedString::from(group.to_owned()), move |style| {
            style.text_color(hover)
        })
}

/// A shortcut at the row's end, in the quiet mono face. The label before it takes the room
/// between, as the mock's `margin-left: auto`.
fn kbd(keys: &'static str, theme: Theme) -> impl IntoElement {
    div()
        .flex_none()
        .font_family(theme.mono)
        .text_size(px(10.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.muted)
        .child(keys)
}

/// A pane's scrolling column: 2px in at the sides, 8px of room at the end.
fn pane_scroll(id: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .px(px(2.))
        .pb(px(8.))
}

fn chat_list() -> gpui::Div {
    div().flex_none().flex().flex_col().gap(px(1.))
}

/// A quiet line where a list has nothing to show.
fn empty(text: String, theme: Theme) -> AnyElement {
    div()
        .flex_none()
        .py(px(8.))
        .px(px(ROW_PAD))
        .text_size(px(13.))
        .text_color(theme.muted)
        .child(text)
        .into_any_element()
}

/// The 36px square buttons beside the machine row: muted, lit on hover or while active.
fn tool_button(
    id: &'static str,
    path: &'static str,
    active: bool,
    theme: Theme,
) -> crate::motion::Feedback {
    crate::motion::feedback(
        div().id(id),
        if active {
            theme.hover
        } else {
            gpui::transparent_black()
        },
        theme.hover,
        theme.hover,
        theme.motion,
    )
    .group(id)
    .relative()
    .flex_none()
    .size(px(ROW))
    .flex()
    .items_center()
    .justify_center()
    .rounded(px(RADIUS))
    .cursor_pointer()
    .colored_child(
        if active { theme.text } else { theme.muted },
        theme.text,
        theme.text,
        move |color| icons::icon(path, px(14.), color).into_any_element(),
    )
}

/// How many things need you, a small pill on Dashboard's corner with a ring of the sidebar's
/// colour around it.
fn needs_count(count: u32, theme: Theme) -> impl IntoElement {
    div()
        .absolute()
        .top(px(-3.))
        .right(px(-4.))
        .min_w(px(15.))
        .h(px(15.))
        .px(px(4.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .bg(crate::motion::mix(theme.chrome, theme.text, 0.16))
        .shadow(vec![BoxShadow {
            color: theme.chrome,
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(2.),
        }])
        .text_size(px(9.5))
        .line_height(px(15.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.text)
        .child(count.to_string())
}

/// The mock's status glyphs in a 14px box: the turning ring while running, a small square
/// when a run failed, a dot when something waits on you.
pub(crate) fn status_glyph(status: RowStatus, theme: Theme, key: String) -> Option<AnyElement> {
    let mark = match status {
        RowStatus::Idle => return None,
        RowStatus::Working => crate::workspace::status_running(theme, &key),
        RowStatus::Limited => icons::icon(icons::CLOCK, px(12.), theme.muted).into_any_element(),
        RowStatus::Failed => div()
            .size(px(6.))
            .rounded(px(1.))
            .bg(theme.danger)
            .into_any_element(),
        RowStatus::Ask => div()
            .size(px(6.))
            .rounded_full()
            .bg(theme.warning)
            .into_any_element(),
        RowStatus::Question => div()
            .size(px(8.))
            .rounded_full()
            .border_2()
            .border_color(theme.purple)
            .into_any_element(),
        RowStatus::Done => div()
            .size(px(5.))
            .rounded_full()
            .bg(theme.accent)
            .into_any_element(),
    };
    Some(
        div()
            .id(SharedString::from(format!("status-{key}")))
            .flex_none()
            .size(px(14.))
            .flex()
            .items_center()
            .justify_center()
            .child(mark)
            .tooltip(move |_, cx| {
                cx.new(|_| crate::chat::transcript::CopyTooltip(status.label()))
                    .into()
            })
            .into_any_element(),
    )
}

impl Render for Sidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.chat_focus
            .retain(|(_, id), _| self.chats.chats.iter().any(|chat| chat.id == *id));
        for chat in self
            .chats
            .chats
            .iter()
            .chain(&self.recent.chats)
            .chain(self.project_chats.values().flat_map(|page| &page.chats))
            .chain(self.browse_chats.iter().flat_map(|page| &page.chats))
        {
            for place in [
                Place::ProjectPreview,
                Place::ProjectPage,
                Place::Recent,
                Place::Chats,
            ] {
                self.chat_focus
                    .entry((place, chat.id))
                    .or_insert_with(|| cx.focus_handle().tab_index(0));
            }
        }
        let theme = Theme::for_appearance(window.appearance());
        let position = self
            .mode_slide
            .draw(self.mode.index(), theme.motion, window);
        // The panes slide in a viewport 2px wider on each side, so a row's pill never clips.
        let pane = CONTENT + 4.;
        let panes = [
            self.bots_view(theme, window, cx),
            self.projects_view(theme, cx),
            self.chats_view(theme, cx),
        ];
        let track = div()
            .relative()
            .left(px(-pane * position))
            .w(px(pane * 3.))
            .h_full()
            .flex()
            .flex_row()
            .children(panes.map(|body| {
                div()
                    .w(px(pane))
                    .h_full()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(body)
            }));
        let segments = self.segments(position, theme, window, cx);
        let project_dialog = self.project_dialog(theme, window, cx);
        let dialog = self
            .removing
            .as_ref()
            .map(|confirm| self.remove_dialog(confirm, theme, window, cx));
        div()
            .w(px(SIDEBAR_WIDTH))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(theme.chrome)
            .pt(px(4.))
            .pr(px(PAD_RIGHT))
            .pb(px(8.))
            .pl(px(PAD_LEFT))
            .font_family(theme.sans)
            .child(self.nav(theme, cx))
            .child(segments)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .mx(px(-2.))
                    .overflow_hidden()
                    .child(track),
            )
            .child(self.footer(theme, cx))
            .children(dialog)
            .children(project_dialog)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_contracts::conversations::sessions::StoredMessage;

    #[gpui::test]
    fn failed_refresh_keeps_lists_and_previews_until_a_success(cx: &mut gpui::TestAppContext) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        cx.update(|cx| cx.set_global(net::Runtime(runtime.handle().clone())));
        let session = Session {
            connection: kanto_client::http::HttpConnection::new("http://127.0.0.1:9", "test")
                .unwrap()
                .into(),
            runtime_id: "test".into(),
        };
        let live = cx.new(|cx| Live::new(session.clone(), cx));
        let sidebar = cx.new(|cx| Sidebar::new(session, live, cx));
        sidebar.update(cx, |sidebar, cx| {
            let page = ChatPage {
                chats: vec![chat(1, "", &["bot"])],
                ..Default::default()
            };
            let thread = Thread {
                chat: page.chats[0].clone(),
                preview: "Last words".into(),
            };
            let listing = Listing {
                projects: vec![StoredProject {
                    id: 1,
                    title: "Project".into(),
                    location: None,
                }],
                bots: vec![serde_json::from_value(serde_json::json!({
                    "id": "bot", "name": "Bot", "icon": "", "instructions": "",
                    "agent_id": "", "provider": "", "model": "",
                    "thinking_variant": "", "created_at": 0
                }))
                .unwrap()],
                chats: page.clone(),
                project_chats: HashMap::from([(1, page.clone())]),
                recent: page,
                threads: HashMap::from([("bot".into(), thread.clone())]),
                groups: vec![thread],
            };
            sidebar.on_loaded(Err("missed read".into()), cx);
            assert!(!sidebar.loaded);
            sidebar.on_loaded(Ok(listing.clone()), cx);
            sidebar.selected = Some(1);
            sidebar.on_loaded(Err("missed preview".into()), cx);
            assert_eq!(sidebar.projects, listing.projects);
            assert_eq!(sidebar.bots, listing.bots);
            assert_eq!(sidebar.chats, listing.chats);
            assert_eq!(sidebar.project_chats, listing.project_chats);
            assert_eq!(sidebar.recent, listing.recent);
            assert_eq!(sidebar.threads["bot"].preview, "Last words");
            assert_eq!(sidebar.groups[0].preview, "Last words");
            assert_eq!(sidebar.selected, Some(1));
            sidebar.on_loaded(Ok(Listing::default()), cx);
            assert!(sidebar.projects.is_empty() && sidebar.bots.is_empty());
            assert!(sidebar.chats.chats.is_empty() && sidebar.project_chats.is_empty());
            assert!(sidebar.recent.chats.is_empty());
            assert!(sidebar.threads.is_empty() && sidebar.groups.is_empty());
            assert!(sidebar.loaded);
        });
    }

    #[gpui::test]
    fn rejected_removal_keeps_the_bot_and_chats(cx: &mut gpui::TestAppContext) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        cx.update(|cx| cx.set_global(net::Runtime(runtime.handle().clone())));
        let session = Session {
            connection: kanto_client::http::HttpConnection::new("http://127.0.0.1:9", "test")
                .unwrap()
                .into(),
            runtime_id: "test".into(),
        };
        let live = cx.new(|cx| Live::new(session.clone(), cx));
        let sidebar = cx.new(|cx| Sidebar::new(session, live, cx));
        sidebar.update(cx, |sidebar, cx| {
            let bot: Bot = serde_json::from_value(serde_json::json!({
                "id": "bot", "name": "Bot", "icon": "", "instructions": "",
                "agent_id": "", "provider": "", "model": "",
                "thinking_variant": "", "created_at": 0
            }))
            .unwrap();
            let saved = chat(1, "", &["bot"]);
            sidebar.bots.push(bot.clone());
            sidebar.chats.chats.push(saved.clone());
            let token: Rc<str> = Rc::from(bot.id.as_str());
            sidebar.removing = Some(RemoveConfirmation {
                bot: token.clone(),
                name: bot.name.clone(),
                sending: true,
                error: None,
            });
            sidebar.finish_remove(&token, Err("distinctive raw delete rejection".into()), cx);
            assert_eq!(sidebar.bots, [bot]);
            assert_eq!(sidebar.chats.chats, [saved]);
            let confirm = sidebar.removing.as_ref().unwrap();
            assert_eq!(confirm.error, Some("Couldn't remove the bot. Try again."));
            assert!(!confirm.sending);
            sidebar.close_remove(cx);
            sidebar.finish_remove(&token, Err("distinctive late rejection".into()), cx);
            assert!(sidebar.removing.is_none());
        });
    }

    #[test]
    fn sidebar_tab_keys_clamp_and_jump_to_the_ends() {
        assert_eq!(Mode::Chats.tab_key("right"), Some(Mode::Chats));
        assert_eq!(Mode::Bots.tab_key("left"), Some(Mode::Bots));
        assert_eq!(Mode::Projects.tab_key("home"), Some(Mode::Bots));
        assert_eq!(Mode::Projects.tab_key("end"), Some(Mode::Chats));
        assert_eq!(Mode::Bots.tab_key("right"), Some(Mode::Projects));
        assert_eq!(Mode::Chats.tab_key("left"), Some(Mode::Projects));
        assert_eq!(Mode::Projects.tab_key("enter"), Some(Mode::Projects));
        assert_eq!(Mode::Projects.tab_key("space"), Some(Mode::Projects));
    }

    #[test]
    fn chat_move_uses_the_visible_neighbour_and_revision() {
        let page = ChatPage {
            chats: vec![chat(1, "", &[]), chat(2, "", &[]), chat(3, "", &[])],
            revision: 7,
            next: None,
        };
        assert_eq!(
            move_plan(&page, 2, false),
            Some(ChatPlacement {
                chat_id: 2,
                anchor_id: 1,
                after: false,
                revision: 7
            })
        );
        assert_eq!(
            move_plan(&page, 2, true),
            Some(ChatPlacement {
                chat_id: 2,
                anchor_id: 3,
                after: true,
                revision: 7
            })
        );
        assert_eq!(move_plan(&page, 1, false), None);
        assert_eq!(move_plan(&page, 3, true), None);
    }

    #[test]
    fn project_actions_precede_recent_chats() {
        assert_eq!(
            project_sections(true).collect::<Vec<_>>(),
            [
                ProjectSection::New,
                ProjectSection::Find,
                ProjectSection::Recent
            ]
        );
    }

    #[test]
    fn create_project_needs_both_fields_and_an_idle_request() {
        assert!(!project::can_create(" ", "/project", false));
        assert!(!project::can_create("Project", " ", false));
        assert!(!project::can_create("Project", "/project", true));
        assert!(project::can_create("Project", "/project", false));
    }

    fn entry(role: &str, content: &str) -> TranscriptEntry {
        TranscriptEntry {
            message: StoredMessage {
                steered: false,
                attachments: Vec::new(),
                id: 1,
                chat_id: 1,
                role: role.into(),
                content: content.into(),
                tool_name: None,
                tool_title: None,
                tool_target: None,
                tool_success: None,
                tool_presentation_json: None,
                provider_payload_json: None,
                bot_id: None,
            },
            content_chars: content.chars().count() as u64,
            tool_call_id: None,
            presentation_deferred: false,
            usage_limit: None,
            failed_run: None,
        }
    }

    fn chat(id: i64, at: &str, bots: &[&str]) -> StoredChatSummary {
        StoredChatSummary {
            id,
            title: format!("Chat {id}"),
            updated_at: at.into(),
            seen_through: None,
            last_message_id: None,
            project_id: None,
            bot_ids: bots.iter().map(|bot| (*bot).into()).collect(),
            limited: false,
            resets_at: None,
            stop: None,
        }
    }

    #[test]
    fn sidebar_bot_row_shows_the_last_thing_said_on_one_line() {
        let entries = [
            entry("user", "Check the **tests**"),
            entry(
                "assistant",
                "## Done\n\nThree checks   now run `before` anything.",
            ),
            entry("tool", "ls -la"),
            entry("assistant", "  "),
        ];
        assert_eq!(
            last_words(&entries),
            "Done Three checks now run before anything."
        );
        assert_eq!(last_words(&entries[2..]), "");
    }

    #[test]
    fn sidebar_bot_detail_says_working_then_last_words_then_none() {
        let thread = Thread {
            chat: chat(1, "2026-11-14 10:00:00", &["a"]),
            preview: "Done.".into(),
        };
        assert_eq!(bot_detail(Some(&thread), true), "Working…");
        assert_eq!(bot_detail(Some(&thread), false), "Done.");
        let silent = Thread {
            preview: String::new(),
            ..thread
        };
        assert_eq!(bot_detail(Some(&silent), false), "No chats yet");
        assert_eq!(bot_detail(None, false), "No chats yet");
    }

    #[test]
    fn sidebar_groups_are_chats_with_several_bots_newest_first() {
        let chats = [
            chat(1, "2026-11-14 10:00:00", &["a", "b"]),
            chat(2, "2026-11-14 11:00:00", &["a"]),
            chat(3, "2026-11-14 12:00:00", &["b", "c", "a"]),
            chat(4, "2026-11-14 13:00:00", &[]),
        ];
        let ids: Vec<i64> = groups(&chats).iter().map(|chat| chat.id).collect();
        assert_eq!(ids, [3, 1]);
    }

    #[test]
    fn sidebar_project_rows_show_no_time() {
        assert!(!Place::ProjectPreview.timed());
        assert!(!Place::ProjectPage.timed());
        assert!(Place::Recent.timed());
        assert!(Place::Chats.timed());
        assert!(Place::ProjectPreview.nested());
        assert!(!Place::Recent.nested());
    }

    #[test]
    fn sidebar_untitled_chats_get_a_placeholder() {
        assert_eq!(display_title("  "), "Untitled chat");
        assert_eq!(display_title("Plan"), "Plan");
    }
}

//! The signed-in workspace: one title row with the sidebar toggle and the tabs of chats and
//! editors, then the sidebar and the inset content panel with the open tab. The tabs are the side
//! panel's floating rounded tabs (Brave's): they can be pinned, and a right click opens their menu.

use crate::theme::px;
use kanto_frontend_shared::editor::link::EditorLink;

use crate::{
    call::{CallEvent, CallSheet},
    chat::{ChatEvent, ChatView},
    composer::attachments::{SavedFiles, SavedFilesEvent},
    dashboard::{Dashboard, DashboardEvent},
    editor::{
        tabs::{editor_placement, Placement},
        EditorTab,
    },
    icons,
    live::{
        BackgroundChanged, ChatLifecycleEvent, InactiveRunEvent, Live, LiveEvent, MachineKey,
        PairedMachines, SavedFilesChanged, WorkersEvent,
    },
    navigation::{self, Command, Palette, PaletteEvent},
    search::{Search, SearchEvent},
    session::Session,
    settings::{
        catalog::Page,
        hooks::PendingHookTests,
        schedules::{ScheduleEvent, SchedulesPage},
        setup::{Setup, SetupEvent},
        PendingUpdate, Settings, SettingsEvent, TestMessages,
    },
    sidebar::{Sidebar, SidebarEvent},
    theme::{Theme, RADIUS, RADIUS_PANEL, RAIL, ROW},
};
use gpui::{
    div, prelude::*, transparent_black, AnimationExt, AnyElement, ClickEvent, Context, Entity,
    FocusHandle, FontWeight, IntoElement, KeyDownEvent, Render, SharedString, Subscription, Window,
};
use kanto_client::connection::ClientError;
use kanto_frontend_shared::commands::shortcut_bindings::{Resolution, ShortcutSequence};
use kanto_frontend_shared::commands::shortcuts::{ShortcutAction as Action, ShortcutContext};
use std::collections::{BTreeMap, HashMap};

mod tab_drag;
#[cfg(test)]
mod tests;

/// The title row's height, the web's `.titlebar`.
const TITLE_ROW: f32 = 47.;
/// The brand's width over a collapsed sidebar: the mark and the toggle.
const COLLAPSED_BRAND: f32 = 96.;
/// A tab's width range: 220px each, all shrinking together to a readable 120px when crowded;
/// past that the row scrolls sideways.
const TAB_MIN: f32 = 120.;
const TAB_MAX: f32 = 220.;
/// A pinned tab is its icon alone.
const TAB_PINNED: f32 = 40.;
/// A tab's height, centred in the title row.
const TAB_HEIGHT: f32 = 33.;
/// A tab's corners: it floats on the chrome, with no feet into the panel.
const TAB_RADIUS: f32 = 8.;
/// How much of a title that doesn't fit fades out at its end.
const TAB_FADE: f32 = 18.;
/// The scrolling row's edges fade over this much where tabs are hidden, and a tab scrolled into
/// view stops this far inside them.
const TAB_EDGE: f32 = 24.;
/// Room around the scrolling row's tabs, inside its clip, so the selected tab's shadow shows.
const TAB_ROW_ROOM: (f32, f32) = (2., 4.);
/// The tab menu's width and its rows' height, the side panel's tab menu.
const TAB_MENU_WIDTH: f32 = 240.;
const TAB_MENU_ROW: f32 = 30.;
/// A tab grows open and shrinks away, the web's `tabMotion`.
const TAB_OPEN: std::time::Duration = std::time::Duration::from_millis(220);
const TAB_CLOSE: std::time::Duration = std::time::Duration::from_millis(180);
/// The gap between the inset content panel and the window's edges.
pub(crate) const PANEL_MARGIN: f32 = 8.;

/// The chrome shows between independent panels. Keep the shadow close to the
/// edge so it never reads as a divider running across the title bar.
pub(crate) fn panel(theme: Theme) -> gpui::Div {
    div()
        .rounded(px(RADIUS_PANEL))
        .bg(theme.bg)
        .border_1()
        .border_color(theme.line)
        .shadow(vec![gpui::BoxShadow {
            color: gpui::hsla(0., 0., 0., if theme.bg.l < 0.5 { 0.3 } else { 0.08 }),
            offset: gpui::point(px(0.), px(2.)),
            blur_radius: px(4.),
            spread_radius: px(0.),
        }])
}

/// One open workspace tab.
enum OpenTab {
    Chat(ChatTab),
    Editor(EditorEntry),
    Dashboard {
        view: Entity<Dashboard>,
        _events: Subscription,
    },
    /// One machine's Scheduled page. Hidden or closed, it keeps its unconfirmed Run now
    /// requests.
    Scheduled {
        machine: MachineKey,
        view: Entity<SchedulesPage>,
        _events: Subscription,
    },
}

/// One open chat. `chat_id` is `None` until the chat's first message is sent.
struct ChatTab {
    session: Session,
    chat_id: Option<i64>,
    view: Entity<ChatView>,
    _subscription: Subscription,
    /// Saved title from this chat's machine, retained when the sidebar changes machines.
    title: Option<String>,
}

/// One project's editor. A link to the project shows this tab again.
struct EditorEntry {
    session: Session,
    project: String,
    view: Entity<EditorTab>,
}

/// A closed tab still shrinking away in the title row.
struct ClosingTab {
    key: gpui::EntityId,
    /// Where it stood among the open tabs.
    index: usize,
    title: String,
    width: gpui::Pixels,
    active: bool,
}

/// Bringing the active tab into view in the scrolling row: asked for when a tab is selected or
/// opened, then a short glide, then one last check once the opening tab has its full width. Only
/// a reveal in progress costs a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
enum TabReveal {
    Asked,
    Gliding {
        from: f32,
        started: std::time::Instant,
    },
    Settling,
}

/// The row's scroll offset (0 or less) that shows `tab` at least `TAB_EDGE` inside `row`'s edges,
/// from `offset`, never past either end of the row (`max` is how far it can scroll). Both bounds
/// are as drawn at `offset`.
fn reveal_offset(
    row: gpui::Bounds<gpui::Pixels>,
    tab: gpui::Bounds<gpui::Pixels>,
    offset: f32,
    max: f32,
) -> f32 {
    let (left, right) = (
        f32::from(row.left()) + TAB_EDGE,
        f32::from(row.right()) - TAB_EDGE,
    );
    let target = if f32::from(tab.left()) < left {
        offset + left - f32::from(tab.left())
    } else if f32::from(tab.right()) > right {
        offset - (f32::from(tab.right()) - right)
    } else {
        offset
    };
    target.clamp(-max.max(0.), 0.)
}

/// The selected tab's Brave-level contrast and the unselected titles' ink: the mock's
/// `--tab-active`, `--tab-active-ring`, `--tab-active-shadow` and `--tab-idle-text` ("Selected-tab
/// contrast"). They live with the tabs because `theme.rs` parses its tokens from the palette
/// sheets, which this change doesn't own. The side panel's tabs take the same values, so the two can
/// move into the theme together.
#[derive(Clone)]
pub(crate) struct TabInk {
    /// The selected tab's fill.
    pub(crate) fill: gpui::Hsla,
    /// The 1px ring just inside its edge.
    pub(crate) ring: gpui::Hsla,
    pub(crate) shadow: gpui::BoxShadow,
    /// An unselected tab's title.
    pub(crate) idle_text: gpui::Hsla,
}

pub(crate) fn tab_ink(theme: Theme) -> TabInk {
    let shadow = |y: f32, blur: f32, alpha: f32| gpui::BoxShadow {
        color: gpui::hsla(0., 0., 0., alpha),
        offset: gpui::point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
    };
    if theme.bg.l < 0.5 {
        TabInk {
            fill: gpui::rgb(0x333336).into(),
            ring: gpui::hsla(0., 0., 1., 0.18),
            shadow: shadow(1., 2., 0.35),
            idle_text: gpui::rgb(0x8f8f93).into(),
        }
    } else {
        TabInk {
            fill: gpui::rgb(0xffffff).into(),
            ring: gpui::hsla(0., 0., 0., 0.16),
            shadow: shadow(1., 3., 0.14),
            idle_text: gpui::rgb(0x6a6a6a).into(),
        }
    }
}

/// What a row of the tab menu does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TabAction {
    NewTabRight,
    Duplicate,
    Pin,
    Unpin,
    Close,
    CloseOthers,
    CloseRight,
    Reopen,
}

impl TabAction {
    fn label(self) -> &'static str {
        match self {
            Self::NewTabRight => "New tab to the right",
            Self::Duplicate => "Duplicate",
            Self::Pin => "Pin",
            Self::Unpin => "Unpin",
            Self::Close => "Close",
            Self::CloseOthers => "Close other tabs",
            Self::CloseRight => "Close tabs to the right",
            Self::Reopen => "Reopen closed tab",
        }
    }

    /// A hairline goes above Duplicate and above Close.
    fn starts_group(self) -> bool {
        matches!(self, Self::Duplicate | Self::Close)
    }
}

/// The tab menu, open on one tab at a point of the window. `highlight` is the row the arrow keys
/// are on; a menu opened with the mouse has none until an arrow key is pressed.
struct TabMenu {
    key: gpui::EntityId,
    at: gpui::Point<gpui::Pixels>,
    highlight: Option<usize>,
}

/// A closed tab Reopen closed tab can bring back. A kept tab waits in `Workspace::closed`; the
/// Dashboard keeps nothing, so it opens again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClosedTab {
    Kept(gpui::EntityId),
    Dashboard { pinned: bool },
}

/// The context-menu key, or Shift+F10, opens the tab menu as a right click does.
pub(crate) fn opens_tab_menu(keystroke: &gpui::Keystroke) -> bool {
    let modifiers = keystroke.modifiers;
    match keystroke.key.as_str() {
        "menu" => !modifiers.modified(),
        "f10" => modifiers.shift && !modifiers.control && !modifiers.alt && !modifiers.platform,
        _ => false,
    }
}

/// Where the tab at `index` stands after the tab at `from` moves to `to`.
fn moved_index(index: usize, from: usize, to: usize) -> usize {
    if index == from {
        to
    } else if from < index && index <= to {
        index - 1
    } else if to <= index && index < from {
        index + 1
    } else {
        index
    }
}

impl OpenTab {
    /// The tab's identity, kept while it moves or reopens.
    fn key(&self) -> gpui::EntityId {
        match self {
            Self::Chat(tab) => tab.view.entity_id(),
            Self::Editor(entry) => entry.view.entity_id(),
            Self::Dashboard { view, .. } => view.entity_id(),
            Self::Scheduled { view, .. } => view.entity_id(),
        }
    }

    fn chat(&self) -> Option<&ChatTab> {
        match self {
            Self::Chat(tab) => Some(tab),
            Self::Editor(_) | Self::Dashboard { .. } | Self::Scheduled { .. } => None,
        }
    }

    fn chat_mut(&mut self) -> Option<&mut ChatTab> {
        match self {
            Self::Chat(tab) => Some(tab),
            Self::Editor(_) | Self::Dashboard { .. } | Self::Scheduled { .. } => None,
        }
    }

    /// The Scheduled page of `machine`, when this is its tab.
    fn schedules_of(&self, machine: &MachineKey) -> Option<&Entity<SchedulesPage>> {
        match self {
            Self::Scheduled {
                machine: key, view, ..
            } if key == machine => Some(view),
            _ => None,
        }
    }

    /// Whether this is the chat tab for `chat_id`, where `None` is a chat not sent yet.
    fn shows_chat(&self, session: &Session, chat_id: Option<i64>) -> bool {
        self.chat()
            .is_some_and(|tab| tab.session.same_machine(session) && tab.chat_id == chat_id)
    }
}

pub struct Workspace {
    /// The machine the sidebar shows, where new chats start.
    session: Session,
    /// This computer, which the Dashboard reads every machine from.
    local: Session,
    /// Bumped on each machine switch, so a slower answer for an older choice is dropped.
    switching: u64,
    sidebar: Entity<Sidebar>,
    tabs: Vec<OpenTab>,
    /// Closed tabs, kept with their views: a closed chat keeps its draft and any send in
    /// flight, and opening it again shows them as they were. A closed editor keeps its files.
    closed: Vec<OpenTab>,
    /// What Reopen closed tab brings back, the last closed on top, with where each stood.
    reopen: Vec<(ClosedTab, usize)>,
    /// The pinned tabs, by key. They stand together at the start of the strip, and a closed
    /// one is pinned again when it comes back.
    pinned: std::collections::HashSet<gpui::EntityId>,
    tab_menu: Option<TabMenu>,
    tab_menu_focus: FocusHandle,
    /// The active tab still being brought into view in the scrolling row.
    tab_reveal: Option<TabReveal>,
    active: usize,
    tab_scroll: gpui::ScrollHandle,
    /// A tab pressed or dragged with the pointer (workspace/tab_drag.rs), whether the click its
    /// release ends in is swallowed, and its settle.
    tab_drag: Option<tab_drag::TabDrag>,
    tab_swallow: bool,
    _tab_drag_end: Option<gpui::Task<()>>,
    /// The tabs drawn last frame, so a new or reopened tab grows open. `None` before the first
    /// frame: the tabs a window starts with are already open.
    drawn_tabs: Option<std::collections::HashSet<gpui::EntityId>>,
    opening_tabs: std::collections::HashSet<gpui::EntityId>,
    closing_tabs: Vec<ClosingTab>,
    /// Each tab's bounds from the last frame, so a closing tab shrinks from its own width and
    /// the keyboard's tab menu opens under its tab.
    tab_bounds:
        std::rc::Rc<std::cell::RefCell<HashMap<gpui::EntityId, gpui::Bounds<gpui::Pixels>>>>,
    sidebar_open: bool,
    sidebar_slide: crate::motion::Slide,
    focus: FocusHandle,
    sidebar_focus: FocusHandle,
    palette: Option<(Entity<Palette>, Subscription)>,
    pending_command: Option<Command>,
    leader: bool,
    shortcut_sequence: ShortcutSequence,
    leader_focus: Option<FocusHandle>,
    /// The key of the last key-down the workspace used as a shortcut. Its key-up stops at the
    /// workspace: GPUI clicks a focused element on an unmodified Space or Enter key-up, and
    /// Ctrl let go before Space turns the leader's Space into a click on the focused row.
    swallow_key_up: Option<String>,
    search: Option<(Entity<Search>, Subscription)>,
    call: Option<(Entity<CallSheet>, Subscription)>,
    /// Setup over the whole window, until it is finished or skipped.
    setup: Option<(Entity<Setup>, Subscription)>,
    saved_files: Option<(Entity<SavedFiles>, Subscription)>,
    settings: Option<(Entity<Settings>, Subscription)>,
    settings_machine: MachineKey,
    /// Keep each machine's forms and in-flight saves when Settings is hidden.
    retained_settings: HashMap<MachineKey, (Entity<Settings>, Subscription)>,
    /// Replaced on each choice and dropped when the initiating view is left.
    settings_switch: Option<gpui::Task<()>>,
    pending_updates: HashMap<String, PendingUpdate>,
    hook_tests: BTreeMap<(String, String), Entity<PendingHookTests>>,
    visible_transcript: Option<Entity<ChatView>>,
    /// The one-line toast, drawn above everything.
    toast: Entity<crate::toast::Toast>,
    /// Takes focus back when the focused element leaves the window. Made on the first render,
    /// which is the first time the workspace has its window.
    focus_lost: Option<Subscription>,
    /// Sees every key before GPUI routes it, so a key sent while focus is on nothing still
    /// reaches the surface on top. Made with `focus_lost`.
    key_backstop: Option<Subscription>,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    pub(crate) fn new(
        local: Session,
        session: Session,
        paired_machines: PairedMachines,
        last_chat: Option<i64>,
        cx: &mut Context<Self>,
    ) -> Self {
        let live = cx.new(|cx| Live::new(local.clone(), paired_machines, cx));
        let sidebar = cx.new(|cx| {
            let mut sidebar = Sidebar::new(local.clone(), live.clone(), cx);
            if session.machine.is_some() {
                sidebar.set_machine(session.clone(), cx);
            }
            sidebar
        });
        let workers = cx.subscribe(&live, |this: &mut Self, live, event: &WorkersEvent, cx| {
            for tab in this.tabs.iter().filter_map(OpenTab::chat) {
                if live.read(cx).key_for(&tab.session) == Some(&event.0)
                    && tab.session.runtime_id == event.1
                {
                    if let Some(owner) = event.2 {
                        tab.view
                            .update(cx, |chat, cx| chat.workers_changed(owner, cx));
                    } else {
                        tab.view
                            .update(cx, |chat, cx| chat.refresh_subagent_bar(cx));
                    }
                }
            }
        });
        let subscriptions = vec![
            cx.subscribe(
                &live,
                |this: &mut Self, live, event: &BackgroundChanged, cx| {
                    for tab in this.tabs.iter().filter_map(OpenTab::chat) {
                        if live.read(cx).key_for(&tab.session) == Some(&event.0)
                            && tab.session.runtime_id == event.1
                        {
                            tab.view
                                .update(cx, |chat, cx| chat.background_changed(event.2, cx));
                        }
                    }
                },
            ),
            cx.observe(&live, |this, live, cx| {
                this.drop_unpaired_settings(live.read(cx));
                cx.notify();
            }),
            cx.subscribe(&live, |this: &mut Self, live, event: &LiveEvent, cx| {
                let (machine, reconnected) = match event {
                    LiveEvent::Lists(machine) | LiveEvent::Work(machine) => (machine, false),
                    LiveEvent::Reconnected(machine) => (machine, true),
                };
                for tab in this.tabs.iter().filter_map(OpenTab::chat) {
                    if live.read(cx).key_for(&tab.session) != Some(machine) {
                        continue;
                    }
                    let running = tab
                        .view
                        .read(cx)
                        .current_chat_id()
                        .is_some_and(|chat| live.read(cx).running(machine, chat));
                    tab.view.update(cx, |chat, cx| {
                        if running {
                            chat.limit_successor_announced(cx);
                        }
                        if reconnected {
                            chat.machine_reconnected(cx);
                        } else {
                            chat.reconcile_chat(cx);
                        }
                    });
                }
            }),
            cx.subscribe(
                &live,
                |this: &mut Self, _, event: &SavedFilesChanged, cx| {
                    if let Some((files, _)) = &this.saved_files {
                        files.update(cx, |files, cx| files.refresh(&event.0, cx));
                    }
                },
            ),
            cx.observe(&sidebar, |this, _, cx| this.remember_tab_titles(cx)),
            cx.subscribe(
                &live,
                |this: &mut Self, live, event: &ChatLifecycleEvent, cx| {
                    for tab in this.tabs.iter().filter_map(OpenTab::chat) {
                        if live.read(cx).key_for(&tab.session) == Some(&event.0)
                            && tab.session.runtime_id == event.1
                            && tab.chat_id.is_some()
                        {
                            tab.view
                                .update(cx, |chat, cx| chat.limit_successor_announced(cx));
                        }
                    }
                },
            ),
            cx.subscribe(
                &live,
                |this: &mut Self, live, event: &InactiveRunEvent, cx| {
                    for tab in this.tabs.iter().filter_map(OpenTab::chat) {
                        if live.read(cx).key_for(&tab.session) == Some(&event.machine)
                            && tab.session.runtime_id == event.runtime
                            && tab.chat_id == Some(event.chat_id)
                        {
                            tab.view
                                .update(cx, |chat, cx| chat.limit_run_changed(&event.run_id, cx));
                        }
                    }
                },
            ),
            cx.subscribe(
                &sidebar,
                |this: &mut Self, _sidebar, event: &SidebarEvent, cx| match event {
                    SidebarEvent::Open(chat_id) => this.open_chat(*chat_id, cx),
                    SidebarEvent::NewChat => this.new_chat(cx),
                    SidebarEvent::NewChatInProject(id) => {
                        this.push_tab(None, cx);
                        if let Some(tab) = this.tabs[this.active].chat() {
                            tab.view.update(cx, |view, cx| {
                                view.start_in_project(
                                    kanto_contracts::projects::ProjectTarget::Saved(*id),
                                    cx,
                                )
                            });
                        }
                    }
                    SidebarEvent::OpenProject(target) => {
                        this.open_added_project(target.clone(), cx)
                    }
                    SidebarEvent::NewChatWithBot(bot) => {
                        this.push_tab(None, cx);
                        if let Some(tab) = this.tabs[this.active].chat() {
                            let bot = bot.clone();
                            tab.view.update(cx, |view, cx| view.start_with_bot(bot, cx));
                        }
                    }
                    SidebarEvent::NewBot => this.open_session_settings(
                        this.session.machine.clone(),
                        Some(Page::Bots),
                        Settings::new_bot,
                        cx,
                    ),
                    SidebarEvent::EditBot(id) => {
                        let id = id.clone();
                        this.open_session_settings(
                            this.session.machine.clone(),
                            Some(Page::Bots),
                            move |settings, cx| settings.edit_bot(id, cx),
                            cx,
                        );
                    }
                    SidebarEvent::Search => this.open_search(cx),
                    SidebarEvent::NewProject => {
                        this.sidebar
                            .update(cx, |sidebar, cx| sidebar.new_project(cx));
                    }
                    SidebarEvent::Settings => this.open_settings(cx),
                    SidebarEvent::Dashboard => this.open_dashboard(cx),
                    SidebarEvent::Chat => this.select_tab(this.active, cx),
                    SidebarEvent::Scheduled => this.open_scheduled(cx),
                    SidebarEvent::Usage => this.open_settings_page(Page::Usage, cx),
                    SidebarEvent::Machines => this.open_settings_page(Page::Machines, cx),
                    SidebarEvent::Machine(machine) => this.switch_machine(machine.clone(), cx),
                },
            ),
        ];
        let mut workspace = Self {
            local,
            session,
            switching: 0,
            sidebar,
            tabs: Vec::new(),
            closed: Vec::new(),
            reopen: Vec::new(),
            pinned: Default::default(),
            tab_menu: None,
            tab_menu_focus: cx.focus_handle(),
            tab_reveal: None,
            active: 0,
            tab_scroll: gpui::ScrollHandle::new(),
            tab_drag: None,
            tab_swallow: false,
            _tab_drag_end: None,
            drawn_tabs: None,
            opening_tabs: Default::default(),
            closing_tabs: Vec::new(),
            tab_bounds: Default::default(),
            sidebar_open: true,
            sidebar_slide: crate::motion::Slide::with_duration(true, crate::motion::SIDEBAR),
            focus: cx.focus_handle(),
            sidebar_focus: cx.focus_handle(),
            palette: None,
            pending_command: None,
            leader: false,
            shortcut_sequence: ShortcutSequence::default(),
            leader_focus: None,
            swallow_key_up: None,
            search: None,
            call: None,
            setup: None,
            saved_files: None,
            settings: None,
            settings_machine: None,
            retained_settings: HashMap::new(),
            settings_switch: None,
            pending_updates: HashMap::new(),
            hook_tests: BTreeMap::new(),
            visible_transcript: None,
            toast: crate::toast::install(cx),
            focus_lost: None,
            key_backstop: None,
            _subscriptions: subscriptions.into_iter().chain([workers]).collect(),
        };
        use crate::settings::prefs::OpenWith;
        match crate::settings::prefs::current().open_with {
            OpenWith::LastChat => workspace.push_tab(last_chat, cx),
            OpenWith::NewChat => workspace.push_tab(None, cx),
            OpenWith::Dashboard => {
                workspace.push_tab(None, cx);
                workspace.open_dashboard(cx);
            }
        }
        workspace
    }

    /// Add a tab for `chat_id` (or a new chat) at the end, and make it active.
    fn push_tab(&mut self, chat_id: Option<i64>, cx: &mut Context<Self>) {
        self.push_session_tab(self.session.clone(), chat_id, cx);
    }

    /// A chat with messages keeps its project: another project picked in its composer opens a
    /// new chat there, on the same machine. Default is a plain new chat (Chat).
    fn new_chat_in(
        &mut self,
        session: Session,
        target: kanto_contracts::projects::ProjectTarget,
        cx: &mut Context<Self>,
    ) {
        self.push_session_tab(session, None, cx);
        if target == kanto_contracts::projects::ProjectTarget::Default {
            return;
        }
        if let Some(tab) = self.tabs[self.active].chat() {
            tab.view
                .update(cx, |view, cx| view.start_in_project(target, cx));
        }
    }

    /// Add project's pick opens in the shown chat while it is empty, otherwise in a new chat.
    fn open_added_project(
        &mut self,
        target: kanto_contracts::projects::ProjectTarget,
        cx: &mut Context<Self>,
    ) {
        let blank = self.tabs[self.active]
            .chat()
            .is_some_and(|tab| tab.view.read(cx).is_blank());
        if !blank {
            self.push_tab(None, cx);
        }
        if let Some(tab) = self.tabs[self.active].chat() {
            tab.view
                .update(cx, |view, cx| view.start_in_project(target, cx));
        }
    }

    fn push_session_tab(&mut self, session: Session, chat_id: Option<i64>, cx: &mut Context<Self>) {
        self.dismiss_menus(cx);
        self.leave_scheduled(cx);
        let live = self.sidebar.read(cx).live();
        let view = cx.new(|cx| {
            let mut view = ChatView::new(session.clone(), cx);
            view.enable_subagent_bar(cx);
            view.watch_live(live, cx);
            view
        });
        let subscription =
            cx.subscribe(
                &view,
                |this: &mut Self, view, event: &ChatEvent, cx| match event {
                    ChatEvent::Created(chat_id, title) => {
                        this.chat_created(view.entity_id(), *chat_id, title, cx)
                    }
                    ChatEvent::PoolsAndModels => {
                        this.open_settings_on(this.chat_session(&view), Page::Models, cx);
                    }
                    ChatEvent::SignIn {
                        provider_id,
                        account_id,
                    } => {
                        let (provider_id, account_id) = (provider_id.clone(), account_id.clone());
                        this.open_session_settings(
                            this.chat_session(&view).machine.clone(),
                            Some(Page::Providers),
                            move |settings, cx| settings.sign_in_again(provider_id, account_id, cx),
                            cx,
                        );
                    }
                    ChatEvent::SavedFiles(chat_id) => this.open_saved_files(view, *chat_id, cx),
                    ChatEvent::Call => this.open_call(cx),
                    ChatEvent::Forked(chat_id) => {
                        this.open_machine_chat(this.chat_session(&view), *chat_id, cx)
                    }
                    ChatEvent::OpenEditor(link) => {
                        this.open_editor(this.chat_session(&view), link.clone(), cx)
                    }
                    ChatEvent::EditBot(id) => {
                        let id = id.clone();
                        this.open_session_settings(
                            this.chat_session(&view).machine.clone(),
                            Some(Page::Bots),
                            move |settings, cx| settings.edit_bot(id, cx),
                            cx,
                        );
                    }
                    ChatEvent::Place(event) => {
                        this.open_place(this.chat_session(&view), event.clone(), cx)
                    }
                    ChatEvent::NewChatIn(target) => {
                        this.new_chat_in(this.chat_session(&view), target.clone(), cx)
                    }
                    // The sidebar's Add project dialog; its pick opens in the shown chat while
                    // it is empty, otherwise in a new chat.
                    ChatEvent::AddProject => this
                        .sidebar
                        .update(cx, |sidebar, cx| sidebar.new_project(cx)),
                    ChatEvent::BrowserSettings => {
                        this.open_settings_on(this.chat_session(&view), Page::Browser, cx)
                    }
                },
            );
        match chat_id {
            Some(chat_id) => view.update(cx, |view, cx| view.open(chat_id, cx)),
            None => view.update(cx, |view, cx| view.start_new(cx)),
        }
        self.tabs.push(OpenTab::Chat(ChatTab {
            session,
            title: None,
            chat_id,
            view,
            _subscription: subscription,
        }));
        crate::motion::note_switch();
        self.active = self.tabs.len() - 1;
        self.tab_reveal = Some(TabReveal::Asked);
        self.sync_sidebar(cx);
        cx.notify();
    }

    /// A chat's first message created it: its tab now names it, and the list shows it.
    fn chat_created(
        &mut self,
        view: gpui::EntityId,
        chat_id: i64,
        title: &str,
        cx: &mut Context<Self>,
    ) {
        // Only a tab still without a chat takes it. A view that moved on keeps its chat.
        if let Some(closed) = self
            .closed
            .iter_mut()
            .filter_map(OpenTab::chat_mut)
            .find(|tab| tab.view.entity_id() == view && tab.chat_id.is_none())
        {
            closed.chat_id = Some(chat_id);
            closed.title = Some(title.to_owned());
        }
        if let Some(index) = self.tabs.iter().position(|tab| {
            tab.chat()
                .is_some_and(|tab| tab.view.entity_id() == view && tab.chat_id.is_none())
        }) {
            if let Some(tab) = self.tabs[index].chat_mut() {
                tab.chat_id = Some(chat_id);
                tab.title = Some(title.to_owned());
            }
            self.sync_sidebar(cx);
        }
        self.sidebar.update(cx, |sidebar, cx| sidebar.reload(cx));
        cx.notify();
    }

    /// Closes the open composer menus of every chat. Leaving a view closes its menus, so one never
    /// stays open over the view that replaces it.
    fn dismiss_menus(&mut self, cx: &mut Context<Self>) {
        self.settings_switch = None;
        self.tab_menu = None;
        self.cancel_leader();
        if let Some(OpenTab::Dashboard { view, .. }) = self.tabs.get(self.active) {
            view.update(cx, |dashboard, _| dashboard.cancel_open());
        }
        for tab in self.tabs.iter().chain(self.closed.iter()) {
            if let Some(tab) = tab.chat() {
                tab.view.update(cx, |chat, cx| chat.dismiss_menus(cx));
            }
        }
    }

    /// Show a chat: its open tab if there is one, otherwise a new tab for it.
    fn open_chat(&mut self, chat_id: i64, cx: &mut Context<Self>) {
        self.open_machine_chat(self.session.clone(), chat_id, cx);
    }

    /// A row of a chat panel's bot place: its chat, its schedule on Scheduled, or its project.
    fn open_place(
        &mut self,
        session: Session,
        event: crate::settings::bot_place::PlaceEvent,
        cx: &mut Context<Self>,
    ) {
        use crate::settings::bot_place::PlaceEvent;
        match event {
            PlaceEvent::OpenChat(chat_id) => self.open_machine_chat(session, chat_id, cx),
            PlaceEvent::OpenSchedule(id) => self.open_scheduled_on(session, Some(&id), cx),
            PlaceEvent::OpenProject(folder) => self.open_session_settings(
                session.machine.clone(),
                Some(Page::Projects),
                move |settings, cx| settings.open_project(folder, cx),
                cx,
            ),
        }
    }

    fn open_machine_chat(&mut self, session: Session, chat_id: i64, cx: &mut Context<Self>) {
        self.dismiss_menus(cx);
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.shows_chat(&session, Some(chat_id)))
        {
            self.select_tab(index, cx);
            // A tab showing one of this chat's subagents is this chat's tab: opening it shows the chat.
            if let Some(tab) = self.tabs[index].chat() {
                tab.view.update(cx, |view, cx| view.show_main(cx));
            }
        } else {
            if let Some(index) = self
                .closed
                .iter()
                .position(|tab| tab.shows_chat(&session, Some(chat_id)))
            {
                let tab = self.closed.remove(index);
                let index = self.reinsert(tab);
                self.select_tab(index, cx);
            } else {
                self.push_session_tab(session, Some(chat_id), cx);
            }
        }
    }

    /// Prefer an existing draft to an empty placeholder.
    fn new_chat(&mut self, cx: &mut Context<Self>) {
        // A new chat started with a bot stays that bot's; a plain new chat doesn't reuse it.
        let unsent = |tab: &OpenTab| {
            tab.shows_chat(&self.session, None)
                && tab
                    .chat()
                    .is_none_or(|tab| tab.view.read(cx).pending_bot().is_none())
        };
        let with_draft = |tab: &OpenTab| {
            unsent(tab)
                && tab
                    .chat()
                    .is_some_and(|tab| tab.view.read(cx).has_unsent_work(cx))
        };
        // A new chat starts in the project you are in; the empty chat offers to start without one.
        let current_project = self
            .tabs
            .get(self.active)
            .and_then(OpenTab::chat)
            .and_then(|tab| tab.view.read(cx).project_id());
        if let Some(index) = self.tabs.iter().position(with_draft) {
            self.select_tab(index, cx);
            return;
        } else if let Some(index) = self.closed.iter().rposition(with_draft) {
            let tab = self.closed.remove(index);
            let index = self.reinsert(tab);
            self.select_tab(index, cx);
            return;
        } else if let Some(index) = self.tabs.iter().position(unsent) {
            self.select_tab(index, cx);
        } else {
            self.push_tab(None, cx);
        }
        // An untouched new chat follows you into the project; one you wrote in keeps its own.
        if let (Some(project), Some(tab)) = (current_project, self.tabs[self.active].chat()) {
            tab.view.update(cx, |view, cx| {
                if view.project_id().is_none() {
                    view.start_in_project(
                        kanto_contracts::projects::ProjectTarget::Saved(project),
                        cx,
                    );
                }
            });
        }
    }

    /// A link to a project's editor. The editor showing the project is focused, a closed one comes
    /// back, and otherwise a new editor tab opens. The link's file opens in that editor.
    fn open_editor(&mut self, session: Session, link: EditorLink, cx: &mut Context<Self>) {
        self.dismiss_menus(cx);
        let project = |tab: &OpenTab| match tab {
            OpenTab::Editor(entry) if entry.session.same_machine(&session) => {
                Some(entry.project.clone())
            }
            _ => None,
        };
        let open_names: Vec<_> = self.tabs.iter().map(project).collect();
        let closed_names: Vec<_> = self.closed.iter().map(project).collect();
        let open: Vec<_> = open_names.iter().map(|p| p.as_deref()).collect();
        let closed: Vec<_> = closed_names.iter().map(|p| p.as_deref()).collect();
        let index = match editor_placement(&open, &closed, &link.project) {
            Placement::Focus(index) => index,
            Placement::Restore(index) => {
                let tab = self.closed.remove(index);
                self.reinsert(tab)
            }
            Placement::Add => {
                self.push_editor_tab(session, link.project.clone(), cx);
                self.tabs.len() - 1
            }
        };
        if let (Some(path), Some(OpenTab::Editor(entry))) = (link.path, self.tabs.get(index)) {
            entry.view.update(cx, |tab, cx| tab.open_path(path, cx));
        }
        self.select_tab(index, cx);
    }

    /// Add an editor tab for `project` at the end. The caller selects it.
    fn push_editor_tab(&mut self, session: Session, project: String, cx: &mut Context<Self>) {
        let view = cx.new(|cx| EditorTab::new(session.clone(), project.clone(), cx));
        self.tabs.push(OpenTab::Editor(EditorEntry {
            session,
            project,
            view,
        }));
    }

    fn select_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if index != self.active {
            crate::motion::note_switch();
        }
        self.leave_scheduled(cx);
        self.dismiss_menus(cx);
        self.active = index;
        self.tab_reveal = Some(TabReveal::Asked);
        self.sync_sidebar(cx);
        cx.notify();
    }

    /// Drops the tab dragged from `from` onto the tab at `to`. The same tab stays active. Pinned
    /// tabs stay at the start: a pinned tab moves among them, any other after them.
    fn move_tab(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        if from >= self.tabs.len() || to >= self.tabs.len() {
            return;
        }
        let pinned = self.pinned_count();
        let to = if from < pinned {
            to.min(pinned - 1)
        } else {
            to.max(pinned)
        };
        if from == to {
            return;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = moved_index(self.active, from, to);
        self.tab_reveal = Some(TabReveal::Asked);
        cx.notify();
    }

    /// How many tabs at the start of the strip are pinned.
    fn pinned_count(&self) -> usize {
        self.tabs
            .iter()
            .take_while(|tab| self.pinned.contains(&tab.key()))
            .count()
    }

    fn tab_index(&self, key: gpui::EntityId) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.key() == key)
    }

    /// Puts `tab` at `index`, keeping the active tab the same one. The caller selects it.
    fn insert_tab(&mut self, index: usize, tab: OpenTab) {
        self.tabs.insert(index, tab);
        if index <= self.active && self.tabs.len() > 1 {
            self.active += 1;
        }
    }

    /// Where a closed tab goes back in: as near `index` as the pinned tabs at the start allow.
    fn reinsert_index(&self, key: gpui::EntityId, index: usize) -> usize {
        let pinned = self.pinned_count();
        if self.pinned.contains(&key) {
            index.min(pinned)
        } else {
            index.clamp(pinned, self.tabs.len())
        }
    }

    /// A closed tab opened again from elsewhere (the sidebar, a link): a pinned one at the end of
    /// the pinned tabs, any other at the end. Returns its index; the caller selects it.
    fn reinsert(&mut self, tab: OpenTab) -> usize {
        let index = self.reinsert_index(tab.key(), self.tabs.len());
        self.insert_tab(index, tab);
        index
    }

    /// Pins the tab at `index` (it goes to the end of the pinned tabs) or unpins it (it goes just
    /// after them).
    fn toggle_pin(&mut self, index: usize, cx: &mut Context<Self>) {
        let active = self.tabs[self.active].key();
        let tab = self.tabs.remove(index);
        let key = tab.key();
        if !self.pinned.remove(&key) {
            self.pinned.insert(key);
        }
        let at = self.pinned_count();
        self.tabs.insert(at, tab);
        self.active = self.tab_index(active).unwrap_or(at);
        self.tab_reveal = Some(TabReveal::Asked);
        cx.notify();
    }

    /// A new chat in a tab just after the tab at `index` (after the pinned tabs).
    fn new_tab_right(&mut self, index: usize, cx: &mut Context<Self>) {
        let after = self.tabs[index].key();
        self.push_tab(None, cx);
        let to = self.tab_index(after).map_or(self.active, |index| index + 1);
        self.move_tab(self.active, to, cx);
    }

    /// A second tab on the chat at `index`, right after it. A chat not sent yet has nothing to
    /// show twice.
    fn duplicate_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some((session, chat_id, title)) = self.tabs[index]
            .chat()
            .and_then(|tab| Some((tab.session.clone(), tab.chat_id?, tab.title.clone())))
        else {
            return;
        };
        self.push_session_tab(session, Some(chat_id), cx);
        if let Some(tab) = self.tabs[self.active].chat_mut() {
            tab.title = title;
        }
        self.move_tab(self.active, index + 1, cx);
    }

    /// Closes the unpinned tabs other than the one at `index`, or only those after it, and shows
    /// it.
    fn close_other_tabs(&mut self, index: usize, right_only: bool, cx: &mut Context<Self>) {
        self.select_tab(index, cx);
        let doomed: Vec<_> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(at, tab)| {
                *at != index && !self.pinned.contains(&tab.key()) && (!right_only || *at > index)
            })
            .map(|(_, tab)| tab.key())
            .collect();
        for key in doomed {
            if let Some(at) = self.tab_index(key) {
                self.close_tab(at, cx);
            }
        }
    }

    /// Whether Reopen closed tab has something to bring back.
    fn can_reopen(&self) -> bool {
        self.reopen
            .iter()
            .any(|(closed, _)| self.reopenable(*closed))
    }

    /// A kept tab still closed, or a Dashboard while none is open.
    fn reopenable(&self, closed: ClosedTab) -> bool {
        match closed {
            ClosedTab::Kept(key) => self.closed.iter().any(|tab| tab.key() == key),
            ClosedTab::Dashboard { .. } => !self
                .tabs
                .iter()
                .any(|tab| matches!(tab, OpenTab::Dashboard { .. })),
        }
    }

    /// Brings back the last closed tab that can come back, where it stood, and shows it.
    fn reopen_closed_tab(&mut self, cx: &mut Context<Self>) {
        while let Some((closed, index)) = self.reopen.pop() {
            if !self.reopenable(closed) {
                continue;
            }
            match closed {
                ClosedTab::Kept(key) => {
                    let Some(found) = self.closed.iter().position(|tab| tab.key() == key) else {
                        continue;
                    };
                    let tab = self.closed.remove(found);
                    let index = self.reinsert_index(key, index);
                    self.insert_tab(index, tab);
                    self.select_tab(index, cx);
                    if let OpenTab::Scheduled { view, .. } = &self.tabs[index] {
                        view.update(cx, |page, cx| page.reload(cx));
                    }
                }
                ClosedTab::Dashboard { pinned } => {
                    self.open_dashboard(cx);
                    let key = self.tabs[self.active].key();
                    if pinned {
                        self.pinned.insert(key);
                    }
                    let to = self.reinsert_index(key, index).min(self.tabs.len() - 1);
                    self.move_tab(self.active, to, cx);
                }
            }
            return;
        }
    }

    /// The tab menu's rows for the tab at `index`, each with whether it can run.
    fn tab_menu_rows(&self, index: usize) -> Vec<(TabAction, bool)> {
        let unpinned = |at: usize, tab: &OpenTab| at != index && !self.pinned.contains(&tab.key());
        let duplicable = self.tabs[index]
            .chat()
            .is_some_and(|tab| tab.chat_id.is_some());
        let pin = if self.pinned.contains(&self.tabs[index].key()) {
            TabAction::Unpin
        } else {
            TabAction::Pin
        };
        let others = self
            .tabs
            .iter()
            .enumerate()
            .any(|(at, tab)| unpinned(at, tab));
        let right = self
            .tabs
            .iter()
            .enumerate()
            .any(|(at, tab)| at > index && unpinned(at, tab));
        vec![
            (TabAction::NewTabRight, true),
            (TabAction::Duplicate, duplicable),
            (pin, true),
            (TabAction::Close, true),
            (TabAction::CloseOthers, others),
            (TabAction::CloseRight, right),
            (TabAction::Reopen, self.can_reopen()),
        ]
    }

    /// Opens the tab menu on the tab at `index`: at the pointer for a right click, under the tab
    /// with its first row lit for the keyboard.
    fn open_tab_menu(
        &mut self,
        index: usize,
        at: Option<gpui::Point<gpui::Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_menus(cx);
        let key = self.tabs[index].key();
        let from_keys = at.is_none();
        let at = at.unwrap_or_else(|| {
            let bounds = self.tab_bounds.borrow().get(&key).copied();
            bounds.map_or(gpui::point(px(0.), px(TITLE_ROW)), |bounds| {
                gpui::point(bounds.left(), bounds.bottom() + px(4.))
            })
        });
        let highlight = from_keys
            .then(|| self.tab_menu_rows(index).iter().position(|(_, on)| *on))
            .flatten();
        self.tab_menu = Some(TabMenu { key, at, highlight });
        window.focus(&self.tab_menu_focus);
        cx.notify();
    }

    fn close_tab_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab_menu.take().is_some() {
            window.focus(&self.focus);
            cx.notify();
        }
    }

    /// Runs a row of the tab menu on the tab it was opened on.
    fn choose_tab_action(
        &mut self,
        key: gpui::EntityId,
        action: TabAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_tab_menu(window, cx);
        let Some(index) = self.tab_index(key) else {
            return;
        };
        match action {
            TabAction::NewTabRight => self.new_tab_right(index, cx),
            TabAction::Duplicate => self.duplicate_tab(index, cx),
            TabAction::Pin | TabAction::Unpin => self.toggle_pin(index, cx),
            TabAction::Close => self.close_tab(index, cx),
            TabAction::CloseOthers => self.close_other_tabs(index, false, cx),
            TabAction::CloseRight => self.close_other_tabs(index, true, cx),
            TabAction::Reopen => self.reopen_closed_tab(cx),
        }
    }

    /// The menu's keys: Up and Down move between the rows that can run, Enter or Space runs one,
    /// Escape closes it.
    fn tab_menu_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, highlight)) = self
            .tab_menu
            .as_ref()
            .map(|menu| (menu.key, menu.highlight))
        else {
            return;
        };
        let Some(index) = self.tab_index(key) else {
            return;
        };
        let rows = self.tab_menu_rows(index);
        let live: Vec<_> = (0..rows.len()).filter(|row| rows[*row].1).collect();
        let at = highlight.and_then(|row| live.iter().position(|live| *live == row));
        match event.keystroke.key.as_str() {
            "down" | "up" if !live.is_empty() => {
                let next = match (at, event.keystroke.key == "down") {
                    (None, true) => 0,
                    (None, false) => live.len() - 1,
                    (Some(at), true) => (at + 1) % live.len(),
                    (Some(at), false) => (at + live.len() - 1) % live.len(),
                };
                if let Some(menu) = &mut self.tab_menu {
                    menu.highlight = Some(live[next]);
                }
                cx.notify();
            }
            "enter" | "space" => {
                if let Some(row) = highlight.filter(|row| rows[*row].1) {
                    self.choose_tab_action(key, rows[row].0, window, cx);
                }
            }
            "escape" => self.close_tab_menu(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn sync_sidebar(&self, cx: &mut Context<Self>) {
        let chat_id = self.tabs[self.active]
            .chat()
            .filter(|tab| tab.session.same_machine(&self.session))
            .and_then(|tab| tab.chat_id);
        let tab_chats = self
            .tabs
            .iter()
            .filter_map(OpenTab::chat)
            .filter(|tab| tab.session.same_machine(&self.session))
            .filter_map(|tab| tab.chat_id)
            .collect();
        self.sidebar.update(cx, |sidebar, cx| {
            sidebar.set_tab_chats(tab_chats, cx);
            if self.scheduled_focused() {
                sidebar.set_scheduled(true, cx);
            } else if self.dashboard_focused() {
                sidebar.set_dashboard(cx);
            } else {
                sidebar.set_selected(chat_id, cx);
            }
        });
    }

    fn close_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        self.dismiss_menus(cx);
        let key = self.tabs[index].key();
        let width = self
            .tab_bounds
            .borrow()
            .get(&key)
            .map(|bounds| bounds.size.width);
        if let Some(width) = width {
            self.closing_tabs.push(ClosingTab {
                key,
                index,
                title: self.tab_title(index, cx),
                width,
                active: index == self.active,
            });
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(TAB_CLOSE).await;
                let _ = this.update(cx, |this, cx| {
                    this.closing_tabs.retain(|tab| tab.key != key);
                    cx.notify();
                });
            })
            .detach();
        }
        let closing = self.tabs.remove(index);
        match &closing {
            OpenTab::Chat(tab) => tab.view.update(cx, |view, cx| view.stop_terminal(cx)),
            OpenTab::Editor(entry) => {
                // A closed editor stops its terminal. A shell must not run unseen.
                entry.view.update(cx, |tab, cx| tab.stop_terminal(cx));
            }
            OpenTab::Dashboard { .. } => {}
            OpenTab::Scheduled { view, .. } => {
                view.update(cx, |page, cx| page.cancel_schedule_read(cx));
            }
        }
        let retain = match &closing {
            OpenTab::Chat(tab) => tab.chat_id.is_some() || tab.view.read(cx).has_unsent_work(cx),
            OpenTab::Editor(_) | OpenTab::Scheduled { .. } => true,
            OpenTab::Dashboard { .. } => false,
        };
        let pinned = self.pinned.contains(&key);
        if retain {
            self.closed.push(closing);
            self.reopen.push((ClosedTab::Kept(key), index));
        } else {
            // An empty chat's tab isn't kept; the Dashboard opens again.
            self.pinned.remove(&key);
            if matches!(closing, OpenTab::Dashboard { .. }) {
                self.reopen.push((ClosedTab::Dashboard { pinned }, index));
            }
        }
        if self.tabs.is_empty() {
            // Keep the closed draft without immediately restoring it as the placeholder.
            self.push_tab(None, cx);
            return;
        }
        if index < self.active {
            self.active -= 1;
        } else if index == self.active {
            crate::motion::note_switch();
            self.active = index.min(self.tabs.len() - 1);
        }
        self.tab_reveal = Some(TabReveal::Asked);
        self.sync_sidebar(cx);
        cx.notify();
    }

    pub(crate) fn can_close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let dirty_editor = |tab: &OpenTab| match tab {
            OpenTab::Editor(entry) => entry.view.read(cx).has_unsaved_files(),
            _ => false,
        };
        let index = if let Some(index) = self.tabs.iter().position(dirty_editor) {
            index
        } else if let Some(index) = self.closed.iter().position(dirty_editor) {
            let tab = self.closed.remove(index);
            self.reinsert(tab)
        } else {
            return true;
        };
        self.hide_settings(cx);
        self.search = None;
        self.palette = None;
        self.call = None;
        self.saved_files = None;
        self.select_tab(index, cx);
        if let OpenTab::Editor(entry) = &self.tabs[index] {
            entry
                .view
                .update(cx, |tab, cx| tab.prompt_unsaved_file(window, cx));
        }
        false
    }

    fn open_search(&mut self, cx: &mut Context<Self>) {
        self.dismiss_menus(cx);
        let session = self.session.clone();
        let names = self.sidebar.read(cx).search_names();
        let search = cx.new(|cx| Search::new(session.clone(), names, cx));
        let subscription = cx.subscribe(
            &search,
            move |this: &mut Self, _search, event: &SearchEvent, cx| match event {
                SearchEvent::Open(chat_id, title) => {
                    this.search = None;
                    this.open_machine_chat(session.clone(), *chat_id, cx);
                    if let Some(tab) = this.tabs[this.active].chat_mut() {
                        if tab.title.is_none() {
                            tab.title = Some(title.clone());
                        }
                    }
                }
                SearchEvent::Close => {
                    this.search = None;
                    cx.notify();
                }
                SearchEvent::NewChatWithBot(bot) => {
                    this.search = None;
                    this.push_tab(None, cx);
                    if let Some(tab) = this.tabs[this.active].chat() {
                        let bot = bot.clone();
                        tab.view.update(cx, |view, cx| view.start_with_bot(bot, cx));
                    }
                }
                SearchEvent::NewChatIn(id) => {
                    this.search = None;
                    this.push_tab(None, cx);
                    if let Some(tab) = this.tabs[this.active].chat() {
                        let target = kanto_contracts::projects::ProjectTarget::Saved(*id);
                        tab.view
                            .update(cx, |view, cx| view.start_in_project(target, cx));
                    }
                }
                SearchEvent::NewChat => {
                    this.search = None;
                    this.new_chat(cx);
                }
                SearchEvent::NewBot => {
                    this.search = None;
                    this.open_session_settings(
                        this.session.machine.clone(),
                        Some(Page::Bots),
                        Settings::new_bot,
                        cx,
                    );
                }
                SearchEvent::Settings => {
                    this.search = None;
                    this.open_settings(cx);
                }
                // The dialog belongs to a chat: the one shown, or a new one.
                SearchEvent::DraftRecovery => {
                    this.search = None;
                    if this.active_chat().is_none() {
                        this.new_chat(cx);
                    }
                    if let Some(chat) = this.active_chat().cloned() {
                        chat.update(cx, |chat, cx| chat.open_recovery(cx));
                    }
                }
            },
        );
        self.search = Some((search, subscription));
        cx.notify();
    }

    /// Leaving the Scheduled tab stops reading the schedule it has open.
    fn leave_scheduled(&mut self, cx: &mut Context<Self>) {
        if let Some(OpenTab::Scheduled { view, .. }) = self.tabs.get(self.active) {
            view.update(cx, |page, cx| page.cancel_schedule_read(cx));
        }
    }

    fn open_scheduled(&mut self, cx: &mut Context<Self>) {
        self.open_scheduled_on(self.session.clone(), None, cx);
    }

    /// The Scheduled tab of one machine; the dashboard opens it for the machine of its card.
    /// An open or closed tab of that machine shows again, and a new one opens at the end.
    fn open_scheduled_on(
        &mut self,
        session: Session,
        schedule: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_menus(cx);
        let machine = session.machine.clone();
        let current = |tab: &OpenTab, cx: &gpui::App| {
            tab.schedules_of(&machine)
                .is_some_and(|page| page.read(cx).session().same_machine(&session))
        };
        // A page for an older connection to the machine is dropped.
        let stale = |tab: &OpenTab, cx: &gpui::App| {
            tab.schedules_of(&machine).is_some() && !current(tab, cx)
        };
        self.closed.retain(|tab| !stale(tab, cx));
        if let Some(index) = self.tabs.iter().position(|tab| stale(tab, cx)) {
            self.close_tab(index, cx);
            self.closed.retain(|tab| !stale(tab, cx));
        }
        let reopened = if let Some(index) = self.tabs.iter().position(|tab| current(tab, cx)) {
            Some(index)
        } else if let Some(index) = self.closed.iter().position(|tab| current(tab, cx)) {
            let tab = self.closed.remove(index);
            Some(self.reinsert(tab))
        } else {
            None
        };
        let index = if let Some(index) = reopened {
            index
        } else {
            let view = cx.new(|cx| SchedulesPage::standalone(session.clone(), cx));
            let events = cx.subscribe(&view, |this: &mut Self, page, event: &ScheduleEvent, cx| {
                let shown = matches!(
                    this.tabs.get(this.active),
                    Some(OpenTab::Scheduled { view, .. }) if view == &page
                );
                if !shown {
                    return;
                }
                let ScheduleEvent::OpenChat(session, chat_id) = event;
                this.open_machine_chat(session.clone(), *chat_id, cx);
                cx.notify();
            });
            self.tabs.push(OpenTab::Scheduled {
                machine,
                view,
                _events: events,
            });
            self.tabs.len() - 1
        };
        self.select_tab(index, cx);
        if let OpenTab::Scheduled { view, .. } = &self.tabs[index] {
            view.update(cx, |page, cx| {
                if reopened.is_some() {
                    page.reload(cx);
                }
                if let Some(id) = schedule {
                    page.open_schedule(id.to_owned(), cx);
                }
            });
        }
    }

    fn open_settings_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.open_settings_on(self.session.clone(), page, cx);
    }

    fn open_settings_on(&mut self, session: Session, page: Page, cx: &mut Context<Self>) {
        self.open_session_settings(session.machine, Some(page), |_, _| {}, cx);
    }

    fn open_dashboard(&mut self, cx: &mut Context<Self>) {
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| matches!(tab, OpenTab::Dashboard { .. }))
        {
            self.select_tab(index, cx);
            return;
        }
        let session = self.local.clone();
        let live = self.sidebar.read(cx).live();
        let sidebar = self.sidebar.clone();
        let view = cx.new(|cx| Dashboard::new(session, live, sidebar, cx));
        let events = cx.subscribe(&view, |this, _, event: &DashboardEvent, cx| {
            if !this.dashboard_focused()
                || this.settings.is_some()
                || this.search.is_some()
                || this.palette.is_some()
            {
                return;
            }
            match event {
                DashboardEvent::Open(session, chat, title) => {
                    this.open_machine_chat(session.clone(), *chat, cx);
                    if let Some(tab) = this.tabs[this.active].chat_mut() {
                        if !title.is_empty() {
                            tab.title = Some(title.clone());
                        }
                    }
                }
                DashboardEvent::Schedules(session, id) => {
                    this.open_scheduled_on(session.clone(), id.as_deref(), cx);
                }
                DashboardEvent::Settings(session, page, bot) => {
                    let bot = bot.clone();
                    let page = *page;
                    this.open_session_settings(
                        session.machine.clone(),
                        Some(page),
                        move |settings, cx| {
                            if let Some(bot) = bot.filter(|_| page == Page::Bots) {
                                settings.edit_bot(bot, cx);
                            }
                        },
                        cx,
                    );
                }
                DashboardEvent::NewChat => this.new_chat(cx),
                DashboardEvent::NewBot => this.open_session_settings(
                    this.session.machine.clone(),
                    Some(Page::Bots),
                    Settings::new_bot,
                    cx,
                ),
            }
        });
        self.tabs.push(OpenTab::Dashboard {
            view,
            _events: events,
        });
        self.select_tab(self.tabs.len() - 1, cx);
    }

    fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.open_session_settings(self.session.machine.clone(), None, |_, _| {}, cx);
    }

    fn switch_settings_machine(
        &mut self,
        source: Entity<Settings>,
        machine: MachineKey,
        cx: &mut Context<Self>,
    ) {
        let page = source.read(cx).page();
        self.open_session_settings(machine, Some(page), |_, _| {}, cx);
    }

    /// Show another machine in the sidebar; new chats start there. Open tabs keep their own
    /// machines. A paired machine is verified first; one that cannot be reached opens the
    /// machine settings instead of switching.
    fn switch_machine(&mut self, machine: MachineKey, cx: &mut Context<Self>) {
        self.dismiss_menus(cx);
        self.switching += 1;
        let request = self.switching;
        let Some(id) = machine else {
            let local = self.local.clone();
            self.show_machine(local, cx);
            return;
        };
        crate::net::run(
            cx,
            async move { Session::paired(&id).await },
            move |this, result, cx| {
                if this.switching != request {
                    return;
                }
                match result {
                    Ok(session) => this.show_machine(session, cx),
                    Err(_) => this.open_settings_page(Page::Machines, cx),
                }
            },
        );
    }

    fn show_machine(&mut self, session: Session, cx: &mut Context<Self>) {
        if session.same_machine(&self.session) {
            return;
        }
        self.settings_switch = None;
        self.remember_tab_titles(cx);
        self.session = session.clone();
        self.search = None;
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.set_machine(session, cx));
        self.sync_sidebar(cx);
        cx.notify();
    }

    fn drop_unpaired_settings(&mut self, live: &Live) {
        let saved = |key: &MachineKey| live.machines().iter().any(|machine| &machine.key == key);
        self.retained_settings.retain(|key, _| saved(key));
        if self.settings.is_some() && !saved(&self.settings_machine) {
            self.settings_switch = None;
            self.settings = None;
        }
    }

    fn hide_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_switch = None;
        if let Some(settings) = self.settings.take() {
            settings.0.update(cx, Settings::suspend);
            self.retained_settings
                .insert(self.settings_machine.clone(), settings);
        }
        cx.notify();
    }

    fn open_session_settings(
        &mut self,
        machine: MachineKey,
        initial_page: Option<Page>,
        configure: impl FnOnce(&mut Settings, &mut Context<Settings>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_menus(cx);
        if self.settings_machine == machine {
            if let Some((view, _)) = &self.settings {
                let chat_id = self.settings_chat(&machine);
                view.update(cx, |settings, cx| {
                    settings.resume(initial_page, chat_id, cx);
                    configure(settings, cx);
                });
                return;
            }
        }
        let Some(id) = machine else {
            self.mount_settings(self.local.clone(), initial_page, configure, cx);
            return;
        };
        let catalog = self.sidebar.read(cx).live().read(cx).paired_machines;
        let pending = crate::net::spawn(cx, async move {
            let result = match catalog() {
                None => Err(ClientError::Offline),
                Some(saved) if !saved.iter().any(|machine| machine.profile.id == id) => {
                    Err(ClientError::Unauthorized)
                }
                Some(_) => Session::verified_pairing(&id)
                    .await
                    .map(|(session, _)| session),
            };
            (id, result)
        });
        self.settings_switch = Some(cx.spawn(async move |this, cx| {
            let (id, result) = pending.await;
            this.update(cx, |this, cx| {
                // The saved profile can be removed while the network check is running.
                let result = match catalog() {
                    Some(saved) if !saved.iter().any(|machine| machine.profile.id == id) => {
                        Err(ClientError::Unauthorized)
                    }
                    Some(_) => result,
                    None if result.is_ok() => Err(ClientError::Offline),
                    None => result,
                };
                match result {
                    Ok(session) => this.mount_settings(session, initial_page, configure, cx),
                    Err(error) => this.settings_verification_failed(id, error, cx),
                }
            })
            .ok();
        }));
    }

    fn settings_verification_failed(
        &mut self,
        id: String,
        error: ClientError,
        cx: &mut Context<Self>,
    ) {
        if matches!(
            error,
            ClientError::Unauthorized
                | ClientError::Forbidden
                | ClientError::StaleContext
                | ClientError::Rejected(401 | 403)
                | ClientError::Refused {
                    status: 401 | 403,
                    ..
                }
        ) {
            self.retained_settings.remove(&Some(id));
        }
        if self.settings.is_none() {
            self.mount_settings(self.local.clone(), Some(Page::Machines), |_, _| {}, cx);
        }
        crate::toast::show("Couldn't switch machines.", cx);
    }

    fn settings_chat(&self, machine: &MachineKey) -> Option<i64> {
        self.active_chat()?;
        self.tabs
            .get(self.active)
            .and_then(OpenTab::chat)
            .filter(|tab| &tab.session.machine == machine)
            .and_then(|tab| tab.chat_id)
    }

    fn mount_settings(
        &mut self,
        session: Session,
        initial_page: Option<Page>,
        configure: impl FnOnce(&mut Settings, &mut Context<Settings>),
        cx: &mut Context<Self>,
    ) {
        self.hide_settings(cx);
        let machine = session.machine.clone();
        let chat_id = self.settings_chat(&machine);
        self.settings_machine = machine.clone();
        let cached = self
            .retained_settings
            .remove(&machine)
            .filter(|(view, _)| view.read(cx).matches_pairing(&session));
        let (view, subscription) = if let Some(cached) = cached {
            cached
        } else {
            let test_messages = cx.new(|_| TestMessages::default());
            let pending = self
                .pending_updates
                .entry(session.runtime_id.clone())
                .or_default()
                .clone();
            let hook_tests = match session.connection.principal_id() {
                Some(principal) => self
                    .hook_tests
                    .entry((session.runtime_id.clone(), principal.to_owned()))
                    .or_insert_with(|| cx.new(|_| PendingHookTests::default()))
                    .clone(),
                None => cx.new(|_| PendingHookTests::default()),
            };
            let view = cx.new(|cx| Settings::new(session, test_messages, pending, hook_tests, cx));
            let live = self.sidebar.read(cx).live();
            view.update(cx, |settings, cx| settings.set_machines(live, machine, cx));
            let subscription = cx.subscribe(
                &view,
                |this: &mut Self, source, event: &SettingsEvent, cx| {
                    if this
                        .settings
                        .as_ref()
                        .is_none_or(|(current, _)| current != &source)
                    {
                        return;
                    }
                    match event {
                        SettingsEvent::Close => this.hide_settings(cx),
                        SettingsEvent::Machine(machine) => {
                            this.switch_settings_machine(source, machine.clone(), cx)
                        }
                        SettingsEvent::Open(machine) => {
                            this.hide_settings(cx);
                            this.switch_machine(machine.clone(), cx);
                        }
                        SettingsEvent::NewProject => {
                            let session = source.read(cx).session().clone();
                            this.hide_settings(cx);
                            this.show_machine(session, cx);
                            this.sidebar
                                .update(cx, |sidebar, cx| sidebar.new_project(cx));
                        }
                        SettingsEvent::OpenChat(chat_id) => {
                            let session = source.read(cx).session().clone();
                            this.hide_settings(cx);
                            this.open_machine_chat(session, *chat_id, cx);
                        }
                        SettingsEvent::Scheduled(schedule) => {
                            let session = source.read(cx).session().clone();
                            this.hide_settings(cx);
                            this.open_scheduled_on(session, schedule.as_deref(), cx);
                        }
                        SettingsEvent::ProjectsChanged => {
                            this.sidebar.update(cx, |sidebar, cx| sidebar.reload(cx));
                        }
                        SettingsEvent::RunSetup => {
                            this.hide_settings(cx);
                            this.open_setup(cx);
                        }
                    }
                },
            );
            (view, subscription)
        };
        view.update(cx, |settings, cx| {
            settings.resume(initial_page, chat_id, cx);
            configure(settings, cx);
        });
        self.settings = Some((view, subscription));
        cx.notify();
    }

    /// The "Saved files" row: the library of the chat, until it is closed or a file is chosen.
    fn open_saved_files(
        &mut self,
        view: Entity<ChatView>,
        chat_id: Option<i64>,
        cx: &mut Context<Self>,
    ) {
        let session = self.chat_session(&view);
        let project_id = view.read(cx).project_id();
        let files = cx.new(|cx| SavedFiles::new(session, chat_id, project_id, cx));
        let subscription = cx.subscribe(
            &files,
            move |this: &mut Self, _files, event: &SavedFilesEvent, cx| {
                this.saved_files = None;
                if let SavedFilesEvent::Attach(file) = event {
                    view.update(cx, |chat, cx| chat.attach_saved(file.clone(), cx));
                }
                cx.notify();
            },
        );
        self.saved_files = Some((files, subscription));
        cx.notify();
    }

    /// Setup over the whole window: on this machine's first launch, when no account is signed in,
    /// and from Settings › Run setup again. Finishing or skipping it opens a new chat.
    fn open_setup(&mut self, cx: &mut Context<Self>) {
        if self.setup.is_some() {
            return;
        }
        self.dismiss_menus(cx);
        let (local, live) = (self.local.clone(), self.sidebar.read(cx).live());
        let setup = cx.new(|cx| Setup::new(local, live, cx));
        let subscription = cx.subscribe(
            &setup,
            |this: &mut Self, _setup, event: &SetupEvent, cx| match event {
                SetupEvent::Done => {
                    this.setup = None;
                    this.new_chat(cx);
                    cx.notify();
                }
            },
        );
        self.setup = Some((setup, subscription));
        cx.notify();
    }

    /// At launch, setup shows once on this machine, and again whenever no account has its sign-in
    /// or key, so nobody lands at a composer that can't send.
    pub(crate) fn open_setup_if_needed(&mut self, cx: &mut Context<Self>) {
        if !crate::settings::prefs::current().setup_seen {
            self.open_setup(cx);
            return;
        }
        let connection = self.local.connection.clone();
        let read = crate::net::spawn(cx, async move {
            crate::settings::setup::any_signed_in(&connection).await
        });
        cx.spawn(async move |this, cx| {
            if read.await == Some(false) {
                this.update(cx, |this, cx| this.open_setup(cx)).ok();
            }
        })
        .detach();
    }

    /// The Call button: explain where calls are available.
    /// The call sheet: calls aren't in this app yet, so it says so.
    fn open_call(&mut self, cx: &mut Context<Self>) {
        self.dismiss_menus(cx);
        let sheet = cx.new(CallSheet::new);
        let subscription = cx.subscribe(
            &sheet,
            |this: &mut Self, _sheet, event: &CallEvent, cx| match event {
                CallEvent::Close => {
                    this.call = None;
                    cx.notify();
                }
            },
        );
        self.call = Some((sheet, subscription));
        cx.notify();
    }

    fn chat_session(&self, view: &Entity<ChatView>) -> Session {
        self.tabs
            .iter()
            .chain(self.closed.iter())
            .filter_map(OpenTab::chat)
            .find(|tab| tab.view.entity_id() == view.entity_id())
            .expect("chat events belong to a retained tab")
            .session
            .clone()
    }

    fn remember_tab_titles(&mut self, cx: &mut Context<Self>) {
        let sidebar = self.sidebar.read(cx);
        let mut changed = false;
        for tab in self
            .tabs
            .iter_mut()
            .chain(&mut self.closed)
            .filter_map(OpenTab::chat_mut)
        {
            if tab.session.machine != self.session.machine {
                continue;
            }
            if let Some(title) = tab.chat_id.and_then(|id| sidebar.title_of(id)) {
                if tab.title.as_ref() != Some(&title) {
                    tab.title = Some(title);
                    changed = true;
                }
            }
        }
        if changed {
            cx.notify();
        }
    }

    fn tab_title(&self, index: usize, cx: &gpui::App) -> String {
        match &self.tabs[index] {
            OpenTab::Chat(tab) => match tab.chat_id {
                None => "New chat".to_owned(),
                Some(chat_id) => tab
                    .title
                    .as_deref()
                    .map(crate::sidebar::display_title)
                    .unwrap_or_else(|| format!("Chat {chat_id}")),
            },
            OpenTab::Editor(entry) => entry.view.read(cx).title(),
            OpenTab::Dashboard { .. } => "Dashboard".into(),
            OpenTab::Scheduled { .. } => "Scheduled".into(),
        }
    }

    pub fn toggle_tools(&mut self, cx: &mut Context<Self>) {
        if let Some(chat) = self.active_chat() {
            chat.update(cx, |chat, cx| chat.toggle_tools(cx));
        }
    }

    fn dashboard_focused(&self) -> bool {
        matches!(self.tabs.get(self.active), Some(OpenTab::Dashboard { .. }))
    }

    fn scheduled_focused(&self) -> bool {
        matches!(self.tabs.get(self.active), Some(OpenTab::Scheduled { .. }))
    }

    pub(crate) fn current_saved_chat(&self) -> Option<(String, i64)> {
        let tab = self.tabs[self.active].chat()?;
        Some((tab.session.last_chat_key(), tab.chat_id?))
    }

    pub(crate) fn active_chat(&self) -> Option<&Entity<ChatView>> {
        self.tabs[self.active].chat().map(|tab| &tab.view)
    }

    fn open_palette(&mut self, cx: &mut Context<Self>) {
        self.dismiss_menus(cx);
        let chat = self.active_chat().cloned();
        let palette = cx.new(|cx| Palette::new(chat, cx));
        let subscription =
            cx.subscribe(&palette, |this: &mut Self, _, event: &PaletteEvent, cx| {
                this.palette = None;
                this.pending_command = Some(match event {
                    PaletteEvent::Choose(command) => *command,
                    PaletteEvent::Close => Command::FocusComposer,
                });
                cx.notify();
            });
        self.palette = Some((palette, subscription));
        cx.notify();
    }

    fn execute(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(category) = command.category() {
            if let Some(tab) = self.tabs[self.active].chat() {
                tab.view
                    .update(cx, |chat, cx| chat.choose_category(category, window, cx));
            }
            return;
        }
        if matches!(
            command,
            Command::NewTab | Command::CloseTab | Command::PreviousTab | Command::NextTab
        ) {
            if let Some(chat) = self.active_chat() {
                if chat.update(cx, |chat, cx| chat.panel_tab_command(command, window, cx)) {
                    return;
                }
            }
        }
        match command {
            Command::Stop => {
                if let Some(chat) = self.active_chat() {
                    chat.update(cx, |chat, cx| chat.stop(cx));
                }
            }
            Command::NewChat => self.new_chat(cx),
            // The sidebar's Add project dialog, on the machine shown.
            Command::AddProject => self
                .sidebar
                .update(cx, |sidebar, cx| sidebar.new_project(cx)),
            Command::Dashboard => self.open_dashboard(cx),
            Command::NewTab => self.push_tab(None, cx),
            Command::Call => self.open_call(cx),
            Command::FocusComposer => {
                if let Some(tab) = self.tabs[self.active].chat() {
                    tab.view
                        .update(cx, |chat, cx| chat.focus_composer(window, cx));
                }
            }
            Command::Search => self.open_search(cx),
            Command::Shortcuts => self.open_settings_page(Page::Shortcuts, cx),
            Command::Reasoning => {
                if let Some(chat) = self.active_chat() {
                    chat.update(cx, |chat, cx| chat.toggle_reasoning(cx));
                }
            }
            Command::Copy => {
                if let Some(chat) = self.active_chat() {
                    chat.update(cx, |chat, cx| chat.copy_last_response(cx));
                }
            }
            // Ctrl+h, j, k and l go to the pane that way on screen; with none, as before.
            Command::FocusLeft | Command::FocusDown | Command::FocusUp | Command::FocusRight
                if crate::panes::move_focus(
                    match command {
                        Command::FocusLeft => crate::panes::Direction::Left,
                        Command::FocusDown => crate::panes::Direction::Down,
                        Command::FocusUp => crate::panes::Direction::Up,
                        _ => crate::panes::Direction::Right,
                    },
                    window,
                    cx,
                ) =>
            {
                cx.notify();
            }
            Command::FocusLeft => {
                self.sidebar_open = true;
                window.focus(&self.sidebar_focus);
                cx.notify();
            }
            Command::FocusDown => self.execute(Command::FocusComposer, window, cx),
            Command::FocusUp | Command::FocusRight => {
                if let Some(tab) = self.tabs[self.active].chat() {
                    let from_sidebar = self.sidebar_focus.contains_focused(window, cx);
                    tab.view.update(cx, |chat, cx| {
                        if command == Command::FocusUp || from_sidebar {
                            chat.focus_transcript(window);
                        } else {
                            chat.focus_panel(window, cx);
                        }
                    });
                }
            }
            Command::Sidebar => {
                self.sidebar_open = !self.sidebar_open;
                cx.notify();
            }
            Command::Settings => self.open_settings(cx),
            Command::Tools => self.toggle_tools(cx),
            Command::CloseTab => self.close_tab(self.active, cx),
            Command::PreviousTab => {
                self.select_tab((self.active + self.tabs.len() - 1) % self.tabs.len(), cx)
            }
            Command::NextTab => self.select_tab((self.active + 1) % self.tabs.len(), cx),
            Command::SidePanel => {
                if let Some(chat) = self.active_chat() {
                    chat.update(cx, |chat, cx| chat.toggle_sidebar(cx));
                }
            }
            Command::AddressBar
            | Command::NextSubagent
            | Command::MainChat
            | Command::ShowSubagents
            | Command::PageBack
            | Command::PageForward
            | Command::PageReload
            | Command::Files
            | Command::GoToFile
            | Command::PreviousFile
            | Command::NextFile
            | Command::CloseFile
            | Command::TerminalBelow => {
                if let Some(chat) = self.active_chat() {
                    chat.update(cx, |chat, cx| chat.panel_command(command, window, cx));
                }
            }
            Command::Commands => self.open_palette(cx),
            Command::Model | Command::Agent | Command::Effort => unreachable!(),
        }
    }

    fn cancel_leader(&mut self) {
        self.leader = false;
        self.leader_focus = None;
        self.shortcut_sequence.cancel();
    }

    pub(crate) fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        if event.is_held && key == "escape" {
            cx.stop_propagation();
            return;
        }
        // Alt+Up goes up a level from a subagent even when focus has slipped back to the workspace.
        if key == "up"
            && modifiers.alt
            && !(modifiers.control || modifiers.shift || modifiers.platform)
            && self.focus.is_focused(window)
        {
            if let Some(chat) = self.active_chat().cloned() {
                if chat.update(cx, |chat, cx| chat.up_level(cx)) {
                    cx.stop_propagation();
                    return;
                }
            }
        }
        // The tab menu's keys reach it even when focus has slipped back to the workspace (its
        // first frame not drawn yet, say).
        if self.tab_menu.is_some()
            && matches!(key, "up" | "down" | "enter" | "space" | "escape")
            && modifiers == gpui::Modifiers::default()
        {
            self.tab_menu_key(event, window, cx);
            return;
        }
        if self.sidebar.read(cx).has_dialog() {
            key_trace(|| format!("key-decision: {key} sidebar dialog"));
            self.cancel_leader();
            if key == "escape" {
                cx.stop_propagation();
                self.sidebar
                    .update(cx, |sidebar, cx| sidebar.dismiss_dialog(cx));
            }
            return;
        }
        if key == "escape" && modifiers == gpui::Modifiers::default() {
            // Settings stops every Escape that bubbles through it, so one that gets here was
            // sent while focus sat outside Settings. Settings still closes its innermost layer.
            if let Some(settings) = self.settings.as_ref().map(|(settings, _)| settings.clone()) {
                cx.stop_propagation();
                self.cancel_leader();
                settings.update(cx, |settings, cx| {
                    window.focus(&settings.focus_handle());
                    settings.escape(window, cx);
                });
                cx.notify();
                return;
            }
            // Focused surfaces have already had first refusal while this key bubbled.
            // Keep closing modals protected until their exit has finished, too.
            if self.search.is_some()
                || self.palette.is_some()
                || self.call.is_some()
                || self.saved_files.is_some()
                || self.setup.is_some()
            {
                return;
            }
            cx.stop_propagation();
            if self.leader {
                self.cancel_leader();
                cx.notify();
                return;
            }
            if self
                .sidebar
                .update(cx, |sidebar, cx| sidebar.close_menu(cx))
            {
                return;
            }
            if let Some(chat) = self.active_chat().cloned() {
                if !chat.update(cx, |chat, cx| chat.close_surface(window, cx)) {
                    self.execute(Command::Stop, window, cx);
                }
            }
            return;
        }
        // A dismissed palette stays mounted for its exit animation, but no longer owns keys.
        if self.settings.is_some()
            || self.search.is_some()
            || self.call.is_some()
            || self.saved_files.is_some()
            || self.setup.is_some()
            || self
                .palette
                .as_ref()
                .is_some_and(|(palette, _)| !palette.read(cx).is_closing())
        {
            key_trace(|| format!("key-decision: {key} owned by an open surface"));
            if self.leader {
                self.cancel_leader();
                cx.notify();
            }
            return;
        }
        // With focus on the workspace itself (after a click on a tab, say), the context-menu key
        // or Shift+F10 opens the shown tab's menu.
        if !self.leader && opens_tab_menu(&event.keystroke) && self.focus.is_focused(window) {
            cx.stop_propagation();
            self.open_tab_menu(self.active, None, window, cx);
            return;
        }
        if event.is_held
            && (self.leader
                || crate::settings::resolve_shortcut(event, Default::default())
                    == Resolution::LeaderPending)
        {
            cx.stop_propagation();
            return;
        }
        let focus = window.focused(cx);
        if self.leader && self.leader_focus != focus {
            self.cancel_leader();
            cx.notify();
        }
        let editable = self
            .active_chat()
            .is_some_and(|chat| chat.read(cx).editing_composer(window, cx));
        let was_leader = self.leader;
        let resolution = crate::settings::resolve_sequence(
            &mut self.shortcut_sequence,
            event,
            ShortcutContext {
                editable,
                ..ShortcutContext::default()
            },
        );
        self.leader = resolution == Resolution::LeaderPending;
        self.leader_focus = if self.leader { focus } else { None };
        if was_leader != self.leader {
            cx.notify();
        }
        key_trace(|| {
            format!(
                "key-decision: {} editable={editable} resolution={resolution:?}",
                event.keystroke.unparse()
            )
        });
        if resolution != Resolution::Pass {
            cx.stop_propagation();
            self.swallow_key_up = Some(key.to_owned());
        }
        if let Resolution::Action(action) = resolution {
            if let Some(command) = Command::from_shortcut(action) {
                self.execute(command, window, cx);
            }
        } else if resolution == Resolution::Pass
            && key == "tab"
            && !modifiers.control
            && !modifiers.alt
            && !modifiers.platform
        {
            self.traverse_focus(modifiers.shift, window);
            cx.stop_propagation();
        }
    }

    /// Focus went to nothing: the focused element left the window, say a sidebar row whose list
    /// was rebuilt under it. GPUI then hands keys to the window's bare root, which no element of
    /// ours listens on, so every shortcut, the leader included, did nothing until a click. The
    /// workspace takes focus back at the end of that frame.
    fn take_back_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let home = self.home_focus(cx);
        window.focus(&home);
        // A pending leader stays pending: its element went away, you didn't move.
        if self.leader {
            self.leader_focus = Some(home);
        }
        cx.notify();
    }

    /// Where focus goes back to when it is on nothing: Settings while it is open, so its Escape
    /// and Tab still work, otherwise the workspace.
    fn home_focus(&self, cx: &gpui::App) -> FocusHandle {
        if let Some((setup, _)) = &self.setup {
            return setup.read(cx).focus_handle();
        }
        match &self.settings {
            Some((settings, _)) => settings.read(cx).focus_handle(),
            None => self.focus.clone(),
        }
    }

    /// Runs before GPUI routes a key. GPUI sends a key along the path to the focused element in
    /// the last frame; when focus is on nothing (an element that left the frame, or no element)
    /// that path is the bare root view, which has no listeners, so the key would be dropped.
    /// Focus then goes home and the key is sent again from there.
    fn key_backstop(
        workspace: &gpui::WeakEntity<Self>,
        event: &gpui::KeystrokeEvent,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        let Some(workspace) = workspace.upgrade() else {
            return;
        };
        let lost = workspace.update(cx, |this, cx| {
            // Esc during a pointer drag only cancels the drag (its own interceptor).
            let dragging = event.keystroke.key == "escape"
                && (this.tab_lifted() || this.sidebar.read(cx).chat_drag_lifted());
            let lost = !dragging && !this.focus.contains_focused(window, cx);
            key_trace(|| {
                format!(
                    "key-trace: {} focus={} leader={} settings={}",
                    event.keystroke.unparse(),
                    if lost { "lost" } else { "kept" },
                    this.leader,
                    this.settings.is_some(),
                )
            });
            if lost {
                let home = this.home_focus(cx);
                window.focus(&home);
                if this.leader {
                    this.leader_focus = Some(home);
                }
            }
            lost
        });
        if lost {
            // GPUI skips interceptors while they run, so this dispatch does not come back here.
            window.dispatch_keystroke(event.keystroke.clone(), cx);
            cx.stop_propagation();
        }
        if key_tracing() {
            // The state once the key has been handled, so a trace shows what the key did.
            let stroke = event.keystroke.unparse();
            let workspace = workspace.downgrade();
            window.defer(cx, move |window, cx| {
                if let Some(workspace) = workspace.upgrade() {
                    let this = workspace.read(cx);
                    eprintln!(
                        "key-trace-after: {stroke} focus={} leader={} settings={}",
                        if this.focus.contains_focused(window, cx) {
                            "kept"
                        } else {
                            "lost"
                        },
                        this.leader,
                        this.settings.is_some(),
                    );
                }
            });
        }
    }

    fn traverse_focus(&self, reverse: bool, window: &mut Window) {
        if reverse {
            window.focus_prev();
        } else {
            window.focus_next();
        }
    }

    /// The title row's start, over the sidebar: the Kanto mark and name, and the sidebar toggle.
    /// It narrows with the sidebar, as the web's `.titlebar .brand`; the name hides when closed.
    fn brand(&self, theme: Theme, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex_none()
            .w(px(width))
            .h(px(TITLE_ROW))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .pl(px(if self.sidebar_open { 19. } else { 20. }))
            .pr(px(8.))
            .child(icons::icon(icons::KANTO_MARK, px(24.), theme.text))
            .when(self.sidebar_open, |brand| {
                brand.child(
                    div()
                        .flex_none()
                        .text_size(px(14.))
                        .font_weight(FontWeight(650.))
                        .text_color(theme.text)
                        .child("Kanto"),
                )
            })
            .child(div().flex_1())
            .child(
                chrome_icon_button("sidebar-toggle", icons::PANEL, 16., theme.muted, theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.sidebar_open = !this.sidebar_open;
                        cx.notify();
                    })),
            )
    }

    /// Brings the active tab into view, from the tab bounds and row scroll of the last frame. A
    /// glide eases there over `TAB_OPEN` (re-aimed each frame, as an opening tab grows), then one
    /// more frame settles on the tab's full width; reduced motion jumps. Nothing runs otherwise.
    fn follow_active_tab(&mut self, motion: bool, window: &mut Window) {
        let Some(reveal) = self.tab_reveal else {
            return;
        };
        let row = self.tab_scroll.bounds();
        let tab = self
            .tab_bounds
            .borrow()
            .get(&self.tabs[self.active].key())
            .copied();
        let Some(tab) = tab.filter(|_| row.size.width > px(0.)) else {
            // A tab opened this frame has no bounds yet.
            window.request_animation_frame();
            return;
        };
        let offset = f32::from(self.tab_scroll.offset().x);
        let target = reveal_offset(
            row,
            tab,
            offset,
            f32::from(self.tab_scroll.max_offset().width),
        );
        let (next, reveal) = match reveal {
            TabReveal::Asked if motion => (
                offset,
                Some(TabReveal::Gliding {
                    from: offset,
                    started: std::time::Instant::now(),
                }),
            ),
            TabReveal::Gliding { from, started } => {
                let progress = (started.elapsed().as_secs_f32() / TAB_OPEN.as_secs_f32()).min(1.);
                let reveal = if progress < 1. {
                    TabReveal::Gliding { from, started }
                } else {
                    TabReveal::Settling
                };
                (from + (target - from) * cubic_out(progress), Some(reveal))
            }
            // The bounds may predate this frame's change to the row: check again on the next.
            TabReveal::Asked => (target, Some(TabReveal::Settling)),
            TabReveal::Settling => (target, None),
        };
        if next != offset {
            self.tab_scroll.set_offset(gpui::point(px(next), px(0.)));
        }
        self.tab_reveal = reveal;
        if reveal.is_some() {
            window.request_animation_frame();
        }
    }

    /// The open tabs and +, after the brand in the title row. Like a browser's: each tab is 220px,
    /// they shrink together to 120px when crowded, then the row scrolls sideways (a vertical wheel
    /// scrolls it too: GPUI turns it sideways for a row that only scrolls that way) with no
    /// scrollbar, its edges fading where tabs are hidden, and + stays outside it. Pinned tabs come
    /// first.
    fn tab_strip(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.active;
        let (room_x, room_y) = TAB_ROW_ROOM;
        let mut scroller = div()
            .id("chat-tabs")
            .debug_selector(|| "tab-strip".into())
            .flex_initial()
            .min_w_0()
            .h(px(TAB_HEIGHT + 2. * room_y))
            .px(px(room_x))
            .flex()
            .flex_row()
            .items_center()
            .overflow_x_scroll()
            .track_scroll(&self.tab_scroll);
        // A closing tab shrinks away where it stood.
        for index in 0..=self.tabs.len() + self.closing_tabs.len() {
            for closing in self.closing_tabs.iter() {
                if theme.motion && closing.index == index {
                    scroller = scroller.child(closing_tab(closing, theme));
                }
            }
            if index < self.tabs.len() {
                scroller = scroller.child(self.tab(index, active, theme, cx));
            }
        }
        // The row's scroll as last drawn: a fade covers each edge with tabs hidden past it.
        let offset = f32::from(self.tab_scroll.offset().x);
        let max = f32::from(self.tab_scroll.max_offset().width);
        let fade = |left: bool| {
            let clear = theme.chrome.opacity(0.);
            let (from, to) = if left {
                (theme.chrome, clear)
            } else {
                (clear, theme.chrome)
            };
            let fade = div()
                .absolute()
                .top_0()
                .bottom_0()
                .w(px(TAB_EDGE))
                .debug_selector(move || format!("tab-fade-{}", if left { "left" } else { "right" }))
                .bg(gpui::linear_gradient(
                    90.,
                    gpui::linear_color_stop(from, 0.),
                    gpui::linear_color_stop(to, 1.),
                ));
            if left {
                fade.left_0()
            } else {
                fade.right_0()
            }
        };
        let row = div()
            .relative()
            .flex_initial()
            .min_w_0()
            .mx(px(-room_x))
            .my(px(-room_y))
            .flex()
            .flex_row()
            .child(scroller)
            .when(offset < -0.5, |row| row.child(fade(true)))
            .when(offset > 0.5 - max, |row| row.child(fade(false)));
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_row()
            .items_center()
            .pt(px(1.))
            .pl(px(18.))
            .pr(px(10.))
            .child(row)
            .child(
                chrome_button("chat-tab-new", icons::PLUS, theme.muted, theme)
                    .rounded_full()
                    .ml(px(6.))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.new_chat(cx))),
            )
    }

    /// One tab, floating on the chrome as the side panel's (Brave's): the active one a card in the
    /// content colour, 1px separators between the others, the title fading out and × on hover or
    /// when active. A pinned tab is its icon alone, with its title as the tooltip. A running
    /// chat's tab carries a moving gloss, a right click opens the tab menu, and a tab is dragged
    /// along the row with the pointer (workspace/tab_drag.rs).
    fn tab(&self, index: usize, active: usize, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let key = self.tabs[index].key();
        let is_active = active == index;
        let pinned = self.pinned.contains(&key);
        let group = SharedString::from(format!("chat-tab-{key}"));
        let title = self.tab_title(index, cx);
        let (faces, running) = match &self.tabs[index] {
            OpenTab::Chat(tab) => {
                let live = self.sidebar.read(cx).live();
                let live = live.read(cx);
                let running = tab.chat_id.is_some_and(|id| {
                    live.key_for(&tab.session)
                        .is_some_and(|machine| live.running(machine, id))
                });
                let faces = tab
                    .chat_id
                    .filter(|_| tab.session.same_machine(&self.session))
                    .map(|chat_id| self.sidebar.read(cx).faces_of(chat_id))
                    .unwrap_or_default();
                (faces, running)
            }
            OpenTab::Editor(_) | OpenTab::Dashboard { .. } | OpenTab::Scheduled { .. } => {
                (Vec::new(), false)
            }
        };
        let ink = tab_ink(theme);
        // The selected tab's icon is in the text colour, as its title.
        let glyph_color = if is_active { theme.text } else { theme.muted };
        let glyph =
            |path: &'static str| Some(icons::icon(path, px(14.), glyph_color).into_any_element());
        let mark = match (&self.tabs[index], faces.as_slice()) {
            (OpenTab::Dashboard { .. }, _) => glyph(icons::SB_DASHBOARD),
            (OpenTab::Scheduled { .. }, _) => glyph(icons::SB_CALENDAR),
            (_, [face]) => {
                Some(crate::avatar::avatar("tab-face", face.clone(), 16., theme).into_any_element())
            }
            (_, [_, _, ..]) => Some(crate::avatar::cluster(&faces, 16., theme, None)),
            (OpenTab::Editor(_), []) if pinned => glyph(icons::CODE),
            (_, []) if pinned => glyph(icons::CHAT),
            (_, []) => None,
        };
        // Dragged with the pointer (workspace/tab_drag.rs): the lifted tab follows it on the
        // selected tab's surface, the tabs it passes step aside.
        let slot = self.tab_slot(index);
        let lifted = matches!(slot, tab_drag::TabSlot::Lifted { .. });
        // The hairline between two tabs hides beside the active tab and the hovered one, and
        // while a tab is lifted.
        let separator = (index > 0 && !is_active && active != index - 1 && !self.tab_lifted())
            .then(|| {
                let previous =
                    SharedString::from(format!("chat-tab-{}", self.tabs[index - 1].key()));
                div()
                    .absolute()
                    .left_0()
                    .top(px(9.))
                    .bottom(px(9.))
                    .w(px(1.))
                    .group_hover(previous, |style| style.opacity(0.))
                    .child(
                        div()
                            .size_full()
                            .bg(theme.line)
                            .group_hover(group.clone(), |style| style.opacity(0.)),
                    )
            });
        // The title fades out under a wash of the tab's own fill: the chrome, the hover wash on
        // it, or the active card.
        let rest = if is_active || lifted {
            ink.fill
        } else {
            theme.chrome
        };
        let washed = crate::motion::mix(
            theme.chrome,
            gpui::Hsla {
                a: 1.,
                ..theme.hover
            },
            theme.hover.a,
        );
        let title_line = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .overflow_hidden()
            .child(div().flex_none().whitespace_nowrap().child(title.clone()))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .w(px(TAB_FADE))
                    .bg(tab_fade(rest))
                    .when(!is_active && !lifted, |fade| {
                        fade.group_hover(group.clone(), move |style| style.bg(tab_fade(washed)))
                    }),
            );
        let bounds = self.tab_bounds.clone();
        let card = match slot {
            tab_drag::TabSlot::Lifted { lift, .. } => self
                .tab_bounds
                .borrow()
                .get(&key)
                .map(|drawn| tab_drag::lifted_card(drawn.size, lift, theme)),
            _ => None,
        };
        let width = if pinned { TAB_PINNED } else { TAB_MAX };
        let tab = div()
            .id(group.clone())
            .group(group.clone())
            .debug_selector(move || format!("tab-{index}"))
            .relative()
            .h(px(TAB_HEIGHT))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.))
            .rounded(px(TAB_RADIUS))
            .text_size(px(13.))
            .text_color(if is_active || lifted {
                theme.text
            } else {
                ink.idle_text
            })
            .when(is_active, |tab| tab.font_weight(FontWeight::MEDIUM))
            .map(|tab| match slot {
                tab_drag::TabSlot::Moved(offset) => tab.left(gpui::px(offset)),
                tab_drag::TabSlot::Lifted { shift, .. } => tab.left(gpui::px(shift)),
                tab_drag::TabSlot::Rest => tab,
            })
            .map(|tab| {
                if pinned {
                    tab.flex_none().w(px(TAB_PINNED))
                } else {
                    tab.flex_initial()
                        .w(px(TAB_MAX))
                        .min_w(px(TAB_MIN))
                        .max_w(px(TAB_MAX))
                        .pl(px(12.))
                        .pr(px(6.))
                }
            })
            .children(card)
            .when(is_active && !lifted, |tab| {
                // The ring is drawn inside the edge, as the mock's inset shadow, and takes no room.
                tab.bg(ink.fill).shadow(vec![ink.shadow.clone()]).child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(TAB_RADIUS))
                        .border_1()
                        .border_color(ink.ring),
                )
            })
            .when(!is_active && !lifted, |tab| {
                tab.hover(move |style| style.bg(theme.hover).text_color(theme.text))
            })
            .child(
                gpui::canvas(
                    move |rect, _, _| {
                        bounds.borrow_mut().insert(key, rect);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .children(separator)
            .child(
                div()
                    .id(SharedString::from(format!("chat-tab-select-{key}")))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(7.))
                    .when(pinned, |select| select.justify_center())
                    .cursor_pointer()
                    .children(mark.map(|mark| div().flex_none().flex().child(mark)))
                    .when(!pinned, |select| select.child(title_line))
                    .when(pinned, |select| select.tooltip(crate::tooltip::text(title)))
                    .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                        // The release that ends a drag selects nothing.
                        if !event.is_keyboard() && std::mem::take(&mut this.tab_swallow) {
                            return;
                        }
                        this.select_tab(index, cx)
                    })),
            )
            .when(!pinned, |tab| {
                tab.child(
                    crate::motion::feedback(
                        div().id(SharedString::from(format!("chat-tab-close-{key}"))),
                        transparent_black(),
                        theme.hover,
                        theme.hover,
                        theme.motion,
                    )
                    .foreground(theme.muted, theme.text, theme.text)
                    .debug_selector(move || format!("tab-close-{index}"))
                    .flex_none()
                    .size(px(18.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .when(!is_active && !lifted, |close| {
                        close
                            .opacity(0.)
                            .group_hover(group.clone(), |style| style.opacity(1.))
                    })
                    // A press on × never starts a drag.
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .face(1., move |color, _| {
                        icons::icon(icons::CLOSE, px(12.), color).into_any_element()
                    })
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.close_tab(index, cx)),
                    ),
                )
            })
            .when(running && theme.motion, |tab| {
                tab.child(tab_gloss(key, theme))
            })
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_tab_menu(index, Some(event.position), window, cx);
                }),
            )
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    this.press_tab(index, event.position, window, cx)
                }),
            );
        if lifted {
            // Drawn over the tabs it passes, still inside the row.
            crate::motion::over(tab).into_any_element()
        } else if self.opening_tabs.contains(&key) {
            // An opening tab grows from nothing to its width.
            tab.with_animation(
                SharedString::from(format!("tab-open-{key}")),
                gpui::Animation::new(TAB_OPEN).with_easing(cubic_out),
                move |tab, grown| {
                    if grown < 1. {
                        tab.min_w(px(0.)).max_w(px(width * grown)).overflow_hidden()
                    } else {
                        tab
                    }
                },
            )
            .into_any_element()
        } else {
            tab.into_any_element()
        }
    }

    /// The tab menu over everything, where it was opened: the side panel's tab menu.
    fn tab_menu(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.tab_menu.as_ref()?;
        let index = self.tab_index(menu.key)?;
        let key = menu.key;
        let mut surface = crate::dropdown::surface(theme)
            .id("tab-menu")
            .debug_selector(|| "tab-menu".into())
            .w(px(TAB_MENU_WIDTH))
            .track_focus(&self.tab_menu_focus)
            .on_key_down(cx.listener(Self::tab_menu_key))
            .on_mouse_down_out(cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| {
                this.tab_menu = None;
                cx.notify();
            }));
        for (row, (action, enabled)) in self.tab_menu_rows(index).into_iter().enumerate() {
            if action.starts_group() {
                surface = surface.child(crate::dropdown::separator(theme));
            }
            let label = div().flex_1().min_w_0().child(action.label());
            let line = if enabled {
                crate::dropdown::row(SharedString::from(format!("tab-menu-{row}")), theme)
                    .h(px(TAB_MENU_ROW))
                    .debug_selector(move || format!("tab-menu-{row}"))
                    .child(label)
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.choose_tab_action(key, action, window, cx)
                    }))
                    .into_any_element()
            } else {
                crate::dropdown::item(theme)
                    .h(px(TAB_MENU_ROW))
                    .text_color(theme.muted)
                    .opacity(0.55)
                    .child(label)
                    .into_any_element()
            };
            let lit = menu.highlight == Some(row);
            surface = surface.child(
                div()
                    .rounded(px(crate::dropdown::MENU_ROW_RADIUS))
                    .when(lit, |row| row.bg(theme.hover))
                    .child(line),
            );
        }
        Some(
            gpui::deferred(
                gpui::anchored()
                    .position_mode(gpui::AnchoredPositionMode::Window)
                    .position(menu.at)
                    .snap_to_window_with_margin(px(8.))
                    .child(crate::motion::pop(
                        "tab-menu-enter",
                        crate::motion::POP_DROP,
                        surface,
                    )),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}

/// A title's fade at its end: from clear to the tab's fill.
pub(crate) fn tab_fade(fill: gpui::Hsla) -> gpui::Background {
    gpui::linear_gradient(
        90.,
        gpui::linear_color_stop(fill.opacity(0.), 0.),
        gpui::linear_color_stop(fill, 1.),
    )
}

/// The web's `cubicOut`, which tabs open and close with.
fn cubic_out(progress: f32) -> f32 {
    1. - (1. - progress).powi(3)
}

/// A closed tab shrinking away from its last width, fading as it goes.
fn closing_tab(tab: &ClosingTab, theme: Theme) -> AnyElement {
    let id = SharedString::from(format!("tab-closing-{}", tab.key));
    let width = tab.width;
    div()
        .id(id.clone())
        .flex_none()
        .h(px(TAB_HEIGHT))
        .flex()
        .items_center()
        .overflow_hidden()
        .rounded(px(TAB_RADIUS))
        .when(tab.active, |ghost| ghost.bg(tab_ink(theme).fill))
        .text_size(px(13.))
        .text_color(if tab.active {
            theme.text
        } else {
            tab_ink(theme).idle_text
        })
        .child(
            div()
                .flex_none()
                .pl(px(12.))
                .whitespace_nowrap()
                .child(tab.title.clone()),
        )
        .with_animation(
            id,
            gpui::Animation::new(TAB_CLOSE).with_easing(cubic_out),
            move |ghost, gone| ghost.w(width * (1. - gone)).opacity(1. - gone),
        )
        .into_any_element()
}

/// A running chat's tab: a soft band of light sweeping across and back every 1.8s, the web's
/// `.tab-gloss`.
fn tab_gloss(key: gpui::EntityId, theme: Theme) -> impl IntoElement {
    let ink = theme.text.opacity(0.14);
    let half = |from: gpui::Hsla, to: gpui::Hsla| {
        div().flex_1().h_full().bg(gpui::linear_gradient(
            100.,
            gpui::linear_color_stop(from, 0.),
            gpui::linear_color_stop(to, 1.),
        ))
    };
    let band = div()
        .absolute()
        .top_0()
        .bottom_0()
        .w(gpui::relative(0.36))
        .flex()
        .flex_row()
        .child(half(ink.opacity(0.), ink))
        .child(half(ink, ink.opacity(0.)))
        .with_animation(
            SharedString::from(format!("tab-gloss-{key}")),
            gpui::Animation::new(std::time::Duration::from_millis(3600)).repeat(),
            |band, turn| {
                // Across in the first half, back in the second, easing in and out each way.
                let sweep = if turn < 0.5 {
                    turn * 2.
                } else {
                    2. - turn * 2.
                };
                band.left(gpui::relative(
                    -0.68 + 2. * crate::motion::ease_in_out(sweep),
                ))
            },
        );
    div()
        .absolute()
        .inset_0()
        .rounded(px(TAB_RADIUS))
        .overflow_hidden()
        .child(band)
}

/// A 28px icon button on the chrome with a 14px icon: muted, lit on hover. `color` is its
/// resting colour.
pub(crate) fn chrome_button(
    id: &'static str,
    icon: &'static str,
    color: gpui::Hsla,
    theme: Theme,
) -> crate::motion::Feedback {
    chrome_icon_button(id, icon, 14., color, theme)
}

/// A 28px chrome button with an icon of `size`.
fn chrome_icon_button(
    id: &'static str,
    icon: &'static str,
    size: f32,
    color: gpui::Hsla,
    theme: Theme,
) -> crate::motion::Feedback {
    crate::motion::feedback(
        div().id(id),
        transparent_black(),
        theme.hover,
        theme.hover,
        theme.motion,
    )
    .foreground(color, theme.text, theme.text)
    .debug_selector(move || id.to_owned())
    .flex_none()
    .size(px(ROW))
    .rounded(px(RADIUS))
    .flex()
    .items_center()
    .justify_center()
    .cursor_pointer()
    .face(1., move |color, _| {
        icons::icon(icon, px(size), color).into_any_element()
    })
}

/// The working mark: a 12px ring whose accent quarter turns once every 0.9s. Reduced motion
/// keeps it still.
/// How finished work ended, for [`work_mark`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WorkEnd {
    Done,
    Failed,
    Stopped,
}

/// The mock's WorkMark, the lead of an agent's row (agents have no face): the running ring
/// while the work goes, then the ring closed around how it ended.
pub(crate) fn work_mark(
    theme: Theme,
    key: impl std::fmt::Display,
    end: Option<WorkEnd>,
) -> AnyElement {
    let (path, ink) = match end {
        None => return status_running(theme, key),
        Some(WorkEnd::Done) => (icons::MARK_DONE, theme.muted),
        Some(WorkEnd::Failed) => (icons::MARK_FAILED, theme.danger),
        Some(WorkEnd::Stopped) => (icons::MARK_STOPPED, theme.muted),
    };
    icons::icon(path, px(12.), ink).into_any_element()
}

pub(crate) fn status_running(theme: Theme, key: impl std::fmt::Display) -> AnyElement {
    let dark = theme.bg.l < 0.5;
    let track = gpui::svg()
        .path(icons::MARK_TRACK)
        .absolute()
        .inset_0()
        .size(px(12.))
        .text_color(theme.muted.opacity(if dark { 0.4 } else { 0.62 }));
    let arc = gpui::svg()
        .path(icons::MARK_ARC)
        .absolute()
        .inset_0()
        .size(px(12.))
        .text_color(theme.accent);
    let arc = if theme.motion {
        arc.with_animation(
            SharedString::from(format!("mark-running-{key}")),
            gpui::Animation::new(std::time::Duration::from_millis(900)).repeat(),
            |arc, turn| {
                arc.with_transformation(gpui::Transformation::rotate(gpui::percentage(turn)))
            },
        )
        .into_any_element()
    } else {
        arc.into_any_element()
    };
    div()
        .relative()
        .flex_none()
        .size(px(12.))
        .child(track)
        .child(arc)
        .into_any_element()
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The composer drawn last frame is the one the toast keeps clear of now.
        crate::toast::begin_frame();
        crate::panes::begin_frame(window);
        let theme = Theme::for_appearance(window.appearance());
        self.tab_drag_frame(window);
        if let Some(command) = self.pending_command.take() {
            self.execute(command, window, cx);
        }
        if self.focus_lost.is_none() {
            self.focus_lost = Some(cx.on_focus_lost(window, Self::take_back_focus));
        }
        if self.key_backstop.is_none() {
            let workspace = cx.entity().downgrade();
            let window_id = window.window_handle().window_id();
            self.key_backstop = Some(cx.intercept_keystrokes(move |event, window, cx| {
                if window.window_handle().window_id() == window_id {
                    Self::key_backstop(&workspace, event, window, cx);
                }
            }));
        }
        if !self.focus.contains_focused(window, cx) {
            window.focus(&self.home_focus(cx));
        }
        let visible_transcript = self
            .settings
            .is_none()
            .then(|| self.tabs[self.active].chat().map(|tab| tab.view.clone()))
            .flatten();
        if self.visible_transcript != visible_transcript {
            if let Some(previous) = self.visible_transcript.take() {
                previous.update(cx, |chat, cx| chat.set_transcript_visible(false, cx));
            }
            if let Some(next) = &visible_transcript {
                next.update(cx, |chat, cx| chat.set_transcript_visible(true, cx));
            }
            self.visible_transcript = visible_transcript;
        }
        // A page tab shows no composer or side panel; the next chat tab starts from that.
        if !matches!(self.tabs[self.active], OpenTab::Chat(_)) {
            crate::motion::show_page();
        }
        let body: AnyElement = match &self.tabs[self.active] {
            OpenTab::Chat(tab) => tab.view.clone().into_any_element(),
            OpenTab::Editor(entry) => entry.view.clone().into_any_element(),
            OpenTab::Dashboard { view, .. } => view.clone().into_any_element(),
            OpenTab::Scheduled { view, .. } => view.clone().into_any_element(),
        };
        let tab_panel = div().absolute().top_0().left_0().size_full().child(body);
        let progress = self
            .sidebar_slide
            .draw(self.sidebar_open, theme.motion, window);
        let sidebar_width = RAIL * progress;
        // The brand narrows from the rail to the collapsed width with the sidebar.
        let brand_width = COLLAPSED_BRAND + (RAIL - COLLAPSED_BRAND) * progress;
        // A new or reopened tab grows open; the tabs a window starts with are already open.
        let keys: std::collections::HashSet<_> = self.tabs.iter().map(OpenTab::key).collect();
        if let Some(drawn) = self.drawn_tabs.as_ref().filter(|_| theme.motion) {
            self.opening_tabs.extend(keys.difference(drawn).copied());
        }
        self.opening_tabs.retain(|key| keys.contains(key));
        self.tab_bounds
            .borrow_mut()
            .retain(|key, _| keys.contains(key));
        // A menu whose tab has gone goes with it.
        if let Some(menu) = &self.tab_menu {
            if !keys.contains(&menu.key) {
                self.tab_menu = None;
            }
        }
        self.drawn_tabs = Some(keys);
        self.follow_active_tab(theme.motion, window);
        // The title row sits over the inset panel; its tabs float on the chrome.
        let title_row = div()
            .debug_selector(|| "title-row".into())
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(TITLE_ROW))
            .flex()
            .flex_row()
            .child(self.brand(theme, brand_width, cx))
            .child(self.tab_strip(theme, cx));
        let mut content = div().mt(px(TITLE_ROW)).flex_1().min_h_0().flex().flex_row();
        if progress > 0. {
            content = content.child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(sidebar_width))
                    .h_full()
                    .overflow_hidden()
                    .child(crate::panes::region(
                        &self.sidebar_focus,
                        crate::panes::Kind::Plain,
                        theme.accent,
                        div()
                            .absolute()
                            .right_0()
                            .h_full()
                            .track_focus(&self.sidebar_focus)
                            .child(self.sidebar.clone()),
                    )),
            );
        }
        // A chat owns two independently framed surfaces. Other tabs have one.
        let frame = if matches!(self.tabs[self.active], OpenTab::Chat(_)) {
            div()
        } else {
            panel(theme).overflow_hidden()
        };
        content = content.child(
            frame
                .debug_selector(|| "content-panel".into())
                .flex_1()
                .min_w_0()
                .ml(px(PANEL_MARGIN))
                .mr(px(PANEL_MARGIN))
                .mb(px(PANEL_MARGIN))
                .relative()
                .child(tab_panel),
        );
        let mut root = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.chrome)
            .track_focus(&self.focus)
            .capture_any_mouse_down(|_, _, _| crate::panes::pointer())
            .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                // A new key-down ends the last shortcut's key-up watch.
                this.swallow_key_up = None;
                let key = &event.keystroke;
                // A held dismissal must not reach the next surface or cancel the run.
                if key.key == "escape" && event.is_held {
                    cx.stop_propagation();
                    return;
                }
                // Global model selection, pane moves and the leader run before the page.
                let global = crate::settings::resolve_shortcut(event, Default::default());
                if this.leader
                    || matches!(
                        global,
                        Resolution::LeaderPending
                            | Resolution::Action(
                                Action::SelectModel
                                    | Action::OpenDashboard
                                    | Action::FocusLeft
                                    | Action::FocusDown
                                    | Action::FocusUp
                                    | Action::FocusRight
                            )
                    )
                {
                    this.on_key_down(event, window, cx);
                }
            }))
            .on_key_down(cx.listener(Self::on_key_down))
            .capture_key_up(cx.listener(|this, event: &gpui::KeyUpEvent, _, cx| {
                if this.swallow_key_up.as_deref() == Some(event.keystroke.key.as_str()) {
                    key_trace(|| {
                        format!("key-trace-up: {} kept from the page", event.keystroke.key)
                    });
                    this.swallow_key_up = None;
                    cx.stop_propagation();
                }
            }))
            .child(content)
            .child(title_row)
            .children(self.tab_menu(theme, cx));
        if self.leader {
            let workspace = cx.entity().downgrade();
            let panel = self
                .active_chat()
                .and_then(|chat| chat.read(cx).panel_shows(cx));
            root = root.child(navigation::leader_menu(
                theme,
                panel,
                move |command, window, cx| {
                    let _ = workspace.update(cx, |this, cx| {
                        this.cancel_leader();
                        this.execute(command, window, cx);
                        cx.notify();
                    });
                },
            ));
        }
        if let Some((palette, _)) = &self.palette {
            root = root.child(palette.clone());
        }
        if let Some((search, _)) = &self.search {
            root = root.child(search.clone());
        }
        if let Some((call, _)) = &self.call {
            root = root.child(call.clone());
        }
        if let Some((saved_files, _)) = &self.saved_files {
            root = root.child(saved_files.clone());
        }
        if let Some((settings, _)) = &self.settings {
            root = root.child(settings.clone());
        }
        if let Some((setup, _)) = &self.setup {
            root = root.child(setup.clone());
        }
        root.children(self.tab_drag_listeners(cx))
            .child(self.toast.clone())
    }
}

/// With KANTO_KEY_TRACE set, every key the window gets is written to stderr with where focus was,
/// so a capture can tell a key that never reached the app from one the app dropped.
fn key_trace(line: impl FnOnce() -> String) {
    if key_tracing() {
        eprintln!("{}", line());
    }
}

fn key_tracing() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("KANTO_KEY_TRACE").is_some())
}

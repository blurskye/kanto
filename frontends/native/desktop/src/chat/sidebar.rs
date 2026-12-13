//! Chat-local tool tabs. Editors and terminals retain their state while another tab is shown.

use super::{
    browser::{BrowserEvent, BrowserView, Controls},
    command_output::CommandOutput,
    desktop::DesktopTab,
};
use crate::{
    editor::{terminal::TerminalView, EditorTab},
    icons,
    live::Live,
    net,
    session::Session,
    settings::bot_place::{BotPlace, PlaceEvent, PlaceKind},
    theme::{px, Theme},
};
use gpui::{
    div, prelude::*, AnyElement, ClickEvent, Context, CursorStyle, Entity, EventEmitter,
    FocusHandle, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Render, SharedString, Subscription, Task, Window,
};
use kanto_client::bots::BotConnection;
use kanto_contracts::{bots::Bot, browser::BrowserSessionView};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

mod tabs;
use tabs::{ClosedTab, PanelLayout, TabMenu};

/// A terminal and a desktop belong to the chat, which exists once its first message is sent.
const FIRST_MESSAGE: &str = "Starts after your first message";

pub enum SidebarEvent {
    Close,
    Quote(String),
    /// The face of the bot that started this project chat: its page.
    EditBot(String),
    /// A row of a bot's place list: the chat, schedule or project it names.
    Place(PlaceEvent),
    /// A browser tab's Manage profiles…: Settings › Browser.
    BrowserSettings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarTab {
    Browser,
    Terminal,
    Editor,
    Desktop,
    /// A background command's output. The agent bar opens it; the picker never lists it.
    Command,
    /// A bot chat's place lists (mock workbench/bot/PlaceLists.svelte): its chats, its projects
    /// and its schedules. Only a bot chat's picker offers them, after the tools.
    Chats,
    Projects,
    Activity,
    /// A blank tab (New tab to the right, the column's + New tab): it lists the kinds, and the
    /// one picked opens in its place.
    New,
}

impl SidebarTab {
    const ALL: [Self; 4] = [Self::Browser, Self::Terminal, Self::Editor, Self::Desktop];

    const PLACES: [Self; 3] = [Self::Chats, Self::Projects, Self::Activity];

    /// The place list a tab shows; none for a tool.
    fn place(self) -> Option<PlaceKind> {
        match self {
            Self::Chats => Some(PlaceKind::Chats),
            Self::Projects => Some(PlaceKind::Projects),
            Self::Activity => Some(PlaceKind::Activity),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Browser => "Browser",
            Self::Terminal => "Terminal",
            Self::Editor => "Editor",
            Self::Desktop => "Desktop",
            Self::Command => "Terminal",
            Self::Chats => "Chats",
            Self::Projects => "Projects",
            Self::Activity => "Activity",
            Self::New => "New tab",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Browser => icons::TOOL_FETCH,
            Self::Terminal => icons::TOOL_COMMAND,
            Self::Editor => icons::CODE,
            Self::Desktop => icons::MONITOR,
            Self::Command => icons::TOOL_COMMAND,
            Self::Chats => icons::KIT_CHAT,
            Self::Projects => icons::KIT_FOLDER,
            Self::Activity => icons::KIT_ACTIVITY,
            Self::New => icons::PLUS,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Browser => "B",
            Self::Terminal => "T",
            Self::Editor => "E",
            Self::Desktop => "D",
            Self::Command | Self::New => "",
            Self::Chats => "C",
            Self::Projects => "P",
            Self::Activity => "A",
        }
    }
}

struct Tab {
    focus: FocusHandle,
    pointer_focus: bool,
    kind: SidebarTab,
    /// Pinned tabs stand first, drawn as their icon, and Close other tabs leaves them.
    pinned: bool,
    editor: Option<Entity<EditorTab>>,
    browser: Option<Entity<BrowserView>>,
    terminal: Option<Entity<TerminalView>>,
    command: Option<Entity<CommandOutput>>,
    desktop: Option<Entity<DesktopTab>>,
    close_requested: bool,
    /// A blank tab opened beside a browser tab: the profile a browser opened in it takes.
    profile: Option<String>,
}

impl Tab {
    fn new(kind: SidebarTab, cx: &mut gpui::App) -> Self {
        Self {
            focus: cx.focus_handle(),
            pointer_focus: false,
            kind,
            pinned: false,
            editor: None,
            browser: None,
            terminal: None,
            command: None,
            desktop: None,
            close_requested: false,
            profile: None,
        }
    }

    fn feedback(
        &self,
        index: usize,
        active: bool,
        theme: Theme,
        window: &Window,
    ) -> crate::motion::Feedback {
        let keyboard_focus = self.focus.is_focused(window) && !self.pointer_focus;
        // The selected tab stays a card (the keyboard's ring goes on it); another tab the keyboard
        // is on is lit as hovered.
        let fill = crate::workspace::tab_ink(theme).fill;
        let normal = if active {
            fill
        } else if keyboard_focus {
            theme.hover
        } else {
            gpui::transparent_black()
        };
        let hover = if active { fill } else { theme.hover };
        crate::motion::feedback(
            div()
                .id(("surface-tab", index))
                .group("workbench-tab")
                .track_focus(&self.focus),
            normal,
            hover,
            hover,
            false, // The mock's tab container has no transition.
        )
    }
}

pub struct ChatSidebar {
    session: Session,
    browser_controls: Controls,
    browser_seen: HashMap<String, (u64, u64, Vec<u32>)>,
    browser_deferred: HashMap<String, BrowserSessionView>,
    chat_id: Option<i64>,
    folder: Option<String>,
    tabs: Vec<Tab>,
    /// Each other chat's tabs, which tab it showed and its closed tabs, kept while another chat
    /// shows here.
    parked: HashMap<Option<i64>, Parked>,
    /// What Reopen closed tab brings back in this chat, the last closed on top.
    closed: Vec<ClosedTab>,
    tab_menu: Option<TabMenu>,
    tab_menu_focus: FocusHandle,
    /// Each tab's box as last drawn, for a menu opened from the keyboard.
    tab_bounds: Rc<RefCell<HashMap<usize, gpui::Bounds<gpui::Pixels>>>>,
    /// A layout change not saved yet (the column dragged, vertical tabs switched).
    layout_edit: Option<PanelLayout>,
    /// The strip giving way to the column (1) or back (0).
    layout_slide: crate::motion::Slide,
    /// The column's edge being dragged: where the pointer went down and the width then.
    column_drag: Option<(f32, f32)>,
    editors: HashMap<(Option<i64>, Option<String>), Vec<Tab>>,
    stopping_tabs: HashMap<(Option<i64>, Option<String>), Vec<Tab>>,
    visible: bool,
    active: Option<usize>,
    menu: bool,
    menu_cursor: usize,
    width: Option<f32>,
    drag: Option<(f32, f32)>,
    focus: FocusHandle,
    separator_focus: FocusHandle,
    new_focus: FocusHandle,
    picker_focus: [FocusHandle; 7],
    menu_return: Option<FocusHandle>,
    max_width: f32,
    focus_on_render: bool,
    /// A bot chat's bots: the one that started this project chat, or the chat's own. Empty for
    /// any other chat.
    place_bots: Vec<String>,
    /// The bot started this project chat: its face opens its page.
    place_started: bool,
    /// Whose place shows; a group's faces pick it.
    who: Option<String>,
    /// The bots, for the faces and the place lists.
    bots: Vec<Bot>,
    bots_read: Option<Task<()>>,
    place: Option<(Entity<BotPlace>, [Subscription; 2])>,
    place_live: Option<Entity<Live>>,
    /// The checked face of a group, the one stop the faces take in Tab order.
    who_focus: FocusHandle,
}

/// A chat's tabs while another chat shows in the panel.
#[derive(Default)]
struct Parked {
    tabs: Vec<Tab>,
    active: Option<usize>,
    closed: Vec<ClosedTab>,
}

impl EventEmitter<SidebarEvent> for ChatSidebar {}

impl ChatSidebar {
    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        Self {
            session,
            browser_controls: Controls::default(),
            browser_seen: HashMap::new(),
            browser_deferred: HashMap::new(),
            chat_id: None,
            folder: None,
            tabs: Vec::new(),
            parked: HashMap::new(),
            closed: Vec::new(),
            tab_menu: None,
            tab_menu_focus: cx.focus_handle(),
            tab_bounds: Default::default(),
            layout_edit: None,
            layout_slide: crate::motion::Slide::with_duration(
                PanelLayout::saved().vertical,
                tabs::SWITCH,
            ),
            column_drag: None,
            editors: HashMap::new(),
            stopping_tabs: HashMap::new(),
            visible: true,
            active: None,
            menu: false,
            menu_cursor: 0,
            width: None,
            drag: None,
            focus: cx.focus_handle(),
            separator_focus: cx.focus_handle(),
            new_focus: cx.focus_handle(),
            picker_focus: std::array::from_fn(|_| cx.focus_handle()),
            menu_return: None,
            max_width: 360.,
            focus_on_render: true,
            place_bots: Vec::new(),
            place_started: false,
            who: None,
            bots: Vec::new(),
            bots_read: None,
            place: None,
            place_live: None,
            who_focus: cx.focus_handle(),
        }
    }

    /// A bot chat's bots, as the chat says: the one that started this project chat (`started`),
    /// or the chat's own; empty for any other chat. `lead` shows first in a group.
    pub(crate) fn set_place(
        &mut self,
        live: Entity<Live>,
        bots: Vec<String>,
        started: bool,
        lead: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.place_live = Some(live);
        if self.place_bots == bots && self.place_started == started {
            return;
        }
        self.place_bots = bots;
        self.place_started = started;
        if self.place_bots.is_empty() {
            self.who = None;
            self.place = None;
            self.drop_place_tabs(cx);
            cx.notify();
            return;
        }
        let who = self
            .who
            .clone()
            .filter(|who| self.place_bots.contains(who))
            .or(lead.filter(|lead| self.place_bots.contains(lead)))
            .unwrap_or_else(|| self.place_bots[0].clone());
        self.show_who(who, cx);
        if self
            .place_bots
            .iter()
            .any(|id| !self.bots.iter().any(|bot| &bot.id == id))
        {
            self.read_bots(cx);
        }
    }

    /// The bots' names and looks. Quiet on failure: no faces and no lists until the chat's bots
    /// change.
    fn read_bots(&mut self, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        self.bots_read = Some(net::run_owned(
            cx,
            async move { connection.bots().await },
            |this: &mut Self, result, cx| {
                this.bots_read = None;
                let Ok(bots) = result else {
                    return;
                };
                this.bots = bots;
                match this.who.clone() {
                    // A bot removed since: its place is gone, and its tabs with it.
                    Some(who) if !this.bots.iter().any(|bot| bot.id == who) => {
                        this.place = None;
                        this.drop_place_tabs(cx);
                    }
                    Some(who) => this.make_place(&who, cx),
                    None => {}
                }
                cx.notify();
            },
        ));
    }

    /// Shows this member's place; Terminal and Editor stay in the chat's project.
    fn show_who(&mut self, who: String, cx: &mut Context<Self>) {
        self.make_place(&who, cx);
        self.who = Some(who);
        cx.notify();
    }

    fn make_place(&mut self, who: &str, cx: &mut Context<Self>) {
        if self
            .place
            .as_ref()
            .is_some_and(|(place, _)| place.read(cx).bot_id() == who)
        {
            return;
        }
        let bot = self.bots.iter().find(|bot| bot.id == who).cloned();
        let (Some(bot), Some(live)) = (bot, self.place_live.clone()) else {
            self.place = None;
            return;
        };
        let session = self.session.clone();
        let place = cx.new(|cx| BotPlace::new(session, live, bot, cx));
        let subscriptions = [
            cx.observe(&place, |_, _, cx| cx.notify()),
            cx.subscribe(&place, |_, _, event: &PlaceEvent, cx| {
                cx.emit(SidebarEvent::Place(event.clone()))
            }),
        ];
        self.place = Some((place, subscriptions));
    }

    /// Without a bot place, its tabs would show nothing.
    fn drop_place_tabs(&mut self, cx: &mut Context<Self>) {
        for index in (0..self.tabs.len()).rev() {
            if self.tabs[index].kind.place().is_some() {
                self.remove_tab(index, cx);
            }
        }
    }

    /// The kinds the picker offers: a bot chat's place lists come after the tools.
    fn kinds(&self) -> Vec<SidebarTab> {
        let mut kinds = SidebarTab::ALL.to_vec();
        if !self.place_bots.is_empty() {
            kinds.extend(SidebarTab::PLACES);
        }
        kinds
    }

    /// A group's arrows move whose place shows, and keep focus on the checked face.
    fn who_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.place_bots.len();
        let step = match event.keystroke.key.as_str() {
            "right" | "down" => 1,
            "left" | "up" => count - 1,
            _ => return,
        };
        let Some(at) = self
            .who
            .as_ref()
            .and_then(|who| self.place_bots.iter().position(|id| id == who))
        else {
            return;
        };
        let next = self.place_bots[(at + step) % count].clone();
        self.show_who(next, cx);
        window.focus(&self.who_focus);
        cx.stop_propagation();
    }

    /// A group's faces at the start of the tab row pick whose place shows; the face of the bot
    /// that started a project chat opens its page. Bots only: an agent has no face.
    fn faces(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let who = self.who.clone()?;
        let group = self.place_bots.len() > 1;
        if !group && !self.place_started {
            return None;
        }
        let mut row = div()
            .flex()
            .items_center()
            .gap(px(2.))
            .flex_none()
            .h_full()
            .pl(px(10.))
            .pr(px(4.));
        for (index, id) in self.place_bots.iter().enumerate() {
            let Some(bot) = self.bots.iter().find(|bot| &bot.id == id) else {
                continue;
            };
            let checked = group && *id == who;
            let id = id.clone();
            // Group faces say whose they are; the one face says where it leads.
            let tip = if group {
                bot.name.clone()
            } else {
                format!("Open {}'s page", bot.name)
            };
            let mut face = div()
                .id(("panel-face", index))
                .size(px(28.))
                .flex_none()
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .when(checked, |face| face.shadow(ring(theme.text)))
                .when(!checked, |face| {
                    face.hover(move |style| style.shadow(ring(theme.line)))
                })
                .tooltip(crate::tooltip::text(tip))
                .child(crate::avatar::avatar(
                    ("panel-face-look", index),
                    crate::avatar::Look::of(bot),
                    22.,
                    theme,
                ));
            if group {
                face = face
                    .when(checked, |face| {
                        face.track_focus(&self.who_focus)
                            .focus(move |style| style.shadow(ring(theme.accent)))
                    })
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.show_who(id.clone(), cx)
                        }),
                    )
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        this.who_key(event, window, cx)
                    }));
            } else {
                face = face.on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                    cx.emit(SidebarEvent::EditBot(id.clone()))
                }));
            }
            row = row.child(face);
        }
        Some(row.into_any_element())
    }

    /// A place tab's list, from whose place shows.
    fn place_list(&self, kind: SidebarTab, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        match (&self.place, kind.place()) {
            (Some((place, _)), Some(kind)) => {
                place.update(cx, |place, cx| place.list(kind, theme, cx))
            }
            _ => div().into_any_element(),
        }
    }

    pub fn set_chat(
        &mut self,
        chat_id: Option<i64>,
        folder: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.chat_id == chat_id && self.folder == folder {
            return;
        }
        self.stop_terminal(cx);
        self.tab_menu = None;
        let previous = (self.chat_id, self.folder.clone());
        // The chat's project arriving after it opens keeps its tabs on screen.
        let same_chat = self.chat_id == chat_id;
        let shown = self.active.map(|index| self.tabs[index].focus.clone());
        let mut kept = Vec::new();
        for tab in self.tabs.drain(..) {
            if !same_chat {
                if let Some(browser) = &tab.browser {
                    browser.update(cx, |view, _| view.deactivate());
                }
                if let Some(desktop) = &tab.desktop {
                    desktop.update(cx, |view, cx| view.set_shown(false, cx));
                }
            }
            let stopping = tab
                .browser
                .as_ref()
                .is_some_and(|browser| browser.read(cx).closing())
                || tab
                    .terminal
                    .as_ref()
                    .is_some_and(|terminal| !terminal.read(cx).stopped());
            if stopping {
                self.stopping_tabs
                    .entry(previous.clone())
                    .or_default()
                    .push(tab);
            } else if tab.terminal.is_none() && tab.command.is_none() {
                // The chat keeps its tabs for when it shows again: its pages, editors, desktop and
                // lists. A shell stops and a command's output stops being read, as before.
                kept.push(tab);
            }
        }
        let shown = shown.and_then(|focus| kept.iter().position(|tab| tab.focus == focus));
        let leaving = Parked {
            tabs: kept,
            active: shown,
            closed: std::mem::take(&mut self.closed),
        };
        let parked = if same_chat {
            leaving
        } else {
            match self.parked.remove(&chat_id) {
                Some(parked) => {
                    self.parked.insert(previous.0, leaving);
                    parked
                }
                // A new chat's tabs go with it once it is saved.
                None if previous.0.is_none() => leaving,
                None => {
                    self.parked.insert(previous.0, leaving);
                    Parked::default()
                }
            }
        };
        self.chat_id = chat_id;
        self.folder = folder;
        self.browser_seen.clear();
        self.browser_deferred.clear();
        let key = (self.chat_id, self.folder.clone());
        self.tabs = parked.tabs;
        self.closed = parked.closed;
        self.tabs
            .extend(self.stopping_tabs.remove(&key).unwrap_or_default());
        self.active = parked.active.or((!self.tabs.is_empty()).then_some(0));
        self.sync_surface(cx);
    }

    pub(crate) fn request_focus(&mut self) {
        self.focus_on_render = true;
    }

    pub(crate) fn focus_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.kind == SidebarTab::Browser)
        {
            self.select(index, cx);
        } else {
            self.open(SidebarTab::Browser, cx);
        }
        if let Some(browser) = self.active.and_then(|i| self.tabs[i].browser.as_ref()) {
            browser.update(cx, |view, cx| view.focus_address(window, cx));
        }
    }

    fn command_tab(
        &mut self,
        job: kanto_contracts::tools::project::BackgroundJob,
        cx: &mut Context<Self>,
    ) -> Tab {
        let session = self.session.clone();
        let command = cx.new(|cx| CommandOutput::new(session, job, cx));
        Tab {
            command: Some(command),
            ..Tab::new(SidebarTab::Command, cx)
        }
    }

    /// Shows a new tab: in place of the blank tab on screen, else at the end.
    fn place_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        match self
            .active
            .filter(|index| self.tabs[*index].kind == SidebarTab::New)
        {
            Some(index) => {
                let pinned = self.tabs[index].pinned;
                if let (Some(profile), Some(browser)) =
                    (self.tabs[index].profile.take(), &tab.browser)
                {
                    browser.update(cx, |view, _| view.ask_profile(profile));
                }
                self.tabs[index] = Tab { pinned, ..tab };
            }
            None => {
                self.tabs.push(tab);
                self.active = Some(self.tabs.len() - 1);
            }
        }
        self.menu = false;
        self.sync_surface(cx);
    }

    /// Whether the panel lists the kinds to open: no tab, or a blank one, on screen.
    fn picking(&self) -> bool {
        self.selected().is_none_or(|kind| kind == SidebarTab::New)
    }

    fn dismiss_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = false;
        if let Some(focus) = self.menu_return.take() {
            window.focus(&focus);
        } else {
            window.focus(&self.new_focus);
        }
        cx.notify();
    }

    fn show_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // With no tabs the panel's own list takes the shortcut instead of a second copy of it.
        if self.tabs.is_empty() {
            self.focus_surface(window, cx);
            return;
        }
        self.menu_return = window.focused(cx);
        self.menu = true;
        self.menu_cursor = 0;
        window.focus(&self.focus);
        cx.notify();
    }

    fn selected(&self) -> Option<SidebarTab> {
        self.active
            .and_then(|index| self.tabs.get(index))
            .map(|tab| tab.kind)
    }

    /// The tab on screen; none while the new-tab picker shows.
    pub(super) fn shown(&self) -> Option<SidebarTab> {
        if self.menu {
            None
        } else {
            self.selected()
        }
    }

    /// The leader's Website and Editor keys, on the tab on screen.
    pub(super) fn page_command(
        &mut self,
        command: crate::navigation::Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::navigation::Command;
        if self.menu {
            return;
        }
        let Some(tab) = self.active.and_then(|index| self.tabs.get(index)) else {
            return;
        };
        match command {
            Command::PageBack | Command::PageForward | Command::PageReload => {
                let key = match command {
                    Command::PageBack => "Alt+ArrowLeft",
                    Command::PageForward => "Alt+ArrowRight",
                    _ => "F5",
                };
                if let Some(browser) = tab.browser.clone() {
                    browser.update(cx, |view, cx| view.press_toolbar(key, cx));
                }
            }
            _ => {
                if let Some(editor) = tab.editor.clone() {
                    editor.update(cx, |editor, cx| editor.leader_command(command, window, cx));
                }
            }
        }
    }

    /// The shown tab goes out of sight: its browser pauses and its desktop stops being read.
    pub(super) fn pause_surface(&self, cx: &mut Context<Self>) {
        let tab = self.active.and_then(|index| self.tabs.get(index));
        if let Some(browser) = tab.and_then(|tab| tab.browser.as_ref()) {
            browser.update(cx, |view, _| view.deactivate());
        }
        if let Some(desktop) = tab.and_then(|tab| tab.desktop.as_ref()) {
            desktop.update(cx, |view, cx| view.set_shown(false, cx));
        }
    }

    pub(super) fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible == visible {
            return;
        }
        if !visible {
            self.pause_surface(cx);
        }
        self.visible = visible;
        self.sync_surface(cx);
    }

    fn sync_surface(&mut self, cx: &mut Context<Self>) {
        if self.visible {
            let tab = self.active.and_then(|index| self.tabs.get(index));
            if let Some(browser) = tab.and_then(|tab| tab.browser.as_ref()) {
                browser.update(cx, |view, cx| view.activate(cx));
            }
            if let Some(desktop) = tab.and_then(|tab| tab.desktop.as_ref()) {
                desktop.update(cx, |view, cx| view.set_shown(true, cx));
            }
        }
        cx.notify();
    }

    fn open(&mut self, kind: SidebarTab, cx: &mut Context<Self>) {
        // Desktop has one tab, which picking again goes to; a stopped desktop starts again.
        let single = kind == SidebarTab::Desktop || kind.place().is_some();
        if let Some(index) = self.tabs.iter().position(|tab| single && tab.kind == kind) {
            // A blank tab it was picked in has nothing left to show.
            if let Some(blank) = self
                .active
                .filter(|blank| self.tabs[*blank].kind == SidebarTab::New)
            {
                self.remove_tab(blank, cx);
            }
            let index = self
                .tabs
                .iter()
                .position(|tab| tab.kind == kind)
                .unwrap_or(index);
            self.select(index, cx);
            if let Some(desktop) = &self.tabs[index].desktop {
                desktop.update(cx, |view, cx| view.start(cx));
            }
            return;
        }
        self.pause_surface(cx);
        let tab = self.make_tab(kind, true, cx);
        self.place_tab(tab, cx);
    }

    /// A new tab of a kind. An editor comes back from the chat's closed editors with its files
    /// when `saved` allows.
    fn make_tab(&mut self, kind: SidebarTab, saved: bool, cx: &mut Context<Self>) -> Tab {
        if kind == SidebarTab::Editor && saved {
            let key = (self.chat_id, self.folder.clone());
            if let Some(editors) = self.editors.get_mut(&key) {
                let tab = editors.pop();
                if editors.is_empty() {
                    self.editors.remove(&key);
                }
                if let Some(tab) = tab {
                    return tab;
                }
            }
        }
        let editor = if kind == SidebarTab::Editor {
            self.folder.clone().map(|folder| {
                let session = self.session.clone();
                let chat = self.chat_id;
                cx.new(|cx| EditorTab::for_chat(session, folder, chat, cx))
            })
        } else {
            None
        };
        let terminal = if kind == SidebarTab::Terminal {
            self.folder.clone().zip(self.chat_id).map(|(folder, chat)| {
                let session = self.session.clone();
                let terminal = cx.new(|cx| {
                    TerminalView::new(
                        session,
                        folder,
                        Some(chat),
                        "Send a message first; the terminal needs a saved chat.",
                        cx,
                    )
                });
                cx.observe(&terminal, |sidebar, terminal, cx| {
                    let view = terminal.read(cx);
                    let stopped = view.stopped();
                    let closing = view.closing();
                    if let Some(index) = sidebar.tabs.iter().position(|tab| {
                        tab.close_requested && tab.terminal.as_ref() == Some(&terminal)
                    }) {
                        if stopped {
                            let active = sidebar.active == Some(index);
                            sidebar.remove_tab(index, cx);
                            sidebar.focus_on_render |= active && sidebar.visible;
                        } else if !closing {
                            sidebar.tabs[index].close_requested = false;
                        }
                    } else if stopped {
                        sidebar.stopping_tabs.retain(|_, tabs| {
                            tabs.retain(|tab| tab.terminal.as_ref() != Some(&terminal));
                            !tabs.is_empty()
                        });
                    }
                })
                .detach();
                terminal
            })
        } else {
            None
        };
        let browser = (kind == SidebarTab::Browser).then(|| self.browser(String::new(), cx));
        let desktop = self
            .chat_id
            .filter(|_| kind == SidebarTab::Desktop)
            .map(|chat| self.desktop(chat, cx));
        Tab {
            editor,
            terminal,
            browser,
            desktop,
            ..Tab::new(kind, cx)
        }
    }

    /// The chat's own desktop, started as its tab opens.
    fn desktop(&self, chat: i64, cx: &mut Context<Self>) -> Entity<DesktopTab> {
        let session = self.session.clone();
        let desktop = cx.new(|cx| DesktopTab::new(session, chat, cx));
        desktop.update(cx, |view, cx| view.start(cx));
        desktop
    }

    fn browser(&self, profile: String, cx: &mut Context<Self>) -> Entity<BrowserView> {
        let session = self.session.clone();
        let controls = self.browser_controls.clone();
        let browser = cx.new(|cx| BrowserView::with_profile(session, profile, controls, cx));
        let chat = self.chat_id;
        browser.update(cx, |view, _| view.use_panel_tab(chat));
        cx.observe(&browser, |this, browser, cx| {
            let profile = browser.read(cx).binding().0.to_owned();
            this.finish_browser_binding(&profile, cx);
            cx.notify();
        })
        .detach();
        cx.subscribe(&browser, |this, browser, event, cx| match event {
            BrowserEvent::Profile(profile) if this.visible => {
                this.pause_surface(cx);
                let browser = this.browser(profile.clone(), cx);
                this.tabs.push(Tab {
                    browser: Some(browser),
                    ..Tab::new(SidebarTab::Browser, cx)
                });
                this.active = Some(this.tabs.len() - 1);
                this.focus_on_render = true;
                this.sync_surface(cx);
            }
            BrowserEvent::Profile(_) => {}
            BrowserEvent::ManageProfiles => cx.emit(SidebarEvent::BrowserSettings),
            BrowserEvent::View(view)
                if this
                    .tabs
                    .iter()
                    .any(|tab| tab.browser.as_ref() == Some(&browser)) =>
            {
                this.sync_browser(view, cx);
            }
            BrowserEvent::View(_) => {}
            BrowserEvent::Closed => {
                if let Some(index) = this
                    .tabs
                    .iter()
                    .position(|tab| tab.browser.as_ref() == Some(&browser))
                {
                    let active = this.active == Some(index);
                    this.remove_tab(index, cx);
                    this.focus_on_render |= active && this.visible;
                } else {
                    this.stopping_tabs.retain(|_, tabs| {
                        tabs.retain(|tab| tab.browser.as_ref() != Some(&browser));
                        !tabs.is_empty()
                    });
                }
            }
            BrowserEvent::CloseRefused => {
                if this.visible {
                    if let Some(index) = this
                        .tabs
                        .iter()
                        .position(|tab| tab.browser.as_ref() == Some(&browser))
                    {
                        this.select(index, cx);
                    }
                }
            }
            BrowserEvent::Quote(text) => {
                if this
                    .active
                    .and_then(|index| this.tabs.get(index))
                    .and_then(|tab| tab.browser.as_ref())
                    == Some(&browser)
                {
                    cx.emit(SidebarEvent::Quote(text.clone()));
                }
            }
        })
        .detach();
        browser
    }

    fn browser_binding_pending(&self, profile: &str, cx: &gpui::App) -> bool {
        self.tabs
            .iter()
            .filter_map(|tab| tab.browser.as_ref())
            .any(|browser| browser.read(cx).binding_pending(profile))
    }

    fn finish_browser_binding(&mut self, profile: &str, cx: &mut Context<Self>) {
        if self.browser_deferred.contains_key(profile) && !self.browser_binding_pending(profile, cx)
        {
            if let Some(view) = self.browser_deferred.remove(profile) {
                self.sync_browser(&view, cx);
            }
        }
    }

    fn sync_browser(&mut self, view: &BrowserSessionView, cx: &mut Context<Self>) {
        let pending = self.browser_binding_pending(&view.profile, cx);
        let deferred = self.browser_deferred.remove(&view.profile);
        let view = deferred
            .as_ref()
            .filter(|saved| saved.session == view.session && saved.revision > view.revision)
            .unwrap_or(view);
        let previous = self
            .browser_seen
            .get(&view.profile)
            .filter(|(session, _, _)| *session == view.session);
        if previous.is_some_and(|(_, revision, _)| *revision > view.revision) {
            return;
        }
        let previous = previous.map(|(_, _, ids)| ids.clone());
        let selected = self
            .active
            .and_then(|index| self.tabs.get(index))
            .and_then(|tab| tab.browser.as_ref())
            .and_then(|browser| {
                let (profile, id) = browser.read(cx).binding();
                (profile == view.profile).then_some(id).flatten()
            });
        // The first view is a baseline, not permission to adopt another window's pages.
        if pending && previous.is_some() {
            self.browser_deferred
                .insert(view.profile.clone(), view.clone());
        }
        if let Some(seen) = &previous {
            if !pending {
                for remote in &view.tabs {
                    let bound =
                        self.tabs
                            .iter()
                            .filter_map(|tab| tab.browser.as_ref())
                            .any(|browser| {
                                browser.read(cx).binding()
                                    == (view.profile.as_str(), Some(remote.id))
                            });
                    if seen.contains(&remote.id) || bound {
                        continue;
                    }
                    let browser = self.browser(view.profile.clone(), cx);
                    browser.update(cx, |browser, cx| browser.bind(view.clone(), remote.id, cx));
                    self.tabs.push(Tab {
                        browser: Some(browser),
                        ..Tab::new(SidebarTab::Browser, cx)
                    });
                    if self.visible && remote.opener.is_some() && remote.opener == selected {
                        self.select(self.tabs.len() - 1, cx);
                        self.focus_on_render = true;
                    }
                }
            }
        }
        if previous.is_none() || !pending {
            self.browser_seen.insert(
                view.profile.clone(),
                (
                    view.session,
                    view.revision,
                    view.tabs.iter().map(|tab| tab.id).collect(),
                ),
            );
        }
        for tab in &self.tabs {
            if let Some(browser) = &tab.browser {
                if browser.read(cx).binding().0 == view.profile {
                    browser.update(cx, |browser, cx| browser.apply_view(view.clone(), cx));
                }
            }
        }
        cx.notify();
    }

    pub(super) fn add_browser_selection(&self, window: &Window, cx: &mut Context<Self>) -> bool {
        self.active
            .and_then(|index| self.tabs.get(index))
            .and_then(|tab| tab.browser.as_ref())
            .is_some_and(|browser| {
                browser.update(cx, |browser, cx| browser.quote_with_shortcut(window, cx))
            })
    }

    pub(super) fn selection_for_chat(
        &self,
        window: &Window,
        cx: &gpui::App,
    ) -> Option<kanto_frontend_shared::conversations::chips::ChipKind> {
        let tab = self.tabs.get(self.active?)?;
        if let Some(editor) = &tab.editor {
            editor.read(cx).selection_for_chat(window, cx)
        } else {
            tab.terminal.as_ref()?.read(cx).selection_for_chat(window)
        }
    }

    pub(crate) fn contains_focus(&self, window: &Window, cx: &gpui::App) -> bool {
        self.focus.contains_focused(window, cx)
    }

    pub(crate) fn tab_command(
        &mut self,
        command: crate::navigation::Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::navigation::Command;
        match command {
            Command::NewTab => self.show_menu(window, cx),
            Command::CloseTab => {
                if let Some(index) = self.active {
                    self.close(index, cx);
                }
                self.focus_surface(window, cx);
            }
            Command::PreviousTab | Command::NextTab => {
                if !self.tabs.is_empty() {
                    let index = self.active.unwrap_or(0);
                    let step = if command == Command::PreviousTab {
                        self.tabs.len() - 1
                    } else {
                        1
                    };
                    self.select((index + step) % self.tabs.len(), cx);
                    self.focus_surface(window, cx);
                }
            }
            _ => {}
        }
    }

    pub(super) fn resume_browser(&self, cx: &mut Context<Self>) {
        if let Some(browser) = self
            .active
            .and_then(|index| self.tabs.get(index))
            .and_then(|tab| tab.browser.as_ref())
        {
            browser.update(cx, |view, cx| view.activate(cx));
        }
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.active != Some(index) {
            self.pause_surface(cx);
            self.active = Some(index);
        }
        self.menu = false;
        self.sync_surface(cx);
    }

    fn close(&mut self, index: usize, cx: &mut Context<Self>) {
        self.remember_closed(index, cx);
        if let Some(terminal) = self.tabs[index].terminal.clone() {
            if !terminal.read(cx).stopped() {
                self.tabs[index].close_requested = true;
                terminal.update(cx, |view, cx| view.stop(cx));
                return;
            }
        }
        if let Some(browser) = self.tabs[index].browser.clone() {
            if !browser.update(cx, |view, cx| view.close(cx)) {
                return;
            }
        }
        self.remove_tab(index, cx);
    }

    fn remove_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.active == Some(index) {
            self.pause_surface(cx);
        }
        let tab = self.tabs.remove(index);
        let browser_profile = tab
            .browser
            .as_ref()
            .map(|browser| browser.read(cx).binding().0.to_owned());
        if let Some(editor) = &tab.editor {
            editor.update(cx, |view, cx| view.stop_terminal(cx));
            self.editors
                .entry((self.chat_id, self.folder.clone()))
                .or_default()
                .push(tab);
        }
        self.active = self.active.and_then(|active| {
            if self.tabs.is_empty() {
                None
            } else if index < active {
                Some(active - 1)
            } else {
                Some(active.min(self.tabs.len() - 1))
            }
        });
        self.sync_surface(cx);
        if let Some(profile) = browser_profile {
            self.finish_browser_binding(&profile, cx);
        }
    }

    pub(crate) fn stop_terminal(&self, cx: &mut Context<Self>) {
        for tab in &self.tabs {
            if let Some(terminal) = &tab.terminal {
                terminal.update(cx, |terminal, cx| terminal.stop(cx));
            }
            if let Some(editor) = &tab.editor {
                editor.update(cx, |editor, cx| editor.stop_terminal(cx));
            }
        }
    }

    pub(crate) fn drag_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let pressed = event.pressed_button == Some(MouseButton::Left);
        if self.column_drag_move(f32::from(event.position.x), pressed, cx) {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            return;
        }
        if let Some((start, original)) = self.drag {
            self.width = Some(
                (original
                    + (start - f32::from(event.position.x))
                        / crate::settings::prefs::scale_factor())
                .clamp(360., self.max_width),
            );
            cx.notify();
        }
    }

    fn workspace_width(window: &Window) -> f32 {
        // Panel widths include their edges. The gutter is separate.
        f32::from(window.viewport_size().width) / crate::settings::prefs::scale_factor()
            - crate::sidebar::SIDEBAR_WIDTH
            - 2. * crate::workspace::PANEL_MARGIN
    }

    fn maximum_width(&self, window: &Window) -> f32 {
        (Self::workspace_width(window) - crate::theme::PANE_GAP - 360.).max(360.)
    }

    pub(crate) fn pane_width(&self, window: &Window) -> f32 {
        let total = Self::workspace_width(window);
        self.width
            .unwrap_or(total * 0.54)
            .clamp(360., self.maximum_width(window))
    }

    pub(crate) fn end_drag(&mut self) {
        self.drag = None;
    }

    /// Why a kind can't open in this chat, in the words the picker shows in its row.
    fn unavailable(&self, kind: SidebarTab) -> Option<&'static str> {
        match kind {
            SidebarTab::Browser
            | SidebarTab::Command
            | SidebarTab::Chats
            | SidebarTab::Projects
            | SidebarTab::Activity
            | SidebarTab::New => None,
            SidebarTab::Desktop => self.chat_id.is_none().then_some(FIRST_MESSAGE),
            _ if self.folder.is_none() => Some("Pick a project first"),
            SidebarTab::Terminal if self.chat_id.is_none() => Some(FIRST_MESSAGE),
            _ => None,
        }
    }

    fn available(&self, kind: SidebarTab) -> bool {
        self.unavailable(kind).is_none()
    }

    fn picker(&self, theme: Theme, menu: bool, cx: &mut Context<Self>) -> AnyElement {
        let mut list = div().flex().flex_col().gap(px(0.)).text_size(px(11.7));
        if !menu {
            list = list.child(
                div()
                    .w_full()
                    .mb(px(9.))
                    .line_height(px(18.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_center()
                    .child("New tab"),
            );
        }
        let kinds = self.kinds();
        let cursor = kinds.get(self.menu_cursor).copied();
        for (index, kind) in kinds.into_iter().enumerate() {
            let reason = self.unavailable(kind);
            let enabled = reason.is_none();
            let color = if enabled { theme.text } else { theme.muted };
            // The bot's lists follow the tools after a rule, as in the mock's new-tab list.
            if kind == SidebarTab::Chats {
                list = list.child(
                    div()
                        .flex_none()
                        .h(px(1.))
                        .mx(px(6.))
                        .my(px(4.))
                        .bg(theme.line),
                );
            }
            list = list.child(
                crate::motion::feedback(
                    div().id(SharedString::from(format!(
                        "surface-{}-{menu}",
                        kind.label()
                    ))),
                    if menu && cursor == Some(kind) {
                        theme.selected
                    } else {
                        gpui::transparent_black()
                    },
                    if enabled {
                        theme.hover
                    } else {
                        gpui::transparent_black()
                    },
                    if enabled {
                        theme.selected
                    } else {
                        gpui::transparent_black()
                    },
                    theme.motion,
                )
                .h(px(if menu { 30. } else { 32.4 }))
                .flex_none()
                .px(px(if menu { 8. } else { 9. }))
                .rounded(px(if menu { 6. } else { 8. }))
                .flex()
                .items_center()
                .gap(px(if menu { 10. } else { 9. }))
                .text_color(color)
                .when(!menu && enabled, |row| {
                    row.track_focus(&self.picker_focus[index])
                        .focus(move |s| s.border_color(theme.accent))
                })
                .when(menu && cursor == Some(kind), |row| row.bg(theme.selected))
                .when(menu && !enabled, |row| row.opacity(0.45))
                .child(icons::icon(kind.icon(), px(15.), color))
                .child(div().flex_1().child(kind.label()))
                .children(reason.map(|reason| {
                    // A kind that can't open says why in place of its key.
                    div()
                        .flex_none()
                        .ml(px(if menu { 12. } else { 0. }))
                        .text_size(px(10.8))
                        .text_color(theme.muted)
                        .child(reason)
                }))
                .when(enabled, |row| {
                    row.cursor_pointer()
                        .child(
                            div()
                                .text_size(px(if menu { 11. } else { 9. }))
                                .line_height(px(if menu { 18. } else { 14. }))
                                .text_color(theme.muted)
                                .min_w(px(18.))
                                .px(px(4.))
                                .py(px(if menu { 0. } else { 1. }))
                                .text_center()
                                .when(!menu, |key| {
                                    key.border_1().border_color(theme.line).rounded(px(5.))
                                })
                                .child(kind.key()),
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.open(kind, cx);
                            this.focus_surface(window, cx);
                        }))
                }),
            );
        }
        if menu {
            list.min_w(px(190.))
                .max_w(px(320.))
                .p(px(5.))
                .border_1()
                .border_color(theme.line)
                .rounded(px(10.))
                .bg(theme.raised)
                .into_any_element()
        } else {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(list.w(px(288.)))
                .into_any_element()
        }
    }

    fn focus_surface(&self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.active.and_then(|index| self.tabs.get(index));
        if let Some(browser) = tab.and_then(|tab| tab.browser.as_ref()) {
            browser.read(cx).focus_page(window, cx);
        } else if let Some(terminal) = tab.and_then(|tab| tab.terminal.as_ref()) {
            terminal.read(cx).focus(window);
        } else if let Some(editor) = tab.and_then(|tab| tab.editor.as_ref()) {
            editor.read(cx).focus(window);
        } else if let Some(command) = tab.and_then(|tab| tab.command.as_ref()) {
            command.read(cx).focus(window);
        } else if let Some(desktop) = tab.and_then(|tab| tab.desktop.as_ref()) {
            desktop.read(cx).focus(window);
        } else if self.picking() {
            window.focus(&self.picker_focus[0]);
        } else {
            window.focus(&self.focus);
        }
    }

    pub(crate) fn shortcut(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = &event.keystroke;
        if key.modifiers.control && !key.modifiers.alt && !key.modifiers.platform {
            match key.key.as_str() {
                "t" if !key.modifiers.shift => {
                    self.show_menu(window, cx);
                }
                "t" => {
                    self.reopen(cx);
                    self.focus_surface(window, cx);
                }
                // A browser tab reloads its page; elsewhere Ctrl+R is the shell's or the editor's.
                "r" if !key.modifiers.shift => {
                    let Some(browser) = self
                        .active
                        .and_then(|index| self.tabs[index].browser.clone())
                    else {
                        return false;
                    };
                    browser.update(cx, |view, cx| view.press_toolbar("F5", cx));
                }
                "w" => {
                    if let Some(index) = self.active {
                        self.close(index, cx);
                    }
                    self.focus_surface(window, cx);
                }
                "tab" | "pageup" | "pagedown" => {
                    if !self.tabs.is_empty() {
                        let backward = key.modifiers.shift || key.key == "pageup";
                        let index = self.active.unwrap_or(0);
                        let next = if backward {
                            (index + self.tabs.len() - 1) % self.tabs.len()
                        } else {
                            (index + 1) % self.tabs.len()
                        };
                        self.select(next, cx);
                        self.focus_surface(window, cx);
                    }
                }
                "`" | "backquote" => {
                    if self.folder.is_none() || self.chat_id.is_none() {
                        return false;
                    }
                    if !key.modifiers.shift {
                        if let Some(index) = self
                            .tabs
                            .iter()
                            .rposition(|tab| tab.kind == SidebarTab::Terminal)
                        {
                            self.select(index, cx);
                        } else {
                            self.open(SidebarTab::Terminal, cx);
                        }
                    } else {
                        self.open(SidebarTab::Terminal, cx);
                    }
                    self.focus_surface(window, cx);
                }
                _ => return false,
            }
            cx.notify();
            return true;
        }
        false
    }

    pub(super) fn key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        if self.tab_menu_shortcut(event, window, cx) {
            cx.stop_propagation();
        } else if key.key == "escape" {
            if self.menu {
                self.dismiss_menu(window, cx);
            } else {
                cx.emit(SidebarEvent::Close);
            }
            cx.notify();
            cx.stop_propagation();
        } else if self.menu
            && matches!(
                key.key.as_str(),
                "down" | "up" | "j" | "k" | "enter" | "space" | "tab"
            )
        {
            if key.key == "tab" {
                self.dismiss_menu(window, cx);
                cx.stop_propagation();
                return;
            }
            let kinds = self.kinds();
            if matches!(key.key.as_str(), "enter" | "space") {
                if let Some(kind) = kinds.get(self.menu_cursor).copied() {
                    self.open(kind, cx);
                }
                self.focus_surface(window, cx);
            } else {
                let step = if matches!(key.key.as_str(), "up" | "k") {
                    kinds.len() - 1
                } else {
                    1
                };
                loop {
                    self.menu_cursor = (self.menu_cursor + step) % kinds.len();
                    if self.available(kinds[self.menu_cursor]) {
                        break;
                    }
                }
                cx.notify();
            }
            cx.stop_propagation();
        } else if !self.menu && key.key == "tab" {
            let mut stops = vec![self.separator_focus.clone()];
            if self.place_bots.len() > 1 && self.who.is_some() {
                stops.push(self.who_focus.clone());
            }
            if self.active.is_some() {
                stops.push(self.focus.clone());
            }
            stops.extend(self.tabs.iter().map(|tab| tab.focus.clone()));
            if !self.tabs.is_empty() || self.layout().vertical {
                stops.push(self.new_focus.clone());
            }
            if self.picking() {
                stops.extend(self.kinds().iter().enumerate().filter_map(|(i, kind)| {
                    self.available(*kind).then(|| self.picker_focus[i].clone())
                }));
            }
            if let Some(index) = stops.iter().position(|focus| focus.is_focused(window)) {
                let next = if key.modifiers.shift {
                    (index + stops.len() - 1) % stops.len()
                } else {
                    (index + 1) % stops.len()
                };
                for tab in &mut self.tabs {
                    if tab.focus == stops[next] {
                        tab.pointer_focus = false;
                    }
                }
                window.focus(&stops[next]);
                cx.notify();
                cx.stop_propagation();
            }
        } else if !self.menu && matches!(key.key.as_str(), "enter" | "space") {
            if self.new_focus.is_focused(window) && self.layout().vertical {
                // The column's + New tab adds a blank tab, as a click does.
                self.new_tab_after(self.tabs.len().checked_sub(1), cx);
                self.focus_surface(window, cx);
            } else if self.new_focus.is_focused(window) {
                self.show_menu(window, cx);
            } else if self.picking() {
                let kinds = self.kinds();
                if let Some(kind) = self
                    .picker_focus
                    .iter()
                    .position(|f| f.is_focused(window))
                    .and_then(|index| kinds.get(index).copied())
                {
                    self.open(kind, cx);
                    self.focus_surface(window, cx);
                }
            } else {
                self.focus_surface(window, cx);
            }
            cx.stop_propagation();
        } else if !self.menu
            && !self.tabs.is_empty()
            && matches!(
                key.key.as_str(),
                "left" | "right" | "home" | "end" | "delete"
            )
        {
            let active = self.active.unwrap_or(0);
            match key.key.as_str() {
                "delete" => self.close(active, cx),
                "home" => self.select(0, cx),
                "end" => self.select(self.tabs.len() - 1, cx),
                "left" => self.select((active + self.tabs.len() - 1) % self.tabs.len(), cx),
                "right" => self.select((active + 1) % self.tabs.len(), cx),
                _ => {}
            }
        } else if self.picking() || self.menu {
            if !key.modifiers.control && !key.modifiers.alt && !key.modifiers.platform {
                let kind = match key.key.as_str() {
                    "b" => Some(SidebarTab::Browser),
                    "t" => Some(SidebarTab::Terminal),
                    "e" => Some(SidebarTab::Editor),
                    "d" => Some(SidebarTab::Desktop),
                    _ => None,
                };
                if let Some(kind) = kind {
                    if self.available(kind) {
                        self.open(kind, cx);
                        self.focus_surface(window, cx);
                        cx.stop_propagation();
                    }
                }
            }
        }
    }
}

impl Render for ChatSidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        let width = self.pane_width(window);
        let max = self.maximum_width(window);
        self.max_width = max;
        if self.focus_on_render {
            self.focus_on_render = false;
            self.focus_surface(window, cx);
        }
        let layout = self.layout();
        let shown = self
            .layout_slide
            .draw(layout.vertical, theme.motion, window);
        let column_width = if layout.collapsed {
            tabs::COLUMN_COLLAPSED
        } else {
            layout.column
        };
        let body = match self.active.and_then(|index| self.tabs.get(index)) {
            None => self.picker(theme, false, cx),
            Some(tab) if tab.kind == SidebarTab::New => self.picker(theme, false, cx),
            Some(tab) if tab.kind.place().is_some() => {
                let kind = tab.kind;
                self.place_list(kind, theme, cx)
            }
            Some(Tab {
                kind: SidebarTab::Browser,
                browser: Some(browser),
                ..
            }) => browser.clone().into_any_element(),
            Some(Tab {
                kind: SidebarTab::Editor,
                editor: Some(editor),
                ..
            }) => editor.clone().into_any_element(),
            Some(Tab {
                kind: SidebarTab::Terminal,
                terminal: Some(terminal),
                ..
            }) => terminal.clone().into_any_element(),
            Some(Tab {
                kind: SidebarTab::Command,
                command: Some(command),
                ..
            }) => command.clone().into_any_element(),
            Some(Tab {
                kind: SidebarTab::Desktop,
                desktop: Some(desktop),
                ..
            }) => desktop.clone().into_any_element(),
            _ => note("Send a message first to open this surface.", theme),
        };
        let separator = div()
            .id("workspace-separator")
            .track_focus(&self.separator_focus)
            .absolute()
            .left(px(-crate::theme::PANE_GAP - 1.))
            .top_0()
            .bottom_0()
            .w(px(crate::theme::PANE_GAP))
            .cursor(CursorStyle::ResizeLeftRight)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, _| {
                    this.drag = Some((f32::from(event.position.x), width));
                    window.focus(&this.separator_focus);
                }),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                let step = if event.keystroke.modifiers.shift {
                    48.
                } else {
                    16.
                };
                let next = match event.keystroke.key.as_str() {
                    "left" => width + step,
                    "right" => width - step,
                    "home" => 360.,
                    "end" => max,
                    "escape" => {
                        if let Some((_, original)) = this.drag.take() {
                            this.width = Some(original);
                        } else {
                            cx.emit(SidebarEvent::Close);
                        }
                        cx.notify();
                        return;
                    }
                    "enter" => {
                        cx.emit(SidebarEvent::Close);
                        return;
                    }
                    _ => return,
                };
                this.width = Some(next.clamp(360., max));
                cx.notify();
            }));
        crate::workspace::panel(theme)
            .id("chat-workspace")
            .debug_selector(|| "tool-surface".into())
            .track_focus(&self.focus)
            .key_context("ChatWorkspace")
            .relative()
            .w(px(width))
            .h_full()
            .flex()
            .flex_col()
            .text_color(theme.text)
            .text_size(px(13.))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "tab" && this.separator_focus.is_focused(window) {
                    this.key(event, window, cx);
                } else if this.shortcut(event, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.tab_menu.is_some() {
                    return;
                }
                if this.focus.is_focused(window)
                    || this.new_focus.is_focused(window)
                    || this.who_focus.is_focused(window)
                    || this.tabs.iter().any(|tab| tab.focus.is_focused(window))
                    || this
                        .picker_focus
                        .iter()
                        .any(|focus| focus.is_focused(window))
                {
                    this.key(event, window, cx);
                }
            }))
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                this.drag_move(event, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    this.drag = None;
                    this.end_column_drag(cx);
                }),
            )
            // The strip and the column slide into each other's place: the strip's height and
            // the column's width follow one value.
            .when(shown < 1., |panel| {
                panel.child(
                    div()
                        .flex_none()
                        .h(px(tabs::STRIP * (1. - shown)))
                        .overflow_hidden()
                        .child(self.strip(theme, window, cx)),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_row()
                    .when(shown > 0., |row| {
                        let column = self.column(theme, window, cx);
                        row.child(
                            div()
                                .flex_none()
                                .h_full()
                                .w(px(column_width * shown))
                                .overflow_hidden()
                                .child(column),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .child(body),
                    ),
            )
            .children(self.tab_menu(theme, cx))
            .child(separator)
    }
}

/// The mock's face ring: a 1.5px line around the face, drawn as a shadow so the face keeps its
/// size.
fn ring(color: gpui::Hsla) -> Vec<gpui::BoxShadow> {
    vec![gpui::BoxShadow {
        color,
        offset: gpui::point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(1.5),
    }]
}

/// A tab's name: its kind's, with a number from the second terminal on (Terminal, Terminal 2).
fn tab_title(before: &[Tab], kind: SidebarTab) -> String {
    let earlier = before
        .iter()
        .filter(|tab| tab.kind == SidebarTab::Terminal)
        .count();
    if kind == SidebarTab::Terminal && earlier > 0 {
        format!("Terminal {}", earlier + 1)
    } else {
        kind.label().to_owned()
    }
}

fn note(text: &'static str, theme: Theme) -> AnyElement {
    div()
        .p(px(16.))
        .text_size(px(13.))
        .text_color(theme.muted)
        .child(text)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Keystroke, TestAppContext};
    use kanto_client::http::HttpConnection;

    fn key(value: &str) -> KeyDownEvent {
        KeyDownEvent {
            keystroke: Keystroke::parse(value).unwrap(),
            is_held: false,
        }
    }

    fn sidebar(_: &mut Window, cx: &mut Context<ChatSidebar>) -> ChatSidebar {
        ChatSidebar::new(
            Session {
                machine: None,
                connection: HttpConnection::new("http://localhost:9", "test-token")
                    .unwrap()
                    .into(),
                runtime_id: "test-runtime".into(),
            },
            cx,
        )
    }

    #[gpui::test]
    fn picker_says_why_a_kind_cannot_open(cx: &mut TestAppContext) {
        let window = cx.add_window(sidebar);
        window
            .update(cx, |sidebar, _, _| {
                let why =
                    |sidebar: &ChatSidebar| SidebarTab::ALL.map(|kind| sidebar.unavailable(kind));
                let project = Some("Pick a project first");
                let first = Some("Starts after your first message");
                assert_eq!(why(sidebar), [None, project, project, first]);
                sidebar.folder = Some("project".into());
                assert_eq!(why(sidebar), [None, first, None, first]);
                sidebar.chat_id = Some(1);
                // Subagents open in the chat now; the panel offers no tab for them.
                assert_eq!(why(sidebar), [None; 4]);
            })
            .unwrap();
    }

    #[gpui::test]
    fn picker_traversal_skips_kinds_that_cannot_open(cx: &mut TestAppContext) {
        let window = cx.add_window(sidebar);
        window
            .update(cx, |sidebar, window, cx| {
                sidebar.folder = Some("project".into());
                sidebar.focus_surface(window, cx);
                assert!(sidebar.picker_focus[0].is_focused(window));
                sidebar.key(&key("tab"), window, cx);
                assert!(sidebar.picker_focus[2].is_focused(window));
                sidebar.key(&key("tab"), window, cx);
                assert!(sidebar.separator_focus.is_focused(window));
                sidebar.key(&key("shift-tab"), window, cx);
                assert!(sidebar.picker_focus[2].is_focused(window));
                // With no tabs there is no + menu: the shortcut goes to the panel's own list.
                sidebar.tab_command(crate::navigation::Command::NewTab, window, cx);
                assert!(!sidebar.menu);
                assert!(sidebar.picker_focus[0].is_focused(window));
            })
            .unwrap();
    }

    #[gpui::test]
    fn menu_cursor_skips_kinds_that_cannot_open_and_escape_restores_focus(cx: &mut TestAppContext) {
        static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
            std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
        cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
        let (sidebar, cx) = cx.add_window_view(sidebar);
        sidebar.update_in(cx, |sidebar, window, cx| {
            sidebar.folder = Some("project".into());
            sidebar.open(SidebarTab::Browser, cx);
            window.focus(&sidebar.new_focus);
            sidebar.show_menu(window, cx);
            assert!(sidebar.menu);
            sidebar.key(&key("down"), window, cx);
            assert_eq!(SidebarTab::ALL[sidebar.menu_cursor], SidebarTab::Editor);
            sidebar.key(&key("up"), window, cx);
            assert_eq!(SidebarTab::ALL[sidebar.menu_cursor], SidebarTab::Browser);
            sidebar.key(&key("escape"), window, cx);
            assert!(!sidebar.menu);
            assert!(sidebar.new_focus.is_focused(window));
        });
    }

    #[gpui::test]
    fn a_bot_chat_offers_its_place_lists_once_each(cx: &mut TestAppContext) {
        static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
            std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
        cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
        let window = cx.add_window(sidebar);
        window
            .update(cx, |sidebar, _, cx| {
                assert_eq!(sidebar.kinds(), SidebarTab::ALL);
                sidebar.place_bots = vec!["scout".into()];
                let kinds = sidebar.kinds();
                assert_eq!(kinds[SidebarTab::ALL.len()..], SidebarTab::PLACES);
                assert!(SidebarTab::PLACES
                    .iter()
                    .all(|kind| sidebar.available(*kind)));
                sidebar.open(SidebarTab::Chats, cx);
                sidebar.open(SidebarTab::Activity, cx);
                sidebar.open(SidebarTab::Chats, cx);
                let open: Vec<_> = sidebar.tabs.iter().map(|tab| tab.kind).collect();
                assert_eq!(open, [SidebarTab::Chats, SidebarTab::Activity]);
                assert_eq!(sidebar.selected(), Some(SidebarTab::Chats));
                // With its place gone, the tabs would show nothing.
                sidebar.drop_place_tabs(cx);
                assert!(sidebar.tabs.is_empty());
            })
            .unwrap();
    }

    #[gpui::test]
    fn desktop_has_one_tab_that_picking_again_goes_to(cx: &mut TestAppContext) {
        static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
            std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
        cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
        let (sidebar, cx) = cx.add_window_view(sidebar);
        sidebar.update_in(cx, |sidebar, _, cx| {
            sidebar.chat_id = Some(1);
            sidebar.open(SidebarTab::Desktop, cx);
            sidebar.open(SidebarTab::Browser, cx);
            sidebar.open(SidebarTab::Desktop, cx);
            let kinds: Vec<_> = sidebar.tabs.iter().map(|tab| tab.kind).collect();
            assert_eq!(kinds, [SidebarTab::Desktop, SidebarTab::Browser]);
            assert_eq!(sidebar.active, Some(0));
            assert!(sidebar.tabs[0].desktop.is_some());
            assert_eq!(
                tab_title(&sidebar.tabs[..0], SidebarTab::Desktop),
                "Desktop"
            );
        });
    }

    #[gpui::test]
    fn tab_traversal_reaches_each_workbench_tab_in_both_directions(cx: &mut TestAppContext) {
        static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
            std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
        cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
        let (sidebar, cx) = cx.add_window_view(sidebar);
        sidebar.update_in(cx, |sidebar, _, cx| {
            sidebar.open(SidebarTab::Browser, cx);
            sidebar.open(SidebarTab::Browser, cx);
        });
        cx.run_until_parked();
        sidebar.update_in(cx, |sidebar, window, _| {
            window.focus(&sidebar.new_focus);
        });
        for (keys, index) in [("shift-tab", 1), ("shift-tab", 0), ("tab", 1)] {
            cx.simulate_keystrokes(keys);
            sidebar.update_in(cx, |sidebar, window, _| {
                assert!(sidebar.tabs[index].focus.is_focused(window));
                assert!(!sidebar.tabs[index].pointer_focus);
            });
        }
        cx.simulate_keystrokes("tab");
        sidebar.update_in(cx, |sidebar, window, _| {
            assert!(sidebar.new_focus.is_focused(window))
        });
    }

    #[gpui::test]
    fn active_tab_keeps_its_card_for_pointer_and_keyboard_focus(cx: &mut TestAppContext) {
        static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
            std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
        cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
        let window = cx.add_window(sidebar);
        window
            .update(cx, |sidebar, window, cx| {
                sidebar.open(SidebarTab::Browser, cx);
                let theme = Theme::for_appearance(window.appearance());
                let card = crate::workspace::tab_ink(theme).fill;
                let tab = &mut sidebar.tabs[0];
                let button = tab.feedback(0, true, theme, window);
                assert_eq!(button.background_target(true, false, false), card);
                assert_eq!(button.background_target(true, true, false), card);
                window.focus(&tab.focus);
                assert_eq!(
                    tab.feedback(0, true, theme, window)
                        .background_target(false, false, true),
                    card
                );
                // Another tab the keyboard is on is lit as hovered.
                assert_eq!(
                    tab.feedback(0, false, theme, window)
                        .background_target(false, false, true),
                    theme.hover
                );
                tab.pointer_focus = true;
                assert_eq!(
                    tab.feedback(0, true, theme, window)
                        .background_target(true, true, false),
                    card
                );
            })
            .unwrap();
    }

    #[gpui::test]
    fn closing_the_last_surface_returns_to_the_picker(cx: &mut TestAppContext) {
        let window = cx.add_window(sidebar);
        window
            .update(cx, |sidebar, window, cx| {
                sidebar.open(SidebarTab::Browser, cx);
                sidebar.focus_surface(window, cx);
                assert_eq!(sidebar.selected(), Some(SidebarTab::Browser));
                assert!(sidebar.shortcut(&key("ctrl-w"), window, cx));
                assert_eq!(sidebar.selected(), None);
                assert!(sidebar.picker_focus[0].is_focused(window));
                sidebar.request_focus();
                assert!(sidebar.focus_on_render);
            })
            .unwrap();
    }
}

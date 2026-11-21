//! The signed-in workspace: one title row with the sidebar toggle and the tabs of chats and
//! editors, then the sidebar and the inset content panel with the open tab.

use crate::single_line::SingleLine;
use crate::theme::px;
use crate::{
    call::{CallEvent, CallSheet},
    chat::{ChatEvent, ChatView},
    composer::attachments::{SavedFiles, SavedFilesEvent},
    dashboard::{Dashboard, DashboardEvent},
    editor::{
        link::EditorLink,
        tabs::{editor_placement, Placement},
        EditorTab,
    },
    icons,
    live::{Live, LiveEvent, MachineKey, WorkersEvent},
    model_settings::{ModelSettingsDialog, ModelSettingsEvent},
    navigation::{self, Command, Palette, PaletteEvent},
    search::{Search, SearchEvent},
    session::Session,
    settings::{
        catalog::Page,
        schedules::{ScheduleEvent, SchedulesPage},
        Settings, SettingsEvent,
    },
    sidebar::{Sidebar, SidebarEvent},
    theme::{Theme, RADIUS, RADIUS_PANEL, RAIL, ROW, TEXT_SMALL},
};
use gpui::{
    div, prelude::*, transparent_black, AnimationExt, AnyElement, ClickEvent, Context, Entity,
    FocusHandle, FontWeight, IntoElement, KeyDownEvent, Render, SharedString, Subscription, Window,
};
use kanto_client::shortcut_bindings::{Resolution, ShortcutSequence};
use kanto_contracts::providers::model_settings::ModelSettingsTarget;
use kanto_frontend_shared::commands::shortcuts::{ShortcutAction as Action, ShortcutContext};

#[cfg(test)]
mod tests;

/// The title row's height, the web's `.titlebar`.
const TITLE_ROW: f32 = 40.;
/// The brand's width over a collapsed sidebar: the mark and the toggle.
const COLLAPSED_BRAND: f32 = 88.;
/// The gap between the inset content panel and the window's edges.
const PANEL_MARGIN: f32 = 8.;

/// One open tab: a chat, or a project's editor.
enum OpenTab {
    Chat(ChatTab),
    Editor(EditorEntry),
}

/// One open chat. `chat_id` is `None` until the chat's first message is sent.
struct ChatTab {
    session: Session,
    chat_id: Option<i64>,
    view: Entity<ChatView>,
    _subscription: Subscription,
    /// The title the palette gave the chat, kept for when the sidebar no longer lists it.
    title: Option<String>,
}

/// One project's editor. A link to the project shows this tab again.
struct EditorEntry {
    session: Session,
    project: String,
    view: Entity<EditorTab>,
}

impl OpenTab {
    fn chat(&self) -> Option<&ChatTab> {
        match self {
            Self::Chat(tab) => Some(tab),
            Self::Editor(_) => None,
        }
    }

    fn chat_mut(&mut self) -> Option<&mut ChatTab> {
        match self {
            Self::Chat(tab) => Some(tab),
            Self::Editor(_) => None,
        }
    }

    /// Whether this is the chat tab for `chat_id`, where `None` is a chat not sent yet.
    fn shows_chat(&self, runtime: &str, chat_id: Option<i64>) -> bool {
        self.chat()
            .is_some_and(|tab| tab.session.runtime_id == runtime && tab.chat_id == chat_id)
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
    active: usize,
    sidebar_open: bool,
    sidebar_slide: crate::motion::Slide,
    main_slide: crate::motion::Transition,
    chat_focus: FocusHandle,
    page_focus: FocusHandle,
    focus: FocusHandle,
    sidebar_focus: FocusHandle,
    palette: Option<(Entity<Palette>, Subscription)>,
    pending_command: Option<Command>,
    leader: bool,
    shortcut_sequence: ShortcutSequence,
    leader_focus: Option<FocusHandle>,
    search: Option<(Entity<Search>, Subscription)>,
    call: Option<(Entity<CallSheet>, Subscription)>,
    advanced: Option<(Entity<ModelSettingsDialog>, Subscription)>,
    saved_files: Option<(Entity<SavedFiles>, Subscription)>,
    settings: Option<(Entity<Settings>, Subscription)>,
    dashboard: Option<(Entity<Dashboard>, Subscription)>,
    dashboard_open: bool,
    visible_transcript: Option<Entity<ChatView>>,
    /// Keep the last page mounted while it slides back out to the left.
    main_scheduled: bool,
    scheduled: Option<(Entity<SchedulesPage>, Subscription)>,
    scheduled_open: bool,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        Self::new_on(session.clone(), session, None, cx)
    }

    pub(crate) fn new_on(
        local: Session,
        session: Session,
        machine: MachineKey,
        cx: &mut Context<Self>,
    ) -> Self {
        let live = cx.new(|cx| Live::new(local.clone(), cx));
        let sidebar = cx.new(|cx| {
            let mut sidebar = Sidebar::new(local.clone(), live.clone(), cx);
            if machine.is_some() {
                sidebar.set_machine(session.clone(), machine, cx);
            }
            sidebar
        });
        let workers = cx.subscribe(&live, |this: &mut Self, _, event: &WorkersEvent, cx| {
            let runtime = event.0.as_deref().unwrap_or(&this.local.runtime_id);
            for tab in this.tabs.iter().filter_map(OpenTab::chat) {
                if tab.session.runtime_id == runtime {
                    tab.view
                        .update(cx, |chat, cx| chat.workers_changed(event.1, cx));
                }
            }
        });
        let subscriptions = vec![
            cx.observe(&live, |_, _, cx| cx.notify()),
            cx.subscribe(&live, |this: &mut Self, live, event: &LiveEvent, cx| {
                let LiveEvent::Lists(machine) = event;
                if this.sidebar.read(cx).machine() != *machine {
                    return;
                }
                for tab in this.tabs.iter().filter_map(OpenTab::chat) {
                    if tab.session.runtime_id == this.session.runtime_id
                        && tab
                            .chat_id
                            .is_some_and(|chat| live.read(cx).running(machine, chat))
                    {
                        tab.view
                            .update(cx, |chat, cx| chat.limit_successor_announced(cx));
                    }
                }
            }),
            cx.subscribe(
                &sidebar,
                |this: &mut Self, _sidebar, event: &SidebarEvent, cx| match event {
                    SidebarEvent::Open(chat_id) => this.open_chat(*chat_id, cx),
                    SidebarEvent::NewChat => this.new_chat(cx),
                    SidebarEvent::NewBot => {
                        this.open_settings_page(Page::Bots, cx);
                        if let Some((settings, _)) = &this.settings {
                            settings.update(cx, |settings, cx| settings.new_bot(cx));
                        }
                    }
                    SidebarEvent::EditBot(id) => {
                        this.open_settings_page(Page::Bots, cx);
                        if let Some((settings, _)) = &this.settings {
                            settings.update(cx, |settings, cx| settings.edit_bot(id.clone(), cx));
                        }
                    }
                    SidebarEvent::Search => this.open_search(cx),
                    SidebarEvent::NewProject => {
                        this.sidebar
                            .update(cx, |sidebar, cx| sidebar.new_project(cx));
                    }
                    SidebarEvent::FindProject => {
                        this.pending_command = Some(Command::Projects);
                        cx.notify();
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
            active: 0,
            sidebar_open: true,
            sidebar_slide: crate::motion::Slide::with_duration(true, crate::motion::SIDEBAR),
            main_slide: crate::motion::Transition::new(0., crate::motion::SIDEBAR)
                .with_easing(crate::motion::ease_out),
            chat_focus: cx.focus_handle(),
            page_focus: cx.focus_handle(),
            focus: cx.focus_handle(),
            sidebar_focus: cx.focus_handle(),
            palette: None,
            pending_command: None,
            leader: false,
            shortcut_sequence: ShortcutSequence::default(),
            leader_focus: None,
            search: None,
            call: None,
            advanced: None,
            saved_files: None,
            settings: None,
            dashboard: None,
            dashboard_open: false,
            visible_transcript: None,
            main_scheduled: false,
            scheduled: None,
            scheduled_open: false,
            _subscriptions: subscriptions.into_iter().chain([workers]).collect(),
        };
        workspace.push_tab(None, cx);
        workspace
    }

    /// Add a tab for `chat_id` (or a new chat) at the end, and make it active.
    fn push_tab(&mut self, chat_id: Option<i64>, cx: &mut Context<Self>) {
        self.push_session_tab(self.session.clone(), chat_id, cx);
    }

    fn push_session_tab(&mut self, session: Session, chat_id: Option<i64>, cx: &mut Context<Self>) {
        self.dashboard_open = false;
        self.scheduled_open = false;
        let view = cx.new(|cx| {
            let mut view = ChatView::new(session.clone(), cx);
            view.enable_subagent_bar(cx);
            view
        });
        let subscription =
            cx.subscribe(
                &view,
                |this: &mut Self, view, event: &ChatEvent, cx| match event {
                    ChatEvent::Created(chat_id) => {
                        this.chat_created(view.entity_id(), *chat_id, cx)
                    }
                    ChatEvent::AdvancedSettings(target) => {
                        this.open_model_settings(view.clone(), target.clone(), cx)
                    }
                    ChatEvent::PoolsAndModels => this.open_settings_page(Page::Models, cx),
                    ChatEvent::SavedFiles(chat_id) => this.open_saved_files(view, *chat_id, cx),
                    ChatEvent::Forked(chat_id) => {
                        this.open_machine_chat(this.chat_session(&view), *chat_id, cx)
                    }
                    ChatEvent::OpenEditor(link) => {
                        this.open_editor(this.chat_session(&view), link.clone(), cx)
                    }
                },
            );
        match chat_id {
            Some(chat_id) => view.update(cx, |view, cx| view.open(chat_id, cx)),
            None => view.update(cx, |view, cx| view.start_new(cx)),
        }
        let local_chat = (session.runtime_id == self.session.runtime_id)
            .then_some(chat_id)
            .flatten();
        self.tabs.push(OpenTab::Chat(ChatTab {
            session,
            title: None,
            chat_id,
            view,
            _subscription: subscription,
        }));
        self.active = self.tabs.len() - 1;
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.set_selected(local_chat, cx));
        cx.notify();
    }

    /// A chat's first message created it: its tab now names it, and the list shows it.
    fn chat_created(&mut self, view: gpui::EntityId, chat_id: i64, cx: &mut Context<Self>) {
        // Only a tab still without a chat takes it. A view that moved on keeps its chat.
        if let Some(closed) = self
            .closed
            .iter_mut()
            .filter_map(OpenTab::chat_mut)
            .find(|tab| tab.view.entity_id() == view && tab.chat_id.is_none())
        {
            closed.chat_id = Some(chat_id);
        }
        if let Some(index) = self.tabs.iter().position(|tab| {
            tab.chat()
                .is_some_and(|tab| tab.view.entity_id() == view && tab.chat_id.is_none())
        }) {
            if let Some(tab) = self.tabs[index].chat_mut() {
                tab.chat_id = Some(chat_id);
            }
            if index == self.active
                && self.tabs[index]
                    .chat()
                    .is_some_and(|tab| tab.session.runtime_id == self.session.runtime_id)
            {
                self.sidebar
                    .update(cx, |sidebar, cx| sidebar.set_selected(Some(chat_id), cx));
            }
        }
        self.sidebar.update(cx, |sidebar, cx| sidebar.reload(cx));
        cx.notify();
    }

    /// Closes the open composer menus of every chat. Leaving a view closes its menus, so one never
    /// stays open over the view that replaces it.
    fn dismiss_menus(&mut self, cx: &mut Context<Self>) {
        self.cancel_leader();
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

    fn open_machine_chat(&mut self, session: Session, chat_id: i64, cx: &mut Context<Self>) {
        self.dashboard_open = false;
        self.dismiss_menus(cx);
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.shows_chat(&session.runtime_id, Some(chat_id)))
        {
            self.select_tab(index, cx);
        } else {
            if let Some(index) = self
                .closed
                .iter()
                .position(|tab| tab.shows_chat(&session.runtime_id, Some(chat_id)))
            {
                let tab = self.closed.remove(index);
                self.tabs.push(tab);
                self.select_tab(self.tabs.len() - 1, cx);
            } else {
                self.push_session_tab(session, Some(chat_id), cx);
            }
        }
    }

    /// Show a closed tab for `chat_id` again, with its view, or open a new one.
    fn reopen_or_push(&mut self, chat_id: Option<i64>, cx: &mut Context<Self>) {
        match self
            .closed
            .iter()
            .position(|tab| tab.shows_chat(&self.session.runtime_id, chat_id))
        {
            Some(index) => {
                let tab = self.closed.remove(index);
                self.tabs.push(tab);
                self.select_tab(self.tabs.len() - 1, cx);
            }
            None => self.push_tab(chat_id, cx),
        }
    }

    /// New chat: the open new-chat tab if there is one, otherwise a new tab.
    fn new_chat(&mut self, cx: &mut Context<Self>) {
        self.dashboard_open = false;
        self.dismiss_menus(cx);
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.shows_chat(&self.session.runtime_id, None))
        {
            self.select_tab(index, cx);
        } else {
            self.reopen_or_push(None, cx);
        }
    }

    /// A link to a project's editor. The editor tab already showing the project is focused. A
    /// closed one comes back with its files. Otherwise a new editor tab opens.
    /// A link to a project's editor. The editor showing the project is focused, a closed one comes
    /// back, and otherwise a new editor tab opens. The link's file opens in that editor.
    fn open_editor(&mut self, session: Session, link: EditorLink, cx: &mut Context<Self>) {
        self.dismiss_menus(cx);
        let project = |tab: &OpenTab| match tab {
            OpenTab::Editor(entry) if entry.session.runtime_id == session.runtime_id => {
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
                self.tabs.push(tab);
                self.tabs.len() - 1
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
        self.dashboard_open = false;
        self.scheduled_open = false;
        self.dismiss_menus(cx);
        self.active = index;
        if let OpenTab::Editor(entry) = &self.tabs[index] {
            // The repository can change while the editor is closed, so its branch is read again.
            entry.view.update(cx, |tab, cx| tab.load_branch(cx));
        }
        let chat_id = self.tabs[index]
            .chat()
            .filter(|tab| tab.session.runtime_id == self.session.runtime_id)
            .and_then(|tab| tab.chat_id);
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.set_selected(chat_id, cx));
        cx.notify();
    }

    fn close_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        self.dismiss_menus(cx);
        let closing = self.tabs.remove(index);
        if let OpenTab::Chat(tab) = &closing {
            tab.view.update(cx, |view, cx| view.stop_terminal(cx));
        }
        if let OpenTab::Editor(entry) = &closing {
            // A closed editor stops its terminal. A shell with full host access must not run unseen.
            entry.view.update(cx, |tab, cx| tab.stop_terminal(cx));
        }
        self.closed.push(closing);
        if self.tabs.is_empty() {
            // The window always shows a tab, so closing the last one opens a new chat.
            self.reopen_or_push(None, cx);
            return;
        }
        if index < self.active {
            self.active -= 1;
        } else if index == self.active {
            self.active = index.min(self.tabs.len() - 1);
        }
        let chat_id = self.tabs[self.active]
            .chat()
            .filter(|tab| tab.session.runtime_id == self.session.runtime_id)
            .and_then(|tab| tab.chat_id);
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.set_selected(chat_id, cx));
        cx.notify();
    }

    fn open_search(&mut self, cx: &mut Context<Self>) {
        self.dismiss_menus(cx);
        let session = self.session.clone();
        let search = cx.new(|cx| Search::new(session, cx));
        let subscription = cx.subscribe(
            &search,
            |this: &mut Self, _search, event: &SearchEvent, cx| match event {
                SearchEvent::Open(chat_id, title) => {
                    this.search = None;
                    this.open_chat(*chat_id, cx);
                    if let Some(tab) =
                        this.tabs
                            .iter_mut()
                            .filter_map(OpenTab::chat_mut)
                            .find(|tab| {
                                tab.session.runtime_id == this.session.runtime_id
                                    && tab.chat_id == Some(*chat_id)
                            })
                    {
                        if tab.title.is_none() {
                            tab.title = Some(title.clone());
                        }
                    }
                }
                SearchEvent::Close => {
                    this.search = None;
                    cx.notify();
                }
            },
        );
        self.search = Some((search, subscription));
        cx.notify();
    }

    fn open_scheduled(&mut self, cx: &mut Context<Self>) {
        self.open_scheduled_on(self.session.clone(), cx);
    }

    /// The Scheduled view of one machine; the dashboard opens it for the machine of its card.
    fn open_scheduled_on(&mut self, session: Session, cx: &mut Context<Self>) {
        self.dashboard_open = false;
        self.dismiss_menus(cx);
        self.scheduled_open = true;
        self.main_scheduled = true;
        if self
            .scheduled
            .as_ref()
            .is_some_and(|(page, _)| page.read(cx).runtime_id() != session.runtime_id)
        {
            self.scheduled = None;
        }
        if self.scheduled.is_none() {
            let page = cx.new(|cx| SchedulesPage::standalone(session, cx));
            let subscription =
                cx.subscribe(&page, |this: &mut Self, _, event: &ScheduleEvent, cx| {
                    match event {
                        ScheduleEvent::Sidebar => this.sidebar_open = !this.sidebar_open,
                        ScheduleEvent::OpenChat(chat_id) => this.open_chat(*chat_id, cx),
                    }
                    cx.notify();
                });
            self.scheduled = Some((page, subscription));
        }
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.set_scheduled(true, cx));
        cx.notify();
    }

    fn open_settings_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.open_settings(cx);
        if let Some((settings, _)) = &self.settings {
            settings.update(cx, |settings, cx| settings.show(page, cx));
        }
    }

    fn open_dashboard(&mut self, cx: &mut Context<Self>) {
        self.scheduled_open = false;
        self.dashboard_open = true;
        self.main_scheduled = false;
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.set_dashboard(cx));
        self.dismiss_menus(cx);
        if self.dashboard.is_some() {
            cx.notify();
            return;
        }
        let session = self.local.clone();
        let live = self.sidebar.read(cx).live();
        let sidebar = self.sidebar.clone();
        let view = cx.new(|cx| Dashboard::new(session, live, sidebar, cx));
        let events = cx.subscribe(&view, |this, _, event: &DashboardEvent, cx| match event {
            DashboardEvent::Open(session, chat, title) => {
                this.open_machine_chat(session.clone(), *chat, cx);
                if let Some(tab) = this.tabs[this.active].chat_mut() {
                    if !title.is_empty() {
                        tab.title = Some(title.clone());
                    }
                }
            }
            DashboardEvent::Schedules(session) => this.open_scheduled_on(session.clone(), cx),
            DashboardEvent::Settings(session, machine, page, bot) => {
                this.open_session_settings(session.clone(), machine.clone(), cx);
                if let Some((settings, _)) = &this.settings {
                    settings.update(cx, |settings, cx| {
                        settings.show(*page, cx);
                        if *page == Page::Bots {
                            if let Some(bot) = bot {
                                settings.edit_bot(bot.clone(), cx);
                            }
                        }
                    });
                }
            }
            DashboardEvent::Sidebar => {
                this.sidebar_open = !this.sidebar_open;
                cx.notify();
            }
        });
        self.dashboard = Some((view, events));
        cx.notify();
    }

    fn open_settings(&mut self, cx: &mut Context<Self>) {
        let machine = self.sidebar.read(cx).machine();
        self.open_session_settings(self.session.clone(), machine, cx);
    }

    /// The header's machine switcher: reopen Settings on the same page for the chosen machine.
    fn switch_settings_machine(&mut self, machine: MachineKey, cx: &mut Context<Self>) {
        let paired = machine.clone();
        let reopen = move |this: &mut Self, session: Session, cx: &mut Context<Self>| {
            let page = this
                .settings
                .as_ref()
                .map(|(settings, _)| settings.read(cx).page());
            this.open_session_settings(session, machine.clone(), cx);
            if let (Some(page), Some((settings, _))) = (page, &this.settings) {
                settings.update(cx, |settings, cx| settings.show(page, cx));
            }
        };
        let Some(id) = paired else {
            let local = self.local.clone();
            reopen(self, local, cx);
            return;
        };
        crate::net::run(
            cx,
            async move { Session::paired(&id).await },
            move |this, result, cx| {
                if let Ok(session) = result {
                    reopen(this, session, cx);
                }
            },
        );
    }

    /// Show another machine in the sidebar; new chats start there. Open tabs keep their own
    /// machines. A paired machine is verified first; one that cannot be reached opens the
    /// machine settings instead of switching.
    fn switch_machine(&mut self, machine: MachineKey, cx: &mut Context<Self>) {
        self.switching += 1;
        let request = self.switching;
        let Some(id) = machine.clone() else {
            let local = self.local.clone();
            self.show_machine(local, None, cx);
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
                    Ok(session) => this.show_machine(session, machine, cx),
                    Err(_) => this.open_settings_page(Page::Machines, cx),
                }
            },
        );
    }

    fn show_machine(&mut self, session: Session, machine: MachineKey, cx: &mut Context<Self>) {
        if session.runtime_id == self.session.runtime_id {
            return;
        }
        self.session = session.clone();
        // The Scheduled list belongs to the machine it was opened on.
        self.scheduled = None;
        self.scheduled_open = false;
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.set_machine(session, machine, cx));
        let chat_id = self.tabs[self.active]
            .chat()
            .filter(|tab| tab.session.runtime_id == self.session.runtime_id)
            .and_then(|tab| tab.chat_id);
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.set_selected(chat_id, cx));
        cx.notify();
    }

    fn open_session_settings(
        &mut self,
        session: Session,
        machine: MachineKey,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_menus(cx);
        let chat_id = self
            .tabs
            .get(self.active)
            .and_then(OpenTab::chat)
            .filter(|tab| tab.session.runtime_id == session.runtime_id)
            .and_then(|tab| tab.chat_id);
        let settings = cx.new(|cx| Settings::new(session, cx));
        let live = self.sidebar.read(cx).live();
        settings.update(cx, |settings, cx| {
            settings.set_chat_context(chat_id, cx);
            settings.set_machines(live, machine, cx);
        });
        let subscription = cx.subscribe(
            &settings,
            |this: &mut Self, _settings, event: &SettingsEvent, cx| match event {
                SettingsEvent::Close => {
                    this.settings = None;
                    cx.notify();
                }
                SettingsEvent::Machine(machine) => {
                    this.switch_settings_machine(machine.clone(), cx)
                }
            },
        );
        self.settings = Some((settings, subscription));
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

    /// The Call button: the sheet with the call's settings, until it is closed.
    fn open_call(&mut self, session: Session, cx: &mut Context<Self>) {
        self.dismiss_menus(cx);
        let sheet = cx.new(|cx| CallSheet::new(session, cx));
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

    /// The Advanced model settings row: the dialog for the chat's model, until it closes.
    fn open_model_settings(
        &mut self,
        chat: Entity<ChatView>,
        target: ModelSettingsTarget,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_menus(cx);
        let session = self.chat_session(&chat);
        let dialog = cx.new(|cx| ModelSettingsDialog::new(session, chat, target, cx));
        let subscription = cx.subscribe(
            &dialog,
            |this: &mut Self, _dialog, event: &ModelSettingsEvent, cx| match event {
                ModelSettingsEvent::Close => {
                    this.advanced = None;
                    cx.notify();
                }
            },
        );
        self.advanced = Some((dialog, subscription));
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

    fn tab_title(&self, index: usize, cx: &gpui::App) -> String {
        match &self.tabs[index] {
            OpenTab::Chat(tab) => match tab.chat_id {
                None => "New chat".to_owned(),
                Some(chat_id) => (tab.session.runtime_id == self.session.runtime_id)
                    .then(|| self.sidebar.read(cx).title_of(chat_id))
                    .flatten()
                    .or_else(|| tab.title.clone())
                    .unwrap_or_else(|| "New chat".to_owned()),
            },
            OpenTab::Editor(entry) => entry.view.read(cx).title(),
        }
    }

    pub fn toggle_tools(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs[self.active].chat() {
            tab.view.update(cx, |chat, cx| chat.toggle_tools(cx));
        }
    }

    pub(crate) fn active_chat(&self) -> Option<&Entity<ChatView>> {
        (!self.dashboard_open && !self.scheduled_open)
            .then(|| self.tabs[self.active].chat().map(|tab| &tab.view))
            .flatten()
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
        if (self.dashboard_open || self.scheduled_open)
            && (command.category().is_some()
                || matches!(
                    command,
                    Command::FocusComposer
                        | Command::FocusDown
                        | Command::FocusUp
                        | Command::FocusRight
                        | Command::Projects
                ))
        {
            self.select_tab(self.active, cx);
        }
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
            if let Some(tab) = self.tabs[self.active].chat() {
                if tab
                    .view
                    .update(cx, |chat, cx| chat.panel_tab_command(command, window, cx))
                {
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
            Command::NewTab => self.push_tab(None, cx),
            Command::Call => {
                let session = self.tabs[self.active]
                    .chat()
                    .map(|tab| tab.session.clone())
                    .unwrap_or_else(|| self.session.clone());
                self.open_call(session, cx);
            }
            Command::FocusComposer => {
                if let Some(tab) = self.tabs[self.active].chat() {
                    tab.view
                        .update(cx, |chat, cx| chat.focus_composer(window, cx));
                }
            }
            Command::Search => self.open_search(cx),
            Command::Projects => {
                if let Some(tab) = self.tabs[self.active].chat() {
                    tab.view
                        .update(cx, |chat, cx| chat.choose_project(window, cx));
                }
            }
            Command::Shortcuts => self.open_settings_page(Page::Shortcuts, cx),
            Command::Reasoning => {
                if let Some(tab) = self.tabs[self.active].chat() {
                    tab.view.update(cx, |chat, cx| chat.toggle_reasoning(cx));
                }
            }
            Command::Copy => {
                if let Some(tab) = self.tabs[self.active].chat() {
                    tab.view.update(cx, |chat, cx| chat.copy_last_response(cx));
                }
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
                if let Some(tab) = self.tabs[self.active].chat() {
                    tab.view.update(cx, |chat, cx| chat.toggle_sidebar(cx));
                }
            }
            Command::AddressBar | Command::NextSubagent | Command::MainChat => {
                if let Some(tab) = self.tabs[self.active].chat() {
                    tab.view
                        .update(cx, |chat, cx| chat.panel_command(command, window, cx));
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
        if self.sidebar.read(cx).creating_project() {
            self.cancel_leader();
            return;
        }
        if key == "escape" && modifiers == gpui::Modifiers::default() {
            // Focused surfaces have already had first refusal while this key bubbled.
            // Keep closing modals protected until their exit has finished, too.
            if self.settings.is_some()
                || self.search.is_some()
                || self.palette.is_some()
                || self.call.is_some()
                || self.advanced.is_some()
                || self.saved_files.is_some()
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
            || self.advanced.is_some()
            || self.saved_files.is_some()
            || self
                .palette
                .as_ref()
                .is_some_and(|(palette, _)| !palette.read(cx).is_closing())
        {
            if self.leader {
                self.cancel_leader();
                cx.notify();
            }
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
        if resolution != Resolution::Pass {
            cx.stop_propagation();
        }
        if let Resolution::Action(action) = resolution {
            if let Some(command) = Command::from_shortcut(action) {
                self.execute(command, window, cx);
            }
        }
    }

    /// The title row's start, over the sidebar: the Kanto mark and the sidebar toggle. It narrows
    /// with the sidebar, as the web's `.titlebar .brand`.
    fn brand(&self, theme: Theme, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex_none()
            .w(px(width))
            .h_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .pl(px(18.))
            .pr(px(8.))
            .child(icons::icon(icons::KANTO_MARK, px(18.), theme.secondary))
            .child(div().flex_1())
            .child(
                chrome_button(
                    "sidebar-toggle",
                    icons::PANEL,
                    if self.sidebar_open {
                        theme.secondary
                    } else {
                        theme.muted
                    },
                    theme,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.sidebar_open = !this.sidebar_open;
                    cx.notify();
                })),
            )
    }

    /// The open tabs and +, after the brand in the title row.
    fn tab_strip(
        &self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let page_shown = self.dashboard_open || self.scheduled_open;
        let mut strip = div()
            .id("chat-tabs")
            .debug_selector(|| "tab-strip".into())
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.))
            .pl(px(8.));
        for index in 0..self.tabs.len() {
            strip = strip.child(self.tab(
                index,
                index == self.active && !page_shown,
                theme,
                window,
                cx,
            ));
        }
        strip.child(
            chrome_button("chat-tab-new", icons::PLUS, theme.muted, theme)
                .ml(px(2.))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.new_chat(cx))),
        )
    }

    /// One tab: its icon, or a status glyph while its chat runs, the title, and a close button
    /// shown on hover.
    fn tab(
        &self,
        index: usize,
        active: bool,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let live = self.sidebar.read(cx).live();
        let (key, status) = match &self.tabs[index] {
            OpenTab::Chat(tab) => (
                tab.view.entity_id(),
                tab.chat_id.and_then(|id| {
                    crate::sidebar::status_glyph(
                        live.read(cx).status(&tab.session.runtime_id, id),
                        theme,
                        format!("tab-{}", tab.view.entity_id()),
                    )
                }),
            ),
            OpenTab::Editor(tab) => (tab.view.entity_id(), None),
        };
        let (icon, faces) = match &self.tabs[index] {
            OpenTab::Chat(tab) => (
                icons::MESSAGE_SQUARE,
                tab.chat_id
                    .filter(|_| tab.session.runtime_id == self.session.runtime_id)
                    .map(|chat_id| self.sidebar.read(cx).faces_of(chat_id))
                    .unwrap_or_default(),
            ),
            OpenTab::Editor(_) => (icons::FILE, Vec::new()),
        };
        let group = SharedString::from(format!("chat-tab-{key}"));
        let (normal, hover) = if active {
            (theme.selected, theme.selected)
        } else {
            (transparent_black(), theme.hover)
        };
        // The same status as the sidebar replaces the tab icon. In idle tabs the bot
        // faces look at the pointer, and plain chats keep their message icon.
        let host =
            crate::avatar::Host::new(SharedString::from(format!("{group}-gaze")), window, cx);
        let glyph = status.unwrap_or_else(|| {
            if let [face] = faces.as_slice() {
                crate::avatar::avatar("tab-face", face.clone(), 16., theme)
                    .host(&host)
                    .into_any_element()
            } else if faces.len() > 1 {
                crate::avatar::cluster(&faces, 16., theme, Some(&host))
            } else {
                icons::icon(
                    icon,
                    px(14.),
                    if active { theme.secondary } else { theme.muted },
                )
                .into_any_element()
            }
        });
        div()
            .id(group.clone())
            .bg(normal)
            .text_color(if active { theme.text } else { theme.secondary })
            .hover(move |style| style.bg(hover).text_color(theme.text))
            .group(group.clone())
            .debug_selector(move || format!("tab-{index}"))
            .child(host.layer())
            .flex_shrink()
            .min_w_0()
            .max_w(px(200.))
            .h(px(ROW))
            .flex()
            .flex_row()
            .items_center()
            .pr(px(2.))
            .rounded(px(RADIUS))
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
                    .pl(px(10.))
                    .pr(px(2.))
                    .text_size(px(TEXT_SMALL))
                    .font_weight(FontWeight(450.))
                    .cursor_pointer()
                    .child(glyph)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .single_line()
                            .child(self.tab_title(index, cx)),
                    )
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.select_tab(index, cx)),
                    ),
            )
            .child(
                crate::motion::feedback(
                    div().id(SharedString::from(format!("chat-tab-close-{key}"))),
                    transparent_black(),
                    theme.hover,
                    theme.hover,
                    theme.motion,
                )
                .foreground(theme.muted, theme.text, theme.text)
                .flex_none()
                .size(px(20.))
                .ml(px(2.))
                .rounded(px(4.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .opacity(0.)
                .group_hover(group, |style| style.opacity(1.))
                .face(1., move |color, _| {
                    icons::icon(icons::CLOSE, px(12.), color).into_any_element()
                })
                .on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.close_tab(index, cx)),
                ),
            )
            .into_any_element()
    }
}

/// A 28px icon button on the chrome: muted, lit on hover. `color` is its resting colour.
pub(crate) fn chrome_button(
    id: &'static str,
    icon: &'static str,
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
        icons::icon(icon, px(14.), color).into_any_element()
    })
}

/// The web's running status glyph: an accent ring with a lit arc, turning.
pub(crate) fn status_running(theme: Theme, key: impl std::fmt::Display) -> AnyElement {
    let glyph = gpui::svg()
        .path(icons::STATUS_RUNNING)
        .size(px(14.))
        .flex_none()
        .text_color(theme.accent);
    if !theme.motion {
        return glyph.into_any_element();
    }
    glyph
        .with_animation(
            SharedString::from(format!("tab-running-{key}")),
            gpui::Animation::new(std::time::Duration::from_millis(900)).repeat(),
            |glyph, turn| {
                glyph.with_transformation(gpui::Transformation::rotate(gpui::percentage(turn)))
            },
        )
        .into_any_element()
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        if let Some(command) = self.pending_command.take() {
            self.execute(command, window, cx);
        }
        if !self.focus.contains_focused(window, cx) {
            window.focus(&self.focus);
        }
        let page_shown = self.dashboard_open || self.scheduled_open;
        let visible_transcript = (!page_shown)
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
        let inactive_focus = if page_shown {
            &self.chat_focus
        } else {
            &self.page_focus
        };
        if inactive_focus.contains_focused(window, cx) {
            window.focus(&self.focus);
        }
        let main_progress =
            self.main_slide
                .draw(if page_shown { 1. } else { 0. }, theme.motion, window);
        let (body, panel_view): (AnyElement, bool) = match &self.tabs[self.active] {
            OpenTab::Chat(tab) => (tab.view.clone().into_any_element(), false),
            OpenTab::Editor(entry) => (entry.view.clone().into_any_element(), true),
        };
        let page = if self.main_scheduled {
            self.scheduled
                .as_ref()
                .map(|(view, _)| view.clone().into_any_element())
        } else {
            self.dashboard
                .as_ref()
                .map(|(view, _)| view.clone().into_any_element())
        };
        // Each layer keeps its full width while crossing the clipped content area.
        let chat_panel = div()
            .absolute()
            .top_0()
            .left(gpui::relative(main_progress))
            .size_full()
            .track_focus(&self.chat_focus)
            .when(main_progress == 1., |panel| panel.invisible())
            .when(panel_view, |panel| {
                panel.child(crate::settings::appearance::background::backdrop(
                    crate::settings::appearance::background::Scene::Panel,
                    1.,
                    None,
                    theme,
                ))
            })
            .child(body)
            .when(page_shown, |panel| {
                panel.child(div().absolute().inset_0().occlude())
            });
        let page_panel = div()
            .absolute()
            .top_0()
            .left(gpui::relative(main_progress - 1.))
            .size_full()
            .track_focus(&self.page_focus)
            .when(main_progress == 0., |panel| panel.invisible())
            .child(crate::settings::appearance::background::backdrop(
                crate::settings::appearance::background::Scene::Panel,
                1.,
                None,
                theme,
            ))
            .children(page)
            .when(!page_shown, |panel| {
                panel.child(div().absolute().inset_0().occlude())
            });
        let progress = self
            .sidebar_slide
            .draw(self.sidebar_open, theme.motion, window);
        let sidebar_width = RAIL * progress;
        // The brand narrows from the rail to the collapsed width with the sidebar.
        let brand_width = COLLAPSED_BRAND + (RAIL - COLLAPSED_BRAND) * progress;
        let title_row = div()
            .debug_selector(|| "title-row".into())
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .h(px(TITLE_ROW))
            .bg(theme.chrome)
            .child(self.brand(theme, brand_width, cx))
            .child(self.tab_strip(theme, window, cx));
        let mut content = div().flex_1().min_h_0().flex().flex_row();
        if progress > 0. {
            content = content.child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(sidebar_width))
                    .h_full()
                    .overflow_hidden()
                    .child(
                        div()
                            .absolute()
                            .right_0()
                            .h_full()
                            .track_focus(&self.sidebar_focus)
                            .child(self.sidebar.clone()),
                    ),
            );
        }
        // The inset content panel: a hairline and rounded corners on the chrome, 8px from the
        // window's edges. Its left margin grows to 8px as the sidebar collapses. What it shows
        // paints no background of its own, so the rounded corners stay clean.
        content = content.child(
            div()
                .debug_selector(|| "content-panel".into())
                .flex_1()
                .min_w_0()
                .ml(px(PANEL_MARGIN * (1. - progress)))
                .mr(px(PANEL_MARGIN))
                .mb(px(PANEL_MARGIN))
                .border_1()
                .border_color(theme.line)
                .rounded(px(RADIUS_PANEL))
                .bg(theme.bg)
                .overflow_hidden()
                .relative()
                .child(chat_panel)
                .child(page_panel),
        );
        let mut root = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.chrome)
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                // A held dismissal must not reach the next surface or cancel the run.
                if key.key == "escape" && event.is_held {
                    cx.stop_propagation();
                    return;
                }
                // During the slide both layers paint. Tab skips the outgoing layer;
                // once off screen, invisible() omits its entire paint/tab-stop tree.
                if main_progress != if page_shown { 1. } else { 0. }
                    && key.key == "tab"
                    && !key.modifiers.control
                    && !key.modifiers.alt
                    && !key.modifiers.platform
                {
                    let inactive = if page_shown {
                        &this.chat_focus
                    } else {
                        &this.page_focus
                    };
                    let mut first = None;
                    loop {
                        if key.modifiers.shift {
                            window.focus_prev();
                        } else {
                            window.focus_next();
                        }
                        let focused = window.focused(cx);
                        if !inactive.contains_focused(window, cx) {
                            break;
                        }
                        if first == focused {
                            window.focus(&this.focus);
                            break;
                        }
                        if first.is_none() {
                            first = focused;
                        }
                    }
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
            .child(title_row)
            .child(content);
        if self.leader {
            let workspace = cx.entity().downgrade();
            root = root.child(navigation::leader_menu(
                theme,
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
        if let Some((dialog, _)) = &self.advanced {
            root = root.child(dialog.clone());
        }
        if let Some((saved_files, _)) = &self.saved_files {
            root = root.child(saved_files.clone());
        }
        if let Some((settings, _)) = &self.settings {
            root = root.child(settings.clone());
        }
        root
    }
}

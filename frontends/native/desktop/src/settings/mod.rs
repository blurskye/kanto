//! The settings window: a rail of 23 pages in five groups beside the inset page panel, as the
//! desktop web draws it. App pages use this device; the others follow the chosen machine.

mod about;
mod agents;
pub(crate) mod appearance;
mod backup;
mod bots;
pub(crate) mod browser;
pub mod catalog;
mod chat_input;
mod connectors;
mod context_memory;
pub(crate) mod detail;
mod devices;
mod diagnostics;
mod editor_terminal;
mod extensions_mcp;
mod general;
mod hooks;
mod language_servers;
pub(crate) mod layout;
mod machines;
mod media;
pub(crate) mod modal;
mod models;
mod network;
mod notifications;
mod permissions;
mod pools;
pub mod prefs;
mod providers;
mod quota_usage;
pub(crate) mod schedules;
mod secrets;
mod secrets_editor;
mod shortcuts;
mod skills;
mod storage;

/// Allow the disposable screenshot build to exercise rejected actions. Release builds never
/// read either capture flag, even if both flags were set.
fn capture_settings_failures() -> bool {
    #[cfg(debug_assertions)]
    {
        option_env!("KANTO_BUILD_SETTINGS_FAILURE_CAPTURE").is_some()
            && std::env::var_os("KANTO_CAPTURE_SETTINGS_FAILURES").is_some()
    }
    #[cfg(not(debug_assertions))]
    {
        false
    }
}
#[cfg(test)]
mod tests;

use crate::composer::input::{InputEvent, TextInput};
use crate::icons;
use crate::live::{Live, MachineKey};
use crate::session::Session;
use crate::single_line::SingleLine;
use crate::theme::{px, Theme, RADIUS, RADIUS_PANEL, ROW, TEXT_BASE, TEXT_CAPTION, TEXT_SMALL};
use about::AboutPage;
use agents::AgentsPage;
use backup::BackupPage;
use bots::BotsPage;
use catalog::{hits, Hit, Page, GROUPS};
use connectors::ConnectorsPage;
use context_memory::ContextMemoryPage;
use detail::Trail;
use devices::DevicesPage;
use diagnostics::DiagnosticsPage;
use editor_terminal::EditorTerminalPage;
use extensions_mcp::ExtensionsMcpPage;
use general::GeneralPage;
use gpui::{
    div, prelude::*, svg, AnyElement, ClickEvent, Context, Div, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, KeyDownEvent, Render, SharedString, Subscription, Window,
};
use hooks::HooksPage;
use machines::MachinesPage;
use media::MediaPage;
use network::NetworkPage;
use permissions::PermissionsPage;
use pools::PoolsPage;
use providers::ProvidersPage;
use quota_usage::QuotaUsagePage;
use secrets::SecretsPage;
use shortcuts::ShortcutsPage;
pub(crate) use shortcuts::{resolve as resolve_shortcut, resolve_sequence};
use skills::SkillsPage;
use storage::StoragePage;

/// The rail's width, beside the page panel.
const RAIL: f32 = 280.;
/// The reading column, and the wider one for tables.
const PAGE: f32 = 768.;
const WIDE_PAGE: f32 = 1120.;

/// What the settings window tells its owner.
pub enum SettingsEvent {
    /// "Back to app" was chosen.
    Close,
    /// Another machine was chosen in the header's switcher.
    Machine(MachineKey),
}

/// A dropdown Settings itself draws, on the Appearance and Notifications pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Menu {
    Scale,
    CodeSize,
    QuietFrom,
    QuietUntil,
}

/// The settings window and the page it shows.
pub struct Settings {
    page: Page,
    page_opened: std::time::Instant,
    focus: FocusHandle,
    focus_pending: bool,
    /// The highlighted search result, moved with Up and Down.
    hit: usize,
    search: Entity<TextInput>,
    _search_changes: Subscription,
    trail: Entity<Trail>,
    _trail_changes: Subscription,
    /// The machines the header can switch between, and the one these pages read.
    machines: Option<(Entity<Live>, MachineKey, Subscription)>,
    general: Entity<GeneralPage>,
    agents: Entity<AgentsPage>,
    tools: Entity<PermissionsPage>,
    browser: Entity<browser::BrowserPage>,
    pools: Entity<PoolsPage>,
    usage: Entity<QuotaUsagePage>,
    context_memory: Entity<ContextMemoryPage>,
    editor_terminal: Entity<EditorTerminalPage>,
    skills_page: Entity<SkillsPage>,
    extensions_mcp: Entity<ExtensionsMcpPage>,
    bots_page: Entity<BotsPage>,
    _bot_navigation: Subscription,
    connectors_page: Entity<ConnectorsPage>,
    hooks_page: Entity<HooksPage>,
    machines_page: Entity<MachinesPage>,
    devices_page: Entity<DevicesPage>,
    secrets_page: Entity<SecretsPage>,
    diagnostics_page: Entity<DiagnosticsPage>,
    storage_page: Entity<StoragePage>,
    media_page: Entity<MediaPage>,
    network_page: Entity<NetworkPage>,
    backup_page: Entity<BackupPage>,
    about_page: Entity<AboutPage>,
    providers: Entity<ProvidersPage>,
    shortcuts: Entity<ShortcutsPage>,
    models: Entity<models::ModelsPage>,
    menu: Option<Menu>,
    preference_feedback: prefs::Feedback,
    notification_sound: Option<bool>,
    notification_request_pending: bool,
    background_error: Option<appearance::background::ActionError>,
    custom_accent: Entity<TextInput>,
    custom_accent_open: bool,
    appearance_error: Option<String>,
}

impl EventEmitter<SettingsEvent> for Settings {}

impl Settings {
    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextInput::new(cx, "Search settings", false, false));
        let search_changes =
            cx.subscribe(&search, |this: &mut Self, input, event: &InputEvent, cx| {
                let query = input.read(cx).text().to_owned();
                let found = hits(&query);
                match event {
                    InputEvent::Changed => this.hit = 0,
                    InputEvent::Up | InputEvent::Down if !found.is_empty() => {
                        let step = if matches!(event, InputEvent::Down) {
                            1
                        } else {
                            found.len() - 1
                        };
                        this.hit = (this.hit + step) % found.len();
                    }
                    InputEvent::Submit => {
                        if let Some(hit) = found.get(this.hit).copied() {
                            this.open_hit(hit, cx);
                            this.focus_pending = true;
                        }
                    }
                    _ => {}
                }
                cx.notify();
            });
        let trail = cx.new(|_| Trail::default());
        let trail_changes = cx.observe(&trail, |_, _, cx| cx.notify());
        let general = cx.new(|cx| GeneralPage::new(session.clone(), cx));
        general.update(cx, |page, cx| page.on_open(cx));
        let agents = cx.new(|cx| AgentsPage::new(session.clone(), trail.clone(), cx));
        let tools = cx.new(|cx| PermissionsPage::new(session.clone(), cx));
        let browser = cx.new(|cx| browser::BrowserPage::new(session.clone(), cx));
        let pools = cx.new(|cx| PoolsPage::new(session.clone(), trail.clone(), cx));
        let usage = cx.new(|cx| QuotaUsagePage::new(session.clone(), cx));
        let context_memory = cx.new(|cx| ContextMemoryPage::new(session.clone(), cx));
        let editor_terminal = cx.new(|cx| EditorTerminalPage::new(session.clone(), cx));
        let skills_page = cx.new(|cx| SkillsPage::new(session.clone(), cx));
        let extensions_mcp = cx.new(|cx| ExtensionsMcpPage::new(session.clone(), cx));
        let bots_page = cx.new(|cx| BotsPage::new(session.clone(), trail.clone(), cx));
        let bot_navigation = cx.subscribe(&bots_page, |this, _, _: &bots::OpenSecrets, cx| {
            this.show(Page::Secrets, cx);
        });
        let connectors_page = cx.new(|cx| ConnectorsPage::new(session.clone(), cx));
        let hooks_page = cx.new(|cx| HooksPage::new(session.clone(), cx));
        let machines_page = cx.new(|cx| MachinesPage::new(session.clone(), cx));
        let devices_page = cx.new(|cx| DevicesPage::new_devices(session.clone(), cx));
        let secrets_page = cx.new(|cx| SecretsPage::new(session.clone(), cx));
        let diagnostics_page = cx.new(|cx| DiagnosticsPage::new(session.clone(), cx));
        let storage_page = cx.new(|cx| StoragePage::new(session.clone(), cx));
        let media_page = cx.new(|cx| MediaPage::new(session.clone(), cx));
        let network_page = cx.new(|cx| NetworkPage::new(session.clone(), cx));
        let backup_page = cx.new(|cx| BackupPage::new(session.clone(), cx));
        let about_page = cx.new(|cx| AboutPage::new(session.clone(), cx));
        let models = cx.new(|cx| models::ModelsPage::new(session.clone(), cx));
        let providers = cx.new(|cx| ProvidersPage::new(session, cx));
        let shortcuts = cx.new(ShortcutsPage::new);
        Self {
            page: Page::General,
            page_opened: std::time::Instant::now(),
            focus: cx.focus_handle(),
            focus_pending: true,
            hit: 0,
            search,
            _search_changes: search_changes,
            trail,
            _trail_changes: trail_changes,
            machines: None,
            general,
            agents,
            tools,
            browser,
            pools,
            usage,
            context_memory,
            editor_terminal,
            skills_page,
            extensions_mcp,
            bots_page,
            _bot_navigation: bot_navigation,
            connectors_page,
            hooks_page,
            machines_page,
            devices_page,
            secrets_page,
            diagnostics_page,
            storage_page,
            media_page,
            network_page,
            backup_page,
            about_page,
            providers,
            shortcuts,
            models,
            menu: None,
            preference_feedback: prefs::Feedback::default(),
            notification_sound: None,
            notification_request_pending: false,
            background_error: None,
            custom_accent: cx.new(|cx| TextInput::new(cx, "#RRGGBB", false, false)),
            custom_accent_open: false,
            appearance_error: None,
        }
    }

    /// Keep memory reads scoped to the chat Settings was opened from.
    pub(crate) fn set_chat_context(&mut self, chat_id: Option<i64>, cx: &mut Context<Self>) {
        self.context_memory
            .update(cx, |page, _| page.set_chat_context(chat_id));
    }

    /// The machines the header switches between on machine pages, and the one shown.
    pub(crate) fn set_machines(
        &mut self,
        live: Entity<Live>,
        current: MachineKey,
        cx: &mut Context<Self>,
    ) {
        let changes = cx.observe(&live, |_, _, cx| cx.notify());
        self.machines = Some((live, current, changes));
        cx.notify();
    }

    /// The details open over the pages, for the pages that open one.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn trail(&self) -> Entity<Trail> {
        self.trail.clone()
    }

    pub(crate) fn page(&self) -> Page {
        self.page
    }

    pub(crate) fn edit_bot(&mut self, id: String, cx: &mut Context<Self>) {
        self.bots_page
            .update(cx, |page, cx| page.request_edit(id, cx));
    }

    pub(crate) fn new_bot(&mut self, cx: &mut Context<Self>) {
        self.bots_page.update(cx, |page, cx| page.request_new(cx));
    }

    /// Opens a page. A page that reads the daemon reloads its data first, and keeps unsaved edits.
    pub(crate) fn show(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.page != page {
            self.page_opened = std::time::Instant::now();
            self.preference_feedback = prefs::Feedback::default();
            self.background_error = None;
            self.appearance_error = None;
            self.custom_accent_open = false;
            self.menu = None;
            self.trail.update(cx, |trail, cx| trail.back_to(0, cx));
        }
        self.page = page;
        match page {
            Page::General => self.general.update(cx, |p, cx| p.on_open(cx)),
            Page::Providers => self.providers.update(cx, |p, cx| p.on_open(cx)),
            Page::Models => {
                self.pools.update(cx, |p, cx| p.on_open(cx));
                self.models.update(cx, |p, cx| p.on_open(cx));
            }
            Page::Agents => self.agents.update(cx, |p, cx| p.on_open(cx)),
            Page::Bots => self.bots_page.update(cx, |p, cx| p.on_open(cx)),
            Page::Connectors => self.connectors_page.update(cx, |p, cx| p.on_open(cx)),
            Page::Memory => self.context_memory.update(cx, |p, cx| p.on_open(cx)),
            Page::Media => self.media_page.update(cx, |p, cx| p.on_open(cx)),
            Page::Usage => self.usage.update(cx, |p, cx| p.on_open(cx)),
            Page::Tools => self.tools.update(cx, |p, cx| p.on_open(cx)),
            Page::Browser => self.browser.update(cx, |p, cx| p.on_open(cx)),
            Page::Extensions => self.extensions_mcp.update(cx, |p, cx| p.on_open(cx)),
            Page::Skills => self.skills_page.update(cx, |p, cx| p.on_open(cx)),
            Page::Hooks => self.hooks_page.update(cx, |p, cx| p.on_open(cx)),
            Page::EditorTerminal => self.editor_terminal.update(cx, |p, cx| p.on_open(cx)),
            Page::Machines => {
                self.machines_page.update(cx, |p, cx| p.on_open(cx));
                self.devices_page.update(cx, |p, cx| p.on_open(cx));
            }
            Page::Secrets => self.secrets_page.update(cx, |p, cx| p.on_open(cx)),
            Page::Network => self.network_page.update(cx, |p, cx| p.on_open(cx)),
            Page::Data => {
                self.storage_page.update(cx, |p, cx| p.on_open(cx));
                self.backup_page.update(cx, |p, cx| p.on_open(cx));
                self.about_page.update(cx, |p, cx| p.on_open(cx));
                self.diagnostics_page.update(cx, |p, cx| p.on_open(cx));
            }
            Page::Notifications => self.read_notification_capabilities(false, cx),
            Page::Chat | Page::Appearance | Page::Shortcuts => {}
        }
        cx.notify();
    }

    fn open_hit(&mut self, hit: Hit, cx: &mut Context<Self>) {
        self.show(hit.page, cx);
    }

    fn query(&self, cx: &Context<Self>) -> String {
        self.search.read(cx).text().trim().to_owned()
    }

    fn navigation(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.query(cx);
        let mut list = div()
            .id("settings-navigation")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .pb(px(16.))
            .flex()
            .flex_col();
        if query.is_empty() {
            for group in GROUPS {
                let mut block = div().flex().flex_col().mb(px(14.));
                if group.labelled() {
                    block = block.child(
                        div()
                            .h(px(24.))
                            .px(px(8.))
                            .text_size(px(TEXT_CAPTION))
                            .line_height(px(24.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.muted)
                            .child(group.label),
                    );
                }
                for entry in group.pages {
                    let page = entry.page;
                    block = block.child(
                        nav_row(
                            entry.slug.into(),
                            entry.icon,
                            entry.title,
                            None,
                            page == self.page,
                            false,
                            theme,
                        )
                        .on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| this.show(page, cx)),
                        ),
                    );
                }
                list = list.child(block);
            }
        } else {
            let found = hits(&query);
            if found.is_empty() {
                list = list.child(
                    div()
                        .p(px(8.))
                        .text_size(px(TEXT_SMALL))
                        .text_color(theme.muted)
                        .child(format!("No results for {query}")),
                );
            }
            for (index, hit) in found.into_iter().enumerate() {
                let id = match hit.row {
                    None => SharedString::from(format!("hit-{}", hit.page.slug())),
                    Some(row) => SharedString::from(format!("hit-{}-{row}", hit.page.slug())),
                };
                list = list.child(
                    nav_row(
                        id,
                        hit.page.icon(),
                        hit.title,
                        hit.row.map(|_| hit.page.title()),
                        hit.row.is_none() && hit.page == self.page,
                        index == self.hit,
                        theme,
                    )
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered && this.hit != index {
                            this.hit = index;
                            cx.notify();
                        }
                    }))
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.open_hit(hit, cx)),
                    ),
                );
            }
        }
        let search = div()
            .h(px(ROW))
            .mb(px(10.))
            .px(px(8.))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .rounded(px(RADIUS))
            .border_1()
            .border_color(theme.line)
            .bg(theme.input)
            .text_size(px(TEXT_BASE))
            .child(icons::icon(icons::KIT_SEARCH, px(14.), theme.muted))
            .child(div().flex_1().min_w_0().child(self.search.clone()));
        div()
            .w(px(RAIL))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .pl(px(10.))
            .pr(px(8.))
            .pb(px(8.))
            .bg(theme.chrome)
            .child(
                div()
                    .h(px(44.))
                    .flex_none()
                    .pl(px(8.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(TEXT_BASE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Settings"),
                    )
                    .child(back_button(theme, cx)),
            )
            .child(search)
            .child(list)
    }

    /// The header: the page title, or its breadcrumb while a detail is open, and the machine
    /// switcher on machine pages when there is more than one machine.
    fn header(&self, theme: Theme, inset: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let crumbs: Vec<_> = self.trail.read(cx).on(self.page).cloned().collect();
        let title = |text: SharedString| {
            div()
                .min_w_0()
                .single_line()
                .text_size(px(14.))
                .line_height(px(20.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(text)
        };
        let heading: AnyElement = if crumbs.is_empty() {
            title(self.page.title().into()).into_any_element()
        } else {
            let mut trail = div()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .text_size(px(14.));
            let last = crumbs.len();
            let labels = std::iter::once(SharedString::from(self.page.title()))
                .chain(crumbs.iter().map(|crumb| crumb.label.clone()));
            for (depth, label) in labels.enumerate() {
                if depth == last {
                    trail = trail.child(title(label));
                } else {
                    trail = trail
                        .child(
                            div()
                                .id(("settings-crumb", depth))
                                .h(px(24.))
                                .mx(px(-6.))
                                .px(px(6.))
                                .flex()
                                .items_center()
                                .rounded(px(4.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.muted)
                                .whitespace_nowrap()
                                .hover(move |s| s.bg(theme.hover).text_color(theme.text))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.trail.update(cx, |trail, cx| trail.back_to(depth, cx));
                                }))
                                .child(label),
                        )
                        .child(div().text_color(theme.muted).opacity(0.6).child("/"));
                }
            }
            trail.into_any_element()
        };
        let mut row = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(12.))
            .child(heading);
        if self.page.machine() {
            if let Some(switcher) = self.machine_switcher(theme, cx) {
                row = row.child(div().ml_auto().child(switcher));
            }
        }
        div()
            .h(px(44.))
            .flex_none()
            .px(px(inset))
            .flex()
            .items_center()
            .border_b_1()
            .border_color(theme.line)
            .child(row)
    }

    fn machine_switcher(&self, theme: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let (live, current, _) = self.machines.as_ref()?;
        let machines: Vec<(MachineKey, String, bool)> = live
            .read(cx)
            .machines()
            .iter()
            .map(|machine| {
                (
                    machine.key.clone(),
                    machine.label.clone(),
                    machine.online == Some(false),
                )
            })
            .collect();
        if machines.len() < 2 {
            return None;
        }
        let mut track = layout::segments(theme).h(px(24.));
        for (index, (key, label, offline)) in machines.into_iter().enumerate() {
            let on = key == *current;
            let button =
                layout::segment_base(("settings-machine", index), &label, on, theme).h(px(20.));
            track = track.child(if on {
                button
            } else if offline {
                button.text_color(theme.muted).opacity(0.6)
            } else {
                button
                    .cursor_pointer()
                    .hover(move |s| s.text_color(theme.text))
                    .active(move |s| s.text_color(theme.text))
                    .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                        cx.emit(SettingsEvent::Machine(key.clone()))
                    }))
            });
        }
        Some(track)
    }

    fn page_body(&self, theme: Theme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let stack = |parts: Vec<AnyElement>| {
            let mut stack = div().flex().flex_col().gap(px(32.));
            for part in parts {
                stack = stack.child(part);
            }
            stack.into_any_element()
        };
        match self.page {
            Page::General => self.general.clone().into_any_element(),
            Page::Chat => chat_input::render(self, theme, cx).into_any_element(),
            Page::Appearance => appearance::render(self, theme, window, cx).into_any_element(),
            Page::Notifications => notifications::render(self, theme, cx).into_any_element(),
            Page::Shortcuts => self.shortcuts.clone().into_any_element(),
            Page::Providers => self.providers.clone().into_any_element(),
            Page::Models if self.trail.read(cx).on(Page::Models).next().is_some() => {
                self.pools.clone().into_any_element()
            }
            Page::Models => stack(vec![
                self.pools.clone().into_any_element(),
                self.models.clone().into_any_element(),
            ]),
            Page::Agents => self.agents.clone().into_any_element(),
            Page::Bots => self.bots_page.clone().into_any_element(),
            Page::Connectors => self.connectors_page.clone().into_any_element(),
            Page::Memory => self.context_memory.clone().into_any_element(),
            Page::Media => self.media_page.clone().into_any_element(),
            Page::Usage => self.usage.clone().into_any_element(),
            Page::Tools => self.tools.clone().into_any_element(),
            Page::Browser => self.browser.clone().into_any_element(),
            Page::Extensions => self.extensions_mcp.clone().into_any_element(),
            Page::Skills => self.skills_page.clone().into_any_element(),
            Page::Hooks => self.hooks_page.clone().into_any_element(),
            Page::EditorTerminal => self.editor_terminal.clone().into_any_element(),
            Page::Machines => stack(vec![
                self.machines_page.clone().into_any_element(),
                self.devices_page.clone().into_any_element(),
            ]),
            Page::Secrets => self.secrets_page.clone().into_any_element(),
            Page::Network => self.network_page.clone().into_any_element(),
            Page::Data => stack(vec![
                self.storage_page.clone().into_any_element(),
                self.backup_page.clone().into_any_element(),
                self.about_page.clone().into_any_element(),
                self.diagnostics_page.clone().into_any_element(),
            ]),
        }
    }

    fn page_view(
        &self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let column = if self.page.wide() { WIDE_PAGE } else { PAGE };
        // The title lines up with the page column: 28px in, or the column's own edge.
        let panel = window.viewport_size().width / crate::theme::px(1.) - RAIL - 8. - 2.;
        let inset = ((panel - column) / 2.).max(28.);
        let detail = self.trail.read(cx).on(self.page).next().is_some();
        let body = self.page_body(theme, window, cx);
        let progress = self.page_opened.elapsed().as_secs_f32() / 0.150;
        if theme.motion && progress < 1. {
            let settings = cx.entity().downgrade();
            window.on_next_frame(move |_, cx| {
                let _ = settings.update(cx, |_, cx| cx.notify());
            });
        }
        let opacity = if theme.motion { fade(progress) } else { 1. };
        let content: AnyElement = if detail {
            // An open detail draws its own scrolling column and footer over the list.
            div()
                .flex_1()
                .min_h_0()
                .opacity(opacity)
                .child(body)
                .into_any_element()
        } else {
            div()
                .id(("settings-page", self.page as usize))
                .opacity(opacity)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .pt(px(20.))
                .px(px(28.))
                .pb(px(32.))
                .child(div().w_full().max_w(px(column)).mx_auto().child(body))
                .into_any_element()
        };
        div()
            .flex_1()
            .min_w_0()
            .mt(px(8.))
            .mr(px(8.))
            .mb(px(8.))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(RADIUS_PANEL))
            .border_1()
            .border_color(theme.line)
            .bg(theme.bg)
            .child(self.header(theme, inset, cx))
            .child(content)
    }

    /// Escape: clear the search, close the innermost detail, then the page's dialog, then Settings.
    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let searching = self.search.read(cx).focus_handle(cx).is_focused(window);
        if searching && !self.search.read(cx).text().is_empty() {
            self.search.update(cx, |input, cx| input.set_text("", cx));
            self.hit = 0;
            cx.notify();
            return;
        }
        if self.page == Page::Agents && self.agents.update(cx, |p, cx| p.dismiss_dialog(cx)) {
            return;
        }
        let open = self.trail.read(cx).on(self.page).count();
        if open > 0 {
            self.trail
                .update(cx, |trail, cx| trail.back_to(open - 1, cx));
            return;
        }
        if self.menu.take().is_some() {
            cx.notify();
            return;
        }
        let dismissed = match self.page {
            Page::Appearance if self.custom_accent_open => {
                appearance::close_custom_accent(self, cx);
                true
            }
            Page::Shortcuts => self.shortcuts.update(cx, |p, cx| p.dismiss_dialog(cx)),
            Page::Browser => self.browser.update(cx, |p, cx| p.dismiss(cx)),
            Page::General => self.general.update(cx, |p, cx| p.dismiss_dialog(cx)),
            Page::Providers => self.providers.update(cx, |p, cx| p.dismiss_dialog(cx)),
            Page::Models => self.models.update(cx, |p, cx| p.dismiss_dialog(cx)),
            Page::Media => self.media_page.update(cx, |p, cx| p.dismiss_dialog(cx)),
            Page::Memory => self.context_memory.update(cx, |p, cx| p.dismiss_dialog(cx)),
            _ => false,
        };
        if !dismissed {
            cx.emit(SettingsEvent::Close);
        }
    }

    fn save_preference(
        &mut self,
        action: &'static str,
        error: &'static str,
        next: prefs::Prefs,
        cx: &mut Context<Self>,
    ) {
        general::save(&mut self.preference_feedback, action, error, next, cx);
    }

    /// Opens or closes one of the dropdowns Settings draws.
    pub(crate) fn toggle_menu(&mut self, menu: Menu, open: bool, cx: &mut Context<Self>) {
        self.menu = open.then_some(menu);
        cx.notify();
    }
}

/// One rail row: a 14px icon and the title, with the page's title beside a row's search hit.
fn nav_row(
    id: SharedString,
    icon: &'static str,
    title: &'static str,
    meta: Option<&'static str>,
    current: bool,
    hit: bool,
    theme: Theme,
) -> crate::motion::Feedback {
    let lit = current || hit;
    let mut copy = div()
        .min_w_0()
        .flex()
        .flex_row()
        .items_baseline()
        .gap(px(8.))
        .child(div().min_w_0().single_line().child(title));
    if let Some(meta) = meta {
        copy = copy.child(
            div()
                .flex_none()
                .text_size(px(TEXT_CAPTION))
                .text_color(theme.muted)
                .child(meta),
        );
    }
    let fill = if current { theme.selected } else { theme.hover };
    crate::motion::feedback(
        div()
            .id(id)
            .flex_none()
            .h(px(ROW))
            .px(px(8.))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .rounded(px(RADIUS))
            .text_size(px(TEXT_BASE))
            .line_height(px(20.))
            .cursor_pointer(),
        if lit { fill } else { gpui::transparent_black() },
        fill,
        fill,
        theme.motion,
    )
    .focus_hover()
    .foreground(
        if lit { theme.text } else { theme.secondary },
        theme.text,
        theme.text,
    )
    .colored_child(
        if lit { theme.text } else { theme.muted },
        theme.text,
        theme.text,
        move |color| {
            svg()
                .path(icon)
                .size(px(14.))
                .flex_none()
                .text_color(color)
                .into_any_element()
        },
    )
    .child(copy)
}

fn back_button(theme: Theme, cx: &mut Context<Settings>) -> impl IntoElement {
    div()
        .id("settings-back")
        .group("settings-back")
        .h(px(ROW))
        .px(px(8.))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .rounded(px(RADIUS))
        .text_size(px(TEXT_SMALL))
        .text_color(theme.secondary)
        .hover(move |style| style.bg(theme.hover).text_color(theme.text))
        .cursor_pointer()
        .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(SettingsEvent::Close)))
        .child(
            svg()
                .path(icons::KIT_BACK)
                .size(px(14.))
                .flex_none()
                .text_color(theme.secondary)
                .group_hover("settings-back", move |style| style.text_color(theme.text)),
        )
        .child("Back to app")
}

/// The web's cubic-bezier(.22, 1, .36, 1) page fade, with time on the x axis.
fn fade(progress: f32) -> f32 {
    if progress <= 0. {
        return 0.;
    }
    if progress >= 1. {
        return 1.;
    }
    let (mut low, mut high) = (0., 1.);
    for _ in 0..16 {
        let t = (low + high) / 2.;
        let x = 3. * (1. - t) * (1. - t) * t * 0.22 + 3. * (1. - t) * t * t * 0.36 + t * t * t;
        if x < progress {
            low = t;
        } else {
            high = t;
        }
    }
    let t = (low + high) / 2.;
    1. - (1. - t).powi(3)
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        if std::mem::take(&mut self.focus_pending) {
            window.focus(&self.focus);
        }
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "tab" {
                    if event.keystroke.modifiers.shift {
                        window.focus_prev();
                    } else {
                        window.focus_next();
                    }
                    cx.stop_propagation();
                } else if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.escape(window, cx);
                }
            }))
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            // The settings window takes every click: nothing behind it may open a menu.
            .occlude()
            .flex()
            .flex_row()
            .bg(theme.chrome)
            .text_color(theme.text)
            .child(self.navigation(theme, cx))
            .child(self.page_view(theme, window, cx))
    }
}

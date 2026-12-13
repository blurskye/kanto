//! The side panel's tabs as Brave's (mock Workbench.svelte, workbench.css): a 42px strip of
//! floating rounded tabs on the chrome colour, or a column of 32px rows at the panel's left
//! (vertical tabs, a preference). Tabs are instances: several of a kind, the pinned ones first and
//! drawn as their icon, and the closed ones kept for Reopen closed tab. A right click, Shift+F10 or
//! the menu key opens the tab menu.

use super::{ChatSidebar, SidebarEvent, SidebarTab, Tab};
use crate::chat::browser::ProfileChoice;
use crate::{
    icons,
    settings::prefs,
    theme::{px, Theme},
    workspace::{opens_tab_menu, tab_fade, tab_ink},
};
use gpui::{
    div, prelude::*, AnyElement, Bounds, ClickEvent, Context, CursorStyle, FocusHandle,
    KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, SharedString, Window,
};
use kanto_contracts::tools::project::BackgroundJob;
use std::time::Duration;

/// The strip's height. Its tabs float 6px below its top, 31px tall with 8px corners.
pub(super) const STRIP: f32 = 42.;
const TAB_HEIGHT: f32 = 31.;
const TAB_RADIUS: f32 = 8.;
/// Tabs shrink from 180px. Browser tabs reserve extra room for the profile badge.
const TAB_MIN: f32 = 52.;
const TAB_MAX: f32 = 180.;
const TAB_PINNED: f32 = 40.;
/// How much of a title that doesn't fit fades out at its end.
const TAB_FADE: f32 = 18.;
/// The column's rows; its width, dragged between 140 and 360 (200 until it is); 48px collapsed.
const ROW: f32 = 32.;
const COLUMN: f32 = 200.;
const COLUMN_MIN: f32 = 140.;
const COLUMN_MAX: f32 = 360.;
pub(super) const COLUMN_COLLAPSED: f32 = 48.;
/// The strip and the column slide into each other's place this fast.
pub(super) const SWITCH: Duration = Duration::from_millis(200);
/// The tab menu, as the app's other menus: 240px wide, 30px rows.
const MENU_WIDTH: f32 = 240.;
const MENU_ROW: f32 = 30.;
/// Duplicate in profile's list, beside the menu 4px off (`.wbt-sub`).
const SUB_WIDTH: f32 = 200.;
const SUB_GAP: f32 = 4.;
/// The menu's own padding and hairline, which the rows sit inside.
const MENU_INSET: f32 = 5.;
const MENU_SEPARATOR: f32 = 9.;
/// Reopen closed tab remembers this many.
const CLOSED_KEPT: usize = 25;

/// How the panel lays out its tabs: the saved preferences, or a change not saved yet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PanelLayout {
    pub(super) vertical: bool,
    pub(super) collapsed: bool,
    pub(super) column: f32,
}

impl PanelLayout {
    pub(super) fn saved() -> Self {
        let prefs = prefs::current();
        Self {
            vertical: prefs.panel_vertical,
            collapsed: prefs.panel_column_collapsed,
            column: column_width(prefs.panel_column),
        }
    }
}

/// The column's saved width; 0 when it was never dragged.
fn column_width(saved: u16) -> f32 {
    if saved == 0 {
        COLUMN
    } else {
        f32::from(saved).clamp(COLUMN_MIN, COLUMN_MAX)
    }
}

/// A row of the tab menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TabAction {
    NewTab,
    Reload,
    Duplicate,
    DuplicateInProfile,
    Pin,
    Unpin,
    Mute,
    Unmute,
    Close,
    CloseOthers,
    CloseAfter,
    Reopen,
    Vertical,
}

impl TabAction {
    /// The words, which say "below" in place of "to the right" in the column.
    fn label(self, vertical: bool) -> &'static str {
        match self {
            Self::NewTab if vertical => "New tab below",
            Self::NewTab => "New tab to the right",
            Self::Reload => "Reload",
            Self::Duplicate => "Duplicate",
            Self::DuplicateInProfile => "Duplicate in profile",
            Self::Pin => "Pin",
            Self::Unpin => "Unpin",
            Self::Mute => "Mute tab",
            Self::Unmute => "Unmute tab",
            Self::Close => "Close",
            Self::CloseOthers => "Close other tabs",
            Self::CloseAfter if vertical => "Close tabs below",
            Self::CloseAfter => "Close tabs to the right",
            Self::Reopen => "Reopen closed tab",
            Self::Vertical => "Use vertical tabs",
        }
    }

    fn hint(self) -> Option<&'static str> {
        match self {
            Self::Reload => Some("Ctrl+R"),
            Self::Close => Some("Ctrl+W"),
            Self::Reopen => Some("Ctrl+Shift+T"),
            _ => None,
        }
    }

    /// The menu's groups, with a hairline between them.
    fn group(self) -> u8 {
        match self {
            Self::NewTab => 0,
            Self::Reload
            | Self::Duplicate
            | Self::DuplicateInProfile
            | Self::Pin
            | Self::Unpin
            | Self::Mute
            | Self::Unmute => 1,
            Self::Close | Self::CloseOthers | Self::CloseAfter | Self::Reopen => 2,
            Self::Vertical => 3,
        }
    }
}

/// A closed tab Reopen closed tab brings back where it stood: a browser tab on its page and
/// profile, a command's output on its command. An editor comes back from the chat's closed
/// editors with its files; a terminal starts a fresh shell.
pub(super) struct ClosedTab {
    kind: SidebarTab,
    pinned: bool,
    at: usize,
    page: Option<String>,
    profile: String,
    job: Option<BackgroundJob>,
}

/// The tab menu, open on one tab at a point of the window. `highlight` is the row the arrow keys
/// are on; a menu opened with the mouse has none until an arrow key is pressed.
pub(super) struct TabMenu {
    tab: FocusHandle,
    at: Point<Pixels>,
    highlight: Option<usize>,
    /// Duplicate in profile's list is open, with the row the arrow keys are on.
    sub: Option<Option<usize>>,
    /// The list opens left of the menu: the panel is at the window's right edge.
    sub_left: bool,
}

/// Where a tab goes in a row of `len` other tabs whose first `pinned` are pinned: as near
/// `wanted` as keeping the pinned tabs first allows.
pub(super) fn ordered_index(wanted: usize, pinned_tab: bool, pinned: usize, len: usize) -> usize {
    if pinned_tab {
        wanted.min(pinned)
    } else {
        wanted.clamp(pinned, len)
    }
}

/// What stands for a tab: a loading page's ring, its site icon, or its kind's icon.
#[derive(Clone)]
enum Face {
    Loading,
    Site(gpui::ImageSource),
    Kind(&'static str),
}

fn face(face: Face, id: SharedString, color: gpui::Hsla, theme: Theme) -> AnyElement {
    match face {
        Face::Loading => div()
            .size(px(16.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .child(crate::workspace::status_running(theme, id))
            .into_any_element(),
        Face::Site(image) => gpui::img(image)
            .size(px(16.))
            .flex_none()
            .object_fit(gpui::ObjectFit::Contain)
            .into_any_element(),
        Face::Kind(path) => icons::icon(path, px(16.), color).into_any_element(),
    }
}

/// Keep the site icon visible even on pinned and collapsed tabs. The initial
/// occupies the lower right corner of a 26px cluster, inside the tab bounds.
fn badged(face: AnyElement, badge: Option<gpui::Div>) -> AnyElement {
    let Some(badge) = badge else {
        return face;
    };
    div()
        .relative()
        .flex_none()
        .size(px(26.))
        .child(div().absolute().top(px(2.)).left_0().child(face))
        .child(badge.absolute().right_0().bottom_0())
        .into_any_element()
}

/// A title that fades out at its end under a wash of the tab's fill, centred while it fits.
fn title_line(
    title: SharedString,
    rest: gpui::Hsla,
    hovered: Option<(SharedString, gpui::Hsla)>,
) -> gpui::Div {
    div()
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .items_center()
        .overflow_hidden()
        .child(div().flex_none().mx_auto().whitespace_nowrap().child(title))
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .w(px(TAB_FADE))
                .bg(tab_fade(rest))
                .when_some(hovered, |fade, (group, washed)| {
                    fade.group_hover(group, move |style| style.bg(tab_fade(washed)))
                }),
        )
}

/// A translucent overlay laid on an opaque fill, as one opaque colour.
fn washed(fill: gpui::Hsla, overlay: gpui::Hsla) -> gpui::Hsla {
    crate::motion::mix(fill, gpui::Hsla { a: 1., ..overlay }, overlay.a)
}

fn small_icon(path: &'static str, color: gpui::Hsla) -> AnyElement {
    div()
        .flex_none()
        .flex()
        .child(icons::icon(path, px(12.), color))
        .into_any_element()
}

/// A 28px round button of the column's head.
fn round_button(
    id: &'static str,
    icon: &'static str,
    tip: &'static str,
    theme: Theme,
) -> crate::motion::Feedback {
    crate::motion::feedback(
        div().id(id),
        gpui::transparent_black(),
        theme.hover,
        theme.hover,
        theme.motion,
    )
    .foreground(theme.secondary, theme.text, theme.text)
    .debug_selector(move || id.to_owned())
    .flex_none()
    .size(px(28.))
    .rounded_full()
    .flex()
    .items_center()
    .justify_center()
    .cursor_pointer()
    .tooltip(crate::tooltip::text(tip))
    .face(1., move |color, _| {
        icons::icon(icon, px(14.), color).into_any_element()
    })
}

impl ChatSidebar {
    pub(super) fn layout(&self) -> PanelLayout {
        self.layout_edit.unwrap_or_else(PanelLayout::saved)
    }

    /// The panel draws its tabs in a column, with its own close button at the column's top.
    pub(crate) fn vertical_tabs(&self) -> bool {
        self.layout().vertical
    }

    /// Shows a layout at once and saves it; a failed save keeps it for this session and says so.
    fn set_layout(&mut self, layout: PanelLayout, cx: &mut Context<Self>) {
        self.layout_edit = Some(layout);
        cx.notify();
        if !prefs::saves_started(cx) {
            return;
        }
        prefs::set(
            cx,
            move |prefs| {
                prefs.panel_vertical = layout.vertical;
                prefs.panel_column_collapsed = layout.collapsed;
                prefs.panel_column = layout.column.round() as u16;
            },
            move |this: &mut Self, result, cx| {
                if result.is_err() {
                    crate::toast::show("Couldn't save the side panel's tabs.", cx);
                } else if this.layout_edit == Some(layout) {
                    this.layout_edit = None;
                }
                cx.notify();
            },
        );
    }

    fn pinned_count(&self) -> usize {
        self.tabs.iter().take_while(|tab| tab.pinned).count()
    }

    fn tab_index(&self, focus: &FocusHandle) -> Option<usize> {
        self.tabs.iter().position(|tab| &tab.focus == focus)
    }

    /// Moves the tab at `from` to `to`, keeping the same tab active.
    fn move_tab(&mut self, from: usize, to: usize) {
        let active = self.active.map(|index| self.tabs[index].focus.clone());
        let tab = self.tabs.remove(from);
        self.tabs.insert(to.min(self.tabs.len()), tab);
        self.active = active.and_then(|focus| self.tab_index(&focus));
    }

    /// Puts a new tab as near `wanted` as the pinned tabs allow, and shows it.
    pub(super) fn insert_tab(
        &mut self,
        mut tab: Tab,
        wanted: usize,
        pinned: bool,
        cx: &mut Context<Self>,
    ) {
        self.pause_surface(cx);
        tab.pinned = pinned;
        let at = ordered_index(wanted, pinned, self.pinned_count(), self.tabs.len());
        self.tabs.insert(at, tab);
        self.active = Some(at);
        self.menu = false;
        self.sync_surface(cx);
    }

    /// Pins the tab (it goes to the end of the pinned tabs) or unpins it (just after them).
    pub(super) fn toggle_pin(&mut self, index: usize, cx: &mut Context<Self>) {
        self.tabs[index].pinned = !self.tabs[index].pinned;
        let others = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(at, tab)| *at != index && tab.pinned)
            .count();
        self.move_tab(index, others);
        cx.notify();
    }

    /// A blank tab after the one at `index` (at the end without one), which lists the kinds to
    /// open in it.
    pub(super) fn new_tab_after(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        let mut tab = Tab::new(SidebarTab::New, cx);
        // Beside a browser tab, a browser opened in it takes that tab's profile.
        tab.profile = index
            .and_then(|index| self.tabs.get(index))
            .and_then(|tab| tab.browser.as_ref())
            .map(|browser| browser.read(cx).binding().0.to_owned())
            .filter(|profile| !profile.is_empty());
        let wanted = index.map_or(self.tabs.len(), |index| index + 1);
        self.insert_tab(tab, wanted, false, cx);
    }

    /// Whether a tab can be copied: a kind with one tab per chat, a command's output and a blank
    /// tab can't.
    fn duplicable(&self, index: usize) -> bool {
        matches!(
            self.tabs[index].kind,
            SidebarTab::Browser | SidebarTab::Editor | SidebarTab::Terminal
        )
    }

    /// A second tab like the one at `index`, just after it: a browser tab on the same page and
    /// profile, an editor on the same project, a new shell.
    pub(super) fn duplicate(&mut self, index: usize, cx: &mut Context<Self>) {
        if !self.duplicable(index) {
            return;
        }
        let (kind, pinned) = (self.tabs[index].kind, self.tabs[index].pinned);
        let source = self.tabs[index].browser.as_ref().map(|browser| {
            let browser = browser.read(cx);
            (browser.binding().0.to_owned(), browser.page_url())
        });
        let tab = match source {
            Some((profile, page)) => self.browser_tab(profile, page, cx),
            None => self.make_tab(kind, false, cx),
        };
        self.insert_tab(tab, index + 1, pinned, cx);
    }

    /// Duplicate in profile: a copy of the browser tab at `index` on `profile`, just after it.
    pub(super) fn duplicate_in(&mut self, index: usize, profile: String, cx: &mut Context<Self>) {
        let Some(browser) = self.tabs[index].browser.clone() else {
            return;
        };
        let page = browser.read(cx).page_url();
        let pinned = self.tabs[index].pinned;
        let tab = self.browser_tab(profile, page, cx);
        self.insert_tab(tab, index + 1, pinned, cx);
    }

    /// The profiles Duplicate in profile lists for the tab at `index`, and the tab's own.
    fn profile_choices(&self, index: usize, cx: &gpui::App) -> (Vec<ProfileChoice>, String) {
        self.tabs[index]
            .browser
            .as_ref()
            .map(|browser| {
                let browser = browser.read(cx);
                (browser.profile_choices(), browser.binding().0.to_owned())
            })
            .unwrap_or_default()
    }

    fn browser_tab(
        &mut self,
        profile: String,
        page: Option<String>,
        cx: &mut Context<Self>,
    ) -> Tab {
        let browser = self.browser(profile, cx);
        if let Some(page) = page {
            browser.update(cx, |view, cx| view.open_on(page, cx));
        }
        Tab {
            browser: Some(browser),
            ..Tab::new(SidebarTab::Browser, cx)
        }
    }

    /// Keeps what Reopen closed tab needs of the tab at `index`, which is closing. A blank tab
    /// leaves nothing; a tab already closing was kept when it began to.
    pub(super) fn remember_closed(&mut self, index: usize, cx: &mut Context<Self>) {
        let tab = &self.tabs[index];
        let browser = tab.browser.as_ref().map(|browser| browser.read(cx));
        if tab.kind == SidebarTab::New
            || tab.close_requested
            || browser.is_some_and(|browser| browser.closing())
        {
            return;
        }
        let closed = ClosedTab {
            kind: tab.kind,
            pinned: tab.pinned,
            at: index,
            page: browser.and_then(|browser| browser.page_url()),
            profile: browser
                .map(|browser| browser.binding().0.to_owned())
                .unwrap_or_default(),
            job: tab
                .command
                .as_ref()
                .map(|command| command.read(cx).job.clone()),
        };
        if self.closed.len() == CLOSED_KEPT {
            self.closed.remove(0);
        }
        self.closed.push(closed);
    }

    /// Brings back the last closed tab where it stood, and shows it. A kind with one tab per chat
    /// that is open again goes to that tab.
    pub(super) fn reopen(&mut self, cx: &mut Context<Self>) {
        let Some(closed) = self.closed.pop() else {
            return;
        };
        let single = closed.kind == SidebarTab::Desktop || closed.kind.place().is_some();
        let open = self.tabs.iter().position(|tab| {
            (single && tab.kind == closed.kind)
                || tab
                    .command
                    .as_ref()
                    .zip(closed.job.as_ref())
                    .is_some_and(|(command, job)| command.read(cx).job.id == job.id)
        });
        if let Some(index) = open {
            self.select(index, cx);
            return;
        }
        let tab = match closed.kind {
            SidebarTab::Browser => self.browser_tab(closed.profile, closed.page, cx),
            SidebarTab::Command => match closed.job {
                Some(job) => self.command_tab(job, cx),
                None => return,
            },
            kind => self.make_tab(kind, true, cx),
        };
        self.insert_tab(tab, closed.at, closed.pinned, cx);
    }

    pub(super) fn can_reopen(&self) -> bool {
        !self.closed.is_empty()
    }

    /// Closes the unpinned tabs other than the one at `index`, or only those after it, and shows
    /// it.
    pub(super) fn close_others(&mut self, index: usize, after_only: bool, cx: &mut Context<Self>) {
        self.select(index, cx);
        let doomed: Vec<FocusHandle> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(at, tab)| *at != index && !tab.pinned && (!after_only || *at > index))
            .map(|(_, tab)| tab.focus.clone())
            .collect();
        for focus in doomed {
            if let Some(at) = self.tab_index(&focus) {
                self.close(at, cx);
            }
        }
    }

    /// The tab menu's rows for the tab at `index`, each with whether it can run.
    pub(super) fn tab_menu_rows(&self, index: usize, cx: &gpui::App) -> Vec<(TabAction, bool)> {
        let tab = &self.tabs[index];
        let unpinned = |at: usize, tab: &Tab| at != index && !tab.pinned;
        let others = self
            .tabs
            .iter()
            .enumerate()
            .any(|(at, tab)| unpinned(at, tab));
        let after = self
            .tabs
            .iter()
            .enumerate()
            .any(|(at, tab)| at > index && unpinned(at, tab));
        let mut rows = vec![(TabAction::NewTab, true)];
        if tab.kind == SidebarTab::Browser {
            rows.push((TabAction::Reload, true));
        }
        rows.push((TabAction::Duplicate, self.duplicable(index)));
        if tab.kind == SidebarTab::Browser {
            let choices = !self.profile_choices(index, cx).0.is_empty();
            rows.push((TabAction::DuplicateInProfile, choices));
        }
        rows.push((
            if tab.pinned {
                TabAction::Unpin
            } else {
                TabAction::Pin
            },
            true,
        ));
        // Only the page on screen plays: a hidden browser tab is paused.
        let sound = tab
            .browser
            .as_ref()
            .filter(|_| self.active == Some(index))
            .and_then(|browser| browser.read(cx).sound());
        if let Some(muted) = sound {
            rows.push((
                if muted {
                    TabAction::Unmute
                } else {
                    TabAction::Mute
                },
                true,
            ));
        }
        rows.extend([
            (TabAction::Close, true),
            (TabAction::CloseOthers, others),
            (TabAction::CloseAfter, after),
            (TabAction::Reopen, self.can_reopen()),
            (TabAction::Vertical, true),
        ]);
        rows
    }

    /// Opens the tab menu on the tab at `index`: at the pointer for a right click, under the tab
    /// with its first row lit for the keyboard.
    pub(super) fn open_tab_menu(
        &mut self,
        index: usize,
        at: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = false;
        let from_keys = at.is_none();
        let at = at.unwrap_or_else(|| {
            let bounds = self.tab_bounds.borrow().get(&index).copied();
            bounds.map_or(gpui::point(px(0.), px(STRIP)), |bounds| {
                gpui::point(bounds.left(), bounds.bottom() + px(4.))
            })
        });
        let highlight = from_keys
            .then(|| self.tab_menu_rows(index, cx).iter().position(|(_, on)| *on))
            .flatten();
        // The menu snaps inside the window; its list goes left when it wouldn't fit to the right.
        let room = window.viewport_size().width;
        let left = at.x.min(room - px(MENU_WIDTH + 8.));
        let sub_left = left + px(MENU_WIDTH + SUB_GAP + SUB_WIDTH + 8.) > room;
        self.tab_menu = Some(TabMenu {
            tab: self.tabs[index].focus.clone(),
            at,
            highlight,
            sub: None,
            sub_left,
        });
        window.focus(&self.tab_menu_focus);
        cx.notify();
    }

    fn close_tab_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.tab_menu.take() {
            window.focus(&menu.tab);
            cx.notify();
        }
    }

    /// The context-menu key or Shift+F10 on a tab, or on the panel itself for the tab it shows.
    pub(super) fn tab_menu_shortcut(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.menu || !opens_tab_menu(&event.keystroke) {
            return false;
        }
        let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.focus.is_focused(window))
            .or(self.active)
        else {
            return false;
        };
        self.open_tab_menu(index, None, window, cx);
        true
    }

    /// Runs a row of the tab menu on the tab it was opened on.
    pub(super) fn choose_tab_action(
        &mut self,
        focus: FocusHandle,
        action: TabAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if action == TabAction::DuplicateInProfile {
            self.open_profile_list(None, cx);
            return;
        }
        self.tab_menu = None;
        let Some(index) = self.tab_index(&focus) else {
            self.focus_surface(window, cx);
            return;
        };
        match action {
            TabAction::NewTab => self.new_tab_after(Some(index), cx),
            TabAction::Reload => {
                self.select(index, cx);
                if let Some(browser) = self.tabs[index].browser.clone() {
                    browser.update(cx, |view, cx| view.press_toolbar("F5", cx));
                }
            }
            TabAction::Duplicate => self.duplicate(index, cx),
            TabAction::DuplicateInProfile => {}
            TabAction::Pin | TabAction::Unpin => self.toggle_pin(index, cx),
            TabAction::Mute | TabAction::Unmute => {
                if let Some(browser) = self.tabs[index].browser.clone() {
                    browser.update(cx, |view, cx| view.set_muted(action == TabAction::Mute, cx));
                }
            }
            TabAction::Close => self.close(index, cx),
            TabAction::CloseOthers => self.close_others(index, false, cx),
            TabAction::CloseAfter => self.close_others(index, true, cx),
            TabAction::Reopen => self.reopen(cx),
            TabAction::Vertical => {
                let layout = self.layout();
                self.set_layout(
                    PanelLayout {
                        vertical: !layout.vertical,
                        ..layout
                    },
                    cx,
                );
            }
        }
        self.focus_surface(window, cx);
        cx.notify();
    }

    /// The menu's keys: Up and Down move between the rows that can run, Enter or Space runs one,
    /// Escape closes it. Right opens Duplicate in profile's list; there, Left or Escape closes it.
    fn tab_menu_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some((focus, highlight, sub)) = self
            .tab_menu
            .as_ref()
            .map(|menu| (menu.tab.clone(), menu.highlight, menu.sub))
        else {
            return;
        };
        let Some(index) = self.tab_index(&focus) else {
            return;
        };
        if let Some(lit) = sub {
            let (choices, _) = self.profile_choices(index, cx);
            match event.keystroke.key.as_str() {
                "down" | "up" if !choices.is_empty() => {
                    let next = match (lit, event.keystroke.key == "down") {
                        (None, true) => 0,
                        (None, false) => choices.len() - 1,
                        (Some(at), true) => (at + 1) % choices.len(),
                        (Some(at), false) => (at + choices.len() - 1) % choices.len(),
                    };
                    self.open_profile_list(Some(next), cx);
                }
                "enter" | "space" => {
                    if let Some(choice) = lit.and_then(|lit| choices.get(lit)) {
                        self.choose_profile_copy(focus, choice.id.clone(), window, cx);
                    }
                }
                "left" | "escape" => self.close_profile_list(cx),
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        let rows = self.tab_menu_rows(index, cx);
        let live: Vec<usize> = (0..rows.len()).filter(|row| rows[*row].1).collect();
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
                    if rows[row].0 == TabAction::DuplicateInProfile {
                        self.open_profile_list(Some(0), cx);
                    } else {
                        self.choose_tab_action(focus, rows[row].0, window, cx);
                    }
                }
            }
            "right"
                if highlight
                    .is_some_and(|row| rows[row] == (TabAction::DuplicateInProfile, true)) =>
            {
                self.open_profile_list(Some(0), cx);
            }
            "escape" => self.close_tab_menu(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Opens Duplicate in profile's list, with `lit` the row the arrow keys are on.
    fn open_profile_list(&mut self, lit: Option<usize>, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.tab_menu {
            if menu.sub != Some(lit) {
                menu.sub = Some(lit);
                cx.notify();
            }
        }
    }

    fn close_profile_list(&mut self, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.tab_menu {
            if menu.sub.take().is_some() {
                cx.notify();
            }
        }
    }

    /// A profile of Duplicate in profile's list: the copy opens there, after the tab.
    fn choose_profile_copy(
        &mut self,
        focus: FocusHandle,
        profile: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tab_menu = None;
        if let Some(index) = self.tab_index(&focus) {
            self.duplicate_in(index, profile, cx);
        }
        self.focus_surface(window, cx);
        cx.notify();
    }

    /// The tab menu over everything, where it was opened, with Duplicate in profile's list beside
    /// it while that is open.
    pub(super) fn tab_menu(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.tab_menu.as_ref()?;
        let index = self.tab_index(&menu.tab)?;
        let vertical = self.layout().vertical;
        let focus = menu.tab.clone();
        let mut surface = crate::dropdown::surface(theme)
            .id("panel-tab-menu")
            .debug_selector(|| "panel-tab-menu".into())
            .flex_none()
            .w(px(MENU_WIDTH))
            .track_focus(&self.tab_menu_focus)
            .on_key_down(cx.listener(Self::tab_menu_key));
        let mut group = None;
        // How far down the menu Duplicate in profile is, for its list to line up with it.
        let mut y = MENU_INSET;
        let mut list_at = 0.;
        for (row, (action, enabled)) in self.tab_menu_rows(index, cx).into_iter().enumerate() {
            if group.is_some_and(|group| group != action.group()) {
                surface = surface.child(crate::dropdown::separator(theme));
                y += MENU_SEPARATOR;
            }
            group = Some(action.group());
            let listing = action == TabAction::DuplicateInProfile;
            if listing {
                list_at = y;
            }
            y += MENU_ROW;
            let label = div().flex_1().min_w_0().child(action.label(vertical));
            let hint = action.hint().map(|hint| {
                div()
                    .flex_none()
                    .text_size(px(11.5))
                    .text_color(theme.muted)
                    .child(hint)
            });
            let checked = (action == TabAction::Vertical && vertical)
                .then(|| crate::dropdown::row_check(theme));
            let more = listing.then(|| small_icon(icons::CHEVRON_RIGHT, theme.muted));
            let line = if enabled {
                let focus = focus.clone();
                crate::dropdown::row(SharedString::from(format!("panel-tab-menu-{row}")), theme)
                    .h(px(MENU_ROW))
                    .debug_selector(move || format!("panel-tab-menu-{row}"))
                    .child(label)
                    .children(hint)
                    .children(checked)
                    .children(more)
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.choose_tab_action(focus.clone(), action, window, cx)
                    }))
                    .into_any_element()
            } else {
                crate::dropdown::item(theme)
                    .h(px(MENU_ROW))
                    .text_color(theme.muted)
                    .opacity(0.55)
                    .child(label)
                    .children(hint)
                    .children(more)
                    .into_any_element()
            };
            let lit = menu.highlight == Some(row) || (listing && menu.sub.is_some());
            surface = surface.child(
                div()
                    .id(("panel-tab-menu-host", row))
                    .rounded(px(crate::dropdown::MENU_ROW_RADIUS))
                    .when(lit, |row| row.bg(theme.hover))
                    // Pointing at Duplicate in profile opens its list; any other row closes it.
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if !*hovered {
                            return;
                        }
                        if listing && enabled {
                            this.open_profile_list(None, cx);
                        } else {
                            this.close_profile_list(cx);
                        }
                    }))
                    .child(line),
            );
        }
        let list = menu
            .sub
            .map(|lit| self.profile_list(index, focus.clone(), lit, list_at, theme, cx));
        let at = if menu.sub_left && list.is_some() {
            gpui::point(menu.at.x - px(SUB_WIDTH + SUB_GAP), menu.at.y)
        } else {
            menu.at
        };
        // The menu and its list are one box, so a press in either is not a press outside.
        let mut menus = div()
            .flex()
            .items_start()
            .gap(px(SUB_GAP))
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.tab_menu = None;
                cx.notify();
            }));
        menus = match (list, menu.sub_left) {
            (Some(list), true) => menus.child(list).child(surface),
            (Some(list), false) => menus.child(surface).child(list),
            (None, _) => menus.child(surface),
        };
        Some(
            gpui::deferred(
                gpui::anchored()
                    .position_mode(gpui::AnchoredPositionMode::Window)
                    .position(at)
                    .snap_to_window_with_margin(px(8.))
                    .child(crate::motion::pop(
                        "panel-tab-menu-enter",
                        crate::motion::POP_DROP,
                        menus,
                    )),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    /// Duplicate in profile's list (`.wbt-sub`): each profile with its colour, a check on the
    /// tab's own, level with its row.
    fn profile_list(
        &self,
        index: usize,
        focus: FocusHandle,
        lit: Option<usize>,
        top: f32,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (choices, current) = self.profile_choices(index, cx);
        let mut list = crate::dropdown::surface(theme)
            .id("panel-tab-profiles")
            .debug_selector(|| "panel-tab-profiles".into())
            .flex_none()
            .w(px(SUB_WIDTH))
            .mt(px(top - MENU_INSET));
        for (row, choice) in choices.into_iter().enumerate() {
            let badge = choice.badge(21., theme);
            let check = (choice.id == current).then(|| crate::dropdown::row_check(theme));
            let focus = focus.clone();
            let id = choice.id;
            list = list.child(
                div()
                    .rounded(px(crate::dropdown::MENU_ROW_RADIUS))
                    .when(lit == Some(row), |row| row.bg(theme.hover))
                    .child(
                        crate::dropdown::row(("panel-tab-profile", row), theme)
                            .h(px(MENU_ROW))
                            .child(badge)
                            .child(div().flex_1().min_w_0().truncate().child(choice.label))
                            .children(check)
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.choose_profile_copy(focus.clone(), id.clone(), window, cx)
                            })),
                    ),
            );
        }
        list.into_any_element()
    }

    fn badge_of(&self, index: usize, theme: Theme, cx: &gpui::App) -> Option<gpui::Div> {
        let browser = self.tabs[index].browser.as_ref()?;
        Some(
            browser
                .read(cx)
                .current_profile()
                .badge(16., theme)
                .debug_selector(move || format!("panel-tab-profile-badge-{index}")),
        )
    }

    fn face_of(&self, index: usize, cx: &gpui::App) -> Face {
        let tab = &self.tabs[index];
        match tab.browser.as_ref().map(|browser| browser.read(cx)) {
            // As in a browser, a loading page's tab turns its site icon into the ring.
            Some(browser) if browser.loading() => Face::Loading,
            Some(browser) => browser
                .icon()
                .map_or(Face::Kind(tab.kind.icon()), Face::Site),
            None => Face::Kind(tab.kind.icon()),
        }
    }

    fn title_of(&self, index: usize, cx: &gpui::App) -> SharedString {
        let tab = &self.tabs[index];
        match &tab.browser {
            Some(browser) => browser.read(cx).title().to_owned().into(),
            None => super::tab_title(&self.tabs[..index], tab.kind).into(),
        }
    }

    /// Whether the tab's page is muted, which its tab shows.
    fn muted(&self, index: usize, cx: &gpui::App) -> bool {
        self.tabs[index]
            .browser
            .as_ref()
            .is_some_and(|browser| browser.read(cx).sound() == Some(true))
    }

    /// The tab's box as drawn, for a menu opened from the keyboard.
    fn track_bounds(&self, index: usize) -> impl IntoElement {
        let bounds = self.tab_bounds.clone();
        gpui::canvas(
            move |rect: Bounds<Pixels>, _, _| {
                bounds.borrow_mut().insert(index, rect);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
    }

    /// The 42px strip on the chrome colour: a bot chat's faces, the tabs and a round + after them.
    pub(super) fn strip(
        &self,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut tabs = div()
            .id("surface-strip")
            .overflow_x_scroll()
            .flex_initial()
            .min_w_0()
            .h_full()
            .flex()
            .items_center();
        for index in 0..self.tabs.len() {
            tabs = tabs.child(self.strip_tab(index, theme, window, cx));
        }
        let plus = div()
            .id("surface-new")
            .debug_selector(|| "panel-new-tab".into())
            .track_focus(&self.new_focus)
            .focus(move |style| style.bg(theme.selected))
            .flex_none()
            .ml(px(6.))
            .size(px(28.))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .when(self.menu, |plus| plus.bg(theme.hover))
            .hover(move |style| style.bg(theme.hover))
            .child(icons::icon(
                icons::PLUS,
                px(14.),
                if self.menu {
                    theme.text
                } else {
                    theme.secondary
                },
            ))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                if this.menu {
                    this.dismiss_menu(window, cx);
                } else {
                    this.show_menu(window, cx);
                }
            }));
        div()
            .relative()
            .flex_none()
            .h(px(STRIP))
            .flex()
            .items_center()
            .pr(px(42.))
            .text_size(px(12.))
            .bg(theme.chrome)
            .children(self.faces(theme, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .pt(px(1.))
                    .pl(px(8.))
                    .child(tabs)
                    // An empty panel lists the kinds itself, so + would only repeat them.
                    .when(!self.tabs.is_empty(), |strip| {
                        strip.child(crate::dropdown::floating(
                            plus,
                            self.menu.then(|| self.picker(theme, true, cx)),
                            crate::dropdown::Placement::Below { end: false },
                            px(6.),
                            cx.listener(|this, _, window, cx| {
                                this.dismiss_menu(window, cx);
                            }),
                        ))
                    }),
            )
            .into_any_element()
    }

    /// One tab of the strip, floating on the chrome: the active one a card (the selected tab's
    /// fill, ring and shadow), 1px separators between the others, the title fading out and × on
    /// hover or when active. A pinned tab is its icon alone, its title the tooltip.
    fn strip_tab(
        &self,
        index: usize,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tab = &self.tabs[index];
        let active = self.active == Some(index);
        let pinned = tab.pinned;
        let keyboard = tab.focus.is_focused(window) && !tab.pointer_focus;
        let ink = tab_ink(theme);
        let group = SharedString::from(format!("workbench-tab-{index}"));
        let color = if active || keyboard {
            theme.text
        } else {
            ink.idle_text
        };
        let face_id = SharedString::from(format!("browser-tab-{index}"));
        let face_kind = self.face_of(index, cx);
        let badge = self.badge_of(index, theme, cx);
        let title = self.title_of(index, cx);
        let muted = self.muted(index, cx);
        // Leave the badge and close button their own space when the title shrinks to zero.
        let browser = badge.is_some();
        let min_width = if browser {
            if muted {
                86.
            } else {
                64.
            }
        } else {
            TAB_MIN
        };
        // The hairline between two tabs hides beside the active tab and the hovered one.
        let separator = (index > 0 && !active && self.active != Some(index - 1)).then(|| {
            div()
                .absolute()
                .left_0()
                .top(px(8.))
                .bottom(px(8.))
                .w(px(1.))
                .group_hover(
                    SharedString::from(format!("workbench-tab-{}", index - 1)),
                    |style| style.opacity(0.),
                )
                .child(
                    div()
                        .size_full()
                        .bg(theme.line)
                        .group_hover(group.clone(), |style| style.opacity(0.)),
                )
        });
        let rest = if active { ink.fill } else { theme.chrome };
        let hovered = (!active).then(|| (group.clone(), washed(theme.chrome, theme.hover)));
        let select = cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.select(index, cx);
            this.focus_surface(window, cx);
        });
        tab.feedback(index, active, theme, window)
            .group(group.clone())
            .debug_selector(move || format!("panel-tab-{index}"))
            .relative()
            .h(px(TAB_HEIGHT))
            .rounded(px(TAB_RADIUS))
            .flex()
            .flex_row()
            .items_center()
            .text_size(px(13.))
            .line_height(px(16.))
            .when(active, |tab| tab.font_weight(gpui::FontWeight::MEDIUM))
            .map(|tab| {
                if pinned {
                    tab.flex_none()
                        .w(px(if browser && muted { 52. } else { TAB_PINNED }))
                } else {
                    tab.flex_initial()
                        .w(px(TAB_MAX))
                        .min_w(px(min_width))
                        .max_w(px(TAB_MAX))
                }
            })
            .when(active, |tab| {
                // The ring is drawn inside the edge, as the mock's inset shadow, and takes no room.
                tab.shadow(vec![ink.shadow.clone()]).child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(TAB_RADIUS))
                        .border_1()
                        .border_color(if keyboard { theme.accent } else { ink.ring }),
                )
            })
            .children(separator)
            .child(self.track_bounds(index))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.tabs[index].pointer_focus = true;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_tab_menu(index, Some(event.position), window, cx);
                }),
            )
            .cursor_pointer()
            .foreground(color, theme.text, theme.text)
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                this.tabs[index].pointer_focus = false;
                cx.notify();
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    this.select(index, cx);
                    this.focus_surface(window, cx);
                    cx.stop_propagation();
                }
            }))
            .colored_child(color, theme.text, theme.text, move |color| {
                div()
                    .id(("surface-tab-main", index))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(if browser { 4. } else { 7. }))
                    .cursor_pointer()
                    .text_color(color)
                    .map(|main| {
                        if pinned {
                            main.justify_center()
                                .tooltip(crate::tooltip::text(title.clone()))
                        } else {
                            main.pl(px(if browser { 6. } else { 13. }))
                        }
                    })
                    .child(badged(face(face_kind, face_id, color, theme), badge))
                    .when(!pinned, |main| main.child(title_line(title, rest, hovered)))
                    .when(muted, |main| {
                        main.child(small_icon(icons::SB_VOLUME_X, theme.muted))
                    })
                    .on_click(select)
                    .into_any_element()
            })
            .when(!pinned, |tab| {
                tab.child(
                    crate::motion::feedback(
                        div().id(("surface-close", index)),
                        gpui::transparent_black(),
                        theme.hover,
                        theme.hover,
                        theme.motion,
                    )
                    .foreground(theme.muted, theme.text, theme.text)
                    .debug_selector(move || format!("panel-tab-close-{index}"))
                    .when(!active, |close| {
                        close
                            .invisible()
                            .group_hover(group.clone(), |style| style.visible())
                    })
                    .flex_none()
                    .size(px(18.))
                    .ml(px(4.))
                    .mr(px(6.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .colored_child(theme.muted, theme.text, theme.text, move |color| {
                        icons::icon(icons::CLOSE, px(10.), color).into_any_element()
                    })
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            this.close(index, cx);
                            this.focus_surface(window, cx);
                        },
                    )),
                )
            })
            .into_any_element()
    }

    /// The vertical tabs: a column on the chrome colour at the panel's left, its head with the
    /// collapse and close buttons, then 32px rows and + New tab. Its right edge drags its width.
    pub(super) fn column(
        &self,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let layout = self.layout();
        let collapsed = layout.collapsed;
        let collapse_tip = if collapsed {
            "Expand tabs"
        } else {
            "Collapse tabs"
        };
        let head = div()
            .flex_none()
            .h(px(30.))
            .mb(px(4.))
            .flex()
            .items_center()
            .child(
                round_button("panel-column-collapse", icons::PANEL, collapse_tip, theme).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        let layout = this.layout();
                        this.set_layout(
                            PanelLayout {
                                collapsed: !layout.collapsed,
                                ..layout
                            },
                            cx,
                        );
                    }),
                ),
            )
            .when(!collapsed, |head| {
                head.children(self.faces(theme, cx))
                    .child(div().flex_1())
                    .child(
                        round_button(
                            "panel-column-close",
                            icons::PANEL_RIGHT,
                            "Close side panel",
                            theme,
                        )
                        .on_click(
                            cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(SidebarEvent::Close)),
                        ),
                    )
            });
        let mut rows = div()
            .id("surface-column-rows")
            .flex()
            .flex_col()
            .gap(px(2.))
            .min_h_0()
            .overflow_y_scroll();
        for index in 0..self.tabs.len() {
            rows = rows.child(self.column_row(index, collapsed, theme, window, cx));
        }
        let new_tab = crate::motion::feedback(
            div().id("surface-column-new"),
            gpui::transparent_black(),
            theme.hover,
            theme.hover,
            theme.motion,
        )
        .foreground(theme.secondary, theme.text, theme.text)
        .debug_selector(|| "panel-column-new".into())
        .track_focus(&self.new_focus)
        .flex_none()
        .h(px(ROW))
        .rounded(px(TAB_RADIUS))
        .flex()
        .items_center()
        .text_size(px(13.))
        .cursor_pointer()
        .map(|row| {
            if collapsed {
                row.justify_center()
                    .tooltip(crate::tooltip::text("New tab"))
            } else {
                row.pl(px(9.))
            }
        })
        .colored_child(theme.secondary, theme.text, theme.text, move |color| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_color(color)
                .child(icons::icon(icons::PLUS, px(16.), color))
                .when(!collapsed, |row| row.child("New tab"))
                .into_any_element()
        })
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            let last = this.tabs.len().checked_sub(1);
            this.new_tab_after(last, cx);
            this.focus_surface(window, cx);
        }));
        let width = if collapsed {
            COLUMN_COLLAPSED
        } else {
            layout.column
        };
        div()
            .id("surface-column")
            .debug_selector(|| "panel-column".into())
            .relative()
            .flex_none()
            .w(px(width))
            .h_full()
            .flex()
            .flex_col()
            .p(px(6.))
            .border_r_1()
            .border_color(theme.line)
            .bg(theme.chrome)
            .child(head)
            .child(rows.child(new_tab))
            .when(!collapsed, |column| {
                column.child(
                    div()
                        .id("surface-column-resize")
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right(px(-3.))
                        .w(px(6.))
                        .cursor(CursorStyle::ResizeLeftRight)
                        .hover(move |style| style.bg(theme.secondary.opacity(0.35)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, event: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.column_drag =
                                    Some((f32::from(event.position.x), this.layout().column));
                            }),
                        ),
                )
            })
            .into_any_element()
    }

    /// One row of the column: the icon and the title (the icon alone collapsed), the active one in
    /// the toolbar's colour, × on hover.
    fn column_row(
        &self,
        index: usize,
        collapsed: bool,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tab = &self.tabs[index];
        let active = self.active == Some(index);
        let pinned = tab.pinned;
        let keyboard = tab.focus.is_focused(window) && !tab.pointer_focus;
        let group = SharedString::from(format!("workbench-row-{index}"));
        let color = if active || keyboard {
            theme.text
        } else {
            theme.secondary
        };
        let face_id = SharedString::from(format!("browser-row-{index}"));
        let face_kind = self.face_of(index, cx);
        let badge = self.badge_of(index, theme, cx);
        let title = self.title_of(index, cx);
        let muted = self.muted(index, cx);
        let rest = if active { theme.content } else { theme.chrome };
        let hovered = (!active).then(|| (group.clone(), washed(theme.chrome, theme.hover)));
        let select = cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.select(index, cx);
            this.focus_surface(window, cx);
        });
        let (normal, hover) = if active {
            (theme.content, theme.content)
        } else if keyboard {
            (theme.hover, theme.hover)
        } else {
            (gpui::transparent_black(), theme.hover)
        };
        crate::motion::feedback(
            div()
                .id(("surface-row", index))
                .group(group.clone())
                .track_focus(&tab.focus),
            normal,
            hover,
            hover,
            false,
        )
        .debug_selector(move || format!("panel-row-{index}"))
        .relative()
        .flex_none()
        .h(px(ROW))
        .rounded(px(TAB_RADIUS))
        .flex()
        .items_center()
        .text_size(px(13.))
        .when(keyboard, |row| row.border_1().border_color(theme.accent))
        .child(self.track_bounds(index))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                this.tabs[index].pointer_focus = true;
                cx.notify();
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.open_tab_menu(index, Some(event.position), window, cx);
            }),
        )
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            this.tabs[index].pointer_focus = false;
            cx.notify();
            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                this.select(index, cx);
                this.focus_surface(window, cx);
                cx.stop_propagation();
            }
        }))
        .cursor_pointer()
        .foreground(color, theme.text, theme.text)
        .colored_child(color, theme.text, theme.text, move |color| {
            div()
                .id(("surface-row-main", index))
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_color(color)
                .map(|main| {
                    if collapsed {
                        main.justify_center()
                            .tooltip(crate::tooltip::text(title.clone()))
                    } else {
                        main.pl(px(9.))
                    }
                })
                .child(badged(face(face_kind, face_id, color, theme), badge))
                .when(!collapsed, |main| {
                    main.child(left_title(title, rest, hovered))
                })
                .when(muted && !collapsed, |main| {
                    main.child(small_icon(icons::SB_VOLUME_X, theme.muted))
                })
                .when(pinned && !collapsed, |main| {
                    main.child(
                        div()
                            .pr(px(8.))
                            .child(small_icon(icons::SB_PIN, theme.muted)),
                    )
                })
                .on_click(select)
                .into_any_element()
        })
        .when(!pinned && !collapsed, |row| {
            row.child(
                crate::motion::feedback(
                    div().id(("surface-row-close", index)),
                    gpui::transparent_black(),
                    theme.hover,
                    theme.hover,
                    theme.motion,
                )
                .foreground(theme.muted, theme.text, theme.text)
                .debug_selector(move || format!("panel-row-close-{index}"))
                .when(!active, |close| {
                    close
                        .invisible()
                        .group_hover(group.clone(), |style| style.visible())
                })
                .flex_none()
                .size(px(18.))
                .ml(px(4.))
                .mr(px(7.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .colored_child(theme.muted, theme.text, theme.text, move |color| {
                    icons::icon(icons::CLOSE, px(10.), color).into_any_element()
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.close(index, cx);
                    this.focus_surface(window, cx);
                })),
            )
        })
        .into_any_element()
    }

    /// Drags the column's right edge: true while a drag is under way. Letting go saves the width.
    pub(super) fn column_drag_move(
        &mut self,
        x: f32,
        pressed: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((start, from)) = self.column_drag else {
            return false;
        };
        if !pressed {
            self.end_column_drag(cx);
            return true;
        }
        let width = (from + (x - start) / prefs::scale_factor()).clamp(COLUMN_MIN, COLUMN_MAX);
        self.layout_edit = Some(PanelLayout {
            column: width,
            ..self.layout()
        });
        cx.notify();
        true
    }

    pub(super) fn end_column_drag(&mut self, cx: &mut Context<Self>) {
        if self.column_drag.take().is_some() {
            self.set_layout(self.layout(), cx);
        }
    }
}

/// A row's title, from its start (the column's rows don't centre theirs), fading out at its end.
fn left_title(
    title: SharedString,
    rest: gpui::Hsla,
    hovered: Option<(SharedString, gpui::Hsla)>,
) -> gpui::Div {
    div()
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .items_center()
        .overflow_hidden()
        .child(div().flex_none().whitespace_nowrap().child(title))
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .w(px(TAB_FADE))
                .bg(tab_fade(rest))
                .when_some(hovered, |fade, (group, washed)| {
                    fade.group_hover(group, move |style| style.bg(tab_fade(washed)))
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::Session;
    use gpui::{Keystroke, TestAppContext};
    use kanto_client::http::HttpConnection;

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

    fn key(value: &str) -> KeyDownEvent {
        KeyDownEvent {
            keystroke: Keystroke::parse(value).unwrap(),
            is_held: false,
        }
    }

    fn runtime(cx: &mut TestAppContext) {
        static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
            std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
        cx.update(|cx| cx.set_global(crate::net::Runtime(RUNTIME.handle().clone())));
    }

    fn kinds(sidebar: &ChatSidebar) -> Vec<(SidebarTab, bool)> {
        sidebar
            .tabs
            .iter()
            .map(|tab| (tab.kind, tab.pinned))
            .collect()
    }

    #[test]
    fn pinned_tabs_stay_first() {
        // Two pinned tabs of five: a pinned tab goes among them, any other after them.
        assert_eq!(ordered_index(4, true, 2, 5), 2);
        assert_eq!(ordered_index(1, true, 2, 5), 1);
        assert_eq!(ordered_index(0, false, 2, 5), 2);
        assert_eq!(ordered_index(3, false, 2, 5), 3);
        assert_eq!(ordered_index(9, false, 2, 5), 5);
    }

    #[test]
    fn the_column_keeps_its_width_between_140_and_360() {
        assert_eq!(column_width(0), 200.);
        assert_eq!(column_width(90), 140.);
        assert_eq!(column_width(250), 250.);
        assert_eq!(column_width(900), 360.);
    }

    #[test]
    fn the_menu_says_below_in_the_column() {
        assert_eq!(TabAction::NewTab.label(false), "New tab to the right");
        assert_eq!(TabAction::NewTab.label(true), "New tab below");
        assert_eq!(TabAction::CloseAfter.label(true), "Close tabs below");
        assert_eq!(TabAction::Reopen.hint(), Some("Ctrl+Shift+T"));
    }

    #[gpui::test]
    fn a_blank_tab_takes_the_kind_picked_in_it(cx: &mut TestAppContext) {
        runtime(cx);
        let window = cx.add_window(sidebar);
        window
            .update(cx, |sidebar, _, cx| {
                sidebar.open(SidebarTab::Browser, cx);
                sidebar.open(SidebarTab::Browser, cx);
                // New tab to the right of the first: a blank tab after it, on screen.
                sidebar.new_tab_after(Some(0), cx);
                assert_eq!(sidebar.active, Some(1));
                assert!(sidebar.picking());
                sidebar.open(SidebarTab::Browser, cx);
                assert_eq!(sidebar.tabs.len(), 3);
                assert_eq!(sidebar.selected(), Some(SidebarTab::Browser));
                assert_eq!(sidebar.active, Some(1));
            })
            .unwrap();
    }

    #[gpui::test]
    fn pinning_keeps_pinned_tabs_first_and_the_same_tab_shown(cx: &mut TestAppContext) {
        runtime(cx);
        let window = cx.add_window(sidebar);
        window
            .update(cx, |sidebar, _, cx| {
                sidebar.open(SidebarTab::Browser, cx);
                sidebar.new_tab_after(Some(0), cx);
                sidebar.new_tab_after(Some(1), cx);
                let shown = sidebar.tabs[2].focus.clone();
                sidebar.toggle_pin(2, cx);
                assert!(sidebar.tabs[0].pinned);
                assert_eq!(sidebar.tabs[0].focus, shown);
                assert_eq!(sidebar.active, Some(0));
                sidebar.toggle_pin(2, cx);
                assert_eq!(
                    kinds(sidebar),
                    [
                        (SidebarTab::New, true),
                        (SidebarTab::New, true),
                        (SidebarTab::Browser, false),
                    ]
                );
                // Unpinned, a tab goes just after the pinned ones.
                sidebar.toggle_pin(0, cx);
                assert_eq!(sidebar.pinned_count(), 1);
                assert_eq!(sidebar.tabs[1].focus, shown);
                // A new tab never goes before a pinned one.
                sidebar.select(1, cx);
                sidebar.new_tab_after(None, cx);
                assert_eq!(sidebar.active, Some(3));
            })
            .unwrap();
    }

    #[gpui::test]
    fn close_other_tabs_leaves_the_pinned_ones(cx: &mut TestAppContext) {
        runtime(cx);
        let window = cx.add_window(sidebar);
        window
            .update(cx, |sidebar, _, cx| {
                sidebar.open(SidebarTab::Browser, cx);
                for at in 0..3 {
                    sidebar.new_tab_after(Some(at), cx);
                }
                sidebar.toggle_pin(0, cx);
                let rows = sidebar.tab_menu_rows(3, cx);
                assert!(rows.contains(&(TabAction::CloseAfter, false)));
                assert!(rows.contains(&(TabAction::CloseOthers, true)));
                sidebar.close_others(2, true, cx);
                assert_eq!(sidebar.tabs.len(), 3);
                sidebar.close_others(2, false, cx);
                assert_eq!(
                    kinds(sidebar),
                    [(SidebarTab::Browser, true), (SidebarTab::New, false)]
                );
                assert_eq!(sidebar.active, Some(1));
            })
            .unwrap();
    }

    #[gpui::test]
    fn reopen_closed_tab_brings_it_back_where_it_stood(cx: &mut TestAppContext) {
        runtime(cx);
        let window = cx.add_window(sidebar);
        window
            .update(cx, |sidebar, window, cx| {
                sidebar.open(SidebarTab::Browser, cx);
                sidebar.open(SidebarTab::Browser, cx);
                sidebar.new_tab_after(Some(1), cx);
                sidebar.toggle_pin(0, cx);
                assert!(!sidebar.can_reopen());
                assert!(sidebar
                    .tab_menu_rows(0, cx)
                    .contains(&(TabAction::Reopen, false)));
                // A blank tab leaves nothing to reopen.
                sidebar.close(2, cx);
                assert!(!sidebar.can_reopen());
                sidebar.close(0, cx);
                assert_eq!(sidebar.tabs.len(), 1);
                assert!(sidebar.can_reopen());
                sidebar.focus_surface(window, cx);
                assert!(sidebar.shortcut(&key("ctrl-shift-t"), window, cx));
                assert_eq!(
                    kinds(sidebar),
                    [(SidebarTab::Browser, true), (SidebarTab::Browser, false)]
                );
                assert_eq!(sidebar.active, Some(0));
                assert!(!sidebar.can_reopen());
            })
            .unwrap();
    }

    #[gpui::test]
    fn the_menu_offers_what_the_tab_can_do(cx: &mut TestAppContext) {
        runtime(cx);
        let window = cx.add_window(sidebar);
        window
            .update(cx, |sidebar, _, cx| {
                sidebar.open(SidebarTab::Browser, cx);
                sidebar.new_tab_after(Some(0), cx);
                let actions = |rows: Vec<(TabAction, bool)>| {
                    rows.into_iter()
                        .map(|(action, _)| action)
                        .collect::<Vec<_>>()
                };
                assert_eq!(
                    actions(sidebar.tab_menu_rows(0, cx)),
                    [
                        TabAction::NewTab,
                        TabAction::Reload,
                        TabAction::Duplicate,
                        TabAction::DuplicateInProfile,
                        TabAction::Pin,
                        TabAction::Close,
                        TabAction::CloseOthers,
                        TabAction::CloseAfter,
                        TabAction::Reopen,
                        TabAction::Vertical,
                    ]
                );
                // Duplicate in profile waits for the profiles to list.
                assert!(sidebar
                    .tab_menu_rows(0, cx)
                    .contains(&(TabAction::DuplicateInProfile, false)));
                // A blank tab has no page to reload and nothing to copy.
                let rows = sidebar.tab_menu_rows(1, cx);
                assert!(!actions(rows.clone()).contains(&TabAction::Reload));
                assert!(!actions(rows.clone()).contains(&TabAction::DuplicateInProfile));
                assert!(rows.contains(&(TabAction::Duplicate, false)));
                sidebar.duplicate(0, cx);
                assert_eq!(
                    kinds(sidebar),
                    [
                        (SidebarTab::Browser, false),
                        (SidebarTab::Browser, false),
                        (SidebarTab::New, false),
                    ]
                );
                assert_eq!(sidebar.active, Some(1));
            })
            .unwrap();
    }

    #[gpui::test]
    fn shift_f10_opens_the_menu_and_its_keys_run_a_row(cx: &mut TestAppContext) {
        runtime(cx);
        let window = cx.add_window(sidebar);
        window
            .update(cx, |sidebar, window, cx| {
                sidebar.open(SidebarTab::Browser, cx);
                window.focus(&sidebar.tabs[0].focus);
                sidebar.key(&key("shift-f10"), window, cx);
                let menu = sidebar.tab_menu.as_ref().expect("the tab menu");
                assert_eq!(menu.highlight, Some(0));
                assert!(sidebar.tab_menu_focus.is_focused(window));
                // Down twice: Reload, then Duplicate.
                sidebar.tab_menu_key(&key("down"), window, cx);
                sidebar.tab_menu_key(&key("down"), window, cx);
                sidebar.tab_menu_key(&key("enter"), window, cx);
                assert!(sidebar.tab_menu.is_none());
                assert_eq!(sidebar.tabs.len(), 2);
                sidebar.key(&key("shift-f10"), window, cx);
                sidebar.tab_menu_key(&key("escape"), window, cx);
                assert!(sidebar.tab_menu.is_none());
            })
            .unwrap();
    }

    fn profile(sidebar: &ChatSidebar, index: usize, cx: &gpui::App) -> String {
        sidebar.tabs[index]
            .browser
            .as_ref()
            .map(|browser| browser.read(cx).binding().0.to_owned())
            .unwrap_or_default()
    }

    #[gpui::test]
    fn a_new_tab_beside_a_browser_tab_takes_its_profile(cx: &mut TestAppContext) {
        runtime(cx);
        let window = cx.add_window(sidebar);
        window
            .update(cx, |sidebar, _, cx| {
                let work = sidebar.browser_tab("work".into(), None, cx);
                sidebar.insert_tab(work, 0, false, cx);
                sidebar.new_tab_after(Some(0), cx);
                assert_eq!(sidebar.tabs[1].profile.as_deref(), Some("work"));
                sidebar.open(SidebarTab::Browser, cx);
                assert_eq!(kinds(sidebar).len(), 2);
                assert_eq!(profile(sidebar, 1, cx), "work");
                // The + button's tab has no neighbour: the runtime picks the profile.
                sidebar.new_tab_after(None, cx);
                assert_eq!(sidebar.tabs[2].profile, None);
                sidebar.open(SidebarTab::Browser, cx);
                assert_eq!(profile(sidebar, 2, cx), "");
            })
            .unwrap();
    }

    #[gpui::test]
    fn duplicate_in_profile_copies_the_tab_onto_that_profile(cx: &mut TestAppContext) {
        runtime(cx);
        let window = cx.add_window(sidebar);
        window
            .update(cx, |sidebar, window, cx| {
                let work = sidebar.browser_tab("work".into(), None, cx);
                sidebar.insert_tab(work, 0, false, cx);
                sidebar.open(SidebarTab::Browser, cx);
                sidebar.duplicate_in(0, "home".into(), cx);
                assert_eq!(kinds(sidebar).len(), 3);
                assert_eq!(profile(sidebar, 0, cx), "work");
                assert_eq!(profile(sidebar, 1, cx), "home");
                assert_eq!(sidebar.active, Some(1));
                // Its row opens the list rather than running; Left closes the list again.
                sidebar.open_tab_menu(0, None, window, cx);
                let focus = sidebar.tabs[0].focus.clone();
                sidebar.choose_tab_action(focus, TabAction::DuplicateInProfile, window, cx);
                assert_eq!(
                    sidebar.tab_menu.as_ref().map(|menu| menu.sub),
                    Some(Some(None))
                );
                sidebar.tab_menu_key(&key("left"), window, cx);
                assert_eq!(sidebar.tab_menu.as_ref().map(|menu| menu.sub), Some(None));
            })
            .unwrap();
    }

    #[gpui::test]
    fn each_chat_keeps_its_own_tabs(cx: &mut TestAppContext) {
        runtime(cx);
        let window = cx.add_window(sidebar);
        window
            .update(cx, |sidebar, _, cx| {
                sidebar.set_chat(Some(1), None, cx);
                sidebar.open(SidebarTab::Browser, cx);
                sidebar.new_tab_after(Some(0), cx);
                sidebar.toggle_pin(1, cx);
                sidebar.close(1, cx);
                sidebar.select(0, cx);
                sidebar.set_chat(Some(2), None, cx);
                assert!(sidebar.tabs.is_empty());
                assert!(!sidebar.can_reopen());
                sidebar.open(SidebarTab::Browser, cx);
                sidebar.set_chat(Some(1), None, cx);
                assert_eq!(kinds(sidebar), [(SidebarTab::New, true)]);
                assert_eq!(sidebar.active, Some(0));
                assert!(sidebar.can_reopen());
                // Its project arriving keeps the chat's tabs.
                sidebar.set_chat(Some(1), Some("project".into()), cx);
                assert_eq!(sidebar.tabs.len(), 1);
                sidebar.set_chat(Some(2), None, cx);
                assert_eq!(kinds(sidebar), [(SidebarTab::Browser, false)]);
            })
            .unwrap();
    }

    #[gpui::test]
    fn a_new_chat_keeps_its_tabs_once_saved(cx: &mut TestAppContext) {
        runtime(cx);
        let window = cx.add_window(sidebar);
        window
            .update(cx, |sidebar, _, cx| {
                sidebar.open(SidebarTab::Browser, cx);
                sidebar.set_chat(Some(7), None, cx);
                assert_eq!(kinds(sidebar), [(SidebarTab::Browser, false)]);
            })
            .unwrap();
    }

    #[gpui::test]
    fn the_layout_shows_at_once_and_the_column_drags_within_its_range(cx: &mut TestAppContext) {
        let window = cx.add_window(sidebar);
        window
            .update(cx, |sidebar, window, cx| {
                assert!(!sidebar.vertical_tabs());
                sidebar.new_tab_after(None, cx);
                let focus = sidebar.tabs[0].focus.clone();
                sidebar.choose_tab_action(focus, TabAction::Vertical, window, cx);
                assert!(sidebar.vertical_tabs());
                assert_eq!(sidebar.layout().column, 200.);
                sidebar.column_drag = Some((500., 200.));
                assert!(sidebar.column_drag_move(900., true, cx));
                assert_eq!(sidebar.layout().column, 360.);
                assert!(sidebar.column_drag_move(300., true, cx));
                assert_eq!(sidebar.layout().column, 140.);
                // Letting go ends the drag where it stood.
                assert!(sidebar.column_drag_move(300., false, cx));
                assert!(sidebar.column_drag.is_none());
                assert_eq!(sidebar.layout().column, 140.);
                assert!(!sidebar.column_drag_move(320., true, cx));
            })
            .unwrap();
    }
}

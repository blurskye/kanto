//! Browser profiles in the side panel (mock BrowserPane.svelte and workbench.css `.br-avatar`,
//! `.br-menu`). Each panel tab is one of the runtime's panel tabs, on a profile of its own: a new
//! tab takes the bot's profile in a bot chat, else the last one used, else the default. The round
//! avatar right of the address bar shows the tab's profile; picking another reloads the page there.

use super::{BrowserEvent, BrowserView};
use crate::{
    dropdown, icons, net,
    settings::browser::profile_label,
    single_line::SingleLine,
    theme::{px, Theme},
};
use gpui::{div, prelude::*, AnyElement, ClickEvent, Context, Hsla};
use kanto_client::{browser_sessions::BrowserSessionConnection, connection::ClientError};
use kanto_contracts::browser::*;

/// Standard toolbar menu dimensions. The profile picker has wider, two-line rows.
pub(super) const MENU_WIDTH: f32 = 260.;
pub(super) const MENU_ROW: f32 = 30.;
const AVATAR: f32 = 24.;
const SWITCH_FAILED: &str = "Couldn't switch the profile.";
const CREATE_FAILED: &str = "Couldn't add profile";

/// This tab's place in the runtime's panel tabs. Its chat is fixed when it is made: the runtime
/// keeps a tab in the chat it was opened for.
pub(super) struct PanelTab {
    id: String,
    chat: Option<i64>,
    /// The saved binding's revision; 0 until the runtime has saved one for this tab.
    revision: u64,
}

impl PanelTab {
    fn new(chat: Option<i64>) -> Self {
        Self {
            id: new_panel_id(),
            chat,
            revision: 0,
        }
    }
}

/// A unique panel tab id: the clock and a per-process random key, within the contract's alphabet.
fn new_panel_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos() as u64);
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u64(nanos);
    format!("desk-{nanos:x}-{:016x}", hasher.finish())
}

/// A profile as the menus list it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProfileChoice {
    pub(crate) id: String,
    pub(crate) label: String,
    color: Option<BrowserProfileColor>,
    default: bool,
    grant: Option<BrowserGrant>,
}

/// A profile colour as its theme token.
fn profile_color(color: BrowserProfileColor, theme: Theme) -> Hsla {
    match color {
        BrowserProfileColor::Purple => theme.purple,
        BrowserProfileColor::Green => theme.success,
        BrowserProfileColor::Orange => theme.warning,
        BrowserProfileColor::Accent => theme.accent,
        BrowserProfileColor::Red => theme.danger,
    }
}

/// The profiles to pick from: the default first, then the rest by name.
fn choices(roster: &BrowserProfiles) -> Vec<ProfileChoice> {
    let mut choices: Vec<ProfileChoice> = roster
        .profiles
        .iter()
        .map(|profile| ProfileChoice::saved(profile, roster))
        .collect();
    choices.sort_by(|a, b| {
        b.default
            .cmp(&a.default)
            .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
    });
    choices
}

/// The name New profile… gives: "Profile N" after the profiles there are, as the mock's.
fn next_profile_name(profiles: &[SavedBrowserProfile]) -> String {
    (profiles.len() + 1..)
        .map(|n| format!("Profile {n}"))
        .find(|name| {
            !profiles
                .iter()
                .any(|profile| profile.name.trim().eq_ignore_ascii_case(name))
        })
        .unwrap_or_default()
}

impl ProfileChoice {
    fn saved(profile: &SavedBrowserProfile, roster: &BrowserProfiles) -> Self {
        Self {
            id: profile.id.clone(),
            label: profile_label(&profile.name),
            color: profile.color,
            default: profile.id == roster.default_profile,
            grant: Some(profile.agent_grant),
        }
    }

    fn current(id: &str, roster: Option<&BrowserProfiles>) -> Self {
        if let Some(roster) = roster {
            if let Some(saved) = roster.profiles.iter().find(|p| p.id == id) {
                return Self::saved(saved, roster);
            }
        }
        // The sandbox isn't a saved profile. Don't guess the default while a tab opens.
        Self {
            id: id.into(),
            label: match id {
                DEFAULT_PROFILE => "Sandbox".into(),
                "" => "Opening…".into(),
                _ => profile_label(id),
            },
            color: None,
            default: false,
            grant: None,
        }
    }

    fn initial(&self) -> String {
        if self.id.is_empty() {
            return "?".into();
        }
        self.label.chars().next().unwrap_or('?').to_string()
    }

    pub(in crate::chat) fn badge(&self, size: f32, theme: Theme) -> gpui::Div {
        let fill = if self.id == DEFAULT_PROFILE || self.id.is_empty() {
            theme.secondary
        } else {
            profile_color(self.color.unwrap_or(BrowserProfileColor::Accent), theme)
        };
        // Palette accents vary by theme. Choose the higher-contrast ink in linear sRGB.
        let rgb = fill.to_rgb();
        let linear = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        let luminance = 0.2126 * linear(rgb.r) + 0.7152 * linear(rgb.g) + 0.0722 * linear(rgb.b);
        div()
            .flex_none()
            .size(px(size))
            .rounded_full()
            .bg(fill)
            .flex()
            .items_center()
            .justify_center()
            .text_size(px((size * 0.5).max(10.)))
            .line_height(px(size))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(if luminance > 0.179 {
                gpui::black()
            } else {
                gpui::white()
            })
            .child(self.initial())
    }

    fn access_label(grant: BrowserGrant) -> &'static str {
        match grant {
            BrowserGrant::None => "Agent access: Off",
            BrowserGrant::Full => "Agent access: Use",
        }
    }

    fn identity(&self, current: bool, theme: Theme) -> gpui::Div {
        let mut words = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .text_size(px(11.5))
            .line_height(px(16.))
            .text_color(theme.secondary)
            .when(current, |words| words.child("Current profile"))
            .child(
                div()
                    .single_line()
                    .text_color(theme.text)
                    .text_size(px(if current { 16. } else { 13. }))
                    .line_height(px(if current { 22. } else { 18. }))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(self.label.clone()),
            );
        if let Some(grant) = self.grant {
            words = words.child(Self::access_label(grant));
        }
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(self.badge(if current { 46. } else { 32. }, theme))
            .child(words)
            .when(self.default, |row| {
                row.child(
                    div()
                        .flex_none()
                        .rounded_full()
                        .px(px(7.))
                        .py(px(2.))
                        .bg(theme.selected)
                        .text_color(theme.text)
                        .text_size(px(11.))
                        .line_height(px(15.))
                        .child("Default"),
                )
            })
    }
}

/// What the runtime answered for a panel tab.
type PanelReply = Result<BrowserResult<BrowserPanelTab>, ClientError>;

impl BrowserView {
    /// A new desktop tab always gets a fresh ID. Once the page is gone the
    /// cleanup can outlive its view; offline bindings also expire on the daemon.
    pub(super) fn forget_panel_tab(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = self.panel.take().filter(|panel| panel.revision > 0) else {
            return;
        };
        let connection = self.session.connection.clone();
        net::spawn(cx, async move {
            let _ = connection
                .close_browser_panel_tab(CloseBrowserPanelTab { id: panel.id })
                .await;
        })
        .detach();
    }

    /// Makes this view a panel tab of `chat`.
    pub(in crate::chat) fn use_panel_tab(&mut self, chat: Option<i64>) {
        self.panel = Some(PanelTab::new(chat));
    }

    /// A tab not started yet opens on `profile` (a blank tab opened beside a browser tab).
    pub(in crate::chat) fn ask_profile(&mut self, profile: String) {
        if self.tab.is_none() && !self.busy && self.profile.is_empty() {
            self.profile = profile;
        }
    }

    pub(in crate::chat) fn current_profile(&self) -> ProfileChoice {
        let mut current = ProfileChoice::current(&self.profile, self.roster.as_ref());
        if let Some(view) = self
            .view
            .as_ref()
            .filter(|view| view.profile == self.profile)
        {
            current.grant = Some(view.agent_grant);
        }
        current
    }

    /// The saved profiles, the default first, for Duplicate in profile.
    pub(in crate::chat) fn profile_choices(&self) -> Vec<ProfileChoice> {
        self.roster.as_ref().map(choices).unwrap_or_default()
    }

    /// The agents' sandbox has no panel tabs; every other profile, or none yet, opens as one.
    pub(super) fn opens_panel_tab(&self) -> bool {
        self.panel.is_some() && self.profile != DEFAULT_PROFILE
    }

    /// A start that waits for this tab's page while it comes in `profile`.
    pub(super) fn panel_pending(&self, profile: &str) -> bool {
        self.busy
            && (self.switching.as_deref() == Some(profile)
                || (self.tab.is_none() && self.profile.is_empty() && self.panel.is_some()))
    }

    /// Opens this tab's page through the runtime's panel tabs, which picks its profile when it
    /// has none: the bot's, the last used, the default.
    pub(super) fn open_panel_tab(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = &self.panel else {
            return;
        };
        let request = BrowserPanelTabRequest::Open {
            id: panel.id.clone(),
            chat_id: panel.chat,
            profile: (!self.profile.is_empty()).then(|| self.profile.clone()),
        };
        let explicit = !self.profile.is_empty();
        self.busy = true;
        let connection = self.session.connection.clone();
        net::run(
            cx,
            async move { Ok::<PanelReply, String>(connection.browser_panel_tab(request).await) },
            move |this, result, cx| {
                this.busy = false;
                match result {
                    Ok(Ok(Ok(tab))) => this.accept_panel_tab(tab, None, cx),
                    // A runtime without panel tabs (no such route) opens a shared page as before.
                    Ok(Err(ClientError::Incompatible | ClientError::Rejected(404))) => {
                        this.panel = None;
                        this.start(cx);
                    }
                    // A profile deleted since (a reopened tab): the runtime picks one.
                    Ok(Ok(Err(BrowserError::InvalidRequest))) if explicit => {
                        this.profile.clear();
                        this.start(cx);
                    }
                    _ => {
                        this.pending_url = None;
                        this.open_failed(cx);
                        this.loading = false;
                        this.restore_address(cx);
                    }
                }
                if this.closed {
                    this.close_when_ready(cx);
                }
                cx.notify();
            },
        );
    }

    /// Moves this tab to `profile`: the runtime opens its page there and closes it here. A page
    /// the runtime never saved for this tab (one an agent opened) stays where it is, and the tab
    /// opens a copy of it in `profile`.
    pub(super) fn switch_profile(&mut self, profile: String, cx: &mut Context<Self>) {
        if self.busy || self.closed || !self.active || profile == self.profile {
            return;
        }
        let Some(panel) = &self.panel else {
            // A runtime without panel tabs: a new tab in that profile, as before.
            cx.emit(BrowserEvent::Profile(profile));
            return;
        };
        let (request, carry) = if panel.revision > 0 {
            (
                BrowserPanelTabRequest::Switch {
                    id: panel.id.clone(),
                    expected_revision: panel.revision,
                    profile: profile.clone(),
                },
                None,
            )
        } else {
            (
                BrowserPanelTabRequest::Open {
                    id: panel.id.clone(),
                    chat_id: panel.chat,
                    profile: Some(profile.clone()),
                },
                self.page_url(),
            )
        };
        self.busy = true;
        self.loading = true;
        self.switching = Some(profile);
        self.inputs.clear();
        self.pending_url = None;
        let connection = self.session.connection.clone();
        net::run(
            cx,
            async move { Ok::<PanelReply, String>(connection.browser_panel_tab(request).await) },
            move |this, result, cx| {
                this.busy = false;
                this.switching = None;
                match result {
                    Ok(Ok(Ok(tab))) if !this.closed => {
                        // The page now runs in another browser: leave this one's stream.
                        this.release_live_input();
                        this.drop_stream();
                        this.accept_panel_tab(tab, carry, cx);
                    }
                    _ => {
                        this.loading = false;
                        this.restore_address(cx);
                        crate::toast::show(SWITCH_FAILED, cx);
                    }
                }
                if this.closed {
                    this.close_when_ready(cx);
                }
                cx.notify();
            },
        );
    }

    /// Binds this view to the page the runtime gave the tab, then opens `url` on it if asked.
    fn accept_panel_tab(
        &mut self,
        tab: BrowserPanelTab,
        url: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(panel) = &mut self.panel {
            panel.revision = tab.revision;
        }
        let url = url.or_else(|| self.pending_url.take());
        let mut view = tab.view;
        self.profile = view.profile.clone();
        view.created_tab = Some(tab.page.tab);
        self.accept_view(view, cx);
        if !self.closed && self.active {
            if url.is_some() {
                self.loading = true;
            }
            self.pending_url = url;
            self.start_stream(cx);
        }
    }

    pub(super) fn load_profiles(&mut self, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        net::run(
            cx,
            async move {
                connection
                    .browser_profiles()
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .ok_or_else(String::new)
            },
            |this, result, cx| {
                if let Ok(roster) = result {
                    this.roster = Some(roster);
                    cx.notify();
                }
            },
        );
    }

    /// New profile…: adds "Profile N" (the runtime gives it the next colour) and moves this tab
    /// to it.
    fn create_profile(&mut self, cx: &mut Context<Self>) {
        let Some(roster) = &self.roster else {
            return;
        };
        let name = next_profile_name(&roster.profiles);
        let request = ChangeBrowserProfiles {
            expected_revision: roster.revision,
            change: BrowserProfileChange::Create {
                agent_grant: BrowserGrant::for_new_profile(),
                name: name.clone(),
                color: None,
            },
        };
        let connection = self.session.connection.clone();
        net::run(
            cx,
            async move {
                connection
                    .change_browser_profiles(request)
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .ok_or_else(String::new)
            },
            move |this, result, cx| {
                match result {
                    Ok(roster) => {
                        let added = roster
                            .profiles
                            .iter()
                            .find(|profile| profile.name == name)
                            .map(|profile| profile.id.clone());
                        this.roster = Some(roster);
                        if let Some(id) = added {
                            this.switch_profile(id, cx);
                        }
                    }
                    Err(_) => crate::toast::show(CREATE_FAILED, cx),
                }
                cx.notify();
            },
        );
    }

    pub(super) fn avatar(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let profile = self.current_profile();
        let tip = format!("Profile: {}", profile.label);
        let avatar = profile
            .badge(AVATAR, theme)
            .id("browser-profile")
            .debug_selector(|| "browser-profile".into())
            .hover(|style| style.opacity(0.85))
            .cursor_pointer()
            .tooltip(crate::tooltip::text(tip))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.profile_menu = !this.profile_menu;
                this.menu = false;
                this.dismiss_shield(cx);
                if this.profile_menu {
                    this.load_profiles(cx);
                }
                cx.notify();
            }));
        // The menu hangs from the avatar's 28px box, its margin included (`.br-profile-wrap`).
        let trigger = div().p(px(2.)).child(avatar);
        let menu = self.profile_menu.then(|| self.profile_menu(theme, cx));
        div()
            .flex_none()
            .mx(px(2.))
            .child(dropdown::floating(
                trigger,
                menu,
                dropdown::Placement::Below { end: true },
                px(6.),
                cx.listener(|this, _, _, cx| {
                    this.profile_menu = false;
                    cx.notify();
                }),
            ))
            .into_any_element()
    }

    fn profile_menu(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let current = self.current_profile();
        let mut menu = dropdown::surface(theme)
            .id("browser-profile-menu")
            .debug_selector(|| "browser-profile-menu".into())
            .w(px(310.))
            .child(
                div()
                    .id("browser-profile-current")
                    .debug_selector(|| "browser-profile-current".into())
                    .flex()
                    .flex_none()
                    .p(px(10.))
                    .child(current.identity(true, theme)),
            );
        let mut targets = self
            .profile_choices()
            .into_iter()
            .enumerate()
            .filter(|(_, choice)| choice.id != current.id)
            .peekable();
        if targets.peek().is_some() {
            let note = match &self.panel {
                None => "Opens a new tab",
                Some(panel) if panel.revision == 0 => "Opens a copy of this page",
                Some(_) => "Reloads this page",
            };
            menu = menu
                .child(dropdown::separator(theme))
                .child(menu_head("Switch profile", theme))
                .child(menu_note(note, theme));
        }
        for (index, choice) in targets {
            let identity = choice.identity(false, theme);
            let id = choice.id;
            menu = menu.child(if self.busy {
                super::menu_row_off(theme)
                    .h(px(48.))
                    .child(identity)
                    .into_any_element()
            } else {
                dropdown::row(("browser-profile-choice", index), theme)
                    .debug_selector(move || format!("browser-profile-choice-{index}"))
                    .h(px(48.))
                    .child(identity)
                    .child(icons::icon(icons::LU_ARROW_RIGHT, px(14.), theme.secondary))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.profile_menu = false;
                        this.switch_profile(id.clone(), cx);
                        cx.notify();
                    }))
                    .into_any_element()
            });
        }
        menu = menu.child(dropdown::separator(theme));
        if self.roster.is_some() && !self.busy {
            menu = menu.child(
                dropdown::row("browser-new-profile", theme)
                    .debug_selector(|| "browser-new-profile".into())
                    .h(px(48.))
                    .child(icons::icon(icons::KIT_PLUS, px(17.), theme.secondary))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .line_height(px(17.))
                            .child("Create profile and switch")
                            .child(div().text_size(px(11.5)).text_color(theme.secondary).child(
                                ProfileChoice::access_label(BrowserGrant::for_new_profile()),
                            )),
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.profile_menu = false;
                        this.create_profile(cx);
                        cx.notify();
                    })),
            );
        }
        menu.child(
            dropdown::row("browser-manage-profiles", theme)
                .debug_selector(|| "browser-manage-profiles".into())
                .h(px(38.))
                .child(icons::icon(icons::KIT_SETTINGS, px(17.), theme.secondary))
                .child("Manage profiles…")
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.profile_menu = false;
                    cx.emit(BrowserEvent::ManageProfiles);
                    cx.notify();
                })),
        )
        .into_any_element()
    }
}

/// A menu's small heading (`.br-head`).
pub(super) fn menu_head(text: &'static str, theme: Theme) -> impl IntoElement {
    div()
        .flex_none()
        .px(px(8.))
        .pt(px(6.))
        .pb(px(2.))
        .text_size(px(11.5))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(theme.muted)
        .child(text)
}

/// The line under a heading (`.br-note`).
fn menu_note(text: &'static str, theme: Theme) -> impl IntoElement {
    div()
        .flex_none()
        .px(px(8.))
        .pt(px(2.))
        .pb(px(6.))
        .text_size(px(12.))
        .text_color(theme.muted)
        .child(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(id: &str, name: &str, color: Option<BrowserProfileColor>) -> SavedBrowserProfile {
        SavedBrowserProfile {
            id: id.into(),
            name: name.into(),
            agent_grant: BrowserGrant::None,
            color,
            folder_path: None,
        }
    }

    fn roster() -> BrowserProfiles {
        BrowserProfiles {
            revision: 3,
            profiles: vec![
                saved("p2", "work", Some(BrowserProfileColor::Green)),
                saved("p1", "Kanto", None),
                saved("p3", "Banking", Some(BrowserProfileColor::Orange)),
            ],
            default_profile: "p1".into(),
            agent_profile: None,
        }
    }

    #[test]
    fn the_default_profile_comes_first_then_the_rest_by_name() {
        let ids: Vec<String> = choices(&roster()).into_iter().map(|c| c.id).collect();
        assert_eq!(ids, ["p1", "p3", "p2"]);
        assert_eq!(choices(&roster())[2].label, "Work");
    }

    #[test]
    fn new_profile_takes_the_next_free_number() {
        let mut profiles = roster().profiles;
        assert_eq!(next_profile_name(&profiles), "Profile 4");
        profiles[2].name = "profile 4".into();
        assert_eq!(next_profile_name(&profiles), "Profile 5");
    }

    #[test]
    fn default_and_agent_access_are_independent_of_the_current_profile() {
        let mut roster = roster();
        roster.profiles[0].agent_grant = BrowserGrant::Full;
        let default = ProfileChoice::current("p1", Some(&roster));
        assert!(default.default);
        assert_eq!(default.initial(), "K");
        assert_eq!(default.grant, Some(BrowserGrant::None));
        let work = ProfileChoice::current("p2", Some(&roster));
        assert!(!work.default);
        assert_eq!(work.initial(), "W");
        assert_eq!(work.color, Some(BrowserProfileColor::Green));
        assert_eq!(work.grant, Some(BrowserGrant::Full));
        assert_eq!(work, choices(&roster)[2]);
    }

    #[test]
    fn sandbox_and_opening_tabs_do_not_impersonate_the_default() {
        let roster = roster();
        let sandbox = ProfileChoice::current(DEFAULT_PROFILE, Some(&roster));
        assert_eq!(sandbox.initial(), "S");
        assert!(!sandbox.default);
        assert_eq!(ProfileChoice::current("", Some(&roster)).initial(), "?");
        assert_eq!(ProfileChoice::current("work", None).initial(), "W");
    }

    #[test]
    fn panel_tab_ids_are_unique_and_valid() {
        let (a, b) = (new_panel_id(), new_panel_id());
        assert_ne!(a, b);
        assert!(valid_panel_tab_id(&a));
    }
}

//! Browser profiles follow the selected machine. A profile choice is never a grant.
use super::{layout, modal};
use crate::{
    composer::input::{InputEvent, TextInput},
    net,
    session::Session,
    theme::{px, Theme},
};
use futures_util::{stream, StreamExt};
use gpui::{div, prelude::*, Context, Entity, Focusable, Render, SharedString, Window};
use kanto_client::browser_sessions::BrowserSessionConnection;
use kanto_contracts::browser::{
    BrowserGrant, BrowserProfileChange as Change, BrowserProfiles, BrowserSessionAction,
    BrowserSessionRequest, ChangeBrowserProfiles, SavedBrowserProfile,
};
use std::collections::HashMap;

const AGENT_HINT: &str = "Where agents browse unless a bot or project picks another";
const SANDBOX: &str = "Sandbox (signed out)";

pub(crate) fn profile_label(name: &str) -> String {
    let mut chars = name.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Create,
    Rename,
    Default,
    Agent,
    Delete,
    Grant,
}

impl Action {
    fn for_change(change: &Change) -> Self {
        match change {
            Change::Create { .. } => Self::Create,
            Change::Rename { .. } => Self::Rename,
            Change::SetDefault { .. } => Self::Default,
            Change::SetAgent { .. } => Self::Agent,
            Change::Delete { .. } => Self::Delete,
        }
    }

    fn failure(self) -> &'static str {
        match self {
            Self::Create => "Couldn't add the profile. Try again.",
            Self::Rename => "Couldn't rename the profile. Try again.",
            Self::Default => "Couldn't save the default profile. Try again.",
            Self::Agent => "Couldn't save the agent profile. Try again.",
            Self::Delete => "Couldn't delete the profile. Try again.",
            Self::Grant => "Couldn't change agent access. Try again.",
        }
    }
}

enum Dialog {
    Edit(Option<String>),
    Delete(SavedBrowserProfile),
}

#[derive(Default)]
struct ProfilesState {
    roster: Option<BrowserProfiles>,
    pending: Option<Action>,
    error: Option<&'static str>,
}

impl ProfilesState {
    fn begin(&mut self, action: Action) -> bool {
        if self.pending.is_some() || self.roster.is_none() {
            return false;
        }
        self.pending = Some(action);
        self.error = None;
        true
    }

    fn finish<T>(&mut self, result: Result<T, String>) -> Option<(Action, T)> {
        let action = self.pending.take()?;
        match result {
            Ok(value) => Some((action, value)),
            Err(_) => {
                self.error = Some(action.failure());
                None
            }
        }
    }
}

pub(super) struct BrowserPage {
    session: Session,
    state: ProfilesState,
    grants: HashMap<String, BrowserGrant>,
    reads: u64,
    dialog: Option<Dialog>,
    agent_menu: bool,
    name: Entity<TextInput>,
    focus_name: bool,
}

impl BrowserPage {
    pub(super) fn new(session: Session, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| TextInput::new(cx, "", false, false));
        cx.subscribe(&name, |page: &mut Self, _, event, cx| match event {
            InputEvent::Changed => cx.notify(),
            InputEvent::Submit => page.save_name(cx),
            _ => {}
        })
        .detach();
        Self {
            session,
            state: ProfilesState::default(),
            grants: HashMap::new(),
            reads: 0,
            dialog: None,
            agent_menu: false,
            name,
            focus_name: false,
        }
    }

    pub(super) fn on_open(&mut self, cx: &mut Context<Self>) {
        if self.state.pending.is_none() {
            self.dialog = None;
            self.agent_menu = false;
            self.state.error = None;
            self.load(cx);
        }
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        self.reads = self.reads.wrapping_add(1);
        let read = self.reads;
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
            move |page, result, cx| {
                if page.reads != read || page.state.pending.is_some() {
                    return;
                }
                if let Ok(roster) = result {
                    page.read_grants(&roster, cx);
                    page.state.roster = Some(roster);
                    cx.notify();
                }
            },
        );
    }

    fn read_grants(&mut self, roster: &BrowserProfiles, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        let profiles: Vec<_> = roster
            .profiles
            .iter()
            .map(|profile| profile.id.clone())
            .collect();
        let read = self.reads;
        net::run(
            cx,
            async move {
                Ok(stream::iter(profiles)
                    .map(|id| {
                        let connection = connection.clone();
                        async move {
                            let view = connection
                                .browser_session(BrowserSessionRequest {
                                    profile: id.clone(),
                                    action: BrowserSessionAction::View,
                                })
                                .await
                                .ok()?
                                .ok()?;
                            Some((id, view.agent_grant))
                        }
                    })
                    .buffer_unordered(4)
                    .filter_map(std::future::ready)
                    .collect::<HashMap<_, _>>()
                    .await)
            },
            move |page, result, cx| {
                if page.reads == read && page.state.pending.is_none() {
                    if let Ok(grants) = result {
                        page.grants = grants;
                        cx.notify();
                    }
                }
            },
        );
    }

    fn edit(&mut self, profile: Option<SavedBrowserProfile>, cx: &mut Context<Self>) {
        if self.state.pending.is_some() || self.state.roster.is_none() {
            return;
        }
        self.name.update(cx, |field, cx| {
            field.set_text(profile.as_ref().map_or("", |entry| entry.name.as_str()), cx)
        });
        self.dialog = Some(Dialog::Edit(profile.map(|entry| entry.id)));
        self.state.error = None;
        self.focus_name = true;
        cx.notify();
    }

    fn save_name(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::Edit(id)) = &self.dialog else {
            return;
        };
        let name = self.name.read(cx).text().trim().to_owned();
        if name.is_empty() {
            return;
        }
        let change = match id {
            Some(id) => Change::Rename {
                id: id.clone(),
                name,
            },
            None => Change::Create { name },
        };
        self.change(change, cx);
    }

    fn change(&mut self, change: Change, cx: &mut Context<Self>) {
        let Some(expected_revision) = self.state.roster.as_ref().map(|roster| roster.revision)
        else {
            return;
        };
        let action = Action::for_change(&change);
        if !self.state.begin(action) {
            return;
        }
        self.reads = self.reads.wrapping_add(1);
        self.agent_menu = false;
        let connection = self.session.connection.clone();
        cx.notify();
        net::run(
            cx,
            async move {
                connection
                    .change_browser_profiles(ChangeBrowserProfiles {
                        expected_revision,
                        change,
                    })
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .ok_or_else(String::new)
            },
            move |page, result, cx| {
                if let Some((action, roster)) = page.state.finish(result) {
                    if action != Action::Default {
                        page.dialog = None;
                    }
                    page.read_grants(&roster, cx);
                    page.state.roster = Some(roster);
                } else {
                    page.load(cx);
                }
                cx.notify();
            },
        );
    }

    fn set_grant(&mut self, id: String, grant: BrowserGrant, cx: &mut Context<Self>) {
        if self.grants.get(&id) == Some(&grant) || !self.state.begin(Action::Grant) {
            return;
        }
        self.reads = self.reads.wrapping_add(1);
        let connection = self.session.connection.clone();
        let profile = id.clone();
        cx.notify();
        net::run(
            cx,
            async move {
                connection
                    .set_browser_grant(profile, grant)
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .filter(|saved| *saved == grant)
                    .ok_or_else(String::new)
            },
            move |page, result, cx| {
                if let Some((_, grant)) = page.state.finish(result) {
                    page.grants.insert(id, grant);
                }
                if let Some(roster) = page.state.roster.clone() {
                    page.read_grants(&roster, cx);
                }
                cx.notify();
            },
        );
    }

    pub(super) fn dismiss(&mut self, cx: &mut Context<Self>) -> bool {
        if self.agent_menu {
            self.agent_menu = false;
            cx.notify();
            return true;
        }
        if self.dialog.is_some() {
            self.close_dialog(cx);
            return true;
        }
        false
    }

    fn close_dialog(&mut self, cx: &mut Context<Self>) {
        if self.state.pending.is_none() {
            self.dialog = None;
            self.state.error = None;
            cx.notify();
        }
    }

    fn grant_control(&self, id: &str, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.grants.get(id);
        let enabled = self.state.pending.is_none() && current.is_some();
        let mut choices = layout::segments(theme);
        for (index, (grant, label)) in [
            (BrowserGrant::None, "None"),
            (BrowserGrant::ReadOnly, "Read only"),
            (BrowserGrant::Full, "Full"),
        ]
        .into_iter()
        .enumerate()
        {
            let id = id.to_owned();
            choices = choices.child(
                layout::segment(
                    ("browser-profile-access", index),
                    label,
                    current == Some(&grant),
                    theme,
                )
                .when(!enabled, |button| button.cursor_default().opacity(0.5))
                .on_click(cx.listener(move |page, _, _, cx| {
                    cx.stop_propagation();
                    if enabled {
                        page.set_grant(id.clone(), grant, cx);
                    }
                })),
            );
        }
        choices
    }

    fn dialog(
        &self,
        roster: &BrowserProfiles,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let dialog = self.dialog.as_ref()?;
        let idle = self.state.pending.is_none();
        let mut footer = div().flex().w_full().items_center().gap(px(8.));
        let error = self
            .state
            .error
            .map(|error| layout::alert(error.into(), theme));
        let cancel = layout::outline_button("cancel-browser-profile", "Cancel", theme)
            .when(!idle, |button| button.cursor_default().opacity(0.5))
            .on_click(cx.listener(|page, _, _, cx| page.close_dialog(cx)));
        match dialog {
            Dialog::Edit(id) => {
                let profile = id
                    .as_ref()
                    .and_then(|id| roster.profiles.iter().find(|entry| &entry.id == id));
                let mut body = div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child("Name")
                    .child(layout::input_box(self.name.clone(), theme));
                if let Some(profile) = profile {
                    if roster.default_profile != profile.id {
                        let id = profile.id.clone();
                        body = body.child(layout::compact_row(
                            "Default profile",
                            "",
                            layout::outline_button("make-browser-default", "Make default", theme)
                                .when(!idle, |button| button.cursor_default().opacity(0.5))
                                .on_click(cx.listener(move |page, _, _, cx| {
                                    page.change(Change::SetDefault { id: id.clone() }, cx)
                                })),
                            theme,
                        ));
                    }
                    if roster.profiles.len() > 1 {
                        let profile = profile.clone();
                        footer = footer.child(
                            layout::outline_button("delete-browser-profile", "Delete", theme)
                                .text_color(theme.danger)
                                .when(!idle, |button| button.cursor_default().opacity(0.5))
                                .on_click(cx.listener(move |page, _, _, cx| {
                                    if page.state.pending.is_none() {
                                        page.dialog = Some(Dialog::Delete(profile.clone()));
                                        page.state.error = None;
                                        cx.notify();
                                    }
                                })),
                        );
                    }
                }
                let can_save = idle
                    && (id.is_none() || profile.is_some())
                    && !self.name.read(cx).text().trim().is_empty();
                footer = footer.child(div().flex_1()).child(cancel).child(
                    layout::primary_button("save-browser-profile", "Save", theme)
                        .when(!can_save, |button| button.cursor_default().opacity(0.5))
                        .on_click(cx.listener(|page, _, _, cx| page.save_name(cx))),
                );
                let title = profile.map_or_else(
                    || "Add profile".to_owned(),
                    |entry| profile_label(&entry.name),
                );
                Some(modal::render(
                    &title,
                    body.children(error),
                    footer,
                    theme,
                    window,
                    cx,
                    Self::close_dialog,
                ))
            }
            Dialog::Delete(profile) => {
                let id = profile.id.clone();
                let title = format!("Delete {}?", profile_label(&profile.name));
                footer = footer.child(div().flex_1()).child(cancel).child(
                    layout::primary_button("confirm-delete-profile", "Delete", theme)
                        .when(!idle, |button| button.cursor_default().opacity(0.5))
                        .on_click(cx.listener(move |page, _, _, cx| {
                            page.change(Change::Delete { id: id.clone() }, cx)
                        })),
                );
                let body = div()
                    .child("Its cookies and sign-ins are removed.")
                    .children(error);
                Some(modal::render(
                    &title,
                    body,
                    footer,
                    theme,
                    window,
                    cx,
                    Self::close_dialog,
                ))
            }
        }
    }
}

impl Render for BrowserPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.focus_name {
            self.focus_name = false;
            window.focus(&self.name.focus_handle(cx));
        }
        let theme = Theme::for_appearance(window.appearance());
        let enabled = self.state.pending.is_none() && self.state.roster.is_some();
        let mut rows = layout::card(theme);
        if let Some(roster) = &self.state.roster {
            for (index, profile) in roster.profiles.iter().enumerate() {
                let profile = profile.clone();
                let name = profile_label(&profile.name);
                let default = if profile.id == roster.default_profile && name != "Default" {
                    "Default"
                } else {
                    ""
                };
                rows = rows.child(
                    layout::row(theme, index + 1 == roster.profiles.len())
                        .id(("saved-browser-profile", index))
                        .child(layout::row_text(name, default, theme))
                        .child(self.grant_control(&profile.id, theme, cx))
                        .when(enabled, |row| {
                            row.cursor_pointer()
                                .hover(|row| row.bg(theme.hover))
                                .on_click(cx.listener(move |page, _, _, cx| {
                                    page.edit(Some(profile.clone()), cx)
                                }))
                        }),
                );
            }
        }
        let add = layout::add_button("add-browser-profile", "Add profile", enabled, theme)
            .when(!enabled, |button| button.cursor_default())
            .when(enabled, |button| {
                button.on_click(cx.listener(|page, _, _, cx| page.edit(None, cx)))
            });
        let mut page = layout::page().child(layout::titled("Profiles", Some(add), rows));
        if let Some(roster) = &self.state.roster {
            let options: Vec<_> = std::iter::once(None)
                .chain(roster.profiles.iter().map(|entry| Some(entry.id.clone())))
                .collect();
            let labels: Vec<SharedString> = std::iter::once(SANDBOX.into())
                .chain(
                    roster
                        .profiles
                        .iter()
                        .map(|entry| profile_label(&entry.name).into()),
                )
                .collect();
            let selected = options.iter().position(|id| id == &roster.agent_profile);
            let picker = layout::select(
                "agent-browser-profile",
                225.,
                &labels,
                selected,
                self.agent_menu,
                !enabled,
                theme,
                cx,
                |page, open, cx| {
                    page.agent_menu = open;
                    cx.notify();
                },
                move |page, index, cx| {
                    page.agent_menu = false;
                    if let Some(id) = options.get(index) {
                        if page
                            .state
                            .roster
                            .as_ref()
                            .is_some_and(|roster| &roster.agent_profile != id)
                        {
                            page.change(Change::SetAgent { id: id.clone() }, cx);
                        }
                    }
                    cx.notify();
                },
            );
            page = page.child(layout::group(
                "Agents",
                layout::card(theme).child(layout::compact_row(
                    "Agent profile",
                    AGENT_HINT,
                    picker,
                    theme,
                )),
            ));
            page = page.children(self.dialog(roster, theme, window, cx));
        }
        page.children(
            self.state
                .error
                .filter(|_| self.dialog.is_none())
                .map(|message| layout::alert(message.into(), theme)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_browser_mutation_locks_controls_and_reports_only_its_action() {
        for action in [
            Action::Create,
            Action::Rename,
            Action::Default,
            Action::Agent,
            Action::Delete,
            Action::Grant,
        ] {
            let mut state = ProfilesState {
                roster: Some(BrowserProfiles {
                    revision: 1,
                    profiles: vec![],
                    default_profile: "work".into(),
                    agent_profile: None,
                }),
                ..Default::default()
            };
            assert!(state.begin(action));
            assert!(!state.begin(action));
            assert_eq!(state.finish::<()>(Err("private error".into())), None);
            assert_eq!(state.error, Some(action.failure()));
            assert!(state.begin(action));
            assert_eq!(state.finish(Ok(2)), Some((action, 2)));
            assert!(state.pending.is_none() && state.error.is_none());
        }
    }
}

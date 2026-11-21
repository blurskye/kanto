//! Saved browser roster and grant controls use separate daemon operations.
use super::state::profile_name;
use crate::{
    components::shared::dropdown::{Dropdown, DropdownOption},
    features::{
        dialogs::SettingsDialog,
        run_view,
        settings::kit::{SkCard, SkIcon, SkPage, SkRow, SkSection, SkSeg},
        settings_services::RequestOwner,
    },
    models::AppState,
    primitives::controls::{Button, Input},
};
use dioxus::prelude::*;
use kanto_client::{browser_sessions::BrowserSessionConnection, connection::ClientError};
use kanto_contracts::browser::{
    BrowserGrant, BrowserProfileChange, BrowserProfiles, BrowserSessionAction,
    BrowserSessionRequest, ChangeBrowserProfiles, SavedBrowserProfile,
};
use std::collections::BTreeMap;

mod phone;
pub(crate) use phone::PhoneBrowserSettings;

const ACCESS: [(BrowserGrant, &str); 3] = [
    (BrowserGrant::None, "None"),
    (BrowserGrant::ReadOnly, "Read only"),
    (BrowserGrant::Full, "Full"),
];

#[derive(Clone, Debug, PartialEq)]
enum Change {
    Roster(BrowserProfileChange),
    Grant(String, BrowserGrant),
}
impl Change {
    fn failure(&self) -> &'static str {
        match self {
            Self::Roster(BrowserProfileChange::Create { .. }) => {
                "Couldn't add the profile. Try again."
            }
            Self::Roster(BrowserProfileChange::SetDefault { .. }) => {
                "Couldn't change the default profile. Try again."
            }
            Self::Roster(BrowserProfileChange::SetAgent { .. }) => {
                "Couldn't change the agent profile. Try again."
            }
            Self::Grant(..) => "Couldn't change agent access. Try again.",
            _ => "Couldn't save the profile. Try again.",
        }
    }
}

#[derive(Clone, Default)]
struct Model {
    roster: Option<BrowserProfiles>,
    grants: BTreeMap<String, BrowserGrant>,
    pending: Option<Change>,
    error: Option<&'static str>,
    dialog: Option<ProfileDialog>,
    name: String,
}
#[derive(Clone, PartialEq)]
enum ProfileDialog {
    Add,
    Existing(String),
}
enum Saved {
    Roster(BrowserProfiles),
    Grant(String, BrowserGrant),
}

impl Model {
    fn begin(&mut self, change: Change) -> Option<u64> {
        if self.pending.is_some() {
            return None;
        }
        let revision = self.roster.as_ref()?.revision;
        self.pending = Some(change);
        self.error = None;
        Some(revision)
    }

    fn finish(&mut self, result: Option<Saved>) {
        let Some(change) = self.pending.take() else {
            return;
        };
        match result {
            Some(Saved::Roster(mut roster)) => {
                sort_profiles(&mut roster);
                if matches!(change, Change::Roster(BrowserProfileChange::Create { .. })) {
                    for profile in &roster.profiles {
                        if self.roster.as_ref().is_some_and(|before| {
                            !before.profiles.iter().any(|p| p.id == profile.id)
                        }) {
                            self.grants.insert(profile.id.clone(), BrowserGrant::None);
                        }
                    }
                    self.dialog = None;
                }
                self.roster = Some(roster);
            }
            Some(Saved::Grant(id, grant)) => {
                self.grants.insert(id, grant);
            }
            None => self.error = Some(change.failure()),
        }
    }

    fn open(&mut self, dialog: ProfileDialog) {
        if self.pending.is_some() {
            return;
        }
        self.name.clear();
        self.error = None;
        self.dialog = Some(dialog);
    }
}

fn sort_profiles(roster: &mut BrowserProfiles) {
    roster
        .profiles
        .sort_by_cached_key(|profile| (profile.name.to_lowercase(), profile.id.clone()));
}

fn use_profiles(app: Signal<AppState>) -> (Signal<Model>, EventHandler<Change>, bool) {
    let mut model = use_signal(Model::default);
    let owner = use_hook(move || RequestOwner::runtime(run_view::capture(app)));
    let current = owner.current();
    let reader = owner.clone();
    use_effect(move || {
        let owner = reader.clone();
        spawn(async move {
            if owner.revalidate().await.is_err() {
                return;
            }
            let Ok(endpoint) = owner.endpoint() else {
                return;
            };
            let Ok(Ok(mut roster)) = endpoint.browser_profiles().await else {
                return;
            };
            if !owner.current() {
                return;
            }
            sort_profiles(&mut roster);
            model.write().roster = Some(roster.clone());
            for profile in roster.profiles {
                let result = endpoint
                    .browser_session(BrowserSessionRequest {
                        profile: profile.id.clone(),
                        action: BrowserSessionAction::View,
                    })
                    .await;
                if !owner.current() {
                    return;
                }
                if let Ok(Ok(view)) = result {
                    // A later user grant must win over this background read.
                    model
                        .write()
                        .grants
                        .entry(profile.id)
                        .or_insert(view.agent_grant);
                }
            }
        });
    });
    let change = use_callback(move |change: Change| {
        if !owner.current() {
            return;
        }
        let Some(expected_revision) = model.write().begin(change.clone()) else {
            return;
        };
        let owner = owner.clone();
        spawn(async move {
            let result = async {
                owner.revalidate().await?;
                let endpoint = owner.endpoint()?;
                let saved = match change {
                    Change::Roster(change) => endpoint
                        .change_browser_profiles(ChangeBrowserProfiles {
                            expected_revision,
                            change,
                        })
                        .await?
                        .ok()
                        .map(Saved::Roster),
                    Change::Grant(id, grant) => endpoint
                        .set_browser_grant(id.clone(), grant)
                        .await?
                        .ok()
                        .map(|saved| Saved::Grant(id, saved)),
                };
                Ok::<_, ClientError>(saved)
            }
            .await
            .ok()
            .flatten();
            if !owner.current() {
                return;
            }
            model.write().finish(result);
        });
    });
    (model, change, current)
}

#[component]
pub(crate) fn DesktopBrowserSettings(app: Signal<AppState>) -> Element {
    let (model, change, current) = use_profiles(app);
    rsx! { DesktopBrowserView { model, change, current } }
}

#[component]
fn DesktopBrowserView(
    mut model: Signal<Model>,
    change: EventHandler<Change>,
    current: bool,
) -> Element {
    let view = model.read();
    let blocked = !current || view.roster.is_none() || view.pending.is_some();
    rsx! {
        SkPage { label: "Browser",
            SkSection { title: "Profiles",
                actions: rsx! { AddProfile { model, blocked } },
                p { class: "sk-note browser-grant-hint", "Choose how much agents can do in each profile." }
                SkCard {
                    if let Some(roster) = view.roster.as_ref() {
                        for profile in roster.profiles.iter().cloned() {
                            ProfileRow { key: "{profile.id}", is_default: roster.profiles.len() > 1 && roster.default_profile == profile.id,
                                grant: view.grants.get(&profile.id).copied(), profile, model, change, blocked, desktop: true }
                        }
                    }
                    SettingsFailure { model, in_dialog: false, grant_only: true }
                }
            }
            SkSection { title: "Agents",
                SkCard {
                    if let Some(roster) = view.roster.as_ref() {
                        AgentProfile { roster: roster.clone(), change, blocked, busy: matches!(view.pending, Some(Change::Roster(BrowserProfileChange::SetAgent { .. }))), desktop: true }
                    }
                    SettingsFailure { model, in_dialog: false }
                }
            }
            if view.dialog.is_some() { ProfileEditor { model, change, blocked, desktop: true } }
        }
    }
}

#[component]
fn AddProfile(mut model: Signal<Model>, blocked: bool) -> Element {
    rsx! {
        Button { r#type: "button", class: "sk-btn", disabled: blocked,
            onclick: move |_| model.write().open(ProfileDialog::Add),
            SkIcon { name: "plus", size: 14 }
            "Add profile"
        }
    }
}

#[component]
fn ProfileRow(
    profile: SavedBrowserProfile,
    is_default: bool,
    grant: Option<BrowserGrant>,
    mut model: Signal<Model>,
    change: EventHandler<Change>,
    blocked: bool,
    desktop: bool,
) -> Element {
    let name = profile_name(&profile.name);
    let id = profile.id.clone();
    let grant_id = profile.id;
    let busy = matches!(&model.read().pending, Some(Change::Grant(id, _)) if *id == grant_id);
    rsx! {
        div { class: "sk-row clickable",
            Button { r#type: "button", class: "sk-row-main", disabled: blocked,
                onclick: move |_| model.write().open(ProfileDialog::Existing(id.clone())),
                span { class: "sk-row-text",
                    span { class: "sk-row-title", "{name}" }
                    if desktop && is_default && name != "Default" { span { class: "sk-row-meta", "Default" } }
                }
            }
            div { class: "sk-row-end",
                if desktop {
                    if let Some(grant) = grant {
                        GrantControl { name, id: grant_id, grant, change, blocked, busy }
                    }
                } else {
                    if is_default { span { class: "sk-chip", "Default" } }
                    SkIcon { name: "right", size: 15 }
                }
            }
        }
    }
}

#[component]
fn GrantControl(
    name: String,
    id: String,
    grant: BrowserGrant,
    change: EventHandler<Change>,
    blocked: bool,
    busy: bool,
) -> Element {
    rsx! { div { class: "browser-grant-control sk-busy-control", aria_busy: busy,
        SkSeg { label: format!("Agent access to {name}"), labels: ACCESS.iter().map(|(_, s)| *s).collect::<Vec<_>>(),
            disabled: blocked, selected: ACCESS.iter().position(|(g, _)| *g == grant),
            on_change: move |index: usize| change.call(Change::Grant(id.clone(), ACCESS[index].0)) }
        if busy { span { class: "sk-busy-spinner", aria_hidden: "true" } }
    } }
}

fn agent_options(roster: &BrowserProfiles) -> Vec<DropdownOption> {
    std::iter::once(DropdownOption {
        value: String::new(),
        label: "Sandbox (signed out)".into(),
    })
    .chain(roster.profiles.iter().map(|profile| DropdownOption {
        value: profile.id.clone(),
        label: profile_name(&profile.name),
    }))
    .collect()
}

#[component]
fn AgentProfile(
    roster: BrowserProfiles,
    change: EventHandler<Change>,
    blocked: bool,
    busy: bool,
    desktop: bool,
) -> Element {
    let options = agent_options(&roster);
    let value = roster.agent_profile.unwrap_or_default();
    rsx! { div { class: "browser-agent-row",
        SkRow { title: "Agent profile", meta: if desktop {
            "Where agents browse unless a bot or project picks another"
        } else {
            "Agents use the selected profile's cookies and sign-ins"
        },
            end: rsx! {
                div { class: "sk-control",
                    Dropdown { value: value.clone(), options, aria_label: "Agent profile", disabled: blocked, busy,
                        on_change: move |id: String| if id != value {
                            change.call(Change::Roster(BrowserProfileChange::SetAgent { id: (!id.is_empty()).then_some(id) }));
                        }
                    }
                }
            }
        }
    } }
}

#[component]
fn SettingsFailure(
    model: Signal<Model>,
    in_dialog: bool,
    #[props(default)] grant_only: bool,
) -> Element {
    let state = model.read();
    let error = state.error.filter(|message| {
        in_dialog == state.dialog.is_some()
            && (in_dialog
                || grant_only
                    == (*message == Change::Grant(String::new(), BrowserGrant::None).failure()))
    });
    rsx! { if let Some(error) = error { p { class: "sk-alert browser-settings-failure", role: "alert", "{error}" } } }
}

#[component]
fn ProfileEditor(
    mut model: Signal<Model>,
    change: EventHandler<Change>,
    blocked: bool,
    desktop: bool,
) -> Element {
    let state = model.read();
    let Some(dialog) = state.dialog.clone() else {
        return rsx! {};
    };
    let Some(roster) = state.roster.as_ref() else {
        return rsx! {};
    };
    let (title, existing) = match dialog {
        ProfileDialog::Add => (
            if desktop {
                "Add profile"
            } else {
                "New profile"
            }
            .to_owned(),
            None,
        ),
        ProfileDialog::Existing(id) => {
            let Some(profile) = roster.profiles.iter().find(|profile| profile.id == id) else {
                return rsx! {};
            };
            (
                profile_name(&profile.name),
                Some((id.clone(), roster.default_profile == id)),
            )
        }
    };
    let creating = existing.is_none();
    let creating_busy = matches!(
        state.pending,
        Some(Change::Roster(BrowserProfileChange::Create { .. }))
    );
    let default_busy = matches!(
        state.pending,
        Some(Change::Roster(BrowserProfileChange::SetDefault { .. }))
    );
    let name = state.name.trim().to_owned();
    let valid = !name.is_empty() && name.len() <= 64 && !name.chars().any(char::is_control);
    let footer = rsx! {
        div { class: "sk-inline",
            span { class: "grow" }
            Button { r#type: "button", class: "sk-btn", disabled: blocked, onclick: move |_| model.write().dialog = None, if creating { "Cancel" } else { "Done" } }
            if creating {
                Button { r#type: "button", class: "sk-btn primary sk-busy-control", disabled: blocked || !valid, aria_busy: creating_busy,
                    onclick: move |_| change.call(Change::Roster(BrowserProfileChange::Create { name: name.clone() })),
                    span { "Save" }
                    if creating_busy { span { class: "sk-busy-spinner", aria_hidden: "true" } } }
            }
        }
    };
    rsx! {
        SettingsDialog { title, desktop, sheet: !desktop, blocked, on_close: move |_| model.write().dialog = None,
            footer,
            div { class: "sk-form",
                if let Some((id, is_default)) = existing {
                    SkRow { title: "Default profile", end: rsx! {
                        if is_default { span { class: "sk-note", "This is the default" } }
                        else {
                            Button { r#type: "button", class: "sk-btn sk-busy-control", disabled: blocked, aria_busy: default_busy,
                                onclick: { let id = id.clone(); move |_| change.call(Change::Roster(BrowserProfileChange::SetDefault { id: id.clone() })) },
                                span { "Make default" }
                                if default_busy { span { class: "sk-busy-spinner", aria_hidden: "true" } } }
                        }
                    } }
                    if !desktop {
                        if let Some(grant) = state.grants.get(&id).copied() {
                            p { class: "sk-note browser-grant-hint", "Choose how much agents can do in this profile." }
                            GrantControl { name: "this profile", id: id.clone(), grant, change, blocked,
                                busy: matches!(&state.pending, Some(Change::Grant(pending, _)) if *pending == id) }
                        }
                    }
                } else {
                    label { class: "sk-field", span { "Name" }
                        Input { class: "sk-input", value: state.name.clone(), placeholder: if desktop { "" } else { "Work" },
                            disabled: blocked, oninput: move |event: FormEvent| model.write().name = event.value() }
                    }
                }
                SettingsFailure { model, in_dialog: true }
            }
        }
    }
}

#[cfg(test)]
mod tests;

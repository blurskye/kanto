//! Device profile and personal visibility, using existing owners only.
use super::{appearance::AppearanceSaveError, general_preferences::Setting};
use super::{
    catalog::SettingsTab,
    panels::{NavigateRow, SettingsFact, SupportRow},
};
use crate::{
    features::device_preferences::{
        Change, DeviceConsumers, DeviceExperience, DeviceSetting, StartupChoices,
    },
    models::{AppPlatform, AppState},
    primitives::controls::{Button, Input, Section, Select},
};
use dioxus::prelude::*;
use kanto_contracts::device_preferences::{GeneralPreferences, StartupMachine};

#[component]
pub(super) fn GeneralProfilePanel(
    app: Signal<AppState>,
    active: bool,
    #[props(default)] compact: bool,
    on_navigate: EventHandler<SettingsTab>,
) -> Element {
    if compact {
        rsx! { PhoneGeneralProfilePanel { app, active, on_navigate } }
    } else {
        rsx! { DesktopGeneralProfilePanel { app, active } }
    }
}

#[component]
fn PhoneGeneralProfilePanel(
    app: Signal<AppState>,
    active: bool,
    on_navigate: EventHandler<SettingsTab>,
) -> Element {
    let platform = try_consume_context::<AppPlatform>().unwrap_or(AppPlatform::Web);
    let profile_available = crate::features::identity::device_profile_available();
    let principal_name = app.read().auth.username.clone();
    rsx! {
        Fragment {
            Section { class: "phone-settings-section", aria_label: "Machines",
                h2 { "Machines" }
                div { class: "phone-settings-card",
                    crate::features::machines::MachinesPanel { compact: true }
                    NavigateRow { title: "Connected machines", target: SettingsTab::Machines, on_navigate }
                }
            }
            Section { class: "phone-settings-section phone-settings-startup", aria_label: "Startup",
                h2 { "Startup" }
                div { class: "settings-card", StartupChoicesEditor {} }
            }
            super::chat_input::TranscriptInputPreferences { app }
            PhoneConfirmations {}
            crate::features::developer::DeveloperSettings { app }
        }
        // Keep the password, address and identity editors reachable on the phone.
        details { class: "phone-settings-general-more", open: false,
            summary { "More settings" }
            if platform != AppPlatform::Web && profile_available {
                crate::features::identity::DeviceProfile { active }
                p { class: "settings-release-help", "Saved on this device and shared with paired machines." }
            } else {
                SupportRow { label: "Device name and picture", reason: "Device name and picture are set in the desktop and mobile apps." }
            }
            if let Some(name) = principal_name {
                SettingsFact { label: "Signed in as", value: name }
            } else { SettingsFact { label: "Signed in as", value: "Not available" } }
            super::owner_password::OwnerPassword { app, active }
            NavigateRow { title: "Startup and connected machines", target: SettingsTab::Machines, on_navigate }
            StartupPreference { app }
            if platform == AppPlatform::Web {
                crate::features::machines::MachinesPanel {}
            }
            SettingsFact { label: "Background work", value: "Work keeps running on its computer when you close this window" }
            p { class: "settings-release-help", "Notifications need the app to stay running and connected." }
            if platform == AppPlatform::Mobile { p { class: "settings-release-help", "Android may stop the app in the background, so notifications can be delayed or missed." } }
            SettingsFact { label: "Interface language", value: "English" }
            super::chat_input::PhoneChatExtras { app }
            Fragment {
                super::chat_input::ChatInputPanel { app, on_navigate, compact: true }
                NavigateRow { title: "Schedules", target: SettingsTab::Schedules, on_navigate }
                NavigateRow { title: "Skills", target: SettingsTab::Skills, on_navigate }
            }
        }
    }
}

#[component]
fn PhoneConfirmations() -> Element {
    use super::general_preferences::GeneralPreferences;
    use super::kit::{SkRow, SkSwitch};
    let Some(owner) = try_consume_context::<GeneralPreferences>() else {
        return rsx! {};
    };
    let value = (owner.value)();
    rsx! {
        Section { class: "phone-settings-section phone-general-controls", aria_label: "Confirmations",
            h2 { "Confirmations" }
            div { class: "phone-settings-card",
                SkRow { title: "Ask before deleting a chat", meta: "Off deletes right away",
                    end: rsx! { SkSwitch { label: "Ask before deleting a chat", value: value.confirm_delete,
                        disabled: !(owner.ready)() || (owner.saving)(),
                        on_change: move |confirm: bool| {
                            let mut next = *owner.value.peek();
                            next.confirm_delete = confirm;
                            owner.change(next, Setting::ConfirmDelete);
                        }
                    } }
                }
                AppearanceSaveError { failed: (owner.failed)() == Some(Setting::ConfirmDelete), compact: true }
            }
        }
    }
}

/// App › General: how this device starts and a few app-wide switches.
#[component]
fn DesktopGeneralProfilePanel(app: Signal<AppState>, active: bool) -> Element {
    use super::general_preferences::{GeneralPreferences, OpenWith};
    use super::kit::{SkCard, SkPage, SkRow, SkSection, SkSeg, SkSwitch};
    use kanto_contracts::runs::access::AccessScope;
    const OPEN_WITH: [OpenWith; 3] = [OpenWith::LastChat, OpenWith::NewChat, OpenWith::Dashboard];
    const ACCESS: [AccessScope; 4] = [
        AccessScope::ReadOnly,
        AccessScope::WorkspaceWrite,
        AccessScope::AutoReview,
        AccessScope::FullAccess,
    ];
    let platform = try_consume_context::<AppPlatform>().unwrap_or(AppPlatform::Web);
    let profile_available = crate::features::identity::device_profile_available();
    let general = try_consume_context::<GeneralPreferences>();
    let choices = general.map(|owner| (owner.value)());
    let busy = general.is_none_or(|owner| !(owner.ready)() || (owner.saving)());
    let (username, display_name, name_locked) = {
        let state = app.read();
        (
            state.auth.username.clone().unwrap_or_default(),
            state.preferences.display_name.clone(),
            state.configuration.is_none()
                || state.configuration_pending
                || state.settings.original.blocked(),
        )
    };
    let change = move |setting, edit: &dyn Fn(&mut super::general_preferences::Choices)| {
        if let Some(owner) = general {
            let mut next = *owner.value.peek();
            edit(&mut next);
            owner.change(next, setting);
        }
    };
    rsx! {
        SkPage { label: "General",
            SkSection { title: "You",
                SkCard {
                    SkRow { title: "Your name",
                        end: rsx! {
                            Input { class: "sk-input sk-control", aria_label: "Your name", placeholder: username, value: display_name, disabled: name_locked,
                                onchange: move |event: FormEvent| crate::features::configuration::set_display_name(app, &event.value()) }
                        }
                    }
                }
                // A browser has no installation profile of its own.
                if platform != AppPlatform::Web && profile_available {
                    div { class: "sk-card sk-device-profile", crate::features::identity::DeviceProfile { active } }
                }
            }
            SkSection { title: "Startup",
                SkCard {
                    if let Some(choices) = choices {
                        SkRow { title: "Open with",
                            end: rsx! { SkSeg { label: "Open with", labels: vec!["Last chat", "New chat", "Dashboard"], disabled: busy,
                                selected: OPEN_WITH.iter().position(|choice| *choice == choices.open_with),
                                on_change: move |index: usize| change(Setting::OpenWith, &|next| next.open_with = OPEN_WITH[index]) } }
                        }
                        AppearanceSaveError { failed: general.and_then(|owner| (owner.failed)()) == Some(Setting::OpenWith) }
                    }
                    StartupMachineRow { app }
                    if let Some(choices) = choices {
                        SkRow { title: "New chats start with",
                            end: rsx! { SkSeg { label: "New chats start with", labels: vec!["Read only", "Workspace write", "Auto-review", "Full access"], disabled: busy,
                                selected: ACCESS.iter().position(|scope| *scope == choices.access),
                                on_change: move |index: usize| change(Setting::Access, &|next| next.access = ACCESS[index]) } }
                        }
                        AppearanceSaveError { failed: general.and_then(|owner| (owner.failed)()) == Some(Setting::Access) }
                    }
                }
            }
            SkSection { title: "Behaviour",
                SkCard {
                    if let Some(choices) = choices {
                        SkRow { title: "Confirm before delete",
                            end: rsx! { SkSwitch { label: "Confirm before delete", value: choices.confirm_delete, disabled: busy,
                                on_change: move |value: bool| change(Setting::ConfirmDelete, &|next| next.confirm_delete = value) } }
                        }
                        AppearanceSaveError { failed: general.and_then(|owner| (owner.failed)()) == Some(Setting::ConfirmDelete) }
                    }
                    crate::features::developer::DesktopVisibilityRows { app }
                }
                crate::features::developer::DesktopVisibilityError {}
            }
        }
    }
}

/// The machine this device opens on. "Default" is this computer when it hosts
/// one, otherwise the saved default machine.
#[component]
fn StartupMachineRow(app: Signal<AppState>) -> Element {
    use super::kit::SkRow;
    use crate::components::shared::dropdown::{Dropdown, DropdownOption};
    let device = try_consume_context::<DeviceExperience>();
    let consumers = try_consume_context::<DeviceConsumers>().unwrap_or_default();
    if !consumers.startup_machine {
        return rsx! {};
    }
    let rows = try_consume_context::<StartupChoices>()
        .map(|choices| choices.0())
        .unwrap_or_default();
    let selected = device
        .map(|d| d.value.read().general.startup_machine.clone())
        .unwrap_or_default();
    let busy = device.is_none_or(|d| !(d.ready)() || (d.saving)());
    let mut options = vec![DropdownOption {
        value: String::new(),
        label: "Default".into(),
    }];
    if let StartupMachine::Pinned(id) = &selected {
        if !rows.iter().any(|(key, _)| key == id) {
            options.push(DropdownOption {
                value: id.clone(),
                label: "Saved machine (unavailable)".into(),
            });
        }
    }
    options.extend(
        rows.into_iter()
            .map(|(value, label)| DropdownOption { value, label }),
    );
    let value = match &selected {
        StartupMachine::PlatformDefault => String::new(),
        StartupMachine::Pinned(id) => id.clone(),
    };
    rsx! {
        SkRow { title: "Startup machine",
            end: rsx! {
                div { class: "sk-control",
                    Dropdown { value, options, aria_label: "Startup machine",
                        on_change: move |id: String| if let Some(d) = device {
                            if busy { return; }
                            let next = if id.is_empty() { GeneralPreferences::default() } else { GeneralPreferences { startup_machine: StartupMachine::Pinned(id) } };
                            d.change(app, d.value.peek().revision, Change::General(next));
                        } }
                }
            }
        }
        if let Some(device) = device {
            DeviceSaveFeedback { app, device, setting: DeviceSetting::StartupMachine }
        }
    }
}

#[component]
pub(super) fn DeviceSaveFeedback(
    app: Signal<AppState>,
    device: DeviceExperience,
    setting: DeviceSetting,
    #[props(default)] compact: bool,
) -> Element {
    let failed = (device.failed_setting)() == Some(setting);
    let view = use_signal(|| ());
    rsx! {
        if failed {
            div { class: "sk-device-save-feedback",
                AppearanceSaveError { failed, compact }
                if !(device.ready)() {
                    Button { r#type: "button", class: if compact { "settings-release-action sk-device-check" } else { "sk-btn sk-device-check" },
                        disabled: (device.saving)(), onclick: move |_| device.reconcile(app, Some(view)), "Check again" }
                }
            }
        }
    }
}

#[component]
fn StartupChoicesEditor() -> Element {
    use super::general_preferences::{GeneralPreferences, OpenWith};
    use kanto_contracts::runs::access::AccessScope;
    let Some(owner) = try_consume_context::<GeneralPreferences>() else {
        return rsx! {};
    };
    let value = (owner.value)();
    let busy = !(owner.ready)() || (owner.saving)();
    rsx! {
        div { class: "settings-release-fact",
            strong { "Open with" }
            div { class: "settings-release-choice-group", role: "group", aria_label: "Open with",
                for (choice, label) in [(OpenWith::LastChat, "Last chat"), (OpenWith::NewChat, "New chat"), (OpenWith::Dashboard, "Dashboard")] {
                    Button { class: "settings-release-action", disabled: busy, aria_pressed: value.open_with == choice,
                        onclick: move |_| { let mut next = *owner.value.peek(); next.open_with = choice; owner.change(next, Setting::OpenWith); }, "{label}" }
                }
            }
        }
        AppearanceSaveError { failed: (owner.failed)() == Some(Setting::OpenWith), compact: true }
        label { class: "settings-media-row", span { "New chats start with" }
            Select { aria_label: "Access for new chats", disabled: busy, value: format!("{:?}", value.access),
                onchange: move |event: FormEvent| {
                    let mut next = *owner.value.peek();
                    next.access = match event.value().as_str() { "ReadOnly" => AccessScope::ReadOnly, "AutoReview" => AccessScope::AutoReview, "FullAccess" => AccessScope::FullAccess, _ => AccessScope::WorkspaceWrite };
                    owner.change(next, Setting::Access);
                },
                option { value: "ReadOnly", selected: value.access == AccessScope::ReadOnly, "Read only" }
                option { value: "WorkspaceWrite", selected: value.access == AccessScope::WorkspaceWrite, "Workspace write" }
                option { value: "AutoReview", selected: value.access == AccessScope::AutoReview, "Auto-review" }
                option { value: "FullAccess", selected: value.access == AccessScope::FullAccess, "Full access" }
            }
        }
        AppearanceSaveError { failed: (owner.failed)() == Some(Setting::Access), compact: true }
    }
}

#[component]
fn StartupPreference(app: Signal<AppState>) -> Element {
    let device = try_consume_context::<DeviceExperience>();
    let consumers = try_consume_context::<DeviceConsumers>().unwrap_or_default();
    let choices = try_consume_context::<StartupChoices>();
    let selected = device
        .map(|d| d.value.read().general.startup_machine.clone())
        .unwrap_or_default();
    if !consumers.startup_machine {
        return rsx! {};
    }
    let busy = device.is_none_or(|d| !(d.ready)() || (d.saving)());
    let rows = choices.map(|c| c.0()).unwrap_or_default();
    rsx! {
        Section { class: "settings-release-section", aria_label: "Startup",
            h2 { "Startup" }
            div { class: "settings-card",
                label { class: "settings-media-row", span { "Startup machine" }
                    Select { aria_label: "Startup machine", disabled: busy,
                        value: match &selected { StartupMachine::PlatformDefault => String::new(), StartupMachine::Pinned(id) => id.clone() },
                        onchange: move |event: FormEvent| if let Some(d) = device {
                            let id = event.value();
                            let next = if id.is_empty() { GeneralPreferences::default() } else { GeneralPreferences { startup_machine: StartupMachine::Pinned(id) } };
                            d.change(app, d.value.peek().revision, Change::General(next));
                        },
                        option { value: "", selected: selected == StartupMachine::PlatformDefault, "Platform default" }
                        if let StartupMachine::Pinned(id) = &selected {
                            if !rows.iter().any(|(key, _)| key == id) { option { value: id.clone(), selected: true, disabled: true, "Saved machine (unavailable)" } }
                        }
                        for (id, label) in rows {
                            option { value: id.clone(), selected: selected == StartupMachine::Pinned(id), "{label}" }
                        }
                    }
                }
            }
            if let Some(device) = device {
                DeviceSaveFeedback { app, device, setting: DeviceSetting::StartupMachine, compact: true }
            }
        }
    }
}

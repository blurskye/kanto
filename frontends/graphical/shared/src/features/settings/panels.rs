//! Built-in feature composition and truthful support states when an owner is absent.
use super::{assembly::SettingsPanelProps, catalog::SettingsTab};
use crate::primitives::controls::{Button, Div, Input, Section};
use dioxus::prelude::*;

#[component]
pub(super) fn BuiltinPanel(tab: SettingsTab, props: SettingsPanelProps) -> Element {
    let app = props.app;
    use SettingsTab::*;
    match tab {
        App => {
            rsx! { super::general::GeneralProfilePanel { app, active: props.active, compact: props.compact, on_navigate: props.on_navigate } }
        }
        Appearance => {
            rsx! { super::appearance::DeviceAppearancePanel { compact: props.compact, on_navigate: props.on_navigate } }
        }
        ModelOverrides => {
            rsx! { crate::features::model_settings::ModelOverridesPanel { app, active: props.active, compact: props.compact } }
        }
        Notifications => {
            rsx! { super::notifications::NotificationsPanel { compact: props.compact } }
        }
        Shortcuts => {
            rsx! { crate::features::shortcuts::ShortcutSettingsPanel { app, compact: props.compact } }
        }
        Machines if !props.compact => {
            rsx! { super::machines::DesktopMachinesPanel { app, active: props.active } }
        }
        Machines => rsx! {
            crate::features::configuration::MachineNameSettings { app, active: props.active, compact: true }
            crate::features::machines::MachinesPanel { compact: true }
            Div { class: "settings-paired-panel",
                super::access::AccessDevicesPanel { app, active: props.active, embedded: true }
            }
        },
        Devices => {
            rsx! { super::access::AccessDevicesPanel { app, active: props.active, embedded: !props.compact, compact: props.compact } }
        }
        Memory => rsx! {
            crate::features::configuration::InstructionMigration { app }
            crate::features::compaction::CompactionSettings { app }
            Section { class: "settings-release-section", aria_label: "Memory",
                h2 { "Memory" }
                p { class: "settings-release-help", "Memory stays off until you choose a mode." }
                crate::features::memory_settings::MemorySettingsPanel { chat_id: app.read().chat.selected_chat as i64 }
            }
        },
        Browser => rsx! { crate::features::browser::PhoneBrowserSettings { app } },
        Tools => rsx! {
            crate::features::exported_tools::ProviderToolsPanel { app }
            crate::features::codemode::ToolCallingSettings { app }
        },
        Storage => rsx! {
            SettingsFact { label: "Storage", value: "SQLite database and local files on the machine" }
        },
        EditorTerminal => rsx! {
            SettingsFact { label: "Project editor", value: "Unsaved changes stay until you save" }
            SettingsFact { label: "Terminal", value: "Terminals keep running when you close Settings" }
        },
        ExtensionsMcp => rsx! { InstalledExtensions { app } },
        Skills => {
            if props.compact {
                rsx! { crate::features::skills::SkillsSettingsPanel { app, active: props.active } }
            } else {
                rsx! { crate::features::skills::DesktopSkills { app, active: props.active } }
            }
        }
        MediaVoice => rsx! {
            SettingsFact { label: "Account", value: "Media uses the accounts you choose here" }
        },
        PoolsModels => rsx! {
            OwnerUnavailable { tab }
            super::defaults::MachineDefaultsPanel { app }
        },
        QuotaUsage | Providers | Agents | Connectors | Hooks | Schedules | Secrets
        | NetworkProxies => rsx! {
            OwnerUnavailable { tab }
            if matches!(tab, Providers | QuotaUsage) {
                NavigateRow { title: "Connection diagnostics (metadata only)", target: Diagnostics, on_navigate: props.on_navigate }
            }
        },
        BackupImport => {
            rsx! { super::backup::BackupImportPanel { on_navigate: props.on_navigate } }
        }
        Diagnostics => rsx! { super::diagnostics::DiagnosticsPanel { app, active: props.active } },
        AboutUpdates => {
            rsx! { super::about::AboutUpdatesPanel { app, active: props.active, compact: props.compact } }
        }
    }
}

#[component]
pub(crate) fn SettingsFeedback(app: Signal<crate::models::AppState>) -> Element {
    rsx! { crate::features::configuration::ConfigurationPending { app } }
}

#[component]
pub(super) fn SettingsFact(label: String, value: String) -> Element {
    rsx! { Div { class: "settings-release-fact", strong { "{label}" } span { "{value}" } } }
}
#[component]
pub(super) fn SupportRow(label: String, reason: String) -> Element {
    rsx! { Section { class: "settings-release-support", aria_label: label.clone(),
        Div { strong { "{label}" } span { "Unavailable" } }
        p { "{reason}" }
    } }
}
#[component]
pub(super) fn NavigateRow(
    title: String,
    target: SettingsTab,
    on_navigate: EventHandler<SettingsTab>,
) -> Element {
    rsx! { Button { class: "settings-release-link", onclick: move |_| on_navigate.call(target), "{title}" span { aria_hidden: "true", "›" } } }
}
#[component]
fn OwnerUnavailable(tab: SettingsTab) -> Element {
    let reason = match tab {
        SettingsTab::QuotaUsage => "Quota and usage reporting is not available here.",
        SettingsTab::Providers => "Provider and account management is not available here.",
        SettingsTab::PoolsModels => "Pool settings aren't available here.",
        SettingsTab::Agents => "Agent editing is not available here.",
        SettingsTab::Connectors => "Connector settings aren't available here.",
        SettingsTab::Hooks => "Hook settings aren't available here.",
        SettingsTab::Schedules => "Schedule settings aren't available here.",
        SettingsTab::Secrets => "Secrets aren't available here.",
        SettingsTab::NetworkProxies => "Network settings aren't available here.",
        _ => "This section is not available here.",
    };
    rsx! { SupportRow { label: tab.title(), reason } }
}

fn metadata_loaded(state: &crate::models::AppState) -> bool {
    state.configuration.is_some()
        && state.auth.owner_identity().is_some()
        && !state.ui.bootstrap_loading
}

#[component]
fn InstalledExtensions(app: Signal<crate::models::AppState>) -> Element {
    let mut query = use_signal(String::new);
    let state = app.read();
    let needle = query().to_lowercase();
    let loaded = metadata_loaded(&state);
    let rows: Vec<_> = state
        .extensions
        .installed
        .iter()
        .filter(|m| {
            format!(
                "{} {} {}",
                m.name,
                m.id,
                m.description.as_deref().unwrap_or_default()
            )
            .to_lowercase()
            .contains(&needle)
        })
        .cloned()
        .collect();
    rsx! {
        Input { r#type: "search", class: "kanto-field", aria_label: "Search installed extensions", placeholder: "Search installed extensions", value: query(), oninput: move |e: FormEvent| query.set(e.value()) }
        if !loaded { p { role: "status", class: "settings-release-help", "Installed extensions have not loaded." } }
        else if rows.is_empty() { p { role: "status", class: "settings-release-help", if needle.is_empty() { "No extensions are installed on this machine." } else { "No installed extensions match this search." } } }
        else { for row in rows { Div { key: "{row.id}", class: "settings-release-manifest", h2 { "{row.name}" } p { "Version {row.version} · {row.id}" } if let Some(description) = row.description { p { "{description}" } } small { "Installed" } } } }
    }
}

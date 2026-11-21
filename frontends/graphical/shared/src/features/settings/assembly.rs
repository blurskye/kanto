//! Narrow graphical assembly seam. A renderer is a component, never an action API.
use super::catalog::SettingsTab;
use crate::models::AppState;
use dioxus::prelude::*;

#[derive(Clone, PartialEq, Props)]
pub(crate) struct SettingsPanelProps {
    pub(crate) app: Signal<AppState>,
    pub(crate) active: bool,
    pub(crate) compact: bool,
    pub(crate) on_navigate: EventHandler<SettingsTab>,
}
pub(crate) type SettingsPanelRenderer = fn(SettingsPanelProps) -> Element;

/// Installed once by app composition. Wrappers compose actual sibling components
/// and own any retained editor signals. No feature state is copied into Settings.
#[derive(Clone, Default)]
pub(crate) struct SettingsPanelAssembly {
    pub(crate) quota_usage: Option<SettingsPanelRenderer>,
    pub(crate) providers_accounts: Option<SettingsPanelRenderer>,
    pub(crate) pools_models: Option<SettingsPanelRenderer>,
    pub(crate) agents: Option<SettingsPanelRenderer>,
    pub(crate) context_memory: Option<SettingsPanelRenderer>,
    pub(crate) media_voice: Option<SettingsPanelRenderer>,
    pub(crate) tools_permissions: Option<SettingsPanelRenderer>,
    pub(crate) editor_terminal: Option<SettingsPanelRenderer>,
    pub(crate) extensions_mcp: Option<SettingsPanelRenderer>,
    pub(crate) connectors: Option<SettingsPanelRenderer>,
    pub(crate) hooks: Option<SettingsPanelRenderer>,
    pub(crate) schedules: Option<SettingsPanelRenderer>,
    pub(crate) connected_machines: Option<SettingsPanelRenderer>,
    pub(crate) access_devices: Option<SettingsPanelRenderer>,
    pub(crate) secrets: Option<SettingsPanelRenderer>,
    pub(crate) network_proxies: Option<SettingsPanelRenderer>,
    pub(crate) storage_data: Option<SettingsPanelRenderer>,
    pub(crate) backup_import: Option<SettingsPanelRenderer>,
    pub(crate) notifications: Option<SettingsPanelRenderer>,
    pub(crate) keyboard_shortcuts: Option<SettingsPanelRenderer>,
    pub(crate) diagnostics: Option<SettingsPanelRenderer>,
    pub(crate) about_updates: Option<SettingsPanelRenderer>,
}
impl SettingsPanelAssembly {
    pub(crate) fn renderer(&self, tab: SettingsTab) -> Option<SettingsPanelRenderer> {
        use SettingsTab::*;
        match tab {
            QuotaUsage => self.quota_usage,
            Providers => self.providers_accounts,
            PoolsModels => self.pools_models,
            Agents => self.agents,
            Memory => self.context_memory,
            MediaVoice => self.media_voice,
            Tools => self.tools_permissions,
            EditorTerminal => self.editor_terminal,
            ExtensionsMcp => self.extensions_mcp,
            Connectors => self.connectors,
            Hooks => self.hooks,
            Schedules => self.schedules,
            Machines => self.connected_machines,
            Devices => self.access_devices,
            Secrets => self.secrets,
            NetworkProxies => self.network_proxies,
            Storage => self.storage_data,
            BackupImport => self.backup_import,
            Notifications => self.notifications,
            Shortcuts => self.keyboard_shortcuts,
            Diagnostics => self.diagnostics,
            AboutUpdates => self.about_updates,
            App | Appearance | ModelOverrides | Skills | Browser => None,
        }
    }
}

#[component]
pub(super) fn AssembledPanel(tab: SettingsTab, props: SettingsPanelProps) -> Element {
    // Capture the constructor for this mounted destination. Updating assembly is
    // not a refresh mechanism: it must not dispose a mounted unsaved editor.
    let renderer = use_hook(|| {
        try_consume_context::<SettingsPanelAssembly>().and_then(|assembly| assembly.renderer(tab))
    });
    match renderer {
        Some(render) => rsx! {
            {dioxus::core::DynamicNode::Component(dioxus::core::VComponent::new(render, props, "SettingsFeaturePanel"))}
        },
        None => rsx! { super::panels::BuiltinPanel { tab, props } },
    }
}

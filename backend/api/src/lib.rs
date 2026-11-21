//! Shared contracts and fullstack server functions used by Kanto Bot clients.

pub mod agent_runtime;
#[cfg(feature = "server")]
mod agent_tools;
pub mod app_store;
#[cfg(feature = "iroh")]
mod application_rpc;
pub mod attachments;
pub mod attention;
pub mod auth;
pub mod background_jobs;
#[cfg(feature = "server")]
pub mod blob_store;
pub mod bots;
pub mod browser;
pub mod calls;
#[cfg(feature = "server")]
mod compatibility;
pub mod configuration;
pub mod connectors;
pub mod context_memory;
pub mod conversations;
pub mod data_maintenance;
pub mod device_notifications;
pub mod embedding;
pub mod events;
pub mod exported_tools;
pub mod extension_runtime;
pub mod extension_settings;
pub mod extensions;
pub mod hooks;
#[cfg(feature = "server")]
pub mod host;
pub mod infrastructure;
pub mod inspection;
pub mod installation_updates;
pub mod iroh_runtime;
pub mod lsp;
pub mod machines;
pub mod mcp_settings;
pub mod media_settings;
pub mod model_settings;
pub mod network_settings;
pub mod permissions_settings;
pub mod project_tools;
pub mod projects;
pub mod provider_accounts;
pub mod provider_client;
pub mod provider_pools;
pub mod provider_usage;
pub mod providers;
#[cfg(feature = "server")]
pub mod resources;
pub mod schedules;
pub mod secrets;
pub mod skills;
pub mod tasks;
pub mod terminal;
pub mod vector_store;
pub mod workflows;

// Re-export public contracts
pub use extension_runtime::{
    list_installed_extensions, InstalledExtensionSummary, WasmInvocationResult,
};
pub use extensions::{
    CommandContribution, ExtensionCapabilities, ExtensionContributions, ExtensionManifest,
    ExtensionPermissions, ExtensionSurface, FilesystemPermission, NetworkPermission,
    PanelContribution, ProviderAuthContribution, ProviderContribution, SidebarContribution,
    ToolContribution, UiPermission, WasmModule, WorkflowNodeContribution,
};
pub use kanto_contracts::providers::metadata::ThinkingOption;
pub use lsp::{list_lsp_servers, register_lsp_server, LspResult, LspServerConfig};
#[cfg(feature = "server")]
pub use providers::validate_provider_models;
pub use providers::{
    all_providers, default_provider, find_provider, AuthType, CapabilityStatus, Model,
    ModelCapabilities, ModelProtocol, OAuthFlow, OAuthFlowSupport, Provider, ProviderCapability,
    ProviderExportedTool, ProviderOperation, ReasoningCapabilities, ReasoningWireFormat,
    SpeedCapabilities, SpeedVariant, SpeedWireFormat, ThinkingVariant,
};

/// OpenCode Zen provider identifier.
pub const OPENCODE_ZEN_PROVIDER_ID: &str = "opencode-zen";

/// OpenCode Go provider identifier.
pub const OPENCODE_GO_PROVIDER_ID: &str = "opencode-go";

/// OpenCode Zen provider display label.
pub const OPENCODE_ZEN_PROVIDER_LABEL: &str = "OpenCode Zen";

/// OpenCode Go provider display label.
pub const OPENCODE_GO_PROVIDER_LABEL: &str = "OpenCode Go";

#[cfg(all(test, feature = "server"))]
mod test_directory;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_extension_manifest() {
        let manifest = toml::from_str::<ExtensionManifest>(
            r#"
id = "github-plus"
name = "GitHub Plus"
version = "0.1.0"

[capabilities]
tools = ["github.search_code"]
workflow_nodes = ["github.list_issues"]
skills = true
"#,
        )
        .unwrap();

        assert_eq!(manifest.id, "github-plus");
        assert_eq!(manifest.capabilities.tools, vec!["github.search_code"]);
        assert!(manifest.capabilities.skills);
    }
}

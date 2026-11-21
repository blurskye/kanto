//! Exposes saved MCP server settings, tool discovery and discovery-status requests.
//! `list_mcp_settings`, `save_mcp_settings`, `configure_mcp_settings`,
//! `discover_mcp_settings` and `inspect_mcp_discovery` are the main entry points.
//! It does not implement MCP sessions or invoke arbitrary tools;
//! `kanto_runtime::integrations::mcp` owns transport, discovery and invocation.
use dioxus::prelude::*;
use kanto_contracts::mcp_settings::*;
#[post("/api/settings/mcp/list", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn list_mcp_settings(after: Option<String>) -> Result<McpPage, ServerFnError> {
    #[cfg(feature = "server")]
    {
        owner()
            .await?
            .list(&principal, after.as_deref())
            .await
            .map_err(error)
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = after;
        unreachable!("generated transport")
    }
}
#[post("/api/settings/mcp/save", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn save_mcp_settings(request: SaveMcpServer) -> Result<McpServerView, ServerFnError> {
    #[cfg(feature = "server")]
    {
        owner()
            .await?
            .save(&principal, request)
            .await
            .map_err(error)
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = request;
        unreachable!("generated transport")
    }
}
#[post("/api/settings/mcp/configure", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn configure_mcp_settings(
    request: ConfigureMcpServer,
) -> Result<McpServerView, ServerFnError> {
    #[cfg(feature = "server")]
    {
        owner()
            .await?
            .configure(&principal, request)
            .await
            .map_err(error)
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = request;
        unreachable!("generated transport")
    }
}
#[post("/api/settings/mcp/discover", caller: dioxus::server::axum::Extension<kanto_runtime::identity::caller::AuthenticatedCaller>)]
pub async fn discover_mcp_settings(
    request: DiscoverMcpTools,
) -> Result<McpServerView, ServerFnError> {
    #[cfg(feature = "server")]
    {
        owner()
            .await?
            .discover(&caller, request)
            .await
            .map_err(error)
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = request;
        unreachable!("generated transport")
    }
}
#[post("/api/settings/mcp/remove", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn remove_mcp_settings(reference: McpRef) -> Result<(), ServerFnError> {
    #[cfg(feature = "server")]
    {
        owner()
            .await?
            .remove(&principal, reference)
            .await
            .map_err(error)
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = reference;
        unreachable!("generated transport")
    }
}
#[post("/api/settings/mcp/discovery", principal: dioxus::server::axum::Extension<kanto_runtime::identity::Principal>)]
pub async fn inspect_mcp_discovery(
    operation_id: String,
) -> Result<McpDiscoveryView, ServerFnError> {
    #[cfg(feature = "server")]
    {
        owner()
            .await?
            .discovery(&principal, &operation_id)
            .await
            .map_err(error)
    }
    #[cfg(not(feature = "server"))]
    {
        let _ = operation_id;
        unreachable!("generated transport")
    }
}
#[cfg(feature = "server")]
async fn owner() -> Result<kanto_runtime::integrations::mcp::settings::McpSettings, ServerFnError> {
    let resources = crate::resources::current().map_err(error)?;
    Ok(
        kanto_runtime::integrations::mcp::settings::McpSettings::new(
            resources.store.database.clone(),
            resources.credentials,
            resources.handles.mcp_stdio,
            resources.data_dir,
        ),
    )
}
#[cfg(feature = "server")]
fn error(error: anyhow::Error) -> ServerFnError {
    ServerFnError::ServerError {
        code: if error.is::<kanto_runtime::integrations::mcp::settings::RevisionConflict>() {
            409
        } else {
            400
        },
        message: error.to_string(),
        details: None,
    }
}

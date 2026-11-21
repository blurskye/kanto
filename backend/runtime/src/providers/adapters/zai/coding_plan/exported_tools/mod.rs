use super::super::{ProviderExportedTool, ToolDefinition};
use kanto_contracts::tools::ToolPresentationKind;
use serde_json::{json, Value};

use super::super::{ExportedToolContext, ExportedToolResult};

const SERVICES: &[Service] = &[
    Service {
        id: "web_search",
        endpoint: "https://api.z.ai/api/mcp/web_search_prime/mcp",
    },
    Service {
        id: "web_reader",
        endpoint: "https://api.z.ai/api/mcp/web_reader/mcp",
    },
    Service {
        id: "zread",
        endpoint: "https://api.z.ai/api/mcp/zread/mcp",
    },
];

#[derive(Clone, Copy)]
struct Service {
    id: &'static str,
    endpoint: &'static str,
}

pub(super) async fn discover(
    client: &crate::providers::data::AdapterClient,
    credential: &str,
) -> anyhow::Result<Vec<ProviderExportedTool>> {
    let mut tools = Vec::new();
    let mut failures = Vec::new();
    for service in SERVICES {
        match discover_service(client, credential, *service).await {
            Ok(mut discovered) => tools.append(&mut discovered),
            Err(error) => failures.push(format!("{}: {error}", service.id)),
        }
    }
    if tools.is_empty() && !failures.is_empty() {
        anyhow::bail!("Z.AI tool discovery failed ({})", failures.join("; "))
    }
    Ok(tools)
}

pub(super) async fn execute(
    client: &crate::providers::data::AdapterClient,
    tool_name: &str,
    arguments: &Value,
    _context: ExportedToolContext,
    credential: &str,
) -> anyhow::Result<ExportedToolResult> {
    client.finish_authentication();
    if let Some((service, remote_name)) = remote_tool(tool_name) {
        let capture = client
            .capture()
            .ok_or_else(|| anyhow::anyhow!("Provider MCP transport capture is unavailable."))?;
        anyhow::ensure!(
            capture.refuses_redirects(),
            "Provider MCP requires the known no-redirect transport constructor."
        );
        let mut session = crate::integrations::mcp::streamable_http::Session::connect_guarded(
            capture
                .for_dispatch(i64::try_from(crate::storage::unix_timestamp()?)?)
                .await?,
            service.endpoint,
            credential,
            client,
        )
        .await?;
        let result = session.call_tool(remote_name, arguments).await?;
        let failed = result
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if failed {
            // Provider failures may echo the protected request credential.
            anyhow::bail!("Z.AI tool `{tool_name}` failed.")
        }
        return Ok(ExportedToolResult {
            ok: true,
            output: crate::integrations::mcp::stringify_mcp_response(&result),
            sources: None,
            updated_credential: None,
        });
    }
    anyhow::bail!("Z.AI tool `{tool_name}` is not available")
}

async fn discover_service(
    client: &crate::providers::data::AdapterClient,
    credential: &str,
    service: Service,
) -> anyhow::Result<Vec<ProviderExportedTool>> {
    let capture = client
        .capture()
        .ok_or_else(|| anyhow::anyhow!("Provider MCP transport capture is unavailable."))?;
    anyhow::ensure!(
        capture.refuses_redirects(),
        "Provider MCP requires the known no-redirect transport constructor."
    );
    let mut session = crate::integrations::mcp::streamable_http::Session::connect_guarded(
        capture
            .for_dispatch(i64::try_from(crate::storage::unix_timestamp()?)?)
            .await?,
        service.endpoint,
        credential,
        client,
    )
    .await?;
    Ok(session
        .list_tools()
        .await?
        .into_iter()
        .filter_map(|tool| normalize_tool(service, tool))
        .collect())
}

fn normalize_tool(service: Service, tool: Value) -> Option<ProviderExportedTool> {
    let remote_name = tool.get("name")?.as_str()?;
    let public_name = public_name(service.id, remote_name)?;
    let description = tool
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("Z.AI Coding Plan MCP tool")
        .to_owned();
    let parameters = tool
        .get("inputSchema")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({"type":"object","properties":{}}));
    Some(ProviderExportedTool {
        definition: ToolDefinition {
            name: public_name,
            description,
            parameters,
        },
        label: label(service.id, remote_name),
        presentation: match (service.id, remote_name) {
            ("web_search", _) | ("zread", "search_doc") => ToolPresentationKind::Search,
            ("web_reader", _) | ("zread", "read_file") => ToolPresentationKind::Fetch,
            ("zread", "get_repo_structure") => ToolPresentationKind::List,
            _ => ToolPresentationKind::Other,
        },
        cancellation: kanto_contracts::tools::ToolCancellation::Settle,
        experimental: false,
    })
}

fn public_name(service: &str, remote_name: &str) -> Option<String> {
    match (service, remote_name) {
        ("web_search", "webSearchPrime") => Some("zai__web_search".to_owned()),
        ("web_reader", "webReader") => Some("zai__web_reader".to_owned()),
        ("zread", "search_doc") => Some("zai__zread_search_doc".to_owned()),
        ("zread", "get_repo_structure") => Some("zai__zread_repo_structure".to_owned()),
        ("zread", "read_file") => Some("zai__zread_file".to_owned()),
        _ => None,
    }
}

fn remote_tool(public_name: &str) -> Option<(Service, &'static str)> {
    let (service_id, remote_name) = match public_name {
        "zai__web_search" => ("web_search", "webSearchPrime"),
        "zai__web_reader" => ("web_reader", "webReader"),
        "zai__zread_search_doc" => ("zread", "search_doc"),
        "zai__zread_repo_structure" => ("zread", "get_repo_structure"),
        "zai__zread_file" => ("zread", "read_file"),
        _ => return None,
    };
    SERVICES
        .iter()
        .copied()
        .find(|service| service.id == service_id)
        .map(|service| (service, remote_name))
}

fn label(service: &str, remote_name: &str) -> String {
    match (service, remote_name) {
        ("web_search", _) => "Z.AI web search".to_owned(),
        ("web_reader", _) => "Z.AI web reader".to_owned(),
        ("zread", "search_doc") => "Z.AI repository documentation search".to_owned(),
        ("zread", "get_repo_structure") => "Z.AI repository structure".to_owned(),
        ("zread", "read_file") => "Z.AI repository file reader".to_owned(),
        _ => remote_name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn maps_only_verified_zai_mcp_tools() {
        let service = SERVICES[0];
        let tool = normalize_tool(
            service,
            json!({"name":"webSearchPrime","description":"Search","inputSchema":{"type":"object"}}),
        )
        .unwrap();
        assert_eq!(tool.definition.name, "zai__web_search");
        assert!(normalize_tool(service, json!({"name":"unknown"})).is_none());
    }

    /// A discovered web_reader is the provider's own fetch tool, so it must
    /// suppress the native web_fetch just like a static one would.
    #[test]
    fn discovered_web_reader_suppresses_native_fetch() {
        use crate::providers::adapter::ProviderAdapter;
        use crate::tools::registry::provider_fetch_offered;
        let adapter: &dyn ProviderAdapter = &super::super::ADAPTER;
        let (service, remote) = remote_tool("zai__web_reader").unwrap();
        let discovered = normalize_tool(
            service,
            json!({"name": remote, "description": "Read a web page", "inputSchema": {"type": "object"}}),
        )
        .unwrap();
        assert_eq!(
            discovered.presentation,
            kanto_contracts::tools::ToolPresentationKind::Fetch
        );
        let offered = [(adapter, discovered)];
        assert!(provider_fetch_offered(Some(adapter.spec().id), &offered));
        assert!(!provider_fetch_offered(Some("no-such-provider"), &offered));
        let (service, remote) = remote_tool("zai__zread_file").unwrap();
        let repository_reader = normalize_tool(service, json!({"name":remote})).unwrap();
        assert!(!provider_fetch_offered(
            Some(adapter.spec().id),
            &[(adapter, repository_reader)]
        ));
    }

    #[test]
    fn maps_public_names_back_to_provider_tools() {
        let (service, remote) = remote_tool("zai__zread_file").unwrap();
        assert_eq!(service.id, "zread");
        assert_eq!(remote, "read_file");
    }
}

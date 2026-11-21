//! Settings-owned HTTP and stdio MCP servers and shared response helpers.
use serde_json::Value;

mod protocol;
pub mod settings;
pub mod stdio;
pub mod streamable_http;

/// Recheck current grants, stop state and credential access before dispatch.
pub trait DispatchGuard: Send + Sync {
    fn before_dispatch(
        &self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = anyhow::Result<()>> + Send + '_>>;
}

#[cfg(all(test, target_os = "linux"))]
mod tests;

/// Core server requests do not authorize tools or other client-side effects.
fn server_response(request: &Value) -> Option<Value> {
    let method = request.get("method")?.as_str()?;
    let id = request.get("id")?;
    Some(if method == "ping" {
        serde_json::json!({"jsonrpc":"2.0","id":id,"result":{}})
    } else {
        serde_json::json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Client method not found."}})
    })
}

pub fn stringify_mcp_response(response: &Value) -> String {
    if let Some(items) = response.get("content").and_then(Value::as_array) {
        let text = items
            .iter()
            .filter_map(|item| item.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n");
        if !text.trim().is_empty() {
            return text;
        }
    }
    response.to_string()
}

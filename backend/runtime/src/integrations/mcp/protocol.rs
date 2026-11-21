//! MCP handshake and tool discovery, independent of transport framing.
use anyhow::{ensure, Context};
use serde_json::{json, Value};

pub(super) const INITIAL_VERSION: &str = "2025-03-26";
pub(super) fn initialize() -> Value {
    json!({"protocolVersion":INITIAL_VERSION,"capabilities":{},
        "clientInfo":{"name":"kanto-bot","version":env!("CARGO_PKG_VERSION")}})
}
pub(super) fn negotiated_version(result: &Value) -> anyhow::Result<&str> {
    let version = result
        .get("protocolVersion")
        .and_then(Value::as_str)
        .context("MCP initialize omitted protocol version")?;
    ensure!(
        matches!(version, "2024-11-05" | "2025-03-26" | "2025-06-18"),
        "MCP negotiated unsupported protocol"
    );
    Ok(version)
}

#[derive(Default)]
pub(super) struct ToolList {
    pub tools: Vec<Value>,
    cursor: Option<String>,
    seen: std::collections::BTreeSet<String>,
    pages: usize,
}
impl ToolList {
    pub fn params(&self) -> Value {
        self.cursor
            .as_ref()
            .map(|c| json!({"cursor":c}))
            .unwrap_or_else(|| json!({}))
    }
    /// True when discovery is complete. Limits apply identically on both transports.
    pub fn push(&mut self, page: Value) -> anyhow::Result<bool> {
        self.pages += 1;
        let items = page
            .get("tools")
            .and_then(Value::as_array)
            .context("MCP tools/list omitted tools")?;
        self.tools.extend(items.iter().cloned());
        ensure!(self.tools.len() <= 256, "MCP discovery exceeds 256 tools");
        self.cursor = page
            .get("nextCursor")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if let Some(cursor) = &self.cursor {
            ensure!(
                self.seen.insert(cursor.clone()),
                "MCP discovery repeated cursor"
            );
            ensure!(self.pages < 16, "MCP discovery exceeds pagination limit");
            Ok(false)
        } else {
            Ok(true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn supported_versions_and_discovery_limits() {
        for version in ["2024-11-05", "2025-03-26", "2025-06-18"] {
            assert_eq!(
                negotiated_version(&json!({"protocolVersion":version})).unwrap(),
                version
            );
        }
        assert!(negotiated_version(&json!({"protocolVersion":"unsupported"})).is_err());
        assert!(negotiated_version(&json!({})).is_err());
        let mut list = ToolList::default();
        assert_eq!(list.params(), json!({}));
        assert!(!list.push(json!({"tools":[],"nextCursor":"a"})).unwrap());
        assert_eq!(list.params(), json!({"cursor":"a"}));
        assert!(list.push(json!({"tools":[],"nextCursor":"a"})).is_err());
        let mut list = ToolList::default();
        for n in 0..15 {
            assert!(!list
                .push(json!({"tools":[],"nextCursor":n.to_string()}))
                .unwrap());
        }
        assert!(list.push(json!({"tools":[],"nextCursor":"last"})).is_err());
        let mut list = ToolList::default();
        assert!(list.push(json!({"tools":vec![json!({});257]})).is_err());
        let mut list = ToolList::default();
        assert!(list.push(json!({"tools":vec![json!({});256]})).unwrap());
    }
}

//! The MCP tool catalog a provider session sees.
use anyhow::{ensure, Result};
use serde_json::{json, Value};

/// The declared tool vocabulary, not a universal execute(kind,json) gateway.
pub(crate) fn tools(
    declared: &[kanto_contracts::providers::wire::ToolDefinition],
) -> Result<Value> {
    let mut names = std::collections::BTreeSet::new();
    let mut tools = Vec::new();
    for definition in declared {
        ensure!(
            !definition.name.is_empty()
                && definition.name.len() <= 128
                && definition
                    .name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
                && names.insert(definition.name.clone()),
            "Plugin tool name is invalid or repeated."
        );
        ensure!(
            definition.parameters.is_object(),
            "Plugin tool schema must be an object."
        );
        tools.push(json!({"name":definition.name,"description":definition.description,"inputSchema":definition.parameters}));
    }
    let result = json!({"tools":tools});
    ensure!(
        serde_json::to_vec(&result)?.len() < super::http::RPC_FRAME_LIMIT,
        "Plugin tool catalog exceeds the existing protected frame bound."
    );
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_contracts::providers::wire::ToolDefinition;

    fn definition(name: &str) -> ToolDefinition {
        ToolDefinition {
            name: name.into(),
            description: "exact 雪\r\n".into(),
            parameters: json!({"type":"object","additionalProperties":false}),
        }
    }
    #[test]
    fn normal_features_keep_actual_schemas_and_delegation() {
        let catalog = tools(&[
            definition("file_read"),
            definition("todo_write"),
            definition("subagent_start"),
        ])
        .unwrap();
        assert_eq!(catalog["tools"].as_array().unwrap().len(), 3);
        assert_eq!(catalog["tools"][0]["description"], "exact 雪\r\n");
        assert_eq!(
            catalog["tools"][1]["inputSchema"],
            json!({"type":"object","additionalProperties":false})
        );
        assert_eq!(catalog["tools"][2]["name"], "subagent_start");
        assert!(tools(&[definition("x"), definition("x")]).is_err());
        assert!(tools(&[definition("../unsafe")]).is_err());
    }
}

//! Captured tool catalogs are checked before a provider session serves them.
use crate::providers::ToolDefinition;
use anyhow::{ensure, Result};
use serde_json::Value;

/// No $ref network/file access: references can only resolve within this schema.
fn validator(schema: &Value) -> Result<jsonschema::Validator> {
    jsonschema::validator_for(schema).map_err(|_| {
        anyhow::anyhow!("Captured tool schema is invalid or needs unsupported external references.")
    })
}
pub(crate) fn validate_catalog(tools: &[ToolDefinition]) -> Result<()> {
    let mut names = std::collections::BTreeSet::new();
    for tool in tools {
        ensure!(
            names.insert(tool.name.as_str()),
            "Captured tool catalog contains duplicate names."
        );
        validator(&tool.parameters)?;
    }
    Ok(())
}

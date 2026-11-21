//! The Tools & permissions page's calls: the tool rules a machine keeps, and the one
//! changes to a rule or internet access.

use crate::api::{PhoneRule, ToolRuleChoice, ToolRuleRow};
use crate::machines::{self, describe};
use kanto_client::{
    extension_settings::ExtensionSettingsConnection, iroh::IrohConnection,
    mcp_settings::McpSettingsConnection, permissions_settings::PermissionsSettingsConnection,
};
use kanto_contracts::tools::policy::{RuleChoice, SaveToolPolicy, ToolRule};

pub(crate) async fn rules(machine_id: String) -> Result<Vec<ToolRuleRow>, String> {
    let connection = machines::connection(&machine_id)?;
    let view = connection.load_tool_policy().await.map_err(describe)?;
    let mut rules = view.policy.rules.clone();
    for tool in view.tools {
        if !tool.contains("workflow") && !rules.iter().any(|rule| rule.tool == tool) {
            rules.push(ToolRule {
                tool,
                enabled: true,
                granted: true,
                rule: RuleChoice::Allow,
                projects: None,
                paths: None,
                programs: None,
                hosts: None,
            });
        }
    }
    rules.retain(|rule| !rule.tool.contains("workflow"));
    rules.sort_by_key(|rule| match rule.tool.as_str() {
        "exec_command" | "command_run" => 0,
        "apply_patch" | "file_patch" => 1,
        "web_search" | "web_fetch" => 2,
        "browser" => 3,
        "subagent" | "subagent_start" => 4,
        "todo" | "todo_write" => 5,
        _ => 6,
    });
    Ok(rules.iter().map(row).collect())
}

pub(crate) async fn choices(machine_id: String) -> Result<Vec<ToolRuleChoice>, String> {
    let connection = machines::connection(&machine_id)?;
    let (mut extensions, servers) =
        futures_util::try_join!(extension_choices(&connection), mcp_choices(&connection))?;
    extensions.extend(servers);
    extensions.sort_by(|a, b| a.label.cmp(&b.label).then_with(|| a.tool.cmp(&b.tool)));
    Ok(extensions)
}

async fn extension_choices(connection: &IrohConnection) -> Result<Vec<ToolRuleChoice>, String> {
    let mut choices = Vec::new();
    let mut after = None;
    loop {
        let page = connection.list_extensions(after).await.map_err(describe)?;
        for extension in page.items {
            choices.extend(extension.available_tools.iter().map(|name| ToolRuleChoice {
                tool: format!("extension:{}:{name}", extension.reference.id),
                label: format!("{} · {}", extension.name, tool_label(name)),
            }));
        }
        after = page.next_after;
        if after.is_none() {
            return Ok(choices);
        }
    }
}

async fn mcp_choices(connection: &IrohConnection) -> Result<Vec<ToolRuleChoice>, String> {
    let mut choices = Vec::new();
    let mut after = None;
    loop {
        let page = connection
            .list_mcp_settings(after)
            .await
            .map_err(describe)?;
        for server in page.items {
            choices.extend(server.tools.iter().map(|tool| ToolRuleChoice {
                tool: format!("mcp:{}:{}", server.reference.id, tool.name),
                label: format!(
                    "MCP {} · {}",
                    server.definition.label,
                    tool_label(&tool.name)
                ),
            }));
        }
        after = page.next_after;
        if after.is_none() {
            return Ok(choices);
        }
    }
}

fn tool_label(name: &str) -> String {
    let name = name.replace(['_', '-'], " ");
    let mut chars = name.trim().chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => "Tool".into(),
    }
}

pub(crate) async fn internet(machine_id: String) -> Result<bool, String> {
    let connection = machines::connection(&machine_id)?;
    let view = connection.load_tool_policy().await.map_err(describe)?;
    Ok(view.policy.internet)
}

pub(crate) async fn set_internet(machine_id: String, enabled: bool) -> Result<(), String> {
    let connection = machines::connection(&machine_id)?;
    let view = connection.load_tool_policy().await.map_err(describe)?;
    let mut policy = view.policy;
    policy.internet = enabled;
    connection
        .save_tool_policy(SaveToolPolicy {
            expected_revision: view.revision,
            policy,
        })
        .await
        .map(|_| ())
        .map_err(describe)
}

/// Changes a rule's switches and choice. The policy is read again first and saved
/// against the revision it was read at, so a change made elsewhere is refused.
pub(crate) async fn update(
    machine_id: String,
    tool: String,
    enabled: bool,
    granted: bool,
    choice: PhoneRule,
) -> Result<(), String> {
    let connection = machines::connection(&machine_id)?;
    let view = connection.load_tool_policy().await.map_err(describe)?;
    let mut policy = view.policy;
    if !policy.rules.iter().any(|rule| rule.tool == tool) {
        if !view.tools.contains(&tool) {
            let choices = if tool.starts_with("extension:") {
                extension_choices(&connection).await?
            } else if tool.starts_with("mcp:") {
                mcp_choices(&connection).await?
            } else {
                Vec::new()
            };
            if !choices.iter().any(|choice| choice.tool == tool) {
                return Err("That tool is no longer available.".into());
            }
        }
        policy.rules.push(ToolRule {
            tool: tool.clone(),
            enabled: true,
            granted: true,
            rule: RuleChoice::Allow,
            projects: None,
            paths: None,
            programs: None,
            hosts: None,
        });
    }
    let rule = policy
        .rules
        .iter_mut()
        .find(|rule| rule.tool == tool)
        .unwrap();
    rule.enabled = enabled;
    rule.granted = granted;
    rule.rule = choice.into();
    connection
        .save_tool_policy(SaveToolPolicy {
            expected_revision: view.revision,
            policy,
        })
        .await
        .map(|_| ())
        .map_err(describe)
}

pub(crate) async fn provider_tools(machine_id: String) -> Result<String, String> {
    use kanto_client::providers::ProviderAccountsConnection;
    let tools = machines::connection(&machine_id)?
        .exported_tools()
        .await
        .map_err(describe)?;
    serde_json::to_string(&tools).map_err(|e| e.to_string())
}

pub(crate) async fn update_provider_tool(
    machine_id: String,
    request: String,
) -> Result<(), String> {
    use kanto_client::providers::ProviderAccountsConnection;
    let request = serde_json::from_str(&request).map_err(|e| e.to_string())?;
    machines::connection(&machine_id)?
        .update_exported_tool(request)
        .await
        .map(|_| ())
        .map_err(describe)
}

fn row(rule: &ToolRule) -> ToolRuleRow {
    ToolRuleRow {
        tool: rule.tool.clone(),
        enabled: rule.enabled,
        granted: rule.granted,
        rule: rule.rule.into(),
    }
}

impl From<RuleChoice> for PhoneRule {
    fn from(choice: RuleChoice) -> Self {
        match choice {
            RuleChoice::Allow => Self::Allow,
            RuleChoice::Block => Self::Block,
        }
    }
}

impl From<PhoneRule> for RuleChoice {
    fn from(choice: PhoneRule) -> Self {
        match choice {
            PhoneRule::Allow => Self::Allow,
            PhoneRule::Block => Self::Block,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phone_rules_preserve_allow_and_block_in_both_directions() {
        for (stored, phone) in [
            (RuleChoice::Allow, PhoneRule::Allow),
            (RuleChoice::Block, PhoneRule::Block),
        ] {
            assert_eq!(PhoneRule::from(stored), phone);
            assert_eq!(RuleChoice::from(phone), stored);
        }
    }
}

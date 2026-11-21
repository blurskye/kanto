//! Admitted MCP and Wasm tool definitions and dispatch. Effect owners recheck grants.
use crate::storage::db::{
    queries::{
        credentials::named as authority, extension_settings as extensions, mcp_settings as mcp,
    },
    Database, Transaction,
};
use kanto_contracts::{
    extension_settings::{ExtensionBundle, ExtensionRef},
    mcp_settings::McpRef,
    providers::wire::ToolDefinition,
    runs::access::AccessScope,
    tools::ProjectToolResult,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct BoundInstalledTool {
    definition: ToolDefinition,
    policy_key: String,
    target: Target,
    /// The MCP server or extension and the tool's own name, for `tool_search`.
    #[serde(default)]
    source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_description: Option<String>,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
enum Target {
    Extension {
        reference: ExtensionRef,
        tool: String,
    },
    Mcp {
        reference: McpRef,
        tool: String,
    },
}
impl BoundInstalledTool {
    pub fn definition(&self) -> &ToolDefinition {
        &self.definition
    }
    pub fn policy_key(&self) -> &str {
        &self.policy_key
    }
    pub fn source(&self) -> &str {
        &self.source
    }
    pub(crate) fn discovery_source(&self) -> ((&str, &str), &str, Option<&str>) {
        let (kind, id, tool) = match &self.target {
            Target::Mcp { reference, tool } => ("MCP server", reference.id.as_str(), tool.as_str()),
            Target::Extension { reference, tool } => {
                ("Extension", reference.id.as_str(), tool.as_str())
            }
        };
        let name = self
            .source
            .strip_suffix(tool)
            .and_then(|name| name.strip_suffix(": "))
            .unwrap_or(&self.source);
        ((kind, id), name, self.source_description.as_deref())
    }
    pub(crate) fn is_external(&self) -> bool {
        matches!(&self.target, Target::Mcp { .. })
    }
}
/// Common admission calls in its existing writer. Discovery/installation alone NEVER creates definitions.
pub async fn capture(
    tx: &mut Transaction<'_>,
    principal: &str,
    project: Option<&str>,
    scope: AccessScope,
) -> anyhow::Result<Vec<BoundInstalledTool>> {
    authority::authorize(tx, principal, project, false).await?;
    if !scope.permits_unconfined_tools() {
        return Ok(vec![]);
    }
    let mut catalog = vec![];
    for (reference, bundle, grants) in extensions::enabled_bundles(tx, principal).await? {
        if let ExtensionBundle::Wasm { manifest, .. } = bundle {
            let source = manifest.name.clone();
            for tool in manifest
                .contributes
                .tools
                .into_iter()
                .filter(|t| grants.contains(&t.id))
            {
                let key = format!("extension:{}:{}", reference.id, tool.id);
                let source = format!("{source}: {}", tool.id);
                catalog.push(BoundInstalledTool {
                    definition: ToolDefinition {
                        name: wire_name("wasm", &key),
                        description: tool.description,
                        parameters: tool.parameters,
                    },
                    policy_key: key,
                    target: Target::Extension {
                        reference: reference.clone(),
                        tool: tool.id,
                    },
                    source,
                    source_description: manifest.description.clone(),
                });
            }
        }
    }
    for server in mcp::enabled_servers(tx, principal).await? {
        if let kanto_contracts::mcp_settings::McpTransport::Stdio { project_id, .. } =
            &server.definition.transport
        {
            if !project_id.is_empty() && project != Some(project_id.as_str()) {
                continue;
            }
        }
        if matches!(
            server.definition.transport,
            kanto_contracts::mcp_settings::McpTransport::Stdio { .. }
        ) && !crate::policy::access::permits(scope, crate::policy::access::Effect::HostCommand)
        {
            continue;
        }
        let source = server.definition.label.clone();
        for tool in server
            .tools
            .into_iter()
            .filter(|t| server.granted_tools.contains(&t.name))
        {
            let key = format!("mcp:{}:{}", server.reference.id, tool.name);
            // The wire name is a digest, so the tool's own name goes in the
            // source text that `tool_search` shows and matches.
            let source = format!("{source}: {}", tool.name);
            catalog.push(BoundInstalledTool {
                definition: ToolDefinition {
                    name: wire_name("mcp", &key),
                    description: tool.description,
                    parameters: tool.input_schema,
                },
                policy_key: key,
                target: Target::Mcp {
                    reference: server.reference.clone(),
                    tool: tool.name,
                },
                source,
                source_description: None,
            });
        }
    }
    let policy = crate::storage::db::queries::tool_policy_settings::load(tx, principal).await?;
    catalog.retain(|t| {
        policy
            .policy
            .rules
            .iter()
            .find(|r| r.tool == t.policy_key)
            .is_none_or(|r| {
                r.enabled
                    && r.granted
                    && r.rule != kanto_contracts::tools::policy::RuleChoice::Block
            })
    });
    anyhow::ensure!(
        catalog.len() <= 256,
        "Installed tool admission exceeds 256 definitions."
    );
    let mut names = std::collections::BTreeSet::new();
    for tool in &catalog {
        crate::providers::validate_tool_name(&tool.definition.name)?;
        anyhow::ensure!(
            names.insert(tool.definition.name.clone()),
            "Installed tool wire identity collision."
        );
    }
    Ok(catalog)
}
/// Parent calls only with binding found by EXACT name in the durable admitted catalog, after normal tool-start intent.
pub async fn execute(
    database: &Database,
    custody: crate::credentials::CredentialCustody,
    stdio: std::sync::Arc<crate::integrations::mcp::stdio::Pool>,
    data_dir: &std::path::Path,
    run_id: &str,
    chat_id: i64,
    call_id: &str,
    binding: &BoundInstalledTool,
    arguments: serde_json::Value,
    policy_revision: i64,
) -> anyhow::Result<ProjectToolResult> {
    let (_, accepted, _, _, _) = crate::runs::service::load_execution(database, run_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Installed tool attempt unavailable."))?;
    anyhow::ensure!(
        accepted.mode != kanto_contracts::runs::AgentRunMode::Plan
            && accepted.connector_delegation.is_none()
            && accepted.chat_id == chat_id
            && accepted.tool_policy_revision.unwrap_or(0) == policy_revision
            && accepted
                .installed_tools
                .iter()
                .any(|captured| captured == binding),
        "Installed tool does not match the exact accepted binding/policy; no effect."
    );
    anyhow::ensure!(
        crate::storage::db::queries::hooks::installed_tool_started(
            database,
            run_id,
            call_id,
            &binding.definition.name
        )
        .await?,
        "Installed effect lacks an open ordinary durable tool-start intent; no invocation."
    );
    if let Some(authority) = crate::tools::dispatch::current_effect_authority() {
        authority().await?;
    }
    match &binding.target {
        Target::Extension { reference, tool } => {
            let result = crate::extensions::settings::ExtensionSettings::new(database.clone())
                .invoke_tool(run_id, chat_id, reference, tool, arguments, policy_revision)
                .await?;
            Ok(ProjectToolResult {
                ok: true,
                output: serde_json::to_string(&result.output)?,
                sources: None,
                project_details: None,
            })
        }
        Target::Mcp { reference, tool } => {
            let result = crate::integrations::mcp::settings::McpSettings::new(
                database.clone(),
                custody,
                stdio,
                data_dir.into(),
            )
            .invoke(run_id, chat_id, reference, tool, arguments, policy_revision)
            .await?;
            Ok(ProjectToolResult {
                ok: result.ok,
                output: result.output,
                sources: None,
                project_details: None,
            })
        }
    }
}
fn wire_name(prefix: &str, key: &str) -> String {
    let digest = Sha256::digest(key.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!("{prefix}_{}", &digest[..56])
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn installation_and_enablement_do_not_advertise_ungranted_tools() {
        let fixture = crate::storage::db::queries::extension_settings::fixture().await;
        let db = &fixture.0;
        let p = crate::identity::Principal::verified("owner".into(), "admin".into());
        let bytes=wat::parse_str(r#"(module (memory (export "memory") 1)
            (func (export "kanto_alloc") (param i32) (result i32) i32.const 1024)
            (func (export "kanto_free") (param i32 i32))
            (func (export "echo") (param i32 i32) (result i64) local.get 0 i64.extend_i32_u i64.const 32 i64.shl local.get 1 i64.extend_i32_u i64.or))"#).unwrap();
        let manifest = kanto_contracts::extensions::ExtensionManifest {
            id: "one".into(),
            name: "One".into(),
            version: "1".into(),
            description: None,
            author: None,
            capabilities: Default::default(),
            wasm: vec![kanto_contracts::extensions::WasmModule {
                id: "main".into(),
                path: "main.wasm".into(),
                abi: "kanto:json-v0".into(),
                permissions: Default::default(),
            }],
            contributes: kanto_contracts::extensions::ExtensionContributions {
                tools: vec![kanto_contracts::extensions::ToolContribution {
                    id: "echo".into(),
                    title: "Echo".into(),
                    description: "Echo JSON".into(),
                    parameters: serde_json::json!({"type":"object"}),
                    module: "main".into(),
                    function: "echo".into(),
                }],
                ..Default::default()
            },
        };
        let owner = crate::extensions::settings::ExtensionSettings::new(db.clone());
        let installed = owner
            .install(
                &p,
                kanto_contracts::extension_settings::InstallExtension {
                    expected_revision: None,
                    bundle: ExtensionBundle::Wasm {
                        manifest,
                        modules: vec![kanto_contracts::extension_settings::ModuleBytes {
                            id: "main".into(),
                            bytes,
                        }],
                    },
                },
            )
            .await
            .unwrap();
        let mut tx = db.write_transaction().await.unwrap();
        assert!(capture(&mut tx, p.user_id(), None, AccessScope::FullAccess)
            .await
            .unwrap()
            .is_empty());
        tx.commit().await.unwrap();
        let enabled = owner
            .configure(
                &p,
                kanto_contracts::extension_settings::ConfigureExtension {
                    reference: installed.reference,
                    enabled: true,
                    granted_tools: vec![],
                    instructions_granted: false,
                },
            )
            .await
            .unwrap();
        let mut tx = db.write_transaction().await.unwrap();
        assert!(capture(&mut tx, p.user_id(), None, AccessScope::FullAccess)
            .await
            .unwrap()
            .is_empty());
        tx.commit().await.unwrap();
        owner
            .configure(
                &p,
                kanto_contracts::extension_settings::ConfigureExtension {
                    reference: enabled.reference,
                    enabled: true,
                    granted_tools: vec!["echo".into()],
                    instructions_granted: false,
                },
            )
            .await
            .unwrap();
        let mut tx = db.write_transaction().await.unwrap();
        assert!(
            capture(&mut tx, p.user_id(), None, AccessScope::WorkspaceWrite)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            capture(&mut tx, p.user_id(), None, AccessScope::FullAccess)
                .await
                .unwrap()
                .len(),
            1
        );
        assert!(capture(&mut tx, "other", None, AccessScope::FullAccess)
            .await
            .unwrap()
            .is_empty());
        tx.commit().await.unwrap();
    }
    #[tokio::test]
    async fn installed_activity_keeps_source_and_operation_through_serialization() {
        for (prefix, source, target) in [
            (
                "mcp",
                "Project server: search",
                Target::Mcp {
                    reference: McpRef {
                        id: "server".into(),
                        revision: 1,
                    },
                    tool: "search".into(),
                },
            ),
            (
                "wasm",
                "Formatter: format",
                Target::Extension {
                    reference: ExtensionRef {
                        id: "formatter".into(),
                        revision: 1,
                    },
                    tool: "format".into(),
                },
            ),
        ] {
            let name = wire_name(prefix, source);
            let binding = BoundInstalledTool {
                definition: ToolDefinition {
                    name: name.clone(),
                    description: "Tool".into(),
                    parameters: serde_json::json!({}),
                },
                policy_key: source.into(),
                target,
                source: source.into(),
                source_description: None,
            };
            let call = kanto_contracts::providers::wire::ToolCall {
                id: "call".into(),
                name,
                arguments: serde_json::json!({}),
            };
            let live = crate::tools::presentation::for_installed(&call, &[binding]).await;
            assert_eq!(live.title, source);
            let reloaded: kanto_contracts::tools::ToolPresentation =
                serde_json::from_str(&serde_json::to_string(&live).unwrap()).unwrap();
            assert_eq!(reloaded.title, source);
        }
    }

    #[test]
    fn wire_names_are_provider_valid_deterministic_and_do_not_use_labels() {
        let a = wire_name("wasm", "extension:one:read");
        assert_eq!(a, wire_name("wasm", "extension:one:read"));
        assert_ne!(a, wire_name("wasm", "extension:two:read"));
        crate::providers::validate_tool_name(&a).unwrap();
        assert!(serde_json::from_str::<BoundInstalledTool>("{}").is_err());
    }
}

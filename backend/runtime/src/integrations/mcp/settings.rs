//! Revisioned MCP settings, protected credentials and shared tool validation for HTTP and stdio.
use super::{streamable_http::Session, DispatchGuard};
pub use crate::storage::db::queries::mcp_settings::RevisionConflict;
use crate::{
    configuration::network::{CapturedHttpClient, NetworkSettings, NetworkTarget},
    credentials::{
        named::{NamedSecrets, SecretEnvironment},
        CredentialCustody,
    },
    identity::Principal,
    storage::db::{
        queries::{credentials::named as authority, mcp_settings as q},
        Database,
    },
};
use kanto_contracts::{
    mcp::{McpResult, McpToolSummary},
    mcp_settings::*,
    network_settings::NetworkScope,
    secrets::SecretConsumerKind,
};

#[derive(Clone)]
pub struct McpSettings {
    database: Database,
    custody: CredentialCustody,
    stdio: std::sync::Arc<super::stdio::Pool>,
    data_dir: std::path::PathBuf,
}
impl McpSettings {
    pub fn new(
        database: Database,
        custody: CredentialCustody,
        stdio: std::sync::Arc<super::stdio::Pool>,
        data_dir: std::path::PathBuf,
    ) -> Self {
        Self {
            database,
            custody,
            stdio,
            data_dir,
        }
    }
    fn changed(tx: &mut crate::storage::db::Transaction<'_>, p: &Principal) {
        use kanto_contracts::events::{AppEvent, ChangeDomain};
        tx.publish(
            p.user_id(),
            AppEvent::DataChanged {
                domain: ChangeDomain::Extensions,
            },
        );
    }

    pub async fn list(&self, p: &Principal, after: Option<&str>) -> anyhow::Result<McpPage> {
        let mut tx = self.database.transaction().await?;
        authority::authorize(&mut tx, p.user_id(), None, true).await?;
        let page = q::list(&mut tx, p.user_id(), after.unwrap_or("")).await?;
        tx.commit().await?;
        Ok(page)
    }
    pub async fn save(&self, p: &Principal, r: SaveMcpServer) -> anyhow::Result<McpServerView> {
        validate(&r.definition)?;
        let mut tx = self.database.write_transaction().await?;
        authority::authorize(&mut tx, p.user_id(), project(&r.definition), true).await?;
        let view = q::save(&mut tx, p.user_id(), &r).await?;
        Self::changed(&mut tx, p);
        tx.commit().await?;
        self.stdio.remove(p.user_id(), &r.definition.id).await;
        Ok(view)
    }
    pub async fn configure(
        &self,
        p: &Principal,
        r: ConfigureMcpServer,
    ) -> anyhow::Result<McpServerView> {
        let mut tx = self.database.write_transaction().await?;
        authority::authorize(&mut tx, p.user_id(), None, true).await?;
        let row = q::load(&mut tx, p.user_id(), &r.reference.id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("MCP missing."))?;
        anyhow::ensure!(
            r.granted_tools.len() <= 256
                && r.granted_tools
                    .iter()
                    .all(|t| row.tools.iter().any(|known| known.name == *t))
                && (r.granted_tools.is_empty() || row.discovery == DiscoveryState::Confirmed),
            "Only confirmed discovered tools can be explicitly granted."
        );
        let view = q::configure(&mut tx, p.user_id(), &r).await?;
        let mcp_count: usize = q::enabled_servers(&mut tx, p.user_id())
            .await?
            .iter()
            .map(|server| server.granted_tools.len())
            .sum();
        let extension_count: usize =
            crate::storage::db::queries::extension_settings::enabled_bundles(&mut tx, p.user_id())
                .await?
                .iter()
                .map(|(_, _, grants)| grants.len())
                .sum();
        anyhow::ensure!(mcp_count + extension_count <= 256, "Installed tools exceed the total limit of 256; reduce grants before enabling this server.");
        Self::changed(&mut tx, p);
        tx.commit().await?;
        if !view.enabled {
            self.stdio.remove(p.user_id(), &r.reference.id).await;
        }
        Ok(view)
    }
    pub async fn remove(&self, p: &Principal, r: McpRef) -> anyhow::Result<()> {
        let mut tx = self.database.write_transaction().await?;
        authority::authorize(&mut tx, p.user_id(), None, true).await?;
        q::remove(&mut tx, p.user_id(), &r).await?;
        Self::changed(&mut tx, p);
        tx.commit().await?;
        self.stdio.remove(p.user_id(), &r.id).await;
        Ok(())
    }
    pub async fn reconcile(&self) -> anyhow::Result<()> {
        q::reconcile(&self.database).await
    }
    pub async fn discovery(&self, p: &Principal, id: &str) -> anyhow::Result<McpDiscoveryView> {
        let mut tx = self.database.transaction().await?;
        authority::authorize(&mut tx, p.user_id(), None, true).await?;
        let view = q::discovery(&mut tx, p.user_id(), id).await?;
        tx.commit().await?;
        Ok(view)
    }
    /// Explicit external metadata effect. Accepted operation ID precedes initialize/discovery.
    pub async fn discover(
        &self,
        caller: &crate::identity::caller::AuthenticatedCaller,
        r: DiscoverMcpTools,
    ) -> anyhow::Result<McpServerView> {
        let p = caller.principal();
        caller.require_resources(&self.database, p.user_id(), &self.custody)?;
        caller.verify().await?;
        anyhow::ensure!(
            crate::policy::settings::safe_id(&r.operation_id),
            "Invalid discovery identity."
        );
        let row = {
            let mut tx = self.database.write_transaction().await?;
            authority::authorize(&mut tx, p.user_id(), None, true).await?;
            let row = q::load(&mut tx, p.user_id(), &r.reference.id)
                .await?
                .ok_or_else(|| anyhow::anyhow!("MCP missing."))?;
            anyhow::ensure!(
                row.reference == r.reference && row.enabled,
                "MCP configuration changed or disabled."
            );
            q::claim_discovery(&mut tx, p.user_id(), &r).await?;
            Self::changed(&mut tx, p);
            tx.commit().await?;
            row
        };
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            self.discover_tools(caller, &row),
        )
        .await;
        let result = result
            .unwrap_or_else(|_| Err(anyhow::anyhow!("MCP discovery timed out; outcome unknown.")));
        let tools = result.as_ref().ok();
        let mut tx = self.database.write_transaction().await?;
        // Settlement records actual unknown even if authority was revoked. Publication still requires authority.
        q::settle_discovery(&mut tx, p.user_id(), &r, tools.map(Vec::as_slice)).await?;
        Self::changed(&mut tx, p);
        // Read the settled operation and its result together, not an unrelated
        // edit that might commit after discovery.
        let view = async {
            let operation = q::discovery(&mut tx, p.user_id(), &r.operation_id).await?;
            anyhow::ensure!(
                operation.reference == r.reference && operation.state == DiscoveryState::Confirmed,
                RevisionConflict
            );
            q::load(&mut tx, p.user_id(), &r.reference.id)
                .await?
                .ok_or_else(|| anyhow::anyhow!(RevisionConflict))
        }
        .await;
        tx.commit().await?;
        let mut tx = self.database.transaction().await?;
        authority::authorize(&mut tx, p.user_id(), None, true).await?;
        tx.commit().await?;
        result?;
        view
    }
    async fn discover_tools(
        &self,
        caller: &crate::identity::caller::AuthenticatedCaller,
        row: &McpServerView,
    ) -> anyhow::Result<Vec<McpToolSummary>> {
        let principal = caller.principal().user_id();
        let capture = self.capture(principal, row).await?;
        let guard = Guard {
            owner: self.clone(),
            principal: principal.to_owned(),
            reference: row.reference.clone(),
            capture: capture.clone(),
            run: None,
            caller: Some(caller.clone()),
            tool: None,
            authority: None,
        };
        let secrets = self.secrets(principal, row).await?;
        let result = async {
            match &row.definition.transport {
                McpTransport::StreamableHttp { endpoint, .. } => {
                    let client = capture
                        .as_ref()
                        .ok_or_else(|| anyhow::anyhow!("MCP HTTP client is missing."))?;
                    let mut session = Session::connect_captured(
                        client,
                        endpoint,
                        secrets
                            .values()
                            .next()
                            .map(|(_, value)| value)
                            .unwrap_or(""),
                        &guard,
                    )
                    .await?;
                    let listed = session.list_tools().await;
                    drop(session);
                    listed
                }
                McpTransport::Stdio { .. } => {
                    let cwd = self
                        .working_directory(principal, project(&row.definition), None)
                        .await?;
                    let session = self
                        .stdio
                        .connect(
                            principal,
                            &row.definition,
                            &cwd,
                            &secrets
                                .values()
                                .map(|(name, value)| (name.to_owned(), value.to_owned()))
                                .collect::<Vec<_>>(),
                            std::sync::Arc::new(guard.clone()),
                        )
                        .await?;
                    session.list_tools(std::sync::Arc::new(guard.clone())).await
                }
            }
        }
        .await;
        let raw = result.map_err(|e| anyhow::anyhow!(secrets.redact_output(&format!("{e:#}"))))?;
        let mut names = std::collections::BTreeSet::new();
        let mut tools = vec![];
        for mut value in raw {
            // Defensive exact-value masking, not a claim to stop malicious exfiltration.
            // Masking decoded strings keeps a secret with quotes or newlines intact.
            secrets.redact_json(&mut value);
            let name = value
                .get("name")
                .and_then(|v| v.as_str())
                .ok_or_else(|| anyhow::anyhow!("MCP tool omitted identity."))?;
            anyhow::ensure!(
                crate::policy::settings::safe_id(name) && names.insert(name.to_owned()),
                "Invalid or duplicate MCP tool."
            );
            let schema = value
                .get("inputSchema")
                .filter(|v| v.is_object())
                .ok_or_else(|| anyhow::anyhow!("MCP tool omitted object schema."))?;
            anyhow::ensure!(
                serde_json::to_vec(&value)?.len() <= 64 * 1024,
                "MCP tool metadata exceeds bound."
            );
            tools.push(McpToolSummary {
                server_id: row.reference.id.clone(),
                name: name.into(),
                description: value
                    .get("description")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .into(),
                input_schema: schema.clone(),
            });
        }
        tools.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(tools)
    }
    /// Existing run dispatcher must persist tool intent first and settle failures/unknown; no public raw-call route.
    pub async fn invoke(
        &self,
        run_id: &str,
        chat_id: i64,
        r: &McpRef,
        tool: &str,
        arguments: serde_json::Value,
        policy_revision: i64,
    ) -> anyhow::Result<McpResult> {
        let (_, request, _, _, _) = crate::runs::service::load_execution(&self.database, run_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Run missing."))?;
        anyhow::ensure!(
            request.mode != kanto_contracts::runs::AgentRunMode::Plan,
            "Planning mode cannot execute MCP tools."
        );
        crate::policy::access::require_bound(&self.database, &request, run_id, chat_id).await?;
        crate::policy::access::require_effect(
            crate::policy::access::captured(&request)?,
            crate::policy::access::Effect::UnconfinedExternal,
        )?;
        let principal = request
            .execution_principal
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("Run authority missing."))?;
        let row = {
            let mut tx = self.database.transaction().await?;
            authority::authorize(
                &mut tx,
                principal,
                request.project_directory_id.as_deref(),
                false,
            )
            .await?;
            let row = q::load(&mut tx, principal, &r.id)
                .await?
                .ok_or_else(|| anyhow::anyhow!("MCP missing."))?;
            tx.commit().await?;
            row
        };
        anyhow::ensure!(
            row.reference == *r
                && row.enabled
                && row.discovery == DiscoveryState::Confirmed
                && row.granted_tools.iter().any(|t| t == tool),
            "MCP changed, disabled or tool not granted."
        );
        if matches!(row.definition.transport, McpTransport::Stdio { .. }) {
            crate::policy::access::require_effect(
                crate::policy::access::captured(&request)?,
                crate::policy::access::Effect::HostCommand,
            )?;
        }
        // A directory-bound server runs only in that directory. Its secrets are scoped
        // to it, so a run from another directory must not start the server.
        if let Some(bound) = project(&row.definition) {
            anyhow::ensure!(
                request.project_directory_id.as_deref() == Some(bound),
                "This MCP server belongs to another project."
            );
            anyhow::ensure!(
                request.worktree.is_none(),
                "A project-bound MCP server cannot run in an isolated worker checkout."
            );
        }
        let capture = self.capture(principal, &row).await?;
        let guard = Guard {
            owner: self.clone(),
            principal: principal.to_owned(),
            reference: r.clone(),
            capture: capture.clone(),
            run: Some((run_id.to_owned(), chat_id)),
            caller: None,
            tool: Some((
                tool.to_owned(),
                policy_revision,
                request.project_directory_id.clone(),
            )),
            authority: crate::tools::dispatch::current_effect_authority(),
        };
        let secrets = self.secrets(principal, &row).await?;
        let effect = async {
            let response = match &row.definition.transport {
                McpTransport::StreamableHttp { endpoint, .. } => {
                    let client = capture
                        .as_ref()
                        .ok_or_else(|| anyhow::anyhow!("MCP HTTP client is missing."))?;
                    let mut session = Session::connect_captured(
                        client,
                        endpoint,
                        secrets
                            .values()
                            .next()
                            .map(|(_, value)| value)
                            .unwrap_or(""),
                        &guard,
                    )
                    .await?;
                    let called = session.call_tool(tool, &arguments).await;
                    drop(session);
                    called?
                }
                McpTransport::Stdio { .. } => {
                    let cwd = self
                        .working_directory(
                            principal,
                            request.project_directory_id.as_deref(),
                            request.worktree.as_ref(),
                        )
                        .await?;
                    let session = self
                        .stdio
                        .connect(
                            principal,
                            &row.definition,
                            &cwd,
                            &secrets
                                .values()
                                .map(|(name, value)| (name.to_owned(), value.to_owned()))
                                .collect::<Vec<_>>(),
                            std::sync::Arc::new(guard.clone()),
                        )
                        .await?;
                    session
                        .call_tool(tool, &arguments, std::sync::Arc::new(guard.clone()))
                        .await?
                }
            };
            anyhow::ensure!(
                response
                    .get("content")
                    .and_then(|v| v.as_array())
                    .is_some_and(|items| items.len() <= 128)
                    && response.get("isError").is_none_or(|v| v.is_boolean()),
                "MCP returned an invalid tool result; outcome unknown."
            );
            // Decoded values first: a secret with quotes or newlines is escaped in JSON.
            let mut response = response;
            secrets.redact_json(&mut response);
            let output = super::stringify_mcp_response(&response);
            let output = secrets.redact_output(&output);
            Ok::<_, anyhow::Error>(McpResult {
                ok: !response
                    .get("isError")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                output,
            })
        };
        tokio::time::timeout(std::time::Duration::from_secs(30), effect)
            .await
            .map_err(|_| anyhow::anyhow!("MCP outcome unknown after timeout; do not replay."))?
            // Model-facing errors. HTTP errors can carry URLs, so only local command output is shown.
            .map_err(|e| {
                if matches!(row.definition.transport, McpTransport::Stdio { .. }) {
                    anyhow::anyhow!(secrets.redact_output(&format!("{e:#}")))
                } else {
                    anyhow::anyhow!("MCP operation failed or outcome unknown.")
                }
            })
    }
    async fn working_directory(
        &self,
        principal: &str,
        project: Option<&str>,
        worktree: Option<&crate::runs::children::worktree::WorkerWorktree>,
    ) -> anyhow::Result<super::stdio::WorkingDirectory> {
        #[cfg(unix)]
        {
            let Some(project) = project else {
                anyhow::ensure!(worktree.is_none(), "Isolated MCP work requires a project.");
                return super::stdio::WorkingDirectory::new(crate::projects::Directory::at(
                    &self.data_dir,
                )?);
            };
            let (path, device, inode) = crate::storage::db::queries::projects::workspace_identity(
                &self.database,
                principal,
                project,
            )
            .await?
            .ok_or_else(|| anyhow::anyhow!("MCP project is not authorized."))?;
            let directory = crate::projects::Directory::open(&path, &device, &inode)?;
            let directory = if let Some(tree) = worktree {
                directory.subdirectory(&tree.path, false)?
            } else {
                directory
            };
            super::stdio::WorkingDirectory::new(directory)
        }
        #[cfg(not(unix))]
        anyhow::bail!("Local MCP projects are unavailable on this platform.")
    }
    async fn capture(
        &self,
        p: &str,
        row: &McpServerView,
    ) -> anyhow::Result<Option<CapturedHttpClient>> {
        if matches!(row.definition.transport, McpTransport::Stdio { .. }) {
            return Ok(None);
        }
        let capture = NetworkSettings::new(self.database.clone(), self.custody.clone())
            .http_client(
                p,
                project(&row.definition),
                &NetworkTarget {
                    consumer: Some(NetworkScope::Mcp(row.reference.id.clone())),
                    ..Default::default()
                },
                now()?,
            )
            .await?;
        // Mandatory network-owner constructor seam: automatic redirects bypass per-POST authority checks.
        anyhow::ensure!(
            capture.refuses_redirects(),
            "MCP needs a verified no-redirect transport; no request was started."
        );
        Ok(Some(capture))
    }
    async fn secrets(&self, p: &str, row: &McpServerView) -> anyhow::Result<SecretEnvironment> {
        let bindings = match &row.definition.transport {
            McpTransport::StreamableHttp { bearer, .. } => bearer
                .iter()
                .map(|reference| ("BEARER_TOKEN".to_owned(), reference.clone()))
                .collect::<Vec<_>>(),
            McpTransport::Stdio { environment, .. } => environment
                .iter()
                .map(|binding| (binding.name.clone(), binding.secret.clone()))
                .collect(),
        };
        Ok(
            NamedSecrets::new(self.database.clone(), self.custody.clone())
                .resolve_environment(
                    p,
                    project(&row.definition),
                    SecretConsumerKind::McpEnvironment,
                    &row.reference.id,
                    &bindings,
                    now()?,
                )
                .await?,
        )
    }
}
#[derive(Clone)]
struct Guard {
    owner: McpSettings,
    principal: String,
    reference: McpRef,
    capture: Option<CapturedHttpClient>,
    run: Option<(String, i64)>,
    caller: Option<crate::identity::caller::AuthenticatedCaller>,
    tool: Option<(String, i64, Option<String>)>,
    authority: Option<crate::projects::effect::LiveAuthority>,
}
impl DispatchGuard for Guard {
    fn before_dispatch(
        &self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = anyhow::Result<()>> + Send + '_>> {
        Box::pin(async move {
            if let Some(caller) = &self.caller {
                caller.verify().await?;
            }
            if let Some((run_id, chat_id)) = &self.run {
                let (_, request, _, _, _) =
                    crate::runs::service::load_execution(&self.owner.database, run_id)
                        .await?
                        .ok_or_else(|| anyhow::anyhow!("Run missing."))?;
                crate::policy::access::require_bound(
                    &self.owner.database,
                    &request,
                    run_id,
                    *chat_id,
                )
                .await?;
                crate::policy::access::require_effect(
                    crate::policy::access::captured(&request)?,
                    if self.capture.is_none() {
                        crate::policy::access::Effect::HostCommand
                    } else {
                        crate::policy::access::Effect::UnconfinedExternal
                    },
                )?;
            }
            let row = {
                let mut tx = self.owner.database.transaction().await?;
                authority::authorize(&mut tx, &self.principal, None, self.run.is_none()).await?;
                let row = q::load(&mut tx, &self.principal, &self.reference.id)
                    .await?
                    .ok_or_else(|| anyhow::anyhow!("MCP missing."))?;
                anyhow::ensure!(
                    row.reference == self.reference && row.enabled,
                    "MCP revoked or changed."
                );
                tx.commit().await?;
                row
            };
            if let Some((tool, revision, project)) = &self.tool {
                anyhow::ensure!(
                    row.discovery == DiscoveryState::Confirmed
                        && row.granted_tools.iter().any(|t| t == tool),
                    "MCP tool revoked or current discovery is unconfirmed."
                );
                crate::policy::settings::ToolPolicies::new(self.owner.database.clone())
                    .require(
                        &self.principal,
                        *revision,
                        &format!("mcp:{}:{}", self.reference.id, tool),
                        &crate::policy::settings::MeasuredEffect {
                            project: project.as_deref(),
                            path: None,
                            program: None,
                            host: None,
                            path_confined: false,
                            program_confined: false,
                            network_confined: false,
                        },
                    )
                    .await?;
            }
            let bindings = match &row.definition.transport {
                McpTransport::StreamableHttp { bearer, .. } => bearer
                    .iter()
                    .map(|r| ("BEARER_TOKEN".to_owned(), r.clone()))
                    .collect::<Vec<_>>(),
                McpTransport::Stdio { environment, .. } => environment
                    .iter()
                    .map(|b| (b.name.clone(), b.secret.clone()))
                    .collect(),
            };
            NamedSecrets::new(self.owner.database.clone(), self.owner.custody.clone())
                .authorize_environment(
                    &self.principal,
                    project(&row.definition),
                    SecretConsumerKind::McpEnvironment,
                    &row.reference.id,
                    &bindings,
                    now()?,
                )
                .await?;
            if let Some(caller) = &self.caller {
                caller.verify().await?;
            }
            if let Some(authority) = &self.authority {
                authority().await?;
            }
            Ok(())
        })
    }
}
fn now() -> anyhow::Result<i64> {
    Ok(i64::try_from(crate::storage::unix_timestamp()?)?)
}
fn project(d: &McpDefinition) -> Option<&str> {
    match &d.transport {
        McpTransport::Stdio { project_id, .. } => {
            (!project_id.is_empty()).then_some(project_id.as_str())
        }
        _ => None,
    }
}
pub fn validate(d: &McpDefinition) -> anyhow::Result<()> {
    anyhow::ensure!(
        crate::policy::settings::safe_id(&d.id)
            && !d.id.contains(':')
            && !d.label.trim().is_empty()
            && d.label.len() <= 256,
        "Invalid MCP identity; server IDs cannot contain colons."
    );
    match &d.transport {
        McpTransport::StreamableHttp { endpoint, bearer } => {
            let url =
                reqwest::Url::parse(endpoint).map_err(|_| anyhow::anyhow!("Invalid MCP URL."))?;
            anyhow::ensure!(
                url.scheme() == "https"
                    && url.host_str().is_some()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.query().is_none()
                    && url.fragment().is_none(),
                "MCP needs HTTPS without embedded credentials/query/fragment."
            );
            if let Some(r) = bearer {
                anyhow::ensure!(
                    crate::policy::settings::safe_id(&r.id) && r.revision > 0,
                    "Invalid MCP secret reference."
                );
            }
        }
        McpTransport::Stdio {
            executable,
            arguments,
            project_id,
            environment,
        } => {
            anyhow::ensure!(
                !executable.is_empty()
                    && executable.len() <= 4096
                    && !executable.contains('\0')
                    && arguments.len() <= 64
                    && arguments
                        .iter()
                        .all(|a| a.len() <= 4096 && !a.contains('\0'))
                    && (project_id.is_empty() || crate::policy::settings::safe_id(project_id))
                    && environment.len() <= 32,
                "Invalid stdio definition."
            );
            anyhow::ensure!(arguments.iter().all(|a|{let a=a.to_ascii_lowercase();!["--token","--api-key","--apikey","--password","--secret","--authorization","bearer ","authorization:","api_key="].iter().any(|key|a.contains(key))}),"Inline credential arguments are unsupported; use exact named environment references.");
            let mut names = std::collections::BTreeSet::new();
            for b in environment {
                anyhow::ensure!(
                    crate::credentials::named::valid_environment_slot(&b.name)
                        && names.insert(&b.name)
                        && crate::policy::settings::safe_id(&b.secret.id)
                        && b.secret.revision > 0,
                    "Invalid environment reference."
                );
            }
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn isolated_stdio_calls_write_only_in_the_accepted_checkout() {
        use std::sync::Arc;
        struct Allowed;
        impl DispatchGuard for Allowed {
            fn before_dispatch(&self) -> futures_util::future::BoxFuture<'_, anyhow::Result<()>> {
                Box::pin(async { Ok(()) })
            }
        }
        let f = crate::storage::db::test_support::Fixture::sqlite().await;
        crate::storage::db::test_support::seed_user(&f.database, "owner").await;
        let project = f.root.join("project");
        let checkout = project.join(".worktree/worker");
        std::fs::create_dir_all(&checkout).unwrap();
        let principal = Principal::verified("owner".into(), "admin".into());
        let registered = crate::projects::Projects::new(f.database.clone())
            .register(&principal, project.to_str().unwrap())
            .await
            .unwrap();
        let pool = Arc::new(super::super::stdio::Pool::default());
        let settings = McpSettings::new(
            f.database.clone(),
            CredentialCustody::open(&f.root, Arc::new(tokio::sync::Mutex::new(()))).unwrap(),
            pool.clone(),
            f.root.clone(),
        );
        let tree = crate::runs::children::worktree::WorkerWorktree {
            path: ".worktree/worker".into(),
            branch: "worker".into(),
            base: "base".into(),
            owner: "run".into(),
        };
        let cwd = settings
            .working_directory("owner", Some(&registered.id), Some(&tree))
            .await
            .unwrap();
        // A pathname replacement after verification must not redirect the spawn.
        let original = project.join(".worktree/original");
        std::fs::rename(&checkout, &original).unwrap();
        std::fs::create_dir(&checkout).unwrap();
        let script = f.root.join("writer.py");
        std::fs::write(
            &script,
            r#"import sys,json,pathlib
for line in sys.stdin:
 r=json.loads(line)
 if 'id' not in r: continue
 if r['method']=='initialize': result={'protocolVersion':'2025-03-26'}
 else:
  pathlib.Path('written.txt').write_text('worker only')
  result={'content':[]}
 print(json.dumps({'jsonrpc':'2.0','id':r['id'],'result':result}),flush=True)
"#,
        )
        .unwrap();
        let definition = McpDefinition {
            id: "writer".into(),
            label: "Writer".into(),
            transport: McpTransport::Stdio {
                executable: "python3".into(),
                arguments: vec![script.display().to_string()],
                project_id: String::new(),
                environment: vec![],
            },
        };
        let session = pool
            .connect("owner", &definition, &cwd, &[], Arc::new(Allowed))
            .await
            .unwrap();
        session
            .call_tool("write", &serde_json::json!({}), Arc::new(Allowed))
            .await
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(original.join("written.txt")).unwrap(),
            "worker only"
        );
        assert!(!project.join("written.txt").exists());
        assert!(!checkout.join("written.txt").exists());
        let mut invalid = tree;
        invalid.path = "../outside".into();
        assert!(settings
            .working_directory("owner", Some(&registered.id), Some(&invalid))
            .await
            .is_err());
        pool.shutdown().await;
    }

    #[test]
    fn ambiguous_server_component_is_rejected_before_it_can_break_admission() {
        let mut definition = McpDefinition {
            id: "a:b".into(),
            label: "MCP".into(),
            transport: McpTransport::StreamableHttp {
                endpoint: "https://example.test/mcp".into(),
                bearer: None,
            },
        };
        assert!(validate(&definition)
            .unwrap_err()
            .to_string()
            .contains("colons"));
        definition.id = "a".into();
        assert!(validate(&definition).is_ok());
    }

    #[test]
    fn inline_secrets_stdio_credential_arguments_and_tls_downgrade_are_rejected() {
        for endpoint in [
            "http://example.test/mcp",
            "https://user:secret@example.test/mcp",
            "https://example.test/mcp?token=secret",
        ] {
            assert!(validate(&McpDefinition {
                id: "m".into(),
                label: "MCP".into(),
                transport: McpTransport::StreamableHttp {
                    endpoint: endpoint.into(),
                    bearer: None
                }
            })
            .is_err());
        }
        assert!(validate(&McpDefinition {
            id: "m".into(),
            label: "MCP".into(),
            transport: McpTransport::Stdio {
                executable: "mcp-server".into(),
                arguments: vec!["--token=not-a-reference".into()],
                project_id: "project".into(),
                environment: vec![]
            }
        })
        .is_err());
    }
}

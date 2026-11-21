//! Scoped native MCP, not an agent loop. Its own capability, separate from the registry key;
//! declarations, policy, shared limits, physical effects and hook gates remain
//! the existing Kanto tool owners. Root only; no implicit child persona/grant.
use super::*;
use crate::storage::db::queries::runs::engine_mcp as queries;
use crate::tools::invocation;
use kanto_contracts::{
    providers::wire::{ToolCall, ToolDefinition},
    runs::ToolOutcome,
};
use serde_json::{json, Value};
use std::sync::{atomic::AtomicUsize, OnceLock};
pub const MCP_PROTOCOL_VERSION: &str = "2025-11-25";
#[derive(Default)]
enum Phase {
    #[default]
    Fresh,
    Initialized,
    Ready,
}
#[derive(Default)]
struct Client {
    phase: Phase,
    ids: std::collections::BTreeSet<String>,
}
struct RequestId {
    tools: Arc<Tools>,
    id: String,
}
impl Drop for RequestId {
    fn drop(&mut self) {
        if let Ok(mut client) = self.tools.client.lock() {
            client.ids.remove(&self.id);
        }
    }
}
pub(super) struct Tools {
    token: String,
    session: String,
    declared: Arc<Vec<ToolDefinition>>,
    catalog: Arc<Vec<ToolDefinition>>,
    exposed: Vec<ToolDefinition>,
    /// Names a call may use. A provider session also accepts a deferred tool by
    /// name, as the native loop does, except in Only mode, where only exec is callable.
    callable: std::collections::BTreeSet<String>,
    session_surface: bool,
    todos_written: AtomicBool,
    client: Mutex<Client>,
    closed: AtomicBool,
    pending: AtomicUsize,
    unconfirmed: AtomicBool,
    changed: tokio::sync::Notify,
    /// Calls that may not overlap (ask_user, lsp rename) take it exclusively; the
    /// others share it. Natively the same calls run one at a time.
    schedule: tokio::sync::RwLock<()>,
    script_calls: AtomicUsize,
    project: Arc<OnceLock<(String, Arc<crate::projects::Directory>)>>,
    hooks: Option<crate::hooks::native::NativeHooks>,
    #[cfg(test)]
    probe: OnceLock<Arc<Probe>>,
}
impl Tools {
    pub(super) fn selected_project(&self) -> Option<&str> {
        self.project.get().map(|(id, _)| id.as_str())
    }
}
/// Original supervisor owns this lease and joins pending physical/tool receipt
/// owners before finishing publication or settling its canonical attempt.
pub(crate) struct ToolLease {
    scope: Arc<Scope>,
    tools: Arc<Tools>,
}
impl Lease {
    pub(crate) async fn enable_tools(&mut self) -> Result<ToolLease> {
        self.enable_surface(false).await
    }
    pub(crate) async fn enable_session_tools(&mut self) -> Result<ToolLease> {
        ensure!(
            self.scope.engine == PluginEngine::ProviderSession,
            "Provider MCP role differs from its retained lease."
        );
        self.enable_surface(true).await
    }
    async fn enable_surface(&mut self, session_surface: bool) -> Result<ToolLease> {
        self.scope.verify().await?;
        ensure!(
            self.scope.tools.get().is_none(),
            "Native MCP tool binding cannot be replaced."
        );
        let resources = &self.scope.resources;
        let request = &self.scope.request;
        let hooks = crate::hooks::native::captured(
            &resources.store.database,
            &resources.handles,
            request,
            &self.scope.run,
        )
        .await?;
        let tool_set = crate::tools::registry::declared_tools(
            &resources.store.database,
            &resources.credentials,
            &resources.handles.provider_operations,
            request,
        )
        .await?;
        // A provider session's list is fixed when it opens. It is the list a native
        // turn sends first: the direct tools plus the deferred tools this chat has
        // already loaded. The rest stay behind tool_search and are reached from exec.
        let mut listed: std::collections::BTreeSet<String> = tool_set
            .direct
            .iter()
            .map(|tool| tool.name.clone())
            .collect();
        if session_surface && request.chat_id() > 0 && !tool_set.deferred.is_empty() {
            let loaded = crate::storage::db::queries::conversations::chat_tools::loaded_tools(
                &resources.store.database,
                request.chat_id(),
            )
            .await?;
            listed.extend(
                tool_set
                    .deferred
                    .iter()
                    .filter(|tool| loaded.contains(&tool.name))
                    .map(|tool| tool.name.clone()),
            );
        }
        let mut declared = tool_set.all();
        // An engine gets every tool at once: it has no tool_search of its own,
        // and its list is fixed, so the job controls are always included.
        let jobs = crate::tools::registry::job_tools(request);
        listed.extend(jobs.iter().map(|tool| tool.name.clone()));
        declared.extend(jobs);
        // The person answers a question in the chat, as for a native run.
        if (session_surface || crate::policy::access::permits_agent_tool(request, "ask_user"))
            && crate::storage::db::queries::runs::questions::eligible(
                &resources.store.database,
                &self.scope.run,
            )
            .await?
        {
            if crate::policy::access::permits_agent_tool(request, "ask_user") {
                declared.push(crate::tools::ask_user::definition());
                listed.insert("ask_user".into());
            }
            if session_surface && crate::policy::access::permits_agent_tool(request, "show") {
                declared.push(crate::tools::show::definition());
                listed.insert("show".into());
            }
        }
        let (_, _, parent, _, depth) =
            crate::runs::service::load_execution(&resources.store.database, &self.scope.run)
                .await?
                .context("Original MCP run unavailable.")?;
        if session_surface {
            // Match the common loop's depth/persona eligibility. SDK delegation
            // itself is disabled; ordinary Kanto worker tools remain governed.
            if depth >= crate::runs::children::MAX_SUBAGENT_DEPTH {
                declared.retain(|t| !matches!(t.name.as_str(), "ask_memory" | "tell_memory"));
            }
            if parent.is_some() || depth > 0 {
                declared.retain(|t| !matches!(t.name.as_str(), "ask_user" | "show"));
            }
            crate::providers::session::tools::validate_catalog(&declared)?;
        }
        let offered: Vec<ToolDefinition> = if session_surface {
            declared
                .iter()
                .filter(|tool| listed.contains(&tool.name))
                .cloned()
                .collect()
        } else {
            declared.clone()
        };
        // Codemode shares the native dispatcher and its aggregate call counter. It
        // changes only the list the model sees, never the tools a script may call.
        // Only mode lists exactly exec; the other modes add it to the list. exec is
        // never a declared JavaScript function, because it is a reserved name.
        let exposed = crate::tools::codemode::expose(request, offered);
        // Scripts and tool_search read the whole captured catalog, never the list.
        let catalog = Arc::new(declared.clone());
        let only = crate::tools::codemode::scripting(request)
            == kanto_contracts::configuration::Codemode::Only;
        let mut callable: std::collections::BTreeSet<String> =
            exposed.iter().map(|tool| tool.name.clone()).collect();
        if session_surface && !only {
            callable.extend(declared.iter().map(|tool| tool.name.clone()));
        }
        super::super::plugin::tools(&exposed)?;
        let project = crate::projects::lease::captured_slot()?;
        ensure!(
            project.get().map(|(id, _)| id.as_str()) == request.project_directory_id(),
            "Native MCP differs from the original project scope."
        );
        self.scope.verify().await?;
        use rand::Rng;
        let mut random = [0_u8; 32];
        rand::rng().fill_bytes(&mut random);
        let tools = Arc::new(Tools {
            token: data_encoding::HEXLOWER.encode(&random),
            session: uuid::Uuid::new_v4().simple().to_string(),
            declared: Arc::new(declared),
            catalog,
            exposed,
            callable,
            session_surface,
            todos_written: AtomicBool::new(false),
            client: Default::default(),
            closed: AtomicBool::new(false),
            pending: AtomicUsize::new(0),
            unconfirmed: AtomicBool::new(false),
            changed: Default::default(),
            schedule: Default::default(),
            script_calls: AtomicUsize::new(0),
            project,
            hooks,
            #[cfg(test)]
            probe: OnceLock::new(),
        });
        ensure!(
            self.scope.tools.set(tools.clone()).is_ok(),
            "Original MCP tool binding already exists."
        );
        Ok(ToolLease {
            scope: self.scope.clone(),
            tools,
        })
    }
}
impl ToolLease {
    pub(crate) fn captured_tools(&self) -> &[ToolDefinition] {
        &self.tools.catalog
    }
    /// The bare names this route lists to the provider, in list order.
    pub(crate) fn offered_names(&self) -> Vec<String> {
        self.tools
            .exposed
            .iter()
            .map(|tool| tool.name.clone())
            .collect()
    }
    pub(crate) fn todos_written(&self) -> bool {
        self.tools.todos_written.load(Ordering::Acquire)
    }
    pub(crate) async fn drained(&self) -> Result<()> {
        loop {
            let changed = self.tools.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            if self.tools.pending.load(Ordering::Acquire) == 0 {
                ensure!(
                    !self.tools.unconfirmed.load(Ordering::Acquire),
                    "MCP result delivery remains unconfirmed."
                );
                return Ok(());
            }
            changed.await;
        }
    }
    pub(crate) fn token(&self) -> &str {
        &self.tools.token
    }
    fn close(&self) {
        // SAME short gate as call ownership registration. No await/IO here.
        let client = self
            .tools
            .client
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.tools.closed.store(true, Ordering::Release);
        drop(client);
        self.scope.changed.notify_waiters();
    }
    pub(crate) async fn finish(self) -> Result<()> {
        self.close();
        loop {
            // Retire questions through their durable owner, including a call
            // that was already registered but had not inserted its question.
            crate::storage::db::queries::runs::questions::cancel_run(
                &self.scope.resources.store.database,
                &self.scope.run,
            )
            .await?;
            let changed = self.tools.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            if self.tools.pending.load(Ordering::Acquire) == 0 {
                ensure!(!self.tools.unconfirmed.load(Ordering::Acquire),"Original MCP tool receipt/delivery is unconfirmed; native owner cannot assert clean settlement.");
                return Ok(());
            }
            tokio::select! {
                _ = changed => {},
                _ = tokio::time::sleep(std::time::Duration::from_millis(100)) => {},
            }
        }
    }
}
impl Drop for ToolLease {
    fn drop(&mut self) {
        self.close();
    }
}
impl Registry {
    /// Observation/login tokens cannot substitute. ONE original scope registry,
    /// no second runtime store or additional capability issuance endpoint.
    pub async fn authorize_mcp(
        &self,
        resources: &RuntimeResources,
        token: &str,
    ) -> Result<McpRequestProof> {
        ensure!(
            token.len() == 64
                && token
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')),
            "Invalid MCP capability."
        );
        use subtle::ConstantTimeEq;
        let candidate = {
            let registry = self
                .0
                .lock()
                .map_err(|_| anyhow::anyhow!("Plugin registry ownership poisoned."))?;
            registry
                .values()
                .filter_map(Weak::upgrade)
                .find_map(|scope| {
                    let tools = scope.tools.get()?.clone();
                    bool::from(tools.token.as_bytes().ct_eq(token.as_bytes()))
                        .then_some((scope, tools))
                })
        };
        let (scope, tools) =
            candidate.ok_or_else(|| anyhow::anyhow!("Original MCP capability unavailable."))?;
        ensure!(
            Arc::ptr_eq(&self.0, &resources.handles.engine_plugins.0)
                && scope.actor.runtime_matches(resources),
            "MCP belongs to another runtime."
        );
        let proof = McpRequestProof { scope, tools };
        proof.verify().await?;
        Ok(proof)
    }
}
#[derive(Clone)]
pub struct McpRequestProof {
    scope: Arc<Scope>,
    tools: Arc<Tools>,
}
/// API framing only. None means a successfully accepted notification (202),
/// not tool completion, authority or engine settlement.
pub struct McpResponse {
    pub payload: Option<Value>,
    pub session_id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rpc {
    jsonrpc: String,
    #[serde(default)]
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Call {
    name: String,
    #[serde(default = "arguments")]
    arguments: Value,
    #[serde(default, rename = "_meta")]
    _meta: Option<Value>,
}
fn arguments() -> Value {
    json!({})
}
impl McpRequestProof {
    async fn verify(&self) -> Result<()> {
        ensure!(
            !self.tools.closed.load(Ordering::Acquire),
            "Original MCP input closed."
        );
        self.scope.verify().await?;
        ensure!(
            !self.tools.closed.load(Ordering::Acquire),
            "Original MCP input closed."
        );
        Ok(())
    }
    pub async fn wait_for_close(&self) {
        loop {
            let changed = self.scope.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            if self.tools.closed.load(Ordering::Acquire)
                || self.scope.closed.load(Ordering::Acquire)
                || self.scope.input_closed.load(Ordering::Acquire)
                || self.scope.resources.handles.lifecycle.is_stopping()
            {
                return;
            }
            tokio::select! {_=changed=>{},_=self.scope.resources.handles.lifecycle.wait_for_stop()=>return}
        }
    }
    /// Framing preflight only: inspect the SAME original client phase/session
    /// before HTTP body intake, without advancing phase or claiming an RPC ID.
    /// receive() independently rechecks after the body/other waiters can change it.
    pub fn require_session_header(&self, session: Option<&str>) -> Result<()> {
        self.verify_claim_open()?;
        let client = self
            .tools
            .client
            .lock()
            .map_err(|_| anyhow::anyhow!("MCP client ownership poisoned."))?;
        ensure!(
            if matches!(client.phase, Phase::Fresh) {
                session.is_none()
            } else {
                session == Some(self.tools.session.as_str())
            },
            "MCP session differs from its original owner."
        );
        Ok(())
    }

    /// Called only after transport authentication, bounded body decode, version
    /// and original MCP session header checks. No automatic resume/replay.
    pub async fn receive(&self, bytes: &[u8], session: Option<&str>) -> Result<McpResponse> {
        ensure!(
            bytes.len() < MCP_BODY_LIMIT,
            "Native MCP frame exceeds its bound."
        );
        self.verify().await?;
        let rpc: Rpc = serde_json::from_slice(bytes)
            .map_err(|_| anyhow::anyhow!("Invalid MCP JSON-RPC frame."))?;
        ensure!(rpc.jsonrpc == "2.0", "Unsupported MCP RPC version.");
        id(&rpc.method)?;
        if let Some(id) = &rpc.id {
            super::super::rpc_id(id)?;
        }
        {
            let mut client = self
                .tools
                .client
                .lock()
                .map_err(|_| anyhow::anyhow!("MCP client ownership poisoned."))?;
            if rpc.method == "initialize" {
                ensure!(
                    session.is_none()
                        && rpc.id.is_some()
                        && matches!(client.phase, Phase::Fresh)
                        && rpc
                            .params
                            .get("protocolVersion")
                            .and_then(Value::as_str)
                            .is_some(),
                    "Original MCP initialization cannot be replayed or rebound."
                );
                client.phase = Phase::Initialized;
            } else {
                ensure!(
                    session == Some(self.tools.session.as_str()),
                    "MCP session differs from its original owner."
                );
                if rpc.method == "notifications/initialized" {
                    ensure!(
                        rpc.id.is_none() && matches!(client.phase, Phase::Initialized),
                        "MCP initialization notification differs or was already consumed."
                    );
                    client.phase = Phase::Ready;
                } else {
                    ensure!(
                        matches!(client.phase, Phase::Ready),
                        "MCP is not initialized."
                    );
                }
            }
            if let Some(id) = &rpc.id {
                ensure!(
                    client.ids.len() < COUNT_LIMIT && client.ids.insert(serde_json::to_string(id)?),
                    "MCP request identity already claimed or ledger full; no replay."
                );
            }
        }
        // Only concurrent requests occupy this set. Durable tool-call claims
        // independently reject replay after the HTTP request completes.
        let request = rpc.id.as_ref().map(|id| {
            Arc::new(RequestId {
                tools: self.tools.clone(),
                id: serde_json::to_string(id).expect("validated JSON-RPC ID"),
            })
        });
        let Some(rpc_id) = rpc.id else {
            ensure!(
                rpc.method == "notifications/initialized",
                "Unsupported MCP notification."
            );
            return Ok(McpResponse {
                payload: None,
                session_id: self.tools.session.clone(),
            });
        };
        let result = match rpc.method.as_str() {
            "initialize" => {
                json!({"protocolVersion":MCP_PROTOCOL_VERSION,"capabilities":{"tools":{}},
                "serverInfo":{"name":"kanto","version":env!("CARGO_PKG_VERSION")}})
            }
            "ping" => json!({}),
            "tools/list" => super::super::plugin::tools(&self.tools.exposed)?,
            "tools/call" => {
                let params: Call = serde_json::from_value(rpc.params)
                    .map_err(|_| anyhow::anyhow!("Invalid native MCP tool arguments."))?;
                ensure!(
                    params.arguments.is_object() && self.tools.callable.contains(&params.name),
                    "Tool not declared for this original MCP role."
                );
                let call = ToolCall {
                    id: uuid::Uuid::new_v4().simple().to_string(),
                    name: params.name,
                    arguments: params.arguments,
                };
                let request_id = serde_json::to_string(&rpc_id)?;
                let task = {
                    let client = self
                        .tools
                        .client
                        .lock()
                        .map_err(|_| anyhow::anyhow!("MCP client ownership poisoned."))?;
                    ensure!(
                        !self.tools.closed.load(Ordering::Acquire),
                        "Original MCP input closed before ownership registration."
                    );
                    // Register BEFORE presentation/writer/commit, under the SAME
                    // close gate. The HTTP waiter never owns claim or execution.
                    let pending = Arc::new(Pending::new(self.tools.clone()));
                    let proof = self.clone();
                    let run = self.scope.run.clone();
                    let request = request.clone();
                    let task = self.scope.resources.handles.lifecycle.spawn(
                        crate::resources::OwnedWork::Effect,
                        Some(run),
                        async move {
                            let _request = request;
                            proof.accept_and_execute(request_id, call, pending).await
                        },
                    );
                    #[cfg(test)]
                    if let (Some(probe), Some(task)) = (self.tools.probe.get(), task.as_ref()) {
                        *probe.owner.lock().expect("fixture owner handle") =
                            Some(task.abort_handle());
                    }
                    drop(client);
                    task.ok_or_else(||anyhow::anyhow!("Original runtime stopped before MCP ownership registered; no call was accepted."))?
                };
                task.await.map_err(|_| {
                    anyhow::anyhow!("Original MCP tool owner did not join; outcome unconfirmed.")
                })??
            }
            _ => {
                return Ok(McpResponse {
                    payload: Some(
                        json!({"jsonrpc":"2.0","id":rpc_id,"error":{"code":-32601,"message":"Unsupported scoped MCP method."}}),
                    ),
                    session_id: self.tools.session.clone(),
                })
            }
        };
        Ok(McpResponse {
            payload: Some(json!({"jsonrpc":"2.0","id":rpc_id,"result":result})),
            session_id: self.tools.session.clone(),
        })
    }
    async fn accept_and_execute(
        &self,
        request_id: String,
        call: ToolCall,
        pending: Arc<Pending>,
    ) -> Result<Value> {
        #[cfg(test)]
        self.checkpoint(Stage::Registered).await;
        // Held until the call has executed and settled, so a waiting ask_user or
        // rename keeps every other call of this run out, as the native loop does.
        let _shared;
        let _exclusive;
        if crate::policy::access::parallel_safe(&call) {
            _shared = self.tools.schedule.read().await;
        } else {
            _exclusive = self.tools.schedule.write().await;
        }
        let presentation =
            crate::tools::presentation::for_request(&call, &self.scope.request).await;
        let mut tx = self
            .scope
            .resources
            .store
            .database
            .write_transaction()
            .await?;
        self.scope.verify_received_in(&mut tx).await?;
        self.verify_claim_open()?;
        self.scope.actor.verify_in_transaction(&mut tx).await?;
        ensure!(
            crate::storage::db::queries::runs::observation::scoped_state_in(
                &mut tx,
                self.scope.actor.principal(),
                &self.scope.run
            )
            .await?
            .as_deref()
                == Some("running"),
            "Original MCP attempt is no longer Running."
        );
        queries::accept_in(&mut tx, &self.scope.run, &request_id, &call, &presentation).await?;
        crate::runs::lifecycle::update_mcp_phase_in(&mut tx, &self.scope.run).await?;
        self.scope.actor.verify_in_transaction(&mut tx).await?;
        self.scope
            .owner
            .verify_run(&self.scope.resources.data_dir, &self.scope.run)?;
        #[cfg(test)]
        self.checkpoint(Stage::BeforeCommit).await;
        self.verify_claim_open()?;
        // Cancellation/commit error after this point cannot assert rollback or
        // unsent/refund. The retained owner is unconfirmed until receipt commit.
        pending.confirmed.store(false, Ordering::Release);
        tx.commit().await?;
        #[cfg(test)]
        self.checkpoint(Stage::Committed).await;
        self.execute(call, presentation, pending).await
    }
    fn verify_claim_open(&self) -> Result<()> {
        ensure!(
            !self.tools.closed.load(Ordering::Acquire)
                && !self.scope.input_closed.load(Ordering::Acquire)
                && !self.scope.resources.handles.lifecycle.is_stopping(),
            "Original MCP input closed before claim."
        );
        Ok(())
    }
    async fn execute(
        &self,
        call: ToolCall,
        mut presentation: kanto_contracts::tools::ToolPresentation,
        pending: Arc<Pending>,
    ) -> Result<Value> {
        // Install custody BEFORE constructing gates: detached pre-tool hooks
        // must inherit this SAME call/RunOwner, not just the tool dispatcher.
        let gate: crate::projects::effect::LiveAuthority = Arc::new({
            let proof = self.clone();
            let custody = pending.clone();
            move || {
                let proof = proof.clone();
                let custody = custody.clone();
                Box::pin(async move {
                    let _custody = custody;
                    proof.verify().await
                })
            }
        });
        crate::tools::dispatch::scope_effect(gate, async {
            self.verify().await?;
            // Dispatch retains the ORIGINAL admitted request and native hook capture,
            // just like the native loop. Auto's retained slot narrows project checks;
            // effective_request is only the canonical authority-hash comparison.
            let resources = &self.scope.resources;
            let request = &self.scope.request;
            let run = &self.scope.run;
            let (_, _, _, _, depth) =
                crate::runs::service::load_execution(&resources.store.database, run)
                    .await?
                    .context("Original MCP run unavailable.")?;
            let hooks = self.tools.hooks.clone();
            let started = std::time::Instant::now();
            let project_effect = invocation::is_project_effect(&call);
            let permit = invocation::before_tool_permit(hooks.as_ref(), run, &call).await;
            let (permit, denied) = match permit {
                Ok(permit) => (permit, None),
                Err(error) if error.is::<crate::hooks::native::HookDenied>() => {
                    (None, Some(crate::tools::presentation::failed(error.to_string())))
                }
                Err(error) => return Err(error),
            };
            // Workers this call starts register their own engine routes under
            // this run's caller, or under the dispatcher when the run has none.
            let dispatched =
                self.scope.actor.caller().is_none() && request.connector_delegation.is_none();
            let site = invocation::ToolSite {
                database: &resources.store.database,
                data_dir: &resources.data_dir,
                credential_store: &resources.credential_store,
                credentials: &resources.credentials,
                handles: &resources.handles,
                request,
                run_id: run.as_str(),
                depth,
                script_calls: &self.tools.script_calls,
                declared: &self.tools.declared,
                web_fetch_addresses: crate::tools::web_fetch::public_only,
                tool_run: invocation::ToolRun {
                    model_turn: None,
                    caller: self.scope.actor.caller().cloned(),
                    dispatched,
                },
            };
            let result = if let Some(denied) = denied {
                crate::execution::ToolCompletion::Settled(denied)
            } else { crate::projects::lease::scope_run_owner(
                Some(self.scope.owner.clone()),
                crate::projects::lease::scope_retained(
                    self.tools.project.clone(),
                    crate::hooks::native::scope(
                        hooks.clone(),
                        async {
                            if self.tools.session_surface {
                                crate::tools::search::scope_captured(self.tools.catalog.clone(), invocation::run_settled(&site, &call, permit)).await
                            } else { invocation::run_settled(&site, &call, permit).await }
                        },
                    ),
                ),
            )
            .await? };
            let (result, outcome) = match result {
                crate::execution::ToolCompletion::Settled(result) => {
                    let outcome = invocation::outcome(request, &call, &result);
                    (result, outcome)
                }
                crate::execution::ToolCompletion::Cancelled => (
                    crate::tools::presentation::failed(
                        "Original read cancelled; no tool result confirmed.",
                    ),
                    ToolOutcome::Unknown,
                ),
            };
            ensure!(
                result.output.len() <= BUFFER_LIMIT,
                "Tool result exceeds protected canonical bound; outcome unconfirmed."
            );
            if call.name == "todo_write" && result.ok {
                self.tools.todos_written.store(true, Ordering::Release);
            }
            let duration = invocation::elapsed_ms(started);
            invocation::finish_presentation(
                &resources.store.database,
                &resources.credentials,
                request,
                run,
                &call,
                &mut presentation,
                &result,
                duration,
            )
            .await?;
            let mut tx = resources.store.database.write_transaction().await?;
            self.scope.verify_owned_result_in(&mut tx).await?;
            queries::settle_in(
                &mut tx,
                run,
                request.chat_id(),
                &call,
                &result,
                &presentation,
                outcome,
                Some(duration),
            )
            .await?;
            crate::runs::lifecycle::update_mcp_phase_in(&mut tx, run).await?;
            self.scope.verify_owned_result_in(&mut tx).await?;
            tx.commit().await?;
            #[cfg(test)]
            self.checkpoint(Stage::Settled).await;
            if !project_effect {
                if let Some(hooks) = hooks.as_ref().filter(|hooks| {
                    hooks.observes_event(kanto_contracts::hooks::HookEventKind::AfterTool)
                }) {
                    // Recheck original continuation eligibility before claiming
                    // any after-hook. Detached effects ALSO recheck at begin.
                    // Neither refusal nor warning rewrites the committed tool.
                    if let Err(error) = Box::pin(async {
                        self.verify().await?;
                        hooks
                            .observe(crate::hooks::native::after_tool_event(run, &call, outcome))
                            .await
                    })
                    .await
                    {
                        tracing::warn!(%error, "MCP AfterTool observation failed; committed tool result is unchanged.");
                    }
                }
            }
            let output = crate::tools::presentation::inference_output(&call, &result);
            let mut response = json!({"content":[{"type":"text","text":output}],"isError":!result.ok});
            if serde_json::to_vec(&response)?.len() >= super::RPC_FRAME_LIMIT - 1024 {
                let head: String = output.chars().take(8000).collect();
                let tail: String = output.chars().rev().take(8000).collect::<Vec<_>>().into_iter().rev().collect();
                response = json!({"content":[{"type":"text","text":format!("{head}\n... Output shortened for transport. Full result is stored in chat history for tool call {}. ...\n{tail}", call.id)}],"isError":!result.ok});
            }
            let response = pending.confirm_response(response)?;
            self.scope.actor.verify().await?;
            crate::runs::service::require_current_authority(&resources.store.database, run).await?;
            Ok(response)
        })
        .await
    }
}
// ONE call owner, shared only with its actual physical effect captures.
// Before commit starts, refusal/rollback is known; after it starts, only a
// committed canonical result confirms custody. Final physical drop retires it.
struct Pending {
    tools: Arc<Tools>,
    confirmed: AtomicBool,
}
impl Pending {
    fn new(tools: Arc<Tools>) -> Self {
        tools.pending.fetch_add(1, Ordering::AcqRel);
        Self {
            tools,
            confirmed: AtomicBool::new(true),
        }
    }
    // The canonical result is complete; the model-facing projection must fit.
    fn confirm_response(&self, response: Value) -> Result<Value> {
        ensure!(serde_json::to_vec(&response)?.len()<super::RPC_FRAME_LIMIT-1024,"Native MCP result exceeds transport bound; canonical result is retained, do not replay.");
        self.confirmed.store(true, Ordering::Release);
        Ok(response)
    }
}
impl Drop for Pending {
    fn drop(&mut self) {
        if !self.confirmed.load(Ordering::Acquire) {
            self.tools.unconfirmed.store(true, Ordering::Release);
        }
        self.tools.pending.fetch_sub(1, Ordering::AcqRel);
        self.tools.changed.notify_waiters();
    }
}
#[cfg(test)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Registered,
    BeforeCommit,
    Committed,
    Settled,
}
#[cfg(test)]
struct Probe {
    stage: Stage,
    reached: tokio::sync::Notify,
    release: tokio::sync::Semaphore,
    owner: std::sync::Mutex<Option<tokio::task::AbortHandle>>,
}
#[cfg(test)]
impl Probe {
    fn new(stage: Stage) -> Arc<Self> {
        Arc::new(Self {
            stage,
            reached: Default::default(),
            release: tokio::sync::Semaphore::new(0),
            owner: Default::default(),
        })
    }
    fn abort_owner(&self) {
        self.owner
            .lock()
            .expect("fixture owner handle")
            .as_ref()
            .expect("registered MCP owner")
            .abort();
    }
    async fn reached(&self) {
        self.reached.notified().await;
    }
    fn release(&self) {
        self.release.add_permits(1);
    }
}
#[cfg(test)]
impl McpRequestProof {
    async fn checkpoint(&self, stage: Stage) {
        if let Some(probe) = self.tools.probe.get().filter(|probe| probe.stage == stage) {
            probe.reached.notify_one();
            probe
                .release
                .acquire()
                .await
                .expect("fixture probe open")
                .forget();
        }
    }
}
#[cfg(test)]
mod tests;

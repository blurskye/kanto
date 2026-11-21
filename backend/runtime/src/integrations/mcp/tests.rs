//! Real stdio peers and the native agent loop against a disposable scripted provider.
use super::settings::McpSettings;
use crate::{
    identity::caller::AuthenticatedCaller,
    resources::RuntimeResources,
    runs::{coordinator, lifecycle},
    storage::db::test_support::{self, Fixture},
};
use kanto_contracts::{
    mcp_settings::*,
    providers::accounts::ConnectProviderAccountRequest,
    runs::{access::AccessScope, AgentChatIntent, AgentRunMode},
    secrets::*,
};
use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

// Shared fixture; this module uses only its resource and consent helpers.
#[allow(dead_code)]
#[path = "../../tools/project/effect_tests/accepted_fixture.rs"]
mod accepted_fixture;

struct Harness {
    fixture: Fixture,
    resources: RuntimeResources,
    caller: AuthenticatedCaller,
    settings: McpSettings,
    view: McpServerView,
    requests: Arc<Mutex<Vec<Value>>>,
    peer: tokio::task::JoinHandle<()>,
}
impl Harness {
    async fn new(secret: bool) -> Self {
        let fixture = Fixture::sqlite().await;
        test_support::seed_user(&fixture.database, "owner").await;
        let (resources, caller) = accepted_fixture::resources(&fixture).await;
        // These fixtures call MCP tools directly; the default codemode is Only, so pin Off.
        let mut configuration =
            crate::configuration::service::load(&fixture.database, caller.principal())
                .await
                .unwrap();
        configuration.preferences.codemode = kanto_contracts::configuration::Codemode::Off;
        crate::configuration::service::save_verified(&resources, &caller, configuration)
            .await
            .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let peer = tokio::spawn(provider(listener, requests.clone()));
        crate::providers::accounts::service::connect_account(
            &fixture.database,
            &resources.credentials,
            "owner",
            &ConnectProviderAccountRequest {
                region: String::new(),
                method: String::new(),
                operation_id: "mcp-connect".into(),
                expected_revision: None,
                id: "mcp-account".into(),
                provider_id: "custom".into(),
                label: "MCP fixture".into(),
                credential:
                    json!({"api_key":"fixture-only", "models_url":format!("{origin}/models"),
                    "inference_url":format!("{origin}/chat/completions"), "protocol":"openai_compatible"})
                    .to_string(),
            },
            &caller,
        )
        .await
        .unwrap();
        accepted_fixture::consent(&resources, &caller, 4, 2, 120).await;
        let settings = McpSettings::new(
            fixture.database.clone(),
            resources.credentials.clone(),
            resources.handles.mcp_stdio.clone(),
            fixture.root.clone(),
        );
        let script = fixture.root.join("server.py");
        std::fs::write(&script, include_str!("fixtures/server.py")).unwrap();
        let mut definition = McpDefinition {
            id: "local-fixture".into(),
            label: "Local fixture".into(),
            transport: McpTransport::Stdio {
                executable: "python3".into(),
                arguments: vec![
                    script.display().to_string(),
                    "argument with spaces 雪".into(),
                ],
                project_id: String::new(),
                environment: vec![],
            },
        };
        if secret {
            for (id, slot, value) in [
                ("mcp-prefix", "AAA_TOKEN", "fixture-"),
                (
                    "mcp-secret",
                    "MCP_SECRET",
                    "fixture-private-value\"\\\nline",
                ),
            ] {
                let stored = crate::credentials::named::NamedSecrets::new(
                    fixture.database.clone(),
                    resources.credentials.clone(),
                )
                .save(
                    caller.principal(),
                    SaveSecretRequest {
                        id: id.into(),
                        expected_revision: None,
                        definition: SecretDefinition {
                            name: "MCP test secret".into(),
                            project_id: None,
                            expires_at: None,
                            consumers: vec![SecretConsumer {
                                kind: SecretConsumerKind::McpEnvironment,
                                id: definition.id.clone(),
                                slot: slot.into(),
                            }],
                        },
                        replacement: Some(SecretInput::new(value.into())),
                    },
                    crate::storage::unix_timestamp().unwrap() as i64,
                )
                .await
                .unwrap();
                if let McpTransport::Stdio { environment, .. } = &mut definition.transport {
                    environment.push(McpEnvironmentRef {
                        name: slot.into(),
                        secret: stored.reference,
                    });
                }
            }
        }
        let view = settings
            .save(
                caller.principal(),
                SaveMcpServer {
                    expected_revision: None,
                    definition,
                },
            )
            .await
            .unwrap();
        let mut harness = Self {
            fixture,
            resources,
            caller,
            settings,
            view,
            requests,
            peer,
        };
        harness.enable().await;
        harness
    }
    async fn enable(&mut self) {
        self.view = self
            .settings
            .configure(
                self.caller.principal(),
                ConfigureMcpServer {
                    reference: self.view.reference.clone(),
                    enabled: true,
                    granted_tools: vec![],
                },
            )
            .await
            .unwrap();
        self.view = self
            .settings
            .discover(
                &self.caller,
                DiscoverMcpTools {
                    reference: self.view.reference.clone(),
                    operation_id: uuid::Uuid::new_v4().to_string(),
                },
            )
            .await
            .unwrap();
        assert_eq!(self.view.discovery, DiscoveryState::Confirmed);
        assert!(
            self.view.granted_tools.is_empty(),
            "discovery is not a grant"
        );
        self.view = self
            .settings
            .configure(
                self.caller.principal(),
                ConfigureMcpServer {
                    reference: self.view.reference.clone(),
                    enabled: true,
                    granted_tools: vec!["echo".into()],
                },
            )
            .await
            .unwrap();
    }
    async fn run(&self, action: &str, scope: AccessScope, project: Option<String>) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        // A chat without a project gets its own scratch folder, and with it its
        // own server process. These runs share the fixture folder instead.
        let project = match project {
            Some(project) => project,
            None => {
                crate::projects::Projects::new(self.fixture.database.clone())
                    .register(self.caller.principal(), self.fixture.root.to_str().unwrap())
                    .await
                    .unwrap()
                    .id
            }
        };
        let request = accepted_fixture::queue(
            &self.resources,
            &self.caller,
            AgentChatIntent {
                codemode: None,
                chat_id: 0,
                prompt: json!({"action":action,"text":"hello 雪"}).to_string(),
                mode: AgentRunMode::Build,
                access_scope: scope,
                preferred_provider_id: Some("custom".into()),
                preferred_account_id: Some("mcp-account".into()),
                preferred_model_id: Some("fixture-model".into()),
                project_directory_id: Some(project),
                agent_id: None,
                bot_id: None,
                thinking_variant: None,
                speed_variant: None,
                attachment_ids: vec![],
                model_selection: None,
                worktree: None,
            },
            &id,
        )
        .await;
        coordinator::ensure_run_started(
            &accepted_fixture::context(&self.resources, &self.caller),
            &id,
        )
        .await
        .unwrap();
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                if lifecycle::status(&self.fixture.database, &id)
                    .await
                    .unwrap()
                    .is_some_and(lifecycle::is_terminal)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        let (state, error): (String, Option<String>) =
            sqlx::query_as("select lifecycle_status,error from agent_runs where id=$1")
                .bind(&id)
                .fetch_one(self.fixture.database.sqlite_pool().unwrap())
                .await
                .unwrap();
        assert_eq!(state, "completed", "{error:?}");
        sqlx::query_scalar("select content from messages where chat_id=$1 and role='assistant' order by id desc limit 1")
            .bind(request.chat_id).fetch_one(self.fixture.database.sqlite_pool().unwrap()).await.unwrap()
    }
    async fn echo(&self, action: &str, project: Option<String>) -> Value {
        let answer = self.run(action, AccessScope::FullAccess, project).await;
        serde_json::from_str(answer.strip_prefix("MODEL-SAW:").expect(&answer)).expect(&answer)
    }
    async fn close(self) {
        assert!(self
            .resources
            .shutdown_owned_work(Duration::from_secs(3))
            .await
            .clean());
        self.peer.abort();
        let _ = self.peer.await;
        std::fs::remove_dir_all(&self.fixture.root).unwrap();
    }
}

async fn provider(listener: tokio::net::TcpListener, requests: Arc<Mutex<Vec<Value>>>) {
    loop {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut bytes = vec![];
        let mut chunk = [0u8; 4096];
        let end = loop {
            let n = socket.read(&mut chunk).await.unwrap();
            assert!(n > 0);
            bytes.extend_from_slice(&chunk[..n]);
            if let Some(end) = bytes.windows(4).position(|b| b == b"\r\n\r\n") {
                break end + 4;
            }
        };
        let head = String::from_utf8(bytes[..end].to_vec()).unwrap();
        let length = head
            .lines()
            .find_map(|line| {
                line.split_once(':')
                    .filter(|(key, _)| key.eq_ignore_ascii_case("content-length"))
                    .map(|(_, value)| value.trim().parse::<usize>().unwrap())
            })
            .unwrap_or(0);
        while bytes.len() < end + length {
            let n = socket.read(&mut chunk).await.unwrap();
            assert!(n > 0);
            bytes.extend_from_slice(&chunk[..n]);
        }
        let (kind, body) = if head.starts_with("GET /models ") {
            ("application/json", json!({"data":[{"id":"fixture-model", "limit":{"context":100000,"output":1000},
                "modalities":{"input":["text"],"output":["text"]}, "tool_call":true,"reasoning":false}]}).to_string())
        } else {
            let input: Value = serde_json::from_slice(&bytes[end..end + length]).unwrap();
            requests.lock().unwrap().push(input.clone());
            let messages = input["messages"].as_array().unwrap();
            let tool = input["tools"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|tool| {
                    tool["function"]["name"]
                        .as_str()
                        .is_some_and(|name| name.starts_with("mcp_"))
                });
            // Installed tools wait behind `tool_search`: the first turn searches,
            // the next calls the tool that was loaded, the last reports its result.
            let result = messages
                .iter()
                .rev()
                .find(|m| m["role"] == "tool")
                .filter(|m| {
                    !m["content"]
                        .as_str()
                        .unwrap_or_default()
                        .contains("are now loaded")
                });
            let search = input["tools"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|tool| tool["function"]["name"] == "tool_search");
            let (delta, finish) = if let Some(result) = result {
                (
                    json!({"content":format!("MODEL-SAW:{}", result["content"].as_str().unwrap())}),
                    "stop",
                )
            } else if tool.is_none() && search && !messages.iter().any(|m| m["role"] == "tool") {
                (
                    json!({"tool_calls":[{"index":0,"id":"stdio-search","type":"function",
                    "function":{"name":"tool_search","arguments":"{\"query\":\"\"}"}}]}),
                    "tool_calls",
                )
            } else if let Some(tool) = tool {
                // Runtime-context messages also have the user role; select the actual scripted prompt.
                let arguments = messages
                    .iter()
                    .rev()
                    .filter(|m| m["role"] == "user")
                    .filter_map(|m| serde_json::from_str::<Value>(m["content"].as_str()?).ok())
                    .find(|value| value.get("action").is_some())
                    .expect("scripted user prompt")
                    .to_string();
                (
                    json!({"tool_calls":[{"index":0,"id":"stdio-call","type":"function",
                    "function":{"name":tool["function"]["name"],"arguments":arguments}}]}),
                    "tool_calls",
                )
            } else {
                (json!({"content":"NO-MCP-TOOLS"}), "stop")
            };
            let delta = json!({"choices":[{"index":0,"delta":delta,"finish_reason":null}]});
            let end = json!({"choices":[{"index":0,"delta":{},"finish_reason":finish}]});
            (
                "text/event-stream",
                format!("data: {delta}\n\ndata: {end}\n\ndata: [DONE]\n\n"),
            )
        };
        socket.write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
    }
}

fn pid(result: &Value) -> i32 {
    result["pid"].as_i64().unwrap() as i32
}
async fn stopped(pid: i32) {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            // Orphan descendants may briefly remain zombies until the host reaps them.
            let status = std::fs::read_to_string(format!("/proc/{pid}/stat"));
            if status.as_ref().map_or(true, |s| {
                s.rsplit_once(") ").is_some_and(|(_, s)| s.starts_with('Z'))
            }) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn stdio_agent_loop_reuses_server_and_restricted_runs_do_not_get_tools() {
    let h = Harness::new(false).await;
    let first = h.echo("echo", None).await;
    let second = h.echo("echo", None).await;
    assert_eq!(pid(&first), pid(&second));
    let flood = h.echo("stderr-flood", None).await;
    assert_eq!(pid(&first), pid(&flood));
    assert_eq!(first["cwd"], h.fixture.root.display().to_string());
    assert_eq!(first["text"], "hello 雪");
    assert_eq!(first["argv"][0], "argument with spaces 雪");
    for access in [AccessScope::WorkspaceWrite, AccessScope::ReadOnly] {
        assert_eq!(h.run("echo", access, None).await, "NO-MCP-TOOLS");
    }
    assert!(h.requests.lock().unwrap().iter().any(|r| r["messages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["role"] == "tool" && m["content"].as_str().unwrap_or("").contains("hello 雪"))));
    let project = h.fixture.root.join("project");
    std::fs::create_dir(&project).unwrap();
    let directory = crate::projects::Projects::new(h.fixture.database.clone())
        .register(h.caller.principal(), project.to_str().unwrap())
        .await
        .unwrap();
    let in_project = h.echo("child", Some(directory.id)).await;
    assert_eq!(in_project["cwd"], project.display().to_string());
    // A second directory gets its own process; the first keeps serving until shutdown.
    let first_pid = pid(&first);
    assert!(std::path::Path::new(&format!("/proc/{first_pid}")).exists());
    let parent = pid(&in_project);
    let child = in_project["child"].as_i64().unwrap() as i32;
    h.close().await;
    stopped(first_pid).await;
    stopped(parent).await;
    stopped(child).await;
}

#[tokio::test]
async fn aggregate_grants_are_refused_without_replacing_the_working_catalog() {
    let h = Harness::new(false).await;
    let mut first = None;
    for id in ["many-a", "many-b"] {
        let mut definition = h.view.definition.clone();
        definition.id = id.into();
        if let McpTransport::Stdio { arguments, .. } = &mut definition.transport {
            arguments.push("--tools=200".into());
        }
        let view = h
            .settings
            .save(
                h.caller.principal(),
                SaveMcpServer {
                    expected_revision: None,
                    definition,
                },
            )
            .await
            .unwrap();
        let view = h
            .settings
            .configure(
                h.caller.principal(),
                ConfigureMcpServer {
                    reference: view.reference,
                    enabled: true,
                    granted_tools: vec![],
                },
            )
            .await
            .unwrap();
        let view = h
            .settings
            .discover(
                &h.caller,
                DiscoverMcpTools {
                    reference: view.reference,
                    operation_id: uuid::Uuid::new_v4().to_string(),
                },
            )
            .await
            .unwrap();
        assert_eq!(view.tools.len(), 200);
        let result = h
            .settings
            .configure(
                h.caller.principal(),
                ConfigureMcpServer {
                    reference: view.reference.clone(),
                    enabled: true,
                    granted_tools: view.tools.iter().map(|t| t.name.clone()).collect(),
                },
            )
            .await;
        if id == "many-a" {
            first = Some(result.unwrap());
        } else {
            assert!(result.unwrap_err().to_string().contains("256"));
            let page = h.settings.list(h.caller.principal(), None).await.unwrap();
            assert_eq!(
                page.items
                    .iter()
                    .find(|v| v.reference.id == "many-a")
                    .unwrap(),
                first.as_ref().unwrap()
            );
            assert_eq!(
                page.items
                    .iter()
                    .find(|v| v.reference.id == "many-b")
                    .unwrap(),
                &view
            );
        }
    }
    assert_eq!(h.echo("echo", None).await["text"], "hello 雪");
    h.close().await;
}

#[tokio::test]
async fn project_bound_servers_are_not_advertised_to_other_projects() {
    let mut h = Harness::new(false).await;
    let a = h.fixture.root.join("a");
    let b = h.fixture.root.join("b");
    std::fs::create_dir(&a).unwrap();
    std::fs::create_dir(&b).unwrap();
    let projects = crate::projects::Projects::new(h.fixture.database.clone());
    let a = projects
        .register(h.caller.principal(), a.to_str().unwrap())
        .await
        .unwrap();
    let b = projects
        .register(h.caller.principal(), b.to_str().unwrap())
        .await
        .unwrap();
    let mut definition = h.view.definition.clone();
    if let McpTransport::Stdio { project_id, .. } = &mut definition.transport {
        *project_id = a.id.clone();
    }
    h.view = h
        .settings
        .save(
            h.caller.principal(),
            SaveMcpServer {
                expected_revision: Some(h.view.reference.revision),
                definition,
            },
        )
        .await
        .unwrap();
    h.enable().await;
    assert_eq!(
        h.run("echo", AccessScope::FullAccess, Some(b.id)).await,
        "NO-MCP-TOOLS"
    );
    assert_eq!(h.echo("echo", Some(a.id)).await["text"], "hello 雪");
    h.close().await;
}

#[tokio::test]
async fn stdio_crash_restarts_and_definition_disable_remove_stop_processes() {
    let mut h = Harness::new(true).await;
    let saved =
        serde_json::to_value(h.settings.list(h.caller.principal(), None).await.unwrap()).unwrap();
    assert!(!saved.to_string().contains("fixture-private-value"));
    assert!(h.view.tools[0].input_schema["properties"]
        .get("[REDACTED]")
        .is_some());
    let first = h.echo("echo", None).await;
    assert_eq!(first["secret"], "[REDACTED]");
    let requests = h.requests.lock().unwrap().clone();
    let declared = requests
        .iter()
        .flat_map(|r| r["tools"].as_array().into_iter().flatten())
        .find(|tool| {
            tool["function"]["parameters"]["properties"]
                .get("[REDACTED]")
                .is_some()
        })
        .expect("provider received the redacted MCP schema");
    assert!(!declared.to_string().contains("fixture-private-value"));

    let error = h.run("crash", AccessScope::FullAccess, None).await;
    assert!(error.contains("fixture crash"), "{error}");
    assert!(!error.contains("fixture-private-value"));
    assert!(error.len() < 16 * 1024, "stderr excerpt must be bounded");
    let second = h.echo("child", None).await;
    assert_ne!(pid(&first), pid(&second));
    let mut changed = h.view.definition.clone();
    if let McpTransport::Stdio { arguments, .. } = &mut changed.transport {
        arguments.push("changed".into());
    }
    h.view = h
        .settings
        .save(
            h.caller.principal(),
            SaveMcpServer {
                expected_revision: Some(h.view.reference.revision),
                definition: changed,
            },
        )
        .await
        .unwrap();
    stopped(pid(&second)).await;
    stopped(second["child"].as_i64().unwrap() as i32).await;
    h.enable().await;
    let third = h.echo("echo", None).await;
    assert_eq!(third["argv"][1], "changed");
    h.view = h
        .settings
        .configure(
            h.caller.principal(),
            ConfigureMcpServer {
                reference: h.view.reference.clone(),
                enabled: false,
                granted_tools: vec![],
            },
        )
        .await
        .unwrap();
    stopped(pid(&third)).await;
    h.enable().await;
    let fourth = h.echo("echo", None).await;
    h.settings
        .remove(h.caller.principal(), h.view.reference.clone())
        .await
        .unwrap();
    stopped(pid(&fourth)).await;
    h.close().await;
}

#[tokio::test]
async fn stdio_hang_times_out_one_call_while_other_runs_continue() {
    let h = Harness::new(false).await;
    let first = h.echo("echo", None).await;
    let second = {
        let hang = h.run("late", AccessScope::FullAccess, None);
        tokio::pin!(hang);
        let second = tokio::select! {
            result = &mut hang => panic!("Hung call finished before the independent call: {result}"),
            second = async {
                wait_for_fixture_marker(&h, "late-started").await;
                h.echo("echo", None).await
            } => second,
        };
        let error = hang.await;
        assert!(error.contains("timeout"), "{error}");
        second
    };
    assert_eq!(pid(&first), pid(&second));
    std::fs::write(h.fixture.root.join("release-late"), "").unwrap();
    wait_for_fixture_marker(&h, "late-sent").await;
    let third = h.echo("echo", None).await;
    assert_eq!(
        pid(&first),
        pid(&third),
        "late response must not corrupt another call"
    );
    h.close().await;
}

#[tokio::test]
async fn stdio_startup_failure_reports_stderr() {
    let mut h = Harness::new(false).await;
    let mut definition = h.view.definition.clone();
    if let McpTransport::Stdio { arguments, .. } = &mut definition.transport {
        arguments.push("--exit".into());
    }
    h.view = h
        .settings
        .save(
            h.caller.principal(),
            SaveMcpServer {
                expected_revision: Some(h.view.reference.revision),
                definition,
            },
        )
        .await
        .unwrap();
    h.view = h
        .settings
        .configure(
            h.caller.principal(),
            ConfigureMcpServer {
                reference: h.view.reference.clone(),
                enabled: true,
                granted_tools: vec![],
            },
        )
        .await
        .unwrap();
    let error = h
        .settings
        .discover(
            &h.caller,
            DiscoverMcpTools {
                reference: h.view.reference.clone(),
                operation_id: "startup-failure".into(),
            },
        )
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("fixture startup failed"),
        "{error:#}"
    );
    h.close().await;
}

async fn wait_for_fixture_marker(h: &Harness, marker: &str) {
    let path = h.fixture.root.join(marker);
    tokio::time::timeout(Duration::from_secs(30), async {
        while !path.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("MCP peer did not reach {marker}"));
}

/// Process starts the fixture has logged, oldest first.
fn starts(h: &Harness) -> Vec<i32> {
    std::fs::read_to_string(h.fixture.root.join("starts.log"))
        .unwrap_or_default()
        .lines()
        .map(|line| line.parse().unwrap())
        .collect()
}
async fn wait_for_starts(h: &Harness, count: usize) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while starts(h).len() < count {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}
async fn register_project(h: &Harness, name: &str) -> (String, std::path::PathBuf) {
    let path = h.fixture.root.join(name);
    std::fs::create_dir(&path).unwrap();
    let directory = crate::projects::Projects::new(h.fixture.database.clone())
        .register(h.caller.principal(), path.to_str().unwrap())
        .await
        .unwrap();
    (directory.id, path)
}
/// Disables the server, which stops its process, then grants its tool again.
async fn disable_then_enable(h: &mut Harness) {
    h.view = h
        .settings
        .configure(
            h.caller.principal(),
            ConfigureMcpServer {
                reference: h.view.reference.clone(),
                enabled: false,
                granted_tools: vec![],
            },
        )
        .await
        .unwrap();
    enable_with_echo(h).await;
}
/// Re-enabling keeps the confirmed discovery, so it starts no process.
async fn enable_with_echo(h: &mut Harness) {
    h.view = h
        .settings
        .configure(
            h.caller.principal(),
            ConfigureMcpServer {
                reference: h.view.reference.clone(),
                enabled: true,
                granted_tools: vec!["echo".into()],
            },
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn stdio_concurrent_first_use_shares_one_process() {
    let mut h = Harness::new(false).await;
    disable_then_enable(&mut h).await;
    let before = starts(&h).len();
    std::fs::write(h.fixture.root.join("slow-start"), "").unwrap();
    let (first, second) = tokio::join!(h.echo("echo", None), h.echo("echo", None));
    std::fs::remove_file(h.fixture.root.join("slow-start")).unwrap();
    assert_eq!(pid(&first), pid(&second));
    assert_eq!(
        starts(&h).len(),
        before + 1,
        "two first uses must start one process"
    );
    h.close().await;
}

#[tokio::test]
async fn stdio_disable_during_startup_stops_the_starting_process() {
    let mut h = Harness::new(false).await;
    disable_then_enable(&mut h).await;
    let before = starts(&h).len();
    std::fs::write(h.fixture.root.join("hold-initialize"), "").unwrap();
    let disable = async {
        wait_for_fixture_marker(&h, "initialize-entered").await;
        tokio::time::timeout(
            Duration::from_secs(15),
            h.settings.configure(
                h.caller.principal(),
                ConfigureMcpServer {
                    reference: h.view.reference.clone(),
                    enabled: false,
                    granted_tools: vec![],
                },
            ),
        )
        .await
        .expect("Disable waited for the MCP handshake to time out")
    };
    let disabled = {
        let pending = h.run("echo", AccessScope::FullAccess, None);
        tokio::pin!(pending);
        let disabled = tokio::select! {
            biased;
            disabled = disable => disabled,
            result = &mut pending => panic!("Initialization finished before the disable: {result}"),
        };
        let _ = pending.await;
        disabled
    };
    std::fs::remove_file(h.fixture.root.join("hold-initialize")).unwrap();
    h.view = disabled.unwrap();
    let pids = starts(&h);
    assert_eq!(pids.len(), before + 1);
    let starting = pids[before];
    stopped(starting).await;
    enable_with_echo(&mut h).await;
    let fresh = h.echo("echo", None).await;
    assert_ne!(pid(&fresh), starting);
    h.close().await;
}

#[tokio::test]
async fn stdio_projects_run_in_their_own_processes_without_stopping_each_other() {
    let h = Harness::new(false).await;
    let (first_id, first_path) = register_project(&h, "first").await;
    let (second_id, second_path) = register_project(&h, "second").await;
    // The first project's call is still running when the second project's call starts.
    let (slow, quick) = tokio::join!(
        h.echo("slow", Some(first_id)),
        h.echo("echo", Some(second_id))
    );
    assert_eq!(slow["cwd"], first_path.display().to_string());
    assert_eq!(quick["cwd"], second_path.display().to_string());
    assert_ne!(pid(&slow), pid(&quick));
    h.close().await;
}

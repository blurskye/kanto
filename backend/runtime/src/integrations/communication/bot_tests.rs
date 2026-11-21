//! A bot as its owner uses it: a Telegram message arrives, the bot runs against
//! a scripted provider, and the reply goes back out the same connector. A local
//! peer plays the Telegram Bot API; nothing leaves the machine.
use super::*;
use crate::{
    projects::files::protection::ProtectedFiles,
    runs::admission::delegated_connectors::{DelegatedConnectorAdmission, StartAccepted},
    storage::db::queries::{bots, configuration, settings_context_memory},
};
use kanto_contracts::{bots::Bot, memory::MemoryMode, projects::ProjectTarget, tasks::TaskLimits};
use serde_json::{json, Value};
use std::sync::Mutex;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[path = "../../runs/admission/delegated_connectors/tests/positive_fixture.rs"]
mod original_fixture;

/// The Telegram Bot API as far as polling and sending need it.
#[derive(Default)]
struct Platform {
    updates: Mutex<Vec<Value>>,
    sent: Mutex<Vec<Value>>,
}
impl Platform {
    async fn respond(&self, method: &str, body: &Value) -> Value {
        match method {
            "getMe" => {
                json!({"ok":true,"result":{"id":1234,"is_bot":true,"username":"fixture_bot"}})
            }
            "getWebhookInfo" => json!({"ok":true,"result":{"url":""}}),
            "getChat" => {
                json!({"ok":true,"result":{"id":body["chat_id"].as_str().and_then(|id| id.parse::<i64>().ok()),"type":"private"}})
            }
            "getUpdates" => {
                let offset = body["offset"].as_i64().unwrap_or(0);
                let ready: Vec<Value> = self
                    .updates
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|update| update["update_id"].as_i64().unwrap_or(0) >= offset)
                    .cloned()
                    .collect();
                if ready.is_empty() {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                json!({"ok":true,"result":ready})
            }
            "sendMessage" => {
                let mut sent = self.sent.lock().unwrap();
                sent.push(body.clone());
                json!({"ok":true,"result":{"message_id":sent.len()}})
            }
            other => panic!("the test platform does not implement {other}"),
        }
    }
    fn sent_texts(&self) -> Vec<String> {
        self.sent
            .lock()
            .unwrap()
            .iter()
            .map(|message| message["text"].as_str().unwrap().to_owned())
            .collect()
    }
}

async fn serve(platform: Arc<Platform>) -> reqwest::Url {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin =
        reqwest::Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let platform = platform.clone();
            tokio::spawn(async move {
                let mut bytes = Vec::new();
                let mut chunk = [0_u8; 4096];
                let end = loop {
                    let read = socket.read(&mut chunk).await.unwrap_or(0);
                    if read == 0 {
                        return;
                    }
                    bytes.extend_from_slice(&chunk[..read]);
                    if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                        break end + 4;
                    }
                };
                let head = String::from_utf8_lossy(&bytes[..end]).into_owned();
                let length = head
                    .lines()
                    .find_map(|line| {
                        line.split_once(':')
                            .filter(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                            .map(|(_, value)| value.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                while bytes.len() < end + length {
                    let read = socket.read(&mut chunk).await.unwrap_or(0);
                    if read == 0 {
                        return;
                    }
                    bytes.extend_from_slice(&chunk[..read]);
                }
                let method = head
                    .split_whitespace()
                    .nth(1)
                    .and_then(|path| path.rsplit('/').next())
                    .unwrap_or_default()
                    .to_owned();
                let body: Value = serde_json::from_slice(&bytes[end..end + length]).unwrap();
                let reply = platform.respond(&method, &body).await.to_string();
                let response = format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}", reply.len());
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });
    origin
}

struct Running {
    f: original_fixture::Fixture,
    platform: Arc<Platform>,
    runtime: ConnectorRuntime,
    owner: daemon::ConnectorOwner,
    connection: String,
    project: std::path::PathBuf,
    next_update: i64,
}
impl Running {
    /// The owner's side: a bot, a Telegram connection to one private chat with
    /// one allowed sender, that sender's grant to read the bot's project, and
    /// the daemon owning the connection.
    async fn start(memory: MemoryMode) -> Self {
        let f = original_fixture::fixture().await;
        let platform = Arc::new(Platform::default());
        let origin = serve(platform.clone()).await;
        let mut resources = f.resources.clone();
        resources.hook_installation = Some(crate::hooks_effects::command_installation(
            resources.clone(),
        ));
        let database = resources.store.database.clone();
        let principal = f.caller.principal().clone();

        let project = std::env::temp_dir().join(format!("kanto-bot-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&project).unwrap();
        std::fs::write(project.join("allowed.txt"), "the project file").unwrap();
        let selected = crate::projects::selection::select(
            &database,
            &principal,
            ProjectTarget::Directory(project.to_str().unwrap().into()),
            None,
        )
        .await
        .unwrap();
        let directory_id = selected.directory.unwrap().id;

        let main_agent = configuration::load_configuration(&database)
            .await
            .unwrap()
            .agents
            .into_iter()
            .find(|agent| agent.is_main_agent)
            .unwrap()
            .id;
        bots::insert(
            &database,
            "owner",
            &Bot {
                secrets: Vec::new(),
                id: "bot_a".into(),
                name: "Helper".into(),
                icon: String::new(),
                avatar_seed: String::new(),
                instructions: String::new(),
                agent_id: main_agent,
                model_selection: None,
                provider: String::new(),
                model: String::new(),
                thinking_variant: String::new(),
                engine: Default::default(),
                ask_first: vec![kanto_contracts::bots::BotScope::Commands],
                projects: kanto_contracts::bots::BotProjects::All { copy: false },
                revision: 1,
                created_at: 1,
            },
        )
        .await
        .unwrap();
        if memory != MemoryMode::Off {
            let mut settings = settings_context_memory::settings(&database, "owner")
                .await
                .unwrap();
            settings.settings.mode = memory;
            settings.settings.embedding_descriptor = None;
            settings_context_memory::save_settings(&database, "owner", &settings)
                .await
                .unwrap();
        }

        let context = resources.run_context();
        let start: StartAccepted = Arc::new(crate::runs::coordinator::start_accepted_connector);
        let admission = Arc::new(
            DelegatedConnectorAdmission::from_context(resources.clone(), &context, start)
                .unwrap()
                .with_file_protection(
                    ProtectedFiles::capture(&[
                        resources.data_dir.clone(),
                        resources
                            .credential_store
                            .path()
                            .parent()
                            .unwrap()
                            .to_owned(),
                        resources.credentials.path().parent().unwrap().to_owned(),
                    ])
                    .unwrap(),
                ),
        );
        let runtime = ConnectorRuntime::new(
            database.clone(),
            resources.credentials.clone(),
            resources.handles.lifecycle.clone(),
            Arc::new(CapturedConnectorHttp(
                reqwest::Client::builder().no_proxy().build().unwrap(),
                Some(origin),
            )),
            admission,
        );

        let destination = ExternalDestination {
            source_id: "42".into(),
            conversation_id: "42".into(),
            thread_id: None,
            direct: true,
        };
        let saved = runtime
            .save(
                &principal,
                SaveConnector {
                    operation_id: "bot-connection".into(),
                    id: None,
                    expected_revision: None,
                    draft: ConnectorDraft {
                        service: ConnectorService::Telegram,
                        label: "Telegram".into(),
                        bot_id: "bot_a".into(),
                        access: ConnectorAccess {
                            destinations: vec![destination.clone()],
                            sender_ids: vec!["42".into()],
                            actions: vec![ConnectorAction::ReceiveText, ConnectorAction::SendText],
                            response_mode: ResponseMode::MentionOrDirect,
                        },
                    },
                    replacement: Some(ConnectorCredentialWrite {
                        bot_token: "1234:disposable".into(),
                        app_token: None,
                    }),
                },
            )
            .await
            .unwrap();
        let connection = saved.definition.id.clone();
        let revision = saved.definition.revision;
        runtime
            .check(
                &principal,
                ConnectorRevision {
                    id: connection.clone(),
                    expected_revision: revision,
                },
            )
            .await
            .unwrap();
        runtime
            .switch(
                &principal,
                SwitchConnector {
                    bot_id: "bot_a".into(),
                    expected_binding_revision: 0,
                    expected_connection_id: None,
                    connection_id: Some(connection.clone()),
                    expected_connection_revision: Some(revision),
                },
            )
            .await
            .unwrap();
        let session = runtime.grant_session(&principal, &f.token).await.unwrap();
        runtime
            .save_sender_grant(
                &principal,
                &session,
                ConnectorRevision {
                    id: connection.clone(),
                    expected_revision: revision,
                },
                None,
                ConnectorRestrictions {
                    destination,
                    sender_id: "42".into(),
                    project_directory_id: Some(directory_id),
                    inference: ExactInference {
                        provider_id: "custom".into(),
                        account_id: "original-account".into(),
                        model_id: "original-model".into(),
                    },
                    tools: [ConnectorTool::FileRead].into_iter().collect(),
                    limits: TaskLimits {
                        model_attempts: 4,
                        tool_calls: 4,
                        parallel_workers: 0,
                        elapsed_seconds: 120,
                    },
                },
                true,
            )
            .await
            .unwrap();

        let owner = daemon::spawn(runtime.clone()).await.unwrap();
        Self {
            f,
            platform,
            runtime,
            owner,
            connection,
            project,
            next_update: 1,
        }
    }

    /// A private-chat message from `sender`, as Telegram's getUpdates delivers it.
    fn message(&mut self, sender: i64, text: &str) {
        self.platform.updates.lock().unwrap().push(json!({
            "update_id": self.next_update,
            "message": {
                "message_id": self.next_update,
                "from": {"id": sender, "is_bot": false},
                "chat": {"id": sender, "type": "private"},
                "text": text,
            },
        }));
        self.next_update += 1;
    }

    async fn replies(&self, count: usize) -> Vec<String> {
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while self.platform.sent_texts().len() < count {
            assert!(
                std::time::Instant::now() < deadline,
                "no reply {count} went out; activity: {:#?}",
                self.activity().await
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        self.platform.sent_texts()
    }

    async fn activity(&self) -> Vec<ConnectorActivity> {
        self.runtime
            .activity(
                self.f.caller.principal(),
                ConnectorActivityRequest {
                    id: self.connection.clone(),
                    after: 0,
                    limit: 100,
                },
            )
            .await
            .unwrap()
            .items
    }

    async fn stop(self) {
        self.owner.shutdown().await.unwrap();
        self.f.close().await;
        let _ = std::fs::remove_dir_all(self.project);
    }
}

#[tokio::test]
async fn a_message_gets_a_plain_reply_on_the_same_connector() {
    let mut bot = Running::start(MemoryMode::Off).await;
    bot.message(42, "hello");
    let replies = bot.replies(1).await;
    assert!(replies[0].contains("original answer 雪"), "{replies:?}");
    let sent = bot.platform.sent.lock().unwrap().clone();
    assert_eq!(sent[0]["chat_id"], "42");
    assert_eq!(bot.f.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    bot.stop().await;
}

#[tokio::test]
async fn a_reply_comes_after_the_bot_reads_a_project_file() {
    let mut bot = Running::start(MemoryMode::Off).await;
    bot.message(42, "Read the original fixture allowed.txt through a tool.");
    let replies = bot.replies(1).await;
    assert!(replies[0].contains("original answer 雪"), "{replies:?}");
    // One request asked for the file, the next answered with it.
    assert_eq!(bot.f.calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    let work = bot
        .activity()
        .await
        .into_iter()
        .find_map(|item| item.work_id)
        .expect("the message became a run");
    let events = crate::runs::events::events_after(&bot.f.resources.store.database, &work, 0)
        .await
        .unwrap();
    let results: Vec<_> = events
        .iter()
        .filter_map(|(_, event)| match event {
            kanto_contracts::runs::AgentEvent::ToolResult {
                name, output, ok, ..
            } => Some((name.as_str(), output.as_str(), *ok)),
            _ => None,
        })
        .collect();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].0, "file_read");
    assert!(
        results[0].1.contains("the project file"),
        "{:?}",
        results[0]
    );
    assert!(results[0].2);
    bot.stop().await;
}

#[tokio::test]
async fn in_direct_mode_the_bot_saves_a_memory_and_recalls_it_in_a_later_message() {
    let mut bot = Running::start(MemoryMode::Direct).await;
    // The owner's own memory must stay out of a sender's thread.
    {
        let database = &bot.f.resources.store.database;
        let principal = bot.f.caller.principal();
        let memory = crate::memory::service::MemoryService::for_principal(
            database,
            &bot.f.resources.data_dir,
            &bot.f.resources.credential_store,
            principal,
            Some(1),
        )
        .await
        .unwrap();
        memory
            .remember(kanto_contracts::memory::RememberMemoryRequest {
                chat_id: 1,
                title: "Owner color".into(),
                folder: String::new(),
                kind: kanto_contracts::memory::MemoryKind::Fact,
                when: None,
                content: "The owner's color is crimson.".into(),
                pinned: false,
                scope: Some(kanto_contracts::memory::MemoryScope::User),
                mutation_id: "owner-memory".into(),
                call_id: None,
                provenance: Some("user".into()),
            })
            .await
            .unwrap();
    }
    bot.message(42, "REMEMBER my favorite color is teal");
    assert_eq!(bot.replies(1).await, ["Saved that."]);
    bot.message(42, "What is my favorite color?");
    assert_eq!(bot.replies(2).await[1], "Your favorite color is teal.");
    // The saved note belongs to the sender's thread, not to the owner's memories.
    let owner_wide = crate::storage::db::queries::memory::list_visible(
        &bot.f.resources.store.database,
        "owner",
        0,
        false,
        100,
    )
    .await
    .unwrap();
    assert_eq!(
        owner_wide
            .iter()
            .map(|memory| memory.title.as_str())
            .collect::<Vec<_>>(),
        ["Owner color"]
    );
    bot.stop().await;
}

#[tokio::test]
async fn a_message_from_a_sender_the_bot_does_not_allow_is_refused() {
    let mut bot = Running::start(MemoryMode::Off).await;
    bot.message(99, "let me in");
    bot.message(42, "hello");
    // The allowed message comes second, so its reply proves the first was seen.
    let replies = bot.replies(1).await;
    assert!(replies[0].contains("original answer 雪"), "{replies:?}");
    assert_eq!(bot.platform.sent_texts().len(), 1);
    assert_eq!(bot.f.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    let kinds: Vec<_> = bot
        .activity()
        .await
        .into_iter()
        .map(|item| item.kind)
        .collect();
    assert!(
        kinds.iter().any(|kind| kind == "inbound_denied"),
        "{kinds:?}"
    );
    bot.stop().await;
}

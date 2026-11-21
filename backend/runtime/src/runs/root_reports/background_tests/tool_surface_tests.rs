//! Which tools and how much prompt each kind of chat sends, through the real
//! native loop and the scripted loopback provider.
use super::*;
use crate::integrations::mcp::settings::McpSettings;
use kanto_contracts::configuration::Codemode;
use kanto_contracts::mcp_settings::*;

/// The scripted model for one test: gets every provider request, returns the
/// raw event stream.
pub(super) type Model = Arc<dyn Fn(&Value) -> String + Send + Sync>;

pub(super) fn answer(model: &Model, input: &Value) -> String {
    model(input)
}

/// Whether this is the app's own request for a chat title.
fn is_title(input: &Value) -> bool {
    last_user(input).starts_with("Write a title")
}

fn last_user(input: &Value) -> &str {
    input["messages"]
        .as_array()
        .and_then(|messages| messages.iter().rev().find(|m| m["role"] == "user"))
        .and_then(|m| m["content"].as_str())
        .unwrap_or_default()
}

/// Tool results the model has been given since the last user message.
fn tool_results(input: &Value) -> Vec<String> {
    let messages = input["messages"].as_array().unwrap();
    let from = messages
        .iter()
        .rposition(|m| m["role"] == "user")
        .unwrap_or(0);
    messages[from..]
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// A model that makes the given tool calls one per turn and then says DONE.
/// Title requests get a quoted title with a full stop.
fn steps(calls: Vec<(&'static str, Value)>) -> impl Fn(&Value) -> String + Send + Sync + 'static {
    move |input| {
        if is_title(input) {
            return text("\"Garden Layout Plan.\"");
        }
        let done = tool_results(input).len();
        match calls.get(done) {
            Some((name, arguments)) => call(&format!("step-{done}"), name, arguments.clone()),
            None => text("DONE"),
        }
    }
}

fn names_of(request: &Value) -> Vec<String> {
    let mut names = request["tools"]
        .as_array()
        .map(|tools| {
            tools
                .iter()
                .map(|tool| tool["function"]["name"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    names.sort();
    names
}

fn has(names: &[String], name: &str) -> bool {
    names.iter().any(|n| n == name)
}

struct Chat {
    /// 0 starts a new chat (a bot's chat is always new).
    id: i64,
    project: Option<String>,
    bot: Option<String>,
    scope: AccessScope,
    mode: AgentRunMode,
}

impl Chat {
    fn ordinary() -> Self {
        Self {
            id: 1,
            project: None,
            bot: None,
            scope: AccessScope::FullAccess,
            mode: AgentRunMode::Build,
        }
    }
}

impl Harness {
    fn script_model(&self, model: impl Fn(&Value) -> String + Send + Sync + 'static) {
        *self.script.surface.lock().unwrap() = Some(Arc::new(model));
    }

    /// Send one message in chat 1 and wait for the run to end.
    async fn say(&self, run: &str, prompt: &str, chat: &Chat) -> RunLifecycleState {
        self.send(run, prompt, chat).await;
        self.finish(run).await
    }

    async fn finish(&self, run: &str) -> RunLifecycleState {
        until!(
            self,
            "the run to end",
            self.status(run).await.is_some_and(lifecycle::is_terminal)
        );
        self.status(run).await.unwrap()
    }

    /// Send one message and start its run without waiting for it.
    async fn send(&self, run: &str, prompt: &str, chat: &Chat) {
        accepted_fixture::queue(
            &self.resources,
            &self.caller,
            AgentChatIntent {
                codemode: None,
                chat_id: chat.id,
                prompt: prompt.into(),
                mode: chat.mode,
                access_scope: chat.scope,
                preferred_provider_id: Some("custom".into()),
                preferred_account_id: Some(ACCOUNT.into()),
                preferred_model_id: Some(MODEL.into()),
                project_directory_id: chat.project.clone(),
                agent_id: Some("lead".into()),
                bot_id: chat.bot.clone(),
                thinking_variant: None,
                speed_variant: None,
                attachment_ids: vec![],
                model_selection: None,
                worktree: None,
            },
            run,
        )
        .await;
        ensure_run_started(
            &accepted_fixture::context(&self.resources, &self.caller),
            run,
        )
        .await
        .unwrap();
    }

    async fn project(&self) -> String {
        let path = self.fixture.root.join("project");
        std::fs::create_dir_all(&path).unwrap();
        crate::projects::Projects::new(self.database().clone())
            .register(self.caller.principal(), path.to_str().unwrap())
            .await
            .unwrap()
            .id
    }

    async fn bot(&self) -> String {
        self.bot_with_asks(Vec::new()).await
    }

    async fn bot_with_asks(&self, ask_first: Vec<kanto_contracts::bots::BotScope>) -> String {
        crate::bots::create(
            self.database(),
            self.caller.principal(),
            &kanto_contracts::bots::NewBot {
                secrets: Vec::new(),
                name: "Fixture bot".into(),
                icon: "agent".into(),
                avatar_seed: String::new(),
                instructions: String::new(),
                agent_id: "lead".into(),
                model_selection: None,
                provider: "custom".into(),
                model: MODEL.into(),
                thinking_variant: "Default".into(),
                engine: Default::default(),
                projects: kanto_contracts::bots::BotProjects::All { copy: false },
                ask_first,
            },
        )
        .await
        .unwrap()
        .id
    }

    /// An enabled stdio MCP server whose peer advertises `count` tools, all granted.
    async fn mcp_server(&self, count: usize) {
        let script = self.fixture.root.join("server.py");
        std::fs::write(
            &script,
            include_str!("../../../integrations/mcp/fixtures/server.py"),
        )
        .unwrap();
        let settings = McpSettings::new(
            self.database().clone(),
            self.resources.credentials.clone(),
            self.resources.handles.mcp_stdio.clone(),
            self.fixture.root.clone(),
        );
        let principal = self.caller.principal();
        let view = settings
            .save(
                principal,
                SaveMcpServer {
                    expected_revision: None,
                    definition: McpDefinition {
                        id: "fixture-server".into(),
                        label: "Fixture server".into(),
                        transport: McpTransport::Stdio {
                            executable: "python3".into(),
                            arguments: vec![
                                script.display().to_string(),
                                format!("--tools={count}"),
                            ],
                            project_id: String::new(),
                            environment: vec![],
                        },
                    },
                },
            )
            .await
            .unwrap();
        let configure = |view: &McpServerView, granted_tools| ConfigureMcpServer {
            reference: view.reference.clone(),
            enabled: true,
            granted_tools,
        };
        let view = settings
            .configure(principal, configure(&view, vec![]))
            .await
            .unwrap();
        let view = settings
            .discover(
                &self.caller,
                DiscoverMcpTools {
                    reference: view.reference.clone(),
                    operation_id: uuid::Uuid::new_v4().to_string(),
                },
            )
            .await
            .unwrap();
        let granted = view
            .tools
            .iter()
            .map(|tool| tool.name.clone())
            .collect::<Vec<_>>();
        assert_eq!(granted.len(), count);
        settings
            .configure(principal, configure(&view, granted))
            .await
            .unwrap();
    }

    /// The model requests of the runs so far, without the title requests.
    fn turns(&self) -> Vec<Value> {
        self.script
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|input| !is_title(input))
            .cloned()
            .collect()
    }

    /// Every provider request the scripted model received, in arrival order, for
    /// failure messages: whether it is a title request, its tools and its last user text.
    fn request_log(&self) -> Vec<String> {
        self.script
            .requests
            .lock()
            .unwrap()
            .iter()
            .map(|input| {
                format!(
                    "title={} tools={:?} last_user={:?}",
                    is_title(input),
                    names_of(input),
                    last_user(input).chars().take(48).collect::<String>()
                )
            })
            .collect()
    }

    /// The tool names the model was offered in its `n`th request.
    fn offered(&self, n: usize) -> Vec<String> {
        names_of(&self.turns()[n])
    }

    /// Bytes of the tool definitions and of every message but the user's own
    /// prompt (the system prompt and runtime context) in the `n`th request.
    fn preamble_bytes(&self, n: usize, prompt: &str) -> (usize, usize) {
        let request = self.turns()[n].clone();
        let tools = request["tools"].to_string().len();
        let context = request["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| !(m["role"] == "user" && m["content"] == prompt))
            .map(|m| m.to_string().len())
            .sum();
        (tools, context)
    }

    async fn chat_id(&self) -> i64 {
        self.count("select max(id) from chats").await
    }

    async fn title(&self, chat: i64) -> String {
        sqlx::query_scalar("select title from chats where id=$1")
            .bind(chat)
            .fetch_one(self.database().sqlite_pool().unwrap())
            .await
            .unwrap()
    }

    async fn set_scripting(&self, mode: Codemode) {
        let mut configuration =
            crate::configuration::service::load(self.database(), self.caller.principal())
                .await
                .unwrap();
        configuration.preferences.codemode = mode;
        crate::configuration::service::save_verified(&self.resources, &self.caller, configuration)
            .await
            .unwrap();
    }
}

/// Prints what each kind of chat spends before the user says anything. There
/// is no token estimate in the runtime, so a token is four bytes here.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn measure_tool_and_prompt_size_per_chat_kind() {
    for kind in ["ordinary", "project", "bot", "mcp30"] {
        let h = Harness::start(false, 1, false).await;
        h.script_model(steps(vec![]));
        let mut chat = Chat::ordinary();
        match kind {
            "project" => chat.project = Some(h.project().await),
            "bot" => {
                chat.id = 0;
                chat.bot = Some(h.bot().await);
            }
            "mcp30" => h.mcp_server(30).await,
            _ => {}
        }
        assert_eq!(
            h.say("measure", "MEASURE", &chat).await,
            RunLifecycleState::Completed
        );
        let (tools, context) = h.preamble_bytes(0, "MEASURE");
        let names = h.offered(0);
        println!(
            "MEASURE {kind}: {} tools, tools {} tokens, system+context {} tokens, total {} tokens (bytes/4)\nMEASURE {kind} names: {}",
            names.len(),
            tools / 4,
            context / 4,
            (tools + context) / 4,
            names.join(" ")
        );
        h.close().await;
    }
}

/// Tools that must never be sent only because of the kind of chat.
const HIDDEN: [&str; 6] = [
    "set_chat_title",
    "list_files",
    "create_project",
    "propose_plan",
    "work_ledger",
    "todo",
];

/// Every chat gets the same file, command and agent tools; the project only
/// decides the folder. Rarely used tools wait behind `tool_search`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_chat_gets_one_tool_set_and_rare_tools_wait_behind_search() {
    let h = Harness::start(false, 1, false).await;
    h.script_model(steps(vec![]));
    let project = h.project().await;
    let mut chat = Chat::ordinary();
    chat.id = 0;
    h.say("plain", "hello", &chat).await;
    chat.project = Some(project);
    h.say("with-project", "hello", &chat).await;
    let (plain, project) = (h.offered(0), h.offered(1));
    assert_eq!(
        plain, project,
        "a project changes the folder, not the tools"
    );
    for name in [
        "file_read",
        "file_patch",
        "command_run",
        "ask_user",
        "todo_write",
        "web_fetch",
        "browser",
        "subagent_start",
        "subagent_list",
        "subagent_stop",
        "subagent_message",
        "tool_search",
    ] {
        assert!(has(&plain, name), "{name} missing from {plain:?}");
    }
    assert!(
        !has(&plain, "exec"),
        "scripting is off by default: {plain:?}"
    );
    for name in HIDDEN.into_iter().chain([
        "list_projects",
        "create_task",
        "set_chat_project",
        "glob",
        "grep",
    ]) {
        assert!(!has(&plain, name), "{name} must not be sent: {plain:?}");
    }
    h.close().await;
}

/// Bots load project tools directly; a catalog over 40 stays behind search.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bots_load_tools_directly_unless_the_catalog_is_large() {
    for (count, direct) in [(30, true), (45, false)] {
        let h = Harness::start(false, 1, false).await;
        h.script_model(steps(vec![]));
        h.mcp_server(count).await;
        let mut chat = Chat::ordinary();
        chat.id = 0;
        chat.bot = Some(h.bot().await);
        h.say("bot", "hello", &chat).await;
        let names = h.offered(0);
        for name in ["set_chat_project", "list_projects", "create_task"] {
            assert!(has(&names, name), "{name} missing for a bot: {names:?}");
        }
        let installed = names.iter().filter(|n| n.starts_with("mcp_")).count();
        assert_eq!(installed, if direct { count } else { 0 }, "{count} tools");
        assert_eq!(has(&names, "tool_search"), !direct);
        h.close().await;
    }
}

/// A bot set to "Ask first" asks before it changes a file, runs the change on
/// Allow and skips it on Deny.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_ask_first_bot_asks_before_it_writes() {
    let h = Harness::start(false, 1, false).await;
    let project = h.project().await;
    use kanto_contracts::bots::{BotAskAnswer, BotScope};
    let bot = h.bot_with_asks(vec![BotScope::AllProjects]).await;
    for (run, file, choice) in [
        ("allow", "allowed.txt", "Allow"),
        ("deny", "denied.txt", "Deny"),
    ] {
        h.script_model(steps(vec![(
            "file_patch",
            json!({"patch":format!("*** Add File: {file}\n+hello")}),
        )]));
        let mut chat = Chat::ordinary();
        chat.id = 0;
        chat.project = Some(project.clone());
        chat.bot = Some(bot.clone());
        h.send(run, "write a note", &chat).await;
        let mut asks = Vec::new();
        until!(h, "the bot ask", {
            asks = crate::storage::db::queries::runs::bot_asks::pending_for_principal(
                h.database(),
                h.caller.principal().user_id(),
                10,
            )
            .await
            .unwrap();
            !asks.is_empty()
        });
        assert_eq!(asks.len(), 1);
        let id = &asks[0].ask.id;
        let allow = choice == "Allow";
        crate::runs::bot_asks::answer(&h.resources, &h.caller, id, allow)
            .await
            .unwrap();
        crate::runs::bot_asks::answer(&h.resources, &h.caller, id, !allow)
            .await
            .unwrap();
        assert!(crate::runs::events::events_after(h.database(), run, 0).await.unwrap().iter().any(
            |(_, event)| matches!(event, kanto_contracts::runs::AgentEvent::BotAskUpdated { outcome: Some(answer), .. }
                if *answer == if allow { BotAskAnswer::Allowed } else { BotAskAnswer::DeniedByYou })
        ));
        assert_eq!(h.finish(run).await, RunLifecycleState::Completed);
        let written = h.fixture.root.join("project").join(file).exists();
        let results = tool_results(h.turns().last().unwrap());
        assert_eq!(written, choice == "Allow", "{results:?}");
        assert_eq!(
            results[0].contains("didn't allow"),
            choice == "Deny",
            "{results:?}"
        );
    }
    h.close().await;
}

/// `tool_search` lists matches, loads them for the rest of the chat, and the
/// chat keeps them in its next run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tool_search_loads_tools_and_the_chat_keeps_them() {
    let h = Harness::start(false, 1, false).await;
    h.mcp_server(30).await;
    h.script_model(steps(vec![("tool_search", json!({"query":"fixture"}))]));
    let mut chat = Chat::ordinary();
    chat.id = 0;
    assert_eq!(
        h.say("search", "hello", &chat).await,
        RunLifecycleState::Completed
    );
    let mcp = |names: &[String]| names.iter().filter(|n| n.starts_with("mcp_")).count();
    assert_eq!(mcp(&h.offered(0)), 0, "installed tools start deferred");
    let after = h.offered(1);
    assert!(
        mcp(&after) > 0,
        "matches are offered from the next turn: {after:?}"
    );
    let listing = tool_results(&h.turns()[1]).remove(0);
    assert!(listing.contains("Fixture server"), "{listing}");
    assert!(listing.contains("loaded"), "{listing}");
    let loaded = crate::storage::db::queries::conversations::chat_tools::loaded_tools(
        h.database(),
        h.chat_id().await,
    )
    .await
    .unwrap();
    assert_eq!(loaded.len(), mcp(&after));
    // A later message in the same chat starts with the tools already loaded.
    chat.id = h.chat_id().await;
    h.script_model(steps(vec![]));
    h.say("later", "and again", &chat).await;
    let later = h.offered(2);
    assert_eq!(mcp(&later), mcp(&after));
    h.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn oversized_tool_search_does_not_load_tools() {
    let h = Harness::start(false, 1, false).await;
    h.mcp_server(30).await;
    h.script_model(steps(vec![(
        "tool_search",
        json!({"query":"fixture ".repeat(33)}),
    )]));
    let mut chat = Chat::ordinary();
    chat.id = 0;
    assert_eq!(
        h.say("oversized-search", "hello", &chat).await,
        RunLifecycleState::Completed
    );
    let listing = tool_results(&h.turns()[1]).remove(0);
    assert!(
        listing.contains("Tool-search query exceeds its bound."),
        "{listing}"
    );
    let loaded = crate::storage::db::queries::conversations::chat_tools::loaded_tools(
        h.database(),
        h.chat_id().await,
    )
    .await
    .unwrap();
    assert!(loaded.is_empty(), "{loaded:?}");
    h.close().await;
}

/// An installed tool is found by the name its server gave it, not only by the
/// digest the model sees.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tool_search_finds_a_tool_by_its_own_name() {
    let h = Harness::start(false, 1, false).await;
    h.mcp_server(30).await;
    h.script_model(steps(vec![("tool_search", json!({"query":"tool_7"}))]));
    let mut chat = Chat::ordinary();
    chat.id = 0;
    assert_eq!(
        h.say("by-name", "hello", &chat).await,
        RunLifecycleState::Completed
    );
    let listing = tool_results(&h.turns()[1]).remove(0);
    assert!(listing.contains("tool_7"), "{listing}");
    assert!(!listing.contains("No tool matches"), "{listing}");
    h.close().await;
}

/// A broad search that matches more than one page moves on when repeated.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repeating_a_broad_search_lists_the_rest() {
    let h = Harness::start(false, 1, false).await;
    h.mcp_server(30).await;
    h.script_model(steps(vec![
        ("tool_search", json!({"query":"fixture"})),
        ("tool_search", json!({"query":"fixture"})),
    ]));
    let mut chat = Chat::ordinary();
    chat.id = 0;
    assert_eq!(
        h.say("pages", "hello", &chat).await,
        RunLifecycleState::Completed
    );
    let mcp = |names: &[String]| names.iter().filter(|n| n.starts_with("mcp_")).count();
    assert!(mcp(&h.offered(1)) < 30, "the first page is not everything");
    assert_eq!(mcp(&h.offered(2)), 30, "the second search loads the rest");
    h.close().await;
}

/// Words in the user's message never add a tool.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn words_in_the_message_do_not_change_the_tools() {
    let h = Harness::start(false, 1, false).await;
    h.script_model(steps(vec![]));
    let mut chat = Chat::ordinary();
    chat.id = 0;
    h.say("neutral", "hello", &chat).await;
    h.say(
        "words",
        "Create a project and a task, list my projects, set the chat title, keep a goal and a todo ledger, run a background job, plan it",
        &chat,
    )
    .await;
    assert_eq!(h.offered(0), h.offered(1));
    h.close().await;
}

/// A chat without a project works in its own scratch folder, at the chat's
/// access level, and that folder is not a project.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_without_a_project_works_in_its_own_scratch_folder() {
    let h = Harness::start(false, 1, false).await;
    h.script_model(steps(vec![
        (
            "file_patch",
            json!({"patch":"*** Add File: note.txt\n+hello"}),
        ),
        ("tool_search", json!({"query":"glob"})),
        ("glob", json!({"pattern":"*"})),
        ("file_read", json!({"path":"note.txt"})),
    ]));
    let mut chat = Chat::ordinary();
    chat.id = 0;
    assert_eq!(
        h.say("scratch", "write a note", &chat).await,
        RunLifecycleState::Completed
    );
    let results = tool_results(h.turns().last().unwrap());
    assert!(results[2].contains("note.txt"), "{results:?}");
    assert!(results[3].contains("hello"), "{results:?}");
    let folder: String = sqlx::query_scalar(
        "select path from workspaces where id in (select workspace_id from scratch_folders)",
    )
    .fetch_one(h.database().sqlite_pool().unwrap())
    .await
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(format!("{folder}/note.txt")).unwrap(),
        "hello\n"
    );
    let projects = crate::projects::Projects::new(h.database().clone())
        .list(h.caller.principal())
        .await
        .unwrap();
    assert!(projects.is_empty(), "the scratch folder is not a project");

    // Read-only access still reads and lists but cannot write.
    let h2 = Harness::start(false, 1, false).await;
    // glob is called by name without a search first; that loads it.
    h2.script_model(steps(vec![
        (
            "file_patch",
            json!({"patch":"*** Add File: note.txt\n+hello"}),
        ),
        ("glob", json!({"pattern":"*"})),
    ]));
    chat.scope = AccessScope::ReadOnly;
    assert_eq!(
        h2.say("readonly", "write a note", &chat).await,
        RunLifecycleState::Completed
    );
    let results = tool_results(h2.turns().last().unwrap());
    assert!(!results[1].contains("no project folder"), "{results:?}");
    assert!(!results[1].contains("not declared"), "{results:?}");
    let folder: String = sqlx::query_scalar(
        "select path from workspaces where id in (select workspace_id from scratch_folders)",
    )
    .fetch_one(h2.database().sqlite_pool().unwrap())
    .await
    .unwrap();
    assert!(!std::path::Path::new(&format!("{folder}/note.txt")).exists());
    h2.close().await;
    h.close().await;
}

/// The app names a new chat once, with a side request that carries no tools and
/// runs beside the first answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_chat_is_named_once_after_its_first_exchange() {
    let h = Harness::start(false, 1, false).await;
    h.script_model(steps(vec![]));
    let mut chat = Chat::ordinary();
    chat.id = 0;
    h.say("first", "Plan my garden layout", &chat).await;
    let id = h.chat_id().await;
    for _ in 0..100 {
        if h.title(id).await == "Garden Layout Plan" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(h.title(id).await, "Garden Layout Plan");
    let titles = |h: &Harness| {
        h.script
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|input| is_title(input))
            .cloned()
            .collect::<Vec<_>>()
    };
    let requests = titles(&h);
    assert_eq!(requests.len(), 1);
    assert!(
        names_of(&requests[0]).is_empty(),
        "a title request sends no tools"
    );
    chat.id = id;
    h.say("second", "Something else", &chat).await;
    assert_eq!(titles(&h).len(), 1, "later messages do not rename the chat");
    assert_eq!(h.title(id).await, "Garden Layout Plan");
    h.close().await;
}

/// Off sends the ordinary tools; On adds `exec` to them; Only sends
/// only `exec`, with compact JavaScript signatures
/// inside. A read-only chat can still script, since each inner call is checked
/// as usual. Needs codemode, which provides `exec`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scripting_modes_shape_the_tool_list() {
    let h = Harness::start(false, 1, false).await;
    h.script_model(steps(vec![]));
    let mut chat = Chat::ordinary();
    chat.id = 0;
    for (mode, run) in [
        (Codemode::Off, "off"),
        (Codemode::On, "on"),
        (Codemode::Only, "only"),
    ] {
        h.set_scripting(mode).await;
        h.say(run, "hello", &chat).await;
    }
    let (off, on, only) = (h.offered(0), h.offered(1), h.offered(2));
    assert!(
        !has(&off, "exec") && has(&off, "file_read"),
        "{:?}",
        h.request_log()
    );
    assert!(
        has(&on, "exec") && has(&on, "file_read") && has(&on, "file_patch"),
        "{:?}",
        h.request_log()
    );
    // Questions and presentation are host calls inside the script too.
    assert_eq!(only, ["exec"]);
    let describe = |n: usize| {
        h.turns()[n]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["function"]["name"] == "exec")
            .map(|tool| tool["function"]["description"].as_str().unwrap().to_owned())
    };
    assert!(describe(0).is_none());
    let (on_text, only_text) = (describe(1).unwrap(), describe(2).unwrap());
    assert!(on_text.contains("JavaScript"));
    assert!(!on_text.contains("\"name\":\"file_read\""));
    assert!(only_text.contains("file.read("));
    assert!(!only_text.contains("file.grep("));

    // A read-only chat can script too; its inner calls keep the read-only checks.
    h.set_scripting(Codemode::On).await;
    h.script_model(steps(vec![]));
    chat.scope = AccessScope::ReadOnly;
    h.say("readonly-on", "hello", &chat).await;
    let turns = h.turns();
    assert!(has(&names_of(&turns[3]), "exec"), "{:?}", h.request_log());
    assert!(
        has(&names_of(&turns[3]), "file_read"),
        "{:?}",
        h.request_log()
    );
    h.close().await;
}

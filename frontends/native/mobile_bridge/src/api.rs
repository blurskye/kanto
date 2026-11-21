//! Functions the Flutter app calls. Each one runs its work on the bridge runtime
//! and delegates to the module that owns the behavior; the types here are the
//! values Dart receives.

use crate::frb_generated::StreamSink;
use crate::{
    accounts, agents, attachments, attention, chats, composer, context_memory, devices,
    diagnostics, events, general, machines, model_settings, pools, preferences, quota, runtime,
    tool_policy,
};

/// A paired runtime. `id` identifies the pairing in later calls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineSummary {
    pub id: String,
    pub label: String,
    pub is_default: bool,
}

/// Facts reported by the selected runtime, not by this phone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineDetails {
    pub machine_id: String,
    pub runtime_id: String,
    pub machine_name: Option<String>,
    pub platform: Option<String>,
    pub paired_device_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatSummary {
    pub id: i64,
    pub title: String,
    /// The run the runtime reports as active in this chat, if any.
    pub running_run_id: Option<String>,
    /// The bots in this chat, lead first. Empty for a plain chat.
    pub bot_ids: Vec<String>,
    /// Unix seconds it last moved, when the machine says.
    pub updated_at: Option<i64>,
    pub status: Option<PhoneRowStatus>,
    pub bot_status: Option<PhoneRowStatus>,
    pub seen_through: Option<i64>,
    pub last_message_id: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhoneRowStatus {
    Ask,
    Question,
    Limited,
    Working,
    Failed,
    Done,
    Idle,
}

pub async fn mark_chat_seen(machine_id: String, chat_id: i64, through: i64) -> Result<(), String> {
    runtime::run(chats::mark_seen(machine_id, chat_id, through)).await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectGroup {
    /// None groups the chats that belong to no project.
    pub project_id: Option<i64>,
    pub title: String,
    pub chats: Vec<ChatSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatSidebar {
    pub revision: i64,
    pub groups: Vec<ProjectGroup>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolState {
    Running,
    Succeeded,
    Failed,
    Interrupted,
    Cancelled,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    Error,
    Compaction,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptKind {
    Choice,
    Text,
    Number,
    Checkbox,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhoneQuestionStatus {
    Pending,
    Answered,
    Dismissed,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionPrompt {
    pub text: String,
    pub header: Option<String>,
    pub kind: PromptKind,
    pub options: Vec<String>,
    pub multi_select: bool,
    pub allow_other: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffFile {
    pub path: String,
    pub lines: Vec<DiffLine>,
    pub newline_note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentChunk {
    pub bytes: Vec<u8>,
    pub total: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub old_line: Option<i64>,
    pub new_line: Option<i64>,
    /// "context", "remove", or "add".
    pub kind: String,
    pub text: String,
}

/// One row of a chat, identified by `id`. Rows keep their id for the life of the
/// chat, so updates can name the row they change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatRow {
    User {
        id: String,
        text: String,
        attachments: Vec<AttachmentInfo>,
        steered: bool,
    },
    Assistant {
        id: String,
        text: String,
        streaming: bool,
        final_answer: bool,
    },
    Thinking {
        id: String,
        text: String,
        streaming: bool,
    },
    /// The Compressed view's one line for a stretch of tool calls up to the next
    /// text; thinking does not end a stretch. Its members follow it with `in_group`
    /// set. The other views hide this row and show the members.
    ToolGroup {
        id: String,
        /// "Read 2 files, ran 1 shell command"; a script counts as the calls it made.
        summary: String,
        failed: i64,
        count: i64,
        /// A call of the stretch is still working.
        running: bool,
    },
    Tool {
        id: String,
        title: String,
        target: Option<String>,
        state: ToolState,
        details: String,
        /// Exact result received for this call, separate from the expanded details.
        output: Option<String>,
        files: Vec<DiffFile>,
        /// How long the call ran, from the runtime; None while it has no time yet.
        duration_ms: Option<u64>,
        in_group: bool,
        /// A call that remains inspectable even when the turn's work is folded.
        activity_pinned: Option<bool>,
        /// A call a loaded script made. The Script view shows it in the script's card.
        script_call: bool,
        /// For a codemode `exec` call: its script, the calls it made and its output.
        script: Option<ToolScript>,
    },
    Notice {
        id: String,
        text: String,
        kind: NoticeKind,
        failed_run: Option<FailedRunNotice>,
    },
    UsageLimit {
        id: String,
        limit: PhoneUsageLimit,
    },
    Retry {
        id: String,
        delay_ms: u32,
        attempt: u32,
        max: u32,
    },
    Question {
        id: String,
        question_id: String,
        run_id: String,
        prompts: Vec<QuestionPrompt>,
        status: PhoneQuestionStatus,
        answers: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneUsageLimit {
    pub run_id: String,
    pub provider: String,
    pub resets_at: Option<i64>,
    pub resume_at_reset: bool,
    pub resumed_at_reset: bool,
    pub resumed_account: Option<String>,
    pub successor_run_id: Option<String>,
    pub can_resume: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneUsageAccount {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailedRunNotice {
    pub run_id: String,
    pub retry_allowed: bool,
}

/// A codemode script as the Script view shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolScript {
    pub code: String,
    /// Exact recorded source; absent if only a size marker was supplied.
    pub source: Option<String>,
    /// What the script returned, or its error.
    pub output: String,
    /// Exact script result, including its trailing whitespace.
    pub result: Option<String>,
    pub calls: Vec<ScriptCall>,
    /// The calls are rows of this chat. The Tools view then shows them in place of
    /// the script; a script whose calls are not loaded keeps its own row.
    pub recorded: bool,
}

/// One tool call a script made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptCall {
    /// The script's own name for it, such as `shell.execute`.
    pub name: String,
    pub target: String,
    pub failed: bool,
    pub pending: bool,
    pub duration_ms: Option<u64>,
    /// The first line of a failed call's output.
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveRun {
    pub run_id: String,
    /// Events after this sequence are not in `rows`; watch the run from here.
    pub replay_after: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatHistory {
    pub rows: Vec<ChatRow>,
    /// Pass to `earlier_rows` to load the page above `rows`.
    pub next_before: Option<i64>,
    pub active_run: Option<ActiveRun>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EarlierRows {
    pub rows: Vec<ChatRow>,
    pub next_before: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowAppend {
    pub id: String,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunOutcome {
    Completed,
    Cancelled,
    Interrupted,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunStatus {
    Running,
    /// The connection dropped. The bridge retries from the last event it applied.
    Reconnecting {
        reason: String,
    },
    /// Retries stopped. The run may still be going; reopen the chat to see it.
    Lost {
        reason: String,
    },
    /// The run settled durably.
    Ended {
        outcome: RunOutcome,
    },
}

/// A batch of changes to one run's rows. `order` covers the run's rows only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunUpdate {
    pub run_id: String,
    pub last_sequence: i64,
    pub order: Option<Vec<String>>,
    pub rows: Vec<ChatRow>,
    pub appends: Vec<RowAppend>,
    pub status: RunStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftState {
    pub text: String,
    pub revision: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendOutcome {
    pub run_id: String,
    /// The draft revision the runtime now holds for this chat.
    pub draft_revision: i64,
    /// True when the sent text was taken out of the saved draft.
    pub draft_consumed: bool,
    /// True when the runtime already had this submission from an earlier attempt.
    /// The run exists, so the caller reloads the chat instead of watching a new run.
    pub reconciled: bool,
}

/// Records the app's private files directory, read from the Android Activity.
/// Pairings and saved machines live under it.
pub fn init_app_files(path: String) -> Result<(), String> {
    machines::init_app_files(path)
}

pub fn paired_machines() -> Result<Vec<MachineSummary>, String> {
    machines::paired()
}

pub async fn machine_details(machine_id: String) -> Result<MachineDetails, String> {
    runtime::run(async move {
        let details = machines::machine_details(machine_id).await?;
        Ok(MachineDetails {
            machine_id: details.machine_id,
            runtime_id: details.runtime_id,
            machine_name: details.machine_name,
            platform: details.platform,
            paired_device_count: details.paired_device_count,
        })
    })
    .await
}

pub async fn pair_machine(ticket: String) -> Result<MachineSummary, String> {
    runtime::run(machines::pair(ticket)).await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotInfo {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub avatar_seed: String,
    pub instructions: String,
    pub agent_id: String,
    pub model_selection: Option<PhoneModelSelection>,
    pub provider: String,
    pub model: String,
    pub effort: String,
    /// Where its commands and file tools run.
    pub engine: BotEngine,
    pub ask_first: Vec<String>,
    /// Saved secret names its runs may use. Values never leave the machine.
    pub secrets: Vec<String>,
    pub projects: BotProjects,
    pub revision: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotPoolChoice {
    pub selection: PhoneModelSelection,
    pub label: String,
    pub available: bool,
}

pub async fn bot_pool_choices(machine_id: String) -> Result<Vec<BotPoolChoice>, String> {
    runtime::run(crate::bots::pool_choices(machine_id)).await
}

/// Where a bot's commands run, with only that engine's own fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BotEngine {
    Host,
    Sandbox {
        network: bool,
    },
    Container {
        image: String,
        network: bool,
    },
    VirtualMachine {
        image: BotVmImage,
        cpus: u8,
        memory_mb: u32,
    },
    Remote {
        host: String,
        port: u16,
        user: String,
        /// The saved secret holding the ssh key, by name.
        key_secret: String,
    },
}

/// The disk a bot's virtual machine starts from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BotVmImage {
    Debian,
    Arch,
    File { path: String },
}

/// Which projects a bot may use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BotProjects {
    /// Exactly these projects, each live or in the bot's own copy.
    Chosen { grants: Vec<BotGrant> },
    /// Every current and future project; `copy` decides live or copy for all.
    All { copy: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotGrant {
    /// A registered project directory's id.
    pub project_id: String,
    /// Works in the real folder rather than its own copy.
    pub live: bool,
}

/// The plain words for an engine: its name, the line the bot's prompt gets, and
/// what stops it from being saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotEngineText {
    pub label: String,
    pub prompt_line: String,
    pub problem: Option<String>,
}

#[flutter_rust_bridge::frb(sync)]
pub fn bot_engine_text(engine: BotEngine) -> BotEngineText {
    crate::bots::engine_text(engine)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotScopeRow {
    pub key: String,
    pub title: String,
    pub meta: String,
}

#[flutter_rust_bridge::frb(sync)]
pub fn bot_scope_rows(
    projects: BotProjects,
    secrets: Vec<String>,
    directories: Vec<ProjectChoice>,
) -> Vec<BotScopeRow> {
    crate::bots::scope_rows(projects, &secrets, &directories)
}

/// The projects a bot can be given: this machine's registered project directories.
pub async fn bot_projects(machine_id: String) -> Result<Vec<ProjectChoice>, String> {
    runtime::run(crate::bots::project_choices(machine_id)).await
}

pub async fn list_bots(machine_id: String) -> Result<Vec<BotInfo>, String> {
    runtime::run(crate::bots::list(machine_id)).await
}
pub async fn save_bot(machine_id: String, bot: BotInfo) -> Result<BotInfo, String> {
    runtime::run(crate::bots::save(machine_id, bot)).await
}
pub async fn delete_bot(machine_id: String, id: String) -> Result<(), String> {
    runtime::run(crate::bots::delete(machine_id, id)).await
}
pub async fn bot_thread(machine_id: String, id: String) -> Result<i64, String> {
    runtime::run(crate::bots::thread(machine_id, id)).await
}

/// The last thing said in a chat a bot row or group row opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatestWords {
    pub chat_id: i64,
    /// The bot whose own newest chat this is; `None` for a group chat.
    pub bot_id: Option<String>,
    /// The newest message you or a bot wrote, on one line; empty when nothing was.
    pub preview: String,
}

/// Each bot's own newest chat and every chat with more than one bot, with the
/// last thing said in it. A bot without a chat is absent.
pub async fn latest_words(machine_id: String) -> Result<Vec<LatestWords>, String> {
    runtime::run(crate::bots::latest(machine_id)).await
}

/// What one bot changed in its own copy of a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotChangeInfo {
    pub bot_id: String,
    pub project_id: String,
    /// The bot's copy folder.
    pub path: String,
    /// True for a git worktree copy, the only kind that can be merged.
    pub worktree: bool,
    pub branch: Option<String>,
    pub files: u32,
    pub added: u32,
    pub removed: u32,
    /// The first six changed files.
    pub paths: Vec<String>,
    pub chat_id: Option<i64>,
    /// Unix seconds of the newest change.
    pub updated_at: i64,
}

pub async fn list_bot_changes(machine_id: String) -> Result<Vec<BotChangeInfo>, String> {
    runtime::run(crate::bots::changes(machine_id)).await
}
pub async fn discard_bot_changes(
    machine_id: String,
    bot_id: String,
    project_id: String,
) -> Result<(), String> {
    runtime::run(crate::bots::discard_changes(machine_id, bot_id, project_id)).await
}
/// Merges the copy into the project and returns a sentence saying what landed.
pub async fn merge_bot_changes(
    machine_id: String,
    bot_id: String,
    project_id: String,
) -> Result<String, String> {
    runtime::run(crate::bots::merge_changes(machine_id, bot_id, project_id)).await
}

/// Put another bot in a chat. Returns the chat's bot ids, lead first.
pub async fn add_chat_bot(
    machine_id: String,
    chat_id: i64,
    bot_id: String,
) -> Result<Vec<String>, String> {
    runtime::run(crate::bots::add_to_chat(machine_id, chat_id, bot_id)).await
}
/// Take a bot out of a chat. Returns the chat's bot ids afterwards.
pub async fn remove_chat_bot(
    machine_id: String,
    chat_id: i64,
    bot_id: String,
) -> Result<Vec<String>, String> {
    runtime::run(crate::bots::remove_from_chat(machine_id, chat_id, bot_id)).await
}
pub async fn edit_chat(
    machine_id: String,
    chat_id: i64,
    expected_title: String,
    project_id: Option<i64>,
    title: Option<String>,
    last_message_id: i64,
) -> Result<(), String> {
    runtime::run(chats::edit(
        machine_id,
        chat_id,
        expected_title,
        project_id,
        title,
        last_message_id,
    ))
    .await
}
pub async fn chat_last_message(machine_id: String, chat_id: i64) -> Result<i64, String> {
    runtime::run(chats::last_message(machine_id, chat_id)).await
}
pub async fn move_chat(
    machine_id: String,
    chat_id: i64,
    project_id: Option<i64>,
    expected_project_id: Option<i64>,
) -> Result<(), String> {
    runtime::run(chats::move_to(
        machine_id,
        chat_id,
        project_id,
        expected_project_id,
    ))
    .await
}
pub async fn place_chat(
    machine_id: String,
    chat_id: i64,
    anchor_id: i64,
    after: bool,
    revision: i64,
) -> Result<i64, String> {
    runtime::run(chats::place(
        machine_id, chat_id, anchor_id, after, revision,
    ))
    .await
}
pub async fn fork_chat(
    machine_id: String,
    chat_id: i64,
    message_id: i64,
) -> Result<ChatSummary, String> {
    runtime::run(chats::fork(machine_id, chat_id, message_id)).await
}
pub async fn attachment_chunk(
    machine_id: String,
    chat_id: i64,
    id: String,
    offset: u64,
) -> Result<AttachmentChunk, String> {
    runtime::run(attachments::chunk(machine_id, chat_id, id, offset)).await
}

pub async fn attachment_preview(
    machine_id: String,
    chat_id: i64,
    id: String,
    expanded: bool,
) -> Result<Option<Vec<u8>>, String> {
    runtime::run(attachments::preview(machine_id, chat_id, id, expanded)).await
}

pub async fn create_project(machine_id: String, title: String) -> Result<i64, String> {
    runtime::run(chats::create_project(machine_id, title)).await
}

pub async fn list_chats(machine_id: String) -> Result<Vec<ProjectGroup>, String> {
    Ok(chat_sidebar(machine_id).await?.groups)
}

pub async fn chat_sidebar(machine_id: String) -> Result<ChatSidebar, String> {
    runtime::run(chats::list(machine_id)).await
}

pub async fn create_chat(machine_id: String, project_id: Option<i64>) -> Result<i64, String> {
    runtime::run(chats::create(machine_id, project_id)).await
}

/// Recognizes the same goal syntax as the other apps.
#[flutter_rust_bridge::frb(sync)]
pub fn parse_goal_command(text: String) -> Option<GoalIntent> {
    chats::parse_goal(&text)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GoalIntent {
    Show,
    Set { value: String },
    Clear,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatGoal {
    pub chat_id: i64,
    pub revision: i64,
    pub value: Option<String>,
}

/// Chat zero is unsent. Only Set creates it, and returns its assigned chat id.
pub async fn apply_chat_goal(
    machine_id: String,
    chat_id: i64,
    intent: GoalIntent,
    expected_revision: Option<i64>,
) -> Result<ChatGoal, String> {
    runtime::run(chats::apply_goal(
        machine_id,
        chat_id,
        intent,
        expected_revision,
    ))
    .await
}

pub async fn open_chat(machine_id: String, chat_id: i64) -> Result<ChatHistory, String> {
    runtime::run(chats::open(machine_id, chat_id)).await
}

pub async fn read_chat_usage_limit(
    machine_id: String,
    chat_id: i64,
    run_id: String,
) -> Result<PhoneUsageLimit, String> {
    runtime::run(chats::read_usage_limit(machine_id, chat_id, run_id)).await
}

pub async fn set_chat_resume_at_reset(
    machine_id: String,
    chat_id: i64,
    run_id: String,
    on: bool,
) -> Result<PhoneUsageLimit, String> {
    runtime::run(chats::set_resume_at_reset(machine_id, chat_id, run_id, on)).await
}

pub async fn chat_usage_accounts(
    machine_id: String,
    chat_id: i64,
    run_id: String,
) -> Result<Vec<PhoneUsageAccount>, String> {
    runtime::run(chats::usage_accounts(machine_id, chat_id, run_id)).await
}

pub async fn resume_chat_on_account(
    machine_id: String,
    chat_id: i64,
    run_id: String,
    account_id: String,
) -> Result<PhoneUsageLimit, String> {
    runtime::run(chats::resume_on_account(
        machine_id, chat_id, run_id, account_id,
    ))
    .await
}

pub async fn earlier_rows(
    machine_id: String,
    chat_id: i64,
    before: i64,
) -> Result<EarlierRows, String> {
    runtime::run(chats::earlier(machine_id, chat_id, before)).await
}

pub async fn load_draft(machine_id: String, chat_id: i64) -> Result<DraftState, String> {
    runtime::run(chats::load_draft(machine_id, chat_id)).await
}

pub async fn save_draft(
    machine_id: String,
    chat_id: i64,
    expected_revision: i64,
    text: String,
) -> Result<DraftState, String> {
    runtime::run(chats::save_draft(
        machine_id,
        chat_id,
        expected_revision,
        text,
    ))
    .await
}

/// Saves the draft at `draft_revision`, then submits `text` as a new run.
/// Sends the composer's text. `attachment_ids` are the files uploaded for it,
/// referenced by the run as the web's send does.
pub async fn send_message(
    machine_id: String,
    chat_id: i64,
    text: String,
    draft_revision: i64,
    attachment_ids: Vec<String>,
    speed: String,
    bot_id: Option<String>,
) -> Result<SendOutcome, String> {
    runtime::run(chats::send(
        machine_id,
        chat_id,
        text,
        draft_revision,
        attachment_ids,
        speed,
        bot_id,
        None,
    ))
    .await
}

/// Submits a queued message without writing or consuming the composer's draft.
pub async fn send_queued_message(
    machine_id: String,
    chat_id: i64,
    text: String,
    attachment_ids: Vec<String>,
    speed: String,
    bot_id: Option<String>,
    client_id: String,
) -> Result<SendOutcome, String> {
    runtime::run(chats::send(
        machine_id,
        chat_id,
        text,
        0,
        attachment_ids,
        speed,
        bot_id,
        Some(client_id),
    ))
    .await
}

/// Retry a failed turn on the selected machine, or look up the same operation
/// without starting a run when `read_only` is true.
pub async fn retry_failed_turn(
    machine_id: String,
    request: String,
    read_only: bool,
) -> Result<String, String> {
    runtime::run(chats::retry_failed_turn(machine_id, request, read_only)).await
}

/// True when accepted, false when there is no active run to steer.
pub async fn steer_chat(
    machine_id: String,
    chat_id: i64,
    text: String,
    attachment_ids: Vec<String>,
    client_id: String,
) -> Result<bool, String> {
    runtime::run(chats::steer(
        machine_id,
        chat_id,
        text,
        attachment_ids,
        client_id,
    ))
    .await
}

pub async fn phone_load_account_model_settings(
    machine_id: String,
    target_json: String,
) -> Result<String, String> {
    runtime::run(crate::model_settings::load_account(machine_id, target_json)).await
}

pub async fn phone_save_account_model_settings(
    machine_id: String,
    request_json: String,
) -> Result<String, String> {
    runtime::run(crate::model_settings::save_account(
        machine_id,
        request_json,
    ))
    .await
}

pub async fn phone_load_model_settings_inheritance(
    machine_id: String,
    target_json: String,
) -> Result<String, String> {
    runtime::run(crate::model_settings::load_inheritance(
        machine_id,
        target_json,
    ))
    .await
}

/// Advanced settings for the exact account and model selected on this machine.
pub async fn load_model_settings(
    machine_id: String,
    model: PhoneModelSelection,
    chat_id: Option<i64>,
) -> Result<ModelSettingsPage, String> {
    runtime::run(model_settings::load(machine_id, model, chat_id)).await
}

/// Saves the Advanced page's form.
pub async fn save_model_settings(
    machine_id: String,
    request: ModelSettingsSave,
) -> Result<(), String> {
    runtime::run(model_settings::save(machine_id, request)).await
}

/// `selected[i]` lists the chosen option indexes of question `i`; `other[i]` holds
/// its typed answer, checkbox value or "other" text. Both follow the question order.
pub async fn answer_bot_ask(machine_id: String, ask_id: String, allow: bool) -> Result<(), String> {
    use kanto_client::bots::BotConnection;
    crate::machines::connection(&machine_id)?
        .answer_bot_ask(ask_id, allow)
        .await
        .map_err(|_| "Couldn't answer the request. Try again.".into())
}

pub async fn answer_question(
    machine_id: String,
    chat_id: i64,
    question_id: String,
    selected: Vec<Vec<u32>>,
    other: Vec<String>,
) -> Result<(), String> {
    runtime::run(chats::answer(
        machine_id,
        chat_id,
        question_id,
        selected,
        other,
    ))
    .await
}

pub async fn dismiss_question(
    machine_id: String,
    run_id: String,
    question_id: String,
) -> Result<bool, String> {
    runtime::run(chats::dismiss(machine_id, run_id, question_id)).await
}

pub async fn stop_run(machine_id: String, run_id: String) -> Result<(), String> {
    runtime::run(chats::stop(machine_id, run_id)).await
}

/// Cancellation of an observer only, never of the authoritative run.
#[flutter_rust_bridge::frb(opaque)]
pub struct RunWatch {
    cancelled: tokio::sync::watch::Sender<bool>,
}

#[flutter_rust_bridge::frb(sync)]
pub fn new_run_watch() -> RunWatch {
    RunWatch {
        cancelled: tokio::sync::watch::channel(false).0,
    }
}

#[flutter_rust_bridge::frb(sync)]
pub fn cancel_run_watch(watch: &RunWatch) {
    watch.cancelled.send_replace(true);
}

/// Streams a run's rows until it settles or this observer is cancelled.
pub async fn watch_run(
    machine_id: String,
    chat_id: i64,
    run_id: String,
    after_sequence: i64,
    watch: &RunWatch,
    sink: StreamSink<RunUpdate>,
) {
    let cancelled = watch.cancelled.subscribe();
    runtime::run_until_done(runtime::until_cancelled(
        cancelled,
        chats::watch_run(machine_id, chat_id, run_id, after_sequence, sink),
    ))
    .await
}

/// Stops listening to one machine's live changes. The machine is unaffected.
#[flutter_rust_bridge::frb(opaque)]
pub struct MachineWatch {
    cancelled: tokio::sync::watch::Sender<bool>,
}

#[flutter_rust_bridge::frb(sync)]
pub fn new_machine_watch() -> MachineWatch {
    MachineWatch {
        cancelled: tokio::sync::watch::channel(false).0,
    }
}

#[flutter_rust_bridge::frb(sync)]
pub fn cancel_machine_watch(watch: &MachineWatch) {
    watch.cancelled.send_replace(true);
}

/// An area to read again through the usual machine calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhoneChangeDomain {
    All,
    Accounts,
    Catalog,
    Configuration,
    Pools,
    Usage,
    Extensions,
    Hooks,
    Secrets,
    Machines,
    Sidebar,
    Notifications,
    SavedFiles,
    ToolPolicy,
}

/// A change a machine pushed, or the state of the link to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MachineUpdate {
    /// What needs the owner changed. `count` is how many things wait.
    AttentionChanged {
        count: u32,
    },
    /// A run moved. `status` is its lifecycle word, such as "running" or "failed".
    RunChanged {
        run_id: String,
        chat_id: i64,
        status: String,
        step: Option<String>,
    },
    RunSettled {
        run_id: String,
    },
    WorkersChanged {
        chat_id: i64,
    },
    /// Only the machine and the area that changed; no changed values travel here.
    DataChanged {
        machine_id: String,
        domain: PhoneChangeDomain,
    },
    /// The link dropped and is being retried. The baseline will follow on reconnect.
    Reconnecting {
        reason: String,
    },
    /// The machine refused this device or it is not paired. Nothing more will come.
    Ended {
        reason: String,
    },
}

/// Streams one machine's live changes until the machine refuses this device or this
/// observer is cancelled. Start one per machine the app shows.
pub async fn watch_machine(
    machine_id: String,
    watch: &MachineWatch,
    sink: StreamSink<MachineUpdate>,
) {
    let cancelled = watch.cancelled.subscribe();
    runtime::run_until_done(runtime::until_cancelled(
        cancelled,
        events::watch(machine_id, sink),
    ))
    .await
}

/// An agent the chat can run. `default_effort` is the agent's own effort key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentChoice {
    pub id: String,
    pub name: String,
    pub is_main_agent: bool,
    pub is_subagent: bool,
    pub default_effort: String,
    /// The label of the agent's default effort, as the effort list shows it.
    pub default_effort_label: String,
}

/// One account of a provider. `ready` is the web's Ready status: enabled and
/// not waiting for a claim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountChoice {
    pub id: String,
    pub provider_id: String,
    pub label: String,
    pub ready: bool,
    pub credential_present: bool,
}

/// An effort a model accepts. `key` is what the runtime saves; `label` is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffortOption {
    pub key: String,
    pub label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhoneModelProtocol {
    OpenAiCompatible,
    OpenAiResponses,
    AnthropicMessages,
    AlibabaChatCompletions,
    RadiusMessages,
    ClaudeAgentSdk,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhoneModelSelection {
    Direct {
        provider_id: String,
        account_id: String,
        model_id: String,
        protocol: PhoneModelProtocol,
    },
    PoolAlias {
        pool_id: String,
        alias_id: String,
        revision: i64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelChoice {
    pub id: String,
    pub label: String,
    pub protocol: PhoneModelProtocol,
    pub input_modalities: Option<Vec<String>>,
    pub output_modalities: Option<Vec<String>>,
    pub context_window: Option<u64>,
    pub max_input_tokens: Option<u64>,
    pub max_output_tokens: Option<u64>,
    pub supports_forced_tool_choice: bool,
    /// Default first, then the model's reasoning efforts. Empty when the model
    /// has no reasoning control.
    pub efforts: Vec<EffortOption>,
    pub notice: Option<String>,
    /// The speed variants the model accepts. The Speed row shows when there is more than one.
    pub speed_variants: Vec<SpeedChoice>,
}

/// One speed variant a model accepts, as the phone's Speed menu lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeedChoice {
    /// "default", "normal" or "fast".
    pub key: String,
    pub label: String,
}

/// The advanced model settings as the phone's form holds them. Numbers stay as
/// typed text, so a blank field means the provider default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelSettingsValues {
    pub max_output_tokens: String,
    pub temperature: String,
    pub top_p: String,
    pub presence_penalty: String,
    pub frequency_penalty: String,
    /// One stop sequence per line.
    pub stops: String,
    /// "low", "medium" or "high"; `None` keeps the model's default.
    pub verbosity: Option<String>,
    /// "default", "text", "json" or "schema".
    pub format: String,
    pub schema_name: String,
    pub schema: String,
}

/// The machine, model, account and chat a settings page is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelSettingsTarget {
    pub provider_id: String,
    pub account_id: String,
    pub model_id: String,
    /// `None` when there is no chat yet, so only the model default can change.
    pub chat_id: Option<i64>,
    pub catalog_revision: i64,
}

/// The range of one numeric setting. `default_hint` is shown as a hint, never
/// as the value.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelSettingsLimit {
    pub min: f64,
    pub max: f64,
    pub default_hint: Option<String>,
}

/// The controls a model supports. A control that is `None`, empty or false is
/// not shown.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelSettingsCapabilities {
    /// The largest output limit the model accepts.
    pub max_output_tokens: Option<i64>,
    pub temperature: Option<ModelSettingsLimit>,
    pub top_p: Option<ModelSettingsLimit>,
    pub presence_penalty: Option<ModelSettingsLimit>,
    pub frequency_penalty: Option<ModelSettingsLimit>,
    pub stop_limit: Option<i64>,
    /// The verbosity levels the model accepts, as "low", "medium" or "high".
    pub verbosity: Vec<String>,
    pub text: bool,
    pub json: bool,
    pub json_schema: bool,
}

/// What the Advanced page shows: the model default, this chat's effective
/// settings, and the controls the model supports.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelSettingsPage {
    pub target: ModelSettingsTarget,
    /// The settings revision a save must be based on.
    pub revision: i64,
    /// Whether this chat overrides the model default.
    pub has_chat_override: bool,
    pub model_default: ModelSettingsValues,
    pub effective: ModelSettingsValues,
    pub capabilities: ModelSettingsCapabilities,
}

/// One save from the Advanced page.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelSettingsSave {
    pub target: ModelSettingsTarget,
    pub revision: i64,
    /// True edits the model default; false edits this chat.
    pub scope_model_default: bool,
    /// True clears this chat's override so it follows the model default.
    pub inherit: bool,
    pub values: ModelSettingsValues,
}

/// Conversation models and account facts from the selected machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderModels {
    pub provider_id: String,
    pub logo_svg: Option<String>,
    pub account_id: String,
    pub account_label: String,
    pub ready: bool,
    pub catalog_revision: Option<i64>,
    pub models: Vec<ModelChoice>,
}

/// What a chat may do on its next send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessChoice {
    ReadOnly,
    WorkspaceWrite,
    AutoReview,
    FullAccess,
}

/// An access level and its shared display text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessOption {
    pub choice: AccessChoice,
    pub value: String,
    pub title: String,
    pub hint: String,
    pub short: String,
}

#[flutter_rust_bridge::frb(sync)]
pub fn access_options() -> Vec<AccessOption> {
    use kanto_frontend_shared::presentation::access;

    access::ACCESS_ORDER
        .into_iter()
        .map(|scope| AccessOption {
            choice: composer::access_choice(scope),
            value: scope.as_str().into(),
            title: access::title(scope).into(),
            hint: access::hint(scope).into(),
            short: access::short(scope).into(),
        })
        .collect()
}

/// The agent, model, effort and access a chat runs with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatRuntime {
    pub agent_id: String,
    pub provider_id: String,
    pub model_id: String,
    pub model_selection: Option<PhoneModelSelection>,
    pub effort: String,
    pub access: AccessChoice,
    pub project: Option<ProjectChoice>,
}

/// A project a chat can open in. Its value is "p:" and a saved project's id, or
/// "d:" and a registered directory's id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectChoice {
    pub value: String,
    pub label: String,
    pub project_id: Option<i64>,
    pub directory_id: Option<String>,
    pub path: Option<String>,
}

/// A file the runtime stored for a chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentInfo {
    pub id: String,
    pub name: String,
    pub content_type: String,
    pub size: u64,
}

/// The agents the runtime has configured.
pub async fn agents(machine_id: String) -> Result<Vec<AgentChoice>, String> {
    runtime::run(composer::agents(machine_id)).await
}

/// The accounts of one provider.
pub async fn provider_accounts(
    machine_id: String,
    provider_id: String,
) -> Result<Vec<AccountChoice>, String> {
    runtime::run(composer::provider_accounts(machine_id, provider_id)).await
}

/// The conversation models the model menu lists, provider by provider.
pub async fn model_menu(machine_id: String) -> Result<Vec<ProviderModels>, String> {
    runtime::run(composer::model_menu(machine_id)).await
}

/// The runtime a chat has, or None before it has one.
pub async fn chat_runtime(machine_id: String, chat_id: i64) -> Result<Option<ChatRuntime>, String> {
    runtime::run(composer::chat_runtime(machine_id, chat_id)).await
}

/// Saves the agent, model and effort of a chat.
pub async fn save_chat_runtime(
    machine_id: String,
    chat_id: i64,
    agent_id: String,
    provider_id: String,
    model_id: String,
    effort: String,
    model_selection: Option<PhoneModelSelection>,
) -> Result<(), String> {
    runtime::run(composer::save_chat_runtime(
        machine_id,
        chat_id,
        agent_id,
        provider_id,
        model_id,
        effort,
        model_selection,
    ))
    .await
}

/// Sets the access of a chat for its next send.
pub async fn save_chat_access(
    machine_id: String,
    chat_id: i64,
    access: AccessChoice,
) -> Result<(), String> {
    runtime::run(composer::save_chat_access(machine_id, chat_id, access)).await
}

/// The projects a chat can open in.
pub async fn projects(machine_id: String) -> Result<Vec<ProjectChoice>, String> {
    runtime::run(composer::projects(machine_id)).await
}

/// Opens a project for a chat. An empty value is the default project.
pub async fn open_project(machine_id: String, chat_id: i64, value: String) -> Result<(), String> {
    runtime::run(composer::open_project(machine_id, chat_id, value)).await
}

/// Opens an explicitly chosen directory on the machine, not on the phone.
pub async fn open_project_directory(
    machine_id: String,
    chat_id: Option<i64>,
    path: String,
) -> Result<ProjectChoice, String> {
    runtime::run(composer::open_project_directory(machine_id, chat_id, path)).await
}

/// The line under the greeting, or None when the chat can send.
pub async fn greeting_hint(machine_id: String, chat_id: i64) -> Result<Option<String>, String> {
    runtime::run(composer::greeting_hint(machine_id, chat_id)).await
}

/// Uploads a file picked in the "+" menu into a chat.
pub async fn upload_attachment(
    machine_id: String,
    chat_id: i64,
    name: String,
    content_type: String,
    bytes: Vec<u8>,
) -> Result<AttachmentInfo, String> {
    runtime::run(attachments::upload(
        machine_id,
        chat_id,
        name,
        content_type,
        bytes,
    ))
    .await
}

/// The chat's context window and what its turns have cost, for the sheet's footer.
#[derive(Debug, Clone, PartialEq)]
pub struct ContextUsage {
    /// The input tokens of the chat's latest turn.
    pub used_tokens: u64,
    pub context_window: Option<u64>,
    /// The priced parts of the chat's turns, in dollars. None until one is priced.
    pub cost: Option<f64>,
}

/// The chat's context usage, or None before it has any.
pub async fn context_usage(
    machine_id: String,
    chat_id: i64,
) -> Result<Option<ContextUsage>, String> {
    runtime::run(composer::context_usage(machine_id, chat_id)).await
}

/// Whether the chat has a project workspace, which the terminal and editor need.
pub async fn workspace_ready(machine_id: String, chat_id: i64) -> Result<bool, String> {
    runtime::run(composer::workspace_ready(machine_id, chat_id)).await
}

/// The account a machine reports for this phone's session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountStatus {
    pub username: Option<String>,
    pub has_password: bool,
}

/// This phone's name, and how many machines have not received it yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceProfileInfo {
    pub name: String,
    pub pending: u32,
}

/// This phone's own settings. Saved on this phone only.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct DevicePreferences {
    pub developer_mode: bool,
    pub show_stats: bool,
    pub show_context_injection: bool,
    pub theme: PhoneTheme,
    pub scale: u16,
    pub code_size: u16,
    pub code_font: Option<PhoneCodeFont>,
    pub code_wrap: Option<bool>,
    pub motion: PhoneMotion,
    pub tool_calls: PhoneToolCallView,
    pub thinking: PhoneThinkingView,
    pub expand_reasoning: bool,
    pub confirm_delete: bool,
    pub chat_width: PhoneChatWidth,
    pub codemode_calls: PhoneCodemodeCallView,
    pub send_shortcut: PhoneSendShortcut,
    pub clipboard_copy: bool,
    pub paste_files: Option<bool>,
    pub theme_light: Option<u8>,
    pub theme_dark: Option<u8>,
    pub accent: Option<u32>,
    pub diff_colors: Option<u8>,
    pub compact: Option<bool>,
    pub background: Option<String>,
    pub background_opacity: Option<u8>,
    pub background_effect: Option<String>,
    pub audio_input: Option<String>,
    pub audio_output: Option<String>,
    pub notifications: Option<PhoneNotifications>,
    pub startup_destination: PhoneStartupDestination,
    pub last_chats: Option<Vec<RememberedChat>>,
    pub model_favorites: Option<Vec<PhoneModelSelection>>,
}

/// Only a bundled face or the operating system's monospace face.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PhoneCodeFont {
    System,
    #[serde(rename = "JetBrains Mono")]
    JetBrainsMono,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhoneStartupDestination {
    #[default]
    LastChat,
    NewChat,
    Dashboard,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RememberedChat {
    pub machine_id: String,
    pub chat_id: i64,
}

/// Notification choices saved on this phone, also used by the delivery reader.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PhoneNotifications {
    pub completion: bool,
    pub bot_ask: bool,
    pub question: bool,
    pub failure: bool,
    pub quota: bool,
    pub schedule: bool,
    pub reset_expiry: bool,
    pub sound: bool,
    pub quiet_start: Option<u16>,
    pub quiet_end: Option<u16>,
}

/// Reads committed notifications from the existing authenticated daemon feed.
/// A missing cursor establishes a baseline without replaying old notifications.
pub async fn notification_page(machine_id: String, after: Option<u64>) -> Result<String, String> {
    runtime::run(async move {
        use kanto_client::device_notifications::DeviceNotificationConnection;
        let connection = machines::connection(&machine_id)?;
        let runtime_id = machines::runtime_id(&machine_id, &connection).await?;
        let page = connection
            .notification_page(after)
            .await
            .map_err(machines::describe)?;
        if page.runtime_id != runtime_id {
            return Err("The notification feed belongs to another machine.".into());
        }
        serde_json::to_string(&page).map_err(machines::describe)
    })
    .await
}

/// Which app theme the phone uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PhoneTheme {
    System,
    Light,
    Dark,
}

/// Whether the app's animations are reduced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PhoneMotion {
    System,
    /// Animations are shortened.
    Reduced,
    /// Animations play in full.
    Full,
}

/// How a run of tool calls is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhoneToolCallView {
    Full,
    Minimal,
    Compressed,
}

/// How received thinking is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhoneThinkingView {
    Compressed,
    Compact,
    Full,
}

/// How wide the phone's conversation column can grow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhoneChatWidth {
    Reading,
    Wide,
}

/// How a codemode call is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhoneCodemodeCallView {
    Tools,
    Script,
}

/// The key that sends a message from the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhoneSendShortcut {
    Enter,
    ControlEnter,
}

/// The interface scales and code sizes this phone offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppearanceOptions {
    pub scales: Vec<u16>,
    pub code_size_min: u16,
    pub code_size_max: u16,
}

/// This phone's saved name, or None before one is saved.
pub fn device_profile() -> Result<Option<DeviceProfileInfo>, String> {
    general::device_profile()
}

/// Saves this phone's name and returns the saved profile.
pub fn save_device_name(name: String) -> Result<DeviceProfileInfo, String> {
    general::save_device_name(name)
}

/// The interface scales and code sizes this phone offers.
pub fn appearance_options() -> AppearanceOptions {
    preferences::appearance_options()
}

/// The account a machine reports for this phone's session, and whether the owner has a password.
pub async fn account_status(machine_id: String) -> Result<AccountStatus, String> {
    runtime::run(general::account_status(machine_id)).await
}

/// Sets the owner password on a machine. Replacing one needs the current password.
pub async fn save_owner_password(
    machine_id: String,
    current_password: Option<String>,
    password: String,
    repeat: String,
) -> Result<(), String> {
    runtime::run(general::save_owner_password(
        machine_id,
        current_password,
        password,
        repeat,
    ))
    .await
}

/// This device's shortcut rows and saved overrides, validated by the shared owner.
pub fn shortcut_settings() -> Result<String, String> {
    crate::shortcuts::load()
}

pub fn save_shortcut_settings(overrides: String) -> Result<String, String> {
    crate::shortcuts::save(overrides)
}

pub async fn hooks_list(machine_id: String) -> Result<String, String> {
    runtime::run(crate::hooks::list(machine_id)).await
}

pub async fn hook_identity(machine_id: String) -> Result<String, String> {
    runtime::run(crate::hooks::identity(machine_id)).await
}

pub async fn save_hook(machine_id: String, request: String) -> Result<String, String> {
    runtime::run(crate::hooks::save(machine_id, request)).await
}

pub async fn enable_hook(machine_id: String, request: String) -> Result<String, String> {
    runtime::run(crate::hooks::enable(machine_id, request)).await
}

pub async fn delete_hook(machine_id: String, request: String) -> Result<String, String> {
    runtime::run(crate::hooks::delete(machine_id, request)).await
}

pub async fn duplicate_hook(machine_id: String, request: String) -> Result<String, String> {
    runtime::run(crate::hooks::duplicate(machine_id, request)).await
}

pub async fn import_hooks(machine_id: String, request: String) -> Result<String, String> {
    runtime::run(crate::hooks::import(machine_id, request)).await
}

pub async fn hook_activity(machine_id: String, request: String) -> Result<String, String> {
    runtime::run(crate::hooks::activity(machine_id, request)).await
}

pub async fn preview_hook_test(
    machine_id: String,
    id: String,
    revision: i64,
) -> Result<String, String> {
    runtime::run(crate::hooks::preview(machine_id, id, revision)).await
}

pub async fn test_hook(machine_id: String, request: String) -> Result<String, String> {
    runtime::run(crate::hooks::test(machine_id, request)).await
}

pub fn device_preferences() -> Result<DevicePreferences, String> {
    preferences::load()
}

/// Transforms an already sampled, straight-alpha RGBA frame. No image is uploaded.
pub fn background_frame(
    rgba: Vec<u8>,
    columns: u32,
    rows: u32,
    effect_json: String,
    ink: u32,
    gif: bool,
) -> Option<Vec<u8>> {
    use kanto_frontend_shared::background_pixels::{transform, Grid};
    let effect = crate::preferences::background_effect(&effect_json)?;
    transform(
        rgba,
        Grid {
            columns: columns as usize,
            rows: rows as usize,
            cell_device_pixels: 1,
        },
        effect,
        [(ink >> 16) as u8, (ink >> 8) as u8, ink as u8],
        gif,
        false,
    )
}

pub fn save_device_preferences(value: DevicePreferences) -> Result<(), String> {
    preferences::save(&value)
}

/// One provider account on the Providers & accounts page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderAccountRow {
    pub provider_id: String,
    pub provider_label: String,
    pub account_id: String,
    pub label: String,
    /// The provider, then the account's state, as the web's row shows them.
    pub status_line: String,
    pub enabled: bool,
    /// The revision a change must name. None for an account with no revision yet.
    pub revision: Option<i64>,
    /// Whether pausing, resuming or removing it is allowed right now.
    pub can_change: bool,
    /// "Pause" or "Resume", as the web labels the action.
    pub pause_label: String,
    /// What a pending change to this account says, while it blocks changes.
    pub pending: Option<String>,
    pub mark: Option<ProviderMark>,
    pub method: Option<String>,
    pub region: Option<String>,
    pub signed_in_as: Option<String>,
    pub plan: Option<String>,
    pub can_replace_key: Option<bool>,
    pub sign_in: Option<ProviderSignInMethod>,
}

/// The accounts on one machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountsPage {
    pub accounts: Vec<ProviderAccountRow>,
}

/// A provider that takes an API key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderChoice {
    pub id: String,
    pub label: String,
    pub mark: Option<ProviderMark>,
}

/// A backgroundless inventory mark. Both filled and outline marks take the
/// foreground from the theme via SVG currentColor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderMark {
    pub svg: String,
    pub outline: bool,
}

/// The exact saved row the phone read before making a change.
pub struct ProviderAccountTarget {
    pub provider_id: String,
    pub account_id: String,
    pub method: String,
    pub region: String,
    pub revision: i64,
}

pub struct ProviderRefresh {
    pub operation_id: String,
    pub revision: i64,
    /// The shared safe quota and pay-as-you-go view, serialized as JSON.
    pub usage: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderOperationKind {
    CredentialReplacement,
    MetadataUpdate,
    ObservationRefresh,
    OAuthSignIn,
    OAuthRedirect,
    Unknown,
}

pub struct ProviderOperation {
    pub id: String,
    pub provider_id: String,
    pub account_id: Option<String>,
    pub kind: ProviderOperationKind,
    pub status: String,
}

pub struct ProviderOperations {
    pub operations: Vec<ProviderOperation>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderSignInFlow {
    DeviceCode,
    /// Open the provider's HTTPS page, then submit the redirected address.
    PasteRedirect,
}

/// A method that can complete sign-in from another device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderSignInMethod {
    pub provider_id: String,
    pub provider_label: String,
    pub method: String,
    pub label: String,
    pub flows: Vec<ProviderSignInFlow>,
    pub official: bool,
}

#[derive(Clone)]
pub struct ProviderSignInIntent {
    pub provider_id: String,
    pub method: String,
    pub attempt_id: String,
    pub flow: ProviderSignInFlow,
    pub target: Option<ProviderSignInTarget>,
}

#[derive(Clone)]
pub struct ProviderSignInTarget {
    pub account_id: String,
    pub revision: i64,
}

/// No credential, callback address or provider error is returned.
pub struct ProviderSignInAttempt {
    pub attempt_id: String,
    pub provider_id: String,
    pub account_id: Option<String>,
    pub status: String,
    pub verification_url: Option<String>,
    pub user_code: Option<String>,
}

/// Allocate and retain this with the machine and target before dispatch.
pub fn new_provider_operation_id() -> String {
    accounts::new_operation_id()
}

/// The saved account's cached quota and pay-as-you-go view, serialized as JSON.
pub async fn provider_account_usage(
    machine_id: String,
    provider_id: String,
    account_id: String,
) -> Result<String, String> {
    runtime::run(accounts::usage(machine_id, provider_id, account_id)).await
}

pub async fn rename_provider_account(
    machine_id: String,
    target: ProviderAccountTarget,
    operation_id: String,
    label: String,
    enabled: bool,
) -> Result<ProviderAccountRow, String> {
    runtime::run(accounts::rename(
        machine_id,
        target,
        operation_id,
        label,
        enabled,
    ))
    .await
}

pub async fn replace_provider_key(
    machine_id: String,
    target: ProviderAccountTarget,
    operation_id: String,
    label: String,
    credential: String,
) -> Result<ProviderAccountRow, String> {
    runtime::run(accounts::replace_key(
        machine_id,
        target,
        operation_id,
        label,
        credential,
    ))
    .await
}

pub async fn refresh_provider_account(
    machine_id: String,
    target: ProviderAccountTarget,
    operation_id: String,
) -> Result<ProviderRefresh, String> {
    runtime::run(accounts::refresh(machine_id, target, operation_id)).await
}

pub async fn pending_provider_operations(machine_id: String) -> Result<ProviderOperations, String> {
    runtime::run(accounts::pending_operations(machine_id)).await
}

pub async fn provider_operation_status(
    machine_id: String,
    provider_id: String,
    account_id: Option<String>,
    kind: ProviderOperationKind,
    operation_id: String,
) -> Result<ProviderOperation, String> {
    runtime::run(accounts::operation_status(
        machine_id,
        provider_id,
        account_id,
        kind,
        operation_id,
    ))
    .await
}

pub fn provider_sign_in_methods() -> Vec<ProviderSignInMethod> {
    accounts::sign_in_methods()
}

pub async fn start_provider_sign_in(
    machine_id: String,
    intent: ProviderSignInIntent,
) -> Result<ProviderSignInAttempt, String> {
    runtime::run(accounts::start_sign_in(machine_id, intent)).await
}

pub async fn provider_sign_in_status(
    machine_id: String,
    intent: ProviderSignInIntent,
) -> Result<ProviderSignInAttempt, String> {
    runtime::run(accounts::sign_in_status(machine_id, intent)).await
}

pub async fn submit_provider_sign_in_redirect(
    machine_id: String,
    intent: ProviderSignInIntent,
    redirect_url: String,
) -> Result<(), String> {
    runtime::run(accounts::submit_sign_in_redirect(
        machine_id,
        intent,
        redirect_url,
    ))
    .await
}

/// Every provider account on the machine, with the state and actions the shared rules give them.
pub async fn provider_accounts_page(machine_id: String) -> Result<AccountsPage, String> {
    runtime::run(accounts::page(machine_id)).await
}

/// The providers the phone can add an API-key connection for.
pub fn api_key_providers() -> Vec<ProviderChoice> {
    accounts::api_key_providers()
}

/// Pauses or resumes an account. `revision` is the one the page last read.
pub async fn set_provider_account_enabled(
    machine_id: String,
    provider_id: String,
    account_id: String,
    label: String,
    enabled: bool,
    revision: i64,
) -> Result<(), String> {
    runtime::run(accounts::set_enabled(
        machine_id,
        provider_id,
        account_id,
        label,
        enabled,
        revision,
    ))
    .await
}

/// Adds an API-key connection for a provider.
pub async fn connect_api_key_account(
    machine_id: String,
    provider_id: String,
    label: String,
    credential: String,
) -> Result<(), String> {
    runtime::run(accounts::connect_api_key(
        machine_id,
        provider_id,
        label,
        credential,
    ))
    .await
}

/// Removes an account.
pub async fn delete_provider_account(
    machine_id: String,
    provider_id: String,
    account_id: String,
) -> Result<(), String> {
    runtime::run(accounts::delete(machine_id, provider_id, account_id)).await
}

/// One pool on the Pools & models page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolRow {
    pub id: String,
    pub label: String,
    /// The routing strategy's name, as the web shows it.
    pub routing: String,
    pub paused: bool,
    pub retired: bool,
    pub members: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentModelReadiness {
    NotSelected,
    NotReady,
    Ready,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentTailFile {
    pub path: String,
    pub every_turns: u16,
}

/// One agent profile on the Agents page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentRow {
    pub id: String,
    pub name: String,
    /// Where the agent is available: in chat, or for delegation.
    pub role: String,
    pub description: String,
    /// The provider and the model the agent uses.
    pub model_line: String,
    pub model_selection: Option<PhoneModelSelection>,
    pub model_readiness: AgentModelReadiness,
    pub tail: Option<AgentTailFile>,
    pub tools: Option<Vec<String>>,
    pub icon: String,
}

/// Whether a saved tool rule allows or blocks a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhoneRule {
    Allow,
    Block,
}

/// One tool rule on the Tools & permissions page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRuleRow {
    pub tool: String,
    pub enabled: bool,
    pub granted: bool,
    pub rule: PhoneRule,
}

/// The pools the machine has.
pub async fn pools_list(machine_id: String) -> Result<Vec<PoolRow>, String> {
    runtime::run(pools::list(machine_id)).await
}

/// The agent profiles the machine has.
pub async fn agents_list(machine_id: String) -> Result<Vec<AgentRow>, String> {
    runtime::run(agents::list(machine_id)).await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentEditor {
    pub revision: i64,
    pub id: String,
    pub name: String,
    pub main: bool,
    pub subagent: bool,
    pub description: String,
    pub provider: String,
    pub model: String,
    pub thinking: String,
    pub instructions: String,
    pub icon: String,
    pub tools: Option<Vec<String>>,
    pub model_selection: Option<PhoneModelSelection>,
    pub model_readiness: AgentModelReadiness,
    pub tail: Option<AgentTailFile>,
}

pub async fn load_agent_editor(machine_id: String, id: String) -> Result<AgentEditor, String> {
    runtime::run(agents::editor(machine_id, id)).await
}

pub async fn save_agent_editor(
    machine_id: String,
    request: AgentEditor,
    delete: bool,
) -> Result<(), String> {
    runtime::run(agents::save(machine_id, request, delete)).await
}

/// Copies the whole profile, including tool and model routing settings.
pub async fn duplicate_agent(machine_id: String, id: String, revision: i64) -> Result<(), String> {
    runtime::run(agents::duplicate(machine_id, id, revision)).await
}

/// Reads whether the selected machine allows internet access.
pub async fn internet(machine_id: String) -> Result<bool, String> {
    runtime::run(tool_policy::internet(machine_id)).await
}

/// Changes internet access without changing any tool rule.
pub async fn set_internet(machine_id: String, enabled: bool) -> Result<(), String> {
    runtime::run(tool_policy::set_internet(machine_id, enabled)).await
}

/// The tool rules the machine keeps.
pub async fn tool_rules(machine_id: String) -> Result<Vec<ToolRuleRow>, String> {
    runtime::run(tool_policy::rules(machine_id)).await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRuleChoice {
    pub tool: String,
    pub label: String,
}

/// Tools offered by the machine's installed extensions and MCP servers.
pub async fn tool_rule_choices(machine_id: String) -> Result<Vec<ToolRuleChoice>, String> {
    runtime::run(tool_policy::choices(machine_id)).await
}

/// Changes a tool rule's switches and choice.
pub async fn update_tool_rule(
    machine_id: String,
    tool: String,
    enabled: bool,
    granted: bool,
    choice: PhoneRule,
) -> Result<(), String> {
    runtime::run(tool_policy::update(
        machine_id, tool, enabled, granted, choice,
    ))
    .await
}

/// The usage over a range of days.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageSummary {
    pub requests: i64,
    pub succeeded: i64,
    pub failed: i64,
    /// None until the providers report input tokens for the range.
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    /// Each currency's cost, as the web shows it.
    pub costs: Vec<String>,
    pub buckets: Vec<UsageBucket>,
    pub providers: Vec<UsageProviderTotal>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageCost {
    pub currency: String,
    pub millionths: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageBucket {
    pub starts_at: i64,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub costs: Vec<UsageCost>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageProviderTotal {
    pub id: String,
    pub label: String,
    pub requests: i64,
    pub tokens: Option<i64>,
    pub costs: Vec<UsageCost>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageGranularity {
    Hour,
    Day,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageOrigin {
    Chat,
    Worker,
    Schedule,
    Tool,
    Compaction,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageOutcome {
    Pending,
    Succeeded,
    Rejected,
    Failed,
    Cancelled,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageCostBasis {
    ProviderBilled,
    EstimatedApi,
    SubscriptionApiEquivalent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageBreakdownKind {
    Provider,
    Account,
    Pool,
    Alias,
    Model,
    Project,
    Agent,
    Operation,
    Origin,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageCursor {
    pub started_at: i64,
    pub logical_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneUsageQuery {
    pub from: i64,
    pub until: i64,
    pub granularity: UsageGranularity,
    pub utc_offset_minutes: i32,
    pub provider_id: Option<String>,
    pub account_id: Option<String>,
    pub pool_id: Option<String>,
    pub alias_id: Option<String>,
    pub model_id: Option<String>,
    pub project_id: Option<String>,
    pub agent_id: Option<String>,
    pub operation: Option<String>,
    pub origin: Option<UsageOrigin>,
    pub outcome: Option<UsageOutcome>,
    pub search: String,
    pub cursor: Option<UsageCursor>,
    pub page_size: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageMeasurement {
    pub value: Option<u64>,
    pub reported: u64,
    pub attempts: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageCostTotal {
    pub currency: String,
    pub basis: UsageCostBasis,
    pub millionths: u64,
    pub reported: u64,
    pub attempts: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageStatistics {
    pub logical_requests: u64,
    pub physical_attempts: u64,
    pub succeeded: u64,
    pub rejected: u64,
    pub failed: u64,
    pub cancelled: u64,
    pub unknown: u64,
    pub pending: u64,
    pub failovers: u64,
    pub input: UsageMeasurement,
    pub output: UsageMeasurement,
    pub cached_input: UsageMeasurement,
    pub cache_write: UsageMeasurement,
    pub reasoning: UsageMeasurement,
    pub total_tokens: UsageMeasurement,
    pub costs: Vec<UsageCostTotal>,
    pub duration_p50_ms: Option<u64>,
    pub duration_p95_ms: Option<u64>,
    pub duration_reported: u64,
    pub first_token_p50_ms: Option<u64>,
    pub first_token_p95_ms: Option<u64>,
    pub first_token_reported: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageReportBucket {
    pub starts_at: i64,
    pub statistics: UsageStatistics,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageBreakdown {
    pub kind: UsageBreakdownKind,
    pub id: String,
    pub statistics: UsageStatistics,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneUsageReport {
    pub query: PhoneUsageQuery,
    pub summary: UsageStatistics,
    pub buckets: Vec<UsageReportBucket>,
    pub breakdowns: Vec<UsageBreakdown>,
    pub observed_at: i64,
    pub collection_started_at: Option<i64>,
    pub truncated: bool,
    pub scanned_attempts: u32,
    pub source: String,
}

/// A report for the exact captured query.
pub async fn usage_report(
    machine_id: String,
    query: PhoneUsageQuery,
) -> Result<PhoneUsageReport, String> {
    runtime::run(quota::report(machine_id, query)).await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneUsageRequestPage {
    pub requests: Vec<PhoneUsageRequest>,
    pub next: Option<UsageCursor>,
    pub observed_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneUsageRequest {
    pub key: UsageCursor,
    pub attempts: Vec<PhoneUsageAttempt>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneUsageAttempt {
    pub attempt_id: String,
    pub revision: u64,
    pub started_at: i64,
    pub observed_at: i64,
    pub run_id: Option<String>,
    pub project_id: Option<String>,
    pub agent_id: Option<String>,
    pub operation: String,
    pub origin: UsageOrigin,
    pub route: UsageRoute,
    pub outcome: UsageOutcome,
    pub duration_ms: Option<u64>,
    pub first_token_ms: Option<u64>,
    pub generation_ms: Option<u64>,
    pub tokens: UsageTokens,
    pub costs: Vec<UsageAttemptCost>,
    pub failover_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageRoute {
    pub provider_id: String,
    pub account_id: String,
    pub account_label: String,
    pub model_id: String,
    pub protocol: String,
    pub pool_id: Option<String>,
    pub alias_id: Option<String>,
    pub pool_revision: Option<u64>,
    pub requested_tier: Option<String>,
    pub observed_tier: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageSubset {
    Included,
    Additional,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageTokens {
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub cached_input: Option<u64>,
    pub cache_write: Option<u64>,
    pub reasoning: Option<u64>,
    pub total: Option<u64>,
    pub cached_input_semantics: UsageSubset,
    pub cache_write_semantics: UsageSubset,
    pub reasoning_semantics: UsageSubset,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageAttemptCost {
    pub millionths: u64,
    pub currency: String,
    pub basis: UsageCostBasis,
    pub source: String,
    pub price_version: Option<String>,
    pub priced_at: Option<i64>,
}

pub async fn usage_requests(
    machine_id: String,
    query: PhoneUsageQuery,
) -> Result<PhoneUsageRequestPage, String> {
    runtime::run(quota::requests(machine_id, query)).await
}

/// Reread only the page the selection came from, never a neighboring request.
pub async fn usage_request(
    machine_id: String,
    query: PhoneUsageQuery,
    selected: UsageCursor,
) -> Result<PhoneUsageRequest, String> {
    runtime::run(quota::request(machine_id, query, selected)).await
}

pub enum UsageExportFormat {
    Json,
    Csv,
}

pub struct PhoneUsageExport {
    pub name: String,
    pub mime_type: String,
    pub bytes: Vec<u8>,
}

pub async fn export_usage_report(
    machine_id: String,
    query: PhoneUsageQuery,
    format: UsageExportFormat,
) -> Result<PhoneUsageExport, String> {
    runtime::run(quota::export_report(machine_id, query, format)).await
}

/// One account's line on the Quota & usage page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageAccountRow {
    pub account_id: String,
    pub provider_id: String,
    pub provider_label: String,
    pub label: String,
    pub plan: Option<String>,
    pub enabled: bool,
}

/// One range the usage page offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageRangeChoice {
    pub days: u32,
    pub label: String,
}

/// The memory mode and the context budget on the Context & memory page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemorySettingsView {
    pub revision: i64,
    pub mode: String,
    pub mode_label: String,
    pub mode_help: String,
    pub budget_tokens: u32,
}

/// The ranges the usage page offers.
pub fn usage_ranges() -> Vec<UsageRangeChoice> {
    quota::ranges()
}

/// The machine's usage over the last `days` days.
pub async fn usage_summary(
    machine_id: String,
    days: u32,
    provider_id: Option<String>,
    search: String,
) -> Result<UsageSummary, String> {
    runtime::run(quota::summary(machine_id, days, provider_id, search)).await
}

/// Each account's plan and state.
pub async fn usage_accounts(machine_id: String) -> Result<Vec<UsageAccountRow>, String> {
    runtime::run(quota::accounts(machine_id)).await
}

/// The memory mode and context budget.
pub async fn memory_settings(machine_id: String) -> Result<MemorySettingsView, String> {
    runtime::run(context_memory::settings(machine_id)).await
}

pub async fn save_memory_settings(
    machine_id: String,
    request: MemorySettingsView,
) -> Result<(), String> {
    runtime::run(context_memory::save_settings(machine_id, request)).await
}

/// Instructions shared by every agent, with the configuration revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstructionsView {
    pub revision: i64,
    pub text: String,
}

pub async fn load_instructions(machine_id: String) -> Result<InstructionsView, String> {
    runtime::run(context_memory::instructions(machine_id)).await
}

pub async fn save_instructions(
    machine_id: String,
    revision: i64,
    text: String,
) -> Result<(), String> {
    runtime::run(context_memory::save_instructions(
        machine_id, revision, text,
    ))
    .await
}

pub async fn save_memory_file(
    machine_id: String,
    expected: String,
    text: String,
) -> Result<(), String> {
    runtime::run(context_memory::save_file(machine_id, expected, text)).await
}

/// The memory file's text.
pub async fn memory_file(machine_id: String) -> Result<String, String> {
    runtime::run(context_memory::memory_file(machine_id)).await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedMemoryRow {
    pub id: String,
    pub version: u64,
    pub when: Option<String>,
    pub pinned: bool,
    pub title: String,
    pub folder: String,
    pub kind: String,
    pub scope: String,
    pub content: String,
    pub sources: Vec<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedMemoriesPage {
    pub records: Vec<SavedMemoryRow>,
    pub more: bool,
}

pub async fn saved_memories(
    machine_id: String,
    chat_id: i64,
    query: String,
    after: Option<String>,
) -> Result<SavedMemoriesPage, String> {
    runtime::run(context_memory::records(machine_id, chat_id, query, after)).await
}

pub async fn save_saved_memory(
    machine_id: String,
    chat_id: i64,
    record: SavedMemoryRow,
    title: String,
    content: String,
    delete: bool,
) -> Result<(), String> {
    runtime::run(context_memory::save_record(
        machine_id, chat_id, record, title, content, delete,
    ))
    .await
}

/// An explicit model route offered for one kind of media.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaModelChoice {
    pub kind: u32,
    pub label: String,
    pub value: String,
    pub available: bool,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaImageOptions {
    pub size: String,
    pub quality: String,
    pub format: String,
    pub background: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaVideoPeople {
    ProviderDefault,
    AdultsOnly,
    AdultsAndChildren,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaVideoOptions {
    pub size: String,
    pub seconds: Option<u8>,
    pub people: MediaVideoPeople,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaTranscriptionOptions {
    pub language: Option<String>,
    pub timestamps: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaSpeechOptions {
    pub voice: String,
    pub format: String,
    pub speed_percent: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaRealtimeOptions {
    pub voice: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaPreferences {
    pub revision: i64,
    pub selections: Vec<String>,
    pub choices: Vec<MediaModelChoice>,
    /// Option groups omitted from a save keep their saved values.
    pub image: Option<MediaImageOptions>,
    pub video: Option<MediaVideoOptions>,
    pub transcription: Option<MediaTranscriptionOptions>,
    pub speech: Option<MediaSpeechOptions>,
    pub realtime: Option<MediaRealtimeOptions>,
    pub partial: bool,
    pub allow_provider_upload: bool,
    pub allow_microphone: bool,
    pub capture_limit_seconds: u16,
    pub autoplay_speech: bool,
}

/// Transcribes a microphone recording through the machine's saved media settings.
pub async fn transcribe_recording(
    machine_id: String,
    chat_id: i64,
    bytes: Vec<u8>,
) -> Result<String, String> {
    runtime::run(crate::media::transcribe(machine_id, chat_id, bytes)).await
}

pub async fn load_media_preferences(machine_id: String) -> Result<MediaPreferences, String> {
    runtime::run(crate::media::load(machine_id)).await
}

pub async fn save_media_preferences(
    machine_id: String,
    request: MediaPreferences,
) -> Result<i64, String> {
    runtime::run(crate::media::save(machine_id, request)).await
}

/// A device paired with the connected machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceRow {
    pub id: String,
    pub name: String,
    pub enabled: bool,
}

/// A pairing ticket another phone can use to pair with the connected machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingOfferView {
    pub ticket: String,
    /// When the ticket stops working, in seconds since the Unix epoch.
    pub expires_at: i64,
}

/// Makes a paired machine the one the app opens first.
pub fn set_default_machine(machine_id: String) -> Result<(), String> {
    machines::set_default(&machine_id)
}

/// Stops choosing a machine first.
pub fn clear_default_machine() -> Result<(), String> {
    machines::clear_default()
}

/// Removes a paired machine from this phone.
pub fn forget_machine(machine_id: String) -> Result<(), String> {
    machines::forget(&machine_id)
}

/// The devices paired with the machine.
pub async fn paired_devices(machine_id: String) -> Result<Vec<DeviceRow>, String> {
    runtime::run(devices::paired_devices(machine_id)).await
}

/// Revokes a paired device. Returns whether the machine removed it.
pub async fn revoke_device(machine_id: String, device_id: String) -> Result<bool, String> {
    runtime::run(devices::revoke(machine_id, device_id)).await
}

/// A pairing ticket for another phone.
pub async fn create_pairing_offer(machine_id: String) -> Result<PairingOfferView, String> {
    runtime::run(devices::pairing_offer(machine_id)).await
}

/// What the connected machine reports about this phone's sign-in and connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticsView {
    pub signed_in_as: Option<String>,
    pub runtime_id: String,
    pub endpoint_id: String,
    pub address: String,
    pub protocol_version: u16,
}

/// The sign-in and connection facts for a machine, read again on each check.
pub async fn diagnostics(machine_id: String) -> Result<DiagnosticsView, String> {
    runtime::run(diagnostics::observe(machine_id)).await
}

/// One scheduled run on the Schedules page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleRow {
    pub id: String,
    pub revision: i64,
    pub name: String,
    pub paused: bool,
    /// The saved project associated with the schedule's registered directory.
    pub project_id: Option<i64>,
    /// When the next run is due, in seconds since the Unix epoch.
    pub next_at: Option<i64>,
    /// Why this machine cannot run the schedule, when it cannot.
    pub support_reason: Option<String>,
    /// The bot the schedule runs as, when it runs as one.
    pub bot_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PhoneSkillListingScope {
    Personal,
    Project { directory_id: String },
    AllProjects,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhoneSkillScope {
    Personal,
    Project,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneSkillTarget {
    pub name: String,
    pub scope: PhoneSkillScope,
    pub project_directory_id: Option<String>,
}

/// One installed copy, with its exact target and its place in project precedence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneSkillCopy {
    pub target: PhoneSkillTarget,
    pub project_id: Option<i64>,
    pub path: String,
    pub precedence: u8,
    pub description: String,
    pub enabled: bool,
    pub updatable: bool,
    pub scope_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneSkillPage {
    pub entries: Vec<PhoneSkillCopy>,
    pub next_cursor: Option<String>,
}

/// What kind of run a row on the timeline stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunHistoryKind {
    Chat,
    Subagent,
    Bot,
    Workflow,
}

/// What started a run. A run a person started in a chat or on a device is a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunHistoryOrigin {
    Session,
    Schedule { occurrence_id: String },
    Connector { connection_id: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunHistoryState {
    Queued,
    Running,
    Cancelling,
    Completed,
    Failed,
    Cancelled,
    Interrupted,
}

/// One run in a time window, across all chats. Times are seconds since the Unix epoch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunHistoryRow {
    pub run_id: String,
    pub chat_id: i64,
    pub parent_run_id: Option<String>,
    pub kind: RunHistoryKind,
    pub title: String,
    pub agent_id: Option<String>,
    pub model: Option<String>,
    pub project_id: Option<String>,
    pub bot_id: Option<String>,
    pub origin: RunHistoryOrigin,
    pub created_at: i64,
    /// Set once the run ended.
    pub settled_at: Option<i64>,
    pub state: RunHistoryState,
    pub worker_count: u32,
    /// The latest tool call of a run that is still going.
    pub step: Option<String>,
    /// First line of what a finished run answered.
    pub report: Option<String>,
}

/// Newest first. `next_before` continues the same window while older runs remain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunHistoryPage {
    pub runs: Vec<RunHistoryRow>,
    pub next_before: Option<i64>,
}

/// A project's name under one of the ids rows refer to it by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectName {
    /// A registered directory's id, or a saved project's id as text.
    pub id: String,
    pub name: String,
}

/// Every registered project directory's name, under its directory id and under its
/// saved project's id, so attention rows and run history can name their project.
pub async fn project_names(machine_id: String) -> Result<Vec<ProjectName>, String> {
    runtime::run(crate::runs::project_names(machine_id)).await
}

/// Runs that overlap `[from, to)` across every chat, newest first. Pass the previous
/// page's `next_before` as `before` for the next page; `limit` is 1 to 200.
pub async fn runs_list(
    machine_id: String,
    from: i64,
    to: i64,
    before: Option<i64>,
    limit: u16,
) -> Result<RunHistoryPage, String> {
    runtime::run(crate::runs::list(machine_id, from, to, before, limit)).await
}

/// Everything on the machine that needs the person, in display order.
#[derive(Debug, Clone, PartialEq)]
pub struct AttentionFeed {
    pub rows: Vec<AttentionRow>,
    /// How many rows need the person; what a badge shows.
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AttentionRow {
    /// Stable across polls and devices. Pass it to `attention_dismiss`.
    pub event_id: String,
    pub kind: AttentionKind,
    pub bot_id: Option<String>,
    pub project_id: Option<String>,
    pub chat_id: Option<i64>,
    /// Unix seconds it has waited since; zero when the machine keeps no start time.
    pub since: i64,
    pub seen: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretCondition {
    Configured,
    Expired,
    Revoked,
    Unavailable,
}

/// One kind of thing that needs the person. Credentials appear by name only.
#[derive(Debug, Clone, PartialEq)]
pub enum AttentionKind {
    BotAsk {
        ask_id: String,
        run_id: String,
        bot_name: String,
        action: String,
        command: Option<String>,
        scope: String,
    },
    Question {
        question_id: String,
        prompts: Vec<QuestionPrompt>,
    },
    FailedRun {
        run_id: String,
        title: String,
        message: String,
        settled_at: i64,
    },
    Changes {
        bot_id: String,
        project_id: String,
        revision: String,
        files: u32,
        added: u32,
        removed: u32,
    },
    ConnectorDown {
        connection_id: String,
        /// The connection's service, such as "Telegram"; empty when it cannot be read.
        service: String,
        /// Plain label such as "Reconnect required".
        status: String,
        explanation: String,
    },
    ScheduleBlocked {
        schedule_id: String,
        title: String,
        reason: String,
    },
    ScheduleResult {
        occurrence_id: String,
        title: String,
        message_id: i64,
    },
    SecretExpiring {
        name: String,
        expires_at: Option<i64>,
        state: SecretCondition,
    },
    AccountSignIn {
        account: AttentionAccount,
    },
    QuotaLow {
        account: AttentionAccount,
        window: String,
        used_percent: f64,
        resets_at: Option<i64>,
    },
    ResetExpiring {
        account: AttentionAccount,
        benefit_id: String,
        expires_at: i64,
    },
}

/// The provider account an upkeep row is about, named for the row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttentionAccount {
    pub account_id: String,
    /// The provider's name, such as "OpenAI"; the account id when it is unknown.
    pub provider: String,
    /// The account's own label; empty when it is unknown.
    pub label: String,
    /// The provider's mark, as the adapter ships it.
    pub logo_svg: Option<String>,
}

/// What needs the person now. The machine computes it; the machine's event stream
/// says when it changed.
pub async fn attention_list(machine_id: String) -> Result<AttentionFeed, String> {
    runtime::run(attention::list(machine_id)).await
}

/// Marks an event seen on every device. Finished items leave the list.
pub async fn attention_dismiss(machine_id: String, event_id: String) -> Result<(), String> {
    runtime::run(attention::dismiss(machine_id, event_id)).await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhoneResetState {
    Claimed,
    Dispatching,
    CheckingOutcome,
    Confirmed,
    NotConsumed,
    RecoveryVerified,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneResetOperation {
    pub operation_id: String,
    pub quota_revision: u64,
    pub revision: u64,
    pub state: PhoneResetState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneResetView {
    pub provider_id: String,
    pub account_id: String,
    pub redeemable_revision: Option<u64>,
    pub pending_operation_id: Option<String>,
    pub pending_quota_revision: Option<u64>,
    pub latest_operation: Option<PhoneResetOperation>,
}

pub async fn inspect_reset(
    machine_id: String,
    provider_id: String,
    account_id: String,
) -> Result<PhoneResetView, String> {
    runtime::run(attention::reset::inspect((
        machine_id,
        provider_id,
        account_id,
    )))
    .await
}

pub async fn redeem_reset(
    machine_id: String,
    provider_id: String,
    account_id: String,
    expected_quota_revision: u64,
) -> Result<PhoneResetView, String> {
    runtime::run(attention::reset::redeem(
        (machine_id, provider_id, account_id),
        expected_quota_revision,
    ))
    .await
}

pub async fn check_reset(
    machine_id: String,
    provider_id: String,
    account_id: String,
    operation_id: String,
    quota_revision: u64,
) -> Result<PhoneResetView, String> {
    runtime::run(attention::reset::check(
        (machine_id, provider_id, account_id),
        operation_id,
        quota_revision,
    ))
    .await
}

pub async fn refresh_reset_quota(
    machine_id: String,
    provider_id: String,
    account_id: String,
) -> Result<PhoneResetView, String> {
    runtime::run(attention::reset::refresh((
        machine_id,
        provider_id,
        account_id,
    )))
    .await
}

/// Pauses a schedule at its current revision, as a blocked schedule's Pause does.
pub async fn schedule_pause(machine_id: String, schedule_id: String) -> Result<(), String> {
    runtime::run(crate::schedules::pause(machine_id, schedule_id)).await
}

/// The schedules that are not removed.
pub async fn schedules_list(machine_id: String) -> Result<Vec<ScheduleRow>, String> {
    runtime::run(crate::schedules::list(machine_id)).await
}

/// Pauses or resumes a schedule. `revision` is the one the page last read.
pub async fn set_schedule_paused(
    machine_id: String,
    id: String,
    revision: i64,
    paused: bool,
) -> Result<(), String> {
    runtime::run(crate::schedules::set_paused(
        machine_id, id, revision, paused,
    ))
    .await
}

/// Removes a schedule. `revision` is the one the page last read.
pub async fn remove_schedule(machine_id: String, id: String, revision: i64) -> Result<(), String> {
    runtime::run(crate::schedules::remove(machine_id, id, revision)).await
}

/// One bounded page of skill copies for the selected location.
pub async fn skills_list(
    machine_id: String,
    scope: PhoneSkillListingScope,
    limit: u16,
    cursor: Option<String>,
) -> Result<PhoneSkillPage, String> {
    runtime::run(crate::skills::list(machine_id, scope, limit, cursor)).await
}

pub async fn update_skill(machine_id: String, target: PhoneSkillTarget) -> Result<(), String> {
    runtime::run(crate::skills::update(machine_id, target)).await
}

pub async fn remove_skill(machine_id: String, target: PhoneSkillTarget) -> Result<(), String> {
    runtime::run(crate::skills::remove(machine_id, target)).await
}

pub async fn transfer_skill(
    machine_id: String,
    source: PhoneSkillTarget,
    destination: PhoneSkillTarget,
    remove_original: bool,
) -> Result<(), String> {
    runtime::run(crate::skills::transfer(
        machine_id,
        source,
        destination,
        remove_original,
    ))
    .await
}

/// Previews a git URL or folder before installation.
pub async fn preview_skills(machine_id: String, source: String) -> Result<String, String> {
    runtime::run(crate::skills::preview(machine_id, source)).await
}

pub async fn install_skill(machine_id: String, request: String) -> Result<(), String> {
    runtime::run(crate::skills::install(machine_id, request)).await
}

/// Turns a skill on or off.
pub async fn set_skill_enabled(
    machine_id: String,
    name: String,
    enabled: bool,
) -> Result<(), String> {
    runtime::run(crate::skills::set_enabled(machine_id, name, enabled)).await
}

pub async fn pool_form(machine_id: String) -> Result<String, String> {
    runtime::run(crate::pools::form(machine_id)).await
}

pub async fn save_pool(machine_id: String, request: String) -> Result<(), String> {
    runtime::run(crate::pools::save(machine_id, request)).await
}

pub async fn machine_defaults(machine_id: String) -> Result<String, String> {
    runtime::run(crate::pools::defaults(machine_id)).await
}

pub async fn save_machine_defaults(machine_id: String, request: String) -> Result<(), String> {
    runtime::run(crate::pools::save_defaults(machine_id, request)).await
}

pub async fn new_schedule_id(machine_id: String) -> Result<String, String> {
    runtime::run(crate::schedules::new_id(machine_id)).await
}

pub async fn save_schedule(machine_id: String, request: String) -> Result<(), String> {
    runtime::run(crate::schedules::save(machine_id, request)).await
}

pub async fn resolve_schedule_time(machine_id: String, request: String) -> Result<String, String> {
    runtime::run(crate::schedules::resolve_time(machine_id, request)).await
}

pub async fn provider_tools(machine_id: String) -> Result<String, String> {
    runtime::run(crate::tool_policy::provider_tools(machine_id)).await
}

pub async fn update_provider_tool(machine_id: String, request: String) -> Result<(), String> {
    runtime::run(crate::tool_policy::update_provider_tool(
        machine_id, request,
    ))
    .await
}

pub async fn save_connector(
    machine_id: String,
    request: String,
) -> Result<PhoneConnectorDetail, String> {
    runtime::run(crate::connectors::save(machine_id, request)).await
}

pub async fn install_extension(machine_id: String, request: String) -> Result<(), String> {
    runtime::run(crate::extensions::install(machine_id, request)).await
}

pub async fn save_mcp_server(
    machine_id: String,
    request: String,
) -> Result<PhoneMcpServer, String> {
    runtime::run(crate::mcp::save(machine_id, request)).await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneExtensionRef {
    pub id: String,
    pub revision: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneExtensionView {
    pub reference: PhoneExtensionRef,
    pub name: String,
    pub version: String,
    pub kind: String,
    pub enabled: bool,
    pub available_tools: Vec<String>,
    pub granted_tools: Vec<String>,
    pub instructions_granted: bool,
    pub digest: String,
    pub versions: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneExtensionPage {
    pub items: Vec<PhoneExtensionView>,
    pub next_after: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneExtensionVersionPage {
    pub reference: PhoneExtensionRef,
    pub revisions: Vec<i64>,
    pub next_before: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneMcpRef {
    pub id: String,
    pub revision: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneMcpTool {
    pub name: String,
    pub description: String,
    pub input_schema: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneMcpServer {
    pub reference: PhoneMcpRef,
    pub name: String,
    /// The stored definition as JSON. Credentials are only named references.
    pub definition: String,
    pub enabled: bool,
    pub tools: Vec<PhoneMcpTool>,
    pub granted_tools: Vec<String>,
    pub discovery: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneMcpPage {
    pub items: Vec<PhoneMcpServer>,
    pub next_after: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PhoneMcpDiscoveryState {
    Pending,
    Confirmed,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneMcpDiscovery {
    pub reference: PhoneMcpRef,
    pub operation_id: String,
    pub state: PhoneMcpDiscoveryState,
}

/// One bounded page of installed extensions.
pub async fn extensions_list(
    machine_id: String,
    after: Option<String>,
) -> Result<PhoneExtensionPage, String> {
    runtime::run(crate::extensions::list(machine_id, after)).await
}

pub async fn configure_extension(
    machine_id: String,
    reference: PhoneExtensionRef,
    enabled: bool,
    granted_tools: Vec<String>,
    instructions_granted: bool,
) -> Result<PhoneExtensionView, String> {
    runtime::run(crate::extensions::configure(
        machine_id,
        reference,
        enabled,
        granted_tools,
        instructions_granted,
    ))
    .await
}

pub async fn extension_versions(
    machine_id: String,
    reference: PhoneExtensionRef,
    before: Option<i64>,
) -> Result<PhoneExtensionVersionPage, String> {
    runtime::run(crate::extensions::versions(machine_id, reference, before)).await
}

pub async fn rollback_extension(
    machine_id: String,
    reference: PhoneExtensionRef,
    version_revision: i64,
) -> Result<PhoneExtensionView, String> {
    runtime::run(crate::extensions::rollback(
        machine_id,
        reference,
        version_revision,
    ))
    .await
}

pub async fn uninstall_extension(
    machine_id: String,
    reference: PhoneExtensionRef,
) -> Result<(), String> {
    runtime::run(crate::extensions::uninstall(machine_id, reference)).await
}

/// One bounded page of the machine's saved MCP definitions.
pub async fn mcp_list(machine_id: String, after: Option<String>) -> Result<PhoneMcpPage, String> {
    runtime::run(crate::mcp::list(machine_id, after)).await
}

pub async fn configure_mcp_server(
    machine_id: String,
    reference: PhoneMcpRef,
    enabled: bool,
    granted_tools: Vec<String>,
) -> Result<PhoneMcpServer, String> {
    runtime::run(crate::mcp::configure(
        machine_id,
        reference,
        enabled,
        granted_tools,
    ))
    .await
}

pub async fn discover_mcp_tools(
    machine_id: String,
    reference: PhoneMcpRef,
    operation_id: String,
) -> Result<PhoneMcpServer, String> {
    runtime::run(crate::mcp::discover(machine_id, reference, operation_id)).await
}

pub async fn inspect_mcp_discovery(
    machine_id: String,
    reference: PhoneMcpRef,
    operation_id: String,
) -> Result<PhoneMcpDiscovery, String> {
    runtime::run(crate::mcp::inspect(machine_id, reference, operation_id)).await
}

pub async fn remove_mcp_server(machine_id: String, reference: PhoneMcpRef) -> Result<(), String> {
    runtime::run(crate::mcp::remove(machine_id, reference)).await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneConnectorDetail {
    pub id: String,
    pub revision: i64,
    /// The saved draft, in the same form accepted by save_connector. No credentials.
    pub draft: String,
    pub bot_id: String,
    pub active_connection_id: Option<String>,
    pub binding_revision: i64,
    pub credential_configured: bool,
    pub platform_identity: Option<String>,
    pub last_activity_at: Option<i64>,
    pub status: String,
    pub explanation: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneConnectorDestination {
    pub source_id: String,
    pub conversation_id: String,
    pub thread_id: Option<String>,
    pub direct: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneConnectorTest {
    pub operation_id: String,
    pub connection_id: String,
    pub expected_revision: i64,
    pub expected_binding_revision: i64,
    pub destination: PhoneConnectorDestination,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PhoneDeliveryState {
    Pending,
    Claimed,
    Sent,
    Rejected,
    Unknown,
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneConnectorDelivery {
    pub id: String,
    pub state: PhoneDeliveryState,
    pub explanation: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneConnectorActivity {
    pub sequence: i64,
    pub connection_id: String,
    pub kind: String,
    pub at: i64,
    pub explanation: String,
    pub work_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneConnectorActivityPage {
    pub items: Vec<PhoneConnectorActivity>,
    pub next: i64,
    pub has_more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneSenderGrant {
    pub id: String,
    pub revision: i64,
    pub enabled: bool,
    /// Saved restrictions only, in the same form accepted by the grant save.
    pub restrictions: String,
    pub requires_reconfirmation: bool,
    pub explanation: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneSenderGrantPage {
    pub items: Vec<PhoneSenderGrant>,
    pub next_after: Option<String>,
    pub has_more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneSenderGrantReceipt {
    pub id: String,
    pub revision: i64,
}

pub async fn connector_detail(
    machine_id: String,
    connection_id: String,
) -> Result<PhoneConnectorDetail, String> {
    runtime::run(crate::connectors::detail(machine_id, connection_id)).await
}

pub async fn test_connector_message(
    machine_id: String,
    request: PhoneConnectorTest,
) -> Result<PhoneConnectorDelivery, String> {
    runtime::run(crate::connectors::test_message(machine_id, request)).await
}

pub async fn connector_activity(
    machine_id: String,
    connection_id: String,
    after: i64,
    limit: u16,
) -> Result<PhoneConnectorActivityPage, String> {
    runtime::run(crate::connectors::activity(
        machine_id,
        connection_id,
        after,
        limit,
    ))
    .await
}

pub async fn connector_sender_grants(
    machine_id: String,
    connection_id: String,
    after: Option<String>,
    limit: u16,
) -> Result<PhoneSenderGrantPage, String> {
    runtime::run(crate::connectors::grants(
        machine_id,
        connection_id,
        after,
        limit,
    ))
    .await
}

pub async fn save_connector_sender_grant(
    machine_id: String,
    request: String,
) -> Result<PhoneSenderGrantReceipt, String> {
    runtime::run(crate::connectors::save_grant(machine_id, request)).await
}

pub async fn revoke_connector_sender_grant(
    machine_id: String,
    grant_id: String,
    expected_revision: i64,
    confirmed: bool,
) -> Result<(), String> {
    runtime::run(crate::connectors::revoke_grant(
        machine_id,
        grant_id,
        expected_revision,
        confirmed,
    ))
    .await
}

/// One bot connector on the Connectors page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectorRow {
    pub id: String,
    pub label: String,
    /// The bot platform, such as Discord.
    pub service: String,
    pub status: String,
    /// The backend's plain explanation of the connector's state.
    pub explanation: String,
}

/// The bot connectors configured on the machine.
pub async fn connectors_list(machine_id: String) -> Result<Vec<ConnectorRow>, String> {
    runtime::run(crate::connectors::list(machine_id)).await
}

/// Asks a connector that gave up to connect again, at its current revision.
pub async fn connector_reconnect(machine_id: String, connection_id: String) -> Result<(), String> {
    runtime::run(crate::connectors::reconnect(machine_id, connection_id)).await
}

/// Loads the revisioned editor configuration without launching an editor or shell.
pub async fn editor_settings(machine_id: String) -> Result<String, String> {
    runtime::run(crate::editor_settings::load(machine_id)).await
}

/// Saves editor preferences against the configuration revision the page read.
pub async fn save_editor_settings(
    machine_id: String,
    configuration: String,
) -> Result<String, String> {
    runtime::run(crate::editor_settings::save(machine_id, configuration)).await
}

/// One stored secret on the Secrets page. Its value is never part of the row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretRow {
    pub name: String,
    pub state: String,
    pub id: String,
    pub revision: i64,
    /// Safe metadata only; never the saved value.
    pub definition: String,
}

/// Saves write-only secret input and safe metadata under an exact revision.
pub async fn save_secret(machine_id: String, request: String) -> Result<(), String> {
    runtime::run(crate::secrets::save(machine_id, request)).await
}

/// A bounded audit page for the selected secret, in the service's JSON format.
pub async fn secret_audit(
    machine_id: String,
    id: String,
    before: Option<i64>,
) -> Result<String, String> {
    runtime::run(crate::secrets::audit(machine_id, id, before)).await
}

/// One page of candidates from the machine's proxy and MCP definitions.
pub async fn secret_consumer_candidates(
    machine_id: String,
    project_directory_id: Option<String>,
    after: Option<String>,
) -> Result<String, String> {
    runtime::run(crate::secrets::candidates(
        machine_id,
        project_directory_id,
        after,
    ))
    .await
}

/// Changes only who can use the selected secret; never replaces its value.
pub async fn save_secret_consumers(
    machine_id: String,
    selected: SecretRow,
    consumers: String,
) -> Result<SecretRow, String> {
    runtime::run(crate::secrets::save_consumers(
        machine_id, selected, consumers,
    ))
    .await
}

pub async fn revoke_secret(machine_id: String, id: String, revision: i64) -> Result<(), String> {
    runtime::run(crate::secrets::revoke(machine_id, id, revision)).await
}

pub async fn delete_secret(machine_id: String, id: String, revision: i64) -> Result<(), String> {
    runtime::run(crate::secrets::delete(machine_id, id, revision)).await
}

/// Reads the selected machine's revisioned proxy configuration.
pub async fn network_settings(machine_id: String) -> Result<String, String> {
    runtime::run(crate::network_settings::load(machine_id)).await
}

/// Configured services that can be selected for a proxy override.
pub async fn network_targets(machine_id: String) -> Result<String, String> {
    runtime::run(crate::network_settings::targets(machine_id)).await
}

/// Saves proxy configuration against the revision the phone read.
pub async fn save_network_settings(machine_id: String, request: String) -> Result<String, String> {
    runtime::run(crate::network_settings::save(machine_id, request)).await
}

/// Owned bots available for portable chat export and import.
pub async fn backup_bots(machine_id: String) -> Result<String, String> {
    runtime::run(crate::backup_settings::bots(machine_id)).await
}

/// Portable agent profiles or visible bot chats, without credentials.
pub async fn export_backup(machine_id: String, request: String) -> Result<String, String> {
    runtime::run(crate::backup_settings::export(machine_id, request)).await
}

/// Validate an import without changing existing data.
pub async fn preview_backup_import(machine_id: String, request: String) -> Result<String, String> {
    runtime::run(crate::backup_settings::preview(machine_id, request)).await
}

/// Apply the exact reviewed import preview and revision.
pub async fn apply_backup_import(machine_id: String, request: String) -> Result<String, String> {
    runtime::run(crate::backup_settings::apply(machine_id, request)).await
}

/// Installed server build and update support.
pub async fn update_settings(machine_id: String) -> Result<String, String> {
    runtime::run(crate::update_settings::load(machine_id)).await
}

/// Notices shipped with the installed server build.
pub async fn server_licences(machine_id: String) -> Result<String, String> {
    runtime::run(crate::update_settings::licences(machine_id)).await
}

/// Checks without installing an update.
pub async fn check_server_update(machine_id: String, revision: u64) -> Result<String, String> {
    runtime::run(crate::update_settings::check(machine_id, revision)).await
}

/// Reviews restart effects before installation.
pub async fn preview_server_update(
    machine_id: String,
    revision: u64,
    candidate_id: String,
) -> Result<String, String> {
    runtime::run(crate::update_settings::preview(
        machine_id,
        revision,
        candidate_id,
    ))
    .await
}

/// Applies only the reviewed installation-owner preview.
pub async fn apply_server_update(machine_id: String, request: String) -> Result<String, String> {
    runtime::run(crate::update_settings::apply(machine_id, request)).await
}

/// Checks an uncertain operation without repeating installation.
pub async fn server_update_status(
    machine_id: String,
    operation_id: String,
) -> Result<String, String> {
    runtime::run(crate::update_settings::status(machine_id, operation_id)).await
}

/// Actual disk measurements and infrastructure paths on the selected machine.
pub async fn storage_settings(machine_id: String) -> Result<String, String> {
    runtime::run(crate::storage_settings::load(machine_id)).await
}

/// The stored secrets on the machine: names and states only.
pub async fn secrets_list(machine_id: String) -> Result<Vec<SecretRow>, String> {
    runtime::run(crate::secrets::list(machine_id)).await
}

pub async fn project_secrets(
    machine_id: String,
    project_id: i64,
) -> Result<Vec<SecretRow>, String> {
    runtime::run(crate::secrets::list_project(machine_id, Some(project_id))).await
}

pub async fn diagnostics_bundle(machine_id: String) -> Result<String, String> {
    runtime::run(crate::diagnostics::bundle(machine_id)).await
}

pub async fn check_network_settings(machine_id: String, revision: i64) -> Result<String, String> {
    runtime::run(crate::network_settings::check(machine_id, revision)).await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedFileRow {
    pub directory_id: String,
    pub file: AttachmentInfo,
    pub kind: String,
    pub size_label: String,
    pub image_preview: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedFilePage {
    pub directory_id: String,
    pub rows: Vec<SavedFileRow>,
    pub next_after: Option<String>,
}

pub async fn saved_files(
    machine_id: String,
    directory_id: String,
    after: Option<String>,
) -> Result<SavedFilePage, String> {
    runtime::run(crate::saved_files::list(machine_id, directory_id, after)).await
}

pub async fn attach_saved_file(
    machine_id: String,
    chat_id: i64,
    expected_revision: i64,
    directory_id: String,
    id: String,
    copy_to_chat: bool,
) -> Result<AttachmentInfo, String> {
    runtime::run(crate::saved_files::attach(
        machine_id,
        chat_id,
        expected_revision,
        directory_id,
        id,
        copy_to_chat,
    ))
    .await
}

pub async fn retire_saved_file(
    machine_id: String,
    directory_id: String,
    id: String,
) -> Result<String, String> {
    runtime::run(crate::saved_files::retire(machine_id, directory_id, id)).await
}

pub async fn saved_file_preview(
    machine_id: String,
    directory_id: String,
    id: String,
    expanded: bool,
) -> Result<Option<Vec<u8>>, String> {
    runtime::run(crate::saved_files::preview(
        machine_id,
        directory_id,
        id,
        expanded,
    ))
    .await
}

pub async fn saved_file_chunk(
    machine_id: String,
    directory_id: String,
    id: String,
    offset: u64,
) -> Result<AttachmentChunk, String> {
    runtime::run(crate::saved_files::chunk(
        machine_id,
        directory_id,
        id,
        offset,
    ))
    .await
}

// Phone tools. Revisions and session sequences come from the owning runtime.
#[derive(Debug, Clone)]
pub struct PhoneFileEntry {
    pub name: String,
    pub directory: bool,
}
#[derive(Debug, Clone)]
pub struct PhoneDirectory {
    pub entries: Vec<PhoneFileEntry>,
    pub truncated: bool,
}
#[derive(Debug, Clone)]
pub struct PhoneFile {
    pub directory_id: String,
    pub path: String,
    pub revision: String,
    pub content: String,
}
#[derive(Debug, Clone)]
pub struct PhoneTerminalView {
    pub session_id: String,
    pub next_sequence: u64,
    pub rows: Vec<Vec<PhoneTerminalCell>>,
    pub cursor_visible: bool,
    pub cursor_row: u16,
    pub cursor_col: u16,
    pub running: bool,
    pub detail: Option<String>,
}
#[derive(Debug, Clone)]
pub struct PhoneTerminalCell {
    pub text: String,
    pub wide: bool,
    pub continuation: bool,
    pub foreground: Option<u32>,
    pub background: Option<u32>,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub inverse: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneSubagentBar {
    pub label: String,
    pub agents: Vec<PhoneBarAgent>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneBarAgent {
    pub chat_id: i64,
    pub name: String,
    pub task: String,
    pub live: bool,
}

#[derive(Debug, Clone)]
pub struct PhoneWorker {
    pub run_id: String,
    pub chat_id: i64,
    pub name: String,
    pub assignment: String,
    pub model: Option<String>,
    pub status: String,
    pub active: bool,
    pub error: Option<String>,
    /// Unix seconds, when recorded by the machine.
    pub created_at: Option<i64>,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
}
#[derive(Debug, Clone)]
pub struct PhoneCheckout {
    pub branch: String,
    pub path: String,
    pub branches: Vec<PhoneBranch>,
    pub worktrees: Vec<String>,
}
#[derive(Debug, Clone)]
pub struct PhoneBranch {
    pub name: String,
    pub object_id: String,
}
pub async fn phone_checkout(machine_id: String, chat_id: i64) -> Result<PhoneCheckout, String> {
    runtime::run(crate::workspace::checkout(machine_id, chat_id)).await
}
/// Call after confirming the selected branch/worktree and saving editor changes.
pub async fn phone_select_checkout(
    machine_id: String,
    chat_id: i64,
    branch: Option<PhoneBranch>,
    worktree: Option<String>,
) -> Result<(), String> {
    runtime::run(crate::workspace::select_checkout(
        machine_id, chat_id, branch, worktree,
    ))
    .await
}
pub async fn phone_files(
    machine_id: String,
    chat_id: i64,
    path: String,
) -> Result<PhoneDirectory, String> {
    runtime::run(crate::workspace::files(machine_id, chat_id, path)).await
}
pub async fn phone_open_file(
    machine_id: String,
    chat_id: i64,
    path: String,
) -> Result<PhoneFile, String> {
    runtime::run(crate::workspace::open_file(machine_id, chat_id, path)).await
}
pub async fn phone_save_file(
    machine_id: String,
    chat_id: i64,
    file: PhoneFile,
) -> Result<PhoneFile, String> {
    runtime::run(crate::workspace::save_file(machine_id, chat_id, file)).await
}
/// Call only after the person acknowledges full host OS access.
pub async fn phone_start_terminal(
    machine_id: String,
    chat_id: i64,
    operation_id: String,
    cols: u16,
    rows: u16,
) -> Result<PhoneTerminalView, String> {
    runtime::run(crate::workspace::start_terminal(
        machine_id,
        chat_id,
        operation_id,
        cols,
        rows,
    ))
    .await
}
pub async fn phone_read_terminal(
    machine_id: String,
    chat_id: i64,
    session_id: String,
) -> Result<PhoneTerminalView, String> {
    runtime::run(crate::workspace::read_terminal(
        machine_id, chat_id, session_id,
    ))
    .await
}
pub async fn phone_terminal_input(
    machine_id: String,
    chat_id: i64,
    session_id: String,
    sequence: u64,
    text: String,
    close: bool,
) -> Result<PhoneTerminalView, String> {
    runtime::run(crate::workspace::terminal_input(
        machine_id, chat_id, session_id, sequence, text, close,
    ))
    .await
}
pub async fn phone_resize_terminal(
    machine_id: String,
    chat_id: i64,
    session_id: String,
    sequence: u64,
    cols: u16,
    rows: u16,
) -> Result<PhoneTerminalView, String> {
    runtime::run(crate::workspace::resize_terminal(
        machine_id, chat_id, session_id, sequence, cols, rows,
    ))
    .await
}
pub async fn phone_subagent_bar(
    machine_id: String,
    chat_id: i64,
    viewing_worker_chat: Option<i64>,
) -> Result<PhoneSubagentBar, String> {
    runtime::run(crate::workspace::subagent_bar(
        machine_id,
        chat_id,
        viewing_worker_chat,
    ))
    .await
}

pub async fn phone_subagents(machine_id: String, chat_id: i64) -> Result<Vec<PhoneWorker>, String> {
    runtime::run(crate::workspace::subagents(machine_id, chat_id)).await
}

#[derive(Debug, Clone)]
pub struct PhoneBrowserTab {
    pub id: u32,
    pub url: String,
    pub title: String,
    pub active: bool,
    pub can_go_back: Option<bool>,
    pub can_go_forward: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct PhoneBrowserView {
    pub session: u64,
    pub tabs: Vec<PhoneBrowserTab>,
    pub url: String,
    pub title: String,
    pub lease: Vec<u8>,
    pub detail: Option<String>,
    pub agent_grant: Option<String>,
    pub running: Option<bool>,
    pub held_elsewhere: Option<bool>,
}
#[derive(Debug, Clone)]
pub enum PhoneBrowserUpdate {
    View {
        view: PhoneBrowserView,
    },
    Frame {
        data: String,
        width: u32,
        height: u32,
    },
    Audio {
        data: String,
        sample_rate: u32,
        channels: u16,
    },
    Gap,
    Error {
        message: String,
    },
}
#[derive(Debug, Clone, Copy)]
pub enum PhoneBrowserAction {
    NewTab,
    SelectTab,
    CloseTab,
    Back,
    Forward,
    Reload,
    Navigate,
    Click,
    Type,
    ScrollUp,
    ScrollDown,
    Press,
}
#[flutter_rust_bridge::frb(opaque)]
pub struct BrowserWatch {
    cancelled: tokio::sync::watch::Sender<bool>,
}
#[flutter_rust_bridge::frb(sync)]
pub fn new_browser_watch() -> BrowserWatch {
    BrowserWatch {
        cancelled: tokio::sync::watch::channel(false).0,
    }
}
#[flutter_rust_bridge::frb(sync)]
pub fn cancel_browser_watch(watch: &BrowserWatch) {
    watch.cancelled.send_replace(true);
}
pub async fn phone_watch_browser(
    machine_id: String,
    profile: String,
    watch: &BrowserWatch,
    sink: StreamSink<PhoneBrowserUpdate>,
) {
    runtime::run_until_done(runtime::until_cancelled(
        watch.cancelled.subscribe(),
        crate::browser::watch(machine_id, profile, sink),
    ))
    .await;
}
pub async fn phone_browser_profiles(machine_id: String) -> Result<String, String> {
    runtime::run(crate::browser::profiles(machine_id)).await
}

pub async fn phone_change_browser_profiles(
    machine_id: String,
    request_json: String,
) -> Result<String, String> {
    runtime::run(crate::browser::change_profiles(machine_id, request_json)).await
}

pub async fn phone_browser_control(
    machine_id: String,
    profile: String,
    take: bool,
    lease: Vec<u8>,
) -> Result<PhoneBrowserView, String> {
    runtime::run(crate::browser::control(machine_id, profile, take, lease)).await
}
pub async fn phone_browser_input(
    machine_id: String,
    profile: String,
    lease: Vec<u8>,
    action: PhoneBrowserAction,
    text: String,
    x: f64,
    y: f64,
) -> Result<PhoneBrowserView, String> {
    runtime::run(crate::browser::input(
        machine_id, profile, lease, action, text, x, y,
    ))
    .await
}
pub async fn phone_browser_grant(
    machine_id: String,
    profile: String,
    grant: String,
) -> Result<PhoneBrowserView, String> {
    runtime::run(crate::browser::set_grant(machine_id, profile, grant)).await
}

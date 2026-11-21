//! The open chat: transcript, streaming run, ask-user questions, drafts and the
//! composer. Network calls run on the tokio side; results come back here on
//! GPUI's executor and are applied in batches.

mod files;
pub(crate) mod markdown;
mod projects;
mod questions;
use kanto_frontend_shared::conversations::replay;
mod browser;
mod retry;
mod rows;
mod sidebar;
mod subagent_bar;
#[cfg(test)]
mod tests;
pub(crate) mod transcript;
mod worktrees;

use crate::editor::link::EditorLink;
use crate::settings::appearance::background;
use crate::theme::px;
use crate::{
    composer::{
        attachments::{self, Chip},
        Category, Choice, Composer, ComposerEvent, ComposerState, ModelChoice, RuntimeView,
    },
    icons, net,
    session::Session,
    theme::Theme,
};
use futures_util::{SinkExt, StreamExt};
use gpui::Image;
use gpui::{
    div, list, prelude::*, AnyElement, ClickEvent, Context, Entity, EventEmitter, ListAlignment,
    ListScrollEvent, ListState, Subscription, Task, Timer, Window,
};
use kanto_client::{browser_sessions::BrowserSessionConnection, projects::ProjectConnection};
use kanto_client::{
    connection::{
        ClientError, GoalConnection, RunEvents, RunSubmissionConnection, RuntimeConnection,
    },
    conversations::{drafts::ComposerDraftConnection, ConversationConnection},
    native::NativeConnection,
    providers::{ProviderAccountsConnection, ProviderCatalogConnection},
    runs::RunHistoryConnection,
};
use kanto_contracts::projects::PrepareChatWorkspace;
use kanto_contracts::{
    configuration::StoredAgent,
    conversations::{
        drafts::{ComposerDraft, SaveComposerDraft},
        sessions::{ChatRuntimeSelection, DefaultRuntimeSelection},
        transcript::{
            ContentRequest, TranscriptEntry, TranscriptPage, TranscriptRequest, PAGE_SIZE,
        },
        ChatGoal,
    },
    providers::{
        accounts::ProviderAccountView, catalog::CatalogModelView,
        model_settings::ModelSettingsTarget, ThinkingVariant,
    },
    runs::{
        access::AccessScope, questions::PendingQuestion, ActiveAgentRun, AgentChatIntent,
        AgentEvent, AgentRunMode, RunStop, SequencedAgentEvent, StartedAgentRun, UsageLimitResume,
    },
};
use kanto_frontend_shared::conversations::run_projection::{
    MessageChange, RunProgress, RunProjection,
};
use kanto_frontend_shared::presentation::runtime_selection::{ready_account, starting_provider};
use rows::{opening_rows, row_from_message, rows_from_stored, ActivityRow, Fold, Row};
use std::sync::Arc;
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

/// Quiet period after the last keystroke before a draft is saved.
const DRAFT_SAVE_DELAY: Duration = Duration::from_millis(400);
/// A send the server refused because the chat's model is gone.
const MODEL_GONE: &str = "This model isn't available anymore. Pick another model.";
const RUN_FAILURE: &str = "Couldn't finish.";
const SELECT_TEXT_NOTICE: &str = "Select some text first.";
const SEND_FAILURE: &str = "Couldn't send the message. Try again.";

/// Retry only a failed read, never a send. The view-owned task cancels the
/// request and its backoff together when the chat changes. Successful reads
/// stop here; live updates still come from the run's push stream.
async fn read_quietly<T, F, Fut>(mut read: F) -> Result<T, String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, String>>,
{
    let mut delay = Duration::from_secs(1);
    loop {
        match read().await {
            Ok(value) => return Ok(value),
            Err(_) => {
                tokio::time::sleep(delay).await;
                delay = (delay * 2).min(Duration::from_secs(30));
            }
        }
    }
}

fn unix_seconds() -> i64 {
    std::time::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_secs() as i64
}

/// Width of the transcript and composer column, as in the web app.
fn column_width() -> f32 {
    if crate::settings::prefs::current().wide_chat {
        1008.
    } else {
        756.
    }
}

/// What the window needs to know about a chat view.
#[derive(Clone, Debug)]
pub enum ChatEvent {
    /// The view's new chat got its row on the first send.
    Created(i64),
    /// The Advanced model settings row was chosen: the window opens the dialog for this target.
    AdvancedSettings(ModelSettingsTarget),
    PoolsAndModels,
    /// "Saved files" was chosen: the window opens the library for this chat. `None`
    /// for a new chat, which has no files yet.
    SavedFiles(Option<i64>),
    /// A message's fork action was chosen and the fork exists: the window opens it in a tab.
    Forked(i64),
    /// A link to the editor was chosen: the window opens it in the editor tab.
    OpenEditor(EditorLink),
}

impl EventEmitter<ChatEvent> for ChatView {}

gpui::actions!(chat, [AddSelectedText]);

pub(crate) fn surface_selection_pill(theme: Theme) -> impl IntoElement {
    markdown::selection_pill(
        markdown::ADD_TO_CHAT,
        icons::PLUS,
        theme,
        |_, window, cx| {
            window.dispatch_action(Box::new(AddSelectedText), cx);
        },
    )
}

pub struct ChatView {
    session: Session,
    chat_id: Option<i64>,
    /// Bumped on every chat switch. Late replies from an older chat are dropped.
    epoch: u64,
    rows: Vec<Row>,
    folds: Vec<Fold>,
    activity: Vec<ActivityRow>,
    flipped_activity: HashSet<usize>,
    new_row: Option<usize>,
    reveal_new: bool,
    mark_after_render: Option<i64>,
    transcript_visible: bool,
    list: ListState,
    /// Whether the list is bottom-anchored: the transcript overflows the pane.
    list_bottom: bool,
    /// The overflow the last layout measured. A change means the next frame decides again.
    list_overflow: gpui::Pixels,
    /// The settings generation the list was last measured at.
    seen_generation: u64,
    /// Folded runs the user opened, by the row index of their first call.
    open_runs: HashSet<usize>,
    /// Calls the reader opened or closed against the view's default, by row index.
    flipped_calls: HashSet<usize>,
    /// Script outputs the reader unfolded past their first lines, by row index.
    unfolded_outputs: HashSet<usize>,
    /// Settings › Chat › Transcript, cycled with Ctrl+O. A change drops the choices above.
    tool_view: kanto_contracts::device_preferences::ToolCallView,
    tool_view_toast: Option<Task<()>>,
    codemode: kanto_contracts::device_preferences::CodemodeCallView,
    /// The calls each script card lists, by the exec's row index.
    scripts: rows::Scripts,
    thinking: kanto_contracts::device_preferences::ThinkingView,
    closed_reasoning: HashSet<usize>,
    transcript_focus: gpui::FocusHandle,
    browser_quote: Option<String>,
    answer_pick: std::rc::Rc<std::cell::RefCell<Option<markdown::AnswerPick>>>,
    subagent_bar: Option<Entity<subagent_bar::SubagentBar>>,
    viewing: HashMap<i64, i64>,
    panel_focus: gpui::FocusHandle,
    questions: Vec<PendingQuestion>,
    forms: HashMap<String, questions::Form>,
    question_names: HashMap<String, String>,
    run: Option<ActiveRun>,
    retry_turn: retry::RetryTurn,
    limit_menu: bool,
    limit_error: bool,
    limit_saving: bool,
    limit_accounts: Option<Vec<ProviderAccountView>>,
    /// Transcript snapshot for this chat; older pages are read through it.
    through: i64,
    older: Option<i64>,
    loading: bool,
    loading_older: bool,
    /// Only the newest preference request may reconcile this view.
    preference_change: u64,
    preference_saved: Option<futures_channel::oneshot::Receiver<()>>,
    runtime: Option<RuntimeChoice>,
    context_usage: Option<kanto_contracts::conversations::sessions::ChatContextUsage>,
    access: AccessScope,
    model_list: Option<Vec<ModelChoice>>,
    model_loading: bool,
    /// A new chat's first send is creating the chat; further sends wait for it.
    creating: bool,
    goal_request: Option<GoalRequest>,
    /// The agent roster for the main picker and @ mentions.
    agents: Option<Vec<StoredAgent>>,
    agents_loading: bool,
    /// The project the open chat is saved in, shown in the composer's strip.
    project_name: Option<String>,
    projects: Option<Vec<kanto_contracts::projects::ProjectDirectory>>,
    project_changing: bool,
    /// The project the open chat is in, and the scratch folder its files go to.
    project_id: Option<i64>,
    folder: Option<String>,
    /// The chat's project folder as directory id and path; `None` without a project.
    project_folder: Option<(String, String)>,
    /// The chat's worktree path inside the project; `None` runs in the project folder.
    worktree: Option<String>,
    worktrees: Option<Vec<Choice>>,
    /// The branch last read, with the project folder id and worktree it was read for.
    branch: Option<((String, Option<String>), String)>,
    /// The last reply's figures in words, for the strip under the composer.
    last_reply: String,
    /// The backdrop's fade, from an empty chat's look (0) to a conversation's (1).
    backdrop_fade: crate::motion::Transition,
    /// Thumbnails of the stored images the chat's messages sent, by file id.
    thumbnails: HashMap<String, Arc<Image>>,
    /// The last key given to a composer chip. Keys are unique across this view's chats.
    chip_keys: u64,
    drafts: HashMap<i64, Draft>,
    notice: Option<String>,
    /// The model the chat used is gone; a dialog asks for another one.
    model_unavailable: Option<String>,
    /// A fork of this chat is being made.
    forking: bool,
    composer: Entity<Composer>,
    tasks: Tasks,
    _subscriptions: Vec<Subscription>,
    /// Whether the right sidebar is open.
    sidebar_open: bool,
    sidebar_slide: crate::motion::Slide,
    /// The right sidebar. It is built the first time it opens.
    sidebar: Option<Entity<sidebar::ChatSidebar>>,
    _sidebar_events: Option<Subscription>,
}

/// One run this window is following.
struct ActiveRun {
    run_id: String,
    created_at: Option<i64>,
    retry: Option<rows::Retry>,
    after: i64,
    projection: RunProjection,
    /// Row index of each projection message, by message index.
    live_rows: Vec<usize>,
    cancel_requested: bool,
    /// Replayed reasoning the transcript already shows is left out.
    replay: replay::Replay,
}

#[derive(Clone, PartialEq, Eq)]
struct RuntimeChoice {
    agent_id: String,
    provider_id: String,
    model_id: String,
    model_label: String,
    thinking_variant: ThinkingVariant,
    /// Exact account/protocol or pool selected for execution.
    model_selection: Option<kanto_contracts::providers::pools::ModelSelection>,
}

/// The composer text of one chat, kept in step with the server's draft.
#[derive(Default)]
struct Draft {
    text: String,
    revision: u64,
    loaded: bool,
    dirty: bool,
    saving: bool,
    /// A send of this chat's text is in flight.
    sending: bool,
    pending_send: Option<PendingSend>,
    /// Goal commands stay in the draft until their plan is admitted.
    submitted_goal: Option<String>,
    /// Files attached to this chat, shown in the composer until a run takes them.
    attachments: Vec<Chip>,
    timer: Option<Task<()>>,
    read: Option<Task<()>>,
}

struct GoalRequest {
    epoch: u64,
    text: String,
    command: kanto_frontend_shared::commands::goal::GoalCommand,
    runtime: Option<RuntimeChoice>,
    attachment_ids: Vec<String>,
}

struct PendingSend {
    text: String,
    attachment_ids: Vec<String>,
    runtime: RuntimeChoice,
    epoch: u64,
}

/// Named slots: starting a new request replaces (and cancels) the old one.
#[derive(Default)]
struct Tasks {
    load: Option<Task<()>>,
    return_to_chat: Option<Task<()>>,
    completed: Option<Task<()>>,
    fork: Option<Task<()>>,
    stream: Option<Task<()>>,
    activity_clock: Option<Task<()>>,
    limit_read: Option<Task<()>>,
    retry_read: Option<Task<()>>,
    retry_send: Option<Task<()>>,
    limit_choices: Option<Task<()>>,
    older: Option<Task<()>>,
    models: Option<Task<()>>,
    agents: Option<Task<()>>,
    projects: Option<Task<()>>,
    advanced: Option<Task<()>>,
}

/// Everything a chat needs when it opens, read in one background pass.
struct Loaded {
    seen_through: Option<i64>,
    page: TranscriptPage,
    active: Option<ActiveAgentRun>,
    limit: Option<RunStop>,
    chat_runtime: Option<ChatRuntimeSelection>,
    default_runtime: Option<DefaultRuntimeSelection>,
    draft: ComposerDraft,
    through: i64,
    context_usage: Option<kanto_contracts::conversations::sessions::ChatContextUsage>,
}

/// Transcript pages carry only the first characters of a long message. Read the
/// rest, so the transcript shows what the runtime stored.
async fn complete_entries(
    connection: &NativeConnection,
    chat_id: i64,
    entries: &mut [TranscriptEntry],
) -> Result<(), String> {
    for entry in entries.iter_mut() {
        if entry.presentation_deferred && entry.message.tool_presentation_json.is_none() {
            entry.message.tool_presentation_json = connection
                .tool_presentation(chat_id, entry.message.id)
                .await
                .map_err(|error| error.to_string())?;
        }
        let mut offset = entry.message.content.chars().count() as u64;
        while offset < entry.content_chars {
            let page = connection
                .content_page(ContentRequest {
                    chat_id,
                    message_id: entry.message.id,
                    offset: offset as u32,
                })
                .await
                .map_err(|error| error.to_string())?;
            let received = page.text.chars().count() as u64;
            if received == 0 {
                return Err("The runtime returned an incomplete message.".to_owned());
            }
            entry.message.content.push_str(&page.text);
            offset += received;
        }
    }
    Ok(())
}

/// Eager reads for unread messages and run replay share the same cap.
const MAX_OPEN_ENTRIES: usize = 5_000;

async fn load_chat(connection: NativeConnection, chat_id: i64) -> Result<Loaded, String> {
    let summary = connection
        .list_chats()
        .await
        .map(|chats| chats.into_iter().find(|chat| chat.id == chat_id));
    let limit = summary
        .as_ref()
        .ok()
        .and_then(|chat| chat.as_ref())
        .and_then(|chat| chat.stop.clone());
    let seen = summary.map(|chat| chat.and_then(|chat| chat.seen_through));
    let chat_runtime = connection
        .load_chat_runtime(chat_id)
        .await
        .map_err(|error| error.to_string())?;
    let default_runtime = if chat_runtime.is_some() {
        None
    } else {
        connection
            .load_default_runtime()
            .await
            .map_err(|error| error.to_string())?
    };
    let active = connection
        .active_run(chat_id)
        .await
        .map_err(|error| error.to_string())?;
    // A live run's persisted rows stop at its snapshot; its events replay the rest.
    let through = active
        .as_ref()
        .map_or(i64::MAX, |run| run.transcript_message_id);
    let (mut page, seen_through) =
        opening_page(chat_id, through, active.is_some(), seen, |request| {
            connection.transcript_page(request)
        })
        .await
        .map_err(|error| error.to_string())?;
    complete_entries(&connection, chat_id, &mut page.entries).await?;
    let draft = connection
        .load_composer_draft(chat_id)
        .await
        .map_err(|error| error.to_string())?;
    let context_usage = connection
        .load_chat_context_usage(chat_id)
        .await
        .map_err(|error| error.to_string())?;
    Ok(Loaded {
        seen_through,
        context_usage,
        page,
        active,
        limit,
        chat_runtime,
        default_runtime,
        draft,
        through,
    })
}

async fn opening_page<F: std::future::Future<Output = Result<TranscriptPage, ClientError>>>(
    chat_id: i64,
    through: i64,
    active: bool,
    seen: Result<Option<i64>, ClientError>,
    mut fetch: impl FnMut(TranscriptRequest) -> F,
) -> Result<(TranscriptPage, Option<i64>), ClientError> {
    // A chat opens even when its seen mark can't be read.
    let seen_through = seen.ok().flatten();
    let mut page = fetch(TranscriptRequest {
        chat_id,
        before: None,
        through,
        limit: PAGE_SIZE,
    })
    .await?;
    // Keep the original mark and the older-page cursor. If the cap leaves the mark
    // outside the loaded window, the first visible message is already unread.
    while let Some(before) = page.next_before {
        let remaining = MAX_OPEN_ENTRIES - page.entries.len();
        if remaining == 0 || !(active || seen_through.is_some_and(|seen| before > seen)) {
            break;
        }
        let more = fetch(TranscriptRequest {
            chat_id,
            before: Some(before),
            through,
            limit: remaining.min(usize::from(PAGE_SIZE)) as u16,
        })
        .await?;
        page.entries.extend(more.entries);
        page.next_before = more.next_before;
    }
    Ok((page, seen_through))
}

fn runtime_choice(
    chat: Option<ChatRuntimeSelection>,
    default: Option<DefaultRuntimeSelection>,
) -> (Option<RuntimeChoice>, Option<AccessScope>) {
    match chat {
        Some(selection) => (
            Some(RuntimeChoice {
                agent_id: selection.agent_id,
                provider_id: selection.provider_id,
                model_label: selection.model_id.clone(),
                model_id: selection.model_id,
                thinking_variant: selection.thinking_variant,
                model_selection: selection.model_selection,
            }),
            selection.access_scope,
        ),
        None => (
            default.map(|selection| RuntimeChoice {
                agent_id: selection.agent_id,
                provider_id: selection.provider_id,
                model_label: selection.model_id.clone(),
                model_id: selection.model_id,
                thinking_variant: selection.thinking_variant,
                model_selection: selection.model_selection,
            }),
            None,
        ),
    }
}

/// The model choices a catalog offers for a chat: its conversation models, as the picker lists them.
fn model_choices(
    provider_id: &str,
    account_id: &str,
    models: &[CatalogModelView],
) -> Vec<ModelChoice> {
    models
        .iter()
        .filter(|model| model.is_conversation())
        .map(|model| ModelChoice {
            selection: Some(kanto_contracts::providers::pools::ModelSelection::Direct {
                provider_id: provider_id.to_owned(),
                account_id: account_id.to_owned(),
                model_id: model.id.clone(),
                protocol: model.protocol,
            }),
            notice: None,
            efforts: model
                .capabilities
                .reasoning
                .value()
                .filter(|reasoning| reasoning.supported && reasoning.wire_format.value().is_some())
                .map(|reasoning| {
                    std::iter::once(kanto_contracts::providers::ThinkingVariant::Default)
                        .chain(reasoning.variants.iter().copied())
                        .map(|variant| Choice {
                            id: variant.label().to_owned(),
                            label: variant.label().to_owned(),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            id: model.id.clone(),
            label: model.label.clone(),
        })
        .collect()
}

/// The new chat's runtime when the daemon stores no default. It follows the web: the provider is
/// the default one when it has a ready account, else the first provider that has one. Its only
/// ready account supplies the models, and the first conversation model is chosen with the default
/// effort and the default main agent.
async fn default_selection(
    connection: &NativeConnection,
) -> Result<(Option<RuntimeChoice>, Vec<ModelChoice>), String> {
    let mut accounts = Vec::new();
    for provider in kanto_contracts::providers::inventory::all_providers() {
        let rows = connection
            .list_provider_accounts(provider.id.to_owned())
            .await
            .map_err(|error| error.to_string())?;
        accounts.extend(rows);
    }
    let provider = starting_provider(&accounts);
    let provider_accounts: Vec<ProviderAccountView> = accounts
        .into_iter()
        .filter(|account| account.provider_id == provider)
        .collect();
    let Some(account) = ready_account(&provider_accounts) else {
        return Ok((None, Vec::new()));
    };
    let catalog = connection
        .list_provider_models(provider.clone(), account.id.clone())
        .await
        .map_err(|error| error.to_string())?;
    let runtime = catalog
        .models
        .iter()
        .find(|model| model.is_conversation())
        .map(|model| RuntimeChoice {
            agent_id: String::new(),
            provider_id: provider.clone(),
            model_label: model.label.clone(),
            model_id: model.id.clone(),
            thinking_variant: ThinkingVariant::Default,
            model_selection: Some(kanto_contracts::providers::pools::ModelSelection::Direct {
                provider_id: provider.clone(),
                account_id: account.id.clone(),
                model_id: model.id.clone(),
                protocol: model.protocol,
            }),
        });
    Ok((
        runtime,
        model_choices(&provider, &account.id, &catalog.models),
    ))
}

/// A transcript list. Bottom-anchored, it keeps the newest row in view once the transcript
/// overflows the pane. Top-aligned, a shorter transcript starts at the top of the pane.
fn new_transcript_list(cx: &mut Context<ChatView>, bottom: bool, count: usize) -> ListState {
    let alignment = if bottom {
        ListAlignment::Bottom
    } else {
        ListAlignment::Top
    };
    let list = ListState::new(count, alignment, px(1200.));
    // Scrolling to the top loads older transcript pages. The load runs on a
    // later executor turn, never inside the list's own layout pass.
    let weak = cx.entity().downgrade();
    list.set_scroll_handler(move |event: &ListScrollEvent, _window, cx| {
        let at_top = event.visible_range.start == 0;
        let weak = weak.clone();
        cx.spawn(async move |cx| {
            weak.update(cx, |chat, cx| {
                if at_top {
                    chat.load_older(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    });
    list
}

impl ChatView {
    fn latest_shown(&self) -> bool {
        !self.rows.is_empty()
            && self.list_bottom
            && self.list.logical_scroll_top().item_ix < self.list.item_count()
    }

    fn jump_latest(&mut self, cx: &mut Context<Self>) {
        // Keep every list slot, including a live line waiting for its first step.
        // Clear GPUI's reading offset so new rows are followed again.
        self.list.reset(self.list.item_count());
        cx.notify();
    }

    /// The list the transcript draws. GPUI fixes a list's alignment when it is created, so the
    /// list is created again when the transcript crosses between fitting the pane and overflowing
    /// it. The last layout measures the overflow, so a frame is requested when it changes and the
    /// next frame decides again.
    fn transcript_list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> ListState {
        let overflow = self.list.max_offset_for_scrollbar().height;
        if overflow != self.list_overflow {
            self.list_overflow = overflow;
            window.request_animation_frame();
        }
        let bottom = overflow > px(0.);
        if bottom != self.list_bottom {
            self.list_bottom = bottom;
            self.list = new_transcript_list(cx, bottom, self.activity.len());
        }
        self.list.clone()
    }

    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        let chat = cx.entity().downgrade();
        let composer = cx.new(|cx| {
            let mut composer = Composer::new(cx);
            composer.set_mention_connection(session.connection.clone());
            composer.set_question_renderer(Box::new(move |theme, window, cx| {
                chat.update(cx, |chat, cx| chat.render_question(theme, window, cx))
                    .unwrap_or_else(|_| div().into_any_element())
            }));
            composer
        });
        let subscription = cx.subscribe(
            &composer,
            |this: &mut Self, _composer, event: &ComposerEvent, cx| {
                this.on_composer_event(event.clone(), cx);
            },
        );
        let list = new_transcript_list(cx, false, 0);
        Self {
            session,
            chat_id: None,
            epoch: 0,
            rows: Vec::new(),
            folds: Vec::new(),
            activity: Vec::new(),
            flipped_activity: HashSet::new(),
            new_row: None,
            reveal_new: false,
            mark_after_render: None,
            transcript_visible: true,
            list,
            list_bottom: false,
            list_overflow: px(0.),
            seen_generation: crate::settings::prefs::generation(),
            open_runs: HashSet::new(),
            flipped_calls: HashSet::new(),
            unfolded_outputs: HashSet::new(),
            tool_view: crate::settings::prefs::current().tool_calls,
            tool_view_toast: None,
            codemode: crate::settings::prefs::current().codemode_calls,
            scripts: Default::default(),
            thinking: crate::settings::prefs::current().thinking,
            closed_reasoning: HashSet::new(),
            transcript_focus: cx.focus_handle(),
            browser_quote: None,
            answer_pick: Default::default(),
            subagent_bar: None,
            viewing: HashMap::new(),
            panel_focus: cx.focus_handle(),
            questions: Vec::new(),
            forms: HashMap::new(),
            question_names: HashMap::new(),
            run: None,
            limit_menu: false,
            retry_turn: retry::RetryTurn::default(),
            limit_error: false,
            limit_saving: false,
            limit_accounts: None,
            through: i64::MAX,
            older: None,
            loading: false,
            loading_older: false,
            preference_change: 0,
            preference_saved: None,
            runtime: None,
            context_usage: None,
            access: crate::settings::prefs::current().access,
            model_list: None,
            model_loading: false,
            creating: false,
            goal_request: None,
            agents: None,
            agents_loading: false,
            project_name: None,
            projects: None,
            project_changing: false,
            project_id: None,
            folder: None,
            project_folder: None,
            worktree: None,
            worktrees: None,
            branch: None,
            last_reply: String::new(),
            backdrop_fade: crate::motion::Transition::new(0., background::FADE),
            thumbnails: HashMap::new(),
            chip_keys: 0,
            drafts: HashMap::new(),
            notice: None,
            model_unavailable: None,
            forking: false,
            composer,
            tasks: Tasks::default(),
            _subscriptions: vec![subscription],
            sidebar_open: false,
            sidebar_slide: crate::motion::Slide::with_duration(false, crate::motion::SIDEBAR),
            sidebar: None,
            _sidebar_events: None,
        }
    }

    /// Show `message` above the composer until the next send or chat switch.
    pub fn show_notice(&mut self, message: String, cx: &mut Context<Self>) {
        self.notice = Some(message);
        cx.notify();
    }

    /// Whether a run is going in this chat. Its tab shows the running glyph.
    pub(crate) fn running(&self) -> bool {
        self.run.is_some()
    }

    pub(crate) fn close_surface(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.limit_menu {
            self.dismiss_limit_menu(cx);
            return true;
        }
        if self
            .composer
            .update(cx, |composer, cx| composer.escape(window, cx))
        {
            return true;
        }
        if self.sidebar_open {
            if let Some(sidebar) = &self.sidebar {
                sidebar.update(cx, |sidebar, cx| {
                    sidebar.key(
                        &gpui::KeyDownEvent {
                            keystroke: gpui::Keystroke::parse("escape").unwrap(),
                            is_held: false,
                        },
                        window,
                        cx,
                    )
                });
            }
            return true;
        }
        self.model_unavailable.is_some()
    }

    pub(crate) fn editing_composer(&self, window: &Window, cx: &gpui::App) -> bool {
        self.composer.read(cx).editing(window, cx)
    }

    fn add_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar_open
            && self.sidebar.as_ref().is_some_and(|side| {
                side.update(cx, |side, cx| side.add_browser_selection(window, cx))
            })
        {
            return;
        }
        let chip = if self.transcript_focus.is_focused(window) {
            markdown::AnswerPick::take(&mut self.answer_pick.borrow_mut())
        } else if self.sidebar_open {
            self.sidebar
                .as_ref()
                .and_then(|side| side.read(cx).selection_for_chat(window, cx))
        } else {
            None
        };
        self.composer.update(cx, |composer, cx| {
            if let Some(chip) = chip {
                composer.clear_notice(SELECT_TEXT_NOTICE, cx);
                composer.insert_selection(chip, window, cx);
            } else {
                composer.show_temporary_notice(SELECT_TEXT_NOTICE, cx);
            }
        });
        cx.notify();
    }

    pub fn focus_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer
            .update(cx, |composer, cx| composer.focus(window, cx));
    }

    /// The chat's name for a model, or its id when the chat uses another one.
    pub(crate) fn model_name(&self, model_id: &str) -> String {
        match &self.runtime {
            Some(runtime) if runtime.model_id == model_id => runtime.model_label.clone(),
            _ if model_id.is_empty() => "This model".to_owned(),
            _ => model_id.to_owned(),
        }
    }

    pub fn choose_category(
        &mut self,
        category: Category,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer.update(cx, |composer, cx| {
            composer.choose_category(category, window, cx)
        });
    }

    /// Closes the composer's open menu when the chat is left.
    pub fn dismiss_menus(&mut self, cx: &mut Context<Self>) {
        self.dismiss_limit_menu(cx);
        self.composer
            .update(cx, |composer, cx| composer.dismiss_menu(cx));
    }

    pub fn choose_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer
            .update(cx, |composer, cx| composer.choose_project(window, cx));
    }

    pub fn toggle_reasoning(&mut self, cx: &mut Context<Self>) {
        use kanto_contracts::device_preferences::ThinkingView;
        self.thinking = if self.thinking == ThinkingView::Full {
            ThinkingView::Compressed
        } else {
            ThinkingView::Full
        };
        self.closed_reasoning.clear();
        self.relayout_folds();
        self.list.reset(self.activity.len());
        cx.notify();
    }

    fn toggle_reasoning_row(&mut self, index: usize, cx: &mut Context<Self>) {
        if !self.closed_reasoning.remove(&index) {
            self.closed_reasoning.insert(index);
        }
        self.list.splice(index..index + 1, 1);
        cx.notify();
    }

    pub fn copy_last_response(&self, cx: &mut Context<Self>) {
        if !crate::settings::prefs::copy_allowed() {
            return;
        }
        if let Some(text) = self
            .rows
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, row)| match row {
                Row::Assistant { text, .. }
                    if self.run.is_none()
                        || self.rows[index + 1..]
                            .iter()
                            .any(|row| matches!(row, Row::User { .. })) =>
                {
                    Some(text)
                }
                _ => None,
            })
        {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone()));
        }
    }

    pub fn focus_transcript(&self, window: &mut Window) {
        window.focus(&self.transcript_focus);
    }

    pub fn focus_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar_open {
            window.focus(&self.panel_focus);
            if let Some(side) = &self.sidebar {
                side.update(cx, |side, _| side.request_focus());
                cx.notify();
            }
        } else {
            self.focus_composer(window, cx);
        }
    }

    /// Ctrl+O: Full, Minimal, Compressed, then Full again. Saved like a pick in Settings.
    pub fn toggle_tools(&mut self, cx: &mut Context<Self>) {
        use kanto_contracts::device_preferences::ToolCallView;
        let next = match self.tool_view {
            ToolCallView::Full => ToolCallView::Minimal,
            ToolCallView::Minimal => ToolCallView::Compressed,
            ToolCallView::Compressed => ToolCallView::Full,
        };
        match crate::settings::prefs::set(crate::settings::prefs::Prefs {
            tool_calls: next,
            ..crate::settings::prefs::current()
        }) {
            Ok(()) => {
                self.tool_view_toast = None;
                self.show_views(next, self.codemode, cx);
                cx.refresh_windows();
            }
            Err(_) => self.show_tool_view_save_error(cx),
        }
    }

    fn show_tool_view_save_error(&mut self, cx: &mut Context<Self>) {
        self.tool_view_toast = Some(cx.spawn(async move |this, cx| {
            Timer::after(Duration::from_secs(4)).await;
            let _ = this.update(cx, |chat, cx| {
                chat.tool_view_toast = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn tool_view_save_error(&self) -> Option<&'static str> {
        self.tool_view_toast
            .as_ref()
            .map(|_| "Couldn't save the Tool calls setting. Try again.")
    }

    /// Show calls in other views. Each call and stretch goes back to the view's default.
    fn show_views(
        &mut self,
        tools: kanto_contracts::device_preferences::ToolCallView,
        codemode: kanto_contracts::device_preferences::CodemodeCallView,
        cx: &mut Context<Self>,
    ) {
        self.tool_view = tools;
        self.codemode = codemode;
        self.flipped_calls.clear();
        self.open_runs.clear();
        self.flipped_activity.clear();
        self.unfolded_outputs.clear();
        self.relayout_folds();
        self.list.reset(self.activity.len());
        cx.notify();
    }

    /// Open a chat: restore its draft at once, then load its transcript and any live run.
    /// A new chat takes the daemon's default runtime, as a saved chat without one does.
    /// Forks the chat at a message, as the web's fork action does. The fork opens in a tab.
    fn fork_from(&mut self, message: i64, cx: &mut Context<Self>) {
        let Some(chat_id) = self.chat_id else {
            return;
        };
        if self.forking {
            return;
        }
        self.forking = true;
        self.notice = None;
        let connection = self.session.connection.clone();
        let request = net::spawn(cx, async move {
            connection
                .fork_chat(chat_id, message)
                .await
                .map(|fork| fork.id)
                .map_err(|error| error.to_string())
        });
        self.tasks.fork = Some(cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |chat, cx| chat.on_forked(result, cx)).ok();
        }));
        cx.notify();
    }

    fn on_forked(&mut self, result: Result<i64, String>, cx: &mut Context<Self>) {
        self.forking = false;
        self.notice = None;
        match result {
            Ok(chat_id) => cx.emit(ChatEvent::Forked(chat_id)),
            Err(_) => self.show_notice("Couldn't fork the chat. Try again.".into(), cx),
        }
        cx.notify();
    }

    pub fn start_new(&mut self, cx: &mut Context<Self>) {
        self.load_agents(cx);
        let connection = self.session.connection.clone();
        let request = net::spawn(cx, async move {
            let default = connection
                .load_default_runtime()
                .await
                .map_err(|error| error.to_string())?;
            match default {
                Some(default) => {
                    Ok::<_, String>((runtime_choice(None, Some(default)).0, Vec::new()))
                }
                None => default_selection(&connection).await,
            }
        });
        cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |chat, cx| {
                // A chat that has been sent or opened since keeps what it has.
                if let (None, Ok((runtime, models))) = (chat.chat_id, result) {
                    chat.runtime = runtime;
                    if !models.is_empty() {
                        chat.model_list = Some(models);
                    }
                    chat.sync_composer(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Opens or closes the right sidebar. Its files, terminal and subagents follow the chat shown.
    pub(crate) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        if self.sidebar_open && self.sidebar.is_none() {
            let session = self.session.clone();
            let side = cx.new(|cx| sidebar::ChatSidebar::new(session, cx));
            self._sidebar_events = Some(cx.subscribe(
                &side,
                |this, _, event: &sidebar::SidebarEvent, cx| match event {
                    sidebar::SidebarEvent::Quote(text) if this.sidebar_open => {
                        this.browser_quote = Some(text.clone());
                        cx.notify();
                    }
                    sidebar::SidebarEvent::Quote(_) => {}
                    sidebar::SidebarEvent::Close => {
                        this.sidebar_open = false;
                        this.composer
                            .update(cx, |composer, cx| composer.request_focus(cx));
                        cx.notify();
                    }
                },
            ));
            if let Some(agents) = &self.agents {
                side.update(cx, |side, cx| side.set_agent_profiles(agents.clone(), cx));
            }
            self.sidebar = Some(side);
        }
        if self.sidebar_open {
            if let Some(side) = &self.sidebar {
                side.update(cx, |side, _| side.request_focus());
            }
        } else {
            self.composer
                .update(cx, |composer, cx| composer.request_focus(cx));
        }
        self.sync_sidebar(cx);
        cx.notify();
    }

    /// A spawned-agent row's open action: the right panel's Subagents tab, on that agent.
    fn open_agent(
        &mut self,
        agent: kanto_frontend_shared::presentation::tool_views::SpawnedAgent,
        cx: &mut Context<Self>,
    ) {
        if !self.sidebar_open {
            self.toggle_sidebar(cx);
        }
        if let Some(side) = &self.sidebar {
            side.update(cx, |side, cx| side.open_subagent(agent, cx));
        }
    }

    pub(crate) fn panel_tab_command(
        &mut self,
        command: crate::navigation::Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(side) = self
            .sidebar
            .as_ref()
            .filter(|side| self.sidebar_open && side.read(cx).contains_focus(window, cx))
            .cloned()
        else {
            return false;
        };
        side.update(cx, |side, cx| side.tab_command(command, window, cx));
        true
    }

    pub(crate) fn panel_command(
        &mut self,
        command: crate::navigation::Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::navigation::Command;
        use kanto_frontend_shared::presentation::subagent_bar::AgentMove;
        if command == Command::MainChat || command == Command::NextSubagent {
            self.move_subagent(
                if command == Command::MainChat {
                    AgentMove::Main
                } else {
                    AgentMove::Next
                },
                window,
                cx,
            );
            return;
        }
        if !self.sidebar_open {
            self.toggle_sidebar(cx);
        }
        if let Some(side) = &self.sidebar {
            side.update(cx, |side, cx| match command {
                Command::AddressBar => side.focus_address(window, cx),
                _ => unreachable!(),
            });
        }
    }

    /// Stops the terminal in the right sidebar, when the chat's tab closes.
    pub(crate) fn stop_terminal(&self, cx: &mut Context<Self>) {
        if let Some(side) = &self.sidebar {
            side.update(cx, |side, cx| side.stop_terminal(cx));
        }
    }

    /// A chat without a saved project works in its own scratch folder. The sidebar lists that folder,
    /// the one the composer's uploads go to.
    fn load_chat_folder(&self, chat_id: i64, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        let request = net::spawn(cx, async move {
            connection
                .prepare_chat_workspace(PrepareChatWorkspace {
                    operation_id: format!("files-{chat_id}"),
                    chat_id,
                })
                .await
                .map_err(|error| error.to_string())
        });
        cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |chat, cx| {
                if let (Some(current), Ok(workspace)) = (chat.chat_id, result) {
                    if current == chat_id && chat.folder.is_none() {
                        chat.folder = Some(workspace.directory_id);
                        chat.sync_sidebar(cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Points the sidebar at the chat being shown.
    fn sync_sidebar(&self, cx: &mut Context<Self>) {
        if let Some(side) = &self.sidebar {
            let (chat_id, folder) = (self.chat_id, self.folder.clone());
            side.update(cx, |side, cx| side.set_chat(chat_id, folder, cx));
        }
    }

    pub fn open(&mut self, chat_id: i64, cx: &mut Context<Self>) {
        if self.chat_id == Some(chat_id) {
            return;
        }
        self.leave_chat(cx);
        self.open_subagent_owner(chat_id, cx);
        self.load(chat_id, cx);
    }

    pub(crate) fn set_transcript_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.transcript_visible == visible {
            return;
        }
        self.transcript_visible = visible;
        if !visible {
            self.tasks.return_to_chat = None;
            self.reveal_new = false;
            if let Some(index) = self.new_row.take() {
                self.list.splice(index..index + 1, 1);
            }
        } else if let Some(chat_id) = self.chat_id.filter(|_| !self.loading && self.run.is_none()) {
            // Open tabs keep their scroll and draft. Reload only if messages arrived while away.
            let epoch = self.epoch;
            let connection = self.session.connection.clone();
            let request = net::spawn(cx, async move {
                read_quietly(|| async {
                    connection
                        .list_chats()
                        .await
                        .map_err(|error| error.to_string())
                })
                .await
            });
            self.tasks.return_to_chat = Some(cx.spawn(async move |this, cx| {
                let result = request.await;
                let _ = this.update(cx, |chat, cx| {
                    chat.tasks.return_to_chat = None;
                    if chat.epoch == epoch && chat.run.is_none() && !chat.loading {
                        let unseen = result
                            .ok()
                            .and_then(|chats| {
                                chats.into_iter().find(|summary| summary.id == chat_id)
                            })
                            .is_some_and(|summary| {
                                matches!((summary.seen_through, summary.last_message_id),
                                (Some(seen), Some(last)) if seen < last)
                            });
                        if unseen {
                            chat.load(chat_id, cx);
                        }
                    }
                    cx.notify();
                });
            }));
        }
        cx.notify();
    }

    /// Show `chat_id` as loaded from the server. Replies to any earlier load or
    /// run in this view are ignored from now on.
    fn load(&mut self, chat_id: i64, cx: &mut Context<Self>) {
        self.epoch += 1;
        let switching = self.chat_id != Some(chat_id);
        self.chat_id = Some(chat_id);
        if switching {
            self.composer.update(cx, |composer, cx| {
                composer.clear_notice(SELECT_TEXT_NOTICE, cx)
            });
            self.rows.clear();
            self.folds.clear();
            self.activity.clear();
            self.flipped_activity.clear();
            self.new_row = None;
            self.reveal_new = false;
            self.mark_after_render = None;
            self.list.reset(0);
            self.open_runs.clear();
            self.flipped_calls.clear();
            self.unfolded_outputs.clear();
            self.closed_reasoning.clear();
            self.questions.clear();
            self.forms.clear();
            self.question_names.clear();
            self.refresh_question_slot(cx);
            self.older = None;
            self.runtime = None;
            self.context_usage = None;
            self.project_folder = None;
            self.worktree = None;
            self.worktrees = None;
            self.branch = None;
            self.last_reply.clear();
            self.access = crate::settings::prefs::current().access;
            self.model_list = None;
        }
        self.run = None;
        self.limit_menu = false;
        self.browser_quote = None;
        self.retry_turn = retry::RetryTurn::default();
        self.tasks.retry_read = None;
        self.tasks.retry_send = None;
        self.limit_error = false;
        self.limit_saving = false;
        self.limit_accounts = None;
        self.tasks.limit_read = None;
        self.tasks.limit_choices = None;
        self.tasks.activity_clock = None;
        self.relayout_folds();
        self.loading_older = false;
        self.loading = true;
        self.notice = None;
        self.model_loading = false;
        // A send still in flight finishes in the background; if it failed, its
        // text goes back into that chat's draft.
        self.tasks.load = None;
        self.tasks.completed = None;
        self.tasks.agents = None;
        self.agents_loading = false;
        self.tasks.stream = None;
        self.tasks.older = None;
        self.tasks.models = None;
        self.tasks.advanced = None;
        self.composer
            .update(cx, |composer, cx| composer.clear_preference_error(cx));
        let text = self
            .drafts
            .get(&chat_id)
            .map(|draft| draft.text.clone())
            .unwrap_or_default();
        self.composer
            .update(cx, |composer, cx| composer.set_text(&text, cx));
        self.sync_composer(cx);

        let epoch = self.epoch;
        let connection = self.session.connection.clone();
        let request = net::spawn(cx, async move {
            read_quietly(|| load_chat(connection.clone(), chat_id)).await
        });
        self.tasks.load = Some(cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |chat, cx| {
                if chat.epoch == epoch {
                    chat.on_loaded(result, cx);
                }
            })
            .ok();
        }));
        cx.notify();
    }

    fn on_loaded(&mut self, result: Result<Loaded, String>, cx: &mut Context<Self>) {
        self.loading = false;
        let Some(chat_id) = self.chat_id else { return };
        match result {
            Ok(loaded) => {
                let TranscriptPage {
                    mut entries,
                    next_before,
                    project,
                    ..
                } = loaded.page;
                let (record, directory) = project.map_or((None, None), |selection| {
                    (selection.record, selection.directory)
                });
                self.project_id = record.as_ref().map(|record| record.id);
                self.project_name = record.map(|record| record.title);
                self.project_folder = directory
                    .as_ref()
                    .map(|directory| (directory.id.clone(), directory.path.clone()));
                self.folder = directory.map(|directory| directory.id);
                self.worktrees = None;
                self.worktree = self
                    .project_folder
                    .as_ref()
                    .and(loaded.chat_runtime.as_ref())
                    .and_then(|runtime| runtime.worktree.clone());
                if self.folder.is_none() && self.project_id.is_none() {
                    self.load_chat_folder(chat_id, cx);
                }
                self.sync_sidebar(cx);
                entries.sort_by_key(|entry| entry.message.id);
                let position = (!self.rows.is_empty()).then(|| self.list.logical_scroll_top());
                (self.rows, self.new_row) = opening_rows(&entries, loaded.seen_through);
                self.reveal_new = self.new_row.is_some();
                self.mark_after_render = entries
                    .last()
                    .map(|entry| entry.message.id)
                    .filter(|&last| loaded.seen_through.is_none_or(|seen| seen < last));
                self.load_thumbnails(cx);
                self.older = next_before;
                self.through = loaded.through;
                self.activity
                    .resize(self.rows.len(), ActivityRow::default());
                self.list.reset(self.rows.len());
                self.relayout_folds();
                if let Some(position) = position {
                    self.list.scroll_to(position);
                }
                let (runtime, access) = runtime_choice(loaded.chat_runtime, loaded.default_runtime);
                self.runtime = runtime;
                self.context_usage = loaded.context_usage;
                self.access = access.unwrap_or_default();
                self.load_agents(cx);
                self.load_branch(cx);
                self.load_last_reply(cx);
                // The catalog gives the model its display name and tells which efforts it offers.
                self.load_models(cx);
                self.apply_draft(chat_id, loaded.draft, cx);
                if let Some(active) = loaded.active {
                    self.resume_run(active, cx);
                } else if self.current_limit().is_some() {
                    self.start_limit_clock(cx);
                } else if let Some(stop) = loaded.limit {
                    if matches!(self.rows.last(), Some(Row::Failed)) {
                        let index = self.rows.len() - 1;
                        self.replace_row(
                            index,
                            Row::UsageLimit {
                                run_id: None,
                                state: UsageLimitResume {
                                    stop,
                                    resume_at_reset: false,
                                    resumed: None,
                                },
                            },
                        );
                        self.read_limit(false, cx);
                        self.start_limit_clock(cx);
                    }
                } else if let Some(failure) = entries
                    .iter()
                    .rev()
                    .take_while(|entry| entry.message.role != "user")
                    .find(|entry| entry.failed_run.is_some())
                {
                    self.find_retry(None, Some(failure), cx);
                }
            }
            Err(_) => {}
        }
        self.sync_composer(cx);
        cx.notify();
    }

    /// Follow a run that is still going: replay its unfinished tail and keep streaming.
    fn resume_run(&mut self, active: ActiveAgentRun, cx: &mut Context<Self>) {
        // Calls already shown from the transcript are bound to their rows, so the
        // replayed results update those calls instead of adding new ones.
        let mut projection = RunProjection::new(active.chat_id);
        let mut live_rows = Vec::new();
        // Only the live turn can be replayed. Older rows keep the call ids they had.
        let turn_start = rows::live_turn_start(&self.rows);
        for (row_index, row) in self.rows.iter().enumerate().skip(turn_start) {
            if let Row::Tool(tool) = row {
                let index = projection.restore_tool(tool.clone(), tool.details.clone(), true);
                if index == live_rows.len() {
                    live_rows.push(row_index);
                }
            }
        }
        self.run = Some(ActiveRun {
            run_id: active.run_id.clone(),
            created_at: None,
            retry: None,
            after: active.replay_after,
            projection,
            live_rows,
            cancel_requested: false,
            replay: replay::Replay::new(active.snapshot_sequence),
        });
        for question in active.pending_questions {
            self.remember_question_name(&question);
            self.on_question_update(question, cx);
        }
        self.relayout_folds();
        self.start_activity_clock(&active.run_id, cx);
        self.start_stream(active.run_id, active.replay_after, cx);
    }

    /// Read the recorded start once. Ticks repaint the clock; they make no requests.
    fn start_activity_clock(&mut self, run_id: &str, cx: &mut Context<Self>) {
        use kanto_contracts::runs::history::{RunListRequest, MAX_PAGE};
        let epoch = self.epoch;
        let run_id = run_id.to_owned();
        let wanted = run_id.clone();
        let connection = self.session.connection.clone();
        let request = net::spawn(cx, async move {
            let now = unix_seconds();
            let mut request = RunListRequest {
                from: now,
                to: now + 1,
                before: None,
                limit: MAX_PAGE,
            };
            loop {
                let page = connection.list_runs(request.clone()).await.ok()?;
                if let Some(run) = page.runs.into_iter().find(|run| run.run_id == wanted) {
                    return Some(run.created_at);
                }
                request.before = Some(page.next_before?);
            }
        });
        self.tasks.activity_clock = Some(cx.spawn(async move |this, cx| {
            let created_at = request.await;
            let clock = |chat: &mut Self, cx: &mut Context<Self>| {
                if chat.epoch != epoch {
                    return false;
                }
                let Some(run) = chat.run.as_mut().filter(|run| run.run_id == run_id) else {
                    return false;
                };
                run.created_at = created_at;
                if chat.transcript_visible {
                    cx.notify();
                }
                true
            };
            while this.update(cx, |chat, cx| clock(chat, cx)).unwrap_or(false) {
                Timer::after(Duration::from_secs(1)).await;
            }
        }));
    }

    fn current_limit(&self) -> Option<(usize, Option<&str>, &UsageLimitResume)> {
        let index = self.rows.len().checked_sub(1)?;
        match &self.rows[index] {
            Row::UsageLimit { run_id, state }
                if self.run.is_none() && !self.loading && state.resumed.is_none() =>
            {
                Some((index, run_id.as_deref(), state))
            }
            _ => None,
        }
    }

    fn start_limit_clock(&mut self, cx: &mut Context<Self>) {
        self.tasks.activity_clock = Some(cx.spawn(async move |this, cx| {
            while this
                .update(cx, |chat, cx| {
                    let Some((_, _, state)) = chat.current_limit() else {
                        return false;
                    };
                    let RunStop::UsageLimit { resets_at, .. } = state.stop;
                    if chat.transcript_visible {
                        cx.notify();
                    }
                    resets_at.is_some_and(|at| at > unix_seconds())
                })
                .unwrap_or(false)
            {
                Timer::after(Duration::from_secs(1)).await;
            }
        }));
    }

    /// Follow a continuation announced by the machine's existing push stream.
    pub(crate) fn limit_successor_announced(&mut self, cx: &mut Context<Self>) {
        if self.current_limit().is_some() && self.tasks.limit_read.is_none() && !self.limit_saving {
            self.read_limit(true, cx);
        }
    }

    fn read_limit(&mut self, follow: bool, cx: &mut Context<Self>) {
        let (Some(chat_id), Some((_, run_id, state))) = (self.chat_id, self.current_limit()) else {
            return;
        };
        let run_id = run_id.map(str::to_owned);
        let stop = state.stop.clone();
        let epoch = self.epoch;
        let connection = self.session.connection.clone();
        let request = net::spawn(cx, async move {
            let run_id = match run_id {
                Some(id) => id,
                None => {
                    let tree = connection.workers(chat_id).await.ok()?;
                    let root = tree.root_run_id?;
                    let inspection = connection.inspect_run(&root).await.ok()??;
                    inspection.latest_continuation_run_id.unwrap_or(root)
                }
            };
            let inspection = connection.inspect_run(&run_id).await.ok()??;
            let state = inspection.usage_limit?;
            (inspection.chat_id == chat_id && state.stop == stop).then_some((
                run_id,
                state,
                inspection.latest_continuation_run_id,
            ))
        });
        self.tasks.limit_read = Some(cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |chat, cx| {
                if epoch != chat.epoch {
                    return;
                }
                chat.tasks.limit_read = None;
                let Some((index, _, current)) = chat.current_limit() else {
                    return;
                };
                if chat.limit_saving
                    || result
                        .as_ref()
                        .is_some_and(|(_, state, _)| current.stop != state.stop)
                {
                    return;
                }
                if let Some((run_id, state, successor)) = result {
                    let resumed = state.resumed.is_some();
                    chat.replace_row(
                        index,
                        Row::UsageLimit {
                            run_id: Some(run_id),
                            state,
                        },
                    );
                    if resumed {
                        chat.limit_error = false;
                        chat.dismiss_limit_menu(cx);
                        if let Some(successor) = successor.filter(|_| follow) {
                            chat.follow_fresh_run(successor, cx);
                        }
                    }
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    fn dismiss_limit_menu(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.limit_menu) {
            self.tasks.limit_choices = None;
            cx.notify();
        }
    }

    fn open_limit_menu(&mut self, cx: &mut Context<Self>) {
        let Some((_, Some(_), state)) = self.current_limit() else {
            return;
        };
        if self.limit_saving || self.sending() {
            return;
        }
        let RunStop::UsageLimit {
            provider,
            account_id,
            ..
        } = &state.stop;
        let (provider, account_id) = (provider.clone(), account_id.clone());
        self.limit_menu = true;
        self.limit_accounts = None;
        let epoch = self.epoch;
        let connection = self.session.connection.clone();
        let request = net::spawn(cx, async move {
            read_quietly(|| async {
                connection.list_provider_accounts(provider.clone()).await
                    .map(|accounts| accounts.into_iter()
                        .filter(|account| account.id != account_id &&
                            kanto_frontend_shared::presentation::runtime_selection::is_ready(account))
                        .collect())
                    .map_err(|error| error.to_string())
            }).await
        });
        self.tasks.limit_choices = Some(cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |chat, cx| {
                if chat.epoch == epoch && chat.limit_menu {
                    chat.limit_accounts = result.ok();
                    cx.notify();
                }
            })
            .ok();
        }));
        cx.notify();
    }

    /// Toggle the reset timer or continue the stopped turn on the chosen account.
    fn change_limit(&mut self, account: Option<String>, cx: &mut Context<Self>) {
        let Some((index, Some(run_id), state)) = self.current_limit() else {
            return;
        };
        if self.limit_saving || self.sending() {
            return;
        }
        let (run_id, mut state) = (run_id.to_owned(), state.clone());
        let epoch = self.epoch;
        self.limit_saving = true;
        self.limit_error = false;
        self.dismiss_limit_menu(cx);
        self.tasks.limit_read = None;
        let connection = self.session.connection.clone();
        let request = net::spawn(cx, async move {
            let successor = if let Some(account) = account {
                let started = connection.resume_run(&run_id, &account).await?;
                // The admission is already committed; reading the label must not turn a
                // successful continuation into a write error.
                if let Ok(Some(inspection)) = connection.inspect_run(&run_id).await {
                    if let Some(saved) = inspection.usage_limit {
                        state = saved;
                    }
                }
                Some(started.run_id)
            } else {
                state = connection
                    .set_resume_at_reset(&run_id, !state.resume_at_reset)
                    .await?;
                None
            };
            Ok::<_, ClientError>((run_id, state, successor))
        });
        cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |chat, cx| {
                if chat.epoch != epoch {
                    return;
                }
                chat.limit_saving = false;
                // Older pages may have been prepended while the write was in flight.
                let Some((index, _, _)) = chat.current_limit() else {
                    return;
                };
                match result {
                    Ok((run_id, state, successor)) => {
                        chat.replace_row(
                            index,
                            Row::UsageLimit {
                                run_id: Some(run_id),
                                state,
                            },
                        );
                        if let Some(successor) = successor {
                            chat.follow_fresh_run(successor, cx);
                        }
                    }
                    Err(_) => {
                        chat.limit_error = true;
                        chat.list.splice(index..index + 1, 1);
                        chat.read_limit(true, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        self.list.splice(index..index + 1, 1);
        cx.notify();
    }

    fn follow_fresh_run(&mut self, run_id: String, cx: &mut Context<Self>) {
        let Some(chat_id) = self.chat_id else { return };
        self.run = Some(ActiveRun {
            run_id: run_id.clone(),
            created_at: None,
            retry: None,
            after: 0,
            projection: RunProjection::new(chat_id),
            live_rows: Vec::new(),
            cancel_requested: false,
            replay: replay::Replay::default(),
        });
        self.relayout_folds();
        self.sync_composer(cx);
        self.start_activity_clock(&run_id, cx);
        self.start_stream(run_id, 0, cx);
    }

    fn start_stream(&mut self, run_id: String, after: i64, cx: &mut Context<Self>) {
        let epoch = self.epoch;
        let connection = self.session.connection.clone();
        let (mut sender, mut receiver) = futures_channel::mpsc::channel::<SequencedAgentEvent>(32);
        // Reading happens on tokio; the sender side ends when the stream does.
        let request = net::spawn(cx, async move {
            let mut events = connection
                .subscribe_run(&run_id, after)
                .await
                .map_err(|error| error.to_string())?;
            while let Some(event) = RunEvents::next(&mut events)
                .await
                .map_err(|error| error.to_string())?
            {
                if sender.send(event).await.is_err() {
                    break;
                }
            }
            Ok::<(), String>(())
        });
        self.tasks.stream = Some(cx.spawn(async move |this, cx| {
            while let Some(first) = receiver.next().await {
                // Everything already waiting is applied together: one layout pass per batch.
                let mut batch = vec![first];
                while batch.len() < 16 {
                    let Ok(more) = receiver.try_recv() else { break };
                    batch.push(more);
                }
                let keep_going = this
                    .update(cx, |chat, cx| chat.apply_events(epoch, batch, cx))
                    .unwrap_or(false);
                if !keep_going {
                    return;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(1))
                    .await;
            }
            let result = request.await;
            this.update(cx, |chat, cx| chat.on_stream_closed(epoch, result, cx))
                .ok();
        }));
    }

    fn apply_events(
        &mut self,
        epoch: u64,
        batch: Vec<SequencedAgentEvent>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.epoch != epoch {
            return false;
        }
        let Some(mut run) = self.run.take() else {
            return false;
        };
        // Reasoning the transcript already shows is left out of the replay.
        let events: Vec<AgentEvent> = batch
            .into_iter()
            .flat_map(|event| {
                if event.sequence <= run.after {
                    return Vec::new();
                }
                run.after = event.sequence;
                run.replay.push(event.sequence, event.event)
            })
            .collect();
        let workers_changed = events.iter().any(|event| {
            matches!(
                event,
                AgentEvent::ChildRunStarted { .. }
                    | AgentEvent::ChildRunProgress { .. }
                    | AgentEvent::ChildRunCompleted { .. }
            )
        });
        let ended = self.apply_run_events(&mut run, events, cx);
        if workers_changed || ended {
            if let Some(sidebar) = &self.sidebar {
                sidebar.update(cx, |sidebar, cx| sidebar.workers_changed(cx));
            }
        }
        if !ended {
            self.run = Some(run);
        } else if let Some(chat_id) = self.chat_id {
            self.tasks.activity_clock = None;
            if matches!(self.rows.last(), Some(Row::UsageLimit { .. })) {
                self.start_limit_clock(cx);
            }
            self.refresh_completed_messages(chat_id, run.live_rows, cx);
            // The agent may have switched branches, and the reply has new figures.
            self.load_branch(cx);
            self.load_last_reply(cx);
        }
        self.relayout_folds();
        self.sync_composer(cx);
        cx.notify();
        !ended
    }

    /// Read stored assistant IDs without replacing drafts, folds or the reading position.
    fn refresh_completed_messages(
        &mut self,
        chat_id: i64,
        live_rows: Vec<usize>,
        cx: &mut Context<Self>,
    ) {
        let epoch = self.epoch;
        let connection = self.session.connection.clone();
        let count = live_rows.len();
        let request = net::spawn(cx, async move {
            read_quietly(|| async {
                let mut entries = Vec::new();
                let mut before = None;
                loop {
                    let page = connection
                        .transcript_page(TranscriptRequest {
                            chat_id,
                            before,
                            through: i64::MAX,
                            limit: PAGE_SIZE,
                        })
                        .await
                        .map_err(|error| error.to_string())?;
                    entries.extend(page.entries);
                    before = page.next_before;
                    if before.is_none() || entries.len() > count {
                        break;
                    }
                }
                complete_entries(&connection, chat_id, &mut entries).await?;
                entries.sort_by_key(|entry| entry.message.id);
                Ok::<_, String>((
                    entries.last().map(|entry| entry.message.id),
                    rows_from_stored(&entries),
                ))
            })
            .await
        });
        self.tasks.completed = Some(cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |chat, cx| {
                if chat.epoch != epoch || chat.chat_id != Some(chat_id) {
                    return;
                }
                match result {
                    Ok((last, rows)) => {
                        chat.mark_after_render = chat.mark_after_render.max(last);
                        let mut stored = rows
                            .into_iter()
                            .rev()
                            .filter(|row| matches!(row, Row::Assistant { .. }));
                        for index in live_rows.into_iter().rev() {
                            if let Some(Row::Assistant { text, id: None }) = chat.rows.get(index) {
                                if let Some(Row::Assistant { text: saved, id }) = stored.next() {
                                    if *text == saved {
                                        chat.replace_row(index, Row::Assistant { text: saved, id });
                                    }
                                }
                            }
                        }
                        cx.notify();
                    }
                    Err(_) => {}
                }
            })
            .ok();
        }));
    }

    /// Apply a run's events, in order, to its projection and the rows. Returns
    /// true when one of them ends the run.
    fn apply_run_events(
        &mut self,
        run: &mut ActiveRun,
        events: Vec<AgentEvent>,
        cx: &mut Context<Self>,
    ) -> bool {
        for event in events {
            // Error is a machine-generated event, not assistant-authored prose.
            // Normalize it before the shared projection can turn it into speech.
            let event = match event {
                AgentEvent::Error { .. } => AgentEvent::RunFailed {
                    message: RUN_FAILURE.to_owned(),
                    stop: None,
                    user_started: true,
                },
                AgentEvent::RunFailed {
                    stop, user_started, ..
                } => AgentEvent::RunFailed {
                    message: RUN_FAILURE.to_owned(),
                    stop,
                    user_started,
                },
                AgentEvent::RunInterrupted { .. } => AgentEvent::RunInterrupted {
                    message: RUN_FAILURE.to_owned(),
                },
                event => event,
            };
            match &event {
                AgentEvent::QuestionUpdated { question } => {
                    if question.run_id == run.run_id {
                        self.remember_question_name(question);
                    }
                    self.on_question_update(question.clone(), cx);
                }
                AgentEvent::CancellationRequested => run.cancel_requested = true,
                AgentEvent::ModelUnavailable { model_id, .. } => {
                    self.model_unavailable = Some(self.model_name(model_id));
                }
                _ => {}
            }
            // Desktop draws the typed stop below, not the shared projection's
            // fallback assistant sentence for readers without a notice row.
            let update = if let AgentEvent::RunFailed {
                stop: Some(_),
                user_started,
                ..
            } = &event
            {
                run.projection.apply(&AgentEvent::RunFailed {
                    message: RUN_FAILURE.into(),
                    stop: None,
                    user_started: *user_started,
                })
            } else {
                run.projection.apply(&event)
            };
            match (&update.progress, &event) {
                (
                    Some(RunProgress::Retry(_)),
                    AgentEvent::RetryScheduled {
                        attempt,
                        max,
                        delay_ms,
                        ..
                    },
                ) => {
                    run.retry = Some(rows::Retry::new(*attempt, *max, *delay_ms));
                }
                _ if update.activity_changed
                    || matches!(event, AgentEvent::RetryScheduled { .. }) =>
                {
                    run.retry = None;
                }
                _ => {}
            }
            if update.context_usage_changed {
                self.context_usage = run.projection.context_usage.clone();
            }
            self.sync_messages(&update.messages, &run.projection, &mut run.live_rows);
            if update.ending.is_some() {
                match event {
                    AgentEvent::RunFailed {
                        stop: Some(stop),
                        user_started: true,
                        ..
                    } => {
                        self.limit_error = false;
                        self.push_row(Row::UsageLimit {
                            run_id: Some(run.run_id.clone()),
                            state: UsageLimitResume {
                                stop,
                                resume_at_reset: false,
                                resumed: None,
                            },
                        });
                    }
                    AgentEvent::RunFailed {
                        stop: None,
                        user_started,
                        ..
                    } => {
                        self.retry_turn = retry::RetryTurn::default();
                        self.push_row(Row::Failed);
                        self.find_retry(user_started.then_some(run.run_id.as_str()), None, cx);
                    }
                    AgentEvent::RunInterrupted { .. } => {
                        self.retry_turn = retry::RetryTurn::default();
                        self.push_row(Row::Failed);
                    }
                    _ => {}
                }
                return true;
            }
        }
        false
    }

    /// Apply projection changes to the rows. Each projection message keeps its
    /// row, so a change re-measures only that row.
    fn sync_messages(
        &mut self,
        changes: &[MessageChange],
        projection: &RunProjection,
        live_rows: &mut Vec<usize>,
    ) {
        for change in changes {
            match change {
                MessageChange::Added { index, .. }
                | MessageChange::Appended { index, .. }
                | MessageChange::Completed(index)
                | MessageChange::Promoted(index)
                | MessageChange::ToolChanged(index) => {
                    self.sync_message(projection, live_rows, *index);
                }
                MessageChange::Flush => {
                    for index in 0..projection.messages.len() {
                        self.sync_message(projection, live_rows, index);
                    }
                }
            }
        }
    }

    fn sync_message(
        &mut self,
        projection: &RunProjection,
        live_rows: &mut Vec<usize>,
        index: usize,
    ) {
        let Some(message) = projection.messages.get(index) else {
            return;
        };
        let row = row_from_message(message);
        match live_rows.get(index).copied() {
            Some(row_index) => self.replace_row(row_index, row),
            None if index == live_rows.len() => {
                live_rows.push(self.rows.len());
                self.push_row(row);
            }
            None => {}
        }
    }

    fn on_stream_closed(
        &mut self,
        epoch: u64,
        _result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        if self.epoch != epoch {
            return;
        }
        let Some(run) = self.run.as_ref() else { return };
        let run_id = run.run_id.clone();
        let after = run.after;
        // A closed feed says nothing about the run. Keep its projection, replay
        // and Stop button, then subscribe to the same run after the last event.
        self.tasks.stream = Some(cx.spawn(async move |this, cx| {
            Timer::after(Duration::from_secs(1)).await;
            this.update(cx, |chat, cx| {
                if chat.epoch == epoch && chat.run.as_ref().is_some_and(|run| run.run_id == run_id)
                {
                    chat.start_stream(run_id, after, cx);
                }
            })
            .ok();
        }));
    }

    fn on_composer_event(&mut self, event: ComposerEvent, cx: &mut Context<Self>) {
        match event {
            ComposerEvent::Edited => self.on_edited(cx),
            ComposerEvent::RecallPrompt { older } => {
                let prompts = self.rows.iter().rev().filter_map(|row| match row {
                    Row::User { text, .. } if !text.trim().is_empty() => Some(text.as_str()),
                    _ => None,
                });
                self.composer.update(cx, |composer, cx| {
                    composer.recall_prompt(older, prompts, cx)
                });
            }
            ComposerEvent::Submit => self.send(cx),
            ComposerEvent::Stop => self.stop(cx),
            ComposerEvent::Access(scope) => self.set_access(scope, cx),
            ComposerEvent::ProjectsOpened => self.load_projects(cx),
            ComposerEvent::Project(target) => self.select_project(target, cx),
            ComposerEvent::WorktreesOpened => self.load_worktrees(cx),
            ComposerEvent::Worktree(path) => self.select_worktree(path, cx),
            ComposerEvent::NewWorktree(branch) => self.new_worktree(branch, cx),
            ComposerEvent::CategoryOpened(Category::Agent) => self.load_agents(cx),
            ComposerEvent::CategoryOpened(Category::Model | Category::Effort) => {
                self.load_models(cx)
            }
            ComposerEvent::Agent(agent_id) => self.set_agent(agent_id, cx),
            ComposerEvent::Effort(label) => self.set_effort(label, cx),
            ComposerEvent::Model(model_id) => self.set_model(model_id, cx),
            ComposerEvent::AdvancedSettings => self.open_advanced_settings(cx),
            ComposerEvent::UploadFiles => self.choose_files(cx),
            ComposerEvent::PasteFiles(saved) => self.paste_files(saved, cx),
            ComposerEvent::SavedFiles => {
                if self.may_attach(cx) {
                    cx.emit(ChatEvent::SavedFiles(self.chat_id));
                }
            }
            ComposerEvent::RemoveAttachment(key) => self.remove_attachment(key, cx),
        }
    }

    /// Keep the picker open while its account and catalog reads retry quietly.
    fn open_advanced_settings(&mut self, cx: &mut Context<Self>) {
        let Some(runtime) = self.runtime.clone() else {
            return;
        };
        let expected = runtime.clone();
        let epoch = self.epoch;
        let connection = self.session.connection.clone();
        let chat_id = self.chat_id;
        let request = net::spawn(cx, async move {
            read_quietly(|| async {
                let accounts = connection
                    .list_provider_accounts(runtime.provider_id.clone())
                    .await
                    .map_err(|error| error.to_string())?;
                let account = match &runtime.model_selection {
                    Some(kanto_contracts::providers::pools::ModelSelection::Direct {
                        account_id,
                        ..
                    }) => accounts.iter().find(|account| &account.id == account_id),
                    _ => ready_account(&accounts),
                };
                let account_id = account
                    .map(|account| account.id.clone())
                    .ok_or_else(|| "Choose an account first.".to_owned())?;
                let catalog = connection
                    .list_provider_models(runtime.provider_id.clone(), account_id.clone())
                    .await
                    .map_err(|error| error.to_string())?;
                Ok(ModelSettingsTarget {
                    provider_id: runtime.provider_id.clone(),
                    account_id,
                    model_id: runtime.model_id.clone(),
                    chat_id,
                    catalog_revision: catalog.revision,
                })
            })
            .await
        });
        self.tasks.advanced = Some(cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |chat, cx| {
                if chat.epoch == epoch && chat.runtime.as_ref() == Some(&expected) {
                    chat.on_advanced_settings(result, cx);
                }
            })
            .ok();
        }));
    }

    fn on_advanced_settings(
        &mut self,
        result: Result<ModelSettingsTarget, String>,
        cx: &mut Context<Self>,
    ) {
        if let Ok(target) = result {
            self.composer
                .update(cx, |composer, cx| composer.dismiss_menu(cx));
            cx.emit(ChatEvent::AdvancedSettings(target));
        }
    }

    /// Whether the chat still shows the chat and model `target` names. Settings opened
    /// for anything else are stale and cannot be saved.
    /// The project the open chat is in, whose folder holds its files.
    /// A link in the chat text was chosen. Only the app's own editor links act.
    pub(crate) fn open_link(&mut self, url: &str, cx: &mut Context<Self>) {
        if let Some(link) = EditorLink::parse(url) {
            cx.emit(ChatEvent::OpenEditor(link));
        }
    }

    pub(crate) fn project_id(&self) -> Option<i64> {
        self.project_id
    }

    pub fn shows_target(&self, target: &ModelSettingsTarget) -> bool {
        self.chat_id == target.chat_id
            && self.runtime.as_ref().is_some_and(|runtime| {
                runtime.provider_id == target.provider_id && runtime.model_id == target.model_id
            })
    }

    /// Send the composer text as a new run. The draft is saved first, then the
    /// run consumes that exact saved draft.
    fn send(&mut self, cx: &mut Context<Self>) {
        if self.run.is_some()
            || self.loading
            || self.sending()
            || self.creating
            || self.project_changing
        {
            return;
        }
        let text = self.composer.read(cx).text(cx);
        if let Some(command) = kanto_frontend_shared::commands::goal::parse(&text) {
            self.apply_goal(text, command, cx);
            return;
        }
        let chips = self.chips();
        // A file still moving, or one whose upload failed, holds the send.
        if attachments::blocks_send(chips) {
            return;
        }
        let attachment_ids = attachments::stored_ids(chips);
        if text.trim().is_empty() && attachment_ids.is_empty() {
            return;
        }
        let Some(runtime) = self.runtime.clone() else {
            self.show_notice("Choose a model before sending.".to_owned(), cx);
            return;
        };
        if self.chat_id.is_none() && self.creating {
            return;
        }
        match self.chat_id {
            Some(chat_id) => {
                self.composer
                    .update(cx, |composer, cx| composer.set_text("", cx));
                self.send_to(chat_id, text, attachment_ids, runtime, self.epoch, cx);
            }
            None => {
                // Draft 0 belongs to this new tab until the daemon assigns a chat ID.
                self.composer
                    .update(cx, |composer, cx| composer.set_text("", cx));
                self.set_draft_text(0, String::new(), cx);
                self.create_chat_then_send(text, runtime, cx);
            }
        }
    }

    fn apply_goal(
        &mut self,
        text: String,
        command: kanto_frontend_shared::commands::goal::GoalCommand,
        cx: &mut Context<Self>,
    ) {
        use kanto_frontend_shared::commands::goal::GoalCommand;
        if attachments::blocks_send(self.chips()) {
            return;
        }
        if matches!(command, GoalCommand::Set(_))
            && self
                .runtime
                .as_ref()
                .is_none_or(|runtime| runtime.model_id.is_empty())
        {
            self.show_notice("Choose a model before sending.".to_owned(), cx);
            return;
        }
        let epoch = self.epoch;
        self.notice = None;
        self.goal_request = Some(GoalRequest {
            epoch,
            text,
            command: command.clone(),
            runtime: self.runtime.clone(),
            attachment_ids: attachments::stored_ids(self.chips()),
        });
        self.sync_composer(cx);
        match self.chat_id {
            Some(chat_id) => self.save_goal(chat_id, command, epoch, cx),
            None if matches!(command, GoalCommand::Set(_)) => {
                let connection = self.session.connection.clone();
                let title = match &command {
                    GoalCommand::Set(value) => value.chars().take(80).collect(),
                    _ => unreachable!(),
                };
                let request = net::spawn(cx, async move {
                    connection
                        .create_chat(title)
                        .await
                        .map_err(|error| error.to_string())
                });
                cx.spawn(async move |this, cx| {
                    let result = request.await;
                    this.update(cx, |chat, cx| chat.on_goal_created(epoch, result, cx))
                        .ok();
                })
                .detach();
            }
            None => self.on_goal_saved(
                epoch,
                Ok(ChatGoal {
                    chat_id: 0,
                    revision: 0,
                    value: None,
                }),
                cx,
            ),
        }
    }

    fn on_goal_created(&mut self, epoch: u64, result: Result<i64, String>, cx: &mut Context<Self>) {
        if self.epoch != epoch
            || !self
                .goal_request
                .as_ref()
                .is_some_and(|request| request.epoch == epoch)
        {
            return;
        }
        match result {
            Ok(chat_id) => {
                let command = self
                    .goal_request
                    .as_ref()
                    .expect("matching goal request")
                    .command
                    .clone();
                self.adopt_created_chat(chat_id, epoch, cx);
                self.save_goal(chat_id, command, epoch, cx);
            }
            Err(message) => self.on_goal_saved(epoch, Err(message), cx),
        }
    }

    fn save_goal(
        &mut self,
        chat_id: i64,
        command: kanto_frontend_shared::commands::goal::GoalCommand,
        epoch: u64,
        cx: &mut Context<Self>,
    ) {
        let connection = self.session.connection.clone();
        let request = net::spawn(cx, async move {
            use kanto_frontend_shared::commands::goal::GoalCommand;
            let current = connection
                .goal(chat_id)
                .await
                .map_err(|error| error.to_string())?;
            if command == GoalCommand::Show {
                return Ok(current);
            }
            let value = match command {
                GoalCommand::Set(value) => Some(value),
                _ => None,
            };
            connection
                .save_goal(chat_id, current.revision, value)
                .await
                .map_err(|error| error.to_string())
        });
        cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |chat, cx| chat.on_goal_saved(epoch, result, cx))
                .ok();
        })
        .detach();
    }

    fn on_goal_saved(
        &mut self,
        epoch: u64,
        result: Result<ChatGoal, String>,
        cx: &mut Context<Self>,
    ) {
        if self.epoch != epoch
            || !self
                .goal_request
                .as_ref()
                .is_some_and(|request| request.epoch == epoch)
        {
            return;
        }
        let request = self.goal_request.take().expect("matching goal request");
        match result {
            Ok(goal) => {
                if let kanto_frontend_shared::commands::goal::GoalCommand::Set(value) =
                    request.command
                {
                    // Keep the command and any new typing until ordinary plan admission settles.
                    self.drafts.entry(goal.chat_id).or_default().submitted_goal =
                        Some(request.text);
                    self.send_to(
                        goal.chat_id,
                        format!("/plan {value}"),
                        request.attachment_ids,
                        request.runtime.expect("Set requires a runtime"),
                        epoch,
                        cx,
                    );
                } else {
                    if self.composer.read(cx).text(cx) == request.text {
                        self.composer
                            .update(cx, |composer, cx| composer.set_text("", cx));
                        self.set_draft_text(goal.chat_id, String::new(), cx);
                    }
                    self.show_notice(
                        goal.value.map_or_else(
                            || "No goal is set.".into(),
                            |value| format!("Goal: {value}"),
                        ),
                        cx,
                    );
                }
            }
            Err(_) => self.show_notice("Couldn't save the goal. Try again.".into(), cx),
        }
        self.sync_composer(cx);
    }

    /// A chat this view created, for a send or for attached files. The view takes it
    /// when it still shows the new chat, and the window lists it either way.
    fn adopt_created_chat(&mut self, chat_id: i64, epoch: u64, cx: &mut Context<Self>) {
        self.drafts.entry(chat_id).or_insert_with(|| Draft {
            loaded: true,
            ..Draft::default()
        });
        if self.epoch == epoch && self.chat_id.is_none() {
            if let Some(mut draft) = self.drafts.remove(&0) {
                draft.loaded = true;
                self.drafts.insert(chat_id, draft);
            }
            self.chat_id = Some(chat_id);
            self.open_subagent_owner(chat_id, cx);
        }
        cx.emit(ChatEvent::Created(chat_id));
    }

    /// A new chat has no row until its first message: create it, then send there.
    fn create_chat_then_send(
        &mut self,
        text: String,
        runtime: RuntimeChoice,
        cx: &mut Context<Self>,
    ) {
        let epoch = self.epoch;
        self.creating = true;
        self.notice = None;
        cx.notify();
        let connection = self.session.connection.clone();
        // The run names a new chat from its first message, but only while the chat still
        // carries that message as its title. So the chat starts with it, as the web's do.
        let title: String = text.chars().take(80).collect();
        let request = net::spawn(cx, async move {
            connection
                .create_chat(title)
                .await
                .map_err(|error| error.to_string())
        });
        cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |chat, cx| {
                chat.on_created(epoch, text, runtime, result, cx)
            })
            .ok();
        })
        .detach();
    }

    fn on_created(
        &mut self,
        epoch: u64,
        text: String,
        runtime: RuntimeChoice,
        result: Result<i64, String>,
        cx: &mut Context<Self>,
    ) {
        self.creating = false;
        if self.epoch != epoch || self.chat_id.is_some() {
            return;
        }
        match result {
            Ok(chat_id) => {
                self.adopt_created_chat(chat_id, epoch, cx);
                self.send_to(chat_id, text, Vec::new(), runtime, epoch, cx);
            }
            Err(_) => {
                self.restore_unsent(0, text, cx);
                self.show_notice(SEND_FAILURE.into(), cx);
            }
        }
    }

    fn send_to(
        &mut self,
        chat_id: i64,
        text: String,
        attachment_ids: Vec<String>,
        runtime: RuntimeChoice,
        epoch: u64,
        cx: &mut Context<Self>,
    ) {
        let revision = match self.drafts.get_mut(&chat_id) {
            Some(draft) if draft.loaded => {
                let revision = draft.revision;
                let already_sending = draft.sending;
                draft.sending = true;
                if !already_sending && draft.text == text {
                    draft.text.clear();
                    draft.dirty = false;
                }
                if draft.saving {
                    draft.pending_send = Some(PendingSend {
                        text,
                        attachment_ids,
                        runtime,
                        epoch,
                    });
                    self.sync_composer(cx);
                    return;
                }
                revision
            }
            _ => {
                self.show_notice("This chat is still loading.".to_owned(), cx);
                return;
            }
        };
        self.notice = None;
        let mut intent = AgentChatIntent {
            codemode: None,
            project_directory_id: None,
            preferred_account_id: None,
            model_selection: runtime.model_selection.clone(),
            chat_id,
            bot_id: None,
            access_scope: self.access,
            mode: if kanto_frontend_shared::commands::plan::parse(&text).is_some() {
                AgentRunMode::Plan
            } else {
                AgentRunMode::Build
            },
            prompt: kanto_frontend_shared::commands::plan::parse(&text)
                .unwrap_or_else(|| text.clone()),
            agent_id: (!runtime.agent_id.is_empty()).then_some(runtime.agent_id),
            preferred_provider_id: Some(runtime.provider_id),
            preferred_model_id: Some(runtime.model_id),
            thinking_variant: Some(runtime.thinking_variant),
            speed_variant: None,
            attachment_ids: attachment_ids.clone(),
            worktree: self.project_folder.as_ref().and(self.worktree.clone()),
        };
        kanto_frontend_shared::commands::model_selection::bind(
            &mut intent,
            runtime.model_selection,
        );
        // The message appears at once; the reply streams in below it. A send of files
        // alone has no text to show.
        // The files this run takes are the draft's stored chips, as the message shows them.
        let sent_files: Vec<kanto_contracts::attachments::StoredAttachment> = self
            .drafts
            .get(&chat_id)
            .map(|draft| attachments::sent_files(&draft.attachments))
            .unwrap_or_default()
            .into_iter()
            .filter(|file| attachment_ids.contains(&file.id))
            .collect();
        if self.epoch == epoch
            && self.chat_id == Some(chat_id)
            && (!text.trim().is_empty() || !sent_files.is_empty())
        {
            self.push_row(Row::User {
                text: text.clone(),
                files: sent_files,
            });
            self.load_thumbnails(cx);
        }
        self.sync_composer(cx);

        let connection = self.session.connection.clone();
        let sent = text.clone();
        let reference = kanto_contracts::runs::submissions::ComposerSubmissionReference {
            runtime_id: self.session.runtime_id.clone(),
            nonce: format!(
                "desktop-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            ),
        };
        let request = net::spawn(cx, async move {
            let saved = connection
                .save_composer_draft(SaveComposerDraft {
                    chat_id,
                    expected_revision: revision,
                    text: sent,
                })
                .await
                .map_err(|error| error.to_string())?;
            let submitted = kanto_contracts::runs::submissions::SubmitComposerRun {
                reference: reference.clone(),
                intent,
                composer_draft: Some(saved),
            };
            match connection.submit_original_composer(submitted).await {
                Ok(admission) => Ok(admission.receipt.run),
                Err(ClientError::Rejected(410)) => Err(MODEL_GONE.to_owned()),
                Err(error) if error.definitely_rejected() => Err(error.to_string()),
                Err(_) => {
                    loop {
                        // An unknown acknowledgement never makes accepted work resendable.
                        match connection.original_composer_status(reference.clone()).await {
                        Ok(kanto_contracts::runs::submissions::ComposerSubmissionStatus::Accepted(receipt)) => break Ok(receipt.run),
                        _ => tokio::time::sleep(Duration::from_secs(2)).await,
                    }
                    }
                }
            }
        });
        // Detached, so the reply still lands after the user switches chats.
        cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |chat, cx| {
                chat.on_sent(epoch, chat_id, text, attachment_ids, result, cx)
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn on_sent(
        &mut self,
        epoch: u64,
        chat_id: i64,
        sent: String,
        attachment_ids: Vec<String>,
        result: Result<StartedAgentRun, String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(draft) = self.drafts.get_mut(&chat_id) {
            draft.sending = result.is_ok();
            // A run the server took used these files. Files attached since stay.
            if result.is_ok() {
                attachments::remove_sent(&mut draft.attachments, &attachment_ids);
            }
        }
        if result.is_ok() {
            let submitted = self
                .drafts
                .get_mut(&chat_id)
                .and_then(|draft| draft.submitted_goal.take());
            if let Some(submitted) = submitted {
                if self
                    .drafts
                    .get(&chat_id)
                    .is_some_and(|draft| draft.text == submitted)
                {
                    if self.epoch == epoch && self.chat_id == Some(chat_id) {
                        self.composer
                            .update(cx, |composer, cx| composer.set_text("", cx));
                    }
                    self.set_draft_text(chat_id, String::new(), cx);
                }
            }
        }
        // Rows and the stream belong to the view the send started in. Another view
        // of the same chat reads its run from the server when it opens.
        let same_view = self.epoch == epoch && self.chat_id == Some(chat_id);
        match result {
            Ok(started) => {
                if same_view {
                    self.notice = None;
                    self.run = Some(ActiveRun {
                        run_id: started.run_id.clone(),
                        created_at: None,
                        retry: None,
                        after: 0,
                        projection: RunProjection::new(chat_id),
                        live_rows: Vec::new(),
                        cancel_requested: false,
                        replay: replay::Replay::default(),
                    });
                    self.start_activity_clock(&started.run_id, cx);
                    self.start_stream(started.run_id, 0, cx);
                    // The server consumed the draft; take its revision before autosaving.
                } else if self.chat_id == Some(chat_id) {
                    // The user left and came back before the send was accepted, so this
                    // view loaded before the run existed. Load the chat again to follow it.
                    self.load(chat_id, cx);
                }
            }
            Err(message) => {
                if same_view
                    && !sent.trim().is_empty()
                    && matches!(self.rows.last(), Some(Row::User { text, .. }) if *text == sent)
                {
                    self.pop_row();
                }
                self.restore_unsent(chat_id, sent, cx);
                if self.chat_id == Some(chat_id) && message == MODEL_GONE {
                    let model = self
                        .runtime
                        .as_ref()
                        .map(|runtime| runtime.model_id.clone());
                    self.model_unavailable = Some(self.model_name(&model.unwrap_or_default()));
                } else if self.chat_id == Some(chat_id) {
                    self.show_notice(SEND_FAILURE.into(), cx);
                }
            }
        }
        if self.drafts.get(&chat_id).is_some_and(|draft| draft.sending) {
            self.reload_draft(chat_id, true, cx);
        }
        if same_view {
            self.relayout_folds();
        }
        self.sync_composer(cx);
        cx.notify();
    }

    fn model_unavailable_dialog(
        &self,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let model = self.model_unavailable.as_ref()?;
        let close = |chat: &mut Self, cx: &mut Context<Self>| {
            chat.model_unavailable = None;
            cx.notify();
        };
        let footer = div()
            .flex()
            .justify_end()
            .gap(px(8.))
            .child(
                crate::settings::layout::outline_button(
                    "model-unavailable-later",
                    "Not now",
                    theme,
                )
                .on_click(cx.listener(move |chat, _: &ClickEvent, _, cx| close(chat, cx))),
            )
            .child(
                crate::settings::layout::primary_button(
                    "model-unavailable-choose",
                    "Choose model",
                    theme,
                )
                .on_click(cx.listener(|chat, _: &ClickEvent, window, cx| {
                    chat.model_unavailable = None;
                    chat.choose_category(Category::Model, window, cx);
                })),
            );
        let body = div()
            .text_size(px(13.))
            .text_color(theme.secondary)
            .child(format!(
                "{model} isn't available anymore. Pick another model to keep going."
            ));
        Some(crate::settings::modal::render(
            "Model not available",
            body,
            footer,
            theme,
            window,
            cx,
            close,
        ))
    }

    /// Put unsent text back in its chat's draft, in front of anything typed since.
    fn restore_unsent(&mut self, chat_id: i64, sent: String, cx: &mut Context<Self>) {
        if self
            .drafts
            .get_mut(&chat_id)
            .and_then(|draft| draft.submitted_goal.take())
            .is_some()
        {
            // Admission saved the plan text; put the retained command or newer edit back.
            let text = self.drafts[&chat_id].text.clone();
            self.set_draft_text(chat_id, text, cx);
            return;
        }
        let typed = self
            .drafts
            .get(&chat_id)
            .map(|draft| draft.text.clone())
            .unwrap_or_default();
        let restored = if typed.is_empty() {
            sent
        } else {
            format!("{sent}\n{typed}")
        };
        if self.chat_id == Some(chat_id) || (chat_id == 0 && self.chat_id.is_none()) {
            self.composer
                .update(cx, |composer, cx| composer.set_text(&restored, cx));
        }
        self.set_draft_text(chat_id, restored, cx);
    }

    /// A send of the open chat's text is in flight.
    fn sending(&self) -> bool {
        self.retry_pending()
            || self
                .goal_request
                .as_ref()
                .is_some_and(|request| request.epoch == self.epoch)
            || self
                .chat_id
                .and_then(|id| self.drafts.get(&id))
                .is_some_and(|draft| draft.sending)
    }

    pub(crate) fn stop(&mut self, cx: &mut Context<Self>) {
        let epoch = self.epoch;
        let Some(run) = self.run.as_mut() else { return };
        if run.cancel_requested {
            return;
        }
        run.cancel_requested = true;
        self.notice = None;
        let run_id = run.run_id.clone();
        let failed_run_id = run_id.clone();
        let connection = self.session.connection.clone();
        let request = net::spawn(cx, async move {
            connection
                .cancel_run(&run_id)
                .await
                .map_err(|error| error.to_string())
        });
        cx.spawn(async move |this, cx| {
            if let Err(message) = request.await {
                this.update(cx, |chat, cx| {
                    chat.stop_failed(epoch, &failed_run_id, message, cx)
                })
                .ok();
            }
        })
        .detach();
        self.sync_composer(cx);
    }

    /// The Stop request never reached the runtime, so the run is still going.
    /// Stop is offered again.
    fn stop_failed(&mut self, epoch: u64, run_id: &str, _message: String, cx: &mut Context<Self>) {
        if self.epoch != epoch {
            return;
        }
        let Some(run) = self.run.as_mut().filter(|run| run.run_id == run_id) else {
            return;
        };
        run.cancel_requested = false;
        self.show_notice("Couldn't stop the reply. Try again.".into(), cx);
        self.sync_composer(cx);
    }

    fn set_access(&mut self, scope: AccessScope, cx: &mut Context<Self>) {
        self.access = scope;
        self.composer
            .update(cx, |composer, cx| composer.clear_preference_error(cx));
        let Some(chat_id) = self.chat_id else { return };
        let connection = self.session.connection.clone();
        self.save_preference(
            async move {
                connection
                    .save_chat_access(chat_id, scope)
                    .await
                    .map_err(|error| error.to_string())
            },
            true,
            cx,
        );
        self.sync_composer(cx);
    }

    fn load_models(&mut self, cx: &mut Context<Self>) {
        if self.model_loading {
            return;
        }
        // Without a runtime there is nothing to list yet. The list loads when one arrives.
        let Some(runtime) = self.runtime.clone() else {
            return;
        };
        self.model_loading = true;
        let epoch = self.epoch;
        let connection = self.session.connection.clone();
        let request = net::spawn(cx, async move {
            read_quietly(|| async {
                let mut models = Vec::new();
                for provider in kanto_contracts::providers::inventory::all_providers() {
                    let accounts = connection
                        .list_provider_accounts(provider.id.to_owned())
                        .await
                        .map_err(|error| error.to_string())?;
                    let pinned = match &runtime.model_selection {
                        Some(kanto_contracts::providers::pools::ModelSelection::Direct {
                            provider_id,
                            account_id,
                            ..
                        }) if provider_id == provider.id => {
                            accounts.iter().find(|account| &account.id == account_id)
                        }
                        _ => None,
                    };
                    let Some(account) = pinned.or_else(|| ready_account(&accounts)) else {
                        continue;
                    };
                    let catalog = connection
                        .list_provider_models(provider.id.to_owned(), account.id.clone())
                        .await
                        .map_err(|error| error.to_string())?;
                    models.extend(model_choices(provider.id, &account.id, &catalog.models));
                }
                use kanto_client::providers::pools::PoolsConnection;
                use kanto_contracts::providers::pools::{ListPools, ModelSelection};
                let mut after = None;
                loop {
                    let page = connection
                        .list_pools(ListPools { after, limit: 50 })
                        .await
                        .map_err(|error| error.to_string())?;
                    for pool in page.pools {
                        if pool.retired || pool.configuration.paused {
                            continue;
                        }
                        for alias in pool.configuration.aliases {
                            let Some(alias_id) = alias.id else { continue };
                            models.push(ModelChoice {
                                id: format!("{}/{}", pool.id, alias_id),
                                label: format!("{} / {}", pool.configuration.label, alias.label),
                                selection: Some(ModelSelection::PoolAlias {
                                    pool_id: pool.id.clone(),
                                    alias_id,
                                    revision: pool.revision,
                                }),
                                notice: None,
                                efforts: Vec::new(),
                            });
                        }
                    }
                    after = page.next_after;
                    if after.is_none() {
                        break;
                    }
                }
                Ok::<_, String>(models)
            })
            .await
        });
        self.tasks.models = Some(cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |chat, cx| {
                if chat.epoch == epoch {
                    chat.on_models(result, cx);
                }
            })
            .ok();
        }));
    }

    fn on_models(&mut self, result: Result<Vec<ModelChoice>, String>, cx: &mut Context<Self>) {
        self.model_loading = false;
        match result {
            Ok(models) => {
                if let Some(runtime) = self.runtime.as_mut() {
                    if let Some(model) = models.iter().find(|model| {
                        model.id == runtime.model_id && model.provider() == runtime.provider_id
                    }) {
                        runtime.model_label = model.label.clone();
                    }
                }
                self.model_list = Some(models);
            }
            Err(_) => {}
        }
        self.sync_composer(cx);
    }

    fn load_agents(&mut self, cx: &mut Context<Self>) {
        if self.agents.is_some() || self.agents_loading {
            return;
        }
        self.agents_loading = true;
        let epoch = self.epoch;
        let connection = self.session.connection.clone();
        let request = net::spawn(cx, async move {
            read_quietly(|| async {
                connection
                    .list_agents()
                    .await
                    .map_err(|error| error.to_string())
            })
            .await
        });
        self.tasks.agents = Some(cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |chat, cx| {
                if chat.epoch == epoch {
                    chat.on_agents(result, cx);
                }
            })
            .ok();
        }));
    }

    fn on_agents(&mut self, result: Result<Vec<StoredAgent>, String>, cx: &mut Context<Self>) {
        self.agents_loading = false;
        if let Ok(agents) = result {
            if let Some(side) = &self.sidebar {
                side.update(cx, |side, cx| side.set_agent_profiles(agents.clone(), cx));
            }
            self.agents = Some(agents);
        }
        if let Some(run_id) = self.run.as_ref().map(|run| run.run_id.clone()) {
            for pending in self.questions.clone().iter().filter(|q| q.run_id == run_id) {
                self.remember_question_name(pending);
            }
        }
        self.sync_composer(cx);
    }

    fn set_model(&mut self, key: String, cx: &mut Context<Self>) {
        let Some(previous) = self.runtime.clone() else {
            return;
        };
        let Some(model) = self
            .model_list
            .as_ref()
            .and_then(|models| models.iter().find(|model| model.key() == key))
        else {
            return;
        };
        self.change_runtime(
            RuntimeChoice {
                provider_id: model.provider().to_owned(),
                model_id: model.id.clone(),
                model_label: model.label.clone(),
                model_selection: model.selection.clone(),
                ..previous
            },
            cx,
        );
    }

    /// As the web does, an agent brings its own effort, and a subagent its own model.
    fn set_agent(&mut self, agent_id: String, cx: &mut Context<Self>) {
        let (Some(runtime), Some(agent)) = (
            self.runtime.clone(),
            self.agents
                .as_ref()
                .and_then(|agents| {
                    agents
                        .iter()
                        .find(|agent| agent.is_main_agent && agent.id == agent_id)
                })
                .cloned(),
        ) else {
            return;
        };
        let next = RuntimeChoice {
            agent_id: agent.id.clone(),
            thinking_variant: ThinkingVariant::from_label(&agent.default_thinking_variant),
            ..runtime
        };
        self.change_runtime(next, cx);
    }

    fn set_effort(&mut self, label: String, cx: &mut Context<Self>) {
        let Some(runtime) = self.runtime.clone() else {
            return;
        };
        self.change_runtime(
            RuntimeChoice {
                thinking_variant: ThinkingVariant::from_label(&label),
                ..runtime
            },
            cx,
        );
    }

    /// Show `next` at once and keep that intent if its save is rejected.
    fn change_runtime(&mut self, next: RuntimeChoice, cx: &mut Context<Self>) {
        if self.runtime.is_none() {
            return;
        }
        self.composer
            .update(cx, |composer, cx| composer.clear_preference_error(cx));
        self.tasks.advanced = None;
        let Some(chat_id) = self.chat_id else {
            self.runtime = Some(next);
            self.sync_composer(cx);
            return;
        };
        let selection = ChatRuntimeSelection {
            access_scope: Some(self.access),
            model_selection: next.model_selection.clone(),
            chat_id,
            agent_id: next.agent_id.clone(),
            provider_id: next.provider_id.clone(),
            model_id: next.model_id.clone(),
            thinking_variant: next.thinking_variant,
            worktree: None,
        };
        self.runtime = Some(next);
        self.sync_composer(cx);
        let connection = self.session.connection.clone();
        self.save_preference(
            async move {
                connection
                    .save_chat_runtime(selection)
                    .await
                    .map_err(|error| error.to_string())
            },
            false,
            cx,
        );
    }

    fn save_preference(
        &mut self,
        save: impl std::future::Future<Output = Result<(), String>> + Send + 'static,
        access_picker: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(chat_id) = self.chat_id else { return };
        self.preference_change += 1;
        let change = self.preference_change;
        let epoch = self.epoch;
        let (finished, waiting) = futures_channel::oneshot::channel();
        let previous = self.preference_saved.replace(waiting);
        let connection = self.session.connection.clone();
        let request = net::spawn(cx, async move {
            if let Some(previous) = previous {
                let _ = previous.await;
            }
            let result = save.await;
            let saved = if result.is_err() {
                Some(
                    async {
                        let chat = connection
                            .load_chat_runtime(chat_id)
                            .await
                            .map_err(|e| e.to_string())?;
                        let default = if chat.is_none() {
                            connection
                                .load_default_runtime()
                                .await
                                .map_err(|e| e.to_string())?
                        } else {
                            None
                        };
                        Ok::<_, String>(runtime_choice(chat, default))
                    }
                    .await,
                )
            } else {
                None
            };
            let _ = finished.send(());
            (result, saved)
        });
        cx.spawn(async move |this, cx| {
            let (result, saved) = request.await;
            this.update(cx, |chat, cx| {
                if chat.epoch != epoch || chat.preference_change != change {
                    return;
                }
                chat.on_preference_saved(result, saved.and_then(Result::ok), access_picker, cx);
            })
            .ok();
        })
        .detach();
    }

    fn on_preference_saved(
        &mut self,
        result: Result<(), String>,
        saved: Option<(Option<RuntimeChoice>, Option<AccessScope>)>,
        access_picker: bool,
        cx: &mut Context<Self>,
    ) {
        let confirmed = result.is_ok()
            || saved.is_some_and(|(runtime, access)| {
                if access_picker {
                    access == Some(self.access)
                } else {
                    runtime
                        .as_ref()
                        .zip(self.runtime.as_ref())
                        .is_some_and(|(saved, intent)| {
                            saved.agent_id == intent.agent_id
                                && saved.provider_id == intent.provider_id
                                && saved.model_id == intent.model_id
                                && saved.model_selection == intent.model_selection
                                && saved.thinking_variant == intent.thinking_variant
                        })
                }
            });
        self.composer.update(cx, |composer, cx| {
            if confirmed {
                composer.clear_preference_error(cx);
            } else {
                composer.show_preference_error(access_picker, cx);
            }
        });
        self.sync_composer(cx);
    }

    /// The saved effort, or "Unavailable" when the chat's model does not offer it.
    /// Until the catalog loads, the saved effort is shown.
    fn effort_choice(&self, model_id: &str, variant: ThinkingVariant) -> Choice {
        let label = variant.label();
        let offered = match self.model_list.as_ref() {
            None => true,
            Some(models) => models
                .iter()
                .find(|model| {
                    model.id == model_id
                        && self
                            .runtime
                            .as_ref()
                            .is_some_and(|runtime| model.provider() == runtime.provider_id)
                })
                .is_some_and(|model| model.efforts.iter().any(|effort| effort.id == label)),
        };
        if offered {
            Choice {
                id: label.to_owned(),
                label: label.to_owned(),
            }
        } else {
            Choice {
                id: String::new(),
                label: "Unavailable".to_owned(),
            }
        }
    }

    /// Reads the chat's last request figures for the strip. Nothing is shown until they arrive,
    /// and a chat without a reply has none.
    fn load_last_reply(&mut self, cx: &mut Context<Self>) {
        let Some(chat_id) = self.chat_id else { return };
        let connection = self.session.connection.clone();
        let epoch = self.epoch;
        net::run(
            cx,
            async move {
                connection
                    .inspect_context(kanto_contracts::inspection::InspectionRequest {
                        chat_id,
                        ..Default::default()
                    })
                    .await
                    .map_err(|error| error.to_string())
            },
            move |chat, result, cx| {
                if chat.epoch != epoch {
                    return;
                }
                // The figures are a nicety: a failed read shows none instead of a notice.
                chat.last_reply = result
                    .ok()
                    .and_then(|page| page.metrics)
                    .map(|metrics| crate::composer::last_reply_label(&metrics))
                    .unwrap_or_default();
                chat.sync_composer(cx);
            },
        );
    }

    fn sync_composer(&self, cx: &mut Context<Self>) {
        let runtime = match &self.runtime {
            // No runtime at all: the web shows the main agent, the default provider and
            // an effort it cannot reach. The provider is the one the web falls back to.
            None => RuntimeView {
                agent: self
                    .agents
                    .iter()
                    .flatten()
                    .find(|agent| agent.is_main_agent)
                    .map(|agent| Choice {
                        id: agent.id.clone(),
                        label: agent.name.clone(),
                    }),
                provider: kanto_contracts::providers::inventory::default_provider()
                    .id
                    .to_owned(),
                model: None,
                effort: Some(Choice {
                    id: String::new(),
                    label: "Unavailable".to_owned(),
                }),
            },
            Some(runtime) => RuntimeView {
                // An agent the list does not have shows as the web's placeholder.
                agent: Some(
                    // A blank agent means the roster's default main agent, as the web and the
                    // backend resolve it.
                    self.agents
                        .iter()
                        .flatten()
                        .filter(|agent| agent.is_main_agent)
                        .find(|agent| {
                            let wanted = if runtime.agent_id.is_empty() {
                                kanto_contracts::configuration::default_main_agent_id(
                                    self.agents
                                        .iter()
                                        .flatten()
                                        .map(|agent| (agent.id.as_str(), agent.is_main_agent)),
                                )
                            } else {
                                Some(runtime.agent_id.as_str())
                            };
                            wanted == Some(agent.id.as_str())
                        })
                        .map(|agent| Choice {
                            id: agent.id.clone(),
                            label: agent.name.clone(),
                        })
                        .unwrap_or_else(|| Choice {
                            id: String::new(),
                            label: "Agent".to_owned(),
                        }),
                ),
                provider: runtime.provider_id.clone(),
                model: (!runtime.model_id.is_empty()).then(|| Choice {
                    id: runtime.model_id.clone(),
                    label: runtime.model_label.clone(),
                }),
                effort: Some(self.effort_choice(&runtime.model_id, runtime.thinking_variant)),
            },
        };
        let state = ComposerState {
            goal_enabled: !self.sending()
                && !self.loading
                && !self.creating
                && !self.project_changing
                && !attachments::blocks_send(self.chips()),
            enabled: !self.sending()
                && !self.loading
                && !self.creating
                && !self.project_changing
                && !attachments::blocks_send(self.chips())
                && self
                    .runtime
                    .as_ref()
                    .is_some_and(|runtime| !runtime.model_id.is_empty()),
            busy: self.run.is_some(),
            stopping: self.run.as_ref().is_some_and(|run| run.cancel_requested),
            access: self.access,
            runtime,
            context_usage: self.context_usage.clone().filter(|usage| {
                self.chat_id == Some(usage.chat_id)
                    && self.runtime.as_ref().is_some_and(|runtime| {
                        runtime.provider_id == usage.provider_id
                            && runtime.model_id == usage.model_id
                    })
            }),
            project: self.project_name.clone(),
            project_id: self.project_id,
            projects: self.projects.clone(),
            project_locked: self.run.is_some()
                || self.sending()
                || self.project_changing
                || !self.chips().is_empty(),
            worktree: self.worktree.clone(),
            branch: self.known_branch(),
            stats: if crate::settings::prefs::current().response_stats {
                self.last_reply.clone()
            } else {
                String::new()
            },
            worktrees: self.worktrees.clone(),
            worktree_ready: self.project_folder.is_some()
                && self.run.is_none()
                && !self.sending()
                && !self.project_changing,
            attachments: self.chips().to_vec(),
            models: self.model_list.clone(),
            mention_project: self.project_folder.as_ref().map(|(id, _)| id.clone()),
            mention_agents: self
                .agents
                .iter()
                .flatten()
                .filter(|agent| agent.is_subagent)
                .map(|agent| agent.name.clone())
                .collect(),
            agents: self.agents.as_ref().map(|agents| {
                agents
                    .iter()
                    .filter(|agent| agent.is_main_agent)
                    .map(|agent| Choice {
                        id: agent.id.clone(),
                        label: agent.name.clone(),
                    })
                    .collect()
            }),
        };
        self.composer
            .update(cx, |composer, cx| composer.set_state(state, cx));
    }

    // Drafts ---------------------------------------------------------------

    /// Keep the composer text for the chat being left, and save it.
    fn leave_chat(&mut self, cx: &mut Context<Self>) {
        let Some(previous) = self.chat_id else { return };
        let text = self.composer.read(cx).text(cx);
        let changed = self
            .drafts
            .get(&previous)
            .is_none_or(|draft| draft.text != text);
        if changed {
            self.set_draft_text(previous, text, cx);
        }
        self.save_draft(previous, cx);
    }

    fn on_edited(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        cx.notify();
        let chat_id = self.chat_id.unwrap_or(0);
        let text = self.composer.read(cx).text(cx);
        self.set_draft_text(chat_id, text, cx);
    }

    /// Store new draft text and save it after a short quiet period.
    fn set_draft_text(&mut self, chat_id: i64, text: String, cx: &mut Context<Self>) {
        let draft = self.drafts.entry(chat_id).or_default();
        draft.text = text;
        draft.dirty = true;
        draft.timer = Some(cx.spawn(async move |this, cx| {
            Timer::after(DRAFT_SAVE_DELAY).await;
            this.update(cx, |chat, cx| chat.save_draft(chat_id, cx))
                .ok();
        }));
    }

    fn save_draft(&mut self, chat_id: i64, cx: &mut Context<Self>) {
        let Some(draft) = self.drafts.get_mut(&chat_id) else {
            return;
        };
        if !draft.loaded || !draft.dirty || draft.saving || draft.sending {
            return;
        }
        draft.saving = true;
        let text = draft.text.clone();
        let revision = draft.revision;
        let connection = self.session.connection.clone();
        let request = net::spawn(cx, async move {
            let saved = connection
                .save_composer_draft(SaveComposerDraft {
                    chat_id,
                    expected_revision: revision,
                    text: text.clone(),
                })
                .await;
            saved.map(|draft| (text, draft))
        });
        cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |chat, cx| chat.on_draft_saved(chat_id, result, cx))
                .ok();
        })
        .detach();
    }

    fn on_draft_saved(
        &mut self,
        chat_id: i64,
        result: Result<(String, ComposerDraft), ClientError>,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = self.drafts.get_mut(&chat_id) else {
            return;
        };
        draft.saving = false;
        let pending = draft.pending_send.take();
        if result.is_err() {
            if let Some(pending) = pending {
                draft.sending = false;
                self.restore_unsent(chat_id, pending.text, cx);
                if self.chat_id == Some(chat_id) && self.epoch == pending.epoch {
                    self.show_notice(SEND_FAILURE.into(), cx);
                }
            }
        } else if let Some(pending) = pending {
            if let Ok((_, saved)) = &result {
                draft.revision = draft.revision.max(saved.revision);
            }
            self.send_to(
                chat_id,
                pending.text,
                pending.attachment_ids,
                pending.runtime,
                pending.epoch,
                cx,
            );
            return;
        }
        let draft = self.drafts.get_mut(&chat_id).expect("draft exists");
        match result {
            Ok((saved_text, saved)) => {
                // A reply older than the revision this view already holds changes
                // nothing. Edits typed since still need their own save below.
                if saved.revision >= draft.revision {
                    draft.revision = saved.revision;
                    if draft.text == saved_text {
                        draft.dirty = false;
                    }
                }
            }
            // Another client changed the draft: take its revision and keep the typed text.
            Err(ClientError::Conflict) => {
                self.reload_draft(chat_id, false, cx);
                return;
            }
            Err(_) => {
                // Re-read before another conditional save: an acknowledgement
                // may have been lost even though the draft was stored.
                draft.timer = Some(cx.spawn(async move |this, cx| {
                    Timer::after(Duration::from_secs(1)).await;
                    this.update(cx, |chat, cx| chat.reload_draft(chat_id, false, cx))
                        .ok();
                }));
                return;
            }
        }
        // Typing that continued while the save was in flight is saved now.
        if self.drafts.get(&chat_id).is_some_and(|draft| draft.dirty) {
            self.save_draft(chat_id, cx);
        }
    }

    fn reload_draft(&mut self, chat_id: i64, after_send: bool, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        let request = net::spawn(cx, async move {
            read_quietly(|| async {
                connection
                    .load_composer_draft(chat_id)
                    .await
                    .map_err(|error| error.to_string())
            })
            .await
        });
        let task = cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |chat, cx| {
                if let Ok(draft) = result {
                    if after_send {
                        if let Some(local) = chat.drafts.get_mut(&chat_id) {
                            local.sending = false;
                        }
                    }
                    chat.apply_draft(chat_id, draft, cx);
                    chat.sync_composer(cx);
                    cx.notify();
                }
            })
            .ok();
        });
        self.drafts.entry(chat_id).or_default().read = Some(task);
    }

    /// Take the server's draft when the local text has no unsaved edits.
    fn apply_draft(&mut self, chat_id: i64, server: ComposerDraft, cx: &mut Context<Self>) {
        let draft = self.drafts.entry(chat_id).or_default();
        // Revisions only grow. A reply older than what this view has saved or
        // applied would take back newer text, so it is dropped.
        if draft.loaded && server.revision < draft.revision {
            return;
        }
        draft.loaded = true;
        draft.revision = server.revision;
        let show = !draft.dirty;
        if show {
            draft.text = server.text.clone();
        }
        let dirty = draft.dirty;
        if self.chat_id == Some(chat_id) && show {
            self.composer
                .update(cx, |composer, cx| composer.set_text(&server.text, cx));
        }
        if dirty {
            self.save_draft(chat_id, cx);
        }
    }

    // Rows -------------------------------------------------------------------

    fn push_row(&mut self, row: Row) {
        let index = self.rows.len();
        self.rows.push(row);
        self.folds.push(Fold::Plain);
        self.activity.insert(index, ActivityRow::default());
        self.list.splice(index..index, 1);
    }

    fn replace_row(&mut self, index: usize, row: Row) {
        self.rows[index] = row;
        self.list.splice(index..index + 1, 1);
        // A script's card lists this call: measure the card again.
        if let Some(&exec) = self
            .scripts
            .iter()
            .find_map(|(exec, calls)| calls.contains(&index).then_some(exec))
        {
            self.list.splice(exec..exec + 1, 1);
        }
    }

    fn pop_row(&mut self) {
        if self.rows.pop().is_none() {
            return;
        }
        self.folds.pop();
        let index = self.rows.len();
        self.activity.remove(index);
        self.list.splice(index..index + 1, 0);
    }

    /// Recompute folds and re-measure only the rows whose fold changed.
    fn relayout_folds(&mut self) {
        let thinking = self
            .run
            .as_ref()
            .is_some_and(|run| run.projection.activity.as_deref() == Some("Thinking"))
            && !matches!(self.rows.last(), Some(Row::Assistant { .. }));
        let (next, scripts, activity) = rows::transcript_folds(
            &self.rows,
            self.tool_view,
            self.codemode,
            &self.open_runs,
            &self.flipped_activity,
            self.run.is_some(),
            thinking,
            self.thinking != kanto_contracts::device_preferences::ThinkingView::Compressed,
        );
        let count = self.activity.len();
        let shared = count.min(activity.len());
        let mut changed = (0..shared).filter(|&index| {
            self.activity[index] != activity[index]
                || self.folds.get(index) != next.get(index)
                || self.scripts.get(&index) != scripts.get(&index)
        });
        if let Some(first) = changed.next() {
            let last = changed.next_back().unwrap_or(first);
            self.list.splice(first..last + 1, last + 1 - first);
        }
        if count != activity.len() {
            self.list.splice(shared..count, activity.len() - shared);
        }
        self.folds = next;
        self.scripts = scripts;
        self.activity = activity;
    }

    fn toggle_group(&mut self, index: usize, cx: &mut Context<Self>) {
        if !self.open_runs.remove(&index) {
            self.open_runs.insert(index);
        }
        self.relayout_folds();
        cx.notify();
    }

    fn toggle_activity(&mut self, index: usize, cx: &mut Context<Self>) {
        if !self.flipped_activity.remove(&index) {
            self.flipped_activity.insert(index);
        }
        self.relayout_folds();
        cx.notify();
    }

    fn toggle_output(&mut self, index: usize, cx: &mut Context<Self>) {
        if !self.unfolded_outputs.remove(&index) {
            self.unfolded_outputs.insert(index);
        }
        self.list.splice(index..index + 1, 1);
        cx.notify();
    }

    fn toggle_call(&mut self, index: usize, cx: &mut Context<Self>) {
        if !self.flipped_calls.remove(&index) {
            self.flipped_calls.insert(index);
        }
        self.list.splice(index..index + 1, 1);
        cx.notify();
    }

    /// Older transcript page, prepended above the rows the user is reading.
    fn load_older(&mut self, cx: &mut Context<Self>) {
        let (Some(chat_id), Some(before)) = (self.chat_id, self.older) else {
            return;
        };
        if self.loading_older {
            return;
        }
        self.loading_older = true;
        let epoch = self.epoch;
        let through = self.through;
        let connection = self.session.connection.clone();
        let request = net::spawn(cx, async move {
            read_quietly(|| async {
                let mut page = connection
                    .transcript_page(TranscriptRequest {
                        chat_id,
                        before: Some(before),
                        through,
                        limit: PAGE_SIZE,
                    })
                    .await
                    .map_err(|error| error.to_string())?;
                complete_entries(&connection, chat_id, &mut page.entries).await?;
                Ok(page)
            })
            .await
        });
        self.tasks.older = Some(cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |chat, cx| {
                if chat.epoch == epoch {
                    chat.on_older(result, cx);
                }
            })
            .ok();
        }));
    }

    fn on_older(&mut self, result: Result<TranscriptPage, String>, cx: &mut Context<Self>) {
        self.loading_older = false;
        match result {
            Ok(page) => {
                let TranscriptPage {
                    mut entries,
                    next_before,
                    ..
                } = page;
                entries.sort_by_key(|entry| entry.message.id);
                let older = rows_from_stored(&entries);
                let count = older.len();
                if count > 0 {
                    self.rows.splice(0..0, older);
                    if let Some(index) = &mut self.new_row {
                        *index += count;
                    }
                    self.folds.splice(0..0, vec![Fold::Plain; count]);
                    self.activity
                        .splice(0..0, vec![ActivityRow::default(); count]);
                    self.list.splice(0..0, count);
                    // Rows moved down; the live run's row indices move with them.
                    if let Some(run) = self.run.as_mut() {
                        for row in &mut run.live_rows {
                            *row += count;
                        }
                    }
                    for set in [
                        &mut self.open_runs,
                        &mut self.flipped_activity,
                        &mut self.flipped_calls,
                        &mut self.unfolded_outputs,
                    ] {
                        *set = set.iter().map(|index| index + count).collect();
                    }
                    self.closed_reasoning = self
                        .closed_reasoning
                        .iter()
                        .map(|index| index + count)
                        .collect();
                    self.relayout_folds();
                }
                self.older = next_before;
            }
            Err(_) => {}
        }
        cx.notify();
    }
}

impl ChatView {
    fn after_transcript_layout(&mut self, cx: &mut Context<Self>) {
        // Let the normal top/bottom alignment settle before checking what's on screen.
        if (self.list.max_offset_for_scrollbar().height > px(0.)) != self.list_bottom {
            cx.notify();
            return;
        }
        let viewport = self.list.viewport_bounds();
        if viewport.size.height <= px(0.) {
            return;
        }
        if std::mem::take(&mut self.reveal_new) {
            if let Some(index) = self.new_row {
                let visible = self.list.bounds_for_item(index).is_some_and(|item| {
                    let top = item.top() + px(transcript::NEW_DIVIDER_TOP);
                    top >= viewport.top()
                        && top + px(crate::theme::TEXT_CAPTION) <= viewport.bottom()
                });
                if !visible {
                    self.list.scroll_to(gpui::ListOffset {
                        item_ix: index,
                        offset_in_item: px(0.),
                    });
                    // Mark it after the divider's newly scrolled frame is drawn.
                    cx.notify();
                    return;
                }
            }
        }
        if let (Some(chat_id), Some(through)) = (self.chat_id, self.mark_after_render.take()) {
            let connection = self.session.connection.clone();
            net::spawn(cx, async move {
                let _ = read_quietly(|| async {
                    match connection.mark_seen(chat_id, through).await {
                        Err(error) if !error.definitely_rejected() => Err(error.to_string()),
                        _ => Ok(()),
                    }
                })
                .await;
            })
            .detach();
        }
    }

    /// The web's empty state: an open chat with no messages shows its composer centred on the
    /// calm backdrop, with no heading. A hint sits 32px above it only when there is something
    /// to say. The first message moves the composer to the bottom.
    fn landing(&self, theme: Theme, composer_bottom: bool) -> AnyElement {
        // The hint follows whether a model can be reached, as the web's does.
        let hint = match &self.runtime {
            Some(runtime) if !runtime.model_id.is_empty() => match &self.model_list {
                Some(models) if !models.iter().any(|model| model.id == runtime.model_id) => {
                    Some("The selected model is unavailable. Choose another model below.")
                }
                _ => None,
            },
            _ => Some("Connect a model provider in Settings to start chatting."),
        };
        // Equal room above and below keeps the composer centred; the hint sits at the foot of
        // the room above it.
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .px(px(18.))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .justify_end()
                    .items_center()
                    .pb(px(32.))
                    .when_some(hint, |room, hint| {
                        room.child(
                            // The web's 48ch at 13px.
                            div()
                                .debug_selector(|| "chat-empty-hint".into())
                                .max_w(px(48. * 7.6))
                                .text_center()
                                .text_size(px(crate::theme::TEXT_BASE))
                                .line_height(px(20.))
                                .text_color(theme.muted)
                                .child(hint),
                        )
                    }),
            )
            .child(
                div()
                    .debug_selector(|| "chat-empty-composer".into())
                    .flex_none()
                    .w_full()
                    .max_w(px(column_width()))
                    .child(self.composer.clone()),
            )
            .when(composer_bottom, |body| body.pb(px(22.)))
            .when(!composer_bottom, |body| {
                body.child(div().flex_1().min_h_0().w_full().pt(px(32.)))
            })
            .into_any_element()
    }
}

impl Render for ChatView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_sidebar(cx);
        if let Some(text) = self.browser_quote.take().filter(|_| self.sidebar_open) {
            self.composer.update(cx, |composer, cx| {
                composer.clear_notice(SELECT_TEXT_NOTICE, cx);
                composer.insert_selection(
                    kanto_frontend_shared::conversations::chips::ChipKind::Quote {
                        text,
                        note: String::new(),
                    },
                    window,
                    cx,
                );
            });
        }
        if !self.transcript_focus.is_focused(window) {
            self.answer_pick.borrow_mut().take();
        }
        let generation = crate::settings::prefs::generation();
        if generation != self.seen_generation {
            self.seen_generation = generation;
            let prefs = crate::settings::prefs::current();
            self.thinking = prefs.thinking;
            self.closed_reasoning.clear();
            if (prefs.tool_calls, prefs.codemode_calls) != (self.tool_view, self.codemode) {
                self.show_views(prefs.tool_calls, prefs.codemode_calls, cx);
            } else {
                self.relayout_folds();
            }
            // Measured row heights belong to the sizes they were measured at.
            self.list.reset(self.activity.len());
        }
        let theme = Theme::for_appearance(window.appearance());
        let landing = self.activity.is_empty() && self.questions.is_empty() && !self.loading;
        let body: AnyElement = if landing {
            self.landing(theme, crate::settings::prefs::current().composer_bottom)
        } else {
            let weak = cx.entity().downgrade();
            // A chat that fits the pane starts at its top. One that overflows stays anchored
            // to its newest row.
            let rows = self.transcript_list(window, cx);
            if self.transcript_visible
                && self.tasks.return_to_chat.is_none()
                && !self.loading
                && (self.reveal_new || self.mark_after_render.is_some())
            {
                let epoch = self.epoch;
                let chat = weak.clone();
                window.on_next_frame(move |_, cx| {
                    let _ = chat.update(cx, |chat, cx| {
                        if chat.epoch == epoch && chat.transcript_visible && !chat.loading {
                            chat.after_transcript_layout(cx);
                        }
                    });
                });
            }
            let transcript = list(rows, move |index, window, cx| {
                weak.update(cx, |chat, cx| chat.render_row(index, window, cx))
                    .unwrap_or_else(|_| div().into_any_element())
            })
            .size_full();
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(
                    div()
                        .track_focus(&self.transcript_focus)
                        .flex_1()
                        .min_h_0()
                        .pt(px(26.))
                        .on_scroll_wheel(cx.listener(|this, _: &gpui::ScrollWheelEvent, _, cx| {
                            if this.answer_pick.borrow_mut().take().is_some() {
                                cx.notify();
                            }
                        }))
                        .child(transcript),
                )
                .into_any_element()
        };
        let notice = self.notice.clone().map(|message| {
            div()
                .w_full()
                .max_w(px(column_width()))
                .mx_auto()
                .px_4()
                .text_sm()
                .text_color(theme.danger)
                .child(message)
        });
        // A landing chat shows the composer in the body instead.
        let bottom_composer = div().w_full().px(px(18.)).pb(px(22.)).child(
            div()
                .max_w(px(column_width()))
                .mx_auto()
                .relative()
                .child(self.composer.clone())
                .when(self.latest_shown(), |column| {
                    column.child(
                        div()
                            .absolute()
                            .top(px(-40.))
                            .left_0()
                            .w_full()
                            .flex()
                            .justify_center()
                            .child(
                                crate::motion::feedback(
                                    crate::dropdown::surface(theme)
                                        .id("jump-latest")
                                        .debug_selector(|| "jump-latest".into())
                                        .flex_row()
                                        .items_center()
                                        .h(px(28.))
                                        .p_0()
                                        .px(px(10.))
                                        .gap(px(7.))
                                        .rounded(px(6.))
                                        .text_size(px(12.))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.jump_latest(cx)
                                        }))
                                        .on_key_down(cx.listener(
                                            |this, event: &gpui::KeyDownEvent, _, cx| {
                                                if matches!(
                                                    event.keystroke.key.as_str(),
                                                    "enter" | "space"
                                                ) {
                                                    cx.stop_propagation();
                                                    this.jump_latest(cx);
                                                }
                                            },
                                        )),
                                    theme.panel,
                                    theme.hover,
                                    theme.hover,
                                    theme.motion,
                                )
                                .timing(crate::motion::HOVER, crate::motion::ease)
                                .focus_outline(theme.secondary)
                                .child(icons::icon(icons::ARROW_DOWN, px(13.), theme.text))
                                .child("Latest"),
                            ),
                    )
                }),
        );
        // The art fades as the first message arrives; the reading column comes in with it.
        let fade = self
            .backdrop_fade
            .draw(if landing { 0. } else { 1. }, theme.motion, window);
        let main = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(background::backdrop(
                background::scene(false, !landing),
                fade,
                Some(column_width()),
                theme,
            ))
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(div().relative().flex_1().min_h_0().child(body))
                    .children(notice)
                    .children((!landing).then_some(bottom_composer))
                    .children(self.model_unavailable_dialog(theme, window, cx))
                    .when_some(self.tool_view_save_error(), |chat, message| {
                        chat.child(
                            div()
                                .absolute()
                                .bottom(px(20.))
                                .right(px(20.))
                                .border_1()
                                .border_color(theme.line)
                                .rounded(px(8.))
                                .bg(theme.panel)
                                .px(px(12.))
                                .py(px(8.))
                                .text_sm()
                                .text_color(theme.danger)
                                .child(message),
                        )
                    }),
            );
        let mut row = div()
            .debug_selector(|| "chat-view".into())
            .relative()
            .size_full()
            .flex()
            .flex_row()
            .child(main)
            .on_action(cx.listener(|this, _: &AddSelectedText, window, cx| {
                this.add_selection(window, cx);
            }))
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if this.subagent_key(event, window, cx) {
                    cx.stop_propagation();
                } else if markdown::add_key(event) {
                    cx.stop_propagation();
                    if !event.is_held {
                        this.add_selection(window, cx);
                    }
                }
            }))
            .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                if let Some(side) = &this.sidebar {
                    side.update(cx, |side, cx| side.drag_move(event, cx));
                }
            }))
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|this, _: &gpui::MouseUpEvent, _, cx| {
                    if let Some(side) = &this.sidebar {
                        side.update(cx, |side, _| side.end_drag());
                    }
                }),
            );
        let progress = self
            .sidebar_slide
            .draw(self.sidebar_open, theme.motion, window);
        if let Some(side) = self.sidebar.as_ref().filter(|_| progress > 0.) {
            let width = side.read(cx).pane_width(window);
            row = row.child(
                div()
                    .relative()
                    .flex_none()
                    .w(px((width + 1.) * progress))
                    .h_full()
                    .overflow_hidden()
                    .child(
                        div()
                            .absolute()
                            .left(px(width * (1. - progress)))
                            .h_full()
                            .track_focus(&self.panel_focus)
                            .border_l_1()
                            .border_color(theme.line)
                            .child(side.clone()),
                    ),
            );
        }
        // The right panel's toggle sits in the content panel's top-right corner, over the
        // panel's header while it is open.
        row.child(
            div().absolute().top(px(8.)).right(px(8.)).child(
                crate::workspace::chrome_button(
                    "conversation-surfaces",
                    icons::PANEL_RIGHT,
                    if self.sidebar_open {
                        theme.text
                    } else {
                        theme.muted
                    },
                    theme,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_sidebar(cx))),
            ),
        )
    }
}

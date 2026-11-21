//! TUI entry points, application state and event-loop wiring.
mod chat;
mod commands;
mod completions;
mod device_preferences;
mod editor;
mod editor_preferences;
pub(crate) mod events;
mod external_editor;
mod input;
mod leader;
mod machines;
mod navigation;
mod observation;
mod palette;
mod picker;
pub(crate) mod projection;
mod prompt;
mod questions;
mod rendering;
mod retry;
mod runs;
mod sessions;
mod settings;
mod sidebar;
mod stream;
pub(crate) mod terminal;
mod transcript;
mod usage_limit;
mod workbench;
mod workspace;
pub(crate) mod views {
    pub(crate) mod shell;
    pub(super) mod sidebar;
    pub(super) mod subagent_bar;
    mod tool;
}
mod theme;
mod todo_list;
mod tool_copy;
// These primitives are ready for the follow-up screen layout changes.
#[allow(dead_code, unused_imports)]
mod widgets;

use crate::connection::Session;
use chat::{refresh_inspector, show_read_surface, ChatView};
use completions::Completion;
use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use events::{RequestOwner, RunTicket, RuntimeEnvelope, RuntimeEvent, TabId};
use input::{terminal_shortcut_key, tui_shortcut_platform};
#[cfg(test)]
use kanto_client::http::HttpConnection;
use kanto_client::{
    connection::{ClientError, RuntimeConnection},
    conversations::ConversationConnection,
    native::NativeConnection,
    projects::ProjectConnection,
    providers::{ProviderAccountsConnection, ProviderCatalogConnection},
};
#[cfg(test)]
use kanto_contracts::runs::AgentEvent;
use kanto_contracts::{
    conversations::{
        browse::ChatGroup,
        transcript::{ContentPage, ContentRequest, TranscriptPage, TranscriptRequest, PAGE_SIZE},
    },
    projects::ProjectSelection,
    providers::ThinkingVariant,
    runs::{AgentChatIntent, AgentRunMode},
};
use kanto_frontend_shared::{
    commands::shortcuts::{
        resolve_shortcut, ShortcutAction, ShortcutContext, ShortcutPlatform, ShortcutSurface,
    },
    conversations::ending::{ending_from_event, RunEnding},
};
use navigation::{navigation_key, NavigationKey};
use palette::{
    CapturedPick, ModelPin, Palette, PaletteAction, PickerContext, PickerReply, PickerRequest,
    PickerScope,
};
use projection::*;
use ratatui::{layout::Rect, Frame};
use rendering::render;
use runs::RunPipe;
use sessions::{
    CloseResolution, ComposerContext, ContextPin, RequestKind, ResourceBlockers, RetainedSessions,
    SessionState,
};
use std::{
    collections::BTreeMap,
    sync::mpsc::{self, Receiver, Sender},
};
use transcript::{
    ActionResult, ApplyResult, BlockId, ToolSource, ToolTarget, Transcript, TranscriptAction,
};
use unicode_segmentation::UnicodeSegmentation;
use workbench::subagents::{self, SubagentCompletion, SubagentIntent, SubagentsPane};
use workbench::{Workbench, WorkbenchJob, WorkbenchOutcome};
use workspace::WorkbenchOwner;

type RunEvents = <NativeConnection as RuntimeConnection>::Events;
type Chat = SessionState<ChatView, WorkbenchOwner>;

#[derive(Clone)]
pub struct TuiState {
    pub extension_count: usize,
    pub connection: Session,
    pub runtime: Option<tokio::runtime::Handle>,
    pub no_color: bool,
    pub access: Option<kanto_contracts::runs::access::AccessScope>,
    /// The codemode each submission from this terminal sends.
    pub codemode: kanto_contracts::configuration::Codemode,
}
pub fn run(state: TuiState) -> anyhow::Result<()> {
    terminal::run(state)
}
/// Native root uses the installation ID from its verified local daemon attach,
/// never a user-entered runtime label. Remote run() has no editor resolver.
pub fn run_with_local_editor(
    state: TuiState,
    installed_local_runtime: String,
) -> anyhow::Result<()> {
    terminal::run_with_local_editor(state, installed_local_runtime)
}
/// A paired machine's files and editors live on that machine, so this terminal
/// never gets a local editor handoff for it.
pub fn run_paired(state: TuiState, machine: String, label: String) -> anyhow::Result<()> {
    terminal::run_paired(state, machine, label)
}

pub(crate) struct TuiApp {
    state: TuiState,
    sessions: RetainedSessions<ChatView, WorkbenchOwner>,
    sender: Sender<Completion>,
    receiver: Receiver<Completion>,
    pipes: Vec<RunPipe>,
    close_confirmation: Option<TabId>,
    toasts: std::collections::VecDeque<terminal::ActionToast>,
    clipboard_request: Option<tool_copy::ClipboardRequest>,
    clipboard_copy: bool,
    copy_menu: Option<tool_copy::CopyMenu>,
    sidebar: sidebar::Sidebar,
    leader: leader::State,
    viewport: Rect,
    editor_preferences: editor_preferences::Preferences,
    installed_local_runtime: Option<String>,
    external_editor_request: Option<external_editor::Request>,
    /// The paired machine this terminal is attached to; `None` is this computer.
    paired_machine: Option<String>,
    /// A machine connection is in flight; another choice waits for its reply.
    machine_switch_pending: bool,
    /// What the footer and machine picker call the machine this terminal is on.
    machine_label: String,
    /// Machines left while their tabs still had drafts or running work. Their
    /// sessions stay open so those tabs keep updating, and switching back
    /// shows them again on the tab that was selected; nothing is moved to the
    /// new machine.
    left_machines: Vec<(crate::connection::Opened, TabId)>,
    /// Machines whose last connection or check failed; `None` is this computer.
    unreachable: Vec<Option<String>>,
    /// The current machine's periodic reachability check.
    machine_check: machines::MachineCheck,
    /// This computer has paired machines, so the footer names the current one.
    known_machines: bool,
    /// The machine's saved default agent/model, shown in the composer until the
    /// chat picks its own. Keyed by the runtime it was read from.
    default_runtime: (
        Option<String>,
        Option<kanto_contracts::conversations::sessions::DefaultRuntimeSelection>,
    ),
    /// The agents this terminal read at start, so the status line can name the main agent.
    agents: Vec<kanto_contracts::configuration::StoredAgent>,
    /// A saved editor change asked for a fresh preferences read while one was already running.
    editor_refresh_queued: bool,
}
impl TuiApp {
    fn new(state: TuiState) -> Self {
        let (sender, receiver) = mpsc::channel();
        let mut sessions = RetainedSessions::default();
        let id = sessions
            .new_draft(&state.connection, || {
                (
                    ChatView::new(&state.connection, state.no_color),
                    WorkbenchOwner::default(),
                )
            })
            .expect("authenticated frontend scope");
        sessions.get_mut(id).unwrap().context.selected_access = state.access;
        Self {
            state,
            sessions,
            sender,
            receiver,
            pipes: Vec::new(),
            close_confirmation: None,
            toasts: Default::default(),
            clipboard_request: None,
            clipboard_copy: device_preferences::clipboard_copy(),
            copy_menu: None,
            sidebar: Default::default(),
            leader: Default::default(),
            viewport: Rect::default(),
            editor_preferences: Default::default(),
            installed_local_runtime: None,
            external_editor_request: None,
            paired_machine: None,
            machine_switch_pending: false,
            machine_label: machines::THIS_COMPUTER.into(),
            left_machines: Vec::new(),
            unreachable: Vec::new(),
            machine_check: Default::default(),
            known_machines: false,
            default_runtime: (None, None),
            agents: Vec::new(),
            editor_refresh_queued: false,
        }
    }
    fn selected(&self) -> &Chat {
        self.sessions
            .selected(&self.state.connection)
            .expect("selected retained owner")
    }
    fn selected_mut(&mut self) -> &mut Chat {
        self.sessions
            .selected_mut(&self.state.connection)
            .expect("selected retained owner")
    }
    fn selected_id(&self) -> TabId {
        self.selected().id()
    }
    fn status(&mut self, message: impl Into<String>) {
        self.selected_mut().transcript.status = message.into();
    }
    fn drain_runtime_events(&mut self) -> anyhow::Result<()> {
        let mut frames = Vec::new();
        self.pipes.retain_mut(|pipe| {
            loop {
                match pipe.receiver.try_recv() {
                    Ok(payload) => {
                        pipe.failure_reported |= matches!(&payload, RuntimeEvent::Failed(_, _) | RuntimeEvent::SubmissionFailed { .. } | RuntimeEvent::OriginalObserved { .. });
                        frames.push(RuntimeEnvelope { owner: pipe.owner.clone(), payload });
                    }
                    Err(mpsc::TryRecvError::Empty) => return true,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        if !pipe.failure_reported {
                            frames.push(RuntimeEnvelope { owner: pipe.owner.clone(), payload: RuntimeEvent::Failed(
                                pipe.owner.request_generation, "Lost the run's updates before it finished. Reconnect to check on it.".into(),
                            ) });
                        }
                        return false;
                    }
                }
            }
        });
        for frame in frames {
            self.apply_runtime_envelope(frame)?;
        }
        while let Ok(completion) = self.receiver.try_recv() {
            self.apply_completion(completion)?;
        }
        Ok(())
    }
    pub(crate) fn poll(&mut self, area: Rect) -> anyhow::Result<()> {
        self.poll_editor_preferences()?;
        if self.editor_refresh_queued && !self.editor_preferences.blocks_retirement() {
            self.editor_refresh_queued = false;
            self.load_editor_preferences(None)?;
        }
        self.poll_default_runtime();
        self.poll_machine_check();
        self.viewport = area;
        // Draft promotion or an explicit retained-owner transition invalidates
        // the old read once. A failed catalog read does NOT trigger retries.
        let chat = self.selected();
        let stale_sidebar = self.sidebar.visible
            && self.sidebar.owner.as_ref().is_none_or(|owner| {
                owner.source_chat != chat.chat_id()
                    || !owner.is_current(
                        chat.id(),
                        chat.session(),
                        chat.selection_generation(),
                        owner.request_generation,
                    )
            });
        if stale_sidebar {
            self.refresh_sidebar()?;
        }
        self.prepare_navigation_draw(area);
        let content = self.sidebar.geometry(area).remaining;
        let pane_area = self.workbench_geometry(content).pane;
        // Don't capture background requests if there is no executor to send them.
        if self.state.runtime.is_some() {
            let chat = self.selected_mut();
            if let (Some(pane), Some(rect)) = (&mut chat.workbench.pane, pane_area) {
                let jobs = pane.poll(rect);
                self.spawn_workbench(jobs)?;
            }
        }
        self.track_runs();
        self.prefetch_content(self.selected_id())
    }
}

impl TuiApp {
    /// Note when each tab's run starts (for the spinner) and ends. A finished
    /// run may have named its chat, so re-read titles then, as the graphical
    /// app refreshes its chat list.
    fn track_runs(&mut self) {
        let ids = self.sessions.states().map(|s| s.id()).collect::<Vec<_>>();
        let mut ended = false;
        for id in ids {
            let view = &mut self.sessions.get_mut(id).unwrap().transcript;
            if view.running != view.running_since.is_some() {
                ended |= !view.running;
                view.running_since = view.running.then(std::time::Instant::now);
            }
        }
        if ended {
            self.load_chat_titles();
        }
    }
    fn load_chat_titles(&mut self) {
        let Some(runtime) = self.state.runtime.clone() else {
            return;
        };
        let session = self.state.connection.clone();
        let sender = self.sender.clone();
        runtime.spawn(async move {
            let result = session.connection().list_chats().await;
            let _ = sender.send(Completion::ChatTitles(session, result));
        });
    }
    /// Read the default runtime once per connected machine, for display only;
    /// sending still resolves it on the runtime.
    fn poll_default_runtime(&mut self) {
        let Some(runtime) = self.state.runtime.clone() else {
            return;
        };
        let id = self.state.connection.context().runtime_id.clone();
        if self.default_runtime.0.as_deref() == Some(id.as_str()) {
            return;
        }
        self.default_runtime = (Some(id.clone()), None);
        let session = self.state.connection.clone();
        let sender = self.sender.clone();
        runtime.spawn(async move {
            let result = session.connection().load_default_runtime().await;
            let _ = sender.send(Completion::DefaultRuntime(id, result));
        });
    }
}

#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;

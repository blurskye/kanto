//! Composer: the message box, its toolbar, and the floating menus opened from it.
//! The chat decides what is sent and saved; this view edits text and shows
//! choices. Menus float over the content, so opening one never resizes the box.

mod access;
mod attach;
pub mod attachments;
mod background;
pub(crate) mod clipboard_files;
mod favorites;
pub mod input;
mod mentions;
mod place;
pub(crate) mod project;
mod runtime;
mod send_morph;
mod usage;

pub(crate) use background::{BackgroundEvent, BackgroundPanel, BackgroundTab};
pub use runtime::{Category, ModelCatalogStatus};

use crate::{
    composer::input::{InputEvent, TextInput},
    icons,
    theme::{px, Theme, ROW, TEXT_SMALL},
};
use gpui::{
    div, hsla, prelude::*, AnimationExt as _, AnyElement, App, Bounds, ClickEvent, Context, Entity,
    EventEmitter, FocusHandle, Focusable, IntoElement, KeyDownEvent, Pixels, Render, Subscription,
    TextRun, Window,
};
use kanto_contracts::{
    providers::{pools::ModelSelection, SpeedVariant},
    runs::access::AccessScope,
};
use kanto_frontend_shared::presentation::usage::ContextUsage;
use std::{cell::Cell, collections::VecDeque, rc::Rc};

/// The editor box's tallest height, its padding included.
const EDITOR_MAX: f32 = 200.;
const POPUP_GAP: f32 = 8.;
/// The mock's stop glyph: a 14-unit square of a 24-unit icon drawn 20px wide.
const STOP_SQUARE: f32 = 14. / 24. * 20.;
/// The round Send and Stop button.
const SEND: f32 = 34.;
/// The mic's margin before send, on top of the toolbar's 4px gap.
const MIC_GAP: f32 = 4.;
/// The "+" button's width, for the toolbar's fit check.
const ADD_WIDTH: f32 = 36.;

/// The model's name keeps at least this much text once the place pill is an icon.
const MODEL_LEAST: f32 = 72.;

/// How the toolbar fits the composer's own width (the mock's `data-squeeze`); the default is the
/// full toolbar. Level 1: the runtime pill drops its agent and effort (the model stays; its panels
/// still hold them). 2: the place pill drops its access text (the project stays). 3: the place pill
/// is a folder icon (a chat icon outside a project), and the model's name may end in "…" down to
/// 72px of text. 4: the runtime pill is a sparkles icon. Neither pill ever goes: each stays a
/// button that opens its panel, its tooltip naming what it hides.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Squeeze {
    level: u8,
    /// The room the runtime pill has beside everything else, measured with the pill closed. The
    /// pill never takes more, open or closed; its model's name gives way instead. None for the
    /// icon, which keeps its size.
    runtime_max: Option<Pixels>,
}

impl Squeeze {
    pub(super) fn model_only(&self) -> bool {
        self.level >= 1
    }

    pub(super) fn access_hidden(&self) -> bool {
        self.level >= 2
    }

    pub(super) fn place_icon(&self) -> bool {
        self.level >= 3
    }

    pub(super) fn runtime_icon(&self) -> bool {
        self.level >= 4
    }

    /// The first level whose runtime and place pills fit `width` (what the rest of the row
    /// leaves them), or the last. `runtime` and `place` are the pills' least widths at each
    /// level, the place pill's with its gap.
    fn fit(width: Pixels, runtime: [Pixels; 5], place: [Pixels; 5]) -> Self {
        let level = (0..4)
            .find(|&level| runtime[level] + place[level] <= width)
            .unwrap_or(4);
        Self {
            level: level as u8,
            runtime_max: (level < 4).then(|| (width - place[level]).max(px(0.))),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ComposerEvent {
    /// Send was pressed while a question waits: what its field holds is the answer.
    AnswerQuestion,
    /// The text changed by typing; the chat saves it as the chat's draft.
    Edited,
    ArmSubagents,
    RecallPrompt {
        older: bool,
    },
    Submit,
    Stop,
    Access(AccessScope),
    ProjectsOpened,
    Project(kanto_contracts::projects::ProjectTarget),
    /// A chat with messages keeps its project: a pick opens a new chat there (Default: Chat).
    NewChatIn(kanto_contracts::projects::ProjectTarget),
    /// The panel's "Add project…".
    AddProject,
    /// A runtime panel opened (Effort is the Model panel's effort column). The chat loads its
    /// list when it is missing.
    CategoryOpened(Category),
    Model(ModelSelection),
    /// The picker's first model row: keep what the chat runs, as an agent's "Chat's model".
    InheritModel,
    Agent(String),
    /// The effort level's label, which `ThinkingVariant::from_label` reads back.
    Effort(String),
    /// A speed in the Model panel's foot; the panel stays open.
    Speed(SpeedVariant),
    /// The "+" button was clicked: pick files to upload.
    UploadFiles,
    PasteFiles(input::PasteText),
    /// The "+" button was held, right-clicked or given the context-menu key: open Saved files.
    SavedFiles,
    /// The send button was pressed with nothing typed: it is the call button then.
    Call,
    /// The mic beside send was pressed: it starts listening, or stops and drops the clip.
    Dictate,
    /// The listening row's Done: write down what was said.
    DictationDone,
    /// The listening row's cancel.
    DictationCancel,
    /// A chip's remove control was pressed. The key names the chip.
    RemoveAttachment(u64),
}

/// The mic beside send: off when this machine may not dictate, listening since a moment, or
/// writing the clip down.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum DictationView {
    #[default]
    Off,
    Ready,
    Listening(std::time::Instant),
    Writing,
}

/// The field's placeholder when no bot is written to.
const PLACEHOLDER: &str = "Message...";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Menu {
    Usage,
    /// The project | access panel.
    Project,
    /// The runtime pill's Agent or Model panel.
    Runtime(Category),
}

/// One row of a runtime list: an agent, a model or an effort level.
#[derive(Clone, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub label: String,
}

/// A model in the catalog, with the effort levels it accepts.
#[derive(Clone, PartialEq, Eq)]
pub struct ModelChoice {
    pub selection: Option<ModelSelection>,
    pub id: String,
    pub label: String,
    pub notice: Option<String>,
    pub account_label: Option<String>,
    pub stale: bool,
    pub context_window: Option<u64>,
    pub efforts: Vec<Choice>,
    /// The speeds the model runs at; the Model panel offers them when there is more than one.
    pub speeds: Vec<SpeedVariant>,
}

impl ModelChoice {
    pub fn provider(&self) -> &str {
        match &self.selection {
            Some(ModelSelection::Direct { provider_id, .. }) => provider_id,
            Some(ModelSelection::PoolAlias { .. }) => "Pools",
            None => "",
        }
    }

    pub fn key(&self) -> String {
        format!("{}/{}", self.provider(), self.id)
    }

    pub fn matches_runtime(
        &self,
        provider: &str,
        model: &str,
        selection: Option<&ModelSelection>,
    ) -> bool {
        self.provider() == provider
            && self.id == model
            && match (selection, self.selection.as_ref()) {
                (None, _) => true,
                // The picker ID already includes the pool and alias IDs, not their revision.
                (
                    Some(ModelSelection::PoolAlias { .. }),
                    Some(ModelSelection::PoolAlias { .. }),
                ) => true,
                (Some(selection), candidate) => candidate == Some(selection),
            }
    }
}

/// What the runtime pill shows for the open chat.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct RuntimeView {
    pub agent: Option<Choice>,
    /// The provider's id. The model menu label and the open pill read `provider/model`.
    pub provider: String,
    pub model: Option<Choice>,
    pub model_selection: Option<ModelSelection>,
    pub effort: Option<Choice>,
}

/// What the chat tells the composer to show.
#[derive(Clone, Default)]
pub struct ComposerState {
    /// A chat is open, so sending is possible.
    pub enabled: bool,
    /// Goal commands are available when the chat is ready.
    pub goal_enabled: bool,
    /// A run is going: the action button becomes Stop.
    pub busy: bool,
    pub stopping: bool,
    pub access: AccessScope,
    pub runtime: RuntimeView,
    pub context_usage: ContextUsage,
    /// The chat's project name, or `None` when it is not saved in one.
    pub project: Option<String>,
    /// The chat's saved project, which the project picker checks.
    pub project_id: Option<i64>,
    pub projects: Option<Vec<kanto_contracts::projects::ProjectDirectory>>,
    pub projects_failed: bool,
    pub project_loading: bool,
    pub project_load_failed: bool,
    pub project_locked: bool,
    /// The chat has messages, so its project is fixed: the pill only names it.
    pub started: bool,
    /// Chat's path: the chat's own scratch folder, or where chats with no project work until it
    /// has one.
    pub scratch: Option<String>,
    /// The last reply's figures in words, such as "1.54 s to first token · 170 tok/s". Empty
    /// before the first reply, or when the Response stats setting is off.
    pub stats: String,
    /// `None` until the catalog loads.
    pub models: Option<Vec<ModelChoice>>,
    pub model_catalog: ModelCatalogStatus,
    /// `None` until the agent list loads.
    pub agents: Option<Vec<Choice>>,
    /// A model row listed first that keeps the chat's model, such as "Chat's model".
    pub inherit: Option<String>,
    /// The speed the next run asks for; Default sends none.
    pub speed: SpeedVariant,
    /// The files attached to the chat, shown above the editor.
    pub attachments: Vec<attachments::Chip>,
    pub mention_root: Option<kanto_contracts::projects::file_tree::DirectoryTarget>,
    pub mention_agents: Vec<String>,
    /// Why Send is off when no model is chosen at all; shown under the card only while there is
    /// something to send. A signed-out account never holds the send.
    pub send_blocked: Option<String>,
    /// Only native channels accept follow-ups while a speaker is active.
    pub channel: bool,
    pub archived: bool,
    /// The bot's model and access are its own, set on its page.
    pub messenger: bool,
    /// Who you write to, in the placeholder: "Message Scout".
    pub write_to: Option<String>,
    /// In a project chat a bot started, the one quiet line under the card saying where it works:
    /// "Research lab · Scout's copy".
    pub bot_place: Option<String>,
}

// The optional border joins an open picker to the editor, unless a question separates them.
type SubagentRenderer =
    Box<dyn Fn(Theme, Option<gpui::Hsla>, &mut Window, &mut App) -> Option<(AnyElement, bool)>>;

type QuestionRenderer = Box<dyn Fn(Theme, &mut Window, &mut App) -> AnyElement>;

pub struct Composer {
    input: Entity<TextInput>,
    mentions: mentions::Mentions,
    question_renderer: Option<QuestionRenderer>,
    subagent_renderer: Option<SubagentRenderer>,
    question_focus: Option<FocusHandle>,
    question_input: Option<Entity<TextInput>>,
    /// The waiting question's field has an answer to send; the chat decides (a click on a
    /// single-choice option sends at once, so its pick alone never needs Send).
    question_can_answer: bool,
    /// The search field of a runtime list. Its text filters the list.
    search: Entity<TextInput>,
    state: ComposerState,
    menu: Option<Menu>,
    /// The row a runtime list highlights: the chosen one as it opens, or the one under the
    /// pointer.
    highlighted: usize,
    /// The keyboard is in the Model panel's effort column, on this level.
    effort_focus: bool,
    effort_highlight: usize,
    /// The open pill's "Provider/" sliding in, and how far it is.
    provider_reveal: crate::motion::Transition,
    provider_mix: f32,
    /// Where the pill's two halves were last painted. A press on them lands on an open panel's
    /// backdrop, which switches or closes the panel from these.
    agent_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    model_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The "+" button's press: a hold opens Saved files, and it sinks while held.
    add: attach::AddPress,
    model_provider: Option<String>,
    runtime_scroll: gpui::ScrollHandle,
    project_scroll: gpui::ScrollHandle,
    favorite_models: Option<favorites::Models>,
    favorite_task: Option<gpui::Task<()>>,
    favorite_toggles: VecDeque<String>,
    favorite_load_error: bool,
    /// Set when a menu closes from the keyboard, so the text gets focus back on render.
    focus_input: bool,
    attachment_height: crate::motion::Transition,
    visible_attachments: Vec<attachments::Chip>,
    /// How far the toolbar gives way when its row is too narrow, as the mock's: the agent and
    /// the effort go first, then the place pill, and only then does the model's name shorten.
    toolbar_squeeze: Rc<Cell<Squeeze>>,
    popup_anchor: Rc<Cell<Pixels>>,
    /// Where the project | access pill was last painted: the room for the menu above it.
    place_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    dictation: DictationView,
    /// Ticks the listening row's time.
    dictation_clock: Option<gpui::Task<()>>,
    quote_note: Option<(String, Entity<TextInput>)>,
    /// Only the agent | model | effort pill, as a Settings field (a bot's "Runs with").
    field: bool,
    /// A field picker without the Agent row, as an agent's own Model row.
    agentless: bool,
    /// A field picker inside a dialog, which is already a deferred layer GPUI can't defer again
    /// ("cannot call defer_draw during deferred drawing"): its lists open in place under the pill.
    in_dialog: bool,
    /// The open menu's pop, and the menu still drawn while it leaves.
    menu_presence: crate::motion::Presence,
    shown_menu: Option<Menu>,
    menu_progress: f32,
    /// The send button's icon morph between the call waveform and the up arrow; `call_mix` is
    /// how far it is toward the waveform (1 = the waveform).
    send_morph: send_morph::Morph,
    call_mix: f32,
    /// The placeholder the field shows now, so it is set only when it changes.
    placeholder: String,
    /// The background-work panel the box turns into (Down on the last line), and the morph.
    background: background::Morph,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ComposerEvent> for Composer {}

impl Composer {
    pub fn new(cx: &mut Context<Self>) -> Self {
        // The editor box is 200 px at most, with 14 px of padding above the field and 4 px under it.
        let owner = cx.entity().downgrade();
        let input = cx.new(|cx| {
            TextInput::new(cx, PLACEHOLDER, true, false)
                .sends_on_enter()
                .on_file_paste(move |saved, cx| {
                    let _ = owner.update(cx, |composer, cx| {
                        if composer.menu.is_none() && composer.question_focus.is_none() {
                            cx.emit(ComposerEvent::PasteFiles(saved));
                        } else {
                            let entity = composer.input.clone();
                            cx.defer(move |cx| {
                                entity.update(cx, |input, cx| input.finish_file_paste(saved, cx));
                            });
                        }
                    });
                })
                .max_height(px(EDITOR_MAX - 18.))
        });
        let search = cx.new(|cx| TextInput::new(cx, "Search", false, false));
        let subscriptions = vec![
            cx.observe(&input, Self::input_changed),
            cx.subscribe(&input, |this, _, _: &input::CutWithoutSelection, cx| {
                if this.menu.is_none() && this.question_focus.is_none() {
                    cx.emit(ComposerEvent::ArmSubagents);
                }
            }),
            cx.subscribe(&input, |_, _, _: &input::DraftTooLarge, cx| {
                crate::toast::show(input::DRAFT_TOO_LARGE, cx);
            }),
            cx.subscribe(
                &input,
                |this: &mut Self, _input, event: &InputEvent, cx| match event {
                    InputEvent::Changed => cx.emit(ComposerEvent::Edited),
                    // A menu that is open owns Enter, so the draft is not sent behind it.
                    InputEvent::Submit => {
                        if this.menu.is_none()
                            && this.question_focus.is_none()
                            && !this.apply_mention_key(None, cx)
                        {
                            cx.emit(ComposerEvent::Submit);
                        }
                    }
                    InputEvent::Up | InputEvent::Down => {
                        let older = *event == InputEvent::Up;
                        if this.menu.is_none() && !this.apply_mention_key(Some(older), cx) {
                            cx.emit(ComposerEvent::RecallPrompt { older });
                        }
                    }
                },
            ),
            cx.subscribe(
                &search,
                |this: &mut Self, _search, event: &InputEvent, cx| match event {
                    InputEvent::Changed => {
                        this.reset_highlight();
                        cx.notify();
                    }
                    InputEvent::Submit => this.submit_search(cx),
                    InputEvent::Up => this.move_highlight(-1, cx),
                    InputEvent::Down => this.move_highlight(1, cx),
                },
            ),
        ];
        Self {
            input,
            mentions: mentions::Mentions::default(),
            question_renderer: None,
            subagent_renderer: None,
            question_focus: None,
            question_input: None,
            question_can_answer: false,
            search,
            state: ComposerState::default(),
            menu: None,
            menu_presence: crate::motion::Presence::new(false),
            shown_menu: None,
            menu_progress: 0.,
            send_morph: send_morph::Morph::new(false),
            call_mix: 1.,
            placeholder: PLACEHOLDER.to_owned(),
            highlighted: 0,
            effort_focus: false,
            effort_highlight: 0,
            provider_reveal: crate::motion::Transition::new(0., crate::motion::SLOW),
            provider_mix: 0.,
            agent_bounds: Rc::new(Cell::new(None)),
            model_bounds: Rc::new(Cell::new(None)),
            add: attach::AddPress::new(),
            model_provider: None,
            runtime_scroll: gpui::ScrollHandle::new(),
            project_scroll: gpui::ScrollHandle::new(),
            favorite_models: None,
            favorite_task: None,
            favorite_toggles: VecDeque::new(),
            favorite_load_error: false,
            focus_input: false,
            attachment_height: crate::motion::Transition::new(0., crate::motion::SLOW),
            visible_attachments: Vec::new(),
            toolbar_squeeze: Rc::new(Cell::new(Squeeze::default())),
            popup_anchor: Rc::new(Cell::new(px(0.))),
            place_bounds: Rc::new(Cell::new(None)),
            dictation: DictationView::Off,
            dictation_clock: None,
            quote_note: None,
            field: false,
            agentless: false,
            in_dialog: false,
            background: background::Morph::default(),
            _subscriptions: subscriptions,
        }
    }

    /// The composer's runtime picker on its own, for a Settings row: the same pill and lists,
    /// opening below the pill. The page sets its state and reads the Agent, Model and Effort
    /// events.
    pub(crate) fn field(cx: &mut Context<Self>) -> Self {
        Self {
            field: true,
            ..Self::new(cx)
        }
    }

    /// The field picker for a dialog: its lists open in place, under the pill.
    pub(crate) fn dialog_field(cx: &mut Context<Self>) -> Self {
        Self {
            in_dialog: true,
            ..Self::field(cx)
        }
    }

    /// The same field picker with only Model and Effort, for a page that picks no agent.
    pub(crate) fn model_field(cx: &mut Context<Self>) -> Self {
        Self {
            agentless: true,
            ..Self::field(cx)
        }
    }

    fn input_changed(&mut self, input: Entity<TextInput>, cx: &mut Context<Self>) {
        if self
            .quote_note
            .as_ref()
            .is_some_and(|(token, _)| !input.read(cx).has_chip(token))
        {
            self.quote_note = None;
            self.focus_input = true;
        }
        self.update_mentions(cx);
    }

    pub(crate) fn set_mention_connection(
        &mut self,
        connection: kanto_client::native::NativeConnection,
    ) {
        self.mentions.connection = Some(connection);
    }

    pub(crate) fn set_question_renderer(&mut self, render: QuestionRenderer) {
        self.question_renderer = Some(render);
    }

    pub(crate) fn set_question_slot(
        &mut self,
        slot: Option<(FocusHandle, Option<Entity<TextInput>>, bool)>,
        cx: &mut Context<Self>,
    ) {
        let (target, input, can_answer) = slot
            .map_or((None, None, false), |(focus, input, can_answer)| {
                (Some(focus), input, can_answer)
            });
        self.question_input = input;
        self.question_can_answer = can_answer;
        if self.question_focus != target {
            if self.question_focus.is_none() {
                self.menu = None;
            }
            self.question_focus = target;
            self.focus_input = true;
        }
        cx.notify();
    }

    pub(crate) fn request_focus(&mut self, cx: &mut Context<Self>) {
        self.focus_input = true;
        cx.notify();
    }

    pub fn text(&self, cx: &App) -> String {
        self.input.read(cx).expanded_text()
    }

    pub(crate) fn finish_file_paste(&self, saved: input::PasteText, cx: &mut Context<Self>) {
        self.input
            .update(cx, |input, cx| input.finish_file_paste(saved, cx));
    }

    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.quote_note.take().is_some() {
            self.focus_input = true;
            cx.notify();
        }
        self.input.update(cx, |input, cx| input.set_text(text, cx));
    }

    pub(crate) fn recall_prompt<'a>(
        &self,
        older: bool,
        prompts: impl Iterator<Item = &'a str>,
        cx: &mut Context<Self>,
    ) {
        self.input
            .update(cx, |input, cx| input.recall_prompt(older, prompts, cx));
    }

    pub fn set_state(&mut self, state: ComposerState, cx: &mut Context<Self>) {
        let placeholder = state
            .write_to
            .as_ref()
            .map_or_else(|| PLACEHOLDER.to_owned(), |name| format!("Message {name}"));
        if placeholder != self.placeholder {
            self.placeholder = placeholder.clone();
            self.input
                .update(cx, |input, cx| input.set_placeholder(placeholder, cx));
        }
        if state.messenger && matches!(self.menu, Some(Menu::Project | Menu::Runtime(_))) {
            self.menu = None;
        }
        self.state = state;
        self.update_mentions(cx);
    }

    /// Steps the open menu's pop. A menu that closes stays drawn while it leaves; a different
    /// menu opening pops in from the start.
    fn step_menu_motion(&mut self, theme: Theme, window: &mut Window) {
        let same =
            |a: Menu, b: Menu| a == b || matches!((a, b), (Menu::Runtime(_), Menu::Runtime(_)));
        if let Some(menu) = self.menu {
            if self.shown_menu.is_some_and(|shown| !same(shown, menu)) {
                self.menu_presence = crate::motion::Presence::new(false);
            }
            self.shown_menu = Some(menu);
        }
        match self
            .menu_presence
            .draw(self.menu.is_some(), theme.motion, window)
        {
            Some(progress) => self.menu_progress = progress,
            None => {
                self.shown_menu = None;
                self.menu_progress = 0.;
            }
        }
    }

    /// The menu that is drawn: the open one, or the one leaving.
    fn shown_menu(&self) -> Option<Menu> {
        self.menu.or(self.shown_menu)
    }

    /// Where `menu` is in its pop, while it is drawn.
    fn menu_motion(
        &self,
        is: impl Fn(Menu) -> bool,
        y: f32,
    ) -> Option<crate::dropdown::MenuMotion> {
        self.shown_menu()
            .filter(|menu| is(*menu))
            .map(|_| crate::dropdown::MenuMotion {
                progress: self.menu_progress,
                y,
                leaving: self.menu.is_none(),
            })
    }

    pub(crate) fn set_subagent_renderer(&mut self, renderer: SubagentRenderer) {
        self.subagent_renderer = Some(renderer);
    }

    pub(crate) fn editing(&self, window: &Window, cx: &gpui::App) -> bool {
        self.input.read(cx).focus_handle(cx).is_focused(window)
            || self.search.read(cx).focus_handle(cx).is_focused(window)
            || self
                .quote_note
                .as_ref()
                .is_some_and(|(_, field)| field.read(cx).focus_handle(cx).is_focused(window))
            || self
                .question_focus
                .as_ref()
                .is_some_and(|focus| focus.is_focused(window))
            || self
                .question_input
                .as_ref()
                .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window))
            || self
                .background_focus(cx)
                .is_some_and(|panel| panel.contains_focused(window, cx))
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        // A field has no text to return to; a closed list leaves focus with the page.
        if self.field {
            if self.search.read(cx).focus_handle(cx).is_focused(window) {
                window.blur();
            }
            return;
        }
        // The open background-work panel stands in for the draft.
        if let Some(panel) = self.background_focus(cx) {
            window.focus(&panel);
            return;
        }
        let target = self
            .question_focus
            .clone()
            .or_else(|| {
                self.quote_note
                    .as_ref()
                    .map(|(_, field)| field.read(cx).focus_handle(cx))
            })
            .unwrap_or_else(|| self.input.read(cx).focus_handle(cx));
        window.focus(&target);
    }

    /// Opens a runtime panel from a shortcut: Agent, Model, or the Model panel with the keyboard
    /// in its effort column.
    pub fn choose_category(
        &mut self,
        category: Category,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_panel(category, window, cx);
    }

    fn toggle(&mut self, menu: Menu, cx: &mut Context<Self>) {
        self.menu = if self.menu == Some(menu) {
            None
        } else {
            Some(menu)
        };
        cx.notify();
    }

    /// Close the open menu and give the text its focus back.
    /// Closes the open menu, if any. A menu does not outlive the view it was opened in.
    pub fn dismiss_menu(&mut self, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            cx.notify();
        }
    }

    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.focus(window, cx);
        cx.notify();
    }

    fn reload_favorites(&mut self, cx: &mut Context<Self>) {
        if self.favorite_task.is_some() {
            return;
        }
        self.favorite_load_error = false;
        let load = cx.background_executor().spawn(async { favorites::load() });
        self.favorite_task = Some(cx.spawn(async move |this, cx| {
            let result = load.await;
            this.update(cx, |this, cx| {
                this.favorite_task = None;
                // An unreadable file isn't an empty set; keep the last successful read.
                match result {
                    Ok(models) => this.favorite_models = Some(models),
                    Err(_) => this.favorite_load_error = true,
                }
                this.save_next_favorite(cx);
                cx.notify();
            })
            .ok();
        }));
    }

    fn save_next_favorite(&mut self, cx: &mut Context<Self>) {
        if self.favorite_task.is_some() {
            return;
        }
        let Some(key) = self.favorite_toggles.pop_front() else {
            return;
        };
        let save = cx
            .background_executor()
            .spawn(async move { favorites::toggle(&key) });
        self.favorite_task = Some(cx.spawn(async move |this, cx| {
            let result = save.await;
            this.update(cx, |this, cx| {
                this.favorite_task = None;
                this.on_favorite_saved(result, cx);
                this.save_next_favorite(cx);
                cx.notify();
            })
            .ok();
        }));
    }

    fn on_favorite_saved(&mut self, result: Result<favorites::Saved, &'static str>, cx: &mut App) {
        match result {
            Ok(saved) => {
                self.favorite_models = Some(saved.models);
                self.favorite_load_error = false;
                if let Some(warning) = saved.warning {
                    crate::toast::show(warning, cx);
                }
            }
            Err(message) => crate::toast::show(message, cx),
        }
    }

    /// Escape closes the topmost menu only. The run keeps going.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Menu::Runtime(panel)) = self.menu {
            if self.runtime_key(panel, event, window, cx) {
                cx.stop_propagation();
                return;
            }
        }
        if event.keystroke.key == "escape" && self.escape(window, cx) {
            cx.stop_propagation();
        }
    }

    /// A runtime panel's keys, as the mock's: Ctrl+1..9 (⌘ on macOS) picks a row, Ctrl+D stars
    /// the highlighted model, and Tab walks the provider groups.
    fn runtime_key(
        &mut self,
        panel: Category,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if modifiers.secondary() && !modifiers.shift && !modifiers.alt {
            if panel == Category::Model && keystroke.key == "d" && !self.effort_focus {
                if let Some(choice) = self
                    .visible_choices(Category::Model, cx)
                    .get(self.highlighted)
                {
                    self.favorite_toggles.push_back(choice.key());
                    self.save_next_favorite(cx);
                    return true;
                }
            }
            if let Ok(number @ 1..=9) = keystroke.key.parse::<usize>() {
                if let Some(event) = self
                    .visible_choices(panel, cx)
                    .get(number - 1)
                    .and_then(|choice| choice.event(panel))
                {
                    self.choose_runtime(event, window, cx);
                    return true;
                }
            }
            return false;
        }
        if panel == Category::Model && keystroke.key == "tab" && !modifiers.control {
            let groups = self.model_groups();
            let current = groups
                .iter()
                .position(|group| Some(group) == self.model_provider.as_ref());
            let last = groups.len() - 1;
            let next = if modifiers.shift {
                current.map_or(last, |index| (index + last) % groups.len())
            } else {
                current.map_or(0, |index| (index + 1) % groups.len())
            };
            self.pick_group(groups[next].clone(), cx);
            return true;
        }
        false
    }

    /// Left and Right in the Model panel's empty search, before the field moves its caret: Right
    /// goes to the effort column (or the next provider), Left comes back from it (or goes to the
    /// previous provider).
    fn runtime_arrow(&mut self, right: bool, cx: &mut Context<Self>) -> bool {
        if self.menu != Some(Menu::Runtime(Category::Model))
            || !self.search.read(cx).text().trim().is_empty()
        {
            return false;
        }
        if self.effort_focus {
            if !right {
                self.effort_focus = false;
                cx.notify();
            }
            return true;
        }
        if right && !self.effort_choices().is_empty() {
            self.effort_focus = true;
            self.effort_highlight = self.chosen_effort();
            cx.notify();
            return true;
        }
        let groups = self.model_groups();
        let current = groups
            .iter()
            .position(|group| Some(group) == self.model_provider.as_ref());
        let next = match (current, right) {
            (Some(index), true) => index + 1,
            (Some(index), false) => match index.checked_sub(1) {
                Some(index) => index,
                None => return false,
            },
            (None, _) => 0,
        };
        let Some(group) = groups.get(next) else {
            return false;
        };
        self.pick_group(group.clone(), cx);
        true
    }

    fn capture_left(&mut self, _: &input::MoveLeft, _: &mut Window, cx: &mut Context<Self>) {
        if self.runtime_arrow(false, cx) {
            cx.stop_propagation();
        }
    }

    fn capture_right(&mut self, _: &input::MoveRight, _: &mut Window, cx: &mut Context<Self>) {
        if self.runtime_arrow(true, cx) {
            cx.stop_propagation();
        }
    }

    pub(crate) fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.menu.is_none() {
            if self.question_focus.is_none()
                && self.input.read(cx).focus_handle(cx).is_focused(window)
            {
                if self
                    .input
                    .update(cx, |input, cx| input.close_paste_peek(cx))
                {
                    return true;
                }
                if self.mentions_visible(cx) {
                    return self.input.update(cx, |input, cx| input.dismiss_mention(cx));
                }
            }
            return false;
        }
        self.close_menu(window, cx);
        true
    }

    /// The pill's halves: open that panel, or close it when it is already open.
    fn toggle_panel(&mut self, panel: Category, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu == Some(Menu::Runtime(panel)) {
            self.close_menu(window, cx);
        } else {
            self.open_panel(panel, window, cx);
        }
    }

    /// Opens the Agent or Model panel with the search cleared and focused and the current choice
    /// highlighted; Effort opens the Model panel with the keyboard in its effort column.
    fn open_panel(&mut self, category: Category, window: &mut Window, cx: &mut Context<Self>) {
        let panel = category.panel();
        if self.menu != Some(Menu::Runtime(panel)) {
            self.menu = Some(Menu::Runtime(panel));
            if panel == Category::Model {
                self.reload_favorites(cx);
                self.model_provider = Some(self.opening_group());
            }
            self.search.update(cx, |search, cx| {
                search.set_text("", cx);
                search.set_placeholder(category.placeholder(), cx);
            });
            self.reset_highlight();
            self.highlighted = self.chosen_row(panel, cx);
            self.runtime_scroll.scroll_to_item(self.highlighted);
        }
        self.effort_focus = category == Category::Effort && !self.effort_choices().is_empty();
        self.effort_highlight = self.chosen_effort();
        window.focus(&self.search.read(cx).focus_handle(cx));
        cx.emit(ComposerEvent::CategoryOpened(category));
        cx.notify();
    }

    fn reset_highlight(&mut self) {
        self.highlighted = 0;
        let scroll = match self.menu {
            Some(Menu::Project) => &mut self.project_scroll,
            Some(Menu::Runtime(_)) => &mut self.runtime_scroll,
            _ => return,
        };
        *scroll = gpui::ScrollHandle::new();
    }

    fn highlight(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.highlighted != index {
            self.highlighted = index;
            cx.notify();
        }
    }

    /// Pick a row of a runtime list. The search field has Enter for the highlighted row.
    fn choose_runtime(
        &mut self,
        event: ComposerEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.emit(event);
        self.close_menu(window, cx);
    }

    /// Pick a speed in the Model panel's foot. The panel stays open.
    fn choose_speed(&mut self, speed: SpeedVariant, cx: &mut Context<Self>) {
        self.state.speed = speed;
        cx.emit(ComposerEvent::Speed(speed));
        cx.notify();
    }

    /// Up and Down move the highlight through the visible rows of an open list.
    fn move_highlight(&mut self, step: isize, cx: &mut Context<Self>) {
        let (count, scroll) = match self.menu {
            // The projects, then Add project…, which sits below the list.
            Some(Menu::Project) => {
                let count = self.project_choices(cx).len();
                let next = self.highlighted.saturating_add_signed(step).min(count);
                if next < count {
                    self.project_scroll.scroll_to_item(next);
                }
                self.highlight(next, cx);
                return;
            }
            Some(Menu::Runtime(_)) if self.effort_focus => {
                let count = self.effort_choices().len();
                if count != 0 {
                    self.effort_highlight = self
                        .effort_highlight
                        .saturating_add_signed(step)
                        .min(count - 1);
                    cx.notify();
                }
                return;
            }
            Some(Menu::Runtime(panel)) => {
                (self.visible_choices(panel, cx).len(), &self.runtime_scroll)
            }
            _ => return,
        };
        if count != 0 {
            let next = self.highlighted.saturating_add_signed(step).min(count - 1);
            scroll.scroll_to_item(next);
            self.highlighted = next;
            cx.notify();
        }
    }

    fn submit_search(&mut self, cx: &mut Context<Self>) {
        if self.menu == Some(Menu::Project) {
            self.submit_project(cx);
            return;
        }
        let Some(Menu::Runtime(panel)) = self.menu else {
            return;
        };
        let event = if self.effort_focus {
            self.effort_choices()
                .get(self.effort_highlight)
                .map(|effort| ComposerEvent::Effort(effort.id.clone()))
        } else {
            self.visible_choices(panel, cx)
                .into_iter()
                .nth(self.highlighted)
                .and_then(|choice| choice.event(panel))
        };
        let Some(event) = event else {
            return;
        };
        cx.emit(event);
        self.dismiss_menu(cx);
        self.request_focus(cx);
    }

    /// The web's can_send: text or files, and a chat that can run.
    pub(crate) fn can_send(&self, cx: &App) -> bool {
        if self.question_focus.is_some() || self.state.archived {
            return false;
        }
        let text = self.text(cx);
        if let Some(command) = kanto_frontend_shared::commands::goal::parse(&text) {
            return self.state.goal_enabled
                && !self.state.busy
                && command.has_required_model(self.state.runtime.model.is_some());
        }
        self.state.enabled && (!text.trim().is_empty() || !self.state.attachments.is_empty())
    }

    /// The question's own field has an answer the card's clicks don't send: Send answers it.
    pub(crate) fn answering(&self) -> bool {
        self.question_focus.is_some() && self.question_can_answer
    }

    /// The mic beside send, except in a Settings field and while a question waits (the mock's
    /// composer shows Send or Stop alone then).
    fn shows_mic(&self) -> bool {
        !self.field && self.question_focus.is_none()
    }

    /// The mock's `callReady`: nothing typed, no files and no run or question, so the send
    /// button starts a call instead.
    pub(crate) fn call_ready(&self, cx: &App) -> bool {
        !self.field
            && !self.state.archived
            && self.question_focus.is_none()
            && !self.state.busy
            && self.state.attachments.is_empty()
            && self.text(cx).trim().is_empty()
    }

    /// Send, call or stop; there is no Answer button. While a question waits, Send answers it once
    /// its field has an answer (`answering`), and otherwise the run's Stop shows. With nothing
    /// typed the button is the call button: the waveform and the up arrow morph into each other in
    /// place (`send_morph`), so the button never moves or resizes. Stop swaps in at once.
    fn action_button(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let answering = self.answering();
        let busy = self.state.busy && !self.state.channel && !answering;
        let live = answering || busy || self.can_send(cx) || self.call_ready(cx);
        let call = self.call_mix;
        let (fill, ink) = if live {
            (theme.primary, theme.on_primary)
        } else {
            (theme.raised, theme.muted)
        };
        crate::motion::feedback(
            div()
                .id(if busy {
                    "composer-stop"
                } else {
                    "composer-send"
                })
                .debug_selector(move || {
                    if busy {
                        "composer-stop".into()
                    } else if call >= 0.5 && !answering {
                        "composer-call".into()
                    } else {
                        "composer-send".into()
                    }
                }),
            fill,
            fill,
            fill,
            theme.motion,
        )
        .face(if live && !busy { 0.94 } else { 1. }, move |fill, scale| {
            let glyph = if busy {
                // The mock's stop square: 14 of 24 units on a 20px box, 3-unit corners.
                div()
                    .w(px(STOP_SQUARE * scale))
                    .h(px(STOP_SQUARE * scale))
                    .rounded(px(2.5 * scale))
                    .bg(ink)
                    .into_any_element()
            } else {
                send_morph::icon(1. - call, ink, send_morph::SIZE * scale).into_any_element()
            };
            div()
                .w(px(SEND * scale))
                .h(px(SEND * scale))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(fill)
                .child(glyph)
                .into_any_element()
        })
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(SEND))
        .h(px(SEND))
        .rounded_full()
        .bg(fill)
        .text_color(ink)
        .when(live && (answering || !self.state.stopping), |button| {
            button
                .focus_outline(theme.secondary)
                .focus_outline_style(1.5, 1., SEND / 2.)
                .cursor_pointer()
                .hover(|style| style.opacity(0.85))
        })
        .when(!live || (busy && self.state.stopping), |button| {
            button.cursor_default()
        })
        .tooltip(move |_, cx| {
            let label = if busy {
                "Stop generating"
            } else if call >= 0.5 && !answering {
                "Start a call"
            } else {
                "Send message"
            };
            cx.new(|_| crate::chat::transcript::CopyTooltip(label))
                .into()
        })
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            if this.answering() {
                cx.emit(ComposerEvent::AnswerQuestion);
            } else if this.state.busy && !this.state.channel {
                if !this.state.stopping {
                    cx.emit(ComposerEvent::Stop);
                }
            } else if this.call_ready(cx) {
                cx.emit(ComposerEvent::Call);
            } else if this.can_send(cx) {
                cx.emit(ComposerEvent::Submit);
            }
        }))
        .into_any_element()
    }

    /// The mock's `composer-mic`: a 34px round, transparent button left of send in the
    /// secondary colour, with the hover background, selected while recording. It starts
    /// dictation and, pressed again, stops and drops the clip. Off when this machine may not
    /// dictate.
    fn mic_button(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let recording = matches!(
            self.dictation,
            DictationView::Listening(_) | DictationView::Writing
        );
        let off = self.dictation == DictationView::Off;
        let (rest, hover) = if recording {
            (theme.selected, theme.selected)
        } else if off {
            (gpui::transparent_black(), gpui::transparent_black())
        } else {
            (gpui::transparent_black(), theme.hover)
        };
        let (ink, ink_hover) = if recording {
            (theme.text, theme.text)
        } else if off {
            (theme.muted, theme.muted)
        } else {
            (theme.secondary, theme.text)
        };
        let label = if recording {
            "Stop dictation"
        } else {
            "Dictate"
        };
        crate::motion::feedback(
            div()
                .id("composer-mic")
                .debug_selector(|| "composer-mic".into()),
            rest,
            hover,
            hover,
            theme.motion,
        )
        .timing(crate::motion::HOVER, crate::motion::ease)
        .focus_outline(theme.secondary)
        .focus_outline_style(1.5, 1., SEND / 2.)
        .colored_child(ink, ink_hover, ink_hover, move |ink| {
            icons::icon(icons::KIT_MIC, px(18.), ink).into_any_element()
        })
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(SEND))
        .h(px(SEND))
        .mr(px(MIC_GAP))
        .rounded_full()
        .when(!off, |mic| {
            mic.cursor_pointer()
                .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(ComposerEvent::Dictate)))
        })
        .tooltip(move |_, cx| {
            cx.new(|_| crate::chat::transcript::CopyTooltip(label))
                .into()
        })
        .into_any_element()
    }

    pub fn set_dictation(&mut self, view: DictationView, cx: &mut Context<Self>) {
        if self.dictation == view {
            return;
        }
        self.dictation = view;
        self.dictation_clock = matches!(view, DictationView::Listening(_)).then(|| {
            cx.spawn(async move |this, cx| loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(250))
                    .await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            })
        });
        cx.notify();
    }

    /// The mock's listening row over the field: a pulsing red dot, "Listening", the level bars,
    /// the time, cancel and Done; then a spinner and "Writing it down…".
    fn dictation_row(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .min_h(px(32.))
            .mb(px(6.))
            .pl(px(10.))
            .pr(px(4.))
            .py(px(2.))
            .rounded(px(8.))
            .bg(theme.raised)
            .text_color(theme.secondary)
            .text_size(px(12.))
            .line_height(px(16.));
        let row = match self.dictation {
            DictationView::Listening(since) => {
                let dot = div()
                    .size(px(8.))
                    .flex_none()
                    .rounded_full()
                    .bg(theme.danger);
                let dot = if theme.motion {
                    dot.with_animation(
                        "dictation-dot",
                        gpui::Animation::new(std::time::Duration::from_millis(1200)).repeat(),
                        |dot, t| dot.opacity(1. - 0.65 * (1. - (2. * t - 1.).abs())),
                    )
                    .into_any_element()
                } else {
                    dot.into_any_element()
                };
                let mut level = div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .items_center()
                    .gap(px(2.))
                    .h(px(14.));
                for (index, delay) in [0., 0.6, 0.25, 0.75, 0.4].into_iter().enumerate() {
                    let bar = div().w(px(2.)).rounded(px(1.)).bg(theme.secondary);
                    level = level.child(if theme.motion {
                        bar.with_animation(
                            ("dictation-level", index),
                            gpui::Animation::new(std::time::Duration::from_millis(900)).repeat(),
                            move |bar, t| {
                                let phase = (t + delay) % 1.;
                                let lift = 1. - (2. * phase - 1.).abs();
                                bar.h(px(14. * (0.3 + 0.7 * lift)))
                            },
                        )
                        .into_any_element()
                    } else {
                        bar.h(px(14. * 0.6)).into_any_element()
                    });
                }
                row.child(dot)
                    .child(div().text_color(theme.text).child("Listening"))
                    .child(level)
                    .child(
                        div()
                            .flex_1()
                            .text_color(theme.muted)
                            .child(crate::recorder::clock(since.elapsed())),
                    )
                    .child(
                        div()
                            .id("dictation-cancel")
                            .size(px(26.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(theme.hover))
                            .tooltip(|_, cx| {
                                cx.new(|_| crate::chat::transcript::CopyTooltip("Cancel"))
                                    .into()
                            })
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.focus(window, cx);
                                cx.emit(ComposerEvent::DictationCancel);
                            }))
                            .child(icons::icon(icons::KIT_X, px(14.), theme.muted)),
                    )
                    .child(
                        div()
                            .id("dictation-done")
                            .h(px(26.))
                            .px(px(10.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .rounded(px(6.))
                            .bg(theme.text)
                            .text_color(theme.bg)
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.focus(window, cx);
                                cx.emit(ComposerEvent::DictationDone);
                            }))
                            .child("Done"),
                    )
            }
            DictationView::Writing => row
                .child(crate::motion::spinner(
                    "dictation-writing",
                    theme.secondary,
                    theme.motion,
                ))
                .child(div().text_color(theme.text).child("Writing it down…")),
            DictationView::Off | DictationView::Ready => return None,
        };
        Some(crate::motion::pop(
            "dictation-row",
            crate::motion::POP_RISE,
            row,
        ))
    }

    /// The text field: 34px at least, 200px at most, 15px text on 24px lines.
    fn editor(&self, theme: Theme, input: Entity<TextInput>) -> impl IntoElement {
        div()
            .flex()
            .w_full()
            .min_h(px(34.))
            .max_h(px(EDITOR_MAX))
            .py(px(4.))
            .px(px(2.))
            .overflow_hidden()
            .text_size(px(15.))
            .line_height(px(24.))
            .text_color(theme.text)
            .child(div().flex_1().min_w(px(0.)).child(input))
    }

    /// One row: +, the place pill, the runtime pill and the ring, the mic and the action. It gives
    /// way as `Squeeze` says, measured on the composer's own width, so nothing overlaps.
    fn toolbar(&self, theme: Theme, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let squeeze = self.toolbar_squeeze.get();
        let context = self.context_control(theme, cx);
        let has_context = context.is_some();
        let controls = div()
            .flex()
            .min_w_0()
            .items_center()
            .gap(px(2.))
            .mr(px(4.))
            .when(!self.state.messenger, |controls| {
                controls.child(
                    div()
                        .debug_selector(|| "composer-runtime".into())
                        .min_w_0()
                        .child(self.runtime_control(squeeze, theme, window, cx)),
                )
            })
            .children(context);
        let top = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .h(px(36.))
            .child(self.attach_control(theme, cx))
            .when(!self.state.messenger, |top| {
                top.child(self.place_control(squeeze, theme, window, cx))
            })
            // The spacer pushes the runtime pill right; its -4px margin takes back the row gap it
            // adds, so the pills sit 4px apart as in the mock.
            .child(div().flex_1().min_w_0().ml(px(-4.)))
            .child(controls)
            // The mock's .composer-actions: the mic's own 4px margin is the only space before Send.
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .when(self.shows_mic(), |actions| {
                        actions.child(self.mic_button(theme, cx))
                    })
                    .child(self.action_button(theme, cx)),
            );

        let mic_width = if self.shows_mic() { SEND + MIC_GAP } else { 0. };
        let level = access::pill_label(self.state.access);
        let project = project::project_label(self.state.project.as_deref()).to_owned();
        // Always the closed pill: opening a panel (the provider slides in) never hides the agent.
        let parts = self.pill_parts();
        let messenger = self.state.messenger;
        let cell = self.toolbar_squeeze.clone();
        let composer = cx.entity().downgrade();
        let measure = gpui::canvas(
            move |bounds, window, cx| {
                let measure_text = |label: &str| {
                    let run = TextRun {
                        len: label.len(),
                        font: window.text_style().font(),
                        color: theme.secondary,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    window
                        .text_system()
                        .shape_line(label.to_owned().into(), px(13.), &[run], None)
                        .width
                };
                let [agent, model, effort] = parts
                    .clone()
                    .map(|part| part.map(|label| measure_text(&label)));
                let separator = measure_text("|") + px(10.);
                // The pill: 10px in at each side, a 5px gap and a 12px chevron, then its parts
                // with a separator and two 5px gaps between each two.
                let pill = |labels: &[Option<Pixels>]| {
                    let mut width = px(20. + 5. + 12.);
                    for (index, label) in labels.iter().flatten().enumerate() {
                        width += *label + if index > 0 { separator } else { px(0.) };
                    }
                    width
                };
                // Each level's least runtime pill: everything, the model alone, the model down to
                // 72px of text, and the 14px icon.
                let model_only = pill(&[model]);
                let runtime = [
                    pill(&[agent, model, effort]),
                    model_only,
                    model_only,
                    pill(&[model.map(|model| model.min(px(MODEL_LEAST)))]),
                    pill(&[Some(px(14.))]),
                ];
                // The place pill with the row's 4px gap before it: the project (at most 160px)
                // | the access level, the project alone, then the 14px icon.
                let (bar, project) = (measure_text("|"), measure_text(&project));
                let with_access = place::place_width(project, Some((bar, measure_text(level))));
                let alone = place::place_width(project, None);
                let icon = place::place_width(px(14.), None);
                let place = [with_access, with_access, alone, icon, icon].map(|width| {
                    if messenger {
                        px(0.)
                    } else {
                        width + px(4.)
                    }
                });
                // +, two row gaps (the spacer's margin takes back its own), the actions (Send and
                // the mic with its 4px margin), the controls' 4px margin and the ring (its 32px and
                // the controls' 2px gap).
                let fixed = px(ADD_WIDTH + SEND + 2. * 4. + mic_width + 4.)
                    + px(if has_context { 34. } else { 0. });
                let next = Squeeze::fit((bounds.size.width - fixed).max(px(0.)), runtime, place);
                if cell.replace(next) != next {
                    let composer = composer.clone();
                    cx.defer(move |cx| {
                        let _ = composer.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();

        div()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .mt(px(8.))
            .mx(px(-6.))
            .text_size(px(13.))
            .text_color(theme.secondary)
            .child(measure)
            .child(top)
    }

    /// The card: a flat 26px rounded surface with a hairline. Its line brightens while the
    /// text, or a menu's search field, has the focus.
    fn card(
        &mut self,
        theme: Theme,
        border: gpui::Hsla,
        joined: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let input = if self.question_focus.is_some() {
            self.question_input.clone()
        } else {
            Some(self.input.clone())
        };
        let quote = if self.question_focus.is_none() {
            self.quote_details(theme, cx)
        } else {
            None
        };
        // The draft is drawn unless the box has turned into the background-work panel.
        let draft = self.shows_draft().then(|| {
            div()
                .flex()
                .flex_col()
                .child(self.attachment_strip(theme, window, cx))
                .children(self.dictation_row(theme, cx))
                .children(input.map(|input| self.editor(theme, input)))
                .children(quote)
                .child(self.toolbar(theme, window, cx))
                .into_any_element()
        });
        let body = self.surface_body(draft, theme, window, cx);
        div()
            .debug_selector(|| "composer-card".into())
            .flex()
            .flex_col()
            .min_h(px(96.))
            .pt(px(14.))
            .px(px(16.))
            .pb(px(10.))
            .rounded(px(26.))
            .border_1()
            .border_color(border)
            .bg(theme.content)
            .when(joined, |card| {
                card.border_t(px(0.)).rounded_tl(px(0.)).rounded_tr(px(0.))
            })
            .child(body)
    }
}

impl Composer {
    fn popup_space(&self) -> Pixels {
        (self.popup_anchor.get() - px(POPUP_GAP * 2.)).max(px(0.))
    }

    fn paste_peek(
        &self,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.menu.is_some()
            || self.question_focus.is_some()
            || !self.input.read(cx).focus_handle(cx).is_focused(window)
        {
            return None;
        }
        let (chip, body) = self.input.read(cx).peeked_paste()?;
        let label = chip.label();
        let body = body.to_owned();
        let kind = chip.kind.clone();
        let button = |label: &'static str, expand, cx: &mut Context<Self>| {
            crate::motion::feedback(
                div()
                    .id(label)
                    .flex()
                    .items_center()
                    .h(px(22.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover).text_color(theme.text))
                    .active(|style| style.bg(theme.hover).text_color(theme.text)),
                hsla(0., 0., 0., 0.),
                theme.hover,
                theme.hover,
                true,
            )
            .foreground(theme.secondary, theme.text, theme.text)
            .child(label)
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.input
                    .update(cx, |input, cx| input.apply_paste_peek(expand, cx));
                this.focus(window, cx);
            }))
        };
        let peek = crate::dropdown::surface(theme)
            .id("paste-peek")
            .absolute()
            .left_0()
            .right_0()
            .bottom(gpui::relative(1.))
            .mb(px(POPUP_GAP))
            .pb(px(6.))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.input.update(cx, |input, cx| {
                    input.close_paste_peek(cx);
                });
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(ROW))
                    .flex_none()
                    .gap(px(6.))
                    .pl(px(8.))
                    .pr(px(4.))
                    .text_size(px(TEXT_SMALL))
                    .child(
                        gpui::canvas(
                            |_, _, _| (),
                            move |bounds, _, window, cx| {
                                input::paint_chip_face(bounds, &kind, theme, window, cx);
                            },
                        )
                        .size(px(13.))
                        .flex_none(),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .child(button("Expand", true, cx))
                    .child(button("Remove", false, cx)),
            )
            .children((self.popup_space() > px(ROW + 32.)).then(|| {
                div()
                    .id("paste-peek-text")
                    .mt(px(2.))
                    .mx(px(4.))
                    .max_h((self.popup_space() - px(ROW + 15.)).min(px(180.)))
                    .py(px(8.))
                    .px(px(10.))
                    .overflow_y_scroll()
                    .rounded(px(4.))
                    .bg(theme.input)
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .font_family(theme.mono)
                    .text_color(theme.secondary)
                    .child(body)
            }));
        Some(gpui::deferred(peek).priority(2).into_any_element())
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        if std::mem::take(&mut self.focus_input) {
            self.focus(window, cx);
        }
        self.step_menu_motion(theme, window);
        // The model panel's "Provider/" slides in over 220ms and back out as it closes; the agent
        // panel leaves the pill as it is.
        let open = match self.menu {
            Some(Menu::Runtime(category)) => Some(category),
            _ => None,
        };
        let revealed = runtime::reveals_provider(open);
        self.provider_mix =
            self.provider_reveal
                .draw(if revealed { 1. } else { 0. }, theme.motion, window);
        self.add.step(theme.motion, window);
        let call = self.call_ready(cx);
        self.call_mix = 1. - self.send_morph.draw(!call, theme.motion, window);
        if self.field {
            return div()
                .debug_selector(|| "runtime-field".into())
                .flex_none()
                .on_key_down(cx.listener(Self::on_key_down))
                .capture_action(cx.listener(Self::capture_left))
                .capture_action(cx.listener(Self::capture_right))
                .child(self.runtime_control(Squeeze::default(), theme, window, cx));
        }
        let border = if self.question_focus.is_some() {
            theme.line
        } else if self.editing(window, cx) {
            theme.text.opacity(0.38)
        } else {
            theme.line_strong
        };
        let question = self
            .question_focus
            .as_ref()
            .and(self.question_renderer.as_ref())
            // The card ends 8px above the composer, with its own padding and border.
            .map(|render| {
                div()
                    .mx(px(22.))
                    .mb(px(8.))
                    .child(render(theme, window, cx))
            });
        let subagents = self
            .subagent_renderer
            .as_ref()
            .and_then(|render| render(theme, question.is_none().then_some(border), window, cx));
        let joined = subagents.as_ref().is_some_and(|(_, joined)| *joined);
        let card = self.card(theme, border, joined, window, cx);
        let text = self.text(cx);
        let drafted = !text.trim().is_empty() || !self.state.attachments.is_empty();
        let blocked = self
            .state
            .send_blocked
            .clone()
            .filter(|_| drafted && self.question_focus.is_none())
            .map(|reason| {
                div()
                    .debug_selector(|| "composer-blocked".into())
                    .mt(px(6.))
                    .mx(px(12.))
                    .text_size(px(TEXT_SMALL))
                    .line_height(px(16.))
                    .text_color(theme.muted)
                    .child(reason)
            });
        // A chat a bot started: where the bot works, quietly, under the card.
        let place = self
            .state
            .bot_place
            .clone()
            .filter(|line| !line.is_empty())
            .map(|line| {
                div()
                    .debug_selector(|| "composer-bot-place".into())
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .min_h(px(30.))
                    .mt(px(4.))
                    .px(px(10.))
                    .text_size(px(13.))
                    .text_color(theme.muted)
                    .child(icons::icon(icons::BRANCH, px(13.), theme.muted))
                    // The mock's line wraps rather than clipping a long project name.
                    .child(div().flex_1().min_w_0().child(line))
            });
        // A toast never covers the chat's composer: it learns where the card's top is.
        let keep_clear = gpui::canvas(
            |bounds, _, _| crate::toast::keep_clear_above(bounds.top()),
            |_, _, _, _| (),
        )
        .absolute()
        .inset_0();
        let popup = self
            .paste_peek(theme, window, cx)
            .or_else(|| self.mention_menu(theme, window, cx));
        let showing_popup = popup.is_some();
        let anchor = self.popup_anchor.clone();
        let composer = cx.entity().downgrade();
        let measure = gpui::canvas(
            move |bounds, _, cx| {
                if anchor.replace(bounds.origin.y) != bounds.origin.y && showing_popup {
                    let composer = composer.clone();
                    cx.defer(move |cx| {
                        let _ = composer.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, _, _, _| (),
        )
        .absolute()
        .inset_0();
        // The composer fills the column it sits in. Left to size itself, it would shrink to
        // its content, and its text field has no content width of its own.
        div()
            .debug_selector(|| "composer".into())
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .capture_key_down(cx.listener(Self::mention_key))
            .on_key_down(cx.listener(Self::on_key_down))
            .capture_action(cx.listener(Self::background_down))
            .capture_action(cx.listener(Self::capture_left))
            .capture_action(cx.listener(Self::capture_right))
            .children(subagents.map(|(element, _)| element))
            .children(question)
            .child(
                div()
                    .relative()
                    .child(card)
                    .child(measure)
                    .child(keep_clear)
                    .children(popup),
            )
            // The mock's order under the card: why Send is off, then where a bot works. Nothing
            // else sits under it (the drafts recovery opens from the search palette).
            .children(blocked)
            .children(place)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{size, TestAppContext};

    #[gpui::test]
    fn failed_favorite_save_keeps_the_set_and_says_so_in_the_toast(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::toast::install(cx);
        });
        let composer = cx.new(Composer::new);
        composer.update(cx, |composer, cx| {
            composer.menu = Some(Menu::Runtime(Category::Model));
            composer.favorite_models = Some(["a/model".to_owned()].into());
            for _ in 0..2 {
                composer.on_favorite_saved(Err("Couldn't save the favorite."), cx);
            }
            assert_eq!(
                composer.favorite_models,
                Some(["a/model".to_owned()].into())
            );
            assert_eq!(
                crate::toast::shown(cx).as_deref(),
                Some("Couldn't save the favorite.")
            );
            crate::toast::dismiss(cx);
            composer.on_favorite_saved(
                Ok(favorites::Saved {
                    models: ["a/model".to_owned(), "b/model".to_owned()].into(),
                    warning: None,
                }),
                cx,
            );
            assert_eq!(
                composer.favorite_models,
                Some(["a/model".to_owned(), "b/model".to_owned()].into())
            );
            assert!(crate::toast::shown(cx).is_none());
        });
    }

    #[gpui::test]
    fn opening_a_quote_keeps_composer_focus_on_its_note(cx: &mut TestAppContext) {
        use kanto_frontend_shared::conversations::chips::ChipKind;

        let (composer, cx) = cx.add_window_view(|_, cx| Composer::new(cx));
        composer.update_in(cx, |composer, window, cx| {
            composer.insert_selection(
                ChipKind::Quote {
                    text: "First line".into(),
                    note: String::new(),
                },
                window,
                cx,
            );
        });
        cx.run_until_parked();
        composer.update_in(cx, |composer, window, cx| {
            let (_, field) = composer.quote_note.as_ref().unwrap();
            assert!(field.read(cx).focus_handle(cx).is_focused(window));
            assert!(composer.editing(window, cx));
            field.update(cx, |_, cx| cx.emit(InputEvent::Submit));
        });
        cx.run_until_parked();
        composer.update_in(cx, |composer, window, cx| {
            assert!(composer.quote_note.is_none());
            assert!(composer.input.read(cx).focus_handle(cx).is_focused(window));
            assert!(composer.text(cx).contains("First line"));
        });
    }

    #[gpui::test]
    fn why_send_is_off_shows_only_under_a_draft(cx: &mut TestAppContext) {
        let (composer, cx) = cx.add_window_view(|_, cx| Composer::new(cx));
        composer.update(cx, |composer, cx| {
            composer.set_state(
                ComposerState {
                    send_blocked: Some("Pick a model to send".into()),
                    ..Default::default()
                },
                cx,
            )
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("composer-blocked").is_none());
        composer.update(cx, |composer, cx| composer.set_text("Draft", cx));
        cx.run_until_parked();
        let card = cx.debug_bounds("composer-card").expect("the card is drawn");
        let blocked = cx
            .debug_bounds("composer-blocked")
            .expect("the reason shows under a draft");
        // Right under the card, as the mock's line.
        assert_eq!(blocked.top(), card.bottom() + px(6.));
    }

    #[gpui::test]
    fn a_busy_channel_keeps_send_and_hides_the_model_and_access_pickers(cx: &mut TestAppContext) {
        let (composer, cx) = cx.add_window_view(|_, cx| Composer::new(cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("composer-place").is_some());
        assert!(cx.debug_bounds("composer-runtime").is_some());
        composer.update(cx, |composer, cx| {
            composer.set_state(
                ComposerState {
                    messenger: true,
                    channel: true,
                    busy: true,
                    enabled: true,
                    write_to: Some("Scout".into()),
                    bot_place: Some("Research lab · Scout's copy".into()),
                    ..Default::default()
                },
                cx,
            )
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("composer-place").is_none());
        assert!(cx.debug_bounds("composer-runtime").is_none());
        assert!(cx.debug_bounds("composer-bot-place").is_some());
        assert!(cx.debug_bounds("composer-stop").is_none());
        assert!(cx.debug_bounds("composer-send").is_some());
        composer.update(cx, |composer, cx| {
            assert_eq!(composer.placeholder, "Message Scout");
            composer.set_state(ComposerState::default(), cx);
            assert_eq!(composer.placeholder, PLACEHOLDER);
        });
    }

    #[gpui::test]
    fn nothing_sits_under_the_composer(cx: &mut TestAppContext) {
        let (composer, cx) = cx.add_window_view(|_, cx| Composer::new(cx));
        composer.update(cx, |composer, cx| {
            composer.set_state(
                ComposerState {
                    project: Some("kanto".into()),
                    ..Default::default()
                },
                cx,
            )
        });
        cx.run_until_parked();
        let root = cx.debug_bounds("composer").expect("the composer is drawn");
        let card = cx.debug_bounds("composer-card").expect("the card is drawn");
        // 14px above, a 34px field, 8px, the 36px toolbar, 10px below and the hairlines; no
        // row and no draft recovery entry under it (the search palette opens the drafts).
        assert_eq!(card.size.height, px(104.), "the card is {card:?}");
        assert_eq!(root.size, card.size);
        let place = cx
            .debug_bounds("composer-place")
            .expect("the project | access pill is drawn");
        assert!(place.bottom() <= card.bottom());
    }

    #[test]
    fn the_toolbar_gives_way_in_the_mocks_order() {
        let runtime = [px(300.), px(120.), px(120.), px(110.), px(51.)];
        let place = [px(180.), px(180.), px(120.), px(55.), px(55.)];
        let at = |width: f32| Squeeze::fit(px(width), runtime, place);
        assert_eq!(at(600.).level, 0);
        assert_eq!(at(600.).runtime_max, Some(px(420.)));
        // 1: the agent and the effort go.
        assert_eq!(at(400.).level, 1);
        // 2: the access text goes; the project stays.
        assert_eq!(at(260.).level, 2);
        assert_eq!(at(260.).runtime_max, Some(px(140.)));
        // 3: the place pill is an icon, and the model may shorten to its least.
        let three = at(170.);
        assert!(three.place_icon() && !three.runtime_icon());
        assert_eq!(three.runtime_max, Some(px(115.)));
        // 4: the runtime pill is an icon too, at its own size, however tight.
        let four = at(80.);
        assert!(four.model_only() && four.access_hidden() && four.place_icon());
        assert!(four.runtime_icon());
        assert_eq!(four.runtime_max, None);
        assert_eq!(Squeeze::default().level, 0);
        assert_eq!(Squeeze::default().runtime_max, None);
    }

    fn runtime_state() -> ComposerState {
        ComposerState {
            enabled: true,
            project: Some("Research lab".into()),
            runtime: RuntimeView {
                agent: Some(Choice {
                    id: "sisyphus".into(),
                    label: "Sisyphus".into(),
                }),
                provider: "openai".into(),
                model: Some(Choice {
                    id: "gpt-5.2-codex".into(),
                    label: "GPT-5.2 Codex".into(),
                }),
                model_selection: None,
                effort: Some(Choice {
                    id: "high".into(),
                    label: "High".into(),
                }),
            },
            ..Default::default()
        }
    }

    #[gpui::test]
    fn a_narrowing_composer_keeps_both_pills_as_buttons_down_to_246px(cx: &mut TestAppContext) {
        let (composer, cx) = cx.add_window_view(|_, cx| Composer::new(cx));
        composer.update(cx, |composer, cx| composer.set_state(runtime_state(), cx));
        let mut levels = Vec::new();
        // The toolbar is the card's inner width (16px padding and the hairlines) plus its 6px
        // reach at each side: 22px less than the window.
        for toolbar in (246..=1200).rev().step_by(6) {
            cx.simulate_resize(size(px(toolbar as f32 + 22.), px(400.)));
            cx.run_until_parked();
            let squeeze = composer.read_with(cx, |composer, _| composer.toolbar_squeeze.get());
            assert!(
                levels.last().is_none_or(|last| *last <= squeeze.level),
                "{toolbar}: {squeeze:?}"
            );
            let card = cx.debug_bounds("composer-card").unwrap();
            assert_eq!(card.size.width - px(22.), px(toolbar as f32));
            let place = cx
                .debug_bounds("composer-place")
                .expect("the place pill stays");
            let runtime = cx.debug_bounds("composer-runtime-pill").unwrap();
            let model = cx
                .debug_bounds("composer-runtime-model")
                .expect("the runtime pill stays");
            let mic = cx.debug_bounds("composer-mic").unwrap();
            let send = cx.debug_bounds("composer-call").unwrap();
            assert_eq!(
                cx.debug_bounds("composer-runtime-agent").is_some(),
                !squeeze.model_only()
            );
            // Nothing overlaps, and the row stays inside the card.
            assert!(place.size.width >= px(51.), "{toolbar}: {place:?}");
            assert!(model.size.width >= px(51.), "{toolbar}: {model:?}");
            assert!(
                place.right() <= runtime.left(),
                "{toolbar}: {place:?} {runtime:?}"
            );
            assert!(model.right() <= runtime.right() + px(0.5), "{toolbar}");
            assert!(
                runtime.right() <= mic.left(),
                "{toolbar}: {runtime:?} {mic:?}"
            );
            // The mic's own 4px margin is the only space before Send, as in the mock.
            assert_eq!(send.left() - mic.right(), px(4.), "{toolbar}");
            assert!(send.right() <= card.right(), "{toolbar}");
            // At each new level, and at the narrowest, both pills still open their panels.
            if levels.last() != Some(&squeeze.level) || toolbar == 246 {
                for (pill, menu) in [
                    (place, Menu::Project),
                    (model, Menu::Runtime(Category::Model)),
                ] {
                    cx.simulate_click(pill.center(), gpui::Modifiers::default());
                    cx.run_until_parked();
                    composer.read_with(cx, |composer, _| {
                        assert_eq!(composer.menu, Some(menu), "{toolbar}")
                    });
                    composer.update(cx, |composer, cx| composer.dismiss_menu(cx));
                    cx.run_until_parked();
                }
            }
            levels.push(squeeze.level);
        }
        // The sweep went through every level, widest first.
        assert_eq!(levels.first(), Some(&0));
        assert_eq!(levels.last(), Some(&4));
        for level in 1..4 {
            assert!(
                levels.contains(&level),
                "level {level} never showed: {levels:?}"
            );
        }
    }

    #[gpui::test]
    fn the_runtime_icon_names_what_it_hides(cx: &mut TestAppContext) {
        let composer = cx.new(Composer::new);
        composer.update(cx, |composer, cx| {
            composer.set_state(runtime_state(), cx);
            assert_eq!(
                runtime::icon_title(&composer.pill_parts()),
                "Sisyphus · GPT-5.2 Codex · High"
            );
        });
        assert_eq!(
            runtime::icon_title(&[None, Some("GPT-5.2 Codex".into()), None]),
            "GPT-5.2 Codex"
        );
    }

    #[gpui::test]
    fn a_waiting_question_has_no_answer_button(cx: &mut TestAppContext) {
        let (composer, cx) = cx.add_window_view(|_, cx| Composer::new(cx));
        let card = cx.update(|_, cx| cx.focus_handle());
        let answers = Rc::new(Cell::new(0));
        let count = answers.clone();
        cx.update(|_, cx| {
            cx.subscribe(&composer, move |_, event: &ComposerEvent, _| {
                if *event == ComposerEvent::AnswerQuestion {
                    count.set(count.get() + 1);
                }
            })
            .detach()
        });
        composer.update(cx, |composer, cx| {
            composer.set_state(
                ComposerState {
                    busy: true,
                    ..runtime_state()
                },
                cx,
            );
            composer.set_question_slot(Some((card.clone(), None, false)), cx);
        });
        cx.run_until_parked();
        // The run's Stop, no mic and no Answer.
        assert!(cx.debug_bounds("composer-answer").is_none());
        assert!(cx.debug_bounds("composer-mic").is_none());
        assert!(cx.debug_bounds("composer-stop").is_some());
        // Once the question's field holds an answer, Send answers it.
        composer.update(cx, |composer, cx| {
            composer.set_question_slot(Some((card.clone(), None, true)), cx)
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("composer-stop").is_none());
        let send = cx.debug_bounds("composer-send").expect("Send answers");
        cx.simulate_click(send.center(), gpui::Modifiers::default());
        assert_eq!(answers.get(), 1);
        // The question gone, the mic is back.
        composer.update(cx, |composer, cx| composer.set_question_slot(None, cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("composer-mic").is_some());
    }

    #[test]
    fn only_the_model_panel_reveals_the_provider() {
        assert!(!runtime::reveals_provider(None));
        assert!(!runtime::reveals_provider(Some(Category::Agent)));
        assert!(runtime::reveals_provider(Some(Category::Model)));
        assert!(runtime::reveals_provider(Some(Category::Effort)));
    }

    #[gpui::test]
    fn the_agent_panel_leaves_the_pill_as_it_is(cx: &mut TestAppContext) {
        let (composer, cx) = cx.add_window_view(|_, cx| Composer::new(cx));
        cx.run_until_parked();
        composer.update_in(cx, |composer, window, cx| {
            composer.open_panel(Category::Agent, window, cx)
        });
        cx.run_until_parked();
        composer.update(cx, |composer, _| {
            assert_eq!(composer.menu, Some(Menu::Runtime(Category::Agent)));
            assert_eq!(composer.provider_mix, 0.);
        });
    }

    #[gpui::test]
    fn opening_the_model_panel_never_hides_the_agent(cx: &mut TestAppContext) {
        let (composer, cx) = cx.add_window_view(|_, cx| Composer::new(cx));
        cx.run_until_parked();
        let closed = composer.update(cx, |composer, _| composer.toolbar_squeeze.get());
        assert!(closed.runtime_max.is_some(), "the toolbar was measured");
        composer.update_in(cx, |composer, window, cx| {
            composer.open_panel(Category::Model, window, cx)
        });
        cx.run_until_parked();
        // The measure reads the closed pill only, so the provider sliding in changes nothing.
        composer.update(cx, |composer, _| {
            assert_eq!(composer.toolbar_squeeze.get(), closed);
        });
    }
}

//! Composer: the message box, its toolbar, and the floating menus opened from it.
//! The chat decides what is sent and saved; this view edits text and shows
//! choices. Menus float over the content, so opening one never resizes the box.

mod access;
mod attach;
pub mod attachments;
pub(crate) mod clipboard_files;
mod favorites;
pub mod input;
mod mentions;
mod project;
mod runtime;
mod usage;
mod worktree;

pub use runtime::Category;
pub use usage::last_reply_label;

use crate::single_line::SingleLine;
use crate::{
    composer::input::{InputEvent, TextInput},
    icons,
    theme::{px, Theme, ROW, TEXT_BASE, TEXT_CAPTION, TEXT_SMALL},
};
use gpui::{
    div, hsla, point, prelude::*, AnyElement, App, Bounds, BoxShadow, ClickEvent, Context, Entity,
    EventEmitter, FocusHandle, Focusable, IntoElement, KeyDownEvent, Pixels, Render, SharedString,
    Subscription, TextRun, Window,
};
use kanto_contracts::runs::access::AccessScope;
use std::{cell::Cell, rc::Rc};

/// The editor box's tallest height, its padding included.
const EDITOR_MAX: f32 = 200.;
const POPUP_GAP: f32 = 8.;
/// The mock's stop glyph: a 14-unit square of a 24-unit icon drawn 20px wide.
const STOP_SQUARE: f32 = 14. / 24. * 20.;
/// The strip under the card, and how far it tucks under the card's bottom edge.
const STRIP_HEIGHT: f32 = 46.;
const STRIP_TUCK: f32 = 14.;
/// Below this width the strip leaves the run stats out, as the mock's container query does.
const STATS_MIN_WIDTH: f32 = 560.;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ComposerEvent {
    /// The text changed by typing; the chat saves it as the chat's draft.
    Edited,
    RecallPrompt {
        older: bool,
    },
    Submit,
    Stop,
    Access(AccessScope),
    ProjectsOpened,
    Project(kanto_contracts::projects::ProjectTarget),
    WorktreesOpened,
    /// The chat's worktree path inside the project; `None` is the project folder.
    Worktree(Option<String>),
    /// A new worktree on a new branch with this name.
    NewWorktree(String),
    /// A runtime category opened. The chat loads its list when it is missing.
    CategoryOpened(Category),
    Model(String),
    Agent(String),
    /// The effort level's label, which `ThinkingVariant::from_label` reads back.
    Effort(String),
    /// The runtime list's Advanced model settings row was chosen.
    AdvancedSettings,
    /// "Upload files…" was chosen in the "+" menu.
    UploadFiles,
    PasteFiles(input::PasteText),
    /// "Saved files" was chosen in the "+" menu.
    SavedFiles,
    /// A chip's remove control was pressed. The key names the chip.
    RemoveAttachment(u64),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Menu {
    Attach,
    Usage,
    Access,
    Project,
    Worktree,
    /// The agent, model and effort panel. `Some` is the category whose list is
    /// open beside it.
    Runtime(Option<Category>),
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
    pub selection: Option<kanto_contracts::providers::pools::ModelSelection>,
    pub id: String,
    pub label: String,
    pub notice: Option<String>,
    pub efforts: Vec<Choice>,
}

impl ModelChoice {
    pub fn provider(&self) -> &str {
        match &self.selection {
            Some(kanto_contracts::providers::pools::ModelSelection::Direct {
                provider_id, ..
            }) => provider_id,
            Some(kanto_contracts::providers::pools::ModelSelection::PoolAlias { .. }) => "Pools",
            None => "",
        }
    }

    pub fn key(&self) -> String {
        format!("{}/{}", self.provider(), self.id)
    }
}

/// What the runtime pill shows for the open chat.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct RuntimeView {
    pub agent: Option<Choice>,
    /// The provider's id. The model menu label and the open pill read `provider/model`.
    pub provider: String,
    pub model: Option<Choice>,
    pub effort: Option<Choice>,
}

/// What the chat tells the composer to show.
#[derive(Clone, Default)]
pub struct ComposerState {
    /// A chat is open, so sending is possible.
    pub enabled: bool,
    /// Goal commands can reach dispatch without an inference model.
    pub goal_enabled: bool,
    /// A run is going: the action button becomes Stop.
    pub busy: bool,
    pub stopping: bool,
    pub access: AccessScope,
    pub runtime: RuntimeView,
    pub context_usage: Option<kanto_contracts::conversations::sessions::ChatContextUsage>,
    /// The chat's project name, or `None` when it is not saved in one.
    pub project: Option<String>,
    /// The chat's saved project, which the project picker checks.
    pub project_id: Option<i64>,
    pub projects: Option<Vec<kanto_contracts::projects::ProjectDirectory>>,
    pub project_locked: bool,
    /// The chat's worktree path inside the project, or `None` for the project folder.
    pub worktree: Option<String>,
    /// The branch the chat works on, once it is known. The strip names nothing before then.
    pub branch: Option<String>,
    /// The last reply's figures in words, such as "1.54 s to first token · 170 tok/s". Empty
    /// before the first reply, or when the Response stats setting is off.
    pub stats: String,
    /// Worktrees as path and branch; `None` until listed.
    pub worktrees: Option<Vec<Choice>>,
    /// The chat is in a project folder and may change worktree now.
    pub worktree_ready: bool,
    /// `None` until the catalog loads.
    pub models: Option<Vec<ModelChoice>>,
    /// `None` until the agent list loads.
    pub agents: Option<Vec<Choice>>,
    /// The files attached to the chat, shown above the editor.
    pub attachments: Vec<attachments::Chip>,
    pub mention_project: Option<String>,
    pub mention_agents: Vec<String>,
}

type SubagentRenderer = Box<dyn Fn(Theme, &mut Window, &mut App) -> Option<AnyElement>>;

type QuestionRenderer = Box<dyn Fn(Theme, &mut Window, &mut App) -> AnyElement>;

pub struct Composer {
    input: Entity<TextInput>,
    mentions: mentions::Mentions,
    question_renderer: Option<QuestionRenderer>,
    subagent_renderer: Option<SubagentRenderer>,
    question_focus: Option<FocusHandle>,
    /// The search field of a runtime list. Its text filters the list.
    search: Entity<TextInput>,
    state: ComposerState,
    menu: Option<Menu>,
    /// Shortcut-opened lists return straight to typing on Escape.
    direct_runtime: bool,
    /// The row a runtime list highlights: the first one, or the one under the pointer.
    highlighted: usize,
    model_provider: Option<String>,
    favorite_models: Vec<String>,
    favorite_error: Option<(String, &'static str)>,
    /// Set when a menu closes from the keyboard, so the text gets focus back on render.
    focus_input: bool,
    attachment_height: crate::motion::Transition,
    visible_attachments: Vec<attachments::Chip>,
    /// A short notice above the editor.
    pub(crate) notice: Option<SharedString>,
    notice_expiry: Option<gpui::Task<()>>,
    preference_error: Option<bool>,
    pub(crate) project_error: Option<&'static str>,
    /// Where the "+" button was last painted, in window pixels.
    attach_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Where the strip under the card was last painted. A narrow strip drops the stats first.
    strip_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    toolbar_stacked: Rc<Cell<bool>>,
    popup_anchor: Rc<Cell<Pixels>>,
    quote_note: Option<(String, Entity<TextInput>)>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ComposerEvent> for Composer {}

impl Composer {
    /// Show a notice above the editor until the next notice replaces it.
    pub fn show_notice(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.notice_expiry = None;
        self.notice = Some(text.into());
        cx.notify();
    }

    pub(crate) fn show_temporary_notice(&mut self, text: &'static str, cx: &mut Context<Self>) {
        self.show_notice(text, cx);
        self.notice_expiry = Some(cx.spawn(async move |this, cx| {
            gpui::Timer::after(std::time::Duration::from_secs(3)).await;
            this.update(cx, |this, cx| this.clear_notice(text, cx)).ok();
        }));
    }

    pub(crate) fn clear_notice(&mut self, text: &str, cx: &mut Context<Self>) {
        if self
            .notice
            .as_ref()
            .is_some_and(|notice| notice.as_ref() == text)
        {
            self.notice = None;
            self.notice_expiry = None;
            cx.notify();
        }
    }

    pub(crate) fn show_preference_error(&mut self, access: bool, cx: &mut Context<Self>) {
        self.preference_error = Some(access);
        self.menu = Some(if access {
            Menu::Access
        } else {
            Menu::Runtime(None)
        });
        cx.notify();
    }

    pub(crate) fn clear_preference_error(&mut self, cx: &mut Context<Self>) {
        self.preference_error = None;
        cx.notify();
    }

    pub(crate) fn preference_error(&self, access: bool) -> Option<&'static str> {
        (self.preference_error == Some(access))
            .then_some("Couldn't change the access level. Try again.")
    }

    pub fn new(cx: &mut Context<Self>) -> Self {
        // The editor box is 200 px at most, with 14 px of padding above the field and 4 px under it.
        let owner = cx.entity().downgrade();
        let input = cx.new(|cx| {
            TextInput::new(cx, "Message...", true, false)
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
                        this.highlighted = 0;
                        this.favorite_error = None;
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
            search,
            state: ComposerState::default(),
            menu: None,
            direct_runtime: false,
            highlighted: 0,
            model_provider: None,
            favorite_models: favorites::load(),
            favorite_error: None,
            focus_input: false,
            attachment_height: crate::motion::Transition::new(0., crate::motion::SLOW),
            visible_attachments: Vec::new(),
            notice: None,
            notice_expiry: None,
            preference_error: None,
            project_error: None,
            attach_bounds: Rc::new(Cell::new(None)),
            strip_bounds: Rc::new(Cell::new(None)),
            toolbar_stacked: Rc::new(Cell::new(false)),
            popup_anchor: Rc::new(Cell::new(px(0.))),
            quote_note: None,
            _subscriptions: subscriptions,
        }
    }

    fn input_changed(&mut self, _: Entity<TextInput>, cx: &mut Context<Self>) {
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

    pub(crate) fn set_question_focus(
        &mut self,
        target: Option<FocusHandle>,
        cx: &mut Context<Self>,
    ) {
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

    pub fn set_text(&self, text: &str, cx: &mut Context<Self>) {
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
        self.state = state;
        self.update_mentions(cx);
    }

    pub(crate) fn set_subagent_renderer(&mut self, renderer: SubagentRenderer) {
        self.subagent_renderer = Some(renderer);
    }

    pub(crate) fn can_arm_subagents(&self, window: &Window, cx: &gpui::App) -> bool {
        let input = self.input.read(cx);
        self.menu.is_none()
            && input.focus_handle(cx).is_focused(window)
            && !input.has_selected_text()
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
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub fn choose_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.project_locked {
            self.show_notice("Project is locked while this chat is running.", cx);
            return;
        }
        self.direct_runtime = false;
        self.menu = Some(Menu::Project);
        self.project_error = None;
        self.highlighted = 0;
        self.search.update(cx, |search, cx| {
            search.set_text("", cx);
            search.set_placeholder("Search projects", cx);
        });
        window.focus(&self.search.read(cx).focus_handle(cx));
        cx.emit(ComposerEvent::ProjectsOpened);
        cx.notify();
    }

    pub fn choose_category(
        &mut self,
        category: Category,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_category(category, window, cx);
        self.direct_runtime = true;
        window.focus(&self.search.read(cx).focus_handle(cx));
    }

    fn toggle(&mut self, menu: Menu, cx: &mut Context<Self>) {
        self.favorite_error = None;
        self.direct_runtime = false;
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
        self.favorite_error = None;
        self.project_error = None;
        self.direct_runtime = false;
        if self.menu.take().is_some() {
            cx.notify();
        }
    }

    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.favorite_error = None;
        self.project_error = None;
        self.direct_runtime = false;
        self.menu = None;
        self.focus(window, cx);
        cx.notify();
    }

    fn on_favorite_saved(
        &mut self,
        key: String,
        models: Vec<String>,
        result: Result<(), &'static str>,
    ) {
        self.favorite_error = result.err().map(|message| (key, message));
        if result.is_ok() {
            self.favorite_models = models;
        }
    }

    /// Escape closes the topmost menu only. The run keeps going.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Menu::Runtime(Some(Category::Model))) = self.menu {
            if event.keystroke.modifiers.control {
                if event.keystroke.key == "d" {
                    if let Some(choice) = self
                        .visible_choices(Category::Model, cx)
                        .get(self.highlighted)
                    {
                        let key = choice.id.clone();
                        let mut models = self.favorite_models.clone();
                        favorites::toggle(&mut models, key.clone());
                        let result = favorites::save(&models);
                        self.on_favorite_saved(key, models, result);
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                }
                if let Ok(number @ 1..=9) = event.keystroke.key.parse::<usize>() {
                    if let Some(choice) = self.visible_choices(Category::Model, cx).get(number - 1)
                    {
                        let id = choice.id.clone();
                        cx.stop_propagation();
                        self.choose_runtime(Category::Model, id, window, cx);
                        return;
                    }
                }
            }
            if event.keystroke.key == "tab" {
                let providers = self.model_groups();
                if !providers.is_empty() {
                    let current = providers
                        .iter()
                        .position(|provider| Some(provider) == self.model_provider.as_ref())
                        .unwrap_or(0);
                    let step = if event.keystroke.modifiers.shift {
                        providers.len() - 1
                    } else {
                        1
                    };
                    self.model_provider =
                        Some(providers[(current + step) % providers.len()].clone());
                    self.search.update(cx, |search, cx| search.set_text("", cx));
                    self.highlighted = 0;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
            }
        }
        if event.keystroke.key == "escape" && self.escape(window, cx) {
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
        match self.menu {
            // Pointer-opened lists return to categories; shortcuts return to typing.
            Some(Menu::Runtime(Some(_))) if !self.direct_runtime => {
                self.favorite_error = None;
                self.menu = Some(Menu::Runtime(None));
                self.focus(window, cx);
                cx.notify();
            }
            _ => self.close_menu(window, cx),
        }
        true
    }

    fn choose_access(&mut self, scope: AccessScope, window: &mut Window, cx: &mut Context<Self>) {
        self.state.access = scope;
        cx.emit(ComposerEvent::Access(scope));
        self.close_menu(window, cx);
    }

    fn open_category(&mut self, category: Category, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu == Some(Menu::Runtime(Some(category))) {
            return;
        }
        self.favorite_error = None;
        self.menu = Some(Menu::Runtime(Some(category)));
        if category == Category::Model {
            self.favorite_models = favorites::load();
            self.model_provider = Some(if self.state.runtime.provider.is_empty() {
                "Favorites".into()
            } else {
                self.state.runtime.provider.clone()
            });
        }
        self.highlighted = 0;
        self.search.update(cx, |search, cx| {
            search.set_text("", cx);
            search.set_placeholder(category.placeholder(), cx);
        });
        window.focus(&self.search.read(cx).focus_handle(cx));
        cx.emit(ComposerEvent::CategoryOpened(category));
        cx.notify();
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
        category: Category,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.emit(match category {
            Category::Agent => ComposerEvent::Agent(id),
            Category::Model => ComposerEvent::Model(id),
            Category::Effort => ComposerEvent::Effort(id),
        });
        self.close_menu(window, cx);
    }

    /// Up and Down move the highlight through the visible rows of an open list.
    fn move_highlight(&mut self, step: isize, cx: &mut Context<Self>) {
        if matches!(self.menu, Some(Menu::Project | Menu::Worktree)) {
            let last = if self.menu == Some(Menu::Project) {
                self.project_choices(cx).len()
            } else {
                self.worktree_rows(cx).len()
            }
            .saturating_sub(1);
            self.highlighted = (self.highlighted as isize + step).clamp(0, last as isize) as usize;
            cx.notify();
            return;
        }
        let Some(Menu::Runtime(Some(category))) = self.menu else {
            return;
        };
        let last = self.visible_choices(category, cx).len().saturating_sub(1);
        let next = (self.highlighted as isize + step).clamp(0, last as isize) as usize;
        self.highlight(next, cx);
    }

    fn submit_search(&mut self, cx: &mut Context<Self>) {
        if self.menu == Some(Menu::Project) {
            self.submit_project(cx);
            return;
        }
        if self.menu == Some(Menu::Worktree) {
            self.submit_worktree(cx);
            return;
        }
        let Some(Menu::Runtime(Some(category))) = self.menu else {
            return;
        };
        let Some(choice) = self
            .visible_choices(category, cx)
            .into_iter()
            .nth(self.highlighted)
        else {
            return;
        };
        cx.emit(match category {
            Category::Agent => ComposerEvent::Agent(choice.id),
            Category::Model => ComposerEvent::Model(choice.id),
            Category::Effort => ComposerEvent::Effort(choice.id),
        });
        self.menu = None;
        self.direct_runtime = false;
        self.focus_input = true;
        cx.notify();
    }

    /// The web's can_send: text or files, and a chat that can run.
    pub(crate) fn can_send(&self, cx: &App) -> bool {
        if self.question_focus.is_some() {
            return false;
        }
        let text = self.text(cx);
        if kanto_frontend_shared::commands::goal::parse(&text).is_some() {
            return self.state.goal_enabled && !self.state.busy;
        }
        self.state.enabled && (!text.trim().is_empty() || !self.state.attachments.is_empty())
    }

    /// The 28px round send button: the text colour while it can send or stop, quiet otherwise.
    fn action_button(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.state.busy;
        let live = busy || self.can_send(cx);
        let (fill, ink) = if busy && self.question_focus.is_some() {
            (theme.raised, theme.secondary)
        } else if live {
            (theme.primary, theme.on_primary)
        } else {
            (theme.selected, theme.muted)
        };
        crate::motion::feedback(
            div().id(if busy {
                "composer-stop"
            } else {
                "composer-send"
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
                icons::icon(icons::SEND, px(15. * scale), ink).into_any_element()
            };
            div()
                .w(px(ROW * scale))
                .h(px(ROW * scale))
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
        .w(px(ROW))
        .h(px(ROW))
        .rounded_full()
        .bg(fill)
        .text_color(ink)
        .when(live, |button| {
            button.cursor_pointer().hover(|style| style.opacity(0.85))
        })
        .when(!live, |button| button.cursor_default())
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            if this.state.busy {
                if !this.state.stopping {
                    cx.emit(ComposerEvent::Stop);
                }
            } else if this.can_send(cx) {
                cx.emit(ComposerEvent::Submit);
            }
        }))
    }

    /// The text field: 48px at least, 200px at most, 13px text on 20px lines.
    fn editor(&self, theme: Theme) -> impl IntoElement {
        div()
            .flex()
            .w_full()
            .min_h(px(48.))
            .max_h(px(EDITOR_MAX))
            .pt(px(14.))
            .pb(px(4.))
            .px(px(16.))
            .overflow_hidden()
            .text_size(px(TEXT_BASE))
            .line_height(px(20.))
            .text_color(theme.text)
            .child(div().flex_1().min_w(px(0.)).child(self.input.clone()))
    }

    /// Keep Send in the first row. Move the model and context controls down when the
    /// whole toolbar would otherwise have to squeeze their labels.
    fn toolbar(&self, theme: Theme, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let context = self.context_control(theme, cx);
        let has_context = context.is_some();
        let controls = div()
            .flex()
            .min_w_0()
            .items_center()
            .gap(px(2.))
            .mr(px(4.))
            .child(
                div()
                    .min_w_0()
                    .child(self.runtime_control(theme, window, cx)),
            )
            .children(context);
        let row = || div().flex().items_center().gap(px(4.));
        let mut top = row()
            .h(px(44.))
            .child(self.attach_control(theme, window, cx))
            .child(self.access_control(theme, cx))
            .child(div().flex_1().min_w_0());
        let send = self.action_button(theme, cx);
        let (top, bottom) = if self.toolbar_stacked.get() {
            (
                top.child(send),
                Some(row().h(px(36.)).justify_end().child(controls)),
            )
        } else {
            top = top.child(controls);
            (top.child(send), None)
        };

        let access = access::access_label(self.state.access);
        let parts = runtime::pill_parts(&self.state.runtime, false);
        let stacked = self.toolbar_stacked.clone();
        let composer = cx.entity().downgrade();
        let measure = gpui::canvas(
            move |bounds, window, cx| {
                let measure_text = |label: &str, font: gpui::Font| {
                    let run = TextRun {
                        len: label.len(),
                        font,
                        color: theme.secondary,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    window
                        .text_system()
                        .shape_line(label.to_owned().into(), px(TEXT_SMALL), &[run], None)
                        .width
                };
                let font = window.text_style().font();
                let mut pill_font = font.clone();
                pill_font.weight = gpui::FontWeight(450.);
                let mut pill_width = px(20. + 12.);
                for (index, label) in parts.iter().flatten().enumerate() {
                    pill_width += measure_text(label, pill_font.clone()) + px(6.);
                    if index > 0 {
                        pill_width += measure_text("|", pill_font.clone()) + px(6.);
                    }
                }
                let required = px(16. + 2. * ROW + 54. + 4. * 4. + 4.)
                    + measure_text(access, font)
                    + pill_width
                    + px(if has_context { 30. } else { 0. });
                let next = required > bounds.size.width;
                if stacked.replace(next) != next {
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
            .px(px(8.))
            .text_size(px(TEXT_SMALL))
            .text_color(theme.secondary)
            .child(measure)
            .child(top)
            .children(bottom)
    }

    /// The card: an 18px rounded surface with a soft shadow. Its line brightens while the
    /// text, or a menu's search field, has the focus.
    fn card(
        &mut self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let focused = self.question_focus.is_some() || self.editing(window, cx);
        let question = self
            .question_focus
            .as_ref()
            .and(self.question_renderer.as_ref())
            .map(|render| render(theme, window, cx));
        let quote = if question.is_none() {
            self.quote_details(theme, cx)
        } else {
            None
        };
        div()
            .debug_selector(|| "composer-card".into())
            .flex()
            .flex_col()
            .rounded(px(18.))
            .border_1()
            .border_color(if focused {
                theme.text.opacity(0.2)
            } else {
                theme.line_strong
            })
            .bg(theme.content)
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.22),
                offset: point(px(0.), px(10.)),
                blur_radius: px(30.),
                spread_radius: px(0.),
            }])
            .child(self.attachment_strip(theme, window, cx))
            .child(question.unwrap_or_else(|| self.editor(theme).into_any_element()))
            .children(quote)
            .child(self.toolbar(theme, window, cx))
    }

    /// The quiet strip tucked 14px under the card: project, the last reply's stats and the
    /// branch. It never names a machine and never says Auto.
    fn strip(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        // Narrow panes drop the run stats first.
        let wide = self
            .strip_bounds
            .get()
            .is_none_or(|bounds| bounds.size.width >= px(STATS_MIN_WIDTH));
        let stats = (!self.state.stats.is_empty() && wide).then(|| {
            div()
                .min_w(px(0.))
                .overflow_hidden()
                .single_line()
                .font_family(theme.mono)
                .text_size(px(TEXT_CAPTION))
                .line_height(px(TEXT_CAPTION))
                .text_color(theme.muted)
                .child(self.state.stats.clone())
        });
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .debug_selector(|| "composer-strip".into())
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(px(STRIP_HEIGHT))
            .pt(px(STRIP_TUCK))
            .px(px(10.))
            .border_l_1()
            .border_r_1()
            .border_b_1()
            .border_color(theme.line)
            .rounded_bl(px(16.))
            .rounded_br(px(16.))
            .bg(theme.chrome)
            .text_size(px(TEXT_SMALL))
            .text_color(theme.muted)
            .child({
                let cell = self.strip_bounds.clone();
                gpui::canvas(|_, _, _| {}, move |bounds, _, _, _| cell.set(Some(bounds)))
                    .absolute()
                    .inset_0()
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .justify_start()
                    .child(self.project_control(theme, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .min_w(px(0.))
                    .children(stats),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .justify_end()
                    .children(self.worktree_control(theme, cx)),
            )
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
        let mut theme = Theme::for_appearance(window.appearance());
        theme.motion &= crate::settings::prefs::current().composer_motion;
        if std::mem::take(&mut self.focus_input) {
            self.focus(window, cx);
        }
        let card = self.card(theme, window, cx);
        let subagents = self
            .subagent_renderer
            .as_ref()
            .and_then(|render| render(theme, window, cx));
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
        div()
            .debug_selector(|| "composer".into())
            .relative()
            .flex()
            .flex_col()
            .capture_key_down(cx.listener(Self::mention_key))
            .on_key_down(cx.listener(Self::on_key_down))
            .children(self.notice.clone().map(|text| {
                div()
                    .mb(px(6.))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(8.))
                    .bg(theme.raised)
                    .text_size(px(TEXT_SMALL))
                    .line_height(px(16.))
                    .text_color(theme.secondary)
                    .child(text)
            }))
            .children(subagents)
            // The strip is drawn first, so the card paints over the part it tucks under.
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .pb(px(STRIP_HEIGHT - STRIP_TUCK))
                    .child(self.strip(theme, cx))
                    .child(div().relative().child(card).child(measure).children(popup)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{size, TestAppContext};

    #[gpui::test]
    fn failed_favorite_save_keeps_the_set_and_only_the_picker_message(cx: &mut TestAppContext) {
        let composer = cx.new(Composer::new);
        composer.update(cx, |composer, _| {
            composer.favorite_models = vec!["a/model".into()];
            for _ in 0..2 {
                composer.on_favorite_saved(
                    "b/model".into(),
                    vec!["a/model".into(), "b/model".into()],
                    Err("Couldn't save the favorite. Try again."),
                );
            }
            assert_eq!(composer.favorite_models, ["a/model"]);
            assert_eq!(
                composer
                    .favorite_error
                    .as_ref()
                    .map(|(key, message)| (key.as_str(), *message)),
                Some(("b/model", "Couldn't save the favorite. Try again."))
            );
            assert!(composer.notice.is_none());
            composer.on_favorite_saved(
                "b/model".into(),
                vec!["a/model".into(), "b/model".into()],
                Ok(()),
            );
            assert_eq!(composer.favorite_models, ["a/model", "b/model"]);
            assert!(composer.favorite_error.is_none());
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
        });
    }

    #[gpui::test]
    fn the_strip_tucks_14px_under_the_card(cx: &mut TestAppContext) {
        let (composer, cx) = cx.add_window_view(|_, cx| Composer::new(cx));
        composer.update(cx, |composer, cx| {
            composer.set_state(
                ComposerState {
                    project: Some("kanto".into()),
                    branch: Some("main".into()),
                    stats: "1.54 s to first token".into(),
                    ..Default::default()
                },
                cx,
            )
        });
        cx.run_until_parked();
        let root = cx.debug_bounds("composer").expect("the composer is drawn");
        let card = cx.debug_bounds("composer-card").expect("the card is drawn");
        let strip = cx
            .debug_bounds("composer-strip")
            .expect("the strip is drawn");
        // 48px text field, 44px toolbar and the hairlines.
        assert_eq!(card.size.height, px(94.));
        assert_eq!(strip.size, size(card.size.width, px(STRIP_HEIGHT)));
        assert_eq!(strip.top(), card.bottom() - px(STRIP_TUCK));
        assert_eq!(root.size.height, px(94. + STRIP_HEIGHT - STRIP_TUCK));
    }
}

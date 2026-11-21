//! A project's editor: file tabs and code on the left, Explorer on the right.
//! The shared editor core owns each file's text and save conflicts.

pub mod explorer;
mod history;
pub mod input;
pub mod language;
pub mod link;
pub mod panel;
pub mod popups;
pub mod problems;
mod quick_file;
pub mod status;
pub mod tabs;
pub mod terminal;
pub mod text_area;
pub mod tree;

use crate::settings::layout::outline_button;
use crate::{
    icons, net,
    session::Session,
    single_line::SingleLine,
    theme::{px, Theme},
};
use gpui::{
    div, prelude::*, AnyElement, Bounds, ClickEvent, Context, CursorStyle, Entity, FocusHandle,
    FontWeight, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Render, ScrollWheelEvent, SharedString, Subscription, Window,
};
use gpui::{hsla, point, BoxShadow, Point};
use kanto_client::{project_editor::EditorConnection, projects::ProjectConnection};
use kanto_contracts::projects::editor::{FileSnapshot, FileTarget, SaveOutcome};
use kanto_frontend_shared::{
    conversations::chips::ChipKind,
    editor::{Buffer, SaveTicket},
};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use tabs::{FileKey, FileTabs};
use text_area::{CodeArea, Geometry};

/// The Explorer's width when the editor opens, and the range a drag may set it to.
const SIDE_START: f32 = 210.;
const SIDE_MIN: f32 = 160.;
const SIDE_MAX: f32 = 480.;
/// The height of the file tabs.
const TAB_HEIGHT: f32 = 36.;
const OPEN_FAILED: &str = "Couldn't open the file. Try again.";
const SAVE_FAILED: &str = "Couldn't save the file. Try again.";

/// One open file: its text once it has loaded.
enum FileState {
    Loading,
    Ready(Box<Buffer>),
    NotOpened,
}

/// One project's editor. It shows the project's files and the open files in tabs.
pub struct EditorTab {
    session: Session,
    project: String,
    in_chat: bool,
    /// The label from the runtime. Until it arrives, the tab shows the project id.
    label: Option<String>,
    focus: FocusHandle,
    files: FileTabs<FileState>,
    /// The Explorer's width in pixels. Dragging its edge changes it.
    side_width: f32,
    /// A drag on the Explorer's edge: the mouse x and the width when it began.
    resizing: Option<(f32, f32)>,
    /// A press in the code area that is still held.
    selecting: bool,
    /// The unsaved file whose close the user is asked about, with its open's number.
    close_prompt: Option<(FileKey, u64)>,
    /// A message for the user, such as a refused edit or a failed save.
    notice: Option<String>,
    /// Where the code area was painted last.
    geometry: Cell<Option<Geometry>>,
    /// The caret's rectangle at the last paint, for the input method's candidate window.
    caret: Cell<Option<Bounds<Pixels>>>,
    /// The language state of each open file, by its open number.
    languages: HashMap<u64, language::Language>,
    /// Names this editor to the runtime: this process and a counter, unique to the editor.
    epoch: String,
    /// Where a definition sent the user, until that file is open: its path, line and column.
    pending_reveal: Option<(String, u32, u32)>,
    /// Where the pointer was when its hover was asked for, in window coordinates.
    hover_anchor: Option<Point<Pixels>>,
    /// The hover card's bounds at its last paint, in window coordinates.
    hover_size: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The bottom panel: Problems and the Terminal.
    panel: panel::Panel,
    /// The terminal in the panel.
    terminal: Entity<terminal::TerminalView>,
    /// The Explorer listing the project's files.
    explorer: Entity<explorer::Explorer>,
    _explorer_events: Subscription,
    /// What the status bar knows about the repository.
    git: status::Git,
    history: history::History,
    tree_open: bool,
    quick: Option<(Entity<quick_file::QuickFile>, Subscription)>,
}

impl EditorTab {
    pub(crate) fn focus(&self, window: &mut Window) {
        window.focus(&self.focus);
    }

    pub fn new(session: Session, project: String, cx: &mut Context<Self>) -> Self {
        Self::build(session, project, None, false, cx)
    }

    pub fn for_chat(
        session: Session,
        project: String,
        chat: Option<i64>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::build(session, project, chat, true, cx)
    }

    fn build(
        session: Session,
        project: String,
        chat: Option<i64>,
        in_chat: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let terminal = cx.new(|cx| {
            terminal::TerminalView::new(
                session.clone(),
                project.clone(),
                chat,
                "Open this project from a chat to use the terminal.",
                cx,
            )
        });
        let explorer = cx.new(|cx| explorer::Explorer::new(session.clone(), project.clone(), cx));
        let explorer_events = cx.subscribe(
            &explorer,
            |this, _, event: &explorer::ExplorerEvent, cx| match event {
                explorer::ExplorerEvent::Open(path) => this.open_path(path.clone(), cx),
            },
        );
        let picker = cx.new(|_| {
            crate::git_picker::GitPicker::new(
                session.connection.clone(),
                status::project_scope(&session, &project),
            )
        });
        let mut tab = Self {
            session,
            project: project.clone(),
            in_chat,
            label: None,
            focus: cx.focus_handle(),
            files: FileTabs::new(),
            side_width: SIDE_START,
            resizing: None,
            selecting: false,
            close_prompt: None,
            notice: None,
            geometry: Cell::new(None),
            caret: Cell::new(None),
            languages: HashMap::new(),
            epoch: language::new_epoch(),
            pending_reveal: None,
            hover_anchor: None,
            hover_size: Rc::new(Cell::new(None)),
            panel: panel::Panel {
                open: false,
                tab: panel::PanelTab::Terminal,
                height: panel::DEFAULT_HEIGHT,
                drag: None,
            },
            terminal,
            explorer,
            _explorer_events: explorer_events,
            git: status::Git::new(picker, cx),
            history: history::History::default(),
            tree_open: true,
            quick: None,
        };
        tab.load_label(cx);
        tab.load_branch(cx);
        tab
    }

    /// The tab's title: the project's label, or its id until the label arrives.
    pub fn title(&self) -> String {
        self.label.clone().unwrap_or_else(|| self.project.clone())
    }

    fn load_label(&mut self, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        let project = self.project.clone();
        net::run(
            cx,
            async move {
                let projects = connection
                    .projects()
                    .await
                    .map_err(|_| "Couldn't load the projects.".to_owned())?;
                Ok(projects
                    .into_iter()
                    .find(|directory| directory.id == project)
                    .map(|directory| directory.label))
            },
            |tab, result, cx| {
                if let Ok(label) = result {
                    tab.label = label;
                }
                cx.notify();
            },
        );
    }

    /// Open a file in a tab, or focus its tab when it is already open. A new tab loads the file.
    pub fn open_path(&mut self, path: String, cx: &mut Context<Self>) {
        // The folders above the file open, so its row shows in the Explorer.
        self.explorer
            .update(cx, |explorer, cx| explorer.reveal(&path, cx));
        let key = FileKey {
            project: self.project.clone(),
            path,
        };
        let previous = self.files.active();
        let index = self.files.open_or_focus(key, || FileState::NotOpened);
        if previous != Some(index) {
            self.notice = None;
        }
        self.load_unopened(index, cx);
        self.apply_pending_reveal(cx);
        self.drive(cx);
        cx.notify();
    }

    fn load_unopened(&mut self, index: usize, cx: &mut Context<Self>) {
        let (Some((key, FileState::NotOpened)), Some(number)) =
            (self.files.get(index), self.files.number(index))
        else {
            return;
        };
        let key = key.clone();
        *self.files.get_mut(index).unwrap() = FileState::Loading;
        let target = FileTarget {
            project_directory_id: key.project.clone(),
            path: key.path.clone(),
        };
        let connection = self.session.connection.clone();
        net::run(
            cx,
            async move {
                explorer::retry_read(|| connection.open_file(target.clone()))
                    .await
                    .map_err(|_| OPEN_FAILED.to_owned())
            },
            move |tab, result, cx| tab.file_loaded(key, number, result, cx),
        );
    }

    fn file_loaded(
        &mut self,
        key: FileKey,
        number: u64,
        result: Result<FileSnapshot, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.files.position_of(&key, number) else {
            return;
        };
        let Some(state) = self.files.get_mut(index) else {
            return;
        };
        if !matches!(state, FileState::Loading) {
            return;
        }
        *state = match result {
            Ok(file) => match Buffer::open(file) {
                Ok(buffer) => FileState::Ready(Box::new(buffer)),
                Err(_) => FileState::NotOpened,
            },
            Err(_) => FileState::NotOpened,
        };
        self.start_language(number, cx);
        self.apply_pending_reveal(cx);
        cx.notify();
    }

    fn activate_file(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.files.active() != Some(index) {
            self.notice = None;
        }
        self.files.activate(index);
        self.load_unopened(index, cx);
        self.drive(cx);
        cx.notify();
    }

    /// Close a file's tab. A file with unsaved changes asks first, through the close prompt.
    fn close_file(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, state)) = self.files.get(index) else {
            return;
        };
        let key = key.clone();
        let dirty = matches!(state, FileState::Ready(buffer) if buffer.dirty());
        if dirty {
            self.close_prompt = self.files.number(index).map(|number| (key, number));
            // The prompt answers Escape, which only the editor's key context handles.
            window.focus(&self.focus);
        } else {
            self.remove_open(index, cx);
            self.notice = None;
        }
        cx.notify();
    }

    /// Remove an open file from the tabs, and close its document in the runtime.
    fn remove_open(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(number) = self.files.number(index) {
            self.close_language(number, cx);
        }
        self.files.close(index);
    }

    /// Close the open with `key` and `number`, if it is still in the tabs.
    fn close_open(&mut self, key: &FileKey, number: u64, cx: &mut Context<Self>) {
        if let Some(index) = self.files.position_of(key, number) {
            self.remove_open(index, cx);
            self.notice = None;
        }
    }

    /// The prompt's Save: save the file, and close its tab once the save is confirmed.
    fn save_and_close(&mut self, cx: &mut Context<Self>) {
        let Some((key, number)) = self.close_prompt.take() else {
            return;
        };
        if let Some(index) = self.files.position_of(&key, number) {
            self.save_file(index, true, cx);
        }
        cx.notify();
    }

    /// The prompt's Don't save: close the tab and drop its changes.
    fn discard_and_close(&mut self, cx: &mut Context<Self>) {
        if let Some((key, number)) = self.close_prompt.take() {
            self.close_open(&key, number, cx);
        }
        cx.notify();
    }

    /// The prompt's Cancel, and Escape: keep the file open.
    fn cancel_close(&mut self, cx: &mut Context<Self>) {
        self.close_prompt = None;
        cx.notify();
    }

    /// The prompt shown before a file with unsaved changes closes. It stays until a button is
    /// pressed, and the scrim keeps clicks from reaching the file behind it.
    fn close_prompt_layer(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (key, number) = self.close_prompt.as_ref()?;
        self.files.position_of(key, *number)?;
        let name = file_name(&key.path).to_owned();
        let save = div()
            .id("editor-prompt-save")
            .h(px(32.))
            .px(px(12.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .bg(theme.primary)
            .text_size(px(13.))
            .text_color(theme.on_primary)
            .cursor_pointer()
            .child("Save")
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.save_and_close(cx)));
        let card = div()
            .w(px(380.))
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .rounded(px(10.))
            .border_1()
            .border_color(theme.line)
            .bg(theme.raised)
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.18),
                offset: point(px(0.), px(12.)),
                blur_radius: px(32.),
                spread_radius: px(0.),
            }])
            .child(div().text_size(px(13.)).child(format!(
                "Do you want to save the changes you made to {name}?"
            )))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(theme.muted)
                    .child("Your changes will be lost if you don't save them."),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        outline_button("editor-prompt-cancel", "Cancel", theme).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.cancel_close(cx)),
                        ),
                    )
                    .child(
                        outline_button("editor-prompt-discard", "Don't save", theme).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.discard_and_close(cx)),
                        ),
                    )
                    .child(save),
            );
        Some(
            div()
                .absolute()
                .top(px(0.))
                .left(px(0.))
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(hsla(0., 0., 0., 0.18))
                .occlude()
                .child(card)
                .into_any_element(),
        )
    }

    /// Save the active file through the runtime. The buffer takes the saved text only when the
    /// runtime confirms it.
    fn save_active(&mut self, cx: &mut Context<Self>) {
        if let Some(index) = self.files.active() {
            self.save_file(index, false, cx);
        }
    }

    /// Save the file at `index` through the runtime. `then_close` closes its tab once the save is
    /// confirmed.
    fn save_file(&mut self, index: usize, then_close: bool, cx: &mut Context<Self>) {
        let Some(number) = self.files.number(index) else {
            return;
        };
        let Some((key, FileState::Ready(buffer))) = self.files.get(index) else {
            return;
        };
        self.notice = None;
        let key = key.clone();
        let ticket = match buffer.save_ticket() {
            Ok(ticket) => ticket,
            Err(_) => {
                self.notice = Some(SAVE_FAILED.to_owned());
                cx.notify();
                return;
            }
        };
        let request = ticket.request.clone();
        let connection = self.session.connection.clone();
        net::run(
            cx,
            async move {
                connection
                    .save_file(request)
                    .await
                    .map_err(|_| SAVE_FAILED.to_owned())
            },
            move |tab, result, cx| tab.save_done(key, number, ticket, result, then_close, cx),
        );
    }

    fn save_done(
        &mut self,
        key: FileKey,
        number: u64,
        ticket: SaveTicket,
        result: Result<SaveOutcome, String>,
        then_close: bool,
        cx: &mut Context<Self>,
    ) {
        // An answer for a tab that was closed since the save began has nothing to show.
        let Some(index) = self.files.position_of(&key, number) else {
            return;
        };
        match result {
            Ok(SaveOutcome::Saved { file }) => {
                // Edits made while the save was in flight keep the file open.
                let clean = self.buffer_for(&key, number).is_some_and(|buffer| {
                    buffer.acknowledge(&ticket, &file);
                    !buffer.dirty() && !buffer.composing()
                });
                if then_close && clean {
                    self.close_open(&key, number, cx);
                }
            }
            Ok(SaveOutcome::Conflict { .. }) | Err(_) => {
                if self.files.active() == Some(index) {
                    self.notice = Some(SAVE_FAILED.to_owned());
                }
            }
        }
        cx.notify();
    }

    fn buffer_for(&mut self, key: &FileKey, number: u64) -> Option<&mut Buffer> {
        let index = self.files.position_of(key, number)?;
        match self.files.get_mut(index)? {
            FileState::Ready(buffer) => Some(&mut **buffer),
            _ => None,
        }
    }

    /// The buffer of the active file, once its text has loaded.
    fn active_buffer(&self) -> Option<&Buffer> {
        let index = self.files.active()?;
        match self.files.get(index)?.1 {
            FileState::Ready(buffer) => Some(&**buffer),
            _ => None,
        }
    }

    fn active_buffer_mut(&mut self) -> Option<&mut Buffer> {
        let index = self.files.active()?;
        match self.files.get_mut(index)? {
            FileState::Ready(buffer) => Some(&mut **buffer),
            _ => None,
        }
    }

    fn active_state(&self) -> Option<&FileState> {
        let index = self.files.active()?;
        self.files.get(index).map(|(_, state)| state)
    }

    fn active_file_path(&self) -> Option<String> {
        let index = self.files.active()?;
        self.files.get(index).map(|(key, _)| key.path.clone())
    }

    pub(crate) fn selection_for_chat(&self, window: &Window, cx: &gpui::App) -> Option<ChipKind> {
        if !self.in_chat {
            return None;
        }
        if self.panel.open && self.panel.tab == panel::PanelTab::Terminal {
            if let Some(chip) = self.terminal.read(cx).selection_for_chat(window) {
                return Some(chip);
            }
        }
        if !self.focus.is_focused(window) || self.quick.is_some() || self.close_prompt.is_some() {
            return None;
        }
        editor_chip(self.active_file_path()?, self.active_buffer()?)
    }

    /// Place the pill at the end of the selection's last line, or below wide code.
    fn selection_pill_position(&self, window: &Window) -> Option<Point<Pixels>> {
        if !self.in_chat
            || self.selecting
            || !self.focus.is_focused(window)
            || self.quick.is_some()
            || self.close_prompt.is_some()
        {
            return None;
        }
        let geometry = self.geometry.get()?;
        let buffer = self.active_buffer()?;
        let (range, _, last) = editor_range(buffer)?;
        if buffer.slice(range).trim().is_empty()
            || last < buffer.view.top_line
            || last >= buffer.view.top_line + geometry.rows
        {
            return None;
        }
        let right = geometry.bounds.size.width - px(202.);
        if right < px(8.) {
            return None;
        }
        let text_end = |row: usize| {
            let cols = (row.saturating_sub(1)..=row.saturating_add(1).min(buffer.line_count() - 1))
                .map(|line| {
                    text_area::expand_tabs(&buffer.slice(buffer.line_range(line)))
                        .chars()
                        .count()
                })
                .max()
                .unwrap_or(0)
                .saturating_sub(buffer.view.left_column);
            geometry.text_left - geometry.bounds.left()
                + geometry.char_width * cols as f32
                + px(12.)
        };
        let visible_end = buffer.view.top_line + geometry.rows;
        let row = (last..visible_end).find(|row| text_end(*row) <= right)?;
        let x = if row == last { text_end(row) } else { right };
        let y = geometry.line_height
            * ((row - buffer.view.top_line) as f32 - buffer.view.top_fraction as f32 + 0.5)
            - px(14.);
        Some(point(
            x,
            y.clamp(px(0.), (geometry.bounds.size.height - px(28.)).max(px(0.))),
        ))
    }

    /// The lines the code area shows, from its last paint.
    fn rows(&self) -> usize {
        self.geometry.get().map_or(1, |geometry| geometry.rows)
    }

    /// The text columns the code area shows, from its last paint.
    fn columns(&self) -> usize {
        self.geometry.get().map_or(80, |geometry| geometry.columns)
    }

    fn start_resize(&mut self, event: &MouseDownEvent) {
        self.resizing = Some((f32::from(event.position.x), self.side_width));
    }

    /// While the mouse is held, it resizes the Explorer or extends a text selection.
    fn drag_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) {
            // The button went up outside the editor, so the drag is over.
            self.end_drag();
            return;
        }
        if self.drag_panel(event, cx) {
            return;
        }
        if let Some((start_x, start_width)) = self.resizing {
            let width = start_width
                - (f32::from(event.position.x) - start_x) / crate::settings::prefs::scale_factor();
            self.side_width = width.clamp(SIDE_MIN, SIDE_MAX);
            cx.notify();
        } else {
            self.drag_selection(event.position, cx);
        }
    }

    fn finish_pointer(&mut self, cx: &mut Context<Self>) {
        let selecting = self.selecting;
        self.end_drag();
        if selecting {
            cx.notify();
        }
    }

    fn end_drag(&mut self) {
        self.resizing = None;
        self.selecting = false;
        self.end_panel_drag();
    }

    fn open_quick(&mut self, cx: &mut Context<Self>) {
        let session = self.session.clone();
        let project = self.project.clone();
        let quick = cx.new(|cx| quick_file::QuickFile::new(session, project, cx));
        let subscription = cx.subscribe(&quick, |this, _, event, cx| {
            if let quick_file::QuickFileEvent::Open(path) = event {
                this.open_path(path.clone(), cx);
            }
            this.quick = None;
            cx.notify();
        });
        self.quick = Some((quick, subscription));
        cx.notify();
    }

    fn explorer(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let list = div().flex_1().min_h_0().child(if self.history.shown {
            self.history_view(theme, cx)
        } else {
            self.explorer.clone().into_any_element()
        });
        let panel = div()
            .flex_none()
            .w(px(self.side_width))
            .h_full()
            .flex()
            .flex_col()
            .bg(theme.bg)
            .child(
                div()
                    .flex_none()
                    .h(px(TAB_HEIGHT))
                    .flex()
                    .items_center()
                    .px(px(8.))
                    .border_b_1()
                    .border_color(theme.line)
                    .bg(theme.content)
                    .text_size(px(12.))
                    .children([(true, "History"), (false, "Explorer")].into_iter().map(
                        |(history, label)| {
                            div()
                                .id(if history {
                                    "editor-show-history"
                                } else {
                                    "editor-show-explorer"
                                })
                                .px(px(8.))
                                .py(px(3.))
                                .rounded(px(5.))
                                .text_color(if self.history.shown == history {
                                    theme.text
                                } else {
                                    theme.muted
                                })
                                .when(self.history.shown == history, |s| s.bg(theme.selected))
                                .cursor_pointer()
                                .hover(move |s| s.bg(theme.hover))
                                .child(label)
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.show_history(history, cx)
                                }))
                        },
                    )),
            )
            .child(
                div()
                    .flex_none()
                    .h(px(36.))
                    .flex()
                    .items_center()
                    .px(px(6.))
                    .gap(px(1.))
                    .text_size(px(11.))
                    .when(!self.history.shown, |tools| {
                        tools
                            .child(
                                div()
                                    .id("editor-collapse-folders")
                                    .size(px(24.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(theme.hover))
                                    .child(icons::icon(icons::TOOL_LIST, px(14.), theme.secondary))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.explorer.update(cx, |tree, cx| tree.collapse(cx))
                                    })),
                            )
                            .child(
                                div()
                                    .id("editor-go-to-file")
                                    .size(px(24.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(theme.hover))
                                    .child(icons::icon(icons::SEARCH, px(14.), theme.secondary))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.open_quick(cx)
                                    })),
                            )
                            .child(div().flex_1())
                            .child(self.branch_menu(theme, cx))
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .h(px(28.))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(!self.history.shown, |row| {
                        row.child(icons::icon(icons::CHEVRON_DOWN, px(12.), theme.muted))
                            .child(icons::icon(icons::TOOL_OTHER, px(14.), theme.secondary))
                            .child(self.title().to_uppercase())
                    }),
            )
            .child(list)
            .child(
                div()
                    .flex_none()
                    .h(px(36.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .pr(px(8.))
                    .child(self.terminal_toggle(theme, cx)),
            );
        let handle = div()
            .id("editor-resize")
            .flex_none()
            .w(px(1.))
            .h_full()
            .cursor(CursorStyle::ResizeLeftRight)
            .hover(move |style| style.bg(theme.line))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, _| this.start_resize(event)),
            );
        div()
            .flex_none()
            .h_full()
            .flex()
            .flex_row()
            .child(handle)
            .child(panel)
    }

    fn file_column(
        &self,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut column = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(self.file_tabs(theme, cx))
            .child(div().flex_none().h(px(1.)).w_full().bg(theme.line));
        let notice = if matches!(self.active_state(), Some(FileState::NotOpened)) {
            Some(OPEN_FAILED)
        } else {
            self.notice.as_deref()
        };
        if let Some(notice) = notice {
            column = column.child(
                div()
                    .flex_none()
                    .min_h(px(28.))
                    .flex()
                    .items_center()
                    .px(px(12.))
                    .py(px(4.))
                    .text_size(px(12.))
                    .text_color(theme.danger)
                    .child(notice.to_owned()),
            );
        }
        column = column
            .child(div().flex_1().min_h_0().child(self.body(theme, window, cx)))
            .child(self.status_bar(theme, cx));
        if self.panel.open {
            column = column.child(self.panel_view(theme, cx));
        }
        column = column.when_some(self.quick.as_ref(), |column, (quick, _)| {
            column.child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .child(
                        div()
                            .id("quick-file-backdrop")
                            .absolute()
                            .inset_0()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                    this.quick = None;
                                    cx.notify();
                                }),
                            ),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(40.))
                            .left(px(12.))
                            .right(px(12.))
                            .child(quick.clone()),
                    ),
            )
        });
        column.when_some(self.close_prompt_layer(theme, cx), |column, layer| {
            column.child(layer)
        })
    }

    fn file_tabs(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.files.active();
        let mut strip = div()
            .id("editor-file-tabs")
            .flex_none()
            .h(px(TAB_HEIGHT))
            .flex()
            .flex_row()
            .overflow_x_hidden()
            .bg(theme.content);
        for (index, (key, state)) in self.files.iter().enumerate() {
            let selected = active == Some(index);
            let dirty = matches!(state, FileState::Ready(buffer) if buffer.dirty());
            let name = file_name(&key.path).to_owned();
            let text_color = if selected { theme.text } else { theme.muted };
            let group = SharedString::from(format!("editor-file-{index}"));
            // Unsaved edits keep their dot beside the name, independent of the close control.
            let mut close = div()
                .id(SharedString::from(format!("editor-file-close-{index}")))
                .absolute()
                .top(px(7.))
                .left(px(3.))
                .w(px(22.))
                .h(px(22.))
                .rounded(px(4.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |style| style.bg(theme.hover))
                .child(icons::icon(icons::CLOSE, px(12.), text_color))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.close_file(index, window, cx)
                }));
            if !selected {
                close = close.invisible();
            }
            let close = close.group_hover(group.clone(), |style| style.visible());
            let slot = div()
                .relative()
                .flex_none()
                .w(px(28.))
                .h_full()
                .child(close);
            let select = div()
                .id(SharedString::from(format!("editor-file-select-{index}")))
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_row()
                .items_center()
                .pl(px(11.))
                .gap(px(7.))
                .cursor_pointer()
                .hover(move |style| style.bg(theme.hover))
                .child(icons::icon(
                    explorer::file_icon(&key.path),
                    px(14.),
                    explorer::file_color(&key.path, theme),
                ))
                .child(div().min_w_0().single_line().child(name))
                .when(dirty, |tab| {
                    tab.child(div().size(px(7.)).rounded_full().bg(gpui::rgb(0xe7bb72)))
                })
                .on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.activate_file(index, cx)),
                );
            strip = strip.child(
                div()
                    .id(SharedString::from(format!("editor-file-{index}")))
                    .group(group)
                    .flex_none()
                    .min_w(px(120.))
                    .max_w(px(220.))
                    .h_full()
                    .flex()
                    .flex_row()
                    .border_r_1()
                    .border_color(theme.line)
                    .text_color(text_color)
                    .when(selected, |tab| {
                        tab.bg(theme.selected)
                            .border_b(px(2.))
                            .border_color(theme.accent)
                    })
                    .child(select)
                    .child(slot),
            );
        }
        strip.child(div().flex_1()).child(
            div()
                .id("editor-toggle-tree")
                .size(px(28.))
                .my_auto()
                .rounded(px(6.))
                .when(self.tree_open, |button| button.bg(theme.selected))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |s| s.bg(theme.hover))
                .child(icons::icon(icons::PANEL, px(14.), theme.secondary))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.tree_open = !this.tree_open;
                    cx.notify();
                })),
        )
    }

    /// The area under the tabs: the code, or the empty editor.
    fn body(&self, theme: Theme, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        match self.active_state() {
            Some(FileState::Ready(_)) => {
                let code = CodeArea {
                    editor: cx.entity(),
                    focus: self.focus.clone(),
                };
                let area =
                    div()
                        .size_full()
                        .relative()
                        .cursor(CursorStyle::IBeam)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, event: &MouseDownEvent, window, cx| {
                                this.press_text(event, window, cx)
                            }),
                        )
                        .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                            this.hover_text(event, cx)
                        }))
                        .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, _, cx| {
                            this.scroll_text(event, cx)
                        }))
                        .child(code)
                        .children(self.selection_pill_position(window).map(|at| {
                            div()
                                .absolute()
                                .left(at.x)
                                .top(at.y)
                                .child(crate::chat::surface_selection_pill(theme))
                        }));
                area.when_some(self.hover_popup(theme), |area, popup| area.child(popup))
                    .when_some(self.completion_popup(theme, cx), |area, popup| {
                        area.child(popup)
                    })
                    .into_any_element()
            }
            Some(FileState::Loading | FileState::NotOpened) => div().into_any_element(),
            None => div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .p(px(24.))
                .child(div().text_size(px(14.)).child("No file open"))
                .child(
                    outline_button(("editor-empty-search", 0usize), "Go to file…", theme)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.open_quick(cx))),
                )
                .into_any_element(),
        }
    }
}

impl Render for EditorTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        let active = self.active_file_path();
        self.explorer
            .update(cx, |explorer, cx| explorer.set_active(active, cx));
        let root = div()
            .id("editor-tab")
            .key_context("CodeEditor")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(13.))
            .text_color(theme.text)
            .on_mouse_move(
                cx.listener(|this, event: &MouseMoveEvent, _, cx| this.drag_move(event, cx)),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.finish_pointer(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.finish_pointer(cx)),
            );
        let workspace = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_row()
            .child(self.file_column(theme, window, cx))
            .when(self.tree_open, |row| row.child(self.explorer(theme, cx)));
        input::bind_actions(root, cx).child(workspace)
    }
}

fn editor_range(buffer: &Buffer) -> Option<(std::ops::Range<usize>, usize, usize)> {
    let range = buffer.selections().first()?.range();
    if range.is_empty() {
        return None;
    }
    let (first, _) = buffer.position(range.start);
    let (end, column) = buffer.position(range.end);
    let last = if column == 0 && end > first {
        end - 1
    } else {
        end
    };
    Some((range, first, last))
}

fn editor_chip(path: String, buffer: &Buffer) -> Option<ChipKind> {
    let (range, first, last) = editor_range(buffer)?;
    let text = buffer.slice(range);
    if text.trim().is_empty() {
        return None;
    }
    Some(ChipKind::Editor {
        path,
        lines: Some((first as u32 + 1, last as u32 + 1)),
        text,
        note: String::new(),
    })
}

/// The last part of a path: the name a file tab shows.
fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_client::http::HttpConnection;
    use kanto_contracts::projects::editor::FileRevision;

    pub(super) fn with_editor_file(
        cx: &mut gpui::TestAppContext,
        test: impl FnOnce(&mut EditorTab, &mut Context<EditorTab>),
    ) {
        static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
            std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
        cx.update(|cx| cx.set_global(net::Runtime(RUNTIME.handle().clone())));
        cx.new(|cx| {
            let mut tab = EditorTab::new(
                Session {
                    runtime_id: "test".into(),
                    connection: HttpConnection::new("http://localhost:9", "test-token")
                        .unwrap()
                        .into(),
                },
                "project".into(),
                cx,
            );
            let target = FileTarget {
                project_directory_id: tab.project.clone(),
                path: "main.rs".into(),
            };
            let mut buffer = Buffer::open(FileSnapshot {
                target: target.clone(),
                revision: FileRevision("0".repeat(64)),
                content: String::new(),
            })
            .unwrap();
            buffer.insert(buffer.revision(), "draft").unwrap();
            tab.files.open_or_focus(
                FileKey {
                    project: target.project_directory_id,
                    path: target.path,
                },
                || FileState::Ready(Box::new(buffer)),
            );
            tab
        })
        .update(cx, test);
    }

    #[test]
    fn editor_chip_names_only_the_lines_the_selection_touches() {
        let mut buffer = Buffer::open(FileSnapshot {
            target: FileTarget {
                project_directory_id: "project".into(),
                path: "src/pipeline.py".into(),
            },
            revision: FileRevision("0".repeat(64)),
            content: "first\nsecond\nthird".into(),
        })
        .unwrap();
        buffer
            .select(vec![kanto_frontend_shared::editor::Selection {
                anchor: 13,
                head: 0,
            }])
            .unwrap();
        let chip = editor_chip("src/pipeline.py".into(), &buffer).unwrap();
        assert_eq!(chip.label(), "pipeline.py · L1–2");
        assert!(matches!(chip, ChipKind::Editor { text, .. } if text == "first\nsecond\n"));
    }

    #[gpui::test]
    fn a_failed_read_cannot_replace_an_existing_dirty_buffer(cx: &mut gpui::TestAppContext) {
        with_editor_file(cx, |tab, cx| {
            let (key, _) = tab.files.get(0).unwrap();
            tab.file_loaded(
                key.clone(),
                tab.files.number(0).unwrap(),
                Err(String::new()),
                cx,
            );
            assert_eq!(tab.active_buffer().unwrap().source(), "draft");
            assert!(tab.active_buffer().unwrap().dirty());
            assert!(tab.notice.is_none());
        });
    }

    #[gpui::test]
    fn a_failed_save_keeps_the_buffer_and_shows_the_action_line(cx: &mut gpui::TestAppContext) {
        with_editor_file(cx, |tab, cx| {
            let (key, _) = tab.files.get(0).unwrap();
            let ticket = tab.active_buffer().unwrap().save_ticket().unwrap();
            tab.save_done(
                key.clone(),
                tab.files.number(0).unwrap(),
                ticket,
                Err(String::new()),
                true,
                cx,
            );
            assert_eq!(tab.active_buffer().unwrap().source(), "draft");
            assert!(tab.active_buffer().unwrap().dirty());
            assert_eq!(tab.notice.as_deref(), Some(SAVE_FAILED));
        });
    }
}

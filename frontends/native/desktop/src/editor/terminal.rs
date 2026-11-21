//! A terminal: one shell on the runtime, shown in the editor's bottom panel and in the chat's right
//! sidebar. The protocol is `kanto_frontend_shared::terminal`. This module sends the requests a session
//! hands out, maps key presses to the bytes a shell reads, sizes the grid to the screen, and draws the
//! rows with their colours. While the terminal runs, a short tick asks the session for its next step.

use super::language;
use super::text_area::{column_width, FONT_SIZE, LINE_HEIGHT};
use crate::{
    motion, net,
    session::Session,
    settings::layout::outline_button,
    theme::{px, Theme},
};
use gpui::{
    canvas, div, fill, font, point, prelude::*, rgb, size, AnyElement, Bounds, ClickEvent, Context,
    FocusHandle, Font, FontStyle, FontWeight, Hsla, KeyDownEvent, Keystroke, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, StyledText, TextRun,
    UnderlineStyle, Window,
};
use kanto_client::terminal::execute;
use kanto_contracts::projects::terminal::{
    TerminalAction, TerminalCell, TerminalColor, TerminalCommand, TerminalPhase, TerminalRow,
    TerminalScope, TerminalScreen, TerminalSize,
};
use kanto_frontend_shared::{
    conversations::chips::ChipKind,
    terminal::{
        encode_key, fit_size, valid_paste, Call, Key, KeyName, NotSent, Outcome, TerminalReply,
        TerminalRequest, TerminalSession,
    },
};
use std::{cell::Cell, rc::Rc, time::Duration};

/// How often the view asks the runtime for the terminal's next step while the shell runs.
const TICK: Duration = Duration::from_millis(150);
const START_FAILED: &str = "Couldn't start the terminal. Try again.";
const INPUT_REFUSED: &str = "Couldn't send to the terminal. Try again.";

/// The grid asked for before the screen has been measured.
fn fallback_size() -> TerminalSize {
    fit_size(24, 80)
}

/// One terminal view. The editor's panel and the chat's sidebar each own one.
pub struct TerminalView {
    session: Session,
    project: String,
    /// The chat the shell runs in. A shell needs a chat whose project is `project`.
    chat: Option<i64>,
    /// What the view says when it has no chat to run in.
    no_chat: &'static str,
    /// Names this view's operations to the runtime.
    owner: String,
    /// The protocol state, once the user has started a shell.
    state: Option<TerminalSession>,
    /// What the view has to say: a refusal, or a call that failed.
    message: Option<String>,
    /// Whether a tick loop is running. At most one is.
    ticking: bool,
    /// Keyboard focus, while the screen is shown.
    focus: FocusHandle,
    restart_focus: FocusHandle,
    /// The grid the screen was last measured at. The next request asks the shell for it.
    grid: Rc<Cell<Option<TerminalSize>>>,
    geometry: Rc<Cell<Option<(Bounds<Pixels>, Pixels)>>>,
    selection: Option<ScreenSelection>,
    dragging: bool,
    opened: bool,
    starting_by_request: bool,
    start_failed: bool,
}

impl TerminalView {
    pub fn new(
        session: Session,
        project: String,
        chat: Option<i64>,
        no_chat: &'static str,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            session,
            project,
            chat,
            no_chat,
            owner: language::new_epoch(),
            state: None,
            message: None,
            ticking: false,
            focus: cx.focus_handle(),
            restart_focus: cx.focus_handle(),
            grid: Rc::new(Cell::new(None)),
            geometry: Rc::new(Cell::new(None)),
            selection: None,
            dragging: false,
            opened: false,
            starting_by_request: false,
            start_failed: false,
        }
    }

    pub(crate) fn focus(&self, window: &mut Window) {
        window.focus(&self.focus);
    }

    fn painted_screen(&self) -> Option<&TerminalScreen> {
        self.state.as_ref()?.snapshot()?.screen.as_ref()
    }

    pub(crate) fn selection_for_chat(&self, window: &Window) -> Option<ChipKind> {
        if !self.focus.is_focused(window) {
            return None;
        }
        terminal_chip(self.painted_screen()?, self.selection?)
    }

    fn cell_at(&self, position: Point<Pixels>) -> Option<(usize, usize)> {
        let (bounds, width) = self.geometry.get()?;
        let screen = self.painted_screen()?;
        let row = ((f32::from(position.y - bounds.top()) / LINE_HEIGHT).floor() as usize)
            .min(screen.rows.len().checked_sub(1)?);
        let col = ((f32::from(position.x - bounds.left()) / f32::from(width)).floor() as usize)
            .min(screen.rows[row].cells.len().checked_sub(1)?);
        Some((row, col))
    }

    fn extend_selection(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if !self.dragging {
            return;
        }
        if let (Some(head), Some(selection)) = (self.cell_at(position), &mut self.selection) {
            if selection.head != head {
                selection.head = head;
                cx.notify();
            }
        }
    }

    fn release_selection(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.dragging {
            self.extend_selection(event.position, cx);
            self.dragging = false;
            cx.notify();
        }
    }

    fn screen_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection.take().is_some() {
            self.dragging = false;
            cx.notify();
        }
        let key = &event.keystroke;
        if self.state.as_ref().is_some_and(can_restart)
            && key.key == "tab"
            && !key.modifiers.control
            && !key.modifiers.alt
            && !key.modifiers.platform
        {
            window.focus(&self.restart_focus);
            cx.notify();
            cx.stop_propagation();
        } else {
            self.key(key, cx);
        }
    }

    /// The grid the next request asks for: the measured screen, or the fallback before it is known.
    fn grid_size(&self) -> TerminalSize {
        self.grid.get().unwrap_or_else(fallback_size)
    }

    fn restart(&mut self, cx: &mut Context<Self>) {
        if self.state.as_ref().is_some_and(can_restart) {
            self.start(true, cx);
        }
    }

    /// Starts a shell in the chosen conversation.
    fn start(&mut self, by_request: bool, cx: &mut Context<Self>) {
        if self.state.as_ref().is_some_and(|state| !can_restart(state)) {
            return;
        }
        let Some(chat) = self.chat else {
            self.message = Some(self.no_chat.to_owned());
            cx.notify();
            return;
        };
        self.selection = None;
        self.dragging = false;
        let scope = TerminalScope {
            runtime_id: self.session.runtime_id.clone(),
            project_directory_id: self.project.clone(),
            chat_id: chat,
        };
        let mut session = TerminalSession::new(scope);
        self.starting_by_request = by_request;
        self.start_failed = false;
        match session.start(&format!("desktop-{}", self.owner), self.grid_size()) {
            Ok(request) => {
                self.state = Some(session);
                self.message = None;
                self.send(request, cx);
                self.keep_ticking(cx);
            }
            Err(_) => self.start_failed = std::mem::take(&mut self.starting_by_request),
        }
        cx.notify();
    }

    /// Asks the shell to stop. The screen shows the stop once the runtime confirms it.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.state.as_mut() else {
            return;
        };
        match state.close() {
            Ok(request) => self.send(request, cx),
            Err(refused) => self.message = Some(refusal_text(refused).to_owned()),
        }
        cx.notify();
    }

    /// Runs one request of the session and hands its reply back to the session.
    fn send(&self, request: TerminalRequest, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        net::run(
            cx,
            async move { Ok::<TerminalReply, String>(execute(&connection, request).await) },
            |view, reply, cx| view.replied(reply, cx),
        );
    }

    fn replied(&mut self, reply: Result<TerminalReply, String>, cx: &mut Context<Self>) {
        let selected_text = |view: &Self| {
            let screen = view.painted_screen()?;
            Some((screen.size, view.selection?.text(screen)))
        };
        let before = selected_text(self);
        match reply {
            Ok(reply) => {
                if let Some(state) = self.state.as_mut() {
                    let start = matches!(&reply.request.call, Call::Start(_));
                    let input = matches!(
                        &reply.request.call,
                        Call::Command(TerminalCommand {
                            action: TerminalAction::Input { .. },
                            ..
                        })
                    );
                    match state.apply(reply) {
                        Some(Outcome::Failed { kept: false, .. }) if start => {
                            self.start_failed = std::mem::take(&mut self.starting_by_request);
                        }
                        Some(Outcome::Snapshot { .. }) => {
                            match state.snapshot().map(|snapshot| &snapshot.status.phase) {
                                Some(TerminalPhase::Failed) => {
                                    self.start_failed |=
                                        std::mem::take(&mut self.starting_by_request);
                                }
                                Some(TerminalPhase::Starting) | None => {}
                                _ => self.starting_by_request = false,
                            }
                        }
                        Some(Outcome::Failed { kept: false, .. }) if input => {
                            self.message = Some(INPUT_REFUSED.to_owned());
                        }
                        _ => {}
                    }
                }
            }
            Err(_) => {}
        }
        if before != selected_text(self) {
            self.selection = None;
            self.dragging = false;
        }
        cx.notify();
    }

    /// Keeps the tick loop running while the shell lives. The loop ends when the view is dropped, or
    /// when the shell has stopped.
    fn keep_ticking(&mut self, cx: &mut Context<Self>) {
        if self.ticking {
            return;
        }
        self.ticking = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(TICK).await;
            let Ok(more) = this.update(cx, |view, cx| view.tick(cx)) else {
                break;
            };
            if !more {
                break;
            }
        })
        .detach();
    }

    /// One tick: asks the session for its next request and sends it. Returns whether the shell still
    /// needs ticks.
    fn tick(&mut self, cx: &mut Context<Self>) -> bool {
        let grid = self.grid_size();
        let (request, live) = match self.state.as_mut() {
            Some(state) => {
                let request = next_request(state, grid);
                let live = !state.unavailable()
                    && state.snapshot().map_or_else(
                        || state.pending().is_some(),
                        |snapshot| !snapshot.status.cleanup_confirmed,
                    );
                (request, live)
            }
            None => (None, false),
        };
        if let Some(request) = request {
            self.send(request, cx);
        }
        if !live {
            self.ticking = false;
        }
        live
    }

    /// A key press on the screen: typed bytes for the shell, or a paste on Ctrl+Shift+V.
    fn key(&mut self, keystroke: &Keystroke, cx: &mut Context<Self>) {
        let Some(state) = self.state.as_mut() else {
            return;
        };
        let outcome =
            if keystroke.modifiers.control && keystroke.modifiers.shift && keystroke.key == "v" {
                match cx.read_from_clipboard().and_then(|item| item.text()) {
                    Some(text) if valid_paste(&text) => Some(state.input(text, true)),
                    Some(_) => {
                        self.message = Some(INPUT_REFUSED.to_owned());
                        None
                    }
                    None => None,
                }
            } else {
                let modes = state
                    .snapshot()
                    .and_then(|snapshot| snapshot.screen.as_ref())
                    .map(|screen| screen.modes)
                    .unwrap_or_default();
                key_of(keystroke)
                    .and_then(|key| encode_key(key, modes))
                    .map(|text| state.input(text, false))
            };
        match outcome {
            Some(Ok(request)) => {
                self.message = None;
                if let Some(request) = request {
                    self.send(request, cx);
                }
            }
            Some(Err(_)) => self.message = Some(INPUT_REFUSED.to_owned()),
            None => {}
        }
        cx.notify();
    }

    fn status_line(&self) -> Option<String> {
        if self.start_failed {
            Some(START_FAILED.to_owned())
        } else {
            self.state.as_ref().and_then(status_detail)
        }
    }

    /// The initial start control; ended shells restart beside their status below.
    fn toolbar(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        if self.state.is_some() {
            div().into_any_element()
        } else {
            div()
                .flex_none()
                .flex()
                .flex_row()
                .child(
                    outline_button(("terminal-start", 0usize), "Start terminal", theme)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.start(true, cx))),
                )
                .into_any_element()
        }
    }

    /// The screen: the rows the runtime sent, the cursor on its cell while the shell runs, and the
    /// keys it takes while focused. A measured overlay sets the grid the shell is asked for.
    fn screen(
        &self,
        state: &TerminalSession,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let base = font(theme.mono);
        let grid = self.grid.clone();
        let geometry = self.geometry.clone();
        let measure_font = base.clone();
        let spans = self
            .selection
            .zip(self.painted_screen())
            .filter(|(selection, _)| selection.anchor != selection.head)
            .map(|(selection, screen)| {
                screen
                    .rows
                    .iter()
                    .enumerate()
                    .filter_map(|(index, row)| Some((index, selection.cols(index, row)?)))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let measure = canvas(
            move |bounds, window, _| {
                let cell_width = column_width(window, &measure_font, theme.text);
                geometry.set(Some((bounds, cell_width)));
                let char_width = f32::from(cell_width);
                let rows = (f32::from(bounds.size.height) / LINE_HEIGHT).floor();
                let columns = (f32::from(bounds.size.width) / char_width).floor();
                if rows >= 2. && columns >= 2. {
                    grid.set(Some(fit_size(rows as u16, columns as u16)));
                }
                spans
                    .into_iter()
                    .map(|(row, cols)| {
                        fill(
                            Bounds::new(
                                bounds.origin
                                    + point(
                                        cell_width * cols.start as f32,
                                        px(row as f32 * LINE_HEIGHT),
                                    ),
                                size(cell_width * cols.len() as f32, px(LINE_HEIGHT)),
                            ),
                            Hsla {
                                a: 0.28,
                                ..theme.accent
                            },
                        )
                    })
                    .collect::<Vec<_>>()
            },
            |_, quads, window, _| {
                for quad in quads {
                    window.paint_quad(quad);
                }
            },
        )
        .absolute()
        .size_full();
        let mut lines = div().flex_none().flex().flex_col();
        if let Some(screen) = state
            .snapshot()
            .and_then(|snapshot| snapshot.screen.as_ref())
        {
            for (index, row) in screen.rows.iter().enumerate() {
                let cursor = (state.is_running()
                    && screen.cursor_visible
                    && index == usize::from(screen.cursor_row))
                .then_some(usize::from(screen.cursor_col));
                lines = lines.child(row_line(row, cursor, theme, &base));
            }
        }
        div()
            .id("terminal-screen")
            .key_context("CodeTerminal")
            .track_focus(&self.focus)
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus);
                    this.selection = this.cell_at(event.position).map(|cell| ScreenSelection {
                        anchor: cell,
                        head: cell,
                    });
                    this.dragging = this.selection.is_some();
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                this.extend_selection(event.position, cx);
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release_selection))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release_selection))
            .on_key_down(cx.listener(Self::screen_key))
            .child(lines)
            .child(measure)
            .when(
                self.chat.is_some() && !self.dragging && self.selection_for_chat(window).is_some(),
                |screen| {
                    screen.child(
                        div()
                            .absolute()
                            .top(px(4.))
                            .right(px(4.))
                            .child(crate::chat::surface_selection_pill(theme)),
                    )
                },
            )
            .into_any_element()
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        if !self.opened && self.chat.is_some() {
            self.opened = true;
            self.start(false, cx);
            window.focus(&self.focus);
        }
        let mut column = div()
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(4.))
            .pt(px(8.))
            .px(px(8.))
            .text_size(px(FONT_SIZE))
            .text_color(theme.text);
        // Without a chat that selects this project there is nothing to start, so the reason is shown.
        if self.chat.is_some() {
            column = column.child(self.toolbar(theme, cx));
        } else if self.state.is_none() {
            column = column.child(div().text_color(theme.danger).child(self.no_chat));
        }
        if let Some(state) = &self.state {
            column = column.child(self.screen(state, theme, window, cx));
        }
        let settled = self.state.as_ref().is_some_and(can_restart);
        let detail = self.status_line();
        if detail.is_some() || self.message.is_some() || settled {
            column = column.child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    // Cancel the pane's 8px inset so the separator spans its full width.
                    .mx(px(-8.))
                    .px(px(16.))
                    .py(px(5.))
                    .min_h(px(27.))
                    .border_t_1()
                    .border_color(theme.line)
                    .text_size(px(12.))
                    .text_color(theme.muted)
                    .children(detail.map(|detail| {
                        div()
                            .text_color(if self.start_failed {
                                theme.danger
                            } else {
                                theme.muted
                            })
                            .child(detail)
                    }))
                    .children(
                        self.message
                            .iter()
                            .map(|message| div().text_color(theme.danger).child(message.clone())),
                    )
                    .when(settled, |row| {
                        row.child(
                            motion::feedback(
                                div()
                                    .id("terminal-restart")
                                    .track_focus(&self.restart_focus),
                                gpui::transparent_black(),
                                theme.hover,
                                theme.selected,
                                theme.motion,
                            )
                            .relative()
                            .rounded(px(4.))
                            .px(px(8.))
                            .py(px(4.))
                            .min_h(px(30.))
                            .cursor_pointer()
                            .child("Restart")
                            .when(self.restart_focus.is_focused(window), |button| {
                                button.child(
                                    div()
                                        .absolute()
                                        .top(px(-4.))
                                        .bottom(px(-4.))
                                        .left(px(-4.))
                                        .right(px(-4.))
                                        .rounded(px(8.))
                                        .border_2()
                                        .border_color(theme.accent),
                                )
                            })
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.restart(cx);
                                this.focus(window);
                            }))
                            .on_key_down(cx.listener(
                                |this, event: &KeyDownEvent, window, cx| {
                                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                        cx.stop_propagation();
                                        this.restart(cx);
                                        this.focus(window);
                                    } else if event.keystroke.key == "tab" {
                                        cx.stop_propagation();
                                        this.focus(window);
                                        cx.notify();
                                    }
                                },
                            )),
                        )
                    }),
            );
        }
        column
    }
}

#[derive(Clone, Copy)]
struct ScreenSelection {
    anchor: (usize, usize),
    head: (usize, usize),
}

impl ScreenSelection {
    fn cols(self, index: usize, row: &TerminalRow) -> Option<std::ops::Range<usize>> {
        let first = self.anchor.min(self.head);
        let last = self.anchor.max(self.head);
        if index < first.0 || index > last.0 {
            return None;
        }
        let mut start = if index == first.0 { first.1 } else { 0 };
        let mut end = if index == last.0 {
            last.1 + 1
        } else {
            row.cells.len()
        };
        if row.cells.get(start).is_some_and(|cell| cell.continuation) {
            start = start.saturating_sub(1);
        }
        if row.cells.get(end).is_some_and(|cell| cell.continuation) {
            end += 1;
        }
        Some(start.min(row.cells.len())..end.min(row.cells.len()))
    }

    fn text(self, screen: &TerminalScreen) -> String {
        if self.anchor == self.head {
            return String::new();
        }
        let first = self.anchor.min(self.head).0;
        let last = self.anchor.max(self.head).0;
        let mut text = String::new();
        for (index, row) in screen.rows.iter().enumerate().take(last + 1).skip(first) {
            let mut line = String::new();
            if let Some(cols) = self.cols(index, row) {
                for cell in &row.cells[cols] {
                    if !cell.continuation {
                        line.push_str(if cell.text.is_empty() {
                            " "
                        } else {
                            &cell.text
                        });
                    }
                }
            }
            if row.wrapped && index != last {
                text.push_str(&line);
            } else {
                text.push_str(line.trim_end_matches(' '));
                if index != last {
                    text.push('\n');
                }
            }
        }
        text
    }
}

fn terminal_chip(screen: &TerminalScreen, selection: ScreenSelection) -> Option<ChipKind> {
    let text = selection.text(screen);
    if text.trim().is_empty() {
        return None;
    }
    Some(ChipKind::Terminal {
        source: None,
        text,
        note: String::new(),
    })
}

fn next_request(state: &mut TerminalSession, size: TerminalSize) -> Option<TerminalRequest> {
    // Recover the screen first. A failed read must not replay any input.
    state.poll(size, state.observation_failed())
}

/// A failed shell can be restarted even when its cleanup cannot be confirmed.
fn can_restart(state: &TerminalSession) -> bool {
    match state.snapshot() {
        None => state.pending().is_none(),
        Some(snapshot) => {
            snapshot.status.phase == TerminalPhase::Failed
                || (snapshot.status.cleanup_confirmed && status_detail(state).is_some())
        }
    }
}

/// Only ended phases have a line. Start failures are silent unless Restart failed.
fn status_detail(state: &TerminalSession) -> Option<String> {
    let status = &state.snapshot()?.status;
    let label = match status.phase {
        TerminalPhase::Exited => {
            return Some(match status.exit_code {
                Some(code) => format!("Exited · exit {code}"),
                None => "Exited".into(),
            });
        }
        TerminalPhase::Closed => "Stopped",
        TerminalPhase::Failed => return None,
        TerminalPhase::OutputLimit => "Output limit reached",
        TerminalPhase::TimedOut => "Time limit reached",
        TerminalPhase::Revoked => "Access was turned off",
        TerminalPhase::Starting
        | TerminalPhase::Running
        | TerminalPhase::Closing
        | TerminalPhase::Eof => {
            return None;
        }
    };
    Some(label.into())
}

/// Full host access is independent of the agent's access setting.
pub(crate) fn access_badge(theme: Theme) -> gpui::Div {
    div()
        .flex_none()
        .h(px(26.))
        .px(px(9.))
        .rounded(px(7.))
        .border_1()
        .border_color(theme.line)
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(11.))
        .text_color(theme.secondary)
        .child(crate::icons::icon(
            crate::icons::SET_SECURITY,
            px(12.),
            theme.secondary,
        ))
        .child("Unrestricted")
}

/// What the view says when the session refuses a step.
fn refusal_text(refused: NotSent) -> &'static str {
    match refused {
        NotSent::Busy => "The terminal is busy. Try again in a moment.",
        NotSent::NotStarted => "The terminal has not started.",
        NotSent::Stopping => "The terminal is stopping.",
        NotSent::NotReady => "The terminal isn't ready; input wasn't sent.",
        NotSent::TooMuchInput => "Too much input at once; this wasn't sent.",
        NotSent::InvalidOwner => START_FAILED,
        NotSent::Unavailable => "The terminal is gone. Start a new one.",
    }
}

/// The terminal's view of a key press, or None for keys a terminal does not take.
fn key_of(keystroke: &Keystroke) -> Option<Key> {
    let name = match keystroke.key.as_str() {
        "enter" => KeyName::Enter,
        "tab" => KeyName::Tab,
        "backspace" => KeyName::Backspace,
        "escape" => KeyName::Escape,
        "up" => KeyName::Up,
        "down" => KeyName::Down,
        "left" => KeyName::Left,
        "right" => KeyName::Right,
        "home" => KeyName::Home,
        "end" => KeyName::End,
        "pageup" => KeyName::PageUp,
        "pagedown" => KeyName::PageDown,
        "insert" => KeyName::Insert,
        "delete" => KeyName::Delete,
        name => match name
            .strip_prefix('f')
            .and_then(|digits| digits.parse::<u8>().ok())
            .filter(|number| (1..=12).contains(number))
        {
            Some(number) => KeyName::Function(number),
            None => {
                // Any other key is the character it types, or the letter it is named by.
                let text = keystroke.key_char.as_deref().unwrap_or(name);
                let mut chars = text.chars();
                match (chars.next(), chars.next()) {
                    (Some(character), None) => KeyName::Char(character),
                    _ => return None,
                }
            }
        },
    };
    Some(Key {
        name,
        ctrl: keystroke.modifiers.control,
        alt: keystroke.modifiers.alt,
        shift: keystroke.modifiers.shift,
        keypad: false,
    })
}

/// How one cell is drawn: its colours, and whether it is bold, italic or underlined.
#[derive(Clone, Copy, PartialEq)]
struct Look {
    fg: Hsla,
    bg: Option<Hsla>,
    bold: bool,
    italic: bool,
    underline: bool,
}

/// The colour of a cell's foreground or background. None is the default colour, which the screen
/// draws in the theme's own colours.
fn colour(colour: TerminalColor) -> Option<Hsla> {
    match colour {
        TerminalColor::Default => None,
        TerminalColor::Indexed { index } => Some(palette(index)),
        TerminalColor::Rgb { r, g, b } => {
            Some(rgb(u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)).into())
        }
    }
}

/// The xterm palette: the sixteen basic colours, a six-level colour cube, and a grey ramp.
fn palette(index: u8) -> Hsla {
    const BASIC: [u32; 16] = [
        0x000000, 0xcd0000, 0x00cd00, 0xcdcd00, 0x0000ee, 0xcd00cd, 0x00cdcd, 0xe5e5e5, 0x7f7f7f,
        0xff0000, 0x00ff00, 0xffff00, 0x5c5cff, 0xff00ff, 0x00ffff, 0xffffff,
    ];
    let value = match index {
        0..=15 => BASIC[usize::from(index)],
        16..=231 => {
            let cube = u32::from(index - 16);
            let level = |step: u32| if step == 0 { 0 } else { 55 + 40 * step };
            (level(cube / 36) << 16) | (level(cube / 6 % 6) << 8) | level(cube % 6)
        }
        232..=255 => {
            let grey = 8 + 10 * u32::from(index - 232);
            (grey << 16) | (grey << 8) | grey
        }
    };
    rgb(value).into()
}

/// The look of a cell. The cursor cell swaps its colours, as a hardware cursor block does. An
/// inverse cell does too, and inverse with the cursor on it swaps back.
fn look_of(cell: &TerminalCell, cursor: bool, theme: Theme) -> Look {
    let mut fg = colour(cell.foreground).unwrap_or(theme.text);
    let mut bg = colour(cell.background);
    if cell.inverse != cursor {
        let swapped = bg.unwrap_or(theme.bg);
        bg = Some(fg);
        fg = swapped;
    }
    if cell.dim {
        fg.a *= 0.6;
    }
    Look {
        fg,
        bg,
        bold: cell.bold,
        italic: cell.italic,
        underline: cell.underline,
    }
}

/// One row as a line of text, with its colours and attributes as runs. Empty cells, the second half
/// of a wide character, take no text of their own.
fn row_line(row: &TerminalRow, cursor: Option<usize>, theme: Theme, base: &Font) -> AnyElement {
    let mut text = String::new();
    let mut runs: Vec<(Look, usize)> = Vec::new();
    let end = row
        .cells
        .iter()
        .rposition(|cell| !cell.text.is_empty())
        .into_iter()
        .chain(cursor)
        .max()
        .map_or(0, |last| last + 1);
    for (index, cell) in row.cells.iter().take(end).enumerate() {
        if cell.continuation {
            continue;
        }
        let look = look_of(cell, cursor == Some(index), theme);
        let contents = if cell.text.is_empty() {
            " "
        } else {
            &cell.text
        };
        text.push_str(contents);
        match runs.last_mut() {
            Some((last, len)) if *last == look => *len += contents.len(),
            _ => runs.push((look, contents.len())),
        }
    }
    let line = div().flex_none().h(px(LINE_HEIGHT)).whitespace_nowrap();
    if runs.is_empty() {
        return line.into_any_element();
    }
    let runs: Vec<TextRun> = runs
        .into_iter()
        .map(|(look, len)| {
            let mut run_font = base.clone();
            if look.bold {
                run_font.weight = FontWeight::BOLD;
            }
            if look.italic {
                run_font.style = FontStyle::Italic;
            }
            TextRun {
                len,
                font: run_font,
                color: look.fg,
                background_color: look.bg,
                underline: look.underline.then(|| UnderlineStyle {
                    thickness: px(1.),
                    color: Some(look.fg),
                    wavy: false,
                }),
                strikethrough: None,
            }
        })
        .collect();
    line.child(StyledText::new(SharedString::from(text)).with_runs(runs))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_chip_joins_wrapped_rows_and_keeps_real_line_breaks() {
        let row = |text: &str, wrapped| TerminalRow {
            cells: text
                .chars()
                .map(|c| TerminalCell {
                    text: c.to_string(),
                    wide: false,
                    continuation: false,
                    foreground: TerminalColor::Default,
                    background: TerminalColor::Default,
                    bold: false,
                    dim: false,
                    italic: false,
                    underline: false,
                    inverse: false,
                })
                .collect(),
            wrapped,
        };
        let screen = TerminalScreen {
            size: fit_size(3, 5),
            rows: vec![row("xhell", true), row("o", false), row("bye !", false)],
            cursor_row: 0,
            cursor_col: 0,
            cursor_visible: false,
            scrollback: 0,
            scrollback_available: 0,
            modes: Default::default(),
        };
        let selection = ScreenSelection {
            anchor: (2, 2),
            head: (0, 1),
        };
        let chip = terminal_chip(&screen, selection).unwrap();
        assert_eq!(chip.label(), "Terminal · 2 lines");
        assert!(matches!(chip, ChipKind::Terminal { text, .. } if text == "hello\nbye"));
    }

    fn key(source: &str) -> Option<Key> {
        key_of(&Keystroke::parse(source).unwrap())
    }

    fn started(
        phase: kanto_contracts::projects::terminal::TerminalPhase,
        detail: Option<&str>,
        exit_code: Option<u32>,
    ) -> TerminalSession {
        use kanto_contracts::projects::terminal::*;
        let scope = TerminalScope {
            runtime_id: "runtime".into(),
            project_directory_id: "project".into(),
            chat_id: 1,
        };
        let mut state = TerminalSession::new(scope.clone());
        let request = state.start("desktop-test", fallback_size()).unwrap();
        state.apply(TerminalReply {
            request,
            result: Ok(TerminalSnapshot {
                scope,
                session_id: "shell".into(),
                revision: 1,
                next_sequence: 1,
                status: TerminalStatus {
                    phase: phase.clone(),
                    detail: detail.map(str::to_owned),
                    exit_code,
                    signal: None,
                    cleanup_confirmed: !matches!(
                        phase,
                        TerminalPhase::Starting
                            | TerminalPhase::Running
                            | TerminalPhase::Closing
                            | TerminalPhase::Eof
                            | TerminalPhase::Failed
                    ),
                    output_bytes: 0,
                },
                screen: None,
            }),
        });
        state
    }

    fn with_view(
        cx: &mut gpui::TestAppContext,
        test: impl FnOnce(&mut TerminalView, &mut Context<TerminalView>),
    ) {
        cx.new(|cx| {
            TerminalView::new(
                Session {
                    runtime_id: "runtime".into(),
                    connection: kanto_client::http::HttpConnection::new(
                        "http://localhost:9",
                        "test-token",
                    )
                    .unwrap()
                    .into(),
                },
                "project".into(),
                Some(1),
                "",
                cx,
            )
        })
        .update(cx, test);
    }

    #[gpui::test]
    fn failed_poll_keeps_the_last_snapshot_and_retries_the_read_not_input(
        cx: &mut gpui::TestAppContext,
    ) {
        with_view(cx, |view, cx| {
            use kanto_contracts::projects::terminal::TerminalScreen;
            let mut state = started(TerminalPhase::Running, None, None);
            let mut before = state.snapshot().unwrap().clone();
            let cell = TerminalCell {
                text: "$".into(),
                wide: false,
                continuation: false,
                foreground: TerminalColor::Default,
                background: TerminalColor::Default,
                bold: false,
                dim: false,
                italic: false,
                underline: false,
                inverse: false,
            };
            before.screen = Some(TerminalScreen {
                size: fit_size(2, 2),
                rows: vec![
                    TerminalRow {
                        cells: vec![cell; 2],
                        wrapped: false
                    };
                    2
                ],
                cursor_row: 0,
                cursor_col: 0,
                cursor_visible: true,
                scrollback: 0,
                scrollback_available: 0,
                modes: Default::default(),
            });
            let request = state.read().unwrap();
            assert!(matches!(
                state.apply(TerminalReply {
                    request,
                    result: Ok(before.clone())
                }),
                Some(Outcome::Snapshot { .. })
            ));
            let request = state.read().unwrap();
            state.queue_text("next input");
            view.state = Some(state);
            let call = request.call.clone();

            view.replied(
                Ok(TerminalReply {
                    request,
                    result: Err(kanto_frontend_shared::terminal::TerminalFailure {
                        message: "private detail".into(),
                        definite: false,
                        missing: false,
                    }),
                }),
                cx,
            );
            assert!(view.message.is_none());
            assert!(view.status_line().is_none());
            let state = view.state.as_mut().unwrap();
            assert_eq!(state.snapshot(), Some(&before));
            assert!(next_request(state, fallback_size()).unwrap().call == call);
            assert_eq!(state.queued_items(), 1);
        });
    }

    #[gpui::test]
    fn a_runtime_start_failure_is_visible_without_a_transport_error(cx: &mut gpui::TestAppContext) {
        with_view(cx, |view, cx| {
            let failed = started(TerminalPhase::Failed, Some("private detail"), None);
            let mut state = TerminalSession::new(failed.scope().clone());
            let request = state.start("desktop-test", fallback_size()).unwrap();
            view.state = Some(state);
            view.starting_by_request = true;

            view.replied(
                Ok(TerminalReply {
                    request,
                    result: Ok(failed.snapshot().unwrap().clone()),
                }),
                cx,
            );
            assert_eq!(view.status_line().as_deref(), Some(START_FAILED));
            assert!(view.message.is_none());
        });
    }

    #[test]
    fn an_automatic_start_failure_stays_quiet() {
        use kanto_contracts::projects::terminal::TerminalPhase;
        let state = started(
            TerminalPhase::Failed,
            Some("Supervised PTY could not start."),
            None,
        );
        assert_eq!(status_detail(&state), None);
        assert!(!state.is_running());
    }

    #[test]
    fn active_and_unknown_exit_phases_show_nothing_even_with_backend_details() {
        for phase in [
            TerminalPhase::Starting,
            TerminalPhase::Running,
            TerminalPhase::Closing,
            TerminalPhase::Eof,
        ] {
            assert_eq!(
                status_detail(&started(phase, Some("Internal detail"), None)),
                None
            );
        }
    }

    #[test]
    fn exited_shows_the_known_exit_code() {
        let state = started(TerminalPhase::Exited, Some("Internal detail"), Some(2));
        assert_eq!(status_detail(&state).as_deref(), Some("Exited · exit 2"));
    }

    #[test]
    fn ended_phases_show_only_plain_labels() {
        for (phase, label) in [
            (TerminalPhase::Exited, "Exited"),
            (TerminalPhase::Closed, "Stopped"),
            (TerminalPhase::OutputLimit, "Output limit reached"),
            (TerminalPhase::TimedOut, "Time limit reached"),
            (TerminalPhase::Revoked, "Access was turned off"),
        ] {
            assert_eq!(
                status_detail(&started(phase, Some("Internal detail"), None)).as_deref(),
                Some(label)
            );
        }
    }

    #[test]
    fn failed_shell_keeps_raw_backend_details_off_screen() {
        let state = started(
            TerminalPhase::Failed,
            Some("error: /private/shell id=123"),
            None,
        );
        assert_eq!(status_detail(&state), None);
    }

    #[test]
    fn failed_start_allows_restart_even_without_confirmed_cleanup() {
        for detail in [
            "Supervised PTY could not start.",
            "Verified cgroup supervision or current authority unavailable; shell gate was not admitted.",
        ] {
            let state = started(TerminalPhase::Failed, Some(detail), None);
            assert!(!state.snapshot().unwrap().status.cleanup_confirmed);
            assert!(can_restart(&state));
        }
    }

    #[test]
    fn running_then_closed_without_cleanup_cannot_restart() {
        let mut state = started(TerminalPhase::Running, None, None);
        let request = state.close().unwrap();
        let mut snapshot = state.snapshot().unwrap().clone();
        snapshot.revision += 1;
        snapshot.next_sequence += 1;
        snapshot.status.phase = TerminalPhase::Closed;
        state.apply(TerminalReply {
            request,
            result: Ok(snapshot),
        });
        assert!(!can_restart(&state));
    }

    #[gpui::test]
    fn restart_starts_a_fresh_shell_in_the_same_view(cx: &mut gpui::TestAppContext) {
        use kanto_client::http::HttpConnection;
        use kanto_frontend_shared::terminal::Call;
        static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
            std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
        cx.update(|cx| cx.set_global(net::Runtime(RUNTIME.handle().clone())));
        let view = cx.new(|cx| {
            TerminalView::new(
                Session {
                    runtime_id: "runtime".into(),
                    connection: HttpConnection::new("http://localhost:9", "test-token")
                        .unwrap()
                        .into(),
                },
                "project".into(),
                Some(1),
                "",
                cx,
            )
        });
        view.update(cx, |view, cx| {
            view.state = Some(started(TerminalPhase::Exited, None, Some(0)));
            view.restart(cx);
            let Call::Start(first) = view.state.as_ref().unwrap().pending().unwrap().clone() else {
                panic!()
            };
            view.state = Some(started(TerminalPhase::Exited, None, Some(0)));
            view.restart(cx);
            let Call::Start(second) = view.state.as_ref().unwrap().pending().unwrap() else {
                panic!()
            };
            assert_eq!(first.scope, second.scope);
            assert_ne!(first.operation_id, second.operation_id);
            assert!(view.state.as_ref().unwrap().snapshot().is_none());
        });
    }

    #[gpui::test]
    fn tab_reaches_restart_and_shift_tab_returns_to_the_screen(cx: &mut gpui::TestAppContext) {
        use kanto_client::http::HttpConnection;
        let (view, cx) = cx.add_window_view(|_, cx| {
            TerminalView::new(
                Session {
                    runtime_id: "runtime".into(),
                    connection: HttpConnection::new("http://localhost:9", "test-token")
                        .unwrap()
                        .into(),
                },
                "project".into(),
                None,
                "",
                cx,
            )
        });
        view.update_in(cx, |view, window, _| {
            view.state = Some(started(TerminalPhase::Exited, None, Some(0)));
            view.focus(window);
        });
        cx.simulate_keystrokes("tab");
        view.update_in(cx, |view, window, _| {
            assert!(view.restart_focus.is_focused(window))
        });
        cx.simulate_keystrokes("shift-tab");
        view.update_in(cx, |view, window, _| assert!(view.focus.is_focused(window)));
    }

    #[test]
    fn pwd_and_enter_reach_the_terminal_request_without_losing_queued_keys() {
        use kanto_contracts::projects::terminal::{TerminalAction, TerminalPhase};
        use kanto_frontend_shared::terminal::Call;
        let mut state = started(TerminalPhase::Running, None, None);
        let mut first = None;
        for source in ["p", "w", "d", "enter"] {
            let text = encode_key(key(source).unwrap(), Default::default()).unwrap();
            if let Some(request) = state.input(text, false).unwrap() {
                first = Some(request);
            }
        }
        let first = first.unwrap();
        assert!(
            matches!(&first.call, Call::Command(command) if command.action == TerminalAction::Input { text: "p".into(), paste: false })
        );
        let mut snapshot = state.snapshot().unwrap().clone();
        snapshot.revision += 1;
        snapshot.next_sequence += 1;
        state.apply(TerminalReply {
            request: first,
            result: Ok(snapshot),
        });
        let next = state.poll(fallback_size(), false).unwrap();
        assert!(
            matches!(&next.call, Call::Command(command) if command.action == TerminalAction::Input { text: "wd\r".into(), paste: false })
        );
    }

    #[test]
    fn named_and_function_keys_map_to_the_terminal_keys() {
        assert_eq!(key("enter").map(|key| key.name), Some(KeyName::Enter));
        assert_eq!(key("pageup").map(|key| key.name), Some(KeyName::PageUp));
        assert_eq!(key("f5").map(|key| key.name), Some(KeyName::Function(5)));
        assert_eq!(key("f13"), None);
    }

    #[test]
    fn typed_characters_and_control_letters_keep_their_modifiers() {
        let typed = key("a").unwrap();
        assert_eq!(typed.name, KeyName::Char('a'));
        assert!(!typed.ctrl);
        let control = key("ctrl-c").unwrap();
        assert_eq!(control.name, KeyName::Char('c'));
        assert!(control.ctrl);
    }

    #[test]
    fn the_palette_covers_the_basic_cube_and_grey_ramp() {
        assert_eq!(palette(1), rgb(0xcd0000).into());
        assert_eq!(palette(16), rgb(0x000000).into());
        assert_eq!(palette(196), rgb(0xff0000).into());
        assert_eq!(palette(232), rgb(0x080808).into());
        assert_eq!(palette(255), rgb(0xeeeeee).into());
    }
}

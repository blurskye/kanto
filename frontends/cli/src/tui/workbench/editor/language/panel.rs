use super::*;
use crossterm::event::KeyEventKind;
use ratatui::widgets::{Block, Borders, Clear};
use std::cell::Cell;

const ACTIONS: [&str; 6] = [
    "Hover",
    "Completion preview",
    "Definitions",
    "Symbols",
    "Diagnostics",
    "Format preview (4 spaces)",
];
pub(super) struct Panel {
    body: Body,
    selected: usize,
    scroll: usize,
    left: usize,
    painted: Cell<bool>,
}
enum Body {
    Menu,
    Waiting {
        suggestions: bool,
    },
    Notice(String),
    Results {
        reply: OperationReply,
        offset: usize,
    },
    Preview {
        proposal: BufferEditProposal,
        validated: bool,
    },
}
pub(super) const SUGGESTIONS_FAILED: &str = "Couldn't get suggestions. Try again.";
pub(super) const EDIT_FAILED: &str = "Couldn't apply the edit. Try again.";
const JUMP_FAILED: &str = "Couldn't find that place. Try again.";

impl Panel {
    fn new(body: Body) -> Self {
        Self {
            body,
            selected: 0,
            scroll: 0,
            left: 0,
            painted: Cell::new(false),
        }
    }
    pub(super) fn results(reply: OperationReply, operation: &LanguageOperation) -> Self {
        let offset = match operation {
            LanguageOperation::Completion { offset } => *offset as usize,
            _ => 0,
        };
        Self::new(Body::Results { reply, offset })
    }
    pub(super) fn awaiting_suggestions(&self) -> bool {
        matches!(self.body, Body::Waiting { suggestions: true })
    }
    pub(super) fn ready(proposal: BufferEditProposal) -> Self {
        Self::new(Body::Preview {
            proposal,
            validated: true,
        })
    }
    fn count(&self) -> usize {
        match &self.body {
            Body::Menu => ACTIONS.len(),
            Body::Results { reply, .. } => match &reply.result {
                LanguageResult::Completion { items, .. } => items.len(),
                LanguageResult::Symbols(items) => items.len(),
                LanguageResult::Definitions(items) => items.len(),
                LanguageResult::Diagnostics { items, .. } => items.len(),
                _ => 0,
            },
            _ => 0,
        }
    }
    fn current(&self, state: &LanguageState, buffer: &Buffer) -> bool {
        match &self.body {
            Body::Results { reply, .. } => state.current(buffer) == Some(&reply.document),
            Body::Preview { proposal, .. } => state.current(buffer) == Some(&proposal.document),
            _ => true,
        }
    }
    fn lines(&self, buffer: &Buffer) -> (Vec<String>, Option<usize>) {
        let mut rows = Vec::new();
        let mut selected_row = None;
        let mut item = |index: usize, content: String| {
            if index == self.selected {
                selected_row = Some(rows.len());
            }
            for (line, text) in content.split('\n').enumerate() {
                rows.push(format!(
                    "{} {}",
                    if index == self.selected && line == 0 {
                        "▸"
                    } else {
                        " "
                    },
                    text
                ));
            }
        };
        match &self.body {
            Body::Menu => {
                for (i, action) in ACTIONS.iter().enumerate() {
                    item(i, (*action).into());
                }
            }
            Body::Waiting { .. } => return (rows, selected_row),
            Body::Notice(message) => rows.extend(message.split('\n').map(str::to_owned)),
            Body::Results { reply, .. } => match &reply.result {
                LanguageResult::Unavailable { .. } => {}
                LanguageResult::Hover { contents, range } => {
                    if let Some(range) = range {
                        rows.push(location(buffer, *range));
                    }
                    for content in contents {
                        rows.extend(content.split('\n').map(str::to_owned));
                    }
                }
                LanguageResult::Completion { items, incomplete } => {
                    for (i, value) in items.iter().enumerate() {
                        item(
                            i,
                            format!(
                                "{}{}",
                                value.label,
                                value
                                    .detail
                                    .as_ref()
                                    .map(|d| format!(" — {d}"))
                                    .unwrap_or_default()
                            ),
                        );
                    }
                    rows.push(
                        if *incomplete {
                            "More completions available; keep typing to narrow them."
                        } else {
                            "Enter: preview completion"
                        }
                        .into(),
                    );
                }
                LanguageResult::Symbols(items) => {
                    for (i, value) in items.iter().enumerate() {
                        item(
                            i,
                            format!("{} · {}", value.name, location(buffer, value.range)),
                        );
                    }
                }
                LanguageResult::Definitions(items) => {
                    for (i, value) in items.iter().enumerate() {
                        item(
                            i,
                            format!(
                                "{}{}",
                                value.path,
                                if value.document == reply.document
                                    && value.path == buffer.target.path
                                {
                                    format!(" · {} · Enter jump", location(buffer, value.range))
                                } else {
                                    String::new()
                                }
                            ),
                        );
                    }
                }
                LanguageResult::Diagnostics { items, .. } => {
                    for (i, value) in items.iter().enumerate() {
                        let severity = match value.severity {
                            Some(1) => "error",
                            Some(2) => "warning",
                            Some(3) => "info",
                            Some(4) => "hint",
                            _ => "unspecified",
                        };
                        item(
                            i,
                            format!(
                                "{severity} · {}{}{}\n{}",
                                location(buffer, value.range),
                                value
                                    .source
                                    .as_ref()
                                    .map(|s| format!(" · {s}"))
                                    .unwrap_or_default(),
                                value
                                    .code
                                    .as_ref()
                                    .map(|s| format!(" [{s}]"))
                                    .unwrap_or_default(),
                                value.message
                            ),
                        );
                    }
                }
                LanguageResult::EditProposal(proposals) => {
                    if let Some(proposal) = proposals.first() {
                        preview(&mut rows, proposal, buffer);
                        rows.push("Enter: preview edit".into());
                    } else {
                        rows.push("Already formatted.".into());
                    }
                }
                LanguageResult::Places(_) | LanguageResult::Rename(_) => {
                    rows.push("This result is for the agent's code tools, not the editor.".into())
                }
            },
            Body::Preview {
                proposal,
                validated,
            } => {
                rows.push(
                    if *validated {
                        "Press a to apply. Undo reverts it."
                    } else {
                        "Preview. Enter checks it before applying."
                    }
                    .into(),
                );
                preview(&mut rows, proposal, buffer);
            }
        }
        if rows.is_empty() {
            rows.push("No results.".into());
        }
        (rows, selected_row)
    }
}
fn location(buffer: &Buffer, range: ByteRange) -> String {
    let (line, col) = buffer.position(range.start as usize);
    format!("{}:{}", line + 1, col + 1)
}
fn preview(rows: &mut Vec<String>, proposal: &BufferEditProposal, buffer: &Buffer) {
    rows.push(proposal.path.clone());
    for edit in &proposal.edits {
        rows.push(location(buffer, edit.range));
        if validation::range(buffer, edit.range) {
            rows.extend(
                buffer
                    .slice(edit.range.start as usize..edit.range.end as usize)
                    .split('\n')
                    .map(|s| format!("- {s}")),
            );
        }
        rows.extend(edit.text.split('\n').map(|s| format!("+ {s}")));
    }
}
impl LanguageState {
    pub fn is_modal(&self) -> bool {
        self.panel.is_some()
    }
    pub(super) fn notice(&mut self, message: &str) {
        self.panel = Some(Panel::new(Body::Notice(message.into())));
    }
    pub fn handle_input(&mut self, event: &Event, buffer: &mut Buffer) -> bool {
        self.observe(buffer);
        let Event::Key(key) = event else {
            return self.is_modal();
        };
        if key.code == KeyCode::F(9) && key.modifiers.is_empty() && key.kind == KeyEventKind::Press
        {
            self.dismiss();
            self.panel = Some(Panel::new(Body::Menu));
            return true;
        }
        if !self.is_modal() {
            return false;
        }
        // Copy stays the existing exact-source operation, never panel display text.
        if key.code == KeyCode::Char('c') && key.modifiers == KeyModifiers::CONTROL {
            return false;
        }
        if key.kind == KeyEventKind::Release {
            return true;
        }
        if key.code == KeyCode::Esc {
            self.dismiss();
            return true;
        }
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
        {
            return true;
        }
        let mut panel = self.panel.take().expect("modal panel");
        if !panel.current(self, buffer) {
            self.dismiss();
            self.notice("The file changed. F9 to try again.");
            return true;
        }
        match key.code {
            KeyCode::Up | KeyCode::Down if panel.count() > 0 => {
                panel.selected = if key.code == KeyCode::Up {
                    panel.selected.saturating_sub(1)
                } else {
                    (panel.selected + 1).min(panel.count() - 1)
                };
                panel.scroll = panel.lines(buffer).1.unwrap_or(0);
            }
            KeyCode::Up => panel.scroll = panel.scroll.saturating_sub(1),
            KeyCode::Down => {
                panel.scroll = (panel.scroll + 1).min(panel.lines(buffer).0.len().saturating_sub(1))
            }
            KeyCode::PageUp => panel.scroll = panel.scroll.saturating_sub(8),
            KeyCode::PageDown => {
                panel.scroll = (panel.scroll + 8).min(panel.lines(buffer).0.len().saturating_sub(1))
            }
            KeyCode::Left => panel.left = panel.left.saturating_sub(8),
            KeyCode::Right => {
                let width = panel
                    .lines(buffer)
                    .0
                    .iter()
                    .map(|line| {
                        super::super::glyphs(line, 0)
                            .last()
                            .map(|g| g.column + g.width)
                            .unwrap_or(0)
                    })
                    .max()
                    .unwrap_or(0);
                panel.left = panel.left.saturating_add(8).min(width.saturating_sub(1));
            }
            KeyCode::Home => {
                panel.scroll = 0;
                panel.left = 0;
            }
            KeyCode::End => panel.scroll = panel.lines(buffer).0.len().saturating_sub(1),
            KeyCode::Enter
                if key.kind == KeyEventKind::Press
                    && panel.painted.get()
                    && !matches!(
                        &panel.body,
                        Body::Preview {
                            validated: true,
                            ..
                        }
                    ) =>
            {
                self.activate(panel, buffer);
                return true;
            }
            // A different confirmation key prevents held/repeated Enter on
            // terminals without repeat reporting from accepting a new preview.
            KeyCode::Char('a' | 'A')
                if key.kind == KeyEventKind::Press
                    && panel.painted.get()
                    && matches!(
                        &panel.body,
                        Body::Preview {
                            validated: true,
                            ..
                        }
                    ) =>
            {
                self.activate(panel, buffer);
                return true;
            }
            _ => {}
        }
        panel.painted.set(false);
        self.panel = Some(panel);
        true
    }
    fn activate(&mut self, panel: Panel, buffer: &mut Buffer) {
        match &panel.body {
            Body::Menu => {
                if self.failed {
                    self.failed = false;
                    self.retried = false;
                }
                if buffer.composing() {
                    self.notice("Finish typing first.");
                    return;
                }
                let offset = buffer.selections()[0].head as u32;
                let operation = match panel.selected {
                    0 => LanguageOperation::Hover { offset },
                    1 => LanguageOperation::Completion { offset },
                    2 => LanguageOperation::Definitions { offset },
                    3 => LanguageOperation::Symbols,
                    4 => LanguageOperation::Diagnostics,
                    _ => LanguageOperation::Formatting {
                        tab_size: 4,
                        insert_spaces: true,
                    },
                };
                self.queued = Some((buffer.revision(), operation));
                self.panel = Some(Panel::new(Body::Waiting { suggestions: true }));
            }
            Body::Results { reply, offset } => match &reply.result {
                LanguageResult::Completion { items, .. } => {
                    let Some(item) = items.get(panel.selected) else {
                        self.panel = Some(panel);
                        return;
                    };
                    match validation::completion(item, &reply.document, buffer, *offset) {
                        Ok(proposal) => {
                            self.panel = Some(Panel::new(Body::Preview {
                                proposal,
                                validated: false,
                            }))
                        }
                        Err(_) => self.notice(EDIT_FAILED),
                    }
                }
                LanguageResult::EditProposal(proposals) if !proposals.is_empty() => {
                    self.panel = Some(Panel::new(Body::Preview {
                        proposal: proposals[0].clone(),
                        validated: false,
                    }));
                }
                LanguageResult::Symbols(items) => {
                    if let Some(item) = items.get(panel.selected) {
                        self.jump(item.range, buffer);
                    } else {
                        self.panel = Some(panel);
                    }
                }
                LanguageResult::Definitions(items) => {
                    if let Some(item) = items.get(panel.selected) {
                        if item.document == reply.document && item.path == buffer.target.path {
                            self.jump(item.range, buffer);
                        } else {
                            self.panel = Some(panel);
                        }
                    } else {
                        self.panel = Some(panel);
                    }
                }
                LanguageResult::Diagnostics { items, .. } => {
                    if let Some(item) = items.get(panel.selected) {
                        self.jump(item.range, buffer);
                    } else {
                        self.panel = Some(panel);
                    }
                }
                _ => self.panel = Some(panel),
            },
            Body::Preview {
                proposal,
                validated: false,
            } => {
                if !validation::proposal(proposal, buffer) {
                    self.notice(EDIT_FAILED);
                    return;
                }
                self.validation = Some(proposal.clone());
                self.panel = Some(Panel::new(Body::Waiting { suggestions: false }));
            }
            Body::Preview {
                proposal,
                validated: true,
            } => match validation::apply(proposal, buffer) {
                Ok(changed) => {
                    self.dismiss();
                    self.observe(buffer);
                    self.status = if changed {
                        "Edit applied · Undo reverts it"
                    } else {
                        "No change needed"
                    }
                    .into();
                }
                Err(_) => self.notice(EDIT_FAILED),
            },
            _ => self.panel = Some(panel),
        }
    }
    fn jump(&mut self, range: ByteRange, buffer: &mut Buffer) {
        if !validation::range(buffer, range) {
            self.notice(JUMP_FAILED);
            return;
        }
        match buffer.select(vec![Selection {
            anchor: range.start as usize,
            head: range.end as usize,
        }]) {
            Ok(()) => {
                buffer.reveal_primary();
                self.dismiss();
            }
            Err(_) => self.notice(JUMP_FAILED),
        }
    }
}
fn clipped(text: &str, left: usize, width: usize) -> String {
    let mut result = String::new();
    for glyph in super::super::glyphs(text, 0) {
        if glyph.column >= left.saturating_add(width) {
            break;
        }
        if glyph.column + glyph.width <= left {
            continue;
        }
        if glyph.column < left || glyph.column + glyph.width > left.saturating_add(width) {
            result.push_str(&" ".repeat(
                (glyph.column + glyph.width).min(left.saturating_add(width))
                    - glyph.column.max(left),
            ));
        } else {
            result.push_str(&glyph.text);
        }
    }
    result
}
pub(in super::super::super) fn draw_language(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &LanguageState,
    buffer: &Buffer,
    no_color: bool,
) {
    let Some(panel) = &state.panel else {
        return;
    };
    if area.is_empty() {
        panel.painted.set(false);
        return;
    }
    // Only the editor rectangle is covered; never replace chat/global navigation.
    let area = Rect::new(area.x, area.y, area.width, area.height.min(18));
    frame.render_widget(Clear, area);
    let block = Block::default()
        .borders(Borders::ALL)
        .title(" Language · F9 menu · Esc close ")
        .style(theme::style(no_color, theme::TEXT, theme::PANEL))
        .border_style(theme::style(no_color, theme::LINE, theme::PANEL));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let current = panel.current(state, buffer);
    let (rows, selected) = if current {
        panel.lines(buffer)
    } else {
        (vec!["The file changed. F9 to try again.".into()], None)
    };
    let required_height = if matches!(&panel.body, Body::Preview { .. }) {
        6
    } else {
        3
    };
    let usable = inner.width >= 24 && inner.height >= required_height;
    let selected_visible = selected.is_none_or(|row| {
        row >= panel.scroll && row < panel.scroll + usize::from(inner.height.saturating_sub(1))
    });
    panel.painted.set(current && usable && selected_visible);
    if inner.is_empty() {
        return;
    }
    let body = Rect::new(
        inner.x,
        inner.y,
        inner.width,
        inner.height.saturating_sub(1),
    );
    // Skip rows ourselves rather than truncating long output to a u16 line offset.
    let lines: Vec<_> = rows
        .iter()
        .skip(panel.scroll)
        .take(usize::from(body.height))
        .map(|s| Line::raw(clipped(s, panel.left, usize::from(body.width))))
        .collect();
    frame.render_widget(
        Paragraph::new(lines).style(theme::style(no_color, theme::TEXT, theme::PANEL)),
        body,
    );
    if let Some(row) = selected.filter(|_| selected_visible) {
        frame.set_cursor_position((inner.x, inner.y + (row - panel.scroll) as u16));
    }
    let action = if matches!(
        &panel.body,
        Body::Preview {
            validated: true,
            ..
        }
    ) {
        "a apply"
    } else {
        "Enter"
    };
    let footer = if !usable {
        "Enlarge editor to use language actions".into()
    } else {
        format!(
            "↑↓ select/scroll · PgUp/PgDn · ←→ pan · {action} · {}/{}",
            panel.scroll + 1,
            rows.len()
        )
    };
    frame.render_widget(
        Paragraph::new(footer).style(theme::style(no_color, theme::MUTED, theme::PANEL)),
        Rect::new(inner.x, inner.y + inner.height - 1, inner.width, 1),
    );
}

use super::*;
use crate::tui::{theme, widgets};
use ratatui::{
    layout::{Constraint, Layout, Margin, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph, Wrap},
    Frame,
};

pub(in crate::tui) fn draw(
    frame: &mut Frame<'_>,
    area: Rect,
    owner: &SettingsOwner,
    access: kanto_contracts::runs::access::AccessScope,
    pin: Option<&ModelPin>,
    chat: i64,
    no_color: bool,
) {
    if owner.hub.visible {
        super::hub::render::draw(frame, area, owner, access, no_color);
        return;
    }
    if owner.skills.visible || owner.mcp.visible || owner.memory.visible || owner.context.visible {
        let rect = area.inner(Margin {
            horizontal: 1,
            vertical: 1,
        });
        frame.render_widget(Clear, rect);
        frame.render_widget(
            widgets::pane(rect.width, "Settings", None, false, no_color),
            rect,
        );
        let inner = rect.inner(Margin {
            horizontal: 2,
            vertical: 1,
        });
        let footer = Rect::new(inner.x, inner.bottom().saturating_sub(1), inner.width, 1);
        let body = Rect {
            height: inner.height.saturating_sub(1),
            ..inner
        };
        if owner.skills.visible {
            skills::draw(frame, body, footer, &owner.skills, no_color);
        } else if owner.mcp.visible {
            mcp::draw(frame, body, footer, &owner.mcp, no_color);
        } else if owner.memory.visible {
            memory::draw(frame, body, footer, &owner.memory, no_color);
        } else {
            context::draw(frame, body, footer, &owner.context, no_color);
        }
        return;
    }
    if !owner.visible {
        return;
    }
    let Some(form) = &owner.form else {
        return;
    };
    let width = area.width.saturating_sub(4).min(86).max(area.width.min(20));
    let desired_height = if form.editing.is_some() {
        34
    } else {
        form.fields().len().clamp(1, 12) as u16 + 16
    };
    let height = area
        .height
        .saturating_sub(2)
        .min(desired_height)
        .max(area.height.min(12));
    let rect = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    );
    let accent = theme::color(no_color, theme::ACCENT);
    let muted = theme::color(no_color, theme::MUTED);
    let base = theme::style(no_color, theme::TEXT, theme::BG);
    frame.render_widget(
        Block::default().style(Style::default().add_modifier(Modifier::DIM)),
        area,
    );
    frame.render_widget(Clear, rect);
    frame.render_widget(
        widgets::pane(rect.width, "Model settings", None, true, no_color),
        rect,
    );
    let inner = rect.inner(Margin {
        horizontal: u16::from(width > 4) * 2,
        vertical: u16::from(height > 4),
    });
    let parts = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(3),
        Constraint::Length(2),
        Constraint::Min(1),
        Constraint::Length(6),
    ])
    .split(inner);
    let clean = crate::render::display_text;
    let target = &form.origin.target;
    let model = owner.hub.catalog().and_then(|models| {
        models
            .iter()
            .find(|model| model.provider == target.provider_id && model.model == target.model_id)
    });
    let model_label = model.map_or(target.model_id.as_str(), |model| model.label.as_str());
    let provider_label = model
        .map(|model| model.provider_label.as_str())
        .or_else(|| {
            kanto_contracts::providers::inventory::find_provider(&target.provider_id)
                .map(|provider| provider.label)
        });
    let identity = provider_label.map_or_else(
        || model_label.to_owned(),
        |provider| format!("{model_label} · {provider}"),
    );
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(vec![Span::styled("Esc close", base.fg(muted))]),
            Line::from(clean(&identity)).style(base.fg(muted)),
        ]),
        parts[0],
    );
    let scope = if form.scope == SettingsScope::Chat {
        "This chat"
    } else {
        "Model default"
    };
    let mode = if form.scope == SettingsScope::Chat {
        if form.draft().inherit {
            "Use saved model default: On · Ctrl+I change"
        } else {
            "Use saved model default: Off · Ctrl+I change"
        }
    } else {
        ""
    };
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(format!(
                "Apply to: {scope}{}",
                if form.origin.target.chat_id.is_some() {
                    "    Tab change where this applies"
                } else {
                    ""
                }
            ))
            .style(base.fg(accent)),
            Line::from(mode).style(base),
            Line::from("Ctrl+D reset all").style(base.fg(muted)),
        ]),
        parts[1],
    );
    let fields = form.fields();
    let position = if fields.is_empty() {
        String::new()
    } else {
        format!("{} / {} fields", form.selected + 1, fields.len())
    };
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(clean(&format!("Search fields: {}", form.query))).style(base.fg(muted)),
            Line::from(position).style(base.fg(muted)),
        ]),
        parts[2],
    );
    if form.close_guard {
        frame.render_widget(
            Paragraph::new(match &form.pending {
                Some(pending) if pending.unknown => "F5 check save · h close · Esc keep editing",
                Some(_) => "Saving…\nh close · Esc keep editing",
                None => "Unsaved settings.\nh close · d discard · Esc keep editing",
            })
            .style(base)
            .wrap(Wrap { trim: false }),
            parts[3],
        );
    } else if let Some(edit) = &form.editing {
        let viewport = edit.editor.viewport(
            parts[3].width.saturating_sub(2).max(1),
            parts[3].height.saturating_sub(2).max(1) as usize,
        );
        let mut lines = vec![Line::from(format!(
            "{} · Enter accept · Esc cancel edit",
            edit.field.label()
        ))
        .style(base.fg(accent))];
        lines.extend(
            viewport
                .lines
                .iter()
                .map(|text| Line::from(clean(text)).style(base)),
        );
        frame.render_widget(Paragraph::new(lines), parts[3]);
        let row = parts[3]
            .y
            .saturating_add(1)
            .saturating_add(viewport.cursor_row as u16);
        let col = parts[3].x.saturating_add(viewport.cursor_column as u16);
        if row < parts[3].bottom() && col < parts[3].right() {
            frame.set_cursor_position((col, row));
        }
    } else if let Some(view) = &form.view {
        let fields = form.fields();
        let count = usize::from(parts[3].height.saturating_sub(2)).max(1);
        let start = form.selected.saturating_sub(count - 1);
        let mut lines = Vec::new();
        for (index, field) in fields.iter().enumerate().skip(start).take(count) {
            let raw = if form.scope == SettingsScope::Chat && form.draft().inherit {
                &form.baseline[0].values[field.index()]
            } else {
                &form.draft().values[field.index()]
            };
            let value = if raw.is_empty() {
                "Default".into()
            } else {
                raw.replace('\n', " ↵ ")
            };
            let selected = index == form.selected;
            let style = if selected {
                theme::selected(no_color)
            } else {
                base
            };
            lines.push(
                Line::from(clean(&format!(
                    "{} {:<20} {value}",
                    if selected { "›" } else { " " },
                    field.label()
                )))
                .style(style),
            );
        }
        if fields.is_empty() {
            lines.push(
                Line::from(if form.query.is_empty() {
                    "This model has no advanced settings."
                } else {
                    "No matching fields · Ctrl+U clears search"
                })
                .style(base.fg(muted)),
            );
        }
        if let Some(field) = fields.get(form.selected) {
            lines.push(Line::default());
            lines.push(
                Line::from(clean(&draft::detail(*field, &view.capabilities))).style(base.fg(muted)),
            );
        }
        frame.render_widget(Paragraph::new(lines), parts[3]);
    }
    let stale = !form.matches_selection(pin, chat);
    let state = if stale {
        "Selection changed; reopen settings to edit the new one"
    } else {
        &form.status
    };
    let footer = Layout::vertical([
        Constraint::Length(u16::from(form.error.is_none())),
        Constraint::Length(if form.error.is_some() { 2 } else { 1 }),
        Constraint::Min(0),
    ])
    .split(parts[4]);
    frame.render_widget(
        Paragraph::new(clean(state)).style(base.fg(accent)),
        footer[0],
    );
    frame.render_widget(
        Paragraph::new(clean(form.error.as_deref().unwrap_or(if form.dirty() {
            "Unsaved local changes"
        } else {
            ""
        })))
        .style(base)
        .wrap(Wrap { trim: false }),
        footer[1],
    );
    let hints = vec![
        Line::from("↑↓ select · Enter edit · ←→ choices · Ctrl+R reset field")
            .style(base.fg(muted)),
        Line::from("Ctrl+S save").style(base.fg(muted)),
        Line::from(if form.editing.is_some() {
            "Ctrl+U clear · Ctrl+Z/Y Undo/Redo · Shift+Enter newline"
        } else {
            "Applies to new runs · Set Temperature or Top P, not both"
        })
        .style(base.fg(muted)),
    ];
    frame.render_widget(Paragraph::new(hints), footer[2]);
    if !form.close_guard && form.editing.is_none() && !parts[2].is_empty() {
        let offset =
            "Search fields: ".len() + unicode_width::UnicodeWidthStr::width(form.query.as_str());
        let column = parts[2].x + offset.min(usize::from(parts[2].width - 1)) as u16;
        frame.set_cursor_position((column, parts[2].y));
    }
}

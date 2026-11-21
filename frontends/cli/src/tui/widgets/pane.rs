use crate::tui::{theme, views::shell::fit_text};
use ratatui::{
    layout::Alignment,
    style::{Color, Modifier},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Padding, Paragraph, Wrap},
};
use unicode_width::UnicodeWidthStr;

pub(in crate::tui) fn pane(
    width: u16,
    title: &str,
    right: Option<&str>,
    focused: bool,
    no_color: bool,
) -> Block<'static> {
    let base = theme::style(no_color, theme::TEXT, theme::BG);
    let mut border = theme::style(
        no_color,
        if focused { theme::ACCENT } else { theme::LINE },
        theme::BG,
    );
    if focused && no_color {
        border = border.add_modifier(Modifier::BOLD);
    }
    let mut block = Block::new()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .style(base)
        .border_style(border);
    // Reserve two corners and three cells of framing around either title.
    let room = usize::from(width.saturating_sub(2));
    let right = right
        .filter(|s| !s.is_empty() && room >= 9)
        .map(|s| fit_text(s, (room / 2).saturating_sub(3)));
    let left_room = room.saturating_sub(right.as_ref().map_or(0, |s| s.width() + 4));
    if !title.is_empty() && left_room >= 4 {
        let title = fit_text(title, left_room - 3);
        block = block.title(Line::from(vec![
            Span::styled("─", border),
            Span::styled(
                format!(" {title} "),
                theme::style(no_color, theme::ACCENT, theme::BG).bold(),
            ),
        ]));
    }
    if let Some(right) = right {
        block = block.title(
            Line::from(vec![
                Span::styled(
                    format!(" {right} "),
                    theme::style(no_color, theme::MUTED, theme::BG),
                ),
                Span::styled("─", border),
            ])
            .alignment(Alignment::Right),
        );
    }
    block
}

pub(in crate::tui) fn titled_pane(
    width: u16,
    title: &str,
    detail: &str,
    right: Option<&str>,
    background: Color,
    title_color: Color,
    focused: bool,
    no_color: bool,
) -> Block<'static> {
    let paint = |fg| theme::style(no_color, fg, background);
    let mut border = paint(if focused { theme::ACCENT } else { theme::LINE });
    if focused && no_color {
        border = border.add_modifier(Modifier::BOLD);
    }
    let mut block = Block::new()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .style(paint(theme::TEXT))
        .border_style(border);
    let room = usize::from(width.saturating_sub(2));
    let right = right.filter(|s| !s.is_empty() && s.width() + 3 <= room / 2);
    let left_room = room.saturating_sub(right.map_or(0, |s| s.width() + 4));
    if !title.is_empty() && left_room >= 4 {
        let budget = left_room - 3;
        let title = fit_text(title, budget);
        let detail_room = budget.saturating_sub(title.width());
        let detail = if detail_room >= 5 {
            fit_text(detail, detail_room)
        } else {
            String::new()
        };
        block = block.title(Line::from(vec![
            Span::styled("─", border),
            Span::styled(format!(" {title}"), paint(title_color).bold()),
            Span::styled(format!("{detail} "), paint(theme::MUTED)),
        ]));
    }
    if let Some(right) = right {
        block = block.title(
            Line::from(vec![
                Span::styled(format!(" {right} "), paint(theme::MUTED)),
                Span::styled("─", border),
            ])
            .alignment(Alignment::Right),
        );
    }
    block
}

pub(in crate::tui) fn section_head(title: &str, width: u16, no_color: bool) -> Line<'static> {
    let width = usize::from(width);
    if width == 0 {
        return Line::default();
    }
    let title = fit_text(title, width);
    let remaining = width.saturating_sub(title.width());
    let mut spans = vec![Span::styled(
        title,
        theme::style(no_color, theme::ACCENT, theme::BG).bold(),
    )];
    if remaining > 1 {
        spans.push(Span::styled(
            format!(" {}", "─".repeat(remaining - 1)),
            theme::style(no_color, theme::LINE, theme::BG),
        ));
    }
    Line::from(spans)
}

pub(in crate::tui) fn toast(message: &str, tone: Color, no_color: bool) -> Paragraph<'_> {
    let style = theme::style(no_color, tone, theme::BG);
    Paragraph::new(message)
        .style(style)
        .wrap(Wrap { trim: true })
        .block(
            Block::new()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .padding(Padding::horizontal(1))
                .border_style(style),
        )
}

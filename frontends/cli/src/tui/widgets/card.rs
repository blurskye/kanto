//! Scrollable rounded card rows, shared by transcript tools and code.
use crate::tui::{theme, views::shell::fit_text};
use ratatui::{
    style::Style,
    text::{Line, Span},
};

pub(in crate::tui) fn trailing_line(
    mut left: Line<'static>,
    right: &Line<'static>,
    width: usize,
    gap: usize,
    fill: &str,
) -> Line<'static> {
    let left_style = left.style;
    for span in &mut left.spans {
        span.style = left_style.patch(span.style);
    }
    let right_style = right.style;
    let right_width = right.width();
    let show_right = right_width > 0 && right_width + gap < width;
    let room = width - if show_right { right_width + gap } else { 0 };
    let mut available = room;
    left.spans.retain_mut(|span| {
        if available == 0 {
            return false;
        }
        if span.width() > available {
            span.content = fit_text(span.content.as_ref(), available).into();
            available = 0;
        } else {
            available -= span.width();
        }
        true
    });
    let rest = width.saturating_sub(left.width() + if show_right { right_width } else { 0 });
    left.spans.push(Span::raw(fill.repeat(rest)));
    if show_right {
        left.spans.extend(
            right
                .spans
                .iter()
                .cloned()
                .map(|span| Span::styled(span.content, right_style.patch(span.style))),
        );
    }
    left
}

#[derive(Clone, Copy)]
pub(in crate::tui) struct Card {
    pub width: usize,
    pub fill: Style,
    pub edge: Style,
}
impl Card {
    pub fn inner_width(self) -> u16 {
        self.width.saturating_sub(4).max(1) as u16
    }

    pub fn rule(self, mut left: Line<'static>, right: &Line<'static>, top: bool) -> Line<'static> {
        if self.width < 5 {
            return trailing_line(left, right, self.width, 1, " ");
        }
        let mut right = right.clone();
        if left.width() > 0 {
            left.spans.insert(0, Span::raw(" "));
            left.spans.push(Span::raw(" "));
        }
        if right.width() > 0 {
            right.spans.insert(0, Span::raw(" "));
            right.spans.push(Span::raw(" "));
        }
        let (first, last) = if top { ("╭", "╮") } else { ("╰", "╯") };
        let inner = trailing_line(left, &right, self.inner_width().into(), 1, "─");
        let mut spans = vec![Span::styled(format!("{first}─"), self.edge)];
        spans.extend(inner.spans);
        spans.push(Span::styled(format!("─{last}"), self.edge));
        Line::from(spans).style(self.edge)
    }

    pub fn body(self, line: Line<'static>) -> Line<'static> {
        if self.width < 5 {
            return line;
        }
        let space = usize::from(self.inner_width()).saturating_sub(line.width());
        let mut spans = vec![Span::styled("│ ", self.edge)];
        spans.extend(
            line.spans
                .into_iter()
                .map(|span| Span::styled(span.content, line.style.patch(span.style))),
        );
        spans.push(Span::styled(" ".repeat(space), self.fill));
        spans.push(Span::styled(" │", self.edge));
        Line::from(spans).style(self.fill)
    }

    pub fn new(width: usize, tone: crate::tui::projection::CardTone, colored: bool) -> Self {
        use crate::tui::projection::CardTone;
        let bg = if matches!(tone, CardTone::Code) {
            theme::INPUT
        } else {
            theme::PANEL
        };
        let edge = if matches!(tone, CardTone::Failure) {
            theme::RED
        } else {
            theme::LINE
        };
        Self {
            width,
            edge: if colored {
                Style::default().fg(edge).bg(bg)
            } else {
                Style::default()
            },
            fill: if colored {
                Style::default().fg(theme::TEXT).bg(bg)
            } else {
                Style::default()
            },
        }
    }
}

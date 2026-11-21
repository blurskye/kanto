//! Compact terminal header and status.
use super::*;

pub(super) fn header(frame: &mut Frame<'_>, area: Rect, terminals: &Terminals, no_color: bool) {
    let quiet = theme::style(no_color, theme::MUTED, theme::PANEL);
    let width = area.width;
    let labels: Vec<_> = terminals
        .tabs
        .iter()
        .enumerate()
        .map(|(index, _)| format!(" {} ", index + 1))
        .collect();
    // Drop whole preceding tabs rather than scrolling the selected identity off
    // the left edge. A too-wide selected label clips its suffix, not its ordinal.
    let mut first = terminals.selected;
    let mut used = UnicodeWidthStr::width(labels[first].as_str());
    while first > 0 {
        let previous = UnicodeWidthStr::width(labels[first - 1].as_str()) + 1;
        if used + previous > usize::from(width) {
            break;
        }
        first -= 1;
        used += previous;
    }
    let mut spans = Vec::new();
    let mut occupied = 0;
    for (index, label) in labels.into_iter().enumerate().skip(first) {
        if index > first {
            spans.push(Span::raw(" "));
            occupied += 1;
        }
        occupied += UnicodeWidthStr::width(label.as_str());
        spans.push(Span::styled(
            label,
            if index == terminals.selected {
                theme::selected(no_color)
            } else {
                quiet
            },
        ));
    }
    // One header row is also the dock divider; no extra border/help row.
    spans.push(Span::styled(
        "─".repeat(usize::from(width).saturating_sub(occupied)),
        theme::style(no_color, theme::LINE, theme::PANEL),
    ));
    frame.render_widget(
        Paragraph::new(Line::from(spans)).style(quiet),
        Rect::new(area.x, area.y, width, 1),
    );
}

pub(super) fn status(
    frame: &mut Frame<'_>,
    area: Rect,
    terminals: &Terminals,
    no_color: bool,
    focused: bool,
) {
    if area.height < 2 {
        return;
    }
    let tab = &terminals.tabs[terminals.selected];
    let quiet = theme::style(no_color, theme::MUTED, theme::PANEL);
    let mode = if tab.details {
        "DETAILS"
    } else if terminals.acknowledgement {
        "CONFIRM"
    } else {
        tab.mode_label()
    };
    let mode = format!(" {mode} ");
    let current = format!("{} {}", terminals.selected + 1, tab.state_label());
    let mut remaining =
        usize::from(area.width).saturating_sub(UnicodeWidthStr::width(mode.as_str()));
    let mut content = String::new();
    let notice = (!tab.message.is_empty() && !tab.details).then_some(tab.message.as_str());
    if tab.details {
        hints(
            &mut content,
            &mut remaining,
            &["Esc back", "j/k scroll", "Home top"],
        );
    } else if terminals.acknowledgement {
        content.push_str("· Full access");
        remaining = remaining.saturating_sub(UnicodeWidthStr::width(content.as_str()));
        hints(&mut content, &mut remaining, &["Esc cancel"]);
    } else if let Some(notice) = notice {
        let retry = "F3 retry";
        let retry_width = retry.width();
        if tab.session.uncertain() && remaining >= retry_width {
            let notice_width = remaining.saturating_sub(retry_width + " · ".width());
            if notice_width > 0 {
                content = crate::tui::views::shell::fit_text(notice, notice_width);
                content.push_str(" · ");
            }
            content.push_str(retry);
        } else {
            content.push_str(notice);
        }
    } else if tab.prefix {
        content.push_str("· prefix pending");
        remaining = remaining.saturating_sub(UnicodeWidthStr::width(content.as_str()));
        hints(
            &mut content,
            &mut remaining,
            &["Ctrl+N navigate", "other key sends both"],
        );
    } else {
        if remaining >= current.width() + 2 {
            content.push_str(&format!("· {current}"));
        }
        if tab.session.queued_items() > 0 {
            content.push_str(" · input queued");
        }
        if tab.mode == ViewMode::Navigation {
            content.push_str(&format!(" · {} rows back", tab.session.scrollback()));
        }
        remaining = remaining.saturating_sub(UnicodeWidthStr::width(content.as_str()));
        if tab.mode == ViewMode::Navigation {
            hints(
                &mut content,
                &mut remaining,
                &["i/Enter INPUT", "F1 details", "hjkl scroll", "F4 Stop"],
            );
        } else if tab.session.snapshot().is_none() && tab.session.pending().is_none() {
            hints(
                &mut content,
                &mut remaining,
                &["F2 Start", "F1 details", "F5 New", "Ctrl+Tab switch"],
            );
        } else {
            hints(
                &mut content,
                &mut remaining,
                &["Full access", "F4 Stop", "F5 New", "Ctrl+Tab switch"],
            );
        }
    }
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(
                mode,
                if focused {
                    theme::selected(no_color)
                } else {
                    quiet
                },
            ),
            Span::styled(
                content,
                notice.map_or(quiet, |text| {
                    theme::style(
                        no_color,
                        if terminals.acknowledgement {
                            theme::ORANGE
                        } else {
                            theme::action_notice_color(text, theme::ORANGE)
                        },
                        theme::PANEL,
                    )
                }),
            ),
        ]))
        .style(quiet),
        Rect::new(area.x, area.y + area.height - 1, area.width, 1),
    );
}

/// Hints drop as whole entries at narrow widths; never advertise a partial key.
fn hints(content: &mut String, remaining: &mut usize, entries: &[&str]) {
    for entry in entries {
        let separator = if content.is_empty() { "· " } else { " · " };
        let width = UnicodeWidthStr::width(separator) + UnicodeWidthStr::width(*entry);
        if width > *remaining {
            break;
        }
        content.push_str(separator);
        content.push_str(entry);
        *remaining -= width;
    }
}

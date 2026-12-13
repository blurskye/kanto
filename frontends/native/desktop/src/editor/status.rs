//! The status bar under the editor: the active file's path, the caret, the language, the problem
//! count and the terminal toggle.

use super::{panel::PanelTab, EditorTab};
use crate::{
    single_line::SingleLine,
    theme::{px, Theme},
};
use gpui::{div, prelude::*, AnyElement, ClickEvent, Context, IntoElement};
use kanto_frontend_shared::editor::language_id;

/// The status bar's height in pixels.
pub(super) const STATUS_HEIGHT: f32 = 36.;

impl EditorTab {
    /// The status bar along the foot of the editor.
    pub(super) fn status_bar(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let mut bar = div()
            .flex_none()
            .h(px(STATUS_HEIGHT))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(14.))
            .px(px(14.))
            .text_size(px(11.))
            .text_color(theme.muted)
            .bg(theme.bg)
            .border_t_1()
            .border_color(theme.line)
            .child(
                div()
                    .min_w_0()
                    .single_line()
                    .child(self.active_file_path().unwrap_or_default()),
            )
            .child(div().flex_1());
        if let Some(caret) = self.caret_text() {
            bar = bar.child(caret);
        }
        if let Some(language) = self.language_name() {
            bar = bar.child(language);
        }
        let count = self.problem_count();
        bar.when(count > 0, |bar| {
            bar.child(self.problems_item(count, theme, cx))
        })
        .when(!self.tree_shown() && self.panel.controls_fit(), |bar| {
            bar.child(self.terminal_toggle(theme, cx))
        })
    }

    pub(super) fn terminal_toggle(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("editor-terminal-toggle")
            .h(px(28.))
            .px(px(9.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .gap(px(7.))
            .cursor_pointer()
            .when(
                self.panel.open && self.panel.tab == PanelTab::Terminal,
                |button| button.bg(theme.selected),
            )
            .hover(move |style| style.bg(theme.hover))
            .child(crate::icons::icon(
                crate::icons::TOOL_COMMAND,
                px(14.),
                theme.secondary,
            ))
            .child("Terminal")
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                if this.panel.open && this.panel.tab == PanelTab::Terminal {
                    this.toggle_panel(window, cx);
                } else {
                    this.show_panel(PanelTab::Terminal, window, cx);
                }
            }))
    }

    /// The problem count, which opens the Problems tab.
    fn problems_item(&self, count: usize, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let label = match count {
            0 => "No problems".to_owned(),
            1 => "1 problem".to_owned(),
            n => format!("{n} problems"),
        };
        div()
            .id("editor-status-problems")
            .cursor_pointer()
            .hover(move |style| style.text_color(theme.text))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.show_panel(PanelTab::Problems, window, cx)
            }))
            .child(label)
            .into_any_element()
    }

    /// "Ln 3, Col 5" for the primary caret of the active file.
    fn caret_text(&self) -> Option<String> {
        let buffer = self.active_buffer()?;
        let head = buffer.selections().first()?.head;
        let (line, column) = buffer.position(head);
        Some(format!("Ln {}, Col {}", line + 1, column + 1))
    }

    /// The active file's language, by name.
    fn language_name(&self) -> Option<String> {
        let path = self.active_file_path()?;
        let id = language_id(&path);
        if id == "plaintext" {
            return Some("Plain Text".to_owned());
        }
        let mut chars = id.chars();
        let first = chars.next()?;
        Some(first.to_uppercase().chain(chars).collect())
    }
}

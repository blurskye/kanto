//! The editor's bottom panel: the Problems list and the Terminal, shown or hidden with Ctrl+J. Its top
//! edge drags to change its height, and the terminal's grid follows that height.

use super::EditorTab;
use crate::{
    icons,
    theme::{px, Theme},
};
use gpui::{
    div, prelude::*, AnyElement, ClickEvent, Context, CursorStyle, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent,
};

/// The panel's height when it first opens, and the range its edge may drag it to.
pub const DEFAULT_HEIGHT: f32 = 240.;
const MIN_HEIGHT: f32 = 120.;
const MAX_HEIGHT: f32 = 600.;

/// Which tab of the panel is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelTab {
    Problems,
    Terminal,
}

/// Whether the panel shows, which of its tabs, and how tall it is.
pub struct Panel {
    pub open: bool,
    pub tab: PanelTab,
    /// The height in pixels.
    pub height: f32,
    /// A drag of the top edge: the mouse y and the height when it began.
    pub drag: Option<(f32, f32)>,
}

impl EditorTab {
    /// Shows the panel when it is hidden, and hides it when it is shown.
    pub(super) fn toggle_panel(&mut self, cx: &mut Context<Self>) {
        self.panel.open = !self.panel.open;
        cx.notify();
    }

    /// Shows the panel on `tab`.
    pub(super) fn show_panel(&mut self, tab: PanelTab, cx: &mut Context<Self>) {
        self.panel.open = true;
        self.panel.tab = tab;
        cx.notify();
    }

    /// Stops the terminal. The window calls this when the editor's tab closes, so no shell with full
    /// host access keeps running unseen.
    pub(crate) fn stop_terminal(&self, cx: &mut Context<Self>) {
        self.terminal.update(cx, |terminal, cx| terminal.stop(cx));
    }

    pub(super) fn start_panel_drag(&mut self, event: &MouseDownEvent) {
        self.panel.drag = Some((f32::from(event.position.y), self.panel.height));
    }

    /// Moves the panel's top edge with the mouse. Returns whether a panel drag is in progress.
    pub(super) fn drag_panel(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) -> bool {
        let Some((start, height)) = self.panel.drag else {
            return false;
        };
        // The panel grows as its top edge moves up.
        let moved = f32::from(event.position.y) - start;
        self.panel.height = (height - moved).clamp(MIN_HEIGHT, MAX_HEIGHT);
        cx.notify();
        true
    }

    pub(super) fn end_panel_drag(&mut self) {
        self.panel.drag = None;
    }

    /// The panel under the code: its top edge, its two tabs, a close control, and the shown tab.
    pub(super) fn panel_view(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let problem_count = self.problems().len();
        let problems_label = if problem_count == 0 {
            "PROBLEMS".to_owned()
        } else {
            format!("PROBLEMS {problem_count}")
        };
        let edge = div()
            .id("editor-panel-resize")
            .flex_none()
            .w_full()
            .h(px(4.))
            .cursor(CursorStyle::ResizeUpDown)
            .hover(move |style| style.bg(theme.line))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, _| this.start_panel_drag(event)),
            );
        let close = div()
            .id("editor-panel-close")
            .flex_none()
            .ml_auto()
            .w(px(22.))
            .h(px(22.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .cursor_pointer()
            .hover(move |style| style.bg(theme.hover))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_panel(cx)))
            .child(icons::icon(icons::CLOSE, px(12.), theme.secondary));
        let header = div()
            .flex_none()
            .h(px(28.))
            .flex()
            .flex_row()
            .items_center()
            .px(px(12.))
            .text_size(px(11.))
            .child(div().mr(px(20.)).child(self.panel_tab_button(
                PanelTab::Problems,
                problems_label,
                theme,
                cx,
            )))
            .child(self.panel_tab_button(PanelTab::Terminal, "TERMINAL".to_owned(), theme, cx))
            .child(close);
        let body: AnyElement = match self.panel.tab {
            PanelTab::Problems => self.problems_view(theme, cx),
            PanelTab::Terminal => div()
                .size_full()
                .child(self.terminal.clone())
                .into_any_element(),
        };
        div()
            .flex_none()
            .h(px(self.panel.height))
            .flex()
            .flex_col()
            .bg(theme.bg)
            .border_t_1()
            .border_color(theme.line)
            .child(edge)
            .child(header)
            .child(div().flex_1().min_h_0().child(body))
    }

    /// One tab label of the panel. The shown tab has an underline.
    fn panel_tab_button(
        &self,
        tab: PanelTab,
        label: String,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = self.panel.tab == tab;
        let id = match tab {
            PanelTab::Problems => "editor-panel-problems",
            PanelTab::Terminal => "editor-panel-terminal",
        };
        div()
            .id(id)
            .h_full()
            .flex()
            .items_center()
            .cursor_pointer()
            .text_color(if active { theme.text } else { theme.muted })
            .when(active, |label| {
                label.border_b_1().border_color(theme.accent)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| this.show_panel(tab, cx)),
            )
            .child(label)
            .into_any_element()
    }
}

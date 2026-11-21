//! The hover and completion popups of the code area. Each sits where the text it is about is, in
//! the code area's own coordinates.

use super::EditorTab;
use crate::chat::markdown::{self, LinkOpener};
use crate::dropdown::measure;
use crate::single_line::SingleLine;
use crate::theme::{px, Theme};
use gpui::{
    div, hsla, point, prelude::*, AnyElement, App, BoxShadow, ClickEvent, Context, Div,
    MouseButton, SharedString, Window,
};
use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use std::ops::Range;
use std::rc::Rc;

/// How many completions the list shows at once. The window moves so the selection stays in it.
const ROWS: usize = 8;

/// The gap between a hovered line and the hover card under or over it, in pixels.
const HOVER_GAP: f32 = 2.;

/// The hover card's height before it has been measured. The card is only re-placed when the editor
/// draws again, so the first placement has to hold for a card of this height.
const HOVER_ESTIMATE: f32 = 200.;

impl EditorTab {
    /// The hover text, right under the line it is about, or above that line when it does not fit
    /// below it.
    pub(super) fn hover_popup(&self, theme: Theme) -> Option<AnyElement> {
        let hover = self.active_language()?.hover.as_ref()?;
        let anchor = self.hover_anchor?;
        let geometry = self.geometry.get()?;
        let buffer = self.active_buffer()?;
        // The hovered line's edges from the top of the code area, as its text is painted.
        let line = buffer.position(hover.at).0;
        let first = buffer.view.top_line;
        if line < first || line >= first + geometry.rows {
            return None;
        }
        let line_height = f32::from(geometry.line_height);
        let fraction = buffer.view.top_fraction as f32 * line_height;
        let line_top = line_height * (line - first) as f32 - fraction;
        let line_bottom = line_top + line_height;
        let area = f32::from(geometry.bounds.size.height);
        // The card's height from its last paint. Before the first paint it is assumed generous, so a
        // card that is not measured yet is not drawn past the bottom edge of the code area.
        let height = self
            .hover_size
            .get()
            .map_or(HOVER_ESTIMATE, |bounds| f32::from(bounds.size.height));
        let below = line_bottom + HOVER_GAP + height <= area || line_top < height + HOVER_GAP;
        let (module, body) = hover_parts(&hover.contents.join("\n\n"));
        let mut card = card(theme)
            .left(anchor.x - geometry.bounds.origin.x)
            .max_w(px(440.));
        card = if below {
            card.top(px(line_bottom + HOVER_GAP))
        } else {
            card.bottom(px(area - line_top + HOVER_GAP))
        };
        card = card.child(measure(self.hover_size.clone()));
        if let Some(module) = module {
            card = card.child(
                div()
                    .text_size(px(11.))
                    .text_color(theme.muted)
                    .child(module),
            );
        }
        // The popup does not follow links, so they keep their text only.
        let no_links: LinkOpener = Rc::new(|_: &str, _: &mut Window, _: &mut App| {});
        card = card.child(markdown::render(&body, theme, theme.text, no_links));
        Some(card.into_any_element())
    }

    /// The completion list, under the caret. A click on a row inserts that completion.
    pub(super) fn completion_popup(
        &self,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let completion = self.active_language()?.completion.as_ref()?;
        let caret = self.caret.get()?;
        let geometry = self.geometry.get()?;
        let mut list = card(theme)
            .left(caret.origin.x - geometry.bounds.origin.x)
            .top(caret.origin.y - geometry.bounds.origin.y + geometry.line_height)
            .w(px(320.))
            .py(px(4.));
        let first = (completion.selected + 1).saturating_sub(ROWS);
        for (index, item) in completion.items.iter().enumerate().skip(first).take(ROWS) {
            let selected = index == completion.selected;
            let row = div()
                .id(SharedString::from(format!("editor-completion-{index}")))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .h(px(22.))
                .px(px(8.))
                .cursor_pointer()
                .when(selected, |row| row.bg(theme.selected))
                .hover(move |style| style.bg(theme.hover))
                .child(div().min_w_0().single_line().child(item.label.clone()))
                .child(
                    div()
                        .min_w_0()
                        .single_line()
                        .text_size(px(11.))
                        .text_color(theme.muted)
                        .child(item.detail.clone().unwrap_or_default()),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.choose_completion(index, cx)
                }));
            list = list.child(row);
        }
        Some(list.into_any_element())
    }
}

/// Splits the module line off a hover. rust-analyzer sends the module path first, as a code
/// block of its own, then the signature in a second block. The path is drawn muted above the
/// signature, as VS Code draws it. Any other hover passes through unchanged.
fn hover_parts(source: &str) -> (Option<String>, String) {
    let mut blocks: Vec<(Range<usize>, String)> = Vec::new();
    let mut open: Option<(Range<usize>, String)> = None;
    for (event, range) in Parser::new(source).into_offset_iter() {
        match event {
            Event::Start(Tag::CodeBlock(_)) => open = Some((range, String::new())),
            Event::Text(text) => {
                if let Some((_, code)) = open.as_mut() {
                    code.push_str(&text);
                }
            }
            Event::End(TagEnd::CodeBlock) => blocks.extend(open.take()),
            _ => {}
        }
    }
    let [(first, path), (_, _), ..] = blocks.as_slice() else {
        return (None, source.to_owned());
    };
    let path = path.trim_end_matches('\n');
    if path.is_empty() || path.contains(char::is_whitespace) {
        return (None, source.to_owned());
    }
    let rest = format!("{}{}", &source[..first.start], &source[first.end..]);
    (Some(path.to_owned()), rest)
}

/// A popup card: raised, bordered and shadowed, as the search card is.
fn card(theme: Theme) -> Div {
    div()
        .absolute()
        // A press on the popup is not a press on the text behind it.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .p(px(8.))
        .rounded(px(6.))
        .border_1()
        .border_color(theme.line)
        .bg(theme.raised)
        .text_size(px(12.))
        .text_color(theme.text)
        .shadow(vec![BoxShadow {
            color: hsla(0., 0., 0., 0.18),
            offset: point(px(0.), px(8.)),
            blur_radius: px(24.),
            spread_radius: px(0.),
        }])
}

#[cfg(test)]
mod tests {
    use super::hover_parts;

    #[test]
    fn rust_analyzers_module_line_comes_off_the_signature() {
        let (module, body) =
            hover_parts("\n```rust\nlspcheck\n```\n\n```rust\nfn greet(name: &str) -> String\n```");
        assert_eq!(module.as_deref(), Some("lspcheck"));
        assert!(body.contains("fn greet(name: &str) -> String"));
        assert!(!body.contains("lspcheck"));
    }

    #[test]
    fn a_hover_without_a_module_line_is_unchanged() {
        let text = "```rust\nfn greet(name: &str) -> String\n```\n\nSays hello.";
        assert_eq!(hover_parts(text), (None, text.to_owned()));
    }

    #[test]
    fn a_first_block_with_spaces_is_not_a_module_line() {
        let text = "```rust\nlet x: u32\n```\n\n```rust\nlet y = 1;\n```";
        assert_eq!(hover_parts(text).0, None);
    }
}

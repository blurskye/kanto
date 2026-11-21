//! The chat search palette the sidebar's search opens: a field over the window,
//! and the recent chats it narrows as the user types.

use crate::navigation::SEARCH_ROW_RADIUS;
use crate::single_line::SingleLine;
use crate::theme::{px, ROW, TEXT_BASE};
use crate::{
    composer::input::{InputEvent, TextInput},
    net,
    session::Session,
    sidebar::display_title,
    theme::Theme,
};
use gpui::{
    div, hsla, point, prelude::*, rgba, BoxShadow, ClickEvent, Context, Entity, EventEmitter,
    Focusable, IntoElement, KeyDownEvent, MouseButton, Render, SharedString, Task, Window,
};
use kanto_client::{connection::ClientError, conversations::ConversationConnection};
use kanto_contracts::conversations::browse::{ChatGroup, ChatPageRequest};
use std::time::Duration;

/// The web's palette pages ten chats at a time.
const PAGE: usize = 10;

fn loading_rows(pending: bool) -> &'static [f32] {
    if pending {
        &[0.68, 0.47, 0.58]
    } else {
        &[]
    }
}

// Read-only searches keep retrying transport failures quietly. A repeated refusal
// can use the mock's Refresh row; a dropped connection cannot.
fn retry_delay(error: &ClientError, failures: u32) -> Option<Duration> {
    let temporary = matches!(
        error,
        ClientError::Offline
            | ClientError::Rejected(408 | 425 | 429 | 500..=599)
            | ClientError::Refused {
                status: 408 | 425 | 429 | 500..=599,
                ..
            }
    );
    (temporary || failures < 3).then(|| Duration::from_secs(u64::from(failures.clamp(1, 5))))
}

pub enum SearchEvent {
    /// The chat to open, with the title the palette shows for it.
    Open(i64, String),
    Close,
}

pub struct Search {
    session: Session,
    input: Entity<TextInput>,
    query: String,
    /// The first page of chats the server finds for the query, or the recent
    /// chats when the query is empty.
    results: Vec<(i64, String)>,
    /// Why the last search failed; the palette offers a Refresh.
    error: Option<String>,
    /// The query the current results answer. Enter opens a row only for that query.
    loaded_for: Option<String>,
    /// Counts the searches sent, so an answer to an older query is dropped.
    generation: u64,
    _search: Option<Task<()>>,
    pending: bool,
    highlight: usize,
    /// Set on open, so the field takes the keyboard and the recent chats load on
    /// the first frame.
    opened: bool,
}

impl EventEmitter<SearchEvent> for Search {}

impl Search {
    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new(cx, "Search chat", false, false));
        cx.subscribe(
            &input,
            |this: &mut Self, _input, event: &InputEvent, cx| match event {
                InputEvent::Changed => {
                    this.query = this.input.read(cx).text().to_owned();
                    this.highlight = 0;
                    this.search(cx);
                }
                InputEvent::Submit => {
                    if !this.pending && this.loaded_for.as_deref() == Some(this.query.as_str()) {
                        if let Some((id, title)) = this.results.get(this.highlight).cloned() {
                            cx.emit(SearchEvent::Open(id, title));
                        }
                    }
                }
                InputEvent::Up => this.move_highlight(-1, cx),
                InputEvent::Down => this.move_highlight(1, cx),
            },
        )
        .detach();
        Self {
            session,
            input,
            query: String::new(),
            results: Vec::new(),
            error: None,
            loaded_for: None,
            generation: 0,
            _search: None,
            pending: false,
            highlight: 0,
            opened: true,
        }
    }

    /// Asks the server for the first page of chats that match the query. Chats match
    /// by title or by what was said in them, as in the web's palette.
    fn search(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        let connection = self.session.connection.clone();
        let query = self.query.clone();
        let answers = query.clone();
        let request = net::spawn(cx, async move {
            let request = ChatPageRequest {
                group: ChatGroup::All,
                query,
                after: None,
                limit: PAGE as u16,
            };
            let mut failures = 0_u32;
            loop {
                match connection.chat_page(request.clone()).await {
                    Ok(page) => break Ok(page),
                    Err(error) => {
                        failures = failures.saturating_add(1);
                        match retry_delay(&error, failures) {
                            Some(delay) => tokio::time::sleep(delay).await,
                            None => break Err(error.to_string()),
                        }
                    }
                }
            }
        });
        self.error = None;
        self.pending = true;
        cx.notify();
        self._search = Some(cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |search, cx| {
                // An answer to an older query is dropped.
                if search.generation != generation {
                    return;
                }
                search.pending = false;
                match result {
                    Ok(page) => {
                        search.results = page
                            .chats
                            .into_iter()
                            .map(|chat| (chat.id, display_title(&chat.title)))
                            .collect();
                        search.error = None;
                    }
                    Err(message) => {
                        search.results.clear();
                        search.error = Some(message);
                    }
                }
                search.loaded_for = Some(answers);
                search.highlight = search.highlight.min(search.results.len().saturating_sub(1));
                cx.notify();
            })
            .ok();
        }));
    }

    fn move_highlight(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.results.len() as isize;
        if self.pending || len == 0 {
            return;
        }
        self.highlight = (self.highlight as isize + delta).clamp(0, len - 1) as usize;
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            cx.emit(SearchEvent::Close);
        }
    }
}

impl Render for Search {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        if std::mem::take(&mut self.opened) {
            window.focus(&self.input.read(cx).focus_handle(cx));
            self.search(cx);
        }
        let matches = if self.pending {
            Vec::new()
        } else {
            self.results.clone()
        };
        let heading = if self.query.trim().is_empty() {
            "Recent chats"
        } else {
            "Chats"
        };
        let mut results = div()
            .id("search-results")
            .flex()
            .flex_col()
            .px(px(4.))
            .pb(px(10.));
        if self.pending {
            let mut skeleton = div().flex().flex_col().p(px(12.));
            for width in loading_rows(self.pending) {
                skeleton = skeleton.child(
                    div()
                        .h(px(36.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(
                            div()
                                .size(px(16.))
                                .flex_none()
                                .rounded(px(4.))
                                .bg(theme.raised),
                        )
                        .child(
                            div()
                                .h(px(8.))
                                .w(gpui::relative(*width))
                                .rounded(px(4.))
                                .bg(theme.raised),
                        ),
                );
            }
            results = results.child(skeleton);
        } else if self.error.is_some() {
            results = results.child(
                div()
                    .px(px(8.))
                    .py(px(8.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(12.))
                    .line_height(px(20.))
                    .text_color(theme.muted)
                    .child("Could not load chats.")
                    .child(
                        crate::motion::feedback(
                            div().id("search-refresh"),
                            gpui::transparent_black(),
                            gpui::transparent_black(),
                            gpui::transparent_black(),
                            theme.motion,
                        )
                        .foreground(theme.text, theme.text, theme.text)
                        .px(px(8.))
                        .py(px(4.))
                        .rounded(px(4.))
                        .hover(|style| style.underline())
                        .cursor_pointer()
                        .child("Refresh")
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.search(cx))),
                    ),
            );
        } else if matches.is_empty() {
            let empty = if self.query.trim().is_empty() {
                "No recent chats.".to_owned()
            } else {
                format!("No results for \u{201c}{}\u{201d}.", self.query)
            };
            results = results.child(
                div()
                    .px(px(8.))
                    .py(px(8.))
                    .text_size(px(12.))
                    .line_height(px(20.))
                    .text_color(theme.muted)
                    .child(empty),
            );
        }
        for (index, (id, title)) in matches.into_iter().enumerate() {
            if index == 0 {
                results = results.child(
                    div()
                        .h(px(20.))
                        .mb(px(4.))
                        .px(px(8.))
                        .text_size(px(12.))
                        .line_height(px(20.))
                        .text_color(theme.muted)
                        .child(heading),
                );
            }
            let active = index == self.highlight;
            let focus = window
                .use_keyed_state(
                    SharedString::from(format!("search-focus-{id}")),
                    cx,
                    |_, cx| cx.focus_handle(),
                )
                .read(cx)
                .clone();
            let focused = focus.is_focused(window);
            let keyboard_title = title.clone();
            results = results.child(
                crate::motion::feedback(
                    div().id(SharedString::from(format!("search-row-{id}"))),
                    if active {
                        theme.hover
                    } else {
                        gpui::transparent_black()
                    },
                    theme.hover,
                    theme.hover,
                    theme.motion,
                )
                .foreground(
                    if active { theme.text } else { theme.secondary },
                    theme.text,
                    theme.text,
                )
                .w_full()
                .h(px(ROW))
                .flex_none()
                .px(px(8.))
                .rounded(px(SEARCH_ROW_RADIUS))
                .relative()
                .track_focus(&focus)
                .on_mouse_down(MouseButton::Left, move |_, window, _| window.focus(&focus))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .text_size(px(TEXT_BASE))
                .line_height(px(19.5))
                .text_color(if active { theme.text } else { theme.secondary })
                .cursor_pointer()
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if this.highlight != index {
                        this.highlight = index;
                        cx.notify();
                    }
                }))
                // The web reserves a 16px icon slot before each title.
                .child(div().flex_none().w(px(16.)).h(px(16.)))
                .child(div().flex_1().min_w_0().single_line().child(title.clone()))
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(SEARCH_ROW_RADIUS))
                        .when(focused, |ring| {
                            ring.border_2().border_color(theme.secondary)
                        }),
                )
                .on_key_down(cx.listener(move |_, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "enter" || event.keystroke.key == "space" {
                        cx.stop_propagation();
                        cx.emit(SearchEvent::Open(id, keyboard_title.clone()));
                    }
                }))
                .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                    cx.emit(SearchEvent::Open(id, title.clone()))
                })),
            );
        }
        let card = div()
            .w(px(560.))
            .flex()
            .flex_col()
            .rounded(px(10.))
            .border_1()
            .border_color(theme.line_strong)
            .bg(theme.panel)
            .overflow_hidden()
            .shadow(vec![
                BoxShadow {
                    color: hsla(0., 0., 0., 0.12),
                    offset: point(px(0.), px(1.)),
                    blur_radius: px(2.),
                    spread_radius: px(0.),
                },
                BoxShadow {
                    color: hsla(0., 0., 0., 0.18),
                    offset: point(px(0.), px(8.)),
                    blur_radius: px(24.),
                    spread_radius: px(0.),
                },
            ])
            // A press inside the card is not a press on the scrim behind it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .h(px(48.))
                    .px(px(12.))
                    .py(px(8.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(self.input.clone()),
            )
            .child(results);
        div()
            .id("search-scrim")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .w_full()
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x00000066))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(SearchEvent::Close)))
            .child(card)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temporary_search_failures_keep_retrying_quietly() {
        for error in [
            ClientError::Offline,
            ClientError::Rejected(408),
            ClientError::Rejected(429),
            ClientError::Rejected(503),
        ] {
            assert!(retry_delay(&error, 1).is_some());
            assert_eq!(retry_delay(&error, 100), Some(Duration::from_secs(5)));
        }
    }

    #[test]
    fn only_repeated_non_temporary_failures_reach_the_refresh_row() {
        assert!(retry_delay(&ClientError::Forbidden, 1).is_some());
        assert!(retry_delay(&ClientError::Forbidden, 2).is_some());
        assert_eq!(retry_delay(&ClientError::Forbidden, 3), None);
    }

    #[test]
    fn three_still_loading_rows_only_while_pending() {
        assert_eq!(loading_rows(true), &[0.68, 0.47, 0.58]);
        assert!(loading_rows(false).is_empty());
    }
}

//! The Call sheet the composer's Call button opens. Calls run in the web app and
//! need a microphone. This window cannot capture audio, so the sheet shows the
//! settings a call would use and cannot start one.

use crate::theme::px;
use crate::{motion, net, session::Session, theme::Theme};
use gpui::{
    div, hsla, prelude::*, rgba, ClickEvent, Context, EventEmitter, FocusHandle, FontWeight,
    IntoElement, KeyDownEvent, MouseButton, Render, Task, Window,
};
use kanto_client::media_settings::MediaSettingsConnection;

pub enum CallEvent {
    Close,
}

/// What the sheet shows, read from the media settings the web's call uses.
struct Settings {
    microphone: bool,
    upload: bool,
    voice: String,
}

pub struct CallSheet {
    settings: Option<Settings>,
    error: Option<String>,
    _load: Task<()>,
    /// The sheet takes the keyboard when it opens, so Enter cannot reach the composer.
    focus: FocusHandle,
    focus_pending: bool,
}

impl EventEmitter<CallEvent> for CallSheet {}

impl CallSheet {
    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        let connection = session.connection.clone();
        let request = net::spawn(cx, async move {
            connection
                .load_media_settings()
                .await
                .map(|view| Settings {
                    microphone: view.settings.privacy.allow_microphone,
                    upload: view.settings.privacy.allow_provider_upload,
                    voice: view.settings.realtime.voice,
                })
                .map_err(|error| error.to_string())
        });
        let load = cx.spawn(async move |this, cx| {
            let result = request.await;
            this.update(cx, |sheet, cx| {
                match result {
                    Ok(settings) => sheet.settings = Some(settings),
                    Err(message) => sheet.error = Some(message),
                }
                cx.notify();
            })
            .ok();
        });
        Self {
            settings: None,
            error: None,
            _load: load,
            focus: cx.focus_handle(),
            focus_pending: true,
        }
    }
}

fn on_off(on: bool) -> &'static str {
    if on {
        "on"
    } else {
        "off"
    }
}

impl Render for CallSheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        if std::mem::take(&mut self.focus_pending) {
            window.focus(&self.focus);
        }
        let (microphone, upload, voice) = match &self.settings {
            Some(settings) => (
                on_off(settings.microphone).to_owned(),
                on_off(settings.upload).to_owned(),
                settings.voice.clone(),
            ),
            None => (String::new(), String::new(), String::new()),
        };
        let fact = |text: String| {
            div()
                .w_full()
                .text_size(px(13.))
                .line_height(px(17.333))
                .text_color(theme.text)
                .child(text)
        };
        let card = div()
            .w(px(440.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(16.))
            .rounded(px(10.))
            .border_1()
            .border_color(theme.line)
            .bg(theme.bg)
            // A press inside the card does not reach the scrim behind it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .h(px(32.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(15.))
                            .line_height(px(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text)
                            .child("Call"),
                    )
                    .child(
                        div()
                            .id("call-close")
                            .h(px(32.))
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(theme.line)
                            .text_size(px(13.))
                            .text_color(theme.text)
                            .cursor_pointer()
                            .child("Close")
                            .on_click(
                                cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(CallEvent::Close)),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .children(match &self.error {
                        Some(message) => vec![fact(message.clone())],
                        None => vec![
                            fact(format!("Microphone: {microphone}")),
                            fact(format!("Provider upload: {upload}")),
                            fact(format!("Voice: {voice}")),
                        ],
                    }),
            )
            .child(
                // Nothing can start a call here, so the button is drawn disabled.
                div()
                    .w_full()
                    .h(px(32.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(theme.line)
                    .text_size(px(13.))
                    .text_color(theme.text)
                    .opacity(0.5)
                    .child("Start call"),
            );
        let scrim = div()
            .id("call-scrim")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.emit(CallEvent::Close);
                }
            }))
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .w_full()
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(
                if matches!(
                    window.appearance(),
                    gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
                ) {
                    hsla(0., 0., 0., 0.28)
                } else {
                    rgba(0x00000047).into()
                },
            )
            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(CallEvent::Close)))
            .child(motion::rise(
                "call-card",
                motion::SLOW,
                card.into_any_element(),
            ));
        motion::fade("call-scrim", motion::FAST, scrim)
    }
}

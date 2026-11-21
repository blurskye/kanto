//! Root-layer settings dialogs, sized to their content: a title row with the close button, the
//! body, and the buttons right under it. Pages keep their drafts and own the actions; footers use
//! the verbs Add, Save, Cancel and Remove.

use crate::theme::{px, Theme, RADIUS, RADIUS_PANEL, ROW};
use gpui::{
    anchored, deferred, div, point, prelude::*, AnchoredPositionMode, Animation, AnimationExt,
    AnyElement, ClickEvent, Context, FontWeight, KeyDownEvent, MouseButton, Window,
};

/// The dialog width, and the larger one for dialogs with tables or long forms.
const WIDTH: f32 = 480.;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Motion {
    Standard,
    Provider,
    Shortcut,
}

/// A dialog with a body.
pub(crate) fn render<T: 'static>(
    title: &str,
    body: impl IntoElement,
    footer: impl IntoElement,
    theme: Theme,
    window: &Window,
    cx: &Context<T>,
    close: fn(&mut T, &mut Context<T>),
) -> AnyElement {
    dialog(
        title,
        Some(body.into_any_element()),
        Some(footer.into_any_element()),
        None,
        Motion::Standard,
        theme,
        window,
        cx,
        close,
    )
}

/// A dialog whose controls are in the body, without a footer band.
pub(super) fn body_only<T: 'static>(
    title: &str,
    body: impl IntoElement,
    theme: Theme,
    window: &Window,
    cx: &Context<T>,
    close: fn(&mut T, &mut Context<T>),
) -> AnyElement {
    dialog(
        title,
        Some(body.into_any_element()),
        None,
        None,
        Motion::Standard,
        theme,
        window,
        cx,
        close,
    )
}

/// A confirmation: a title and its buttons, with no body band.
pub(crate) fn confirm<T: 'static>(
    title: &str,
    footer: impl IntoElement,
    theme: Theme,
    window: &Window,
    cx: &Context<T>,
    close: fn(&mut T, &mut Context<T>),
) -> AnyElement {
    dialog(
        title,
        None,
        Some(footer.into_any_element()),
        None,
        Motion::Standard,
        theme,
        window,
        cx,
        close,
    )
}

/// Shortcuts uses the kit's fade-only entrance, no exit animation, and no footer for built-ins.
pub(super) fn shortcut<T: 'static>(
    title: &str,
    body: Option<AnyElement>,
    footer: Option<AnyElement>,
    overlay: Option<AnyElement>,
    theme: Theme,
    window: &Window,
    cx: &Context<T>,
    close: fn(&mut T, &mut Context<T>),
) -> AnyElement {
    dialog(
        title,
        body,
        footer,
        overlay,
        Motion::Shortcut,
        theme,
        window,
        cx,
        close,
    )
}

/// The provider picker shares one fading dialog across its steps.
pub(super) fn provider<T: 'static>(
    title: &str,
    body: impl IntoElement,
    footer: impl IntoElement,
    theme: Theme,
    window: &Window,
    cx: &Context<T>,
    close: fn(&mut T, &mut Context<T>),
) -> AnyElement {
    dialog(
        title,
        Some(body.into_any_element()),
        Some(footer.into_any_element()),
        None,
        Motion::Provider,
        theme,
        window,
        cx,
        close,
    )
}

fn dialog<T: 'static>(
    title: &str,
    body: Option<AnyElement>,
    footer: Option<AnyElement>,
    overlay: Option<AnyElement>,
    motion: Motion,
    theme: Theme,
    window: &Window,
    cx: &Context<T>,
    close: fn(&mut T, &mut Context<T>),
) -> AnyElement {
    let viewport = window.viewport_size();
    let has_body = body.is_some();
    let tallest = viewport.height - px(48.);
    let tallest = if tallest < px(720.) {
        tallest
    } else {
        px(720.)
    };
    let mut card = div()
        .id("settings-dialog-card")
        .w(px(WIDTH))
        .max_w(viewport.width - px(32.))
        .max_h(tallest)
        .flex()
        .flex_col()
        .rounded(px(RADIUS_PANEL))
        .border_1()
        .border_color(theme.line_strong)
        .bg(theme.panel)
        .text_color(theme.text)
        .text_size(px(13.))
        .overflow_hidden()
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(
            div()
                .flex_none()
                .min_h(px(48.))
                .pt(px(8.))
                .pr(px(10.))
                .pb(px(8.))
                .pl(px(16.))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .when(has_body, |s| s.border_b_1().border_color(theme.line))
                .child(
                    div()
                        .min_w_0()
                        .text_size(px(14.))
                        .line_height(px(20.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title.to_owned()),
                )
                .when(motion != Motion::Shortcut, |s| {
                    s.child(
                        div()
                            .id("settings-dialog-close")
                            .size(px(ROW))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(RADIUS))
                            .text_color(theme.muted)
                            .hover(move |s| s.bg(theme.hover))
                            .when(motion == Motion::Provider, |s| {
                                s.active(move |s| s.bg(theme.selected))
                            })
                            .cursor_pointer()
                            .on_click(
                                cx.listener(move |this, _: &ClickEvent, _, cx| close(this, cx)),
                            )
                            .child(crate::icons::icon(
                                crate::icons::KIT_X,
                                px(14.),
                                theme.muted,
                            )),
                    )
                }),
        );
    if let Some(body) = body {
        card = card.child(
            div()
                .id("settings-dialog-body")
                .flex_shrink()
                .min_h_0()
                .overflow_y_scroll()
                .p(px(16.))
                .child(body),
        );
    }
    if let Some(footer) = footer {
        card = card.child(
            div()
                .flex_none()
                .px(px(16.))
                .py(px(10.))
                .border_t_1()
                .border_color(theme.line)
                .child(footer),
        );
    }
    let card = if motion != Motion::Standard {
        if theme.motion {
            card.with_animation(
                if motion == Motion::Shortcut {
                    "shortcut-dialog-enter"
                } else {
                    "provider-dialog-enter"
                },
                Animation::new(std::time::Duration::from_millis(140)).with_easing(css_ease_out),
                |card, progress| card.opacity(progress),
            )
            .into_any_element()
        } else {
            card.into_any_element()
        }
    } else if theme.motion {
        card.with_animation(
            "settings-dialog-enter",
            Animation::new(crate::motion::SLOW).with_easing(crate::motion::ease_out),
            |card, progress| card.w(px(WIDTH * (0.98 + 0.02 * progress))),
        )
        .into_any_element()
    } else {
        card.into_any_element()
    };
    let content = div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .child(card);
    let content = if motion != Motion::Standard {
        content.into_any_element()
    } else {
        crate::motion::fade("settings-dialog-fade", crate::motion::BASE, content)
    };
    deferred(
        anchored()
            .position_mode(AnchoredPositionMode::Window)
            .position(point(px(0.), px(0.)))
            .child(
                div()
                    .id("settings-dialog")
                    .w(viewport.width)
                    .h(viewport.height)
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(gpui::rgba(0x00000099))
                    .occlude()
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                        if event.keystroke.key == "escape" {
                            cx.stop_propagation();
                            close(this, cx);
                        }
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| close(this, cx)))
                    .child(content)
                    .children(overlay),
            ),
    )
    .priority(5)
    .into_any_element()
}

// CSS ease-out is cubic-bezier(0, 0, .58, 1), not the shell's entrance curve.
fn css_ease_out(progress: f32) -> f32 {
    let (mut low, mut high) = (0_f32, 1_f32);
    for _ in 0..20 {
        let t = (low + high) * 0.5;
        let x = 3. * (1. - t) * t * t * 0.58 + t * t * t;
        if x < progress {
            low = t;
        } else {
            high = t;
        }
    }
    let t = (low + high) * 0.5;
    if progress <= 0. {
        0.
    } else if progress >= 1. {
        1.
    } else {
        3. * (1. - t) * t * t + t * t * t
    }
}

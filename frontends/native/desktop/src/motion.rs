//! The web's cubic-bezier(.22, 1, .36, 1), surface entrances and panel slides.
use crate::{settings::prefs, theme::px};
use gpui::{
    div, prelude::*, Animation, AnimationExt, AnyElement, App, Div, Element, ElementId, Hsla,
    IntoElement, MouseButton, Stateful, Window,
};
use std::time::{Duration, Instant};

pub const HOVER: Duration = Duration::from_millis(120);

pub const FAST: Duration = Duration::from_millis(150);
pub const BASE: Duration = Duration::from_millis(180);
pub const SLOW: Duration = Duration::from_millis(220);
pub const SIDEBAR: Duration = Duration::from_millis(340);

/// CSS `ease`, used by the sidebar's label crossfade.
pub fn ease(progress: f32) -> f32 {
    bezier(progress, 0.25, 0.25, 0.1, 1.)
}

pub fn ease_out(progress: f32) -> f32 {
    bezier(progress, 0.22, 0.36, 1., 1.)
}

pub fn ease_in(progress: f32) -> f32 {
    bezier(progress, 0.4, 1., 0., 1.)
}

pub fn ease_in_out(progress: f32) -> f32 {
    bezier(progress, 0.42, 0.58, 0., 1.)
}

pub fn mix(from: Hsla, to: Hsla, progress: f32) -> Hsla {
    // CSS interpolates colours in sRGB, not HSL.
    let from = gpui::Rgba::from(from);
    let to = gpui::Rgba::from(to);
    gpui::Rgba {
        r: from.r + (to.r - from.r) * progress,
        g: from.g + (to.g - from.g) * progress,
        b: from.b + (to.b - from.b) * progress,
        a: from.a + (to.a - from.a) * progress,
    }
    .into()
}

/// A surface that fades in where it is, unless reduced motion is enabled.
pub fn fade<E>(id: impl Into<ElementId>, duration: Duration, surface: E) -> AnyElement
where
    E: Styled + IntoElement + 'static,
{
    if prefs::reduces_motion() {
        return surface.into_any_element();
    }
    surface
        .with_animation(
            id,
            Animation::new(duration).with_easing(ease_out),
            |surface, progress| surface.opacity(progress),
        )
        .into_any_element()
}

/// A dialog surface that rises 4px, with the web's shorter opacity transition.
pub fn rise(id: impl Into<ElementId>, duration: Duration, surface: AnyElement) -> AnyElement {
    let wrapper = div().child(surface);
    if prefs::reduces_motion() {
        return wrapper.into_any_element();
    }
    wrapper
        .with_animation(id, Animation::new(duration), move |wrapper, progress| {
            let opacity = ease_out(progress * duration.as_secs_f32() / BASE.as_secs_f32());
            wrapper
                .opacity(opacity)
                .relative()
                .top(px(4. * (1. - ease_out(progress))))
        })
        .into_any_element()
}

/// An interruptible CSS-style numeric transition, also used for measured heights.
pub struct Transition {
    from: f32,
    target: f32,
    started: Instant,
    duration: Duration,
    easing: fn(f32) -> f32,
}

impl Transition {
    pub fn new(value: f32, duration: Duration) -> Self {
        Self {
            from: value,
            target: value,
            started: Instant::now(),
            duration,
            easing: ease_out,
        }
    }

    fn at(&self, now: Instant) -> f32 {
        let progress =
            now.saturating_duration_since(self.started).as_secs_f32() / self.duration.as_secs_f32();
        self.from + (self.target - self.from) * (self.easing)(progress)
    }

    pub fn with_easing(mut self, easing: fn(f32) -> f32) -> Self {
        self.easing = easing;
        self
    }

    fn update(&mut self, target: f32, enabled: bool, now: Instant) -> f32 {
        if !enabled {
            self.from = target;
            self.target = target;
        } else if target != self.target {
            self.from = self.at(now);
            self.target = target;
            self.started = now;
        }
        self.at(now)
    }

    pub fn draw(&mut self, target: f32, enabled: bool, window: &mut Window) -> f32 {
        let value = self.update(target, enabled, Instant::now());
        if value != self.target {
            window.request_animation_frame();
        }
        value
    }
}

/// Interruptible colour interpolation, including the web's `ease` label fades.
pub struct ColorTransition {
    from: Option<Hsla>,
    target: Option<Hsla>,
    progress: Transition,
}

impl ColorTransition {
    pub fn new(duration: Duration, easing: fn(f32) -> f32) -> Self {
        let mut progress = Transition::new(1., duration);
        progress.easing = easing;
        Self {
            from: None,
            target: None,
            progress,
        }
    }

    pub fn draw(&mut self, target: Hsla, enabled: bool, window: &mut Window) -> Hsla {
        let now = Instant::now();
        if self.target != Some(target) {
            self.from = Some(match (self.from, self.target) {
                (Some(from), Some(to)) => mix(from, to, self.progress.at(now)),
                _ => target,
            });
            self.target = Some(target);
            self.progress.from = 0.;
            self.progress.target = 1.;
            self.progress.started = now;
        }
        mix(
            self.from.unwrap_or(target),
            target,
            self.progress.draw(1., enabled, window),
        )
    }
}

/// Hover/press feedback without changing the control's hit region or handlers.
#[derive(IntoElement)]
pub struct Feedback {
    element: Stateful<Div>,
    normal: Hsla,
    hover: Hsla,
    pressed: Hsla,
    enabled: bool,
    foreground: Option<(Hsla, Hsla, Hsla)>,
    content: Option<Box<dyn FnOnce(Hsla, f32) -> gpui::AnyElement>>,
    pressed_scale: f32,
    hover_scale: f32,
    duration: Duration,
    easing: fn(f32) -> f32,
    children: Vec<FeedbackChild>,
    hover_listener: Option<Box<dyn Fn(&bool, &mut Window, &mut App)>>,
    focus_hover: bool,
    focus_border: Option<Hsla>,
    focus_outline: Option<Hsla>,
    outline_width: f32,
    outline_offset: f32,
    outline_radius: f32,
}

enum FeedbackChild {
    Element(AnyElement),
    Colored {
        colors: (Hsla, Hsla, Hsla),
        render: Box<dyn FnOnce(Hsla) -> AnyElement>,
    },
}

impl Feedback {
    /// Keyboard focus uses the same animated surface as pointer hover, without a ring.
    pub fn focus_hover(mut self) -> Self {
        self.focus_hover = true;
        self
    }

    /// A field's keyboard-only focus changes its border, never its fill.
    pub fn focus_border(mut self, color: Hsla) -> Self {
        self.focus_border = Some(color);
        self
    }

    /// Desktop buttons use a neutral 1.5px keyboard-only outline, offset by 1px.
    pub fn focus_outline(mut self, color: Hsla) -> Self {
        self.focus_outline = Some(color);
        self
    }

    /// Keep a circular trigger circular; runtime uses an inset 2px outline.
    pub fn focus_outline_style(mut self, width: f32, offset: f32, radius: f32) -> Self {
        self.outline_width = width;
        self.outline_offset = offset;
        self.outline_radius = radius;
        self
    }

    pub(crate) fn background_target(&self, hovered: bool, pressed: bool, focused: bool) -> Hsla {
        if pressed {
            self.pressed
        } else if hovered || (self.focus_hover && focused) {
            self.hover
        } else {
            self.normal
        }
    }

    pub fn on_hover(mut self, listener: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.hover_listener = Some(Box::new(listener));
        self
    }

    pub fn hover_scale(mut self, scale: f32) -> Self {
        self.hover_scale = scale;
        self
    }

    pub fn timing(mut self, duration: Duration, easing: fn(f32) -> f32) -> Self {
        self.duration = duration;
        self.easing = easing;
        self
    }

    /// Selection and open fills remain transition targets, not style overrides.
    pub fn bg(mut self, color: Hsla) -> Self {
        self.normal = color;
        self
    }

    pub fn text_color(mut self, color: Hsla) -> Self {
        if let Some(colors) = &mut self.foreground {
            colors.0 = color;
        }
        self.element = self.element.text_color(color);
        self
    }

    /// A child whose ink follows the row hover, without changing its own hit region.
    pub fn colored_child(
        mut self,
        normal: Hsla,
        hover: Hsla,
        pressed: Hsla,
        render: impl FnOnce(Hsla) -> AnyElement + 'static,
    ) -> Self {
        self.children.push(FeedbackChild::Colored {
            colors: (normal, hover, pressed),
            render: Box::new(render),
        });
        self
    }
    pub fn foreground(mut self, normal: Hsla, hover: Hsla, pressed: Hsla) -> Self {
        self.foreground = Some((normal, hover, pressed));
        self
    }

    /// Rebuild only the visual face at the CSS scale; the outer hit area stays fixed.
    pub fn face(
        mut self,
        pressed_scale: f32,
        content: impl FnOnce(Hsla, f32) -> gpui::AnyElement + 'static,
    ) -> Self {
        self.pressed_scale = pressed_scale;
        self.content = Some(Box::new(content));
        self
    }
}

pub fn feedback(
    element: Stateful<Div>,
    normal: Hsla,
    hover: Hsla,
    pressed: Hsla,
    enabled: bool,
) -> Feedback {
    Feedback {
        element,
        normal,
        hover,
        pressed,
        enabled,
        foreground: None,
        content: None,
        pressed_scale: 1.,
        hover_scale: 1.,
        duration: HOVER,
        easing: ease,
        children: Vec::new(),
        hover_listener: None,
        focus_hover: false,
        focus_border: None,
        focus_outline: None,
        outline_width: 1.5,
        outline_offset: 1.,
        outline_radius: 6.,
    }
}

impl gpui::InteractiveElement for Feedback {
    fn interactivity(&mut self) -> &mut gpui::Interactivity {
        self.element.interactivity()
    }
}

impl gpui::StatefulInteractiveElement for Feedback {}

impl gpui::Styled for Feedback {
    fn style(&mut self) -> &mut gpui::StyleRefinement {
        self.element.style()
    }
}

impl gpui::ParentElement for Feedback {
    fn extend(&mut self, elements: impl IntoIterator<Item = gpui::AnyElement>) {
        self.children
            .extend(elements.into_iter().map(FeedbackChild::Element));
    }
}

struct FeedbackState {
    focus: Option<gpui::FocusHandle>,
    pointer_focus: bool,
    hovered: bool,
    pressed: bool,
    background: ColorTransition,
    foreground: ColorTransition,
    scale: Transition,
    children: Vec<ColorTransition>,
}

impl RenderOnce for Feedback {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = Element::id(&self.element).expect("feedback controls have stable IDs");
        let state = window.use_keyed_state(id, cx, |_, _| FeedbackState {
            focus: None,
            pointer_focus: false,
            hovered: false,
            pressed: false,
            background: ColorTransition::new(self.duration, self.easing),
            foreground: ColorTransition::new(self.duration, self.easing),
            scale: if self.hover_scale != 1. {
                Transition::new(1., self.duration).with_easing(self.easing)
            } else {
                Transition::new(1., FAST)
            },
            children: Vec::new(),
        });
        let has_focus =
            self.focus_hover || self.focus_border.is_some() || self.focus_outline.is_some();
        let focused = if has_focus {
            let focus = state.update(cx, |state, cx| {
                state
                    .focus
                    .get_or_insert_with(|| cx.focus_handle().tab_index(0).tab_stop(true))
                    .clone()
            });
            self.element = self.element.track_focus(&focus);
            state.update(cx, |state, _| {
                if !focus.is_focused(window) {
                    state.pointer_focus = false;
                }
                focus.is_focused(window) && !state.pointer_focus
            })
        } else {
            false
        };
        if focused {
            if let Some(color) = self.focus_border {
                self.element = self.element.border_color(color);
            }
            if let Some(color) = self.focus_outline {
                let width = self.outline_width;
                let outset = width + self.outline_offset;
                let radius = self.outline_radius + outset;
                self.element = self.element.relative().child(
                    gpui::canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            window.paint_quad(gpui::quad(
                                bounds.dilate(px(outset)),
                                px(radius),
                                gpui::transparent_black(),
                                px(width),
                                color,
                                gpui::BorderStyle::default(),
                            ));
                        },
                    )
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
                );
            }
        }
        self.enabled &= !prefs::reduces_motion();
        let feedback_focused = focused && (self.focus_hover || self.focus_border.is_some());
        let (color, foreground, scale, child_colors) = state.update(cx, |state, _| {
            let target = self.background_target(state.hovered, state.pressed, focused);
            let color = state.background.draw(target, self.enabled, window);
            let foreground = self.foreground.map(|(normal, hover, pressed)| {
                let target = if state.pressed {
                    pressed
                } else if state.hovered || feedback_focused {
                    hover
                } else {
                    normal
                };
                state.foreground.draw(target, self.enabled, window)
            });
            let scale = state.scale.draw(
                if state.pressed {
                    self.pressed_scale
                } else if state.hovered {
                    self.hover_scale
                } else {
                    1.
                },
                self.enabled,
                window,
            );
            let mut child_colors = Vec::new();
            for child in &self.children {
                if let FeedbackChild::Colored {
                    colors: (normal, hover, pressed),
                    ..
                } = child
                {
                    let index = child_colors.len();
                    if state.children.len() <= index {
                        state
                            .children
                            .push(ColorTransition::new(self.duration, self.easing));
                    }
                    let target = if state.pressed {
                        *pressed
                    } else if state.hovered || feedback_focused {
                        *hover
                    } else {
                        *normal
                    };
                    child_colors.push(state.children[index].draw(target, self.enabled, window));
                }
            }
            (color, foreground, scale, child_colors)
        });
        if let Some(foreground) = foreground {
            self.element = self.element.text_color(foreground);
        }
        let mut child_colors = child_colors.into_iter();
        for child in self.children {
            self.element = self.element.child(match child {
                FeedbackChild::Element(element) => element,
                FeedbackChild::Colored { render, .. } => render(child_colors.next().unwrap()),
            });
        }
        if let Some(content) = self.content {
            self.element = self
                .element
                .child(content(foreground.unwrap_or(color), scale));
        }
        let hover = state.clone();
        let down = state.clone();
        let up = state.clone();
        let keyboard = state.clone();
        let focus_hover = has_focus;
        self.element
            .on_key_down(move |_, _, cx| {
                if focus_hover {
                    keyboard.update(cx, |state, cx| {
                        state.pointer_focus = false;
                        cx.notify();
                    });
                }
            })
            .bg(if self.pressed_scale != 1. {
                gpui::transparent_black()
            } else {
                color
            })
            .on_hover(move |hovered, window, cx| {
                hover.update(cx, |state, cx| {
                    state.hovered = *hovered;
                    if !hovered {
                        state.pressed = false;
                    }
                    cx.notify();
                });
                if let Some(listener) = &self.hover_listener {
                    listener(hovered, window, cx);
                }
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                down.update(cx, |state, cx| {
                    state.pointer_focus = true;
                    state.pressed = true;
                    cx.notify();
                })
            })
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                up.update(cx, |state, cx| {
                    state.pressed = false;
                    cx.notify();
                })
            })
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                state.update(cx, |state, cx| {
                    state.pressed = false;
                    cx.notify();
                })
            })
    }
}

/// CSS `cubic-bezier(x1, y1, x2, y2)` at `progress`; note the argument order.
pub(crate) fn bezier(progress: f32, x1: f32, x2: f32, y1: f32, y2: f32) -> f32 {
    let progress = progress.clamp(0., 1.);
    if progress == 0. || progress == 1. {
        return progress;
    }
    let (mut low, mut high) = (0_f32, 1_f32);
    for _ in 0..20 {
        let t = (low + high) * 0.5;
        let x = 3. * (1. - t).powi(2) * t * x1 + 3. * (1. - t) * t * t * x2 + t * t * t;
        if x < progress {
            low = t;
        } else {
            high = t;
        }
    }
    let t = (low + high) * 0.5;
    3. * (1. - t).powi(2) * t * y1 + 3. * (1. - t) * t * t * y2 + t * t * t
}

pub struct Slide {
    from: f32,
    target: f32,
    started: Instant,
    duration: Duration,
}

impl Slide {
    pub fn new(open: bool) -> Self {
        Self::with_duration(open, FAST)
    }

    /// A slide that takes `duration`, such as the sidebar's collapse.
    pub fn with_duration(open: bool, duration: Duration) -> Self {
        let value = if open { 1. } else { 0. };
        Self {
            from: value,
            target: value,
            started: Instant::now(),
            duration,
        }
    }

    fn at(&self, now: Instant) -> f32 {
        let progress =
            now.saturating_duration_since(self.started).as_secs_f32() / self.duration.as_secs_f32();
        self.from + (self.target - self.from) * ease_out(progress)
    }

    fn update(&mut self, open: bool, enabled: bool, now: Instant) -> f32 {
        let target = if open { 1. } else { 0. };
        if !enabled {
            self.from = target;
            self.target = target;
        } else if self.target != target {
            self.from = self.at(now);
            self.target = target;
            self.started = now;
        }
        self.at(now)
    }

    pub fn draw(&mut self, open: bool, enabled: bool, window: &mut Window) -> f32 {
        let now = Instant::now();
        let value = self.update(open, enabled, now);
        if value != self.target {
            window.request_animation_frame();
        }
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_feedback_uses_120ms_css_ease() {
        let color = gpui::transparent_black();
        let helper = feedback(div().id("hover-test"), color, color, color, true);
        assert_eq!(helper.duration, Duration::from_millis(120));
        assert!(((helper.easing)(0.5) - 0.8024).abs() < 0.001);
    }

    #[test]
    fn runtime_focus_outline_is_inset_and_follows_the_pill() {
        let color = gpui::transparent_black();
        let helper = feedback(div().id("runtime-focus"), color, color, color, true)
            .focus_outline(color)
            .focus_outline_style(2., -2., 14.);
        assert_eq!(
            (
                helper.outline_width,
                helper.outline_offset,
                helper.outline_radius
            ),
            (2., -2., 14.)
        );
        assert_eq!(helper.background_target(false, false, true), color);
    }

    #[test]
    fn highlighted_fill_is_a_feedback_transition_target() {
        let normal = gpui::transparent_black();
        let hover = gpui::hsla(0., 0., 1., 1.);
        let row = feedback(div().id("highlight-test"), normal, hover, hover, true);
        let row = Feedback::bg(row, hover);
        assert_eq!(row.background_target(false, false, false), hover);
    }

    #[test]
    fn keyboard_focus_uses_the_hover_transition_target() {
        let normal = gpui::transparent_black();
        let hover = gpui::hsla(0., 0., 1., 1.);
        let helper = feedback(div().id("focus-test"), normal, hover, hover, true).focus_hover();
        assert_eq!(helper.background_target(false, false, true), hover);
        assert_eq!(helper.background_target(false, false, false), normal);
    }

    #[test]
    fn reduced_motion_finishes_feedback_without_animation() {
        let mut progress = Transition::new(0., HOVER).with_easing(ease);
        let now = progress.started;
        assert_eq!(progress.update(1., false, now), 1.);
        assert_eq!(progress.update(0., false, now), 0.);
        assert_eq!(progress.from, progress.target);
    }

    #[test]
    fn web_curve_has_exact_endpoints_and_moves_quickly_then_slows() {
        assert_eq!(ease_out(0.), 0.);
        assert_eq!(ease_out(1.), 1.);
        assert!((ease_out(0.5) - 0.9614).abs() < 0.001);
        assert!(ease_out(0.25) < ease_out(0.5));
    }

    #[test]
    fn shell_scale_and_track_use_the_web_durations_and_reverse_in_place() {
        for (from, target, duration) in [(1., 0.94, FAST), (0., 2., SIDEBAR)] {
            let mut transition = Transition::new(from, duration);
            transition.target = target;
            let halfway = transition.started + duration / 2;
            let value = transition.at(halfway);
            assert!((value - (from + (target - from) * ease_out(0.5))).abs() < 0.0001);
            transition.from = value;
            transition.target = from;
            transition.started = halfway;
            assert_eq!(transition.at(halfway), value);
            assert_eq!(transition.at(halfway + duration), from);
        }
        assert_eq!(FAST, Duration::from_millis(150));
        assert_eq!(SIDEBAR, Duration::from_millis(340));
    }

    #[test]
    fn sidebar_label_uses_css_ease_not_the_panel_curve() {
        assert_eq!(SLOW, Duration::from_millis(220));
        assert_eq!(ease(0.), 0.);
        assert_eq!(ease(1.), 1.);
        assert!((ease(0.5) - 0.8024).abs() < 0.001);
        assert!(ease(0.5) < ease_out(0.5));
    }

    #[test]
    fn web_exit_curve_has_exact_endpoints_and_accelerates() {
        assert_eq!(ease_in(0.), 0.);
        assert_eq!(ease_in(1.), 1.);
        assert!((ease_in(0.5) - 0.3248).abs() < 0.001);
        assert!(ease_in(0.25) < ease_in(0.5));
    }

    #[test]
    fn slide_reverses_without_jumping_and_reduced_motion_finishes_immediately() {
        let mut slide = Slide::new(false);
        let start = slide.started;
        assert_eq!(slide.update(true, true, start), 0.);
        let middle = start + FAST / 2;
        let before = slide.at(middle);
        assert!(before > 0.9 && before < 1.);
        assert_eq!(slide.update(false, true, middle), before);
        assert_eq!(slide.at(middle + FAST), 0.);
        assert_eq!(slide.update(true, false, middle + FAST), 1.);
        assert_eq!(slide.update(false, false, middle + FAST), 0.);
    }

    #[test]
    fn right_panel_opens_and_closes_in_340ms_or_immediately_without_motion() {
        assert_eq!(SIDEBAR, Duration::from_millis(340));
        for open in [true, false] {
            let mut slide = Slide::with_duration(!open, SIDEBAR);
            let start = slide.started;
            let from = slide.update(open, true, start);
            let target = if open { 1. } else { 0. };
            assert_eq!(
                slide.at(start + SIDEBAR / 2),
                from + (target - from) * ease_out(0.5)
            );
            assert_ne!(slide.at(start + Duration::from_millis(330)), target);
            assert_eq!(slide.at(start + SIDEBAR), target);
            assert_eq!(slide.update(!open, false, start + SIDEBAR), from);
        }
    }

    #[test]
    fn main_panels_slide_in_340ms_and_jump_without_motion() {
        let mut panel = Transition::new(0., SIDEBAR).with_easing(ease_out);
        let start = panel.started;
        assert_eq!(panel.update(1., true, start), 0.);
        assert_eq!(panel.at(start + SIDEBAR / 2), ease_out(0.5));
        assert_eq!(panel.update(0., true, start + SIDEBAR), 1.);
        assert_eq!(panel.at(start + SIDEBAR * 2), 0.);
        assert_eq!(panel.update(1., false, start + SIDEBAR * 2), 1.);
        assert_eq!(panel.update(0., false, start + SIDEBAR * 2), 0.);
    }

    #[test]
    fn sidebar_collapse_takes_the_shell_duration() {
        let mut slide = Slide::with_duration(true, SIDEBAR);
        let start = slide.started;
        assert_eq!(slide.update(false, true, start), 1.);
        let partway = slide.at(start + FAST);
        assert!(partway > 0. && partway < 0.5);
        assert_eq!(slide.at(start + SIDEBAR), 0.);
    }
}

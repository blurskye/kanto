//! Floating menus, drawn the way the web app's dropdowns are: over the content,
//! beside their trigger, at their own width. A menu takes no room in the layout,
//! so opening it never moves the composer or the transcript.

use crate::single_line::SingleLine;
use crate::theme::{px, Theme, MENU_RADIUS, ROW, TEXT_BASE, TEXT_SMALL};
use gpui::{
    anchored, canvas, deferred, div, hsla, point, prelude::*, AnchoredPositionMode, Animation,
    AnimationExt, AnyElement, App, Bounds, BoxShadow, Corner, Div, IntoElement, MouseButton,
    MouseDownEvent, Pixels, SharedString, Window,
};
use std::{cell::Cell, rc::Rc};

/// Where a menu opens from its trigger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    /// Above the trigger, lined up with its start edge or, when `end`, its end edge.
    Above { end: bool },
    /// Below the trigger, lined up with its start edge or, when `end`, its end edge.
    Below { end: bool },
    /// Left of the trigger, with the menu's bottom edge level with the trigger's.
    /// A cascading submenu opens this way from its category row.
    Left,
}

/// Larger than any window, so the backdrop catches every press outside the menu.
const BACKDROP: f32 = 16_384.;

/// Stacking order of a menu's backdrop and the menu over it.
const BACKDROP_LAYER: usize = 1;
const MENU_LAYER: usize = 2;

/// Draws `trigger`. While `menu` is `Some`, the menu is drawn over the content
/// beside the trigger, above a backdrop. A press on the backdrop calls
/// `dismiss`, including a press on the trigger, which is how the web closes it.
pub fn floating(
    trigger: impl IntoElement,
    menu: Option<AnyElement>,
    placement: Placement,
    gap: Pixels,
    dismiss: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let root = div().relative().child(trigger);
    match menu {
        None => root.into_any_element(),
        Some(menu) => root
            .child(
                anchor(placement)
                    .child(backdrop(dismiss))
                    .child(deferred(placed(placement, gap, menu)).priority(MENU_LAYER)),
            )
            .into_any_element(),
    }
}

/// A row that opens a submenu while it is hovered or clicked. The open menu
/// already has the backdrop. The submenu is not deferred: GPUI cannot nest a
/// deferred layer inside another one, and the menu's own layer already paints
/// above the rows it sits beside.
pub fn beside(
    trigger: impl IntoElement,
    submenu: Option<AnyElement>,
    placement: Placement,
    gap: Pixels,
) -> AnyElement {
    let root = div().relative().child(trigger);
    match submenu {
        None => root.into_any_element(),
        Some(menu) => root
            .child(anchor(placement).child(placed(placement, gap, menu)))
            .into_any_element(),
    }
}

/// A zero-size point on the trigger's edge that the menu is anchored to. It sits
/// in the trigger's own box, so the trigger's size never changes.
fn anchor(placement: Placement) -> Div {
    let anchor = div().absolute().w_0().h_0();
    match placement {
        Placement::Above { end } => {
            let anchor = anchor.top_0();
            if end {
                anchor.right_0()
            } else {
                anchor.left_0()
            }
        }
        Placement::Below { end } => {
            let anchor = anchor.bottom_0();
            if end {
                anchor.right_0()
            } else {
                anchor.left_0()
            }
        }
        Placement::Left => anchor.bottom_0().left_0(),
    }
}

/// The menu itself, placed at the anchor with the web's gap. Corners follow the
/// side the menu opens to, so its near edge touches the gap.
fn placed(placement: Placement, gap: Pixels, menu: AnyElement) -> impl IntoElement {
    let (corner, offset) = match placement {
        Placement::Above { end: false } => (Corner::BottomLeft, point(px(0.), -gap)),
        Placement::Above { end: true } => (Corner::BottomRight, point(px(0.), -gap)),
        Placement::Below { end: false } => (Corner::TopLeft, point(px(0.), gap)),
        Placement::Below { end: true } => (Corner::TopRight, point(px(0.), gap)),
        Placement::Left => (Corner::BottomRight, point(-gap, px(0.))),
    };
    let surface = div().relative().child(menu);
    let menu = if crate::settings::prefs::reduces_motion() {
        surface.into_any_element()
    } else {
        let distance = if matches!(placement, Placement::Below { .. }) {
            -2.
        } else {
            2.
        };
        surface
            .with_animation(
                "dropdown-enter",
                Animation::new(crate::motion::FAST).with_easing(crate::motion::ease_out),
                move |surface, progress| {
                    surface
                        .top(px(distance * (1. - progress)))
                        .opacity(progress)
                },
            )
            .into_any_element()
    };
    anchored().anchor(corner).offset(offset).child(menu)
}

/// The window-sized layer under a menu. It is transparent and blocks the press
/// from reaching whatever is underneath.
fn backdrop(
    dismiss: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    deferred(
        anchored()
            .position_mode(AnchoredPositionMode::Window)
            .position(point(px(0.), px(0.)))
            .child(
                div()
                    .w(px(BACKDROP))
                    .h(px(BACKDROP))
                    .occlude()
                    .on_mouse_down(MouseButton::Left, dismiss),
            ),
    )
    .priority(BACKDROP_LAYER)
}

/// Records where an element was painted, in window pixels. A trigger uses it to
/// decide whether its menu fits below it or has to open above.
pub fn measure(cell: Rc<Cell<Option<Bounds<Pixels>>>>) -> impl IntoElement {
    div()
        .absolute()
        .top_0()
        .left_0()
        .w_full()
        .h_full()
        .child(canvas(
            |_, _, _| {},
            move |bounds, _, _, _| cell.set(Some(bounds)),
        ))
}

/// The surface every menu, popover and picker sits on: an opaque panel with a hairline, the
/// menu radius and a soft two-layer shadow, 4px inside.
pub fn surface(theme: Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .p(px(4.))
        .rounded(px(MENU_RADIUS))
        .border_1()
        .border_color(theme.line_strong)
        .bg(theme.panel)
        .text_color(theme.text)
        .text_size(px(TEXT_BASE))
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
        .occlude()
}

/// One 28px menu row: icon, label, then a check or value at the right. It lights on hover.
pub fn row(id: impl Into<gpui::ElementId>, theme: Theme) -> crate::motion::Feedback {
    crate::motion::feedback(
        div().id(id),
        gpui::transparent_black(),
        theme.hover,
        theme.hover,
        theme.motion,
    )
    .foreground(theme.text, theme.text, theme.text)
    .debug_selector(|| "menu-row".into())
    .flex_none()
    .w_full()
    .h(px(ROW))
    .flex()
    .flex_row()
    .items_center()
    .gap(px(8.))
    .px(px(8.))
    .rounded(px(4.))
    .text_color(theme.text)
    .text_size(px(TEXT_BASE))
    .whitespace_nowrap()
    .cursor_pointer()
    .focus_hover()
}

/// A row that shows something without acting on it: the menu row's size and spacing, no hover.
pub fn item(theme: Theme) -> Div {
    div()
        .flex_none()
        .w_full()
        .h(px(ROW))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .px(px(8.))
        .text_color(theme.text)
        .text_size(px(TEXT_BASE))
        .whitespace_nowrap()
}

/// A small mono caps label over a group of rows.
pub fn section(title: &str, theme: Theme) -> impl IntoElement {
    div()
        .flex_none()
        .pt(px(8.))
        .px(px(8.))
        .pb(px(4.))
        .font_family(theme.mono)
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_size(px(10.))
        .line_height(px(16.))
        .text_color(theme.muted)
        .child(title.to_uppercase())
}

/// A row's leading 14px icon, in the muted colour.
pub fn row_icon(path: &'static str, theme: Theme) -> impl IntoElement {
    div()
        .flex_none()
        .child(crate::icons::icon(path, px(14.), theme.muted))
}

/// The check at the right of the chosen row.
pub fn row_check(theme: Theme) -> impl IntoElement {
    div()
        .flex_none()
        .ml_auto()
        .child(crate::icons::icon(crate::icons::CHECK, px(14.), theme.text))
}

/// The name and a quieter hint on one line. The hint gives way first.
pub fn label(name: impl Into<SharedString>, hint: Option<SharedString>, theme: Theme) -> Div {
    let label = div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .flex()
        .flex_row()
        .items_baseline()
        .gap(px(8.))
        .child(
            div()
                .flex_none()
                .max_w_full()
                .single_line()
                .child(name.into()),
        );
    match hint {
        None => label,
        Some(hint) => label.child(
            div()
                .flex_1()
                .min_w_0()
                .single_line()
                .text_size(px(TEXT_SMALL))
                .text_color(theme.muted)
                .child(hint),
        ),
    }
}

/// A hairline between groups of rows, edge to edge across the surface.
pub fn separator(theme: Theme) -> impl IntoElement {
    div()
        .flex_none()
        .h(px(1.))
        .my(px(4.))
        .mx(px(-4.))
        .bg(theme.line)
}

/// The search field at the top of a menu: a row-high strip with a hairline under it.
pub fn search(field: impl IntoElement, theme: Theme) -> impl IntoElement {
    div()
        .flex_none()
        .h(px(ROW))
        .mt(px(-4.))
        .mx(px(-4.))
        .mb(px(4.))
        .px(px(12.))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .border_b_1()
        .border_color(theme.line)
        .text_color(theme.muted)
        .child(crate::icons::icon(
            crate::icons::SEARCH,
            px(14.),
            theme.muted,
        ))
        .child(div().flex_1().min_w_0().text_color(theme.text).child(field))
}

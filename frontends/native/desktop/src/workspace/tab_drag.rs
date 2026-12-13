//! OWNER DESIGN CHANGE: a main tab dragged with the pointer (the mock's `drag-sort.ts`, its
//! DesktopApp `pressTab`), in place of GPUI's floating drag preview: press a tab and move 4px and
//! it lifts (the selected tab's surface, a shadow, 3% larger) and follows the pointer along the
//! row while the tabs it passes slide aside. Release settles it into its slot, then `move_tab`
//! runs. Pinned tabs stay among the pinned and the rest after them; the close button never starts
//! a drag; Esc, a lost pointer or a lost window springs it back; near the row's ends it scrolls.
use super::{tab_ink, Workspace, TAB_RADIUS};
use crate::drag_sort::{self, edge_speed, Axis, Press, Slide, Sort, Step};
use crate::settings::prefs;
use crate::theme::{px, Theme};
use gpui::{
    div, prelude::*, AnyElement, Bounds, Context, DispatchPhase, EntityId, MouseButton,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, Subscription, Window,
};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

/// A tab lifts after this much movement (CSS pixels), in any direction.
const SLOP: f32 = 4.;
const LIFTED: f32 = 1.03;

pub(super) struct TabDrag {
    index: usize,
    press: Press,
    /// The row's scroll at the press.
    scroll: f32,
    lifted: Option<Box<TabLift>>,
    _activation: Subscription,
}

struct TabLift {
    keys: Vec<EntityId>,
    sort: Sort,
    view: Bounds<Pixels>,
    pointer: Point<Pixels>,
    rows: HashMap<EntityId, Slide>,
    settle: Option<Slide>,
    lift: Slide,
    /// Released: the move to make, or none.
    ending: Option<Option<(usize, usize)>>,
    edge: Option<Instant>,
    frame: Instant,
    _escape: Option<Subscription>,
}

/// How a tab sits while a drag is under way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum TabSlot {
    Rest,
    Moved(f32),
    /// The lifted tab: `shift` along the row, `lift` 0 to 1.
    Lifted {
        shift: f32,
        lift: f32,
    },
}

fn motion() -> bool {
    !prefs::reduces_motion()
}

impl Workspace {
    fn tab_drag_scroll(&self) -> f32 {
        -f32::from(self.tab_scroll.offset().x)
    }

    pub(super) fn tab_lifted(&self) -> bool {
        self.tab_drag
            .as_ref()
            .is_some_and(|drag| drag.lifted.is_some())
    }

    /// A press on a tab: it lifts once the pointer moves far enough.
    pub(super) fn press_tab(
        &mut self,
        index: usize,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tab_swallow = false;
        if self.tab_drag.is_some() || index >= self.tabs.len() {
            return;
        }
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.cancel_tab_drag(cx);
            }
        });
        self.tab_drag = Some(TabDrag {
            index,
            press: Press {
                at,
                axis: Axis::X,
                slop: SLOP * prefs::scale_factor(),
                strict: false,
            },
            scroll: self.tab_drag_scroll(),
            lifted: None,
            _activation: activation,
        });
        // The window's pointer listeners are drawn with the next frame.
        cx.notify();
    }

    fn tab_drag_pointer(&mut self, at: Point<Pixels>, held: bool, cx: &mut Context<Self>) {
        let Some(drag) = self.tab_drag.as_mut() else {
            return;
        };
        if let Some(lifted) = drag.lifted.as_mut() {
            if lifted.ending.is_some() {
                return;
            }
            if !held {
                self.end_tab_drag(false, cx);
                return;
            }
            lifted.pointer = at;
            self.tab_drag_update();
            cx.notify();
            return;
        }
        if !held {
            self.tab_drag = None;
            return;
        }
        match drag.press.step(at) {
            Step::Wait => {}
            Step::Abandon => self.tab_drag = None,
            Step::Lift => self.lift_tab(at, cx),
        }
    }

    fn tab_drag_release(&mut self, cx: &mut Context<Self>) {
        if self.tab_lifted() {
            self.end_tab_drag(true, cx);
        } else {
            self.tab_drag = None;
        }
    }

    fn lift_tab(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = self.tab_drag.as_ref() else {
            return;
        };
        let from = drag.index;
        let keys: Vec<_> = self.tabs.iter().map(|tab| tab.key()).collect();
        let scroll = self.tab_drag_scroll();
        let drawn: Option<Vec<_>> = {
            let bounds = self.tab_bounds.borrow();
            keys.iter().map(|key| bounds.get(key).copied()).collect()
        };
        let pinned = self.pinned_count();
        let range = if from < pinned {
            (0, pinned - 1)
        } else {
            (pinned, keys.len() - 1)
        };
        let sort = drawn.and_then(|drawn| {
            Sort::new(
                drawn
                    .iter()
                    .map(|tab| f32::from(tab.left()) + scroll)
                    .collect(),
                drawn.iter().map(|tab| f32::from(tab.size.width)).collect(),
                from,
                range,
                f32::from(drag.press.at.x) + drag.scroll,
                false,
            )
        });
        let Some(sort) = sort else {
            self.tab_drag = None;
            return;
        };
        let entity = cx.entity().downgrade();
        let escape = cx.intercept_keystrokes(move |event, _, cx| {
            if event.keystroke.key == "escape" {
                if let Some(workspace) = entity.upgrade() {
                    workspace.update(cx, |this, cx| this.cancel_tab_drag(cx));
                    cx.stop_propagation();
                }
            }
        });
        let now = Instant::now();
        let mut lift = Slide::at(0.);
        lift.go(1., drag_sort::LIFT, now, motion());
        let view = self.tab_scroll.bounds();
        if let Some(drag) = self.tab_drag.as_mut() {
            drag.lifted = Some(Box::new(TabLift {
                keys,
                sort,
                view,
                pointer: at,
                rows: HashMap::new(),
                settle: None,
                lift,
                ending: None,
                edge: None,
                frame: now,
                _escape: Some(escape),
            }));
        }
        self.tab_drag_update();
        cx.notify();
    }

    fn tab_drag_update(&mut self) {
        let scroll = self.tab_drag_scroll();
        let Some(lifted) = self
            .tab_drag
            .as_mut()
            .and_then(|drag| drag.lifted.as_deref_mut())
        else {
            return;
        };
        if lifted.ending.is_some() {
            return;
        }
        let view = lifted.view;
        let changed = lifted.sort.update(
            f32::from(lifted.pointer.x) + scroll,
            (
                f32::from(view.left()) + scroll,
                f32::from(view.right()) + scroll,
            ),
            false,
        );
        if changed {
            let now = Instant::now();
            let motion = motion();
            for (at, key) in lifted.keys.iter().enumerate() {
                if at != lifted.sort.from {
                    lifted.rows.entry(*key).or_insert_with(|| Slide::at(0.)).go(
                        lifted.sort.offset(at),
                        drag_sort::SLIDE,
                        now,
                        motion,
                    );
                }
            }
        }
    }

    pub(super) fn cancel_tab_drag(&mut self, cx: &mut Context<Self>) {
        if self.tab_lifted() {
            self.end_tab_drag(false, cx);
        } else {
            self.tab_drag = None;
        }
    }

    fn end_tab_drag(&mut self, drop: bool, cx: &mut Context<Self>) {
        let Some(lifted) = self
            .tab_drag
            .as_mut()
            .and_then(|drag| drag.lifted.as_deref_mut())
        else {
            return;
        };
        if lifted.ending.is_some() {
            return;
        }
        let now = Instant::now();
        let motion = motion();
        if !drop {
            lifted.sort.spring_back();
            for slide in lifted.rows.values_mut() {
                slide.go(0., drag_sort::SLIDE, now, motion);
            }
        }
        let mut settle = Slide::at(lifted.sort.delta);
        settle.go(lifted.sort.settled(), drag_sort::SETTLE, now, motion);
        lifted.settle = Some(settle);
        lifted.lift.go(0., drag_sort::SETTLE, now, motion);
        let (from, to) = (lifted.sort.from, lifted.sort.to);
        lifted.ending = Some((drop && from != to).then_some((from, to)));
        lifted._escape = None;
        self.tab_swallow = true;
        let wait = if motion {
            drag_sort::SETTLE + Duration::from_millis(16)
        } else {
            Duration::ZERO
        };
        self._tab_drag_end = Some(cx.spawn(async move |this, cx| {
            if !wait.is_zero() {
                cx.background_executor().timer(wait).await;
            }
            let _ = this.update(cx, |this, cx| this.finish_tab_drag(cx));
        }));
        cx.notify();
    }

    /// The settle is over: the tab takes its new place, and every tab is drawn at rest in the
    /// same frame.
    fn finish_tab_drag(&mut self, cx: &mut Context<Self>) {
        self._tab_drag_end = None;
        let Some(drag) = self.tab_drag.take() else {
            return;
        };
        let moved = drag.lifted.and_then(|lifted| {
            let (from, to) = lifted.ending.flatten()?;
            // Only if the strip is still the one the drag measured.
            let keys: Vec<_> = self.tabs.iter().map(|tab| tab.key()).collect();
            (keys == lifted.keys).then_some((from, to))
        });
        if let Some((from, to)) = moved {
            self.move_tab(from, to, cx);
        }
        cx.notify();
    }

    /// Each frame of a drag: edge scrolling, and the glides.
    pub(super) fn tab_drag_frame(&mut self, window: &mut Window) {
        let scale = prefs::scale_factor();
        let now = Instant::now();
        let mut scroll_by = 0.;
        {
            let Some(lifted) = self
                .tab_drag
                .as_mut()
                .and_then(|drag| drag.lifted.as_deref_mut())
            else {
                return;
            };
            lifted.frame = now;
            // A tab opened or closed under the drag (a shortcut): the drag is over.
            if !lifted
                .keys
                .iter()
                .copied()
                .eq(self.tabs.iter().map(|tab| tab.key()))
            {
                self.tab_drag = None;
                self._tab_drag_end = None;
                return;
            }
            if lifted.ending.is_none() {
                let view = lifted.view;
                let speed = edge_speed(
                    f32::from(lifted.pointer.x),
                    f32::from(lifted.pointer.y),
                    f32::from(view.left()),
                    f32::from(view.size.width),
                    (f32::from(view.top()), f32::from(view.bottom())),
                    scale,
                );
                if speed != 0. {
                    if let Some(last) = lifted.edge {
                        scroll_by = speed * now.duration_since(last).as_secs_f32().min(0.05);
                    }
                    lifted.edge = Some(now);
                    window.request_animation_frame();
                } else {
                    lifted.edge = None;
                }
            }
        }
        if scroll_by != 0. {
            let mut offset = self.tab_scroll.offset();
            let max = f32::from(self.tab_scroll.max_offset().width);
            offset.x = gpui::px((f32::from(offset.x) - scroll_by).clamp(-max, 0.));
            self.tab_scroll.set_offset(offset);
        }
        self.tab_drag_update();
        let Some(lifted) = self
            .tab_drag
            .as_ref()
            .and_then(|drag| drag.lifted.as_deref())
        else {
            return;
        };
        if lifted.lift.moving(now)
            || lifted.settle.is_some_and(|settle| settle.moving(now))
            || lifted.rows.values().any(|slide| slide.moving(now))
        {
            window.request_animation_frame();
        }
    }

    pub(super) fn tab_slot(&self, index: usize) -> TabSlot {
        let Some(drag) = self.tab_drag.as_ref() else {
            return TabSlot::Rest;
        };
        let Some(lifted) = drag.lifted.as_deref() else {
            return TabSlot::Rest;
        };
        if index == drag.index {
            let now = lifted.frame;
            return TabSlot::Lifted {
                shift: lifted
                    .settle
                    .map_or(lifted.sort.delta, |settle| settle.value(now)),
                lift: lifted.lift.value(now),
            };
        }
        let Some(key) = self.tabs.get(index).map(|tab| tab.key()) else {
            return TabSlot::Rest;
        };
        match lifted.rows.get(&key).map(|slide| slide.value(lifted.frame)) {
            Some(offset) if offset != 0. => TabSlot::Moved(offset),
            _ => TabSlot::Rest,
        }
    }

    /// Where the lifted tab lands and where each tab is stepping to.
    #[cfg(test)]
    pub(super) fn tab_drag_targets(&self) -> Option<(usize, Vec<f32>)> {
        let lifted = self.tab_drag.as_ref()?.lifted.as_deref()?;
        let steps = lifted
            .keys
            .iter()
            .map(|key| lifted.rows.get(key).map_or(0., |slide| slide.target()))
            .collect();
        Some((lifted.sort.to, steps))
    }

    /// The held pointer's listeners, wherever it goes in the window, while a tab is pressed.
    pub(super) fn tab_drag_listeners(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.tab_drag.as_ref()?;
        let lifted = self.tab_lifted();
        let entity = cx.entity().downgrade();
        Some(
            gpui::canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    if lifted {
                        window.set_window_cursor_style(gpui::CursorStyle::ClosedHand);
                    }
                    let moved = entity.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture {
                            let held = event.pressed_button == Some(MouseButton::Left);
                            let _ = moved.update(cx, |this, cx| {
                                this.tab_drag_pointer(event.position, held, cx)
                            });
                        }
                    });
                    let up = entity.clone();
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                            let _ = up.update(cx, |this, cx| this.tab_drag_release(cx));
                        }
                    });
                },
            )
            .absolute()
            .inset_0()
            .into_any_element(),
        )
    }
}

/// The lifted tab's surface, behind its content: the selected tab's card with a soft shadow,
/// `lift` of the way to 3% larger than the tab (`size`).
pub(super) fn lifted_card(size: gpui::Size<Pixels>, lift: f32, theme: Theme) -> AnyElement {
    let ink = tab_ink(theme);
    let grow = (LIFTED - 1.) * lift / 2.;
    let (dx, dy) = (f32::from(size.width) * grow, f32::from(size.height) * grow);
    let dark = theme.bg.l < 0.5;
    let shadow = gpui::BoxShadow {
        color: gpui::hsla(0., 0., 0., if dark { 0.3 } else { 0.14 } * lift),
        offset: gpui::point(px(0.), px(2.)),
        blur_radius: px(8.),
        spread_radius: px(0.),
    };
    div()
        .absolute()
        .left(gpui::px(-dx))
        .right(gpui::px(-dx))
        .top(gpui::px(-dy))
        .bottom(gpui::px(-dy))
        .rounded(px(TAB_RADIUS))
        .bg(ink.fill)
        .shadow(vec![ink.shadow, shadow])
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(TAB_RADIUS))
                .border_1()
                .border_color(ink.ring),
        )
        .into_any_element()
}

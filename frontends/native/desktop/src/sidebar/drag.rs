//! OWNER DESIGN CHANGE: a chat row dragged with the pointer (the mock's `drag-sort.ts`, the web
//! app's `reorder.rs` and `organize.rs`). Press a row and move 6px, mostly along the list, and it
//! lifts: the selected-row card with a soft drop shadow, a little larger, following the pointer
//! inside its list while the rows it passes slide aside by its height. Release settles it into
//! its slot, then the order is written (the row stays where it landed while the write goes
//! out). In Projects a project's chats reorder among themselves, and over another project's
//! heading the heading lights and the drop moves the chat there, first in its list. Esc, a lost
//! pointer or a lost window springs every row back; near the list's ends it scrolls. A click
//! never lifts, and the click that ends a drag opens nothing. Alt+Up/Down still moves a
//! focused chat; bots don't drag.
use super::{
    card_edge, chat_page, chat_range, Place, Sidebar, CHAT_PAGE, PREVIEW, PROJECT_LEAVES, ROW,
    ROW_GAP, TEXT,
};
use crate::drag_sort::{self, edge_speed, Axis, Press, Slide, Sort, Step};
use crate::settings::prefs;
use crate::theme::{px, Theme};
use gpui::{
    div, hsla, point, prelude::*, AnyElement, Bounds, BoxShadow, Context, DispatchPhase,
    MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point, Subscription, Window,
};
use kanto_client::conversations::ConversationConnection;
use kanto_contracts::conversations::browse::{ChatGroup, ChatPage, ChatPlacement};
use kanto_contracts::conversations::sessions::{ChatProjectChange, StoredChatSummary};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

/// A mouse lifts a row after this much movement (CSS pixels), mostly along the list.
const SLOP: f32 = 6.;
/// The lifted row's scale, and over a project heading: smaller, stepped in and down so the lit
/// heading shows above it.
const LIFTED: f32 = 1.02;
const INTO_SCALE: f32 = 0.94;
const INTO_STEP: (f32, f32) = (8., 22.);

/// A pressed chat row and, once it lifts, the drag.
pub(super) struct ChatDrag {
    place: Place,
    chat_id: i64,
    project: Option<i64>,
    press: Press,
    /// The list's scroll at the press.
    scroll: f32,
    /// The pressed row as last drawn.
    row: Rc<Cell<Option<Bounds<Pixels>>>>,
    lifted: Option<Box<Lifted>>,
    _activation: Subscription,
}

struct Lifted {
    /// The list's chats at the lift, in order.
    ids: Vec<i64>,
    sort: Sort,
    /// The row and the list's viewport at the lift (window), and the list's scroll then.
    row: Bounds<Pixels>,
    view: Bounds<Pixels>,
    scroll: f32,
    pointer: Point<Pixels>,
    /// The project heading under the pointer.
    over: Option<i64>,
    /// The other rows stepping aside.
    rows: HashMap<i64, Slide>,
    /// Each heading's ring, 0 to 1.
    rings: HashMap<i64, Slide>,
    /// The lifted row's glide into its slot (or back) once released; until then it is exactly
    /// where the pointer puts it.
    settle: Option<Slide>,
    /// The lift itself (card, shadow, scale), over a heading, and fading into it on the drop.
    lift: Slide,
    into: Slide,
    fade: Slide,
    ending: Option<Ending>,
    /// The last edge-scroll step.
    edge: Option<Instant>,
    /// This frame's time: every row reads its glide at the same moment.
    frame: Instant,
    _escape: Option<Subscription>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Ending {
    /// Esc, a lost pointer, a lost window, or a release in its own slot: nothing is written.
    Cancel,
    Place {
        from: usize,
        to: usize,
    },
    Project(i64),
}

/// How a chat row sits while a drag is under way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Slot {
    Rest,
    /// Stepped aside by this much (window pixels).
    Moved(f32),
    /// The lifted row: its place stays empty, the card is drawn over the list.
    Lifted,
}

/// The lifted card's look, for the row drawn on it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Look {
    pub scale: f32,
}

/// Moves `chat_id` before or after `anchor_id`. False when either is missing.
pub(super) fn move_row(
    chats: &mut Vec<StoredChatSummary>,
    chat_id: i64,
    anchor_id: i64,
    after: bool,
) -> bool {
    if chat_id == anchor_id || !chats.iter().any(|chat| chat.id == anchor_id) {
        return false;
    }
    let Some(from) = chats.iter().position(|chat| chat.id == chat_id) else {
        return false;
    };
    let row = chats.remove(from);
    let anchor = chats
        .iter()
        .position(|chat| chat.id == anchor_id)
        .expect("the anchor is still listed");
    chats.insert(anchor + usize::from(after), row);
    true
}

/// The soft drop under a lifted card (`--lift-shadow`), lighter on the light theme.
fn lift_shadow(theme: Theme, amount: f32) -> Vec<BoxShadow> {
    let dark = theme.bg.l < 0.5;
    let (far, near) = if dark { (0.32, 0.2) } else { (0.12, 0.08) };
    vec![
        BoxShadow {
            color: hsla(0., 0., 0., far * amount),
            offset: point(px(0.), px(8.)),
            blur_radius: px(20.),
            spread_radius: px(0.),
        },
        BoxShadow {
            color: hsla(0., 0., 0., near * amount),
            offset: point(px(0.), px(2.)),
            blur_radius: px(6.),
            spread_radius: px(0.),
        },
    ]
}

fn motion() -> bool {
    !prefs::reduces_motion()
}

impl Sidebar {
    /// The list's scroll (window pixels, growing toward its end).
    fn drag_scroll(&self, place: Place) -> f32 {
        match place {
            Place::Chats => -f32::from(self.chat_list.scroll_px_offset_for_scrollbar().y),
            Place::ProjectPreview => -f32::from(self.chat_scroll.offset().y),
        }
    }

    fn drag_scroll_by(&self, place: Place, by: f32) {
        match place {
            Place::Chats => {
                let now = self.drag_scroll(place);
                let max = f32::from(self.chat_list.max_offset_for_scrollbar().height);
                let to = (now + by).clamp(0., max.max(0.));
                self.chat_list.scroll_by(gpui::px(to - now));
            }
            Place::ProjectPreview => {
                let mut offset = self.chat_scroll.offset();
                let max = f32::from(self.chat_scroll.max_offset().height);
                offset.y = gpui::px((f32::from(offset.y) - by).clamp(-max, 0.));
                self.chat_scroll.set_offset(offset);
            }
        }
    }

    /// The list's viewport (window).
    fn drag_view(&self, place: Place) -> Bounds<Pixels> {
        match place {
            Place::Chats => self.chat_list.viewport_bounds(),
            Place::ProjectPreview => self.chat_scroll.bounds(),
        }
    }

    /// The chats a row moves among, in order: the Chats tab's, or the ones a project shows.
    fn drag_ids(&self, place: Place, project: Option<i64>) -> Vec<i64> {
        match place {
            Place::Chats => self.loose_chats().map(|chat| chat.id).collect(),
            Place::ProjectPreview => {
                let Some(project) = project else {
                    return Vec::new();
                };
                match self
                    .expanded_projects
                    .get(&project)
                    .and_then(|entry| entry.page.as_ref())
                {
                    Some(page) => page.chats.iter().map(|chat| chat.id).collect(),
                    None => self
                        .project_chats
                        .get(&project)
                        .map(|page| {
                            page.chats
                                .iter()
                                .take(PROJECT_LEAVES)
                                .map(|chat| chat.id)
                                .collect()
                        })
                        .unwrap_or_default(),
                }
            }
        }
    }

    pub(crate) fn chat_drag_lifted(&self) -> bool {
        self.chat_drag
            .as_ref()
            .is_some_and(|drag| drag.lifted.is_some())
    }

    /// A press on a chat row: it lifts once the pointer moves far enough.
    pub(super) fn press_chat(
        &mut self,
        place: Place,
        chat_id: i64,
        project: Option<i64>,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.swallow_click = None;
        let folding = project.is_some_and(|project| {
            self.folding.contains_key(&project) || self.extra_folds.contains_key(&project)
        });
        if self.placing
            || self.move_unverified.is_some()
            || folding
            || self.chat_drag.is_some()
            || self.removing.is_some()
        {
            return;
        }
        let activation = cx.observe_window_activation(window, |sidebar, window, cx| {
            if !window.is_window_active() {
                sidebar.cancel_chat_drag(cx);
            }
        });
        self.chat_drag = Some(ChatDrag {
            place,
            chat_id,
            project,
            press: Press {
                at,
                axis: Axis::Y,
                slop: SLOP * prefs::scale_factor(),
                strict: true,
            },
            scroll: self.drag_scroll(place),
            row: Rc::default(),
            lifted: None,
            _activation: activation,
        });
        cx.notify();
    }

    /// The held pointer moved.
    pub(super) fn drag_pointer(&mut self, at: Point<Pixels>, held: bool, cx: &mut Context<Self>) {
        let Some(drag) = self.chat_drag.as_mut() else {
            return;
        };
        if let Some(lifted) = drag.lifted.as_mut() {
            if lifted.ending.is_some() {
                return;
            }
            if !held {
                // The button came up where this window couldn't see it: a lost pointer.
                self.end_chat_drag(false, cx);
                return;
            }
            lifted.pointer = at;
            self.drag_update();
            cx.notify();
            return;
        }
        if !held {
            self.chat_drag = None;
            cx.notify();
            return;
        }
        match drag.press.step(at) {
            Step::Wait => {}
            Step::Abandon => {
                self.chat_drag = None;
                cx.notify();
            }
            Step::Lift => self.lift_chat(at, cx),
        }
    }

    /// The button came up: a lifted row drops, a press that never lifted stays a click.
    pub(super) fn drag_release(&mut self, cx: &mut Context<Self>) {
        match &self.chat_drag {
            Some(drag) if drag.lifted.is_some() => self.end_chat_drag(true, cx),
            Some(_) => {
                self.chat_drag = None;
                cx.notify();
            }
            None => {}
        }
    }

    fn lift_chat(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = self.chat_drag.as_ref() else {
            return;
        };
        // The pressed row is drawn once before it can lift; until then the press waits.
        let Some(row) = drag.row.get() else {
            return;
        };
        let (place, chat_id) = (drag.place, drag.chat_id);
        let ids = self.drag_ids(place, drag.project);
        let scroll = self.drag_scroll(place);
        let scale = prefs::scale_factor();
        let sort = ids.iter().position(|id| *id == chat_id).and_then(|from| {
            let pitch = (ROW + ROW_GAP) * scale;
            Sort::even(
                ids.len(),
                f32::from(row.top()) + scroll - from as f32 * pitch,
                pitch,
                f32::from(row.size.height),
                from,
                f32::from(drag.press.at.y) + drag.scroll,
                // A project's chat may roam the pane to reach another project's heading.
                place == Place::ProjectPreview,
            )
        });
        let Some(sort) = sort else {
            self.chat_drag = None;
            cx.notify();
            return;
        };
        let entity = cx.entity().downgrade();
        let escape = cx.intercept_keystrokes(move |event, _, cx| {
            if event.keystroke.key == "escape" {
                if let Some(sidebar) = entity.upgrade() {
                    sidebar.update(cx, |sidebar, cx| sidebar.cancel_chat_drag(cx));
                    cx.stop_propagation();
                }
            }
        });
        let now = Instant::now();
        let mut lift = Slide::at(0.);
        lift.go(1., drag_sort::LIFT, now, motion());
        let view = self.drag_view(place);
        // The drop targets are recorded afresh for this drag (the headings record while a row is
        // lifted); an earlier drag's would offer that drag's own project, or stale bounds.
        self.drag_headings.borrow_mut().clear();
        if let Some(drag) = self.chat_drag.as_mut() {
            drag.lifted = Some(Box::new(Lifted {
                ids,
                sort,
                row,
                view,
                scroll,
                pointer: at,
                over: None,
                rows: HashMap::new(),
                rings: HashMap::new(),
                settle: None,
                lift,
                into: Slide::at(0.),
                fade: Slide::at(1.),
                ending: None,
                edge: None,
                frame: now,
                _escape: Some(escape),
            }));
        }
        self.drag_update();
        cx.notify();
    }

    /// Places the lifted row under the pointer: the landing slot, the rows stepping aside, the
    /// heading under it. Only offsets change.
    fn drag_update(&mut self) {
        let Some((place, project)) = self
            .chat_drag
            .as_ref()
            .map(|drag| (drag.place, drag.project))
        else {
            return;
        };
        let scroll = self.drag_scroll(place);
        let headings = self.drag_headings.borrow().clone();
        let Some(lifted) = self
            .chat_drag
            .as_mut()
            .and_then(|drag| drag.lifted.as_deref_mut())
        else {
            return;
        };
        if lifted.ending.is_some() {
            return;
        }
        let (x, y) = (f32::from(lifted.pointer.x), f32::from(lifted.pointer.y));
        let view = lifted.view;
        let inside = x >= f32::from(view.left()) && x <= f32::from(view.right());
        let over = (place == Place::ProjectPreview && inside)
            .then(|| {
                headings
                    .iter()
                    .find(|(id, heading)| {
                        Some(**id) != project
                            && y >= f32::from(heading.top())
                            && y <= f32::from(heading.bottom())
                    })
                    .map(|(id, _)| *id)
            })
            .flatten();
        let changed = lifted.sort.update(
            y + scroll,
            (
                f32::from(view.top()) + scroll,
                f32::from(view.bottom()) + scroll,
            ),
            over.is_some(),
        );
        let now = Instant::now();
        let motion = motion();
        if over != lifted.over {
            lifted.over = over;
            lifted.into.go(
                if over.is_some() { 1. } else { 0. },
                drag_sort::INTO,
                now,
                motion,
            );
            for id in headings.keys() {
                let lit = if Some(*id) == over { 1. } else { 0. };
                lifted.rings.entry(*id).or_insert_with(|| Slide::at(0.)).go(
                    lit,
                    drag_sort::RING,
                    now,
                    motion,
                );
            }
        }
        if changed {
            for (at, id) in lifted.ids.iter().enumerate() {
                if at != lifted.sort.from {
                    lifted.rows.entry(*id).or_insert_with(|| Slide::at(0.)).go(
                        lifted.sort.offset(at),
                        drag_sort::SLIDE,
                        now,
                        motion,
                    );
                }
            }
        }
    }

    /// Esc, a lost window, a mode switch: every row springs back.
    pub(super) fn cancel_chat_drag(&mut self, cx: &mut Context<Self>) {
        if self.chat_drag_lifted() {
            self.end_chat_drag(false, cx);
        } else if self.chat_drag.take().is_some() {
            cx.notify();
        }
    }

    /// Release (`drop`) or cancel: the row settles into its slot, or back, or fades into the
    /// project under it; then the order is written.
    fn end_chat_drag(&mut self, drop: bool, cx: &mut Context<Self>) {
        let Some(drag) = self.chat_drag.as_mut() else {
            return;
        };
        let chat_id = drag.chat_id;
        let Some(lifted) = drag.lifted.as_deref_mut() else {
            self.chat_drag = None;
            cx.notify();
            return;
        };
        if lifted.ending.is_some() {
            return;
        }
        let now = Instant::now();
        let motion = motion();
        let target = lifted.over.filter(|_| drop);
        if !drop || target.is_some() {
            lifted.sort.spring_back();
            for slide in lifted.rows.values_mut() {
                slide.go(0., drag_sort::SLIDE, now, motion);
            }
        }
        for ring in lifted.rings.values_mut() {
            ring.go(0., drag_sort::RING, now, motion);
        }
        let (from, to) = (lifted.sort.from, lifted.sort.to);
        let (ending, wait) = match target {
            Some(project) => {
                lifted.fade.go(0., drag_sort::INTO, now, motion);
                (Ending::Project(project), drag_sort::INTO)
            }
            None => {
                let mut settle = Slide::at(lifted.sort.delta);
                settle.go(lifted.sort.settled(), drag_sort::SETTLE, now, motion);
                lifted.settle = Some(settle);
                lifted.lift.go(0., drag_sort::SETTLE, now, motion);
                lifted.into.go(0., drag_sort::SETTLE, now, motion);
                let ending = if drop && to != from {
                    Ending::Place { from, to }
                } else {
                    Ending::Cancel
                };
                (ending, drag_sort::SETTLE)
            }
        };
        lifted.ending = Some(ending);
        lifted._escape = None;
        self.swallow_click = Some(chat_id);
        let wait = if motion {
            wait + Duration::from_millis(16)
        } else {
            Duration::ZERO
        };
        self._drag_end = Some(cx.spawn(async move |this, cx| {
            if !wait.is_zero() {
                cx.background_executor().timer(wait).await;
            }
            let _ = this.update(cx, |sidebar, cx| sidebar.finish_chat_drag(cx));
        }));
        cx.notify();
    }

    /// The settle is over: write what the drag did, and draw every row at rest in the same
    /// frame.
    fn finish_chat_drag(&mut self, cx: &mut Context<Self>) {
        self._drag_end = None;
        let Some(drag) = self.chat_drag.take() else {
            return;
        };
        let Some(lifted) = drag.lifted else {
            return;
        };
        match lifted.ending {
            Some(Ending::Place { from, to }) => {
                if let Some(anchor) = lifted.ids.get(to).copied() {
                    self.drop_chat(
                        drag.chat_id,
                        drag.place,
                        drag.project,
                        anchor,
                        to > from,
                        cx,
                    );
                }
            }
            Some(Ending::Project(project)) => {
                self.move_chat_to_project(drag.chat_id, drag.project, project, cx)
            }
            Some(Ending::Cancel) | None => {}
        }
        if self.load_again && !self.placing {
            self.reload_lists(cx);
        }
        cx.notify();
    }

    /// Each frame of a drag: edge scrolling, a wheel turn under the held row, and the glides.
    pub(super) fn drag_frame(&mut self, window: &mut Window) {
        let Some(place) = self.chat_drag.as_ref().map(|drag| drag.place) else {
            return;
        };
        let scale = prefs::scale_factor();
        let now = Instant::now();
        let mut scroll_by = 0.;
        {
            let Some(lifted) = self
                .chat_drag
                .as_mut()
                .and_then(|drag| drag.lifted.as_deref_mut())
            else {
                return;
            };
            lifted.frame = now;
            if lifted.ending.is_none() {
                let view = lifted.view;
                let speed = edge_speed(
                    f32::from(lifted.pointer.y),
                    f32::from(lifted.pointer.x),
                    f32::from(view.top()),
                    f32::from(view.size.height),
                    (f32::from(view.left()), f32::from(view.right())),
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
            self.drag_scroll_by(place, scroll_by);
        }
        self.drag_update();
        let Some(lifted) = self
            .chat_drag
            .as_ref()
            .and_then(|drag| drag.lifted.as_deref())
        else {
            return;
        };
        let gliding = lifted.lift.moving(now)
            || lifted.into.moving(now)
            || lifted.fade.moving(now)
            || lifted.settle.is_some_and(|settle| settle.moving(now))
            || lifted.rows.values().any(|slide| slide.moving(now))
            || lifted.rings.values().any(|slide| slide.moving(now));
        if gliding {
            window.request_animation_frame();
        }
    }

    pub(super) fn drag_slot(&self, place: Place, chat_id: i64) -> Slot {
        let Some(drag) = self.chat_drag.as_ref().filter(|drag| drag.place == place) else {
            return Slot::Rest;
        };
        let Some(lifted) = drag.lifted.as_deref() else {
            return Slot::Rest;
        };
        if drag.chat_id == chat_id {
            return Slot::Lifted;
        }
        match lifted
            .rows
            .get(&chat_id)
            .map(|slide| slide.value(lifted.frame))
        {
            Some(offset) if offset != 0. => Slot::Moved(offset),
            _ => Slot::Rest,
        }
    }

    /// The look of the row drawn on the lifted card; None for every other row.
    pub(super) fn lifted_look(&self, place: Place, chat_id: i64) -> Option<Look> {
        let drag = self.chat_drag.as_ref()?;
        let lifted = drag.lifted.as_deref()?;
        (drag.place == place && drag.chat_id == chat_id).then(|| Look {
            scale: self.lifted_scale(lifted),
        })
    }

    fn lifted_scale(&self, lifted: &Lifted) -> f32 {
        let lift = lifted.lift.value(lifted.frame);
        let into = lifted.into.value(lifted.frame);
        let up = 1. + (LIFTED - 1.) * lift;
        up + (INTO_SCALE - up) * into
    }

    /// Records the pressed row's bounds, read once at the lift.
    pub(super) fn drag_row_probe(&self, place: Place, chat_id: i64) -> Option<AnyElement> {
        let drag = self
            .chat_drag
            .as_ref()
            .filter(|drag| drag.place == place && drag.chat_id == chat_id)?;
        let row = drag.row.clone();
        Some(
            gpui::canvas(move |bounds, _, _| row.set(Some(bounds)), |_, _, _, _| {})
                .absolute()
                .inset_0()
                .into_any_element(),
        )
    }

    /// Records a project heading's bounds while a project's chat is lifted: the drop targets.
    pub(super) fn drag_heading_probe(&self, project: i64) -> Option<AnyElement> {
        self.chat_drag
            .as_ref()
            .filter(|drag| {
                // Only while the row is lifted: a mere press doesn't record bounds every frame.
                drag.lifted.is_some()
                    && drag.place == Place::ProjectPreview
                    && drag.project != Some(project)
            })?;
        let headings = self.drag_headings.clone();
        Some(
            gpui::canvas(
                move |bounds, _, _| {
                    headings.borrow_mut().insert(project, bounds);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0()
            .into_any_element(),
        )
    }

    /// How lit a project heading is as a drop target, 0 to 1.
    pub(super) fn drag_ring(&self, project: i64) -> f32 {
        self.chat_drag
            .as_ref()
            .and_then(|drag| drag.lifted.as_deref())
            .and_then(|lifted| {
                lifted
                    .rings
                    .get(&project)
                    .map(|ring| ring.value(lifted.frame))
            })
            .unwrap_or(0.)
    }

    /// The lifted card, over the list `place` shows: the row as the selected card with a soft
    /// drop shadow, scaled, where the pointer has it.
    pub(super) fn drag_overlay(
        &self,
        place: Place,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let drag = self.chat_drag.as_ref().filter(|drag| drag.place == place)?;
        let lifted = drag.lifted.as_deref()?;
        let chat = self
            .listed_chats()
            .find(|chat| chat.id == drag.chat_id)?
            .clone();
        let now = lifted.frame;
        let scale = prefs::scale_factor();
        let shift = lifted
            .settle
            .map_or(lifted.sort.delta, |settle| settle.value(now));
        let into = lifted.into.value(now);
        let lift = lifted.lift.value(now);
        let size = self.lifted_scale(lifted);
        let (width, height) = (
            f32::from(lifted.row.size.width),
            f32::from(lifted.row.size.height),
        );
        let left = f32::from(lifted.row.left() - lifted.view.left()) + INTO_STEP.0 * scale * into;
        let top = f32::from(lifted.row.top() - lifted.view.top()) + lifted.scroll
            - self.drag_scroll(place)
            + shift
            + INTO_STEP.1 * scale * into;
        let mut shadow = card_edge(theme);
        shadow.extend(lift_shadow(theme, lift));
        let row = self.chat_row(&chat, place, theme, cx);
        Some(
            div()
                .absolute()
                .left(gpui::px(left - width * (size - 1.) / 2.))
                .top(gpui::px(top - height * (size - 1.) / 2.))
                .w(gpui::px(width * size))
                .h(gpui::px(height * size))
                .flex()
                .items_center()
                .rounded(px(8.))
                .bg(theme.row_card)
                .shadow(shadow)
                .opacity(lifted.fade.value(now))
                .debug_selector(|| "sidebar-chat-lifted".into())
                .child(row)
                .into_any_element(),
        )
    }

    /// The held pointer's listeners, wherever it goes in the window, while a row is pressed.
    pub(super) fn drag_listeners(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.chat_drag.as_ref()?;
        let lifted = self.chat_drag_lifted();
        let entity = cx.entity().downgrade();
        Some(
            gpui::canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    // A held row is grabbed, wherever the pointer goes.
                    if lifted {
                        window.set_window_cursor_style(gpui::CursorStyle::ClosedHand);
                    }
                    let moved = entity.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture {
                            let held = event.pressed_button == Some(MouseButton::Left);
                            let _ = moved.update(cx, |sidebar, cx| {
                                sidebar.drag_pointer(event.position, held, cx)
                            });
                        }
                    });
                    let up = entity.clone();
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                            let _ = up.update(cx, |sidebar, cx| sidebar.drag_release(cx));
                        }
                    });
                },
            )
            .absolute()
            .inset_0()
            .into_any_element(),
        )
    }

    /// A dropped chat lands next to `anchor_id`; it stays there while the placement goes out.
    fn drop_chat(
        &mut self,
        chat_id: i64,
        place: Place,
        project_id: Option<i64>,
        anchor_id: i64,
        after: bool,
        cx: &mut Context<Self>,
    ) {
        if self.placing || self.move_unverified.is_some() {
            return;
        }
        let Some(list) = self.placement_list(place, project_id) else {
            return;
        };
        let Some(plan) = drop_plan(&list.page, chat_id, anchor_id, after) else {
            return;
        };
        if plan.revision < self.move_revision {
            self.reload(cx);
            return;
        }
        let old = self.chats.clone();
        if move_row(&mut self.chats.chats, chat_id, anchor_id, after) && place == Place::Chats {
            self.sync_chat_list(&old, cx);
        }
        if let Some(project) = project_id {
            if let Some(page) = self
                .expanded_projects
                .get_mut(&project)
                .and_then(|entry| entry.page.as_mut())
            {
                move_row(&mut page.chats, chat_id, anchor_id, after);
            }
            if let Some(page) = self.project_chats.get_mut(&project) {
                move_row(&mut page.chats, chat_id, anchor_id, after);
            }
        }
        self.send_placement(plan, place, list, cx);
    }

    /// A chat dropped on another project's heading moves there, first in its list (web
    /// organize.rs Target::Project), the same verified way a reorder is: nothing else reads the
    /// lists until the move and its re-read are back, and a re-read that fails leaves the
    /// project's Try again.
    pub(super) fn move_chat_to_project(
        &mut self,
        chat_id: i64,
        from: Option<i64>,
        to: i64,
        cx: &mut Context<Self>,
    ) {
        if self.placing || self.move_unverified.is_some() || from == Some(to) {
            return;
        }
        let Some(mut row) = self.listed_chats().find(|chat| chat.id == chat_id).cloned() else {
            return;
        };
        // It leaves its project and heads the other's at once, while the move goes out.
        row.project_id = Some(to);
        let first = self
            .chats
            .chats
            .iter()
            .find(|chat| chat.project_id == Some(to) && chat.id != chat_id)
            .map(|chat| chat.id);
        if let Some(listed) = self.chats.chats.iter_mut().find(|chat| chat.id == chat_id) {
            listed.project_id = Some(to);
        }
        if let Some(first) = first {
            move_row(&mut self.chats.chats, chat_id, first, false);
        }
        for page in self.project_chats.values_mut().chain(
            self.expanded_projects
                .values_mut()
                .filter_map(|entry| entry.page.as_mut()),
        ) {
            page.chats.retain(|chat| chat.id != chat_id);
        }
        self.project_chats
            .entry(to)
            .or_default()
            .chats
            .insert(0, row.clone());
        let expanded = self
            .expanded_projects
            .get_mut(&to)
            .and_then(|entry| entry.page.as_mut());
        let (limit, count) = match expanded {
            Some(page) => {
                page.chats.insert(0, row);
                (CHAT_PAGE, page.chats.len())
            }
            None => (PREVIEW, usize::from(PREVIEW)),
        };
        self.sync_focus_rows();
        self.placing = true;
        self.stop_reads();
        let connection = self.session.connection.clone();
        let request = crate::net::spawn(cx, async move {
            let moved = connection
                .move_chat(ChatProjectChange {
                    chat_id,
                    project_id: Some(to),
                    expected_project_id: from,
                })
                .await
                .is_ok();
            let mut revision = None;
            if moved {
                // Membership and order are separate writes: the move stands even if the
                // placement is refused.
                if let Ok(page) = chat_page(&connection, ChatGroup::Project(to), None, 2).await {
                    revision = Some(page.revision);
                    if let Some(first) = page.chats.first().filter(|first| first.id != chat_id) {
                        let placed = connection
                            .place_chat(ChatPlacement {
                                chat_id,
                                anchor_id: first.id,
                                after: false,
                                revision: page.revision,
                            })
                            .await;
                        if let Ok(placed) = placed {
                            revision = Some(placed);
                        }
                    }
                }
            }
            let page =
                chat_range(&connection, ChatGroup::Project(to), limit, count, revision).await;
            (moved, revision, page)
        });
        self._place = Some(cx.spawn(async move |this, cx| {
            let (moved, revision, page) = request.await;
            let _ = this.update(cx, |sidebar, cx| {
                sidebar.placing = false;
                sidebar._place = None;
                sidebar.move_revision = page
                    .as_ref()
                    .map_or(revision.unwrap_or(sidebar.move_revision), |page| {
                        page.revision
                    });
                sidebar.finish_move(
                    Place::ProjectPreview,
                    Some(to),
                    limit,
                    chat_id,
                    moved,
                    page,
                    cx,
                );
                sidebar.reload(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }
}

/// The placement a drop next to `anchor_id` asks for, at the list's revision.
pub(super) fn drop_plan(
    page: &ChatPage,
    chat_id: i64,
    anchor_id: i64,
    after: bool,
) -> Option<ChatPlacement> {
    let listed = |id: i64| page.chats.iter().any(|chat| chat.id == id);
    (chat_id != anchor_id && listed(chat_id) && listed(anchor_id)).then_some(ChatPlacement {
        chat_id,
        anchor_id,
        after,
        revision: page.revision,
    })
}

/// The text size on the lifted card.
pub(super) fn lifted_text(look: Option<Look>) -> f32 {
    TEXT * look.map_or(1., |look| look.scale)
}

#[cfg(test)]
mod tests {
    use super::super::{Listing, Mode, SidebarEvent};
    use super::*;
    use crate::live::Live;
    use crate::session::Session;
    use gpui::{Modifiers, TestAppContext, VisualTestContext};
    use kanto_contracts::conversations::sessions::StoredProject;

    fn summary(id: i64, project: Option<i64>) -> StoredChatSummary {
        StoredChatSummary {
            started_by: None,
            running_since: None,
            queued: false,
            unread: 0,
            order: None,
            id,
            title: format!("Chat {id}"),
            updated_at: "2026-12-10T18:00:00Z".into(),
            seen_through: None,
            last_message_id: None,
            project_id: project,
            bot_ids: Vec::new(),
            limited: false,
            resets_at: None,
            stop: None,
        }
    }

    fn project(id: i64) -> StoredProject {
        StoredProject {
            made_by: None,
            id,
            title: format!("Project {id}"),
            location: None,
        }
    }

    /// A sidebar in a window showing `mode` at rest, with `chats` and `projects` listed, and
    /// the chats it opens.
    fn sidebar(
        cx: &mut TestAppContext,
        mode: Mode,
        chats: Vec<StoredChatSummary>,
        projects: Vec<StoredProject>,
    ) -> (
        gpui::Entity<Sidebar>,
        &mut VisualTestContext,
        Rc<RefCell<Vec<i64>>>,
    ) {
        static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
            std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());
        cx.update(|cx| {
            cx.set_global(crate::net::Runtime(RUNTIME.handle().clone()));
            crate::toast::install(cx);
        });
        let session = Session {
            machine: None,
            connection: kanto_client::http::HttpConnection::new("http://127.0.0.1:9", "test")
                .unwrap()
                .into(),
            runtime_id: "test".into(),
        };
        let live = cx.new(|cx| Live::new(session.clone(), || Some(Vec::new()), cx));
        let (sidebar, cx) = cx.add_window_view(|_, cx| {
            let mut sidebar = Sidebar::new(session, live, cx);
            sidebar.mode = mode;
            sidebar.mode_slide =
                crate::motion::Transition::new(mode.index(), Duration::from_millis(340));
            sidebar
        });
        let opened = Rc::new(RefCell::new(Vec::new()));
        let seen = opened.clone();
        cx.update(|_, cx| {
            cx.subscribe(&sidebar, move |_, event: &SidebarEvent, _| {
                if let SidebarEvent::Open(id) = event {
                    seen.borrow_mut().push(*id);
                }
            })
            .detach()
        });
        sidebar.update(cx, |sidebar, cx| {
            sidebar.on_loaded(
                Ok(Listing {
                    projects,
                    chats: ChatPage {
                        chats,
                        revision: 1,
                        ..Default::default()
                    },
                    bots: Vec::new(),
                }),
                cx,
            )
        });
        cx.run_until_parked();
        (sidebar, cx, opened)
    }

    fn held(cx: &mut VisualTestContext, at: Point<Pixels>) {
        cx.simulate_mouse_move(at, MouseButton::Left, Modifiers::default());
    }

    /// The settle (or fade) runs out and the drag is written.
    fn settle(cx: &mut VisualTestContext) {
        cx.executor().advance_clock(Duration::from_millis(400));
        cx.run_until_parked();
    }

    fn down(at: Point<Pixels>, by: f32) -> Point<Pixels> {
        point(at.x, at.y + gpui::px(by))
    }

    fn loose_ids(sidebar: &gpui::Entity<Sidebar>, cx: &mut VisualTestContext) -> Vec<i64> {
        sidebar.read_with(cx, |sidebar, _| {
            sidebar.loose_chats().map(|chat| chat.id).collect()
        })
    }

    #[gpui::test]
    fn a_click_opens_and_a_lift_past_six_pixels_never_does(cx: &mut TestAppContext) {
        let chats = (1..=5).map(|id| summary(id, None)).collect();
        let (sidebar, cx, opened) = sidebar(cx, Mode::Chats, chats, Vec::new());
        let first = cx.debug_bounds("sidebar-chat-chats-1").expect("drawn");
        // A press that moves 3px is still a click.
        cx.simulate_mouse_down(first.center(), MouseButton::Left, Modifiers::default());
        held(cx, down(first.center(), 3.));
        assert!(!sidebar.read_with(cx, |sidebar, _| sidebar.chat_drag_lifted()));
        cx.simulate_mouse_up(
            down(first.center(), 3.),
            MouseButton::Left,
            Modifiers::default(),
        );
        assert_eq!(*opened.borrow(), [1]);
        assert!(sidebar.read_with(cx, |sidebar, _| sidebar.chat_drag.is_none()));

        // 8px down lifts: the row is drawn on the lifted card, its place stays empty.
        let second = cx.debug_bounds("sidebar-chat-chats-2").expect("drawn");
        cx.simulate_mouse_down(second.center(), MouseButton::Left, Modifiers::default());
        held(cx, down(second.center(), 8.));
        assert!(sidebar.read_with(cx, |sidebar, _| sidebar.chat_drag_lifted()));
        let card = cx
            .debug_bounds("sidebar-chat-lifted")
            .expect("the lifted card");
        assert!(card.center().y > second.center().y);
        cx.simulate_mouse_up(
            down(second.center(), 8.),
            MouseButton::Left,
            Modifiers::default(),
        );
        settle(cx);
        // The release opened nothing, and a drop in its own slot wrote nothing.
        assert_eq!(*opened.borrow(), [1]);
        sidebar.read_with(cx, |sidebar, _| {
            assert!(sidebar.chat_drag.is_none());
            assert!(!sidebar.placing);
        });
        assert_eq!(loose_ids(&sidebar, cx), [1, 2, 3, 4, 5]);
        assert!(cx.debug_bounds("sidebar-chat-lifted").is_none());

        // A sideways press never lifts; it stays a click.
        let third = cx.debug_bounds("sidebar-chat-chats-3").expect("drawn");
        cx.simulate_mouse_down(third.center(), MouseButton::Left, Modifiers::default());
        let aside = point(third.center().x + gpui::px(12.), third.center().y);
        held(cx, aside);
        held(cx, down(aside, 20.));
        assert!(!sidebar.read_with(cx, |sidebar, _| sidebar.chat_drag_lifted()));
        cx.simulate_mouse_up(down(aside, 20.), MouseButton::Left, Modifiers::default());
        assert_eq!(loose_ids(&sidebar, cx), [1, 2, 3, 4, 5]);
    }

    #[gpui::test]
    fn a_dropped_chat_lands_where_the_rows_made_room(cx: &mut TestAppContext) {
        let chats = (1..=5).map(|id| summary(id, None)).collect();
        let (sidebar, cx, opened) = sidebar(cx, Mode::Chats, chats, Vec::new());
        let first = cx.debug_bounds("sidebar-chat-chats-1").expect("drawn");
        let second = cx.debug_bounds("sidebar-chat-chats-2").expect("drawn");
        let pitch = f32::from(second.top() - first.top());
        cx.simulate_mouse_down(first.center(), MouseButton::Left, Modifiers::default());
        held(cx, down(first.center(), 8.));
        // Two and a half rows down: rows 2 and 3 step up by a row each, row 4 stays.
        let end = down(first.center(), pitch * 2.5);
        held(cx, end);
        sidebar.read_with(cx, |sidebar, _| {
            let lifted = sidebar.chat_drag.as_ref().unwrap().lifted.as_ref().unwrap();
            assert_eq!(lifted.sort.to, 2);
            assert_eq!(lifted.rows[&2].target(), -pitch);
            assert_eq!(lifted.rows[&3].target(), -pitch);
            assert_eq!(lifted.rows[&4].target(), 0.);
        });
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        settle(cx);
        // It stays where it landed while the placement goes out (after chat 3).
        assert_eq!(loose_ids(&sidebar, cx), [2, 3, 1, 4, 5]);
        assert!(opened.borrow().is_empty());
        let page = ChatPage {
            chats: (1..=5).map(|id| summary(id, None)).collect(),
            revision: 4,
            ..Default::default()
        };
        assert_eq!(
            drop_plan(&page, 1, 3, true),
            Some(ChatPlacement {
                chat_id: 1,
                anchor_id: 3,
                after: true,
                revision: 4
            })
        );
        assert_eq!(drop_plan(&page, 1, 1, true), None);
        assert_eq!(drop_plan(&page, 1, 9, false), None);
    }

    #[gpui::test]
    fn escape_springs_every_row_back(cx: &mut TestAppContext) {
        let chats = (1..=5).map(|id| summary(id, None)).collect();
        let (sidebar, cx, opened) = sidebar(cx, Mode::Chats, chats, Vec::new());
        let first = cx.debug_bounds("sidebar-chat-chats-1").expect("drawn");
        cx.simulate_mouse_down(first.center(), MouseButton::Left, Modifiers::default());
        held(cx, down(first.center(), 8.));
        held(cx, down(first.center(), 90.));
        sidebar.read_with(cx, |sidebar, _| {
            let lifted = sidebar.chat_drag.as_ref().unwrap().lifted.as_ref().unwrap();
            assert!(lifted.sort.to > 0);
        });
        cx.simulate_keystrokes("escape");
        // Springing back (with motion) or already back (reduced motion).
        sidebar.read_with(cx, |sidebar, _| {
            if let Some(drag) = sidebar.chat_drag.as_ref() {
                let lifted = drag.lifted.as_ref().unwrap();
                assert_eq!(lifted.ending, Some(Ending::Cancel));
                assert!(lifted.rows.values().all(|row| row.target() == 0.));
                assert_eq!(lifted.settle.unwrap().target(), 0.);
            }
        });
        // Letting go after Esc drops nothing.
        cx.simulate_mouse_up(
            down(first.center(), 90.),
            MouseButton::Left,
            Modifiers::default(),
        );
        settle(cx);
        sidebar.read_with(cx, |sidebar, _| {
            assert!(sidebar.chat_drag.is_none());
            assert!(!sidebar.placing);
        });
        assert_eq!(loose_ids(&sidebar, cx), [1, 2, 3, 4, 5]);
        assert!(opened.borrow().is_empty());
    }

    #[gpui::test]
    fn a_chat_dropped_on_another_projects_heading_heads_its_list(cx: &mut TestAppContext) {
        let chats = vec![
            summary(10, Some(1)),
            summary(11, Some(1)),
            summary(20, Some(2)),
        ];
        let (sidebar, cx, opened) =
            sidebar(cx, Mode::Projects, chats, vec![project(1), project(2)]);
        let row = cx.debug_bounds("sidebar-chat-preview-10").expect("drawn");
        cx.simulate_mouse_down(row.center(), MouseButton::Left, Modifiers::default());
        held(cx, down(row.center(), 8.));
        // The other project's heading is a drop target; the chat's own is not.
        let heading = sidebar.read_with(cx, |sidebar, _| {
            let headings = sidebar.drag_headings.borrow();
            assert!(!headings.contains_key(&1));
            headings[&2]
        });
        held(cx, heading.center());
        sidebar.read_with(cx, |sidebar, _| {
            let lifted = sidebar.chat_drag.as_ref().unwrap().lifted.as_ref().unwrap();
            assert_eq!(lifted.over, Some(2));
            assert_eq!(lifted.rings[&2].target(), 1.);
            assert_eq!(lifted.into.target(), 1.);
            // Over a heading it lands nowhere in its own list.
            assert_eq!(lifted.sort.to, lifted.sort.from);
        });
        cx.simulate_mouse_up(heading.center(), MouseButton::Left, Modifiers::default());
        settle(cx);
        sidebar.read_with(cx, |sidebar, _| {
            assert!(sidebar.chat_drag.is_none());
            let ids = |project: i64| -> Vec<i64> {
                sidebar.project_chats[&project]
                    .chats
                    .iter()
                    .map(|chat| chat.id)
                    .collect()
            };
            assert_eq!(ids(1), [11]);
            assert_eq!(ids(2), [10, 20]);
            let moved = sidebar
                .chats
                .chats
                .iter()
                .find(|chat| chat.id == 10)
                .unwrap();
            assert_eq!(moved.project_id, Some(2));
        });
        assert!(opened.borrow().is_empty());
    }

    #[gpui::test]
    fn a_project_chat_reorders_within_its_project(cx: &mut TestAppContext) {
        let chats = vec![
            summary(10, Some(1)),
            summary(11, Some(1)),
            summary(12, Some(1)),
            summary(20, Some(2)),
        ];
        let (sidebar, cx, _) = sidebar(cx, Mode::Projects, chats, vec![project(1), project(2)]);
        let first = cx.debug_bounds("sidebar-chat-preview-10").expect("drawn");
        let second = cx.debug_bounds("sidebar-chat-preview-11").expect("drawn");
        let pitch = f32::from(second.top() - first.top());
        cx.simulate_mouse_down(first.center(), MouseButton::Left, Modifiers::default());
        held(cx, down(first.center(), 8.));
        let end = down(first.center(), pitch * 1.5);
        held(cx, end);
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        settle(cx);
        sidebar.read_with(cx, |sidebar, _| {
            let ids: Vec<_> = sidebar.project_chats[&1]
                .chats
                .iter()
                .map(|chat| chat.id)
                .collect();
            assert_eq!(ids, [11, 10, 12]);
            assert_eq!(sidebar.project_chats[&2].chats.len(), 1);
        });
    }

    #[test]
    fn a_row_moves_before_or_after_its_anchor() {
        let mut chats: Vec<_> = (1..=4).map(|id| summary(id, None)).collect();
        let ids =
            |chats: &[StoredChatSummary]| chats.iter().map(|chat| chat.id).collect::<Vec<_>>();
        assert!(move_row(&mut chats, 1, 3, true));
        assert_eq!(ids(&chats), [2, 3, 1, 4]);
        assert!(move_row(&mut chats, 4, 2, false));
        assert_eq!(ids(&chats), [4, 2, 3, 1]);
        assert!(!move_row(&mut chats, 4, 9, false));
        assert!(!move_row(&mut chats, 4, 4, false));
        assert_eq!(ids(&chats), [4, 2, 3, 1]);
    }
}

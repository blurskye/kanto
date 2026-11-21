//! Event-driven WebView measurements through Dioxus's typed mounted-element API.
//! Geometry is event-driven; only an unsettled spring schedules frame writes.
//! No application scripts or stale node-index lookups.
use super::*;
use crate::features::stream::Spring;
use futures_util::{stream, StreamExt};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

#[derive(Clone)]
pub(crate) struct Port(Rc<RefCell<State>>);
struct State {
    root: Option<MountedEvent>,
    anchors: BTreeMap<String, MountedEvent>,
    decide: Box<dyn FnMut(ScrollSnapshot, bool) -> ScrollTarget>,
    owner: ScopeId,
    scale: Memo<f64>,
    appearance: crate::features::appearance::Appearance,
    generation: u64,
    alive: bool,
    running: bool,
    queued: bool,
    user: bool,
    geometry: Option<(f64, f64, f64)>,
    following: bool,
    motion_running: bool,
    motion_target: Option<f64>,
    spring: Spring,
    written: Option<f64>,
    gesture: bool,
    touching: bool,
    reader_until: f64,
    idle_timer: bool,
}

impl State {
    fn reader_owns(&self, now: f64) -> bool {
        self.touching || now < self.reader_until
    }
}

#[cfg(all(test, feature = "webview"))]
mod tests;

pub(super) fn observe(decide: impl FnMut(ScrollSnapshot, bool) -> ScrollTarget + 'static) {
    let appearance = use_context::<crate::features::appearance::Appearance>();
    let port = use_context_provider(|| {
        Port(Rc::new(RefCell::new(State {
            root: None,
            anchors: BTreeMap::new(),
            decide: Box::new(decide),
            owner: dioxus::core::current_scope_id(),
            scale: appearance.scale,
            appearance,
            generation: 0,
            alive: true,
            running: false,
            queued: false,
            user: false,
            geometry: None,
            following: false,
            motion_running: false,
            motion_target: None,
            spring: Spring::default(),
            written: None,
            gesture: false,
            touching: false,
            reader_until: 0.0,
            idle_timer: false,
        })))
    });
    use_drop(move || {
        let mut state = port.0.borrow_mut();
        state.alive = false;
        state.root = None;
        state.anchors.clear();
    });
}

impl Port {
    fn animate(&self) {
        let owner = {
            let mut state = self.0.borrow_mut();
            if state.motion_running || !state.alive {
                return;
            }
            state.motion_running = true;
            state.owner
        };
        let port = self.clone();
        dioxus::core::Runtime::current().spawn(owner, async move {
            let mut last = crate::platform::frame::now();
            loop {
                crate::platform::frame::next().await;
                let now = crate::platform::frame::now();
                let work = {
                    let mut state = port.0.borrow_mut();
                    if !state.alive || state.motion_target.is_none() {
                        state.motion_running = false;
                        None
                    } else {
                        let target = state.motion_target.expect("checked above");
                        let reduced = state
                            .appearance
                            .value
                            .peek()
                            .reduce_motion(*state.appearance.system.peek());
                        if reduced {
                            state.spring.reset(target);
                        }
                        let y = state.spring.advance(target, now - last);
                        state.written = Some(y);
                        if (target - y).abs() <= 0.25 {
                            state.motion_target = None;
                        }
                        Some((state.root.clone(), y))
                    }
                };
                last = now;
                let Some((Some(root), y)) = work else {
                    break;
                };
                // One command at a time, no per-frame geometry IPC. The owner and
                // current target were checked immediately before dispatch.
                if root
                    .scroll(
                        dioxus::html::geometry::PixelsVector2D::new(0.0, y),
                        ScrollBehavior::Instant,
                    )
                    .await
                    .is_err()
                {
                    let mut state = port.0.borrow_mut();
                    state.motion_target = None;
                    state.motion_running = false;
                    break;
                }
            }
        });
    }
    pub(crate) fn mount(&self, event: MountedEvent) {
        self.0.borrow_mut().root = Some(event);
        self.request(false);
    }
    pub(crate) fn anchor(&self, key: String, event: MountedEvent) {
        self.0.borrow_mut().anchors.insert(key, event);
        self.request(false);
    }
    #[cfg(test)]
    pub(crate) fn anchor_keys(&self) -> Vec<String> {
        self.0.borrow().anchors.keys().cloned().collect()
    }
    pub(crate) fn remove(&self, key: &str) {
        self.0.borrow_mut().anchors.remove(key);
        self.request(false);
    }
    pub(crate) fn interrupt(&self) {
        let mut state = self.0.borrow_mut();
        state.motion_target = None;
        state.written = None;
        state.gesture = true;
        state.reader_until = crate::platform::frame::now() + 180.0;
        state.generation = state.generation.wrapping_add(1);
        drop(state);
        self.request(true);
        self.reader_idle();
    }
    pub(crate) fn touch(&self, down: bool) {
        self.0.borrow_mut().touching = down;
        if down {
            self.interrupt();
        } else {
            self.request(false);
            self.reader_idle();
        }
    }
    pub(crate) fn scrolled(&self, top: f64) {
        let mut state = self.0.borrow_mut();
        if !state.gesture
            && !state.touching
            && (state.motion_running || state.written.is_some_and(|y| (y - top).abs() <= 0.5))
        {
            return;
        }
        // Scroll events also result from shrinking content/viewport clamps.
        // Only an actual wheel/pointer/touch/key gesture (or its inertia) owns
        // follow state; a resize must never silently re-enable bottom following.
        let user = state.gesture || state.reader_owns(crate::platform::frame::now());
        if user {
            state.reader_until = crate::platform::frame::now() + 180.0;
        }
        drop(state);
        self.request(user);
        if user {
            self.reader_idle();
        }
    }
    pub(crate) fn jump(&self) {
        let mut state = self.0.borrow_mut();
        state.touching = false;
        state.reader_until = 0.0;
        state.gesture = false;
        state.user = false;
        drop(state);
        self.request(false);
    }
    // One settling timer, refreshed by actual reader events. Inertia retains
    // ownership between frames; a content resize must not pull against a finger.
    fn reader_idle(&self) {
        let owner = {
            let mut state = self.0.borrow_mut();
            if state.idle_timer || !state.alive {
                return;
            }
            state.idle_timer = true;
            state.owner
        };
        let port = self.clone();
        dioxus::core::Runtime::current().spawn(owner, async move {
            loop {
                let delay = {
                    let mut state = port.0.borrow_mut();
                    if !state.alive {
                        return;
                    }
                    let remaining = state.reader_until - crate::platform::frame::now();
                    if remaining <= 0.0 {
                        state.idle_timer = false;
                        if state.touching {
                            return;
                        }
                        None
                    } else {
                        Some(remaining)
                    }
                };
                let Some(delay) = delay else {
                    port.request(false);
                    return;
                };
                futures_timer::Delay::new(std::time::Duration::from_secs_f64(delay / 1000.0)).await;
            }
        });
    }
    pub(crate) fn request(&self, user: bool) {
        let owner = {
            let mut state = self.0.borrow_mut();
            if !state.alive || (user && state.motion_running && !state.gesture) {
                return;
            }
            state.generation = state.generation.wrapping_add(1);
            state.queued = true;
            state.user |= user;
            if state.running || state.root.is_none() {
                return;
            }
            state.running = true;
            state.owner
        };
        let port = self.clone();
        dioxus::core::Runtime::current().spawn(owner, async move {
            loop {
                let work = {
                    let mut state = port.0.borrow_mut();
                    if !state.alive || !state.queued {
                        state.running = false;
                        None
                    } else {
                        state.queued = false;
                        Some((
                            state.root.clone(),
                            if state.following
                                && !state.user
                                && !state.reader_owns(crate::platform::frame::now())
                            {
                                BTreeMap::new()
                            } else {
                                state.anchors.clone()
                            },
                            state.generation,
                            std::mem::take(&mut state.user),
                            *state.scale.peek(),
                        ))
                    }
                };
                let Some((Some(root), anchors, generation, user, scale)) = work else {
                    break;
                };
                let measured = futures_util::try_join!(
                    root.get_client_rect(),
                    root.get_scroll_size(),
                    root.get_scroll_offset()
                );
                let Ok((rect, size, offset)) = measured else {
                    // An unsupported/removed element is not a measurement of zero.
                    continue;
                };
                if !scale.is_finite() || scale <= 0.0 {
                    continue;
                }
                {
                    let mut state = port.0.borrow_mut();
                    if !state.alive {
                        break;
                    }
                    if state.generation != generation {
                        state.user |= user;
                        continue;
                    }
                    // Filter acknowledged frame writes before any per-row IPC.
                    if user
                        && !state.gesture
                        && state.written.is_some_and(|y| (y - offset.y).abs() <= 0.5)
                    {
                        continue;
                    }
                }
                let mut anchors = stream::iter(anchors)
                    .map(|(key, element)| async move {
                        element.get_client_rect().await.ok().map(|bounds| {
                            (
                                key,
                                (bounds.origin.y - rect.origin.y) / scale + offset.y,
                                bounds.size.height / scale,
                            )
                        })
                    })
                    .buffered(8)
                    .filter_map(std::future::ready)
                    .collect::<Vec<_>>()
                    .await;
                anchors.sort_by(|a, b| a.1.total_cmp(&b.1));
                let width = rect.size.width / scale;
                let height = rect.size.height / scale;
                let maximum = (size.height - height).max(0.0);
                let view = ScrollSnapshot {
                    top: offset.y,
                    maximum,
                    width,
                    height,
                    anchors,
                };
                let target = {
                    let mut state = port.0.borrow_mut();
                    if !state.alive {
                        continue;
                    }
                    if state.generation != generation {
                        state.user |= user;
                        continue;
                    }
                    if user
                        && !state.gesture
                        && state.written.is_some_and(|y| (y - offset.y).abs() <= 0.5)
                    {
                        continue;
                    }
                    let geometry = (width, height, maximum);
                    let resized = state
                        .geometry
                        .is_none_or(|(w, h, _)| w != width || h != height);
                    let layout_clamp = state.geometry.is_some_and(|(_, _, old_maximum)| {
                        old_maximum > maximum + 0.5 && (offset.y - maximum).abs() <= 0.5
                    });
                    let user = user
                        && !layout_clamp
                        && (state.gesture
                            || state.reader_owns(crate::platform::frame::now())
                            || state.geometry == Some(geometry));
                    if user || layout_clamp {
                        state.gesture = false;
                    }
                    state.geometry = Some(geometry);
                    // A content/viewport resize during finger/inertia ownership
                    // is not a scroll report. Wait for a real reader event or
                    // idle reconciliation, rather than pulling against a finger.
                    if !user && state.reader_owns(crate::platform::frame::now()) {
                        continue;
                    }
                    let choice = (state.decide)(view, user);
                    state.following = choice.following;
                    // A reader report updates reading memory only. Never send an
                    // older measured position back into a newer finger/inertia frame.
                    if user {
                        state.motion_target = None;
                        state.written = None;
                        continue;
                    }
                    let target = choice.top.clamp(0.0, maximum);
                    if !target.is_finite() {
                        continue;
                    }
                    if choice.smooth && !resized && !user && target >= offset.y {
                        if !state.motion_running {
                            if (target - offset.y).abs() <= 0.25 {
                                continue;
                            }
                            state.spring.reset(offset.y);
                        }
                        state.motion_target = Some(target);
                        drop(state);
                        port.animate();
                        continue;
                    }
                    state.motion_target = None;
                    state.written = Some(target);
                    state.spring.reset(target);
                    target
                };
                if target.is_finite() && (target - offset.y).abs() > 0.5 {
                    // No await between the generation check and starting this typed command.
                    let current = {
                        let state = port.0.borrow();
                        state.alive && state.generation == generation
                    };
                    if current {
                        let _ = root
                            .scroll(
                                dioxus::html::geometry::PixelsVector2D::new(offset.x, target),
                                ScrollBehavior::Instant,
                            )
                            .await;
                    }
                }
            }
        });
    }
}

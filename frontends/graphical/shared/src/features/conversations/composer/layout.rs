//! Measured composer room in logical pixels, shared by toolbar and runtime menu.
use dioxus::prelude::*;

#[derive(Clone, Copy)]
pub(crate) struct ComposerLayout {
    pub surface: Signal<Option<MountedEvent>>,
    pub revision: Signal<u64>,
    measurements: Signal<Measurements>,
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Measurements {
    available: Option<f64>,
    slots: [Option<f64>; 5],
}

#[derive(Clone, Copy)]
pub(crate) enum Slot {
    Files,
    Access,
    Runtime,
    Context,
    Send,
}

pub(crate) fn provide() -> ComposerLayout {
    let layout = ComposerLayout {
        surface: use_signal(|| None),
        revision: use_signal(|| 0),
        measurements: use_signal(Measurements::default),
    };
    use_context_provider(|| layout);
    layout
}

impl ComposerLayout {
    // ResizeObserver border-box sizes are already layout/CSS pixels in the
    // pinned WebView bridge. Only get_client_rect needs zoom normalization.
    pub fn measure(mut self, slot: Option<Slot>, width: f64) {
        if !width.is_finite() || width <= 0.0 {
            return;
        }
        let mut next = *self.measurements.peek();
        match slot {
            Some(slot) => next.slots[slot as usize] = Some(width),
            None => next.available = Some(width),
        }
        if next != *self.measurements.peek() {
            self.measurements.set(next);
            self.revision += 1;
        }
    }

    /// A slot that left the toolbar (the context ring hides while its value is
    /// unknown) no longer takes room.
    pub fn forget(mut self, slot: Slot) {
        let mut next = *self.measurements.peek();
        if next.slots[slot as usize].take().is_some() {
            self.measurements.set(next);
            self.revision += 1;
        }
    }

    pub fn width(self) -> f64 {
        self.measurements.read().available.unwrap_or(840.0)
    }

    pub fn stacked(self) -> bool {
        let measured = self.measurements.read();
        let Some(available) = measured.available else {
            return false;
        };
        let [Some(files), Some(access), Some(runtime), context, Some(send)] = measured.slots else {
            return false;
        };
        toolbar_needs_rows(
            available,
            files,
            access,
            runtime,
            context.unwrap_or(0.0),
            send,
        )
    }
}

pub(crate) fn logical_length(physical: f64, scale: f64) -> Option<f64> {
    let logical = physical / scale;
    (scale.is_finite() && scale > 0.0 && logical.is_finite() && logical > 0.0).then_some(logical)
}

fn toolbar_needs_rows(
    available: f64,
    files: f64,
    access: f64,
    runtime: f64,
    context: f64,
    send: f64,
) -> bool {
    available < files + access + runtime + context + send + 4.0 * 4.0
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Bounds {
    pub left: f64,
    pub right: f64,
    pub top: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MenuPlacement {
    pub room: f64,
    pub inset: f64,
    pub height: f64,
    pub submenu_room: f64,
    pub cascading: bool,
}

pub(crate) fn runtime_placement(anchor: Bounds, container: Bounds, category: f64) -> MenuPlacement {
    let right = anchor.right.min(container.right - 16.0);
    let room = (right - container.left - 16.0).max(0.0);
    let submenu_room = (room - category - 4.0).max(0.0);
    MenuPlacement {
        room,
        inset: (anchor.right - right).max(0.0),
        height: (anchor.top - container.top - 22.0).clamp(0.0, 480.0),
        submenu_room,
        cascading: category > 0.0 && submenu_room >= 280.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbar_reflows_at_the_measured_label_threshold() {
        assert!(!toolbar_needs_rows(468.0, 36.0, 84.0, 264.0, 32.0, 36.0));
        assert!(toolbar_needs_rows(467.0, 36.0, 84.0, 264.0, 32.0, 36.0));
        assert!(toolbar_needs_rows(600.0, 36.0, 84.0, 410.0, 32.0, 36.0));
        for scale in [0.8, 0.9, 1.0, 1.1, 1.25, 1.5] {
            assert_eq!(logical_length(468.0 * scale, scale), Some(468.0));
        }
        for (physical, scale) in [
            (0.0, 1.0),
            (20.0, 0.0),
            (f64::NAN, 1.0),
            (20.0, f64::INFINITY),
        ] {
            assert_eq!(logical_length(physical, scale), None);
        }
    }

    #[test]
    fn crisp_toolbar_reflows_with_and_without_the_context_ring() {
        // 28px plus and send, a short access label and the model pill.
        let (files, access, runtime, send) = (28.0, 120.0, 236.0, 28.0);
        let context = 52.0;
        let row = files + access + runtime + context + send + 16.0;
        assert!(!toolbar_needs_rows(
            row, files, access, runtime, context, send
        ));
        assert!(toolbar_needs_rows(
            row - 1.0,
            files,
            access,
            runtime,
            context,
            send
        ));
        // A hidden ring takes no room, so the same width fits on one line.
        assert!(!toolbar_needs_rows(
            row - context,
            files,
            access,
            runtime,
            0.0,
            send
        ));
    }

    #[test]
    fn cascades_use_category_width_and_available_chat_bounds_not_window_width() {
        let anchor = Bounds {
            left: 530.0,
            right: 800.0,
            top: 500.0,
        };
        let bounds = Bounds {
            left: 320.0,
            right: 900.0,
            top: 50.0,
        };
        assert_eq!(
            runtime_placement(anchor, bounds, 180.0),
            MenuPlacement {
                room: 464.0,
                inset: 0.0,
                height: 428.0,
                submenu_room: 280.0,
                cascading: true,
            }
        );
        assert!(!runtime_placement(anchor, bounds, 181.0).cascading);
        let narrow = runtime_placement(
            anchor,
            Bounds {
                left: 520.0,
                right: 760.0,
                top: 440.0,
            },
            180.0,
        );
        assert_eq!(narrow.room, 208.0);
        assert_eq!(narrow.inset, 56.0);
        assert_eq!(narrow.height, 38.0);
        assert!(!narrow.cascading);
    }
}

//! Reordering a list with the pointer (owner design change; the mock's `drag-sort.ts`, after
//! the web app's `reorder.rs`): press and move past a few pixels and the row lifts. It follows
//! the pointer, raised and opaque, while the rows it passes slide aside by its size to show
//! where it lands; release settles it into that slot before the order is written. Esc, a lost
//! pointer or a lost window springs every row back. Near the list's ends it scrolls.
//!
//! This is the arithmetic both the sidebar's chats and the main tabs use. Layout is read once,
//! at the lift; a move only recomputes offsets, which the rows draw as relative offsets (no
//! size or order changes until the drop is written).
use gpui::{Pixels, Point};
use std::time::{Duration, Instant};

/// The rows passed slide aside over this.
pub const SLIDE: Duration = Duration::from_millis(180);
/// The lifted row glides into its slot (or back) over this.
pub const SETTLE: Duration = Duration::from_millis(200);
/// The lift itself: the card, its shadow and its scale.
pub const LIFT: Duration = Duration::from_millis(150);
/// Over a drop target the row steps down and shrinks, and on the drop fades into it.
pub const INTO: Duration = Duration::from_millis(140);
/// A drop target's ring and fill.
pub const RING: Duration = Duration::from_millis(120);
/// Edge scrolling: a band this deep at each end of the list, up to this fast (web scroll.rs).
const EDGE_BAND: f32 = 56.;
const EDGE_SPEED: f32 = 420.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
}

/// What a move of the pressed pointer means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Not far enough yet: a release is still a click.
    Wait,
    /// Far enough along the list: the row lifts.
    Lift,
    /// A sideways move in a strict list: not a reorder, and this press never lifts.
    Abandon,
}

/// A press on a row that may become a lift. `slop` is in window pixels.
#[derive(Clone, Copy, Debug)]
pub struct Press {
    pub at: Point<Pixels>,
    pub axis: Axis,
    pub slop: f32,
    /// A mouse lifts only when the press moves mostly along the list (web reorder.rs).
    pub strict: bool,
}

impl Press {
    pub fn step(&self, to: Point<Pixels>) -> Step {
        let dx = f32::from(to.x - self.at.x).abs();
        let dy = f32::from(to.y - self.at.y).abs();
        if dx.max(dy) < self.slop {
            return Step::Wait;
        }
        let (along, across) = match self.axis {
            Axis::X => (dx, dy),
            Axis::Y => (dy, dx),
        };
        if self.strict && across > along {
            Step::Abandon
        } else {
            Step::Lift
        }
    }
}

/// A lifted row among its list: where each row sits (content coordinates, scroll included), which
/// it is, the slots it may land on, and where it is now.
#[derive(Clone, Debug)]
pub struct Sort {
    pub from: usize,
    pub to: usize,
    lo: usize,
    hi: usize,
    pos: Vec<f32>,
    size: Vec<f32>,
    /// The pointer's content coordinate at the press.
    start: f32,
    /// With drop targets the row may roam the visible pane to reach them; else it stays
    /// inside its list.
    roam: bool,
    /// How far the lifted row is from its place.
    pub delta: f32,
}

impl Sort {
    /// `pos` and `size` along the axis, in content coordinates; `range` the first and last
    /// slots the row may land on (pinned tabs stay among the pinned). None when `from` is
    /// outside the list or its range.
    pub fn new(
        pos: Vec<f32>,
        size: Vec<f32>,
        from: usize,
        range: (usize, usize),
        start: f32,
        roam: bool,
    ) -> Option<Self> {
        let (lo, hi) = range;
        if pos.len() != size.len() || from >= pos.len() || hi >= pos.len() || lo > from || from > hi
        {
            return None;
        }
        Some(Self {
            from,
            to: from,
            lo,
            hi,
            pos,
            size,
            start,
            roam,
            delta: 0.,
        })
    }

    /// Evenly spaced rows: `count` rows of `size`, `pitch` apart, the first at `first`.
    pub fn even(
        count: usize,
        first: f32,
        pitch: f32,
        size: f32,
        from: usize,
        start: f32,
        roam: bool,
    ) -> Option<Self> {
        let pos = (0..count).map(|at| first + at as f32 * pitch).collect();
        Self::new(
            pos,
            vec![size; count],
            from,
            (0, count.saturating_sub(1)),
            start,
            roam,
        )
    }

    /// The pointer moved to `pointer` (content coordinate); `view` is the visible stretch of the
    /// list (content coordinates) and `over` whether a drop target is under it, where the row
    /// lands nowhere in the list. Returns whether the landing slot changed.
    pub fn update(&mut self, pointer: f32, view: (f32, f32), over: bool) -> bool {
        let from = self.from;
        let (min, max) = if self.roam {
            (view.0, view.1 - self.size[from])
        } else {
            (
                self.pos[self.lo],
                self.pos[self.hi] + self.size[self.hi] - self.size[from],
            )
        };
        let d = pointer - self.start;
        self.delta = d.min(max - self.pos[from]).max(min - self.pos[from]);
        let mut next = from;
        if !over {
            let top = self.pos[from] + self.delta;
            let bottom = top + self.size[from];
            if self.delta > 0. {
                while next < self.hi && bottom > self.pos[next + 1] + self.size[next + 1] / 2. {
                    next += 1;
                }
            } else if self.delta < 0. {
                while next > self.lo && top < self.pos[next - 1] + self.size[next - 1] / 2. {
                    next -= 1;
                }
            }
        }
        let changed = next != self.to;
        self.to = next;
        changed
    }

    /// Where row `at` steps aside to (reorder.rs offset): the rows between the lifted row's place
    /// and where it lands move by its size, the rest stay.
    pub fn offset(&self, at: usize) -> f32 {
        let (from, to) = (self.from, self.to);
        if at == from || at < self.lo || at > self.hi {
            0.
        } else if to > from && at > from && at <= to {
            -(self.pos[from + 1] - self.pos[from])
        } else if to < from && at >= to && at < from {
            self.pos[from] + self.size[from] - self.pos[from - 1] - self.size[from - 1]
        } else {
            0.
        }
    }

    /// The lifted row's offset once it sits in its landing slot.
    pub fn settled(&self) -> f32 {
        let (from, to) = (self.from, self.to);
        if to > from {
            self.pos[to] + self.size[to] - self.size[from] - self.pos[from]
        } else if to < from {
            self.pos[to] - self.pos[from]
        } else {
            0.
        }
    }

    /// Back to where it started: nothing moves.
    pub fn spring_back(&mut self) {
        self.to = self.from;
    }
}

/// How fast the list scrolls (window pixels a second, positive toward its end) with the pointer
/// at `along`, `across`: only in a band at either end of the list's column (`lead`, `len` along
/// it; `cross` its sides), quadratic into the band (web scroll.rs). `scale` is the interface
/// scale.
pub fn edge_speed(
    along: f32,
    across: f32,
    lead: f32,
    len: f32,
    cross: (f32, f32),
    scale: f32,
) -> f32 {
    if across < cross.0 || across > cross.1 || len <= 0. {
        return 0.;
    }
    let band = (EDGE_BAND * scale).min(len / 3.);
    let top = ((lead + band - along) / band).clamp(0., 1.);
    let bottom = ((along - (lead + len - band)) / band).clamp(0., 1.);
    EDGE_SPEED * scale * (bottom * bottom - top * top)
}

/// A value gliding to a target over a duration, eased (.22, 1, .36, 1). With motion off it
/// jumps.
#[derive(Clone, Copy, Debug)]
pub struct Slide {
    from: f32,
    to: f32,
    started: Instant,
    duration: Duration,
}

impl Slide {
    pub fn at(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            started: Instant::now(),
            duration: Duration::ZERO,
        }
    }

    pub fn value(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.started);
        if self.from == self.to || elapsed >= self.duration {
            return self.to;
        }
        let progress = elapsed.as_secs_f32() / self.duration.as_secs_f32();
        self.from + (self.to - self.from) * crate::motion::ease_out(progress)
    }

    pub fn target(&self) -> f32 {
        self.to
    }

    pub fn moving(&self, now: Instant) -> bool {
        self.from != self.to && now.saturating_duration_since(self.started) < self.duration
    }

    /// Glides to `to` from wherever it is now.
    pub fn go(&mut self, to: f32, duration: Duration, now: Instant, motion: bool) {
        if to == self.to {
            return;
        }
        self.from = if motion { self.value(now) } else { to };
        self.to = to;
        self.started = now;
        self.duration = duration;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::point;

    fn at(x: f32, y: f32) -> Point<Pixels> {
        point(gpui::px(x), gpui::px(y))
    }

    #[test]
    fn a_click_never_lifts_and_a_sideways_press_never_reorders() {
        let press = Press {
            at: at(100., 100.),
            axis: Axis::Y,
            slop: 6.,
            strict: true,
        };
        assert_eq!(press.step(at(103., 104.)), Step::Wait);
        assert_eq!(press.step(at(100., 106.)), Step::Lift);
        assert_eq!(press.step(at(100., 94.)), Step::Lift);
        assert_eq!(press.step(at(108., 102.)), Step::Abandon);
        let tab = Press {
            at: at(100., 10.),
            axis: Axis::X,
            slop: 4.,
            strict: false,
        };
        assert_eq!(tab.step(at(103., 10.)), Step::Wait);
        assert_eq!(tab.step(at(104., 10.)), Step::Lift);
        assert_eq!(tab.step(at(100., 14.)), Step::Lift);
    }

    #[test]
    fn rows_slide_aside_at_each_midpoint_and_the_row_settles_in_its_slot() {
        // Five 32px rows, 33px apart; the third (64..96) is pressed at 80.
        let mut sort = Sort::even(5, 0., 33., 32., 2, 80., false).unwrap();
        // Down 16px: its bottom (112) is still above the next row's midpoint (99 + 16 = 115).
        assert!(!sort.update(96., (0., 400.), false));
        assert_eq!(sort.to, 2);
        // Down 20px: past it, so row 3 steps up by one pitch.
        assert!(sort.update(100., (0., 400.), false));
        assert_eq!(sort.to, 3);
        assert_eq!(sort.offset(3), -33.);
        assert_eq!(sort.offset(4), 0.);
        assert_eq!(sort.offset(1), 0.);
        assert_eq!(sort.settled(), 33.);
        // Far up: clamped to the first slot, the rows above step down.
        sort.update(-500., (0., 400.), false);
        assert_eq!(sort.to, 0);
        assert_eq!(sort.delta, -66.);
        assert_eq!(sort.offset(0), 33.);
        assert_eq!(sort.offset(1), 33.);
        assert_eq!(sort.offset(3), 0.);
        assert_eq!(sort.settled(), -66.);
        // Over a drop target it lands nowhere in the list.
        sort.update(140., (0., 400.), true);
        assert_eq!(sort.to, 2);
        sort.spring_back();
        assert_eq!(sort.settled(), 0.);
    }

    #[test]
    fn a_ranged_row_stays_among_its_kind() {
        // Tabs of different widths: two pinned (40px) then three of 120px.
        let pos = vec![0., 40., 80., 200., 320.];
        let size = vec![40., 40., 120., 120., 120.];
        let mut sort = Sort::new(pos.clone(), size.clone(), 3, (2, 4), 250., false).unwrap();
        sort.update(-1000., (0., 600.), false);
        assert_eq!(sort.to, 2);
        assert_eq!(sort.delta, -120.);
        assert_eq!(sort.offset(2), 120.);
        assert_eq!(sort.offset(1), 0.);
        let mut pinned = Sort::new(pos, size, 0, (0, 1), 20., false).unwrap();
        pinned.update(1000., (0., 600.), false);
        assert_eq!(pinned.to, 1);
        assert_eq!(pinned.settled(), 40.);
        assert!(Sort::new(vec![0.], vec![1.], 0, (1, 1), 0., false).is_none());
    }

    #[test]
    fn a_roaming_row_stays_in_the_visible_pane() {
        let mut sort = Sort::even(3, 100., 33., 32., 0, 110., true).unwrap();
        sort.update(1000., (50., 300.), false);
        assert_eq!(sort.delta, 300. - 32. - 100.);
        sort.update(-1000., (50., 300.), false);
        assert_eq!(sort.delta, -50.);
    }

    #[test]
    fn the_edges_scroll_faster_toward_the_end() {
        let speed = |y: f32| edge_speed(y, 50., 0., 600., (0., 200.), 1.);
        assert_eq!(speed(300.), 0.);
        assert!(speed(10.) < 0.);
        assert!(speed(590.) > 0.);
        assert!(speed(598.) > speed(570.));
        assert_eq!(speed(600.), 420.);
        assert_eq!(edge_speed(590., 500., 0., 600., (0., 200.), 1.), 0.);
    }

    #[test]
    fn a_slide_glides_and_jumps_without_motion() {
        let now = Instant::now();
        let mut slide = Slide::at(0.);
        slide.go(10., SLIDE, now, true);
        assert!(slide.moving(now + SLIDE / 2));
        let middle = slide.value(now + SLIDE / 2);
        assert!(middle > 5. && middle < 10., "{middle}");
        assert_eq!(slide.value(now + SLIDE), 10.);
        slide.go(-4., SLIDE, now, false);
        assert_eq!(slide.value(now), -4.);
        assert!(!slide.moving(now));
    }
}

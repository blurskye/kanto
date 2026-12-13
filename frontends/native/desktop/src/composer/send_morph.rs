//! The composer's action icon: the talk waveform and the send arrow morph into each other
//! (the mock's `SendMorph.svelte`). One progress value, 0 talk and 1 send, moves toward its
//! target at a steady rate over [`DURATION`], so turning back starts from where it is. For the
//! first [`SPLIT`] the six bars slide together into the arrow's shaft; for the rest the head
//! draws out from the tip to both sides. Reduced motion jumps.
use crate::motion::cubic_out;
use gpui::{
    canvas, point, prelude::*, px, Bounds, FillOptions, FillRule, Hsla, PathBuilder, PathStyle,
    Pixels, Point, Window,
};
use std::time::{Duration, Instant};

/// The whole way, talk to send or back.
pub const DURATION: Duration = Duration::from_millis(240);
/// The share of the way the bars take to become the shaft; the head draws in the rest.
const SPLIT: f32 = 0.6;
/// The icon box the geometry is written in, drawn [`SIZE`] px wide.
const BOX: f32 = 24.;
pub const SIZE: f32 = 18.;
/// The arrow is the 16px arrow-up icon drawn in the 18px box: scaled by 16/18 about the centre.
const ARROW: f32 = 16. / 18.;
/// Talk's six bars: x, top, bottom.
const BARS: [(f32, f32, f32); 6] = [
    (2., 10., 13.),
    (6., 6., 17.),
    (10., 3., 21.),
    (14., 8., 15.),
    (18., 5., 18.),
    (22., 10., 13.),
];
/// The waveform's stroke; the arrow's is scaled with it.
const STROKE: f32 = 2.;

fn arrow(v: f32) -> f32 {
    12. + (v - 12.) * ARROW
}

fn mix(from: f32, to: f32, k: f32) -> f32 {
    from + (to - from) * k
}

/// The icon at progress `t`, in box units: round-capped lines and their stroke width.
#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub lines: Vec<[f32; 4]>,
    pub width: f32,
}

pub fn shape(t: f32) -> Shape {
    let converge = cubic_out((t / SPLIT).clamp(0., 1.));
    let head = cubic_out(((t - SPLIT) / (1. - SPLIT)).clamp(0., 1.));
    let (top, bottom, left, right) = (arrow(5.), arrow(19.), arrow(5.), arrow(19.));
    let mut lines: Vec<[f32; 4]> = BARS
        .iter()
        .map(|&(x, y1, y2)| {
            let x = mix(x, 12., converge);
            [x, mix(y1, top, converge), x, mix(y2, bottom, converge)]
        })
        .collect();
    if head > 0. {
        for side in [left, right] {
            lines.push([12., top, mix(12., side, head), mix(top, 12., head)]);
        }
    }
    Shape {
        lines,
        width: mix(STROKE, STROKE * ARROW, converge),
    }
}

/// Where the icon is between talk and send, and the frame it last stepped on.
pub struct Morph {
    t: f32,
    last: Option<Instant>,
}

impl Morph {
    pub fn new(send: bool) -> Self {
        Self {
            t: if send { 1. } else { 0. },
            last: None,
        }
    }

    /// 0 talk, 1 send, or on its way.
    pub fn t(&self) -> f32 {
        self.t
    }

    fn step(&mut self, send: bool, enabled: bool, now: Instant) -> f32 {
        let target = if send { 1. } else { 0. };
        if !enabled || self.t == target {
            self.t = target;
            self.last = None;
            return self.t;
        }
        // The first frame toward a new target only notes the time, as the mock's first
        // animation frame does.
        let moved = self.last.map_or(0., |last| {
            now.saturating_duration_since(last).as_secs_f32() / DURATION.as_secs_f32()
        });
        self.last = Some(now);
        self.t = if target > self.t {
            (self.t + moved).min(target)
        } else {
            (self.t - moved).max(target)
        };
        if self.t == target {
            self.last = None;
        }
        self.t
    }

    /// Steps toward talk or send for this frame, asking for the next one while on its way.
    pub fn draw(&mut self, send: bool, enabled: bool, window: &mut Window) -> f32 {
        let t = self.step(send, enabled, Instant::now());
        if self.last.is_some() {
            window.request_animation_frame();
        }
        t
    }
}

/// A line with round caps as one closed outline: half a circle around each end.
fn capsule(from: Point<Pixels>, to: Point<Pixels>, radius: f32) -> Vec<Point<Pixels>> {
    const STEPS: usize = 8;
    let (dx, dy) = (f32::from(to.x - from.x), f32::from(to.y - from.y));
    let length = dx.hypot(dy);
    let (ux, uy) = if length > f32::EPSILON {
        (dx / length, dy / length)
    } else {
        (0., 1.)
    };
    // The normal to the line's left; each cap turns from it, around the end, to the other side.
    let (nx, ny) = (-uy, ux);
    let mut points = Vec::with_capacity(2 * (STEPS + 1));
    for (end, sign) in [(to, 1.), (from, -1.)] {
        for step in 0..=STEPS {
            let angle = std::f32::consts::PI * step as f32 / STEPS as f32;
            let (sin, cos) = angle.sin_cos();
            points.push(point(
                end.x + px(sign * radius * (nx * cos + ux * sin)),
                end.y + px(sign * radius * (ny * cos + uy * sin)),
            ));
        }
    }
    points
}

/// Paints the icon at `t` in `bounds`. The lines are one filled outline (non-zero, so where
/// they overlap they are drawn once): GPUI's strokes have no round caps.
fn paint(bounds: Bounds<Pixels>, t: f32, ink: Hsla, window: &mut Window) {
    let shape = shape(t);
    let unit = f32::from(bounds.size.width) / BOX;
    let at = |x: f32, y: f32| {
        point(
            bounds.origin.x + px(x * unit),
            bounds.origin.y + px(y * unit),
        )
    };
    let mut path = PathBuilder::fill().with_style(PathStyle::Fill(
        FillOptions::default().with_fill_rule(FillRule::NonZero),
    ));
    for [x1, y1, x2, y2] in shape.lines {
        path.add_polygon(
            &capsule(at(x1, y1), at(x2, y2), shape.width * unit / 2.),
            true,
        );
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, ink);
    }
}

/// The icon at `t`, `size` px square, in `ink`.
pub fn icon(t: f32, ink: Hsla, size: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| paint(bounds, t, ink, window),
    )
    .flex_none()
    .size(px(size))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.005
    }

    #[test]
    fn talk_is_six_bars_and_send_is_the_arrow() {
        let talk = shape(0.);
        assert_eq!(talk.width, 2.);
        assert_eq!(
            talk.lines,
            BARS.iter()
                .map(|&(x, y1, y2)| [x, y1, x, y2])
                .collect::<Vec<_>>()
        );
        let send = shape(1.);
        assert!(close(send.width, 1.78));
        assert_eq!(send.lines.len(), 8);
        for line in &send.lines[..6] {
            assert!(close(line[0], 12.) && close(line[1], 5.78));
            assert!(close(line[2], 12.) && close(line[3], 18.22));
        }
        let [_, _, x, y] = send.lines[6];
        assert!(close(x, 5.78) && close(y, 12.));
        let [_, _, x, y] = send.lines[7];
        assert!(close(x, 18.22) && close(y, 12.));
    }

    #[test]
    fn the_bars_meet_in_the_first_sixty_percent_then_the_head_draws_from_the_tip() {
        // Halfway through the bars' part: c = easeOutCubic(0.5) = 0.875.
        let bars = shape(0.3);
        assert_eq!(bars.lines.len(), 6, "no head yet");
        assert!(close(bars.lines[0][0], 2. + 10. * 0.875));
        let shaft = shape(SPLIT);
        assert_eq!(shaft.lines.len(), 6);
        assert!(shaft.lines.iter().all(|line| close(line[0], 12.)));
        // Halfway through the head's part, it is drawn 0.875 of its length from the tip.
        let head = shape(0.8);
        let [x1, y1, x2, y2] = head.lines[6];
        assert!(close(x1, 12.) && close(y1, arrow(5.)));
        assert!(close(x2, mix(12., arrow(5.), 0.875)) && close(y2, mix(arrow(5.), 12., 0.875)));
    }

    #[test]
    fn the_morph_takes_240ms_at_a_steady_rate_and_turns_back_where_it_is() {
        let mut morph = Morph::new(false);
        let start = Instant::now();
        assert_eq!(morph.step(true, true, start), 0.);
        assert!(close(morph.step(true, true, start + DURATION / 4), 0.25));
        assert!(close(morph.step(true, true, start + DURATION / 2), 0.5));
        // Back toward talk from 0.5: the same rate, so 60ms takes a quarter off.
        let back = start + DURATION / 2;
        assert!(close(morph.step(false, true, back), 0.5));
        assert!(close(morph.step(false, true, back + DURATION / 4), 0.25));
        assert_eq!(morph.step(false, true, back + DURATION), 0.);
        assert!(morph.last.is_none(), "at rest it asks for no frames");
        // A whole morph is 240ms, however the frames fall.
        assert_eq!(morph.step(true, true, back + DURATION), 0.);
        let mut at = back + DURATION;
        for _ in 0..14 {
            at += Duration::from_micros(16_667);
            morph.step(true, true, at);
        }
        assert!(morph.t() < 1.);
        morph.step(true, true, at + Duration::from_millis(7));
        assert_eq!(morph.t(), 1.);
    }

    #[test]
    fn reduced_motion_jumps() {
        let mut morph = Morph::new(false);
        let now = Instant::now();
        assert_eq!(morph.step(true, false, now), 1.);
        assert!(morph.last.is_none());
        assert_eq!(morph.step(false, false, now), 0.);
    }

    #[test]
    fn a_capsule_rounds_both_ends() {
        let points = capsule(point(px(0.), px(0.)), point(px(0.), px(10.)), 1.);
        // Around the bottom end, through its lowest point, then around the top.
        assert!(points
            .iter()
            .any(|p| close(f32::from(p.x), 0.) && close(f32::from(p.y), 11.)));
        assert!(points
            .iter()
            .any(|p| close(f32::from(p.x), 0.) && close(f32::from(p.y), -1.)));
        assert!(points.iter().all(|p| f32::from(p.x).abs() <= 1.0001));
    }
}

//! A bot's avatar: its picture, else the plush face its seed draws (a lit body
//! with a felt grain and two eyes), alive the way the crisp mock's is. Left
//! alone it glances about every few seconds; while it works it keeps one busy
//! glance and shows typing dots; when it needs you its eyes lift. Inside an
//! [`AvatarHost`] it turns to the pointer. Reduced motion keeps it still.
//! Rust timers and pointer handlers drive it; CSS transitions move the eyes.
use crate::models::AppState;
use crate::primitives::controls::Div;
use dioxus::{core::Task, prelude::*};
use kanto_frontend_shared::presentation::bot_face::{
    bot_face, hash, EyeStyle, Face, Shape, BUSY_GLANCE, GLANCES,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

/// Styles for avatars, clusters and the editor's New look; included once by
/// each surface that shows a face.
pub(crate) const STYLE: &str = include_str!("avatar.css");

/// The same profile picture or monogram wherever an agent appears.
#[component]
pub(crate) fn AgentFace(
    name: String,
    size: u32,
    #[props(default)] agent_id: Option<String>,
    #[props(default)] done: bool,
) -> Element {
    use kanto_frontend_shared::presentation::agent_face::{hue_index, initial, HUES};

    let picture = try_consume_context::<Signal<AppState>>()
        .and_then(|app| {
            let state = app.read();
            let agents = &state.agents.items;
            agent_id
                .as_deref()
                .and_then(|id| agents.iter().find(|agent| agent.id == id))
                .or_else(|| agents.iter().find(|agent| agent.name == name))
                .map(|agent| agent.icon.clone())
        })
        .filter(|value| kanto_contracts::avatars::raster(value));
    let mut broken = use_signal(|| None::<String>);
    let hue = HUES[hue_index(&name)];
    let initial = initial(&name);
    let class = if done {
        "agent-face done"
    } else {
        "agent-face"
    };
    let transition = if crate::features::appearance::motion_reduced() {
        "none"
    } else {
        "opacity .15s, filter .15s"
    };
    let dim = if done {
        "opacity:.45;filter:grayscale(1);"
    } else {
        ""
    };
    rsx! {
        span { class, aria_hidden: "true", title: "{name}",
            style: "display:grid;place-items:center;flex:none;width:{size}px;height:{size}px;overflow:hidden;font-weight:600;font-size:calc({size}px * .5);line-height:1;font-family:var(--ui-font,inherit);letter-spacing:0;user-select:none;transition:{transition};border-radius:calc({size}px * .3);background:color-mix(in srgb,{hue} 17%,var(--bg,var(--kanto-canvas)));box-shadow:inset 0 0 0 1px color-mix(in srgb,{hue} 24%,transparent);color:color-mix(in srgb,{hue} 70%,var(--text,var(--kanto-text-primary)));{dim}",
            if let Some(value) = picture.filter(|value| broken.read().as_ref() != Some(value)) {
                img { src: value.clone(), alt: "", draggable: "false", style: "width:100%;height:100%;object-fit:cover",
                    onerror: move |_| broken.set(Some(value.clone())),
                }
            } else { "{initial}" }
        }
    }
}

#[cfg(test)]
#[test]
fn completed_agent_face_is_dimmed() {
    fn root() -> Element {
        rsx! { AgentFace { name: "Sisyphus", size: 20, done: true } }
    }
    let mut dom = VirtualDom::new(root);
    dom.rebuild_in_place();
    assert!(dioxus::ssr::render(&dom).contains("class=\"agent-face done\""));
}

/// A silhouette in the 100-unit box, and where its eyes sit: centre height,
/// half the gap between them and their scale.
struct Body {
    path: &'static str,
    eye_y: f64,
    apart: f64,
    scale: f64,
}

const fn body(shape: Shape) -> Body {
    match shape {
        Shape::Squircle => Body { path: "M29 6H71C87 6 94 13 94 29V71C94 87 87 94 71 94H29C13 94 6 87 6 71V29C6 13 13 6 29 6Z", eye_y: 46.0, apart: 17.0, scale: 1.45 },
        Shape::Diamond => Body { path: "M41.5 8.5Q50 0 58.5 8.5L91.5 41.5Q100 50 91.5 58.5L58.5 91.5Q50 100 41.5 91.5L8.5 58.5Q0 50 8.5 41.5Z", eye_y: 48.0, apart: 14.5, scale: 1.28 },
        Shape::Cloud => Body { path: "M24 86C11 86 3 77 4 65 5 55 12 49 20 48 19 34 29 24 42 25 48 14 62 10 73 17 83 23 86 34 84 43 93 46 97 55 96 65 95 77 86 86 75 86Z", eye_y: 58.0, apart: 15.5, scale: 1.3 },
        Shape::Blob => Body { path: "M50 5C77 5 95 23 95 51 95 77 76 95 50 95S5 78 5 51C5 23 23 5 50 5Z", eye_y: 47.0, apart: 17.0, scale: 1.45 },
    }
}

/// One eye, centred on 0,0.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Eye {
    Rect {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        rx: f64,
    },
    Circle {
        r: f64,
    },
    Ellipse {
        rx: f64,
        ry: f64,
    },
}

impl Eye {
    #[cfg(test)]
    fn size(self) -> (f64, f64) {
        match self {
            Self::Rect { width, height, .. } => (width, height),
            Self::Circle { r } => (2.0 * r, 2.0 * r),
            Self::Ellipse { rx, ry } => (2.0 * rx, 2.0 * ry),
        }
    }
    fn render(self) -> Element {
        match self {
            Self::Rect {
                x,
                y,
                width,
                height,
                rx,
            } => {
                rsx! { rect { "x": "{x}", "y": "{y}", "width": "{width}", "height": "{height}", "rx": "{rx}" } }
            }
            Self::Circle { r } => rsx! { circle { "r": "{r}" } },
            Self::Ellipse { rx, ry } => rsx! { ellipse { "rx": "{rx}", "ry": "{ry}" } },
        }
    }
}

/// Tall pills: alert and curious.
const PILL: Eye = Eye::Rect {
    x: -4.6,
    y: -8.4,
    width: 9.2,
    height: 16.8,
    rx: 4.6,
};
/// Soft rounded squares: calm.
const SOFT: Eye = Eye::Rect {
    x: -5.4,
    y: -6.2,
    width: 10.8,
    height: 12.4,
    rx: 4.2,
};

/// Each style's left and right eye and its lean in degrees (positive tips the
/// tops toward each other). Every style is open at rest; only a blink closes them.
const fn eyes(style: EyeStyle) -> (Eye, Eye, f64) {
    match style {
        EyeStyle::Curious => (PILL, PILL, 0.0),
        EyeStyle::Friendly => (Eye::Circle { r: 5.6 }, Eye::Circle { r: 5.6 }, 0.0),
        EyeStyle::Focused => (
            Eye::Ellipse { rx: 5.0, ry: 7.4 },
            Eye::Ellipse { rx: 5.0, ry: 7.4 },
            18.0,
        ),
        EyeStyle::Quirky => (
            Eye::Ellipse { rx: 6.2, ry: 7.4 },
            Eye::Ellipse { rx: 4.2, ry: 5.0 },
            0.0,
        ),
        EyeStyle::Calm => (SOFT, SOFT, 0.0),
        EyeStyle::Chill => (
            Eye::Ellipse { rx: 5.4, ry: 7.0 },
            Eye::Ellipse { rx: 5.4, ry: 7.0 },
            -18.0,
        ),
    }
}

/// Mix a `#rrggbb` colour toward white (255) or black (0).
fn mix(hex: &str, toward: f64, amount: f64) -> String {
    let channel = |at: usize| {
        let value = hex
            .get(at..at + 2)
            .and_then(|pair| u8::from_str_radix(pair, 16).ok())
            .unwrap_or(0);
        (f64::from(value) * (1.0 - amount) + toward * amount).round() as u8
    };
    format!("#{:02x}{:02x}{:02x}", channel(1), channel(3), channel(5))
}

/// A look direction as a fraction of full eye travel.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Point {
    x: f64,
    y: f64,
}

/// Where the eyes turn for a pointer at `at`, given the avatar's box (left,
/// top, width, height) in the same client pixels. Inside a short reach (about
/// the avatar's own size) the look scales with distance; past it, full travel,
/// so the edges of its row already read as a clear look.
fn aim(rect: (f64, f64, f64, f64), at: (f64, f64)) -> Point {
    let (left, top, width, height) = rect;
    let dx = at.0 - (left + width / 2.0);
    let dy = at.1 - (top + height / 2.0);
    let reach = dx.hypot(dy).max(20f64.max(width * 0.8));
    Point {
        x: dx / reach,
        y: dy / reach,
    }
}

/// Where a bot looks on its own: one busy glance while it works, else one of
/// the six glances, picked from its seed and moved on by `wander`.
fn idle_glance(look: &str, wander: u64, working: bool) -> Point {
    let (x, y) = if working {
        BUSY_GLANCE
    } else {
        let index = (u64::from(hash(&format!("{look}/glance"))) + wander) % GLANCES.len() as u64;
        GLANCES[index as usize]
    };
    Point { x, y }
}

/// How long one bot waits before its next glance: its own 3 to 7 seconds, so
/// neighbours drift out of step.
fn glance_wait(look: &str, step: u64) -> Duration {
    let start = u64::from(hash(&format!("{look}/wander")));
    Duration::from_millis(3000 + (start + step * 7919) % 4000)
}

/// How far the next glance moves along the six, never back to the same one.
fn glance_jump(look: &str, step: u64) -> u64 {
    1 + u64::from(hash(&format!("{look}/{step}"))) % (GLANCES.len() as u64 - 1)
}

/// The pointer over an [`AvatarHost`], shared by every avatar inside it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Hover {
    /// Client pixels; `None` after a tap, which makes the eyes look straight out.
    at: Option<(f64, f64)>,
    /// The pointer is over the host: the eyes open a touch wider.
    hovering: bool,
    /// The eyes are on the pointer; this holds a moment after it leaves.
    noticed: bool,
}

#[derive(Clone, Copy)]
struct Host(Signal<Hover>);

/// After `after`, the eyes drift back to their own glance (and, after a tap,
/// close back from wide). A newer pointer event cancels it.
fn settle(mut hover: Signal<Hover>, mut hold: Signal<Option<Task>>, after: Duration, tapped: bool) {
    if let Some(task) = hold.write().take() {
        task.cancel();
    }
    hold.set(Some(spawn(async move {
        futures_timer::Delay::new(after).await;
        hover.with_mut(|hover| {
            hover.noticed = false;
            hover.hovering &= !tapped;
        });
    })));
}

/// A row or page whose avatars look at the pointer while it is over it (the
/// mock's `data-avatar-host`). Hovered, the eyes turn to the pointer; left,
/// they hold on it 700 ms and drift back. A touch tap makes them look straight
/// out for a moment instead.
#[component]
pub(crate) fn AvatarHost(
    #[props(into)] class: String,
    #[props(default)] role: Option<&'static str>,
    children: Element,
) -> Element {
    let mut hover = use_signal(Hover::default);
    let mut hold = use_signal(|| None::<Task>);
    use_context_provider(|| Host(hover));
    rsx! {
        Div { class, role, "data-avatar-host": "true",
            onpointermove: move |event: PointerEvent| {
                if event.pointer_type() == "touch" { return; }
                if let Some(task) = hold.write().take() { task.cancel(); }
                let point = event.client_coordinates();
                hover.set(Hover { at: Some((point.x, point.y)), hovering: true, noticed: true });
            },
            onpointerleave: move |event: PointerEvent| {
                if event.pointer_type() == "touch" { return; }
                hover.with_mut(|hover| hover.hovering = false);
                settle(hover, hold, Duration::from_millis(700), false);
            },
            onpointerdown: move |event: PointerEvent| {
                if event.pointer_type() != "touch" { return; }
                hover.set(Hover { at: None, hovering: true, noticed: true });
                settle(hover, hold, Duration::from_millis(1200), true);
            },
            {children}
        }
    }
}

/// Which looks are on screen: the current one, and the one fading out after a
/// New look. Kept outside signals so a change is seen in the render it happens.
struct Looks {
    current: String,
    leaving: Option<String>,
    generation: u32,
    changed: bool,
}

/// A bot's avatar. The look comes from `seed`, else the bot's stored seed
/// (found by `id`), else its id, else `name`. A bounded raster picture, given
/// or stored, replaces the face.
#[component]
pub(crate) fn BotAvatar(
    #[props(default)] id: String,
    #[props(default)] seed: String,
    #[props(default)] name: String,
    #[props(default)] picture: String,
    size: u32,
    /// The bot is running: one busy glance and a typing badge.
    #[props(default)]
    working: bool,
    /// The bot needs you: its eyes lift a little.
    #[props(default)]
    attention: bool,
) -> Element {
    let stored = try_consume_context::<Signal<AppState>>()
        .filter(|_| !id.is_empty())
        .and_then(|app| {
            app.read()
                .bots
                .by_id(&id)
                .map(|bot| (bot.avatar_seed.clone(), bot.icon.clone()))
        });
    let (stored_seed, stored_icon) = stored.unwrap_or_default();
    let look = [&seed, &stored_seed, &id, &name]
        .into_iter()
        .find(|value| !value.is_empty())
        .cloned()
        .unwrap_or_default();
    let picture = [picture.as_str(), stored_icon.as_str()]
        .into_iter()
        .find(|value| !value.is_empty())
        .filter(|value| kanto_contracts::avatars::raster(value))
        .map(str::to_owned);
    let still = crate::features::appearance::motion_reduced();
    let alive = picture.is_none() && !still;

    // Left alone it drifts between its own glances.
    let mut wander = use_signal(|| 0u64);
    let drifting = alive && !working;
    let wander_look = look.clone();
    use_resource(use_reactive!(|wander_look, drifting| async move {
        if !drifting {
            return;
        }
        for step in 0u64.. {
            futures_timer::Delay::new(glance_wait(&wander_look, step)).await;
            let jump = glance_jump(&wander_look, step);
            wander.with_mut(|wander| *wander += jump);
        }
    }));

    // Inside a host it turns to the pointer, measured on each move because
    // the sidebar slides its panels with transforms.
    let host = try_consume_context::<Host>();
    let hover = match host {
        Some(Host(hover)) if alive => hover(),
        _ => Hover::default(),
    };
    let mut pointer = use_signal(Point::default);
    let mut element = use_signal(|| None::<Rc<MountedData>>);
    let measuring = use_hook(|| Rc::new(Cell::new(false)));
    let at = hover.at;
    use_effect(use_reactive!(|at| {
        let Some(Host(hover)) = host else { return };
        if at.is_none() {
            if *pointer.peek() != Point::default() {
                pointer.set(Point::default());
            }
            return;
        }
        if measuring.replace(true) {
            return;
        }
        let measuring = measuring.clone();
        spawn(async move {
            let node = element.peek().clone();
            if let Some(node) = node {
                if let Ok(rect) = node.get_client_rect().await {
                    if let Some(at) = hover.peek().at {
                        let rect = (
                            rect.origin.x,
                            rect.origin.y,
                            rect.size.width,
                            rect.size.height,
                        );
                        pointer.set(aim(rect, at));
                    }
                }
            }
            measuring.set(false);
        });
    }));
    let idle = idle_glance(&look, wander(), working);
    let (gaze, lean) = if hover.noticed {
        (pointer(), pointer())
    } else {
        (idle, Point::default())
    };

    // A New look pops in over the old one as it fades; instant when still.
    let looks = use_hook(|| {
        Rc::new(RefCell::new(Looks {
            current: look.clone(),
            leaving: None,
            generation: 0,
            changed: false,
        }))
    });
    let mut faded = use_signal(|| 0u32);
    let _ = faded();
    let (leaving, entering, generation) = {
        let mut state = looks.borrow_mut();
        if state.current != look {
            let old = std::mem::replace(&mut state.current, look.clone());
            state.leaving = alive.then_some(old);
            state.generation += 1;
            state.changed = true;
        }
        let leaving = state.leaving.clone().filter(|old| *old != look);
        (leaving, state.changed && alive, state.generation)
    };
    let fading = looks.clone();
    use_resource(use_reactive!(|generation| {
        let fading = fading.clone();
        async move {
            if generation == 0 {
                return;
            }
            futures_timer::Delay::new(Duration::from_millis(140)).await;
            fading.borrow_mut().leaving = None;
            faded.with_mut(|count| *count += 1);
        }
    }));

    let face = picture.is_none().then(|| bot_face(&look));
    let mut class = String::from("bot-avatar");
    for (on, name) in [
        (hover.hovering, " hovering"),
        (hover.noticed, " noticed"),
        (still, " still"),
        (attention, " attention"),
    ] {
        if on {
            class.push_str(name);
        }
    }
    let style = format!(
        "--size:{size}px;--gx:{:.3};--gy:{:.3};--lx:{:.3};--ly:{:.3}",
        gaze.x, gaze.y, lean.x, lean.y
    );
    let uid = dioxus::core::current_scope_id().0;
    let mut shown: Vec<(String, &'static str)> = Vec::new();
    if face.is_some() {
        if let Some(old) = leaving {
            shown.push((old, "leaving"));
        }
        shown.push((look.clone(), if entering { "entering" } else { "" }));
    }
    rsx! {
        span { class, aria_hidden: "true", style,
            "data-shape": face.map(|face| face.shape.key()),
            "data-eyes": face.map(|face| face.eyes.key()),
            onmounted: move |event: MountedEvent| element.set(Some(event.data())),
            if let Some(src) = picture {
                span { class: "bot-avatar-picture", img { src, alt: "" } }
            }
            for (seed, phase) in shown {
                svg { key: "{seed}", class: phase, view_box: "3 3 94 94", width: "{size}", height: "{size}",
                    {face_art(&bot_face(&seed), &format!("ba{uid}-{:x}", hash(&seed)), size, still)}
                }
            }
            if working {
                span { class: "bot-avatar-working", title: "Working", i {} i {} i {} }
            }
        }
    }
}

/// The face inside the SVG: a body lit from above with a soft darker rim, felt
/// grain when there is room for it (20px and up), and two eyes, dark on light
/// colours. Gradient and filter ids are per avatar and per look, so an outgoing
/// look keeps its own during the crossfade.
fn face_art(face: &Face, ids: &str, size: u32, still: bool) -> Element {
    let body = body(face.shape);
    let (left, right, lean) = eyes(face.eyes);
    let felt = size >= 20;
    let ink = if face.light { "#2a2238" } else { "#fbefdc" };
    let blink = (!still).then(|| format!("animation-delay:{}s", face.blink_delay));
    rsx! {
        defs {
            linearGradient { id: "{ids}-fill", "x1": "0", "y1": "0", "x2": "0", "y2": "1",
                stop { "offset": "0", "stop-color": mix(face.color, 255.0, 0.16) }
                stop { "offset": ".55", "stop-color": face.color }
                stop { "offset": "1", "stop-color": mix(face.color, 0.0, 0.16) }
            }
            radialGradient { id: "{ids}-top", "cx": ".5", "cy": ".12", "r": ".62",
                stop { "offset": "0", "stop-color": "#fff", "stop-opacity": ".2" }
                stop { "offset": "1", "stop-color": "#fff", "stop-opacity": "0" }
            }
            // Plush volume: the body darkens softly toward its rim, with no shine.
            radialGradient { id: "{ids}-rim", "cx": ".5", "cy": ".4", "r": ".62",
                stop { "offset": ".55", "stop-color": "#000", "stop-opacity": "0" }
                stop { "offset": "1", "stop-color": "#000", "stop-opacity": ".2" }
            }
            if felt {
                // Felt: a fine grain laid softly over the body, and an edge that frays a fraction of a pixel.
                filter { id: "{ids}-felt", "x": "-8%", "y": "-8%", "width": "116%", "height": "116%", "color-interpolation-filters": "sRGB",
                    // Nap: soft streaks, taller than wide, laid lightly over the colour.
                    feTurbulence { "type": "fractalNoise", "baseFrequency": ".5 .14", "numOctaves": "3", "seed": "4", "result": "nap" }
                    feColorMatrix { "in": "nap", "type": "matrix", "values": "0 0 0 1.3 -.15  0 0 0 1.3 -.15  0 0 0 1.3 -.15  0 0 0 0 1", "result": "grey" }
                    feBlend { "in": "grey", "in2": "SourceGraphic", "mode": "soft-light", "result": "napped" }
                    feComposite { "in": "napped", "in2": "SourceGraphic", "operator": "arithmetic", "k2": ".32", "k3": ".68", "result": "mixed" }
                    feComposite { "in": "mixed", "in2": "SourceGraphic", "operator": "in", "result": "body" }
                    // Fuzz: the outline frays and softens into a faint halo of the same colour.
                    feTurbulence { "type": "fractalNoise", "baseFrequency": ".8", "numOctaves": "1", "seed": "9", "result": "fuzz" }
                    feDisplacementMap { "in": "body", "in2": "fuzz", "scale": "3.4", "xChannelSelector": "R", "yChannelSelector": "G", "result": "frayed" }
                    feGaussianBlur { "in": "frayed", "stdDeviation": "1.4", "result": "halo" }
                    feMerge { feMergeNode { "in": "halo" } feMergeNode { "in": "frayed" } }
                }
            }
        }
        g { class: "face",
            g { "filter": felt.then(|| format!("url(#{ids}-felt)")),
                path { "d": body.path, "fill": "url(#{ids}-fill)" }
                path { "d": body.path, "fill": "url(#{ids}-rim)" }
                path { "d": body.path, "fill": "url(#{ids}-top)" }
            }
            g { class: "eyes", "fill": ink,
                for (side, eye) in [(-1.0f64, left), (1.0, right)] {
                    g { key: "{side}", "transform": "translate({50.0 + side * body.apart} {body.eye_y}) rotate({-side * lean}) scale({body.scale})",
                        g { class: "eye-open",
                            g { class: "eye", style: blink.clone(), {eye.render()} }
                        }
                    }
                }
            }
        }
    }
}

/// A group chat's face: the bots in it, up to four. Two sit larger, corner to
/// corner and overlapping; three or four share a 2×2 grid.
#[component]
pub(crate) fn BotCluster(ids: Vec<String>, size: u32) -> Element {
    let shown: Vec<String> = ids.into_iter().take(4).collect();
    let count = shown.len();
    let mini = cluster_face(size, count);
    rsx! {
        span { class: "bot-cluster", aria_hidden: "true", "data-count": "{count}",
            style: "--size:{size}px;--mini:{mini}px",
            for id in shown {
                BotAvatar { key: "{id}", id: id.clone(), size: mini }
            }
        }
    }
}

/// Each face's size in a cluster of `count`.
fn cluster_face(size: u32, count: usize) -> u32 {
    let share = if count == 2 { 0.62 } else { 0.5 };
    (f64::from(size) * share).round() as u32
}

#[cfg(test)]
mod tests;

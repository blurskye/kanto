//! The small monogram tile used for agents, not bots.

use crate::theme::{px, Theme};
use gpui::{div, hsla, img, prelude::*, AnyElement, FontWeight, Hsla, ObjectFit};
use kanto_contracts::configuration::StoredAgent;
use kanto_frontend_shared::presentation::agent_face::{hue_index, initial};

const HUES: [u32; 7] = [
    0x6aa5ff, 0x5fd0a4, 0xe0a458, 0xb994f7, 0xd98ad6, 0x58c4dc, 0xc7c76a,
];

fn mix(a: Hsla, b: Hsla, weight: f32) -> Hsla {
    let a = gpui::Rgba::from(a);
    let b = gpui::Rgba::from(b);
    let lerp = |a, b| a * weight + b * (1. - weight);
    gpui::Rgba {
        r: lerp(a.r, b.r),
        g: lerp(a.g, b.g),
        b: lerp(a.b, b.b),
        a: lerp(a.a, b.a),
    }
    .into()
}

pub(crate) fn profile<'a>(
    agents: &'a [StoredAgent],
    id: Option<&str>,
    name: &str,
) -> Option<&'a StoredAgent> {
    id.and_then(|id| agents.iter().find(|agent| agent.id == id))
        .or_else(|| agents.iter().find(|agent| agent.name == name))
}

pub(crate) fn face(
    name: &str,
    profile: Option<&StoredAgent>,
    size: f32,
    done: bool,
    theme: Theme,
) -> AnyElement {
    let hue = if done {
        hsla(0., 0., 0.55, 1.)
    } else {
        gpui::rgb(HUES[hue_index(name)]).into()
    };
    let picture = profile
        .map(|profile| profile.icon.as_str())
        .filter(|url| kanto_contracts::avatars::raster(url))
        .and_then(super::decode);
    let face = div()
        .flex_none()
        .size(px(size))
        .rounded(px(size * 0.3))
        .overflow_hidden()
        .border_1()
        .border_color(hue.opacity(0.24))
        .bg(mix(hue, theme.bg, 0.17))
        .text_color(mix(hue, theme.text, 0.7))
        .text_size(px(size * 0.5))
        .font_weight(FontWeight::SEMIBOLD)
        .line_height(px(size * 0.5))
        .flex()
        .items_center()
        .justify_center()
        .when(done, |face| face.opacity(0.45));
    if let Some(image) = picture {
        face.child(img(image).size_full().object_fit(ObjectFit::Cover))
            .into_any_element()
    } else {
        face.child(initial(name).to_string()).into_any_element()
    }
}

pub(crate) fn label(name: &str, task: &str) -> String {
    let first = task
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let mut short: String = first.chars().take(120).collect();
    if first.chars().count() > 120 {
        short.push('…');
    }
    match (name.is_empty(), short.is_empty()) {
        (false, false) => format!("{name} · {short}"),
        (false, true) => name.to_owned(),
        (true, _) => short,
    }
}

#[test]
fn face_uses_shared_vectors_and_labels_named_tasks() {
    assert_eq!(
        (HUES[hue_index("Sisyphus")], initial("Sisyphus")),
        (0xe0a458, 'S')
    );
    assert_eq!((HUES[hue_index("Vega")], initial("Vega")), (0xd98ad6, 'V'));
    assert_eq!(
        label("Vega", "\n Check the tests\nmore"),
        "Vega · Check the tests"
    );
    assert_eq!(label("", "Check the tests"), "Check the tests");
}

//! Device-local chat image. Uploads never leave this client.
use crate::platform::preferences::{self, Preference};
use base64::{engine::general_purpose::STANDARD, Engine};
use dioxus::prelude::*;
use kanto_frontend_shared::background_pixels::{self, Effect};
use serde::{Deserialize, Serialize};

const RED_FUJI: Asset = asset!("/assets/backgrounds/red-fuji.webp");
const FUJI_PRESET: &str = "red-fuji";
const PLUM_GARDEN: Asset = asset!("/assets/backgrounds/plum-garden.webp");
const PLUM_PRESET: &str = "plum-garden";

mod dither;

#[component]
fn WidePicture(image: String, effect: Effect, #[props(default)] preview: bool) -> Element {
    let alt = if preview {
        "Chat background preview"
    } else {
        ""
    };
    #[cfg(target_arch = "wasm32")]
    if effect.enabled && !image.starts_with("data:image/gif;") {
        return rsx! { dither::Picture { src: picture_url(&image), alt, effect, dotted: true, class: "kanto-wide-backdrop-art", opacity: 1.0 } };
    }
    rsx! { img { class: "kanto-wide-backdrop-art", src: picture_url(&image), alt } }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Background {
    image: String,
    opacity: u8,
    #[serde(default = "undithered")]
    effect: Effect,
}
fn undithered() -> Effect {
    Effect {
        enabled: false,
        ..Effect::default()
    }
}
#[derive(Clone, Copy, PartialEq)]
struct Owner {
    value: Signal<Option<Background>>,
    saved: Signal<bool>,
    busy: Signal<bool>,
    ready: Signal<bool>,
    scope: ScopeId,
}
fn use_owner() -> Owner {
    use_context_provider(|| Owner {
        value: Signal::new(None),
        // Only a successful read with no record opts into the wide default.
        saved: Signal::new(true),
        busy: Signal::new(false),
        ready: Signal::new(false),
        scope: dioxus::core::current_scope_id(),
    })
}

pub(super) fn provide() {
    let mut owner = use_owner();
    use_effect(move || {
        spawn(async move {
            let loaded = super::retry_device_read(|| async {
                decode(
                    preferences::load(Preference::ChatBackground)
                        .await
                        .map_err(|_| ())?,
                )
            })
            .await;
            owner.accept_read(loaded);
        });
    });
}
impl Owner {
    fn accept_read(&mut self, result: Result<Option<Option<Background>>, ()>) {
        // Missing and explicitly cleared are different; neither is a read failure.
        if let Ok(value) = result {
            self.saved.set(value.is_some());
            self.value.set(value.flatten());
            self.ready.set(true);
        }
    }
}

fn decode(raw: Option<String>) -> Result<Option<Option<Background>>, ()> {
    raw.map(|raw| {
        let record: serde_json::Value = serde_json::from_str(&raw).map_err(|_| ())?;
        let had_effect = record.get("effect").is_some();
        let mut value = serde_json::from_value::<Option<Background>>(record).map_err(|_| ())?;
        if let Some(saved) = value.as_mut() {
            if !had_effect && matches!(saved.image.as_str(), FUJI_PRESET | PLUM_PRESET) {
                saved.effect = Effect::default();
            }
        }
        if value.as_ref().is_some_and(|v| {
            !valid_image(&v.image)
                || background_pixels::opacity(v.opacity).is_none()
                || !v.effect.valid()
        }) {
            return Err(());
        }
        Ok(value)
    })
    .transpose()
}

fn picture_url(image: &str) -> String {
    match image {
        FUJI_PRESET => RED_FUJI.to_string(),
        PLUM_PRESET => PLUM_GARDEN.to_string(),
        _ => image.to_owned(),
    }
}

fn valid_image(value: &str) -> bool {
    matches!(value, FUJI_PRESET | PLUM_PRESET)
        || [
            "data:image/png;base64,",
            "data:image/jpeg;base64,",
            "data:image/gif;base64,",
            "data:image/webp;base64,",
        ]
        .iter()
        .any(|prefix| value.starts_with(prefix))
}
const SAVE_ERROR: &str = "Couldn't save the picture. Try again.";

#[derive(Clone, Copy, PartialEq)]
enum Control {
    Picture,
    Opacity,
}
type Feedback = Signal<Option<(Control, &'static str)>>;

fn report(mut feedback: Feedback, control: Control, message: &'static str) {
    if let Ok(mut feedback) = feedback.try_write() {
        *feedback = Some((control, message));
    }
}

fn save(owner: Owner, value: Option<Background>, feedback: Feedback, control: Control) {
    let writable = value.clone();
    persist(owner, value, feedback, control, async move {
        let raw = serde_json::to_string(&writable).map_err(|_| ())?;
        preferences::save(Preference::ChatBackground, raw)
            .await
            .map_err(|_| ())
    });
}

fn persist(
    mut owner: Owner,
    value: Option<Background>,
    mut feedback: Feedback,
    control: Control,
    write: impl std::future::Future<Output = Result<(), ()>> + 'static,
) {
    if *owner.busy.peek() || !*owner.ready.peek() {
        return;
    }
    owner.busy.set(true);
    feedback.set(None);
    dioxus::core::Runtime::current().spawn(owner.scope, async move {
        match write.await {
            Ok(()) => {
                owner.value.set(value);
                owner.saved.set(true);
            }
            Err(()) => report(feedback, control, SAVE_ERROR),
        }
        owner.busy.set(false);
    });
}

#[component]
pub(crate) fn ChatBackdrop() -> Element {
    // The wide layout draws the art once under the whole main pane.
    let wide = crate::routes::use_wide_layout();
    let Some(owner) = try_consume_context::<Owner>().filter(|_| !wide) else {
        return rsx! {};
    };
    rsx! {
        if let Some(value) = (owner.value)() {
            Picture { value, class: "settings-chat-backdrop", alt: "" }
        }
    }
}
#[component]
fn Picture(value: Background, class: &'static str, alt: &'static str) -> Element {
    let opacity = background_pixels::opacity(value.opacity).unwrap_or(1.0);
    #[cfg(target_arch = "wasm32")]
    if value.effect.enabled && !value.image.starts_with("data:image/gif;") {
        return rsx! { dither::Picture { src: picture_url(&value.image), alt, effect: value.effect, dotted: false, class, opacity } };
    }
    rsx! { img { class, src: picture_url(&value.image), alt, style: format!("opacity:{opacity}") } }
}

/// What the wide main pane shows over its backdrop.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Scene {
    /// An empty chat: the composer alone, art at full strength.
    Empty,
    /// A chat with messages: faded art and a reading column.
    Chat,
    /// Scheduled, Dashboard or an editor tab: faded art only.
    Panel,
}

/// The scene for the main pane: another view, a chat with something to read,
/// or an empty chat.
pub(crate) fn scene(panel: bool, has_messages: bool) -> Scene {
    if panel {
        Scene::Panel
    } else if has_messages {
        Scene::Chat
    } else {
        Scene::Empty
    }
}

fn wide_background(saved: bool, value: Option<Background>) -> Option<Background> {
    if saved {
        value
    } else {
        Some(Background {
            image: FUJI_PRESET.into(),
            opacity: background_pixels::DEFAULT_OPACITY,
            effect: Effect::default(),
        })
    }
}

/// The wide main pane's backdrop. It sits under every view, so the art reads
/// the same in each tab.
#[component]
pub(crate) fn WideBackdrop(scene: Scene) -> Element {
    let owner = try_consume_context::<Owner>();
    let reduced = try_consume_context::<crate::features::appearance::Appearance>()
        .is_some_and(|a| a.value().reduce_motion((a.system)()));
    let art = owner
        .filter(|owner| (owner.ready)())
        .and_then(|owner| wide_background((owner.saved)(), (owner.value)()));
    let state = match scene {
        Scene::Empty => "empty",
        Scene::Chat => "chat",
        Scene::Panel => "panel",
    };
    let strength = art
        .as_ref()
        .map_or(1.0, |art| f64::from(art.opacity) / 100.0);
    let has_art = art.is_some();
    rsx! {
        style { dangerous_inner_html: include_str!("backdrop.css") }
        div { class: "kanto-wide-backdrop", aria_hidden: "true",
            "data-state": state, "data-art": has_art.to_string(), "data-reduced": reduced.to_string(),
            style: "--backdrop-strength:{strength}",
            if let Some(art) = art {
                WidePicture { image: art.image, effect: art.effect }
                if scene == Scene::Chat { div { class: "kanto-reading-column" } }
            }
        }
    }
}

const ACCEPT: &str = "image/png,image/jpeg,image/gif,image/webp";

/// Reads a picked image and saves it as the chat background.
fn choose(mut owner: Owner, mut feedback: Feedback, event: FormEvent) {
    if *owner.busy.peek() || !*owner.ready.peek() {
        return;
    }
    let Some(file) = event.files().into_iter().next() else {
        return;
    };
    if file.size() > 4 * 1024 * 1024 {
        report(
            feedback,
            Control::Picture,
            "Choose an image smaller than 4 MB.",
        );
        return;
    }
    owner.busy.set(true);
    feedback.set(None);
    dioxus::core::Runtime::current().spawn(owner.scope, async move {
        let result = file
            .read_bytes()
            .await
            .map_err(|_| "Couldn't read that image.")
            .and_then(|bytes| {
                let mime = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                    "image/png"
                } else if bytes.starts_with(b"\xff\xd8\xff") {
                    "image/jpeg"
                } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
                    "image/gif"
                } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
                    "image/webp"
                } else {
                    return Err("Choose a PNG, JPEG, WebP or GIF image.");
                };
                if bytes.len() > 4 * 1024 * 1024 {
                    return Err("Choose an image smaller than 4 MB.");
                }
                Ok(Background {
                    image: format!("data:{mime};base64,{}", STANDARD.encode(&bytes)),
                    opacity: 30,
                    effect: owner
                        .value
                        .peek()
                        .as_ref()
                        .map_or_else(undithered, |value| value.effect),
                })
            });
        owner.busy.set(false);
        match result {
            // If the chooser closed during the file read, don't start a new write.
            Ok(value) if feedback.try_peek().is_ok() => {
                save(owner, Some(value), feedback, Control::Picture)
            }
            Ok(_) => {}
            Err(error) => report(feedback, Control::Picture, error),
        }
    });
}

fn is_custom(value: Option<&Background>) -> bool {
    value.is_some_and(|value| !matches!(value.image.as_str(), FUJI_PRESET | PLUM_PRESET))
}

#[component]
fn BackgroundTiles(
    owner: Owner,
    feedback: Feedback,
    busy: bool,
    background: Option<Background>,
) -> Element {
    let selected = background.as_ref().map(|value| value.image.as_str());
    let plain = selected.is_none();
    let custom = is_custom(background.as_ref());
    let effect = background
        .as_ref()
        .map_or_else(Effect::default, |value| value.effect);
    rsx! {
        style { dangerous_inner_html: include_str!("background-tiles.css") }
        div { class: "sk-backdrop-picker", role: "radiogroup", aria_label: "Chat background",
            button { r#type: "button", role: "radio", class: "sk-backdrop-tile", aria_checked: plain.to_string(), disabled: busy,
                onclick: move |_| if !plain { save(owner, None, feedback, Control::Picture) },
                span { class: "sk-backdrop-thumb plain" } span { "Plain" } }
            for (preset, label) in [(FUJI_PRESET, "Red Fuji"), (PLUM_PRESET, "Plum garden")] {
                { let on = selected == Some(preset); rsx! { button { key: "{preset}", r#type: "button", role: "radio", class: "sk-backdrop-tile",
                    aria_checked: on.to_string(), disabled: busy,
                    onclick: move |_| if !on {
                        save(owner, Some(Background { image: preset.into(), opacity: background_pixels::DEFAULT_OPACITY, effect }), feedback, Control::Picture);
                    },
                    span { class: "sk-backdrop-thumb", style: format!("background-image:url({})", picture_url(preset)) }
                    span { "{label}" }
                } } }
            }
            label { role: "radio", class: "sk-backdrop-tile", aria_checked: custom.to_string(),
                span { class: "sk-backdrop-thumb", style: background.as_ref().filter(|_| custom).map(|value| format!("background-image:url({})", value.image)),
                    if !custom { crate::features::settings::kit::SkIcon { name: "plus" } } }
                span { "Your picture" }
                input { class: "sk-backdrop-file", r#type: "file", accept: ACCEPT, aria_label: "Choose an image or GIF", disabled: busy,
                    onchange: move |event: FormEvent| choose(owner, feedback, event) }
            }
        }
    }
}

/// Wide Appearance › Chat background: pick a picture and its opacity.
/// The chat keeps a feathered reading column over the picture.
#[component]
pub(crate) fn DesktopBackgroundSettings() -> Element {
    use crate::features::settings::kit::{SkRow, SkSection};
    let Some(owner) = try_consume_context::<Owner>() else {
        return rsx! {};
    };
    let feedback: Feedback = use_signal(|| None);
    let busy = (owner.busy)() || !(owner.ready)();
    let background = wide_background((owner.ready)() && (owner.saved)(), (owner.value)());
    let custom = is_custom(background.as_ref());
    rsx! {
        SkSection { title: "Chat background",
            div { class: "sk-card",
                div { class: "sk-backdrop-slot",
                    BackgroundTiles { owner, feedback, busy, background: background.clone() }
                    if let Some(value) = background.clone().filter(|_| (owner.ready)()) {
                        div { class: "sk-backdrop-preview",
                            if custom {
                                Picture { value: value.clone(), class: "settings-background-preview-art", alt: "Chat background preview" }
                                span { class: "sk-backdrop-actions",
                                    label { class: "sk-btn", "Replace"
                                        input { class: "sk-file-input", r#type: "file", accept: ACCEPT, aria_label: "Replace the picture", disabled: busy,
                                            onchange: move |event: FormEvent| choose(owner, feedback, event) } }
                                    button { r#type: "button", class: "sk-btn", disabled: busy, onclick: move |_| save(owner, None, feedback, Control::Picture), "Remove" }
                                }
                            } else {
                                WidePicture { image: value.image.clone(), effect: value.effect, preview: true }
                            }
                        }
                    }
                    if let Some((Control::Picture, error)) = feedback() { p { role: "alert", class: "sk-alert", "{error}" } }
                }
                if let Some(value) = background.as_ref() {
                    SkRow { title: "Opacity",
                        end: rsx! {
                            input { class: "sk-slider", r#type: "range", min: "10", max: "100", step: "5", value: "{value.opacity}", aria_label: "Background opacity", disabled: busy,
                                style: format!("--fill:{}%", (f64::from(value.opacity) - 10.0) / 90.0 * 100.0),
                                onchange: move |e: FormEvent| if let (Ok(opacity), Some(mut value)) = (e.value().parse::<u8>(), wide_background((owner.saved)(), (owner.value)())) { value.opacity = opacity.clamp(10, 100); save(owner, Some(value), feedback, Control::Opacity); } }
                            span { class: "sk-value", "{value.opacity}%" }
                        }
                    }
                    if let Some((Control::Opacity, error)) = feedback() { p { role: "alert", class: "sk-alert", "{error}" } }
                }
            }
        }
    }
}

#[component]
pub(crate) fn BackgroundSettings() -> Element {
    let Some(owner) = try_consume_context::<Owner>() else {
        return rsx! {};
    };
    let feedback: Feedback = use_signal(|| None);
    let busy = (owner.busy)() || !(owner.ready)();
    let background = (owner.value)();
    rsx! {
        section { class: "settings-release-section", aria_label: "Chat background",
            h2 { "Chat background" }
            div { class: "settings-card",
                div { class: "settings-background-slot",
                    BackgroundTiles { owner, feedback, busy, background: background.clone() }
                    if let Some(value) = background.clone() {
                        div { class: "settings-background-preview",
                            Picture { value: value.clone(), class: "settings-background-preview-art", alt: "Chat background preview" }
                            if is_custom(Some(&value)) {
                                button { class: "settings-release-action", disabled: busy, onclick: move |_| save(owner, None, feedback, Control::Picture), "Remove" }
                            }
                        }
                    }
                    if let Some((Control::Picture, error)) = feedback() { p { role: "alert", class: "settings-release-error", "{error}" } }
                }
                if let Some(value) = background {
                    label { class: "settings-release-fact", span { "Opacity" }
                        input { r#type: "range", min: "10", max: "100", step: "5", value: "{value.opacity}", aria_label: "Background opacity", disabled: busy,
                            onchange: move |e| if let (Ok(opacity), Some(mut value)) = (e.value().parse::<u8>(), (owner.value)()) { value.opacity = opacity.clamp(10, 100); save(owner, Some(value), feedback, Control::Opacity); } }
                        span { "{value.opacity}%" }
                    }
                    if let Some((Control::Opacity, error)) = feedback() { p { role: "alert", class: "settings-release-error", "{error}" } }
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_pattern_changes_the_pixels_painted_by_the_canvas() {
        use background_pixels::{Grid, Pattern};
        let mut value = wide_background(false, None).unwrap();
        let grid = Grid {
            columns: 1,
            rows: 1,
            cell_device_pixels: 1,
        };
        let source = vec![100, 128, 240, 77];
        let original = dither::pixels(source.clone(), grid, value.effect, [0; 3], false);
        value.effect.pattern = Pattern::Smooth;
        let restored = decode(Some(serde_json::to_string(&value).unwrap()))
            .unwrap()
            .flatten()
            .unwrap();
        assert_ne!(
            original,
            dither::pixels(source, grid, restored.effect, [0; 3], false)
        );
    }

    #[test]
    fn wide_backdrop_shows_the_dotted_field_only_when_empty_and_without_art() {
        fn fixture(props: WideBackdropProps) -> Element {
            rsx! { WideBackdrop { scene: props.scene } }
        }
        fn scene(scene: Scene) -> String {
            let mut dom = VirtualDom::new_with_props(fixture, WideBackdropProps { scene });
            dom.rebuild_in_place();
            dioxus::ssr::render(&dom)
        }
        let empty = scene(Scene::Empty);
        assert!(empty.contains("data-state=\"empty\""));
        assert!(empty.contains("data-art=\"false\""));
        assert!(!empty.contains("class=\"kanto-reading-column"));
        assert!(scene(Scene::Chat).contains("data-state=\"chat\""));
        assert!(scene(Scene::Panel).contains("data-state=\"panel\""));
        let css = include_str!("backdrop.css");
        assert!(css.contains("calc(var(--backdrop-strength, 1) * .12)"));
        assert!(css.contains("saturate(.3)"));
        assert!(!css.contains('#'), "colours come from tokens");
        for rule in css.split('}') {
            let selector = rule
                .rsplit("*/")
                .next()
                .unwrap()
                .split('{')
                .next()
                .unwrap()
                .trim();
            if selector.is_empty()
                || selector.starts_with("@keyframes")
                || selector.starts_with("from")
            {
                continue;
            }
            assert!(
                selector.starts_with(".kanto-app[data-phone=false] "),
                "{selector}"
            );
        }
    }

    #[test]
    fn wide_background_selects_absent_custom_and_cleared_preferences() {
        let default = wide_background(false, None).unwrap();
        assert_eq!((default.image.as_str(), default.opacity), (FUJI_PRESET, 35));
        let restored = decode(Some(serde_json::to_string(&default).unwrap()))
            .unwrap()
            .flatten();
        assert!(restored.as_ref() == Some(&default));
        let custom = Background {
            image: "data:image/png;base64,aW1hZ2U=".into(),
            opacity: 65,
            effect: undithered(),
        };
        let selected = wide_background(true, Some(custom.clone())).unwrap();
        assert!(selected == custom);
        assert!(wide_background(true, serde_json::from_str("null").unwrap()).is_none());
    }

    #[test]
    fn unreadable_background_keeps_the_previous_picture_without_feedback() {
        fn fixture() -> Element {
            let mut owner = use_owner();
            use_hook(|| {
                let previous = Background {
                    image: "data:image/png;base64,aW1hZ2U=".into(),
                    opacity: 65,
                    effect: undithered(),
                };
                owner.value.set(Some(previous.clone()));
                owner.accept_read(decode(Some("{".into())));
                assert!(owner.value.peek().as_ref() == Some(&previous));
                assert!(!*owner.ready.peek());
            });
            rsx! { DesktopBackgroundSettings {} }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        assert!(!dioxus::ssr::render(&dom).contains("role=\"alert\""));
    }

    #[test]
    fn rejected_picture_save_keeps_the_previous_picture_and_reports_only_at_the_chooser() {
        fn fixture() -> Element {
            use_owner();
            let feedback: Feedback = use_signal(|| None);
            use_context_provider(|| feedback);
            rsx! {}
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let (owner, feedback) = dom.in_scope(ScopeId::APP, || {
            let mut owner = consume_context::<Owner>();
            let feedback = consume_context::<Feedback>();
            owner.accept_read(decode(Some(
                r#"{"image":"data:image/png;base64,aW1hZ2U=","opacity":65}"#.into(),
            )));
            persist(owner, None, feedback, Control::Picture, async { Err(()) });
            (owner, feedback)
        });
        dom.render_immediate_to_vec();
        assert!(owner.value.peek().as_ref().is_some_and(|v| v.opacity == 65));
        assert!(*owner.saved.peek());
        assert!(!*owner.busy.peek());
        assert_eq!(
            feedback.peek().as_ref().map(|(_, text)| *text),
            Some(SAVE_ERROR)
        );
        assert!(feedback
            .peek()
            .as_ref()
            .is_some_and(|(control, _)| *control == Control::Picture));
    }

    #[test]
    fn background_only_accepts_local_raster_images() {
        assert!(valid_image("data:image/gif;base64,R0lGODlh"));
        for value in [
            "https://example.com/image.png",
            "data:image/svg+xml,<svg>",
            "javascript:alert(1)",
        ] {
            assert!(!valid_image(value));
        }
    }
}

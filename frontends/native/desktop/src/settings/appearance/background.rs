//! Chat backgrounds stay on this device; selected files are never uploaded.
use super::super::{
    layout::{alert, card, outline_button, row, row_text, segment, segments},
    prefs, Settings,
};
use crate::{
    icons,
    theme::{px, Theme},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use gpui::{
    div, img, point, prelude::*, Bounds, ClickEvent, Context, Div, Hsla, Image, ImageFormat,
    ObjectFit, RenderImage,
};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::{Arc, OnceLock, RwLock},
};

#[derive(Clone)]
struct Background {
    bytes: Vec<u8>,
    image: Arc<Image>,
    opacity: u8,
}
static BACKGROUND: OnceLock<RwLock<Option<Background>>> = OnceLock::new();
fn state() -> &'static RwLock<Option<Background>> {
    BACKGROUND.get_or_init(|| RwLock::new(None))
}
fn file() -> Option<PathBuf> {
    prefs::file().map(|p| p.with_file_name("desktop-background.json"))
}
pub(crate) fn init() {
    let saved = file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok());
    if let Some(saved) = saved {
        if let Some(bytes) = saved["image"]
            .as_str()
            .and_then(|v| STANDARD.decode(v).ok())
        {
            if let Ok(mut background) = decode(bytes) {
                background.opacity = saved["opacity"].as_u64().unwrap_or(30).clamp(10, 100) as u8;
                *state().write().unwrap() = Some(background);
            }
        }
    }
}
fn decode(bytes: Vec<u8>) -> Result<Background, ()> {
    if bytes.len() > 4 * 1024 * 1024 {
        return Err(());
    }
    let format = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        ImageFormat::Png
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        ImageFormat::Jpeg
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        ImageFormat::Gif
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        ImageFormat::Webp
    } else {
        return Err(());
    };
    Ok(Background {
        image: Arc::new(Image::from_bytes(format, bytes.clone())),
        bytes,
        opacity: 30,
    })
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::settings) enum ActionError {
    Open,
    Remove,
    Opacity,
}

impl ActionError {
    fn message(self) -> &'static str {
        match self {
            Self::Open => "Couldn't open the image. Choose it again.",
            Self::Remove => "Couldn't remove the background. Try again.",
            Self::Opacity => "Couldn't change the background opacity. Try again.",
        }
    }
}

fn save(
    store: &RwLock<Option<Background>>,
    path: Option<PathBuf>,
    value: Option<Background>,
    action: ActionError,
) -> Result<(), ActionError> {
    let path = path.ok_or(action)?;
    std::fs::create_dir_all(path.parent().ok_or(action)?).map_err(|_| action)?;
    let raw = value
        .as_ref()
        .map(|v| json!({ "image": STANDARD.encode(&v.bytes), "opacity": v.opacity }))
        .unwrap_or(Value::Null);
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, raw.to_string())
        .and_then(|_| std::fs::rename(&temporary, &path))
        .map_err(|_| action)?;
    *store.write().unwrap() = value;
    Ok(())
}

async fn read_image(path: PathBuf) -> Result<Background, ()> {
    use tokio::io::AsyncReadExt;
    let file = tokio::fs::File::open(path).await.map_err(|_| ())?;
    let mut bytes = Vec::new();
    file.take(4 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| ())?;
    decode(bytes)
}

fn finish_upload(
    store: &RwLock<Option<Background>>,
    path: Option<PathBuf>,
    image: Result<Background, ()>,
) -> Result<(), ActionError> {
    let image = image.map_err(|_| ActionError::Open)?;
    save(store, path, Some(image), ActionError::Open)
}
/// What the main pane shows over the backdrop, as the web's `Scene`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scene {
    /// An empty chat: the composer alone, the art at full strength under a vignette, or a
    /// calm dotted field without art.
    Empty,
    /// A chat with messages: the art fades to a trace behind a flat reading column.
    Chat,
    /// Another view (dashboard, schedules, an editor tab): the faded art only.
    Panel,
}

/// The scene for the main pane: another view, a chat with something to read, or an empty chat.
pub(crate) fn scene(panel: bool, has_messages: bool) -> Scene {
    if panel {
        Scene::Panel
    } else if has_messages {
        Scene::Chat
    } else {
        Scene::Empty
    }
}

/// How long the art takes to fade, and the reading column to come in.
pub(crate) const FADE: std::time::Duration = std::time::Duration::from_millis(420);
/// The faded art keeps this share of its strength, as the web's `* .12`.
const FADED: f32 = 0.12;
/// The faded art keeps this share of its colour, as the web's `saturate(.3)`.
const SATURATION: f32 = 0.3;

/// The backdrop under the main pane. `fade` runs from 0 (an empty chat's look) to 1 (faded),
/// so a view can animate between them; `column` is the chat's reading width, if it has one.
pub(crate) fn backdrop(scene: Scene, fade: f32, column: Option<f32>, theme: Theme) -> Div {
    let layer = div().absolute().inset_0().overflow_hidden();
    let Some(art) = state().read().unwrap().clone() else {
        return if scene == Scene::Empty {
            layer.child(dots(theme))
        } else {
            layer
        };
    };
    let fade = fade.clamp(0., 1.);
    let corner = px(crate::theme::RADIUS_PANEL - 1.);
    // `saturate(s)` is the colour image at `s` over its grey copy at `1 - s`. At strength `a`
    // that is the grey layer at `a(1 - s) / (1 - a s)` and the colour layer at `a s` above it.
    let strength = f32::from(art.opacity) / 100. * (1. - (1. - FADED) * fade);
    let saturation = 1. - (1. - SATURATION) * fade;
    let colour = strength * saturation;
    let grey = if colour < 1. {
        strength * (1. - saturation) / (1. - colour)
    } else {
        0.
    };
    let picture = |grayscale: bool, opacity: f32| {
        div().absolute().inset_0().opacity(opacity).child(
            img(art.image.clone())
                .size_full()
                .rounded(corner)
                .grayscale(grayscale)
                .object_fit(ObjectFit::Cover),
        )
    };
    layer
        .when(grey > 0., |layer| layer.child(picture(true, grey)))
        .child(picture(false, colour))
        // The vignette fades the art into the panel; it lifts as the art fades.
        .when(fade < 1., |layer| {
            layer.child(
                div().absolute().inset_0().opacity(1. - fade).child(
                    img(vignette(theme.bg))
                        .size_full()
                        .rounded(corner)
                        .object_fit(ObjectFit::Fill),
                ),
            )
        })
        .when_some(column.filter(|_| scene == Scene::Chat), |layer, width| {
            layer.child(reading_column(width, fade, theme))
        })
}

/// A flat column the colour of the panel under the transcript, feathered over 48px each side.
fn reading_column(width: f32, opacity: f32, theme: Theme) -> Div {
    let feather = |angle| {
        div()
            .flex_none()
            .w(px(48.))
            .h_full()
            .bg(gpui::linear_gradient(
                angle,
                gpui::linear_color_stop(theme.bg.opacity(0.), 0.),
                gpui::linear_color_stop(theme.bg, 1.),
            ))
    };
    div()
        .absolute()
        .inset_0()
        .flex()
        .justify_center()
        .opacity(opacity)
        .child(
            div()
                .flex()
                .h_full()
                .w(px(width + 96.))
                .max_w_full()
                .child(feather(90.))
                .child(div().flex_1().h_full().bg(theme.bg))
                .child(feather(270.)),
        )
}

/// The web's dotted field: a dot every 16px, faded out toward the edges.
fn dots(theme: Theme) -> impl IntoElement {
    let colour = theme.text;
    gpui::canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let step = px(16.);
            let size = px(1.6);
            let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let centre = bounds.center();
            let mut y = bounds.origin.y;
            while y <= bounds.bottom() {
                let mut x = bounds.origin.x;
                while x <= bounds.right() {
                    let alpha = dot_alpha(
                        f32::from(x - centre.x) / width,
                        f32::from(y - centre.y) / height,
                    );
                    if alpha > 0. {
                        window.paint_quad(gpui::quad(
                            Bounds::centered_at(point(x, y), gpui::size(size, size)),
                            size / 2.,
                            colour.opacity(alpha),
                            px(0.),
                            gpui::transparent_black(),
                            Default::default(),
                        ));
                    }
                    x += step;
                }
                y += step;
            }
        },
    )
    .absolute()
    .inset_0()
}

/// A dot's alpha at an offset from the centre, as fractions of the pane: text at 9 %, under
/// the web's `radial-gradient(ellipse 60% 55%, black 0%, transparent 75%)` mask.
fn dot_alpha(dx: f32, dy: f32) -> f32 {
    let distance = ((dx / 0.6).powi(2) + (dy / 0.55).powi(2)).sqrt();
    0.09 * (1. - distance / 0.75).max(0.)
}

/// The art's mask, `radial-gradient(ellipse 80% 75% at 50% 42%, black 30%, rgb(0 0 0 / .55)
/// 70%, transparent 100%)`, at a point given as fractions of the pane.
fn art_mask(x: f32, y: f32) -> f32 {
    let distance = (((x - 0.5) / 0.8).powi(2) + ((y - 0.42) / 0.75).powi(2)).sqrt();
    if distance <= 0.3 {
        1.
    } else if distance <= 0.7 {
        1. - 0.45 * (distance - 0.3) / 0.4
    } else {
        (0.55 * (1. - (distance - 0.7) / 0.3)).max(0.)
    }
}

/// The mask drawn the other way round: the panel colour wherever the art should fade. GPUI
/// has no masks, so this small image is stretched over the art. One is kept per colour.
fn vignette(colour: Hsla) -> Arc<RenderImage> {
    const WIDTH: u32 = 160;
    const HEIGHT: u32 = 120;
    static CACHE: OnceLock<RwLock<Option<(Hsla, Arc<RenderImage>)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| RwLock::new(None));
    if let Some((cached, image)) = cache.read().unwrap().as_ref() {
        if *cached == colour {
            return image.clone();
        }
    }
    let rgba = gpui::Rgba::from(colour);
    let channel = |value: f32| (value.clamp(0., 1.) * 255.).round() as u8;
    // GPUI's frames are BGRA.
    let pixels = image::RgbaImage::from_fn(WIDTH, HEIGHT, |x, y| {
        let mask = art_mask(
            (x as f32 + 0.5) / WIDTH as f32,
            (y as f32 + 0.5) / HEIGHT as f32,
        );
        image::Rgba([
            channel(rgba.b),
            channel(rgba.g),
            channel(rgba.r),
            channel(1. - mask),
        ])
    });
    let image = Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]));
    *cache.write().unwrap() = Some((colour, image.clone()));
    image
}

const PRESETS: [(&str, Option<&[u8]>); 4] = [
    ("Plain", None),
    (
        "Red Fuji",
        Some(include_bytes!("../../../assets/backgrounds/red-fuji.webp")),
    ),
    (
        "Plum garden",
        Some(include_bytes!(
            "../../../assets/backgrounds/plum-garden.webp"
        )),
    ),
    ("Your picture", None),
];

fn preset_image(index: usize) -> Option<Arc<Image>> {
    static IMAGES: OnceLock<[Option<Arc<Image>>; 4]> = OnceLock::new();
    IMAGES.get_or_init(|| {
        PRESETS.map(|(_, bytes)| {
            bytes.map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Webp, bytes.to_vec())))
        })
    })[index]
        .clone()
}

pub(super) fn render(error: Option<ActionError>, theme: Theme, cx: &mut Context<Settings>) -> Div {
    let value = state().read().unwrap().clone();
    let mut tiles = div().flex().gap(px(8.));
    for (index, (title, bytes)) in PRESETS.into_iter().enumerate() {
        let selected = match (index, &value, bytes) {
            (0, None, _) => true,
            (_, Some(saved), Some(bytes)) => saved.bytes.as_slice() == bytes,
            (3, Some(saved), None) => !PRESETS
                .iter()
                .filter_map(|(_, bytes)| *bytes)
                .any(|bytes| saved.bytes.as_slice() == bytes),
            _ => false,
        };
        let preview = div()
            .h(px(64.))
            .w_full()
            .rounded(px(6.))
            .overflow_hidden()
            .border_1()
            .border_color(if selected { theme.accent } else { theme.line })
            .bg(theme.bg)
            .flex()
            .items_center()
            .justify_center()
            .when_some(preset_image(index), |preview, image| {
                preview.child(img(image).size_full().object_fit(ObjectFit::Cover))
            })
            .when(index == 3, |preview| {
                preview.child(icons::icon(icons::PLUS, px(14.), theme.secondary))
            });
        tiles = tiles.child(
            div()
                .id(("background-preset", index))
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(6.))
                .cursor_pointer()
                .text_size(px(12.))
                .text_color(if selected {
                    theme.text
                } else {
                    theme.secondary
                })
                .hover(move |tile| tile.text_color(theme.text))
                .child(preview)
                .child(title)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if index == 3 {
                        this.background_error = None;
                        choose(this.page_opened, cx);
                        cx.notify();
                    } else {
                        let result = match bytes {
                            Some(bytes) => finish_upload(state(), file(), decode(bytes.to_vec())),
                            None => save(state(), file(), None, ActionError::Remove),
                        };
                        apply(this, result, cx);
                    }
                })),
        );
    }
    let mut slot = div().p(px(13.)).child(tiles);
    if let Some(value) = value.clone() {
        slot = slot.child(
            div()
                .relative()
                .mt(px(10.))
                .h(px(150.))
                .mb(px(10.))
                .rounded(px(8.))
                .overflow_hidden()
                .child(
                    img(value.image)
                        .size_full()
                        .object_fit(ObjectFit::Cover)
                        .opacity(f32::from(value.opacity) / 100.),
                )
                .child(div().absolute().right(px(10.)).bottom(px(10.)).child(
                    outline_button("remove-chat-background", "Remove", theme).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            apply(this, save(state(), file(), None, ActionError::Remove), cx);
                        }),
                    ),
                )),
        );
        if error == Some(ActionError::Remove) {
            slot = slot.child(alert(ActionError::Remove.message().into(), theme).pb(px(8.)));
        }
    }
    if error == Some(ActionError::Open) {
        slot = slot.child(alert(ActionError::Open.message().into(), theme).mt(px(8.)));
    }
    let mut card = card(theme).child(slot);
    if let Some(value) = value {
        let mut opacity = segments(theme);
        for amount in [10, 30, 50, 75, 100] {
            opacity = opacity.child(
                segment(
                    ("background-opacity", amount as usize),
                    &format!("{amount}%"),
                    value.opacity == amount,
                    theme,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let mut value = state().read().unwrap().clone();
                    if let Some(value) = value.as_mut() {
                        value.opacity = amount;
                    }
                    apply(this, save(state(), file(), value, ActionError::Opacity), cx);
                })),
            );
        }
        card = card.child(
            row(theme, true)
                .border_t_1()
                .border_color(theme.line)
                .child(row_text("Opacity", "", theme))
                .child(opacity),
        );
        if error == Some(ActionError::Opacity) {
            card = card.child(
                alert(ActionError::Opacity.message().into(), theme)
                    .px(px(12.))
                    .pb(px(8.)),
            );
        }
    }
    card
}

fn apply(this: &mut Settings, result: Result<(), ActionError>, cx: &mut Context<Settings>) {
    this.background_error = result.err();
    if result.is_ok() {
        cx.refresh_windows();
    }
    cx.notify();
}

fn choose(opened: std::time::Instant, cx: &mut Context<Settings>) {
    let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("Choose image or GIF".into()),
    });
    cx.spawn(async move |this, cx| {
        let image = match picked.await {
            Ok(Ok(Some(paths))) => {
                let Some(path) = paths.into_iter().next() else {
                    return;
                };
                let Ok(pending) = this.update(cx, |_, cx| crate::net::spawn(cx, read_image(path)))
                else {
                    return;
                };
                pending.await
            }
            Ok(Ok(None)) => return,
            _ => Err(()),
        };
        let _ = this.update(cx, |this, cx| {
            let result = finish_upload(state(), file(), image);
            if this.page_opened == opened {
                apply(this, result, cx);
            } else if result.is_ok() {
                cx.refresh_windows();
            }
        });
    })
    .detach();
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn failed_open_keeps_image_and_reports_only_the_picker_error() {
        let old = b"GIF89a".to_vec();
        let store = RwLock::new(Some(decode(old.clone()).unwrap()));
        let path = std::env::current_exe().unwrap().join("missing.gif");
        let error = finish_upload(&store, None, read_image(path).await).unwrap_err();
        assert_eq!(error, ActionError::Open);
        assert_eq!(store.read().unwrap().as_ref().unwrap().bytes, old);
    }

    #[test]
    fn failed_opacity_write_keeps_old_image_and_opacity() {
        let old = decode(b"GIF89a".to_vec()).unwrap();
        let store = RwLock::new(Some(old.clone()));
        let next = Background { opacity: 75, ..old };
        let path = std::env::current_exe()
            .unwrap()
            .join("desktop-background.json");
        assert_eq!(
            save(&store, Some(path), Some(next), ActionError::Opacity),
            Err(ActionError::Opacity)
        );
        assert_eq!(store.read().unwrap().as_ref().unwrap().opacity, 30);
    }

    #[test]
    fn only_bounded_local_raster_images_are_accepted() {
        for bytes in [
            b"<svg/>".to_vec(),
            b"https://example.com/image.png".to_vec(),
            vec![0; 4 * 1024 * 1024 + 1],
        ] {
            assert!(decode(bytes).is_err());
        }
        for bytes in [
            b"GIF89a".to_vec(),
            b"\x89PNG\r\n\x1a\n".to_vec(),
            b"\xff\xd8\xff".to_vec(),
            b"RIFF0000WEBP".to_vec(),
        ] {
            assert!(decode(bytes).is_ok());
        }
    }
    #[test]
    fn an_empty_chat_a_conversation_and_other_views_get_their_own_scene() {
        assert_eq!(scene(false, false), Scene::Empty);
        assert_eq!(scene(false, true), Scene::Chat);
        assert_eq!(scene(true, false), Scene::Panel);
        assert_eq!(scene(true, true), Scene::Panel);
    }
    #[test]
    fn the_masks_follow_the_web_gradients() {
        assert_eq!(art_mask(0.5, 0.42), 1.);
        // 70 % of the way out along the width keeps .55 of the art.
        assert!((art_mask(0.5 + 0.8 * 0.7, 0.42) - 0.55).abs() < 1e-5);
        assert!(art_mask(0.5 + 0.8, 0.42) < 1e-5);
        assert_eq!(art_mask(-0.5, 0.42), 0.);
        assert!((dot_alpha(0., 0.) - 0.09).abs() < 1e-6);
        assert!(dot_alpha(0.6 * 0.75, 0.) < 1e-6);
    }
}

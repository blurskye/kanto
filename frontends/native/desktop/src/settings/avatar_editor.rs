//! Shared picture controls for agent and bot settings.
use super::decode;
use crate::theme::{px, Theme};
use gpui::{
    div, prelude::*, AnimationExt, AnyElement, ClickEvent, Context, ObjectFit, Render, Window,
};
use std::io::Read;

pub(crate) fn portrait(icon: &str, name: &str, large: bool, theme: Theme) -> gpui::Div {
    let size = if large { 104. } else { 30. };
    let picture = kanto_contracts::avatars::raster(icon)
        .then(|| decode(icon))
        .flatten();
    div()
        .size(px(size))
        .flex_none()
        .rounded_full()
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
        .bg(if large { theme.panel } else { theme.raised })
        .when(large, |s| {
            s.border_1().border_color(theme.line).text_size(px(36.))
        })
        .when(!large, |s| s.text_size(px(13.)).text_color(theme.secondary))
        .child(match picture {
            Some(image) => gpui::img(image)
                .size_full()
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
            None => name
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_default()
                .into_any_element(),
        })
}

pub(crate) struct Controls<T> {
    pub(crate) has_picture: bool,
    pub(crate) busy: bool,
    pub(crate) saving: bool,
    pub(crate) rejected: bool,
    pub(crate) upload: fn(&mut T, &mut Context<T>),
    pub(crate) remove: fn(&mut T, &mut Context<T>),
    pub(crate) shuffle: Option<fn(&mut T, &mut Context<T>)>,
}

impl<T: 'static> Controls<T> {
    pub(crate) fn render(
        self,
        preview: impl IntoElement,
        theme: Theme,
        cx: &mut Context<T>,
    ) -> impl IntoElement {
        let Self {
            has_picture,
            busy,
            saving,
            rejected,
            upload,
            remove,
            shuffle,
        } = self;
        let enabled = !busy && !saving;
        let camera = div()
            .absolute()
            .bottom(px(-3.))
            .right(px(-3.))
            .size(px(34.))
            .rounded_full()
            .border_3()
            .border_color(theme.raised)
            .bg(theme.panel)
            .flex()
            .items_center()
            .justify_center()
            .when(enabled, |s| {
                s.group_hover("avatar-upload", move |s| s.bg(theme.hover))
            })
            .child(glyph(busy, theme));
        let upload = div()
            .id("avatar-upload")
            .group("avatar-upload")
            .relative()
            .size_full()
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .when(enabled, |s| {
                s.cursor_pointer()
                    .active(move |s| s.opacity(0.85))
                    .on_click(cx.listener(move |page, _: &ClickEvent, _, cx| upload(page, cx)))
            })
            .tooltip(|_, cx| cx.new(|_| Tooltip("Change avatar")).into())
            .child(preview)
            .child(camera);
        let mut face = div().relative().size(px(104.)).child(upload);
        if let Some(shuffle) = shuffle.filter(|_| !has_picture) {
            let normal = theme.panel;
            let hover = if enabled { theme.hover } else { normal };
            face = face.child(
                crate::motion::feedback(
                    div()
                        .id("avatar-shuffle")
                        .absolute()
                        .bottom(px(-3.))
                        .left(px(-3.))
                        .size(px(34.))
                        .border_color(theme.raised)
                        .border_3()
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(enabled, |s| s.cursor_pointer())
                        .tooltip(|_, cx| cx.new(|_| Tooltip("New look")).into())
                        .child(crate::icons::icon(
                            crate::icons::LU_DICES,
                            px(17.),
                            theme.text,
                        )),
                    normal,
                    hover,
                    hover,
                    theme.motion,
                )
                .when(enabled, |s| {
                    s.focus_border(theme.text)
                        .on_click(cx.listener(move |page, _: &ClickEvent, _, cx| shuffle(page, cx)))
                }),
            );
        }
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.))
            .child(face)
            .when(has_picture, |s| {
                s.child(
                    crate::settings::layout::outline_button(
                        "avatar-remove",
                        "Remove avatar",
                        theme,
                    )
                    .min_w_0()
                    .px(px(8.))
                    .border_color(gpui::transparent_black())
                    .text_color(theme.secondary)
                    .when(enabled, |s| {
                        s.on_click(cx.listener(move |page, _: &ClickEvent, _, cx| remove(page, cx)))
                    }),
                )
            })
            .when(rejected, |s| {
                s.child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme.danger)
                        .child("Choose an image file."),
                )
            })
    }
}

struct Tooltip(&'static str);
impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().px(px(6.)).py(px(4.)).text_size(px(11.)).child(self.0)
    }
}

fn glyph(busy: bool, theme: Theme) -> AnyElement {
    let icon = gpui::svg()
        .path(if busy {
            crate::icons::LU_LOADER
        } else {
            crate::icons::AVATAR_CAMERA
        })
        .size(px(19.))
        .text_color(theme.text);
    if busy && theme.motion {
        icon.with_animation(
            "avatar-picture-busy",
            gpui::Animation::new(std::time::Duration::from_secs(1)).repeat(),
            |icon, turn| {
                icon.with_transformation(gpui::Transformation::rotate(gpui::percentage(turn)))
            },
        )
        .into_any_element()
    } else {
        icon.into_any_element()
    }
}

/// Prompt for a picture and convert it off the UI thread. Cancellation leaves the draft alone.
pub(crate) fn choose<T: 'static>(
    cx: &mut Context<T>,
    complete: impl FnOnce(&mut T, Option<Result<String, ()>>, &mut Context<T>) + 'static,
) {
    let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: None,
    });
    cx.spawn(async move |this, cx| {
        let result = match picked.await {
            Ok(Ok(Some(paths))) => match paths.into_iter().next() {
                Some(path) => Some(
                    cx.background_executor()
                        .spawn(async move {
                            let file = std::fs::File::open(path).map_err(|_| ())?;
                            let mut bytes = Vec::new();
                            file.take(512 * 1024 * 1024 + 1)
                                .read_to_end(&mut bytes)
                                .map_err(|_| ())?;
                            if bytes.len() > 512 * 1024 * 1024 {
                                return Err(());
                            }
                            convert(&bytes)
                        })
                        .await,
                ),
                None => None,
            },
            Ok(Ok(None)) => None,
            _ => Some(Err(())),
        };
        this.update(cx, move |page, cx| complete(page, result, cx))
            .ok();
    })
    .detach();
}

use base64::Engine as _;
use image::{ImageDecoder, Pixel};

fn convert(bytes: &[u8]) -> Result<String, ()> {
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| ())?;
    let mut decoder = reader.into_decoder().map_err(|_| ())?;
    let orientation = decoder.orientation().map_err(|_| ())?;
    let mut image = image::DynamicImage::from_decoder(decoder).map_err(|_| ())?;
    image.apply_orientation(orientation);
    let edge = image.width().min(image.height());
    if edge == 0 {
        return Err(());
    }
    let image = image
        .crop_imm(
            (image.width() - edge) / 2,
            (image.height() - edge) / 2,
            edge,
            edge,
        )
        .resize_exact(
            kanto_contracts::avatars::EDGE,
            kanto_contracts::avatars::EDGE,
            image::imageops::FilterType::Triangle,
        )
        .to_rgba8();
    let mut output = image::RgbaImage::from_pixel(128, 128, image::Rgba([238, 238, 238, 255]));
    for (x, y, pixel) in image.enumerate_pixels() {
        output.get_pixel_mut(x, y).blend(pixel);
    }
    let output = image::DynamicImage::ImageRgba8(output).to_rgb8();
    for quality in [75, 50, 30] {
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, quality)
            .encode_image(&output)
            .map_err(|_| ())?;
        let value = format!(
            "data:image/jpeg;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        );
        if kanto_contracts::avatars::raster(&value) {
            return Ok(value);
        }
    }
    Err(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn photograph_is_a_bounded_square_jpeg() {
        let image = image::RgbImage::from_fn(600, 400, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 90])
        });
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        let value = convert(bytes.get_ref()).unwrap();
        assert!(value.starts_with("data:image/jpeg;base64,") && value.len() < 16 * 1024);
        let jpeg = base64::engine::general_purpose::STANDARD
            .decode(value.split_once(',').unwrap().1)
            .unwrap();
        assert_eq!(
            image::load_from_memory(&jpeg)
                .unwrap()
                .to_rgb8()
                .dimensions(),
            (128, 128)
        );
    }
    #[test]
    fn non_image_is_rejected() {
        assert!(convert(b"not an image").is_err());
    }
}

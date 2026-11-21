//! Checks profile images for supported formats, size limits and valid image data.
//! `validate` checks PNG or JPEG data URLs, and `valid_profile_icon` also accepts
//! short text icons.
//! It does not save profiles; the caller owns profile changes and persistence.
use anyhow::Result;

pub fn validate(value: &str) -> Result<()> {
    kanto_platform::avatar::validate_saved(value)
}
/// Old short icon labels remain data, but only validated rasters render as images.
pub fn valid_profile_icon(value: &str) -> bool {
    if value.starts_with("data:") {
        validate(value).is_ok()
    } else {
        value.len() <= 256
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use std::io::Cursor;
    #[test]
    fn accepts_real_small_pixels_not_markup_urls_or_decoder_bombs() {
        let mut bytes = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(128, 128)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let url = format!(
            "data:image/png;base64,{}",
            STANDARD.encode(bytes.into_inner())
        );
        assert!(validate(&url).is_ok());
        for invalid in [
            "https://example.org/photo.png",
            "data:image/svg+xml;base64,PHN2Zz4=",
            "data:image/png;base64,eA==",
        ] {
            assert!(validate(invalid).is_err());
        }
        let mut bytes = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(129, 128)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        assert!(validate(&format!(
            "data:image/png;base64,{}",
            STANDARD.encode(bytes.into_inner())
        ))
        .is_err());
        assert!(valid_profile_icon(&url));
        assert!(!valid_profile_icon("data:image/svg+xml;base64,PHN2Zz4="));
        assert!(!valid_profile_icon("data:image/png;base64,eA=="));
        assert!(valid_profile_icon("agent"));
        assert!(!valid_profile_icon(&"a".repeat(257)));
    }
}

//! Use Chromium's selected icon. Never fetch a URL supplied by a page or
//! publish a previous document's icon while target metadata catches up.
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::Value;

const PREFIX: &str = "data:image/png;base64,";

#[derive(Debug, PartialEq)]
pub struct Favicon {
    url: String,
    data: String,
}

impl Favicon {
    pub fn from_event(params: &Value) -> Option<Self> {
        let url = params["url"].as_str()?;
        let png = params["png"].as_str()?;
        if url.len() > 2048
            || !(url.starts_with("https://") || url.starts_with("http://"))
            || png.is_empty()
            || png.len() > 48 * 1024 - PREFIX.len()
        {
            return None;
        }
        let bytes = STANDARD.decode(png).ok()?;
        if !bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
            || !bytes.ends_with(b"\0\0\0\0IEND\xaeB`\x82")
        {
            return None;
        }
        for offset in [16, 20] {
            let size = u32::from_be_bytes(bytes.get(offset..offset + 4)?.try_into().ok()?);
            if !(1..=64).contains(&size) {
                return None;
            }
        }
        Some(Self {
            url: url.into(),
            data: format!("{PREFIX}{png}"),
        })
    }

    pub fn for_page(&self, url: &str) -> Option<&str> {
        (self.url == url).then_some(&self.data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn icon_cannot_cross_navigation_or_expand_into_a_large_bitmap() {
        let url = "https://example.org/a";
        let png = "iVBORw0KGgoAAAANSUhEUgAAABAAAAAQCAIAAACQkWg2AAAAFklEQVR4nGNQOlNOEmIY1TCqYfhqAAB2DmUQurvG5gAAAABJRU5ErkJggg==";
        let mut event = json!({"url":url, "png":png});
        let icon = Favicon::from_event(&event).unwrap();
        assert!(icon.for_page(url).unwrap().starts_with(PREFIX));
        assert_eq!(icon.for_page("https://example.org/b"), None);
        let mut bytes = STANDARD.decode(png).unwrap();
        bytes[16..20].copy_from_slice(&65535u32.to_be_bytes());
        event["png"] = json!(STANDARD.encode(bytes));
        assert!(Favicon::from_event(&event).is_none());
        event["png"] = json!("");
        assert!(Favicon::from_event(&event).is_none());
    }
}

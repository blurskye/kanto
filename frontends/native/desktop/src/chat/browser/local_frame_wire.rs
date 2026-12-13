use kanto_contracts::browser::BrowserVideoScroll;
use kanto_platform::browser_capture::{ScrollStamp, SCROLL_BLOCK};

pub(super) fn parse_nonce(text: &str) -> Option<[u8; 16]> {
    let mut nonce = [0u8; 16];
    if text.len() != 32 {
        return None;
    }
    for (index, byte) in nonce.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(2 * index..2 * index + 2)?, 16).ok()?;
    }
    Some(nonce)
}

pub(super) fn u16_at(bytes: &[u8], at: usize) -> u32 {
    u32::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]))
}
pub(super) fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap_or_default())
}
pub(super) fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap_or_default())
}

/// The engine sends the same length-prefixed stamp as video, then the viewport in
/// window pixels. Keeping them together matters when a resize is in flight.
pub(super) fn scroll(bytes: &[u8], size: (u32, u32)) -> Option<BrowserVideoScroll> {
    let length = u16_at(bytes.get(..2)?, 0) as usize;
    let (stamp, viewport) = bytes.get(2..)?.split_at_checked(length)?;
    if length < SCROLL_BLOCK || viewport.len() != 8 {
        return None;
    }
    let y = i32::from_le_bytes(viewport[..4].try_into().ok()?);
    let rows = u32_at(viewport, 4);
    ScrollStamp::parse(stamp)?.scroll(size, (y, rows))
}

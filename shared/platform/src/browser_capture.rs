//! The shared clock and scroll metadata of an AgentFox capture.

use kanto_contracts::browser::{BrowserPageScroll, BrowserVideoScroll};

/// Microseconds on the same system-wide clock as the engine's capture and input stamps.
#[cfg(unix)]
pub fn monotonic_micros() -> u64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: clock_gettime writes only to the timespec it is given.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    now.tv_sec as u64 * 1_000_000 + now.tv_nsec as u64 / 1_000
}

/// Microseconds on QueryPerformanceCounter, the engine's system-wide clock on Windows.
#[cfg(windows)]
pub fn monotonic_micros() -> u64 {
    use std::sync::OnceLock;
    use windows_sys::Win32::System::Performance::{
        QueryPerformanceCounter, QueryPerformanceFrequency,
    };

    static FREQUENCY: OnceLock<i64> = OnceLock::new();
    let frequency = *FREQUENCY.get_or_init(|| {
        let mut frequency = 0;
        // SAFETY: the out pointer is writable.
        unsafe { QueryPerformanceFrequency(&mut frequency) };
        frequency
    });
    let mut count = 0;
    // SAFETY: the out pointer is writable.
    if unsafe { QueryPerformanceCounter(&mut count) } == 0 || frequency <= 0 {
        return 0;
    }
    (i128::from(count) * 1_000_000 / i128::from(frequency)) as u64
}

/// Flags, nine f32 values and the i32 source rectangle.
pub const SCROLL_BLOCK: usize = 53;

fn f32_at(bytes: &[u8], at: usize) -> Option<f64> {
    let value = f32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?);
    value.is_finite().then_some(f64::from(value))
}

fn i32_at(bytes: &[u8], at: usize) -> Option<i32> {
    Some(i32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// Where the engine's root page was scrolled in one picture (engine patch 0024): CSS
/// pixels, and the window rectangle the picture shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollStamp {
    valid: bool,
    remote: bool,
    snap: bool,
    hidden_x: bool,
    hidden_y: bool,
    zoom: f64,
    /// x, y, destination x, y, range min x, y, max x, y.
    values: [f64; 8],
    pub source: [i32; 4],
}

impl ScrollStamp {
    pub fn parse(block: &[u8]) -> Option<Self> {
        if block.len() < SCROLL_BLOCK {
            return None;
        }
        let flags = block[0];
        let zoom = f32_at(block, 1)?;
        let mut values = [0.0; 8];
        for (index, value) in values.iter_mut().enumerate() {
            *value = f32_at(block, 5 + 4 * index)?;
        }
        let mut source = [0; 4];
        for (index, value) in source.iter_mut().enumerate() {
            *value = i32_at(block, 37 + 4 * index)?;
        }
        Some(Self {
            valid: flags & 1 != 0,
            remote: flags & 2 != 0,
            snap: flags & 8 != 0,
            hidden_x: flags & 16 != 0,
            hidden_y: flags & 32 != 0,
            zoom,
            values,
            source,
        })
    }

    /// In picture pixels, for a `width` x `height` picture. None when the picture is of
    /// a crop no longer known, so a viewer shows it whole.
    pub fn scroll(
        &self,
        (width, height): (u32, u32),
        (page_y, page_rows): (i32, u32),
    ) -> Option<BrowserVideoScroll> {
        let [_, source_y, source_width, source_height] = self.source;
        if source_width <= 0 || source_height <= 0 || width == 0 || height == 0 {
            return None;
        }
        let scale = f64::from(height) / f64::from(source_height);
        let above = ((f64::from(page_y) - f64::from(source_y)) * scale).round();
        let rows = (f64::from(page_rows) * scale).round();
        if rows < 1.0 || above < 0.0 || above + rows > f64::from(height) + 1.0 {
            return None;
        }
        let above = above as u32;
        let below = height.saturating_sub(above + rows as u32);
        let overscan = self.remote && (page_y != source_y || source_height as u32 != page_rows);
        let zoom = self.zoom * scale;
        let page = (self.valid && zoom > 0.0).then(|| {
            let [x, y, to_x, to_y, min_x, min_y, max_x, max_y] =
                self.values.map(|value| value * zoom);
            BrowserPageScroll {
                x,
                y,
                to_x,
                to_y,
                min_x,
                min_y,
                max_x,
                max_y,
                snap: self.snap,
                locked_x: self.hidden_x,
                locked_y: self.hidden_y,
            }
        });
        Some(BrowserVideoScroll {
            above,
            below,
            overscan,
            page,
        })
    }
}

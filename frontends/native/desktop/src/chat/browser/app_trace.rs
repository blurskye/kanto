//! Latency checks only. When `KANTO_BROWSER_APP_TRACE` names a file, the live browser
//! notes there, one JSON line each, when page input left this window, when each live
//! picture arrived (`received_picture`), was taken to show with the decoding pipeline's
//! counts so far (`taken_picture`), and drawn into the scene (`picture`). It also notes
//! when platform draw returns (`submitted`) and compositor feedback (`presented`).
//! Also records the page area, encoder, decoder and renderer. Times use the shared
//! monotonic clock, so they line up across processes.
use gpui::{canvas, prelude::*, AnyElement, Bounds, Pixels, Window};
use kanto_contracts::browser::{
    BrowserInputEvent, BrowserVideoEncoder, BrowserVideoTiming, FrameCopies,
};
use kanto_live::{stats::Stats, DecoderKind};
pub(super) use kanto_platform::browser_capture::monotonic_micros as now;
use serde_json::json;
use std::{
    fs::File,
    io::Write,
    sync::{Mutex, OnceLock},
};

struct Trace {
    file: File,
    /// The page's area as last noted, so it is noted again only when it moves.
    area: Option<[i64; 6]>,
    /// The decoder as last noted, so it is noted again only when it changes.
    decoder: Option<DecoderKind>,
}

fn trace() -> Option<&'static Mutex<Trace>> {
    static TRACE: OnceLock<Option<Mutex<Trace>>> = OnceLock::new();
    TRACE
        .get_or_init(|| {
            let path = std::env::var_os("KANTO_BROWSER_APP_TRACE")?;
            let file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .ok()?;
            Some(Mutex::new(Trace {
                file,
                area: None,
                decoder: None,
            }))
        })
        .as_ref()
}

pub(super) fn enabled() -> bool {
    trace().is_some()
}

fn write(line: &serde_json::Value) {
    if let Some(trace) = trace() {
        let mut trace = trace.lock().unwrap_or_else(|e| e.into_inner());
        let _ = writeln!(trace.file, "{line}");
    }
}

/// The kind of a live input event, as the trace names it.
pub(super) fn kind(event: &BrowserInputEvent) -> &'static str {
    match event {
        BrowserInputEvent::Move { .. } => "move",
        BrowserInputEvent::Button { down: true, .. } => "press",
        BrowserInputEvent::Button { down: false, .. } => "release",
        BrowserInputEvent::Wheel { .. } => "wheel",
        BrowserInputEvent::Key { down: true, .. } => "key",
        BrowserInputEvent::Key { down: false, .. } => "key_up",
        BrowserInputEvent::Text { .. } => "text",
    }
}

/// Notes a live input event that left at `sent`, the stamp it carries to the runtime.
pub(super) fn input(kind: &str, sent: u64) {
    write(&json!({ "input": { "kind": kind, "sent": sent } }));
}

/// Notes the decoder drawing the live picture, and how its pictures reach the window,
/// when it starts or changes, as on a fall back from the video hardware to software.
pub(super) fn decoder(kind: DecoderKind) {
    let Some(trace) = trace() else {
        return;
    };
    let mut trace = trace.lock().unwrap_or_else(|e| e.into_inner());
    if trace.decoder == Some(kind) {
        return;
    }
    trace.decoder = Some(kind);
    let line = json!({ "decoder": { "name": kind.name, "hardware": kind.hardware } });
    let _ = writeln!(trace.file, "{line}");
    let copies = FrameCopies {
        path: kind.copies.path.to_owned(),
        gpu_passes: kind.copies.gpu_passes,
        cpu_copies: kind.copies.cpu_copies,
        cpu_convert: kind.copies.cpu_convert,
    };
    let line = json!({ "draw": {
        "decoder": kind.name,
        "hardware": kind.hardware,
        "zero_copy": kind.zero_copy,
        "copies": copies,
    } });
    let _ = writeln!(trace.file, "{line}");
}

/// Notes the encoder the runtime says a stream configuration came from.
pub(super) fn encoder(encoder: &BrowserVideoEncoder) {
    write(&json!({ "encoder": { "name": encoder.name, "hardware": encoder.hardware } }));
}

/// Notes a live picture's part as it arrived, before it queues to decode.
pub(super) fn received(timing: Option<&BrowserVideoTiming>, key: bool, received: u64) {
    write(&json!({ "received_picture": {
        "captured": timing.map(|timing| timing.captured),
        "encoded": timing.map(|timing| timing.encoded),
        "relayed": timing.map(|timing| timing.relayed),
        "received": received,
        "key": key,
    } }));
}

/// Notes a live picture taken to show, with what the decoding pipeline did so far.
pub(super) fn taken(
    timing: Option<&BrowserVideoTiming>,
    received: u64,
    decode_started: u64,
    decoded: u64,
    taken: u64,
    stats: Stats,
) {
    write(&json!({ "taken_picture": {
        "captured": timing.map(|timing| timing.captured),
        "received": received,
        "decode_started": decode_started,
        "decoded": decoded,
        "taken": taken,
        "parts_received": stats.received,
        "parts_decoded": stats.decoded,
        "shown": stats.shown,
        "withheld": stats.withheld,
        "replaced": stats.replaced,
        "stale": stats.stale,
        "key_requests": stats.key_requests,
    } }));
}

/// A live picture on its way to the screen: the engine's times, then this window's.
#[derive(Clone)]
pub(super) struct Picture {
    pub(super) timing: Option<BrowserVideoTiming>,
    pub(super) received: u64,
    pub(super) decode_started: u64,
    pub(super) decoded: u64,
    pub(super) taken: u64,
    pub(super) skipped: u32,
    pub(super) width: u32,
    pub(super) height: u32,
}

#[cfg(target_os = "linux")]
pub(super) fn direct_feedback(picture: &Picture) -> Option<Box<dyn FnOnce(u64) + Send>> {
    let capture = picture.timing.as_ref()?.captured;
    Some(Box::new(move |at| {
        write(&json!({ "presented": { "captured": capture, "at": at } }))
    }))
}

#[cfg(target_os = "linux")]
pub(super) fn direct_submission(picture: Option<&Picture>, at: u64) {
    let Some(picture) = picture else { return };
    let timing = picture.timing.as_ref();
    if let Some(timing) = timing {
        write(&json!({ "submitted": { "captured": timing.captured, "at": at, "direct": true } }));
    }
    write(&json!({ "picture": {
        "captured": timing.map(|timing| timing.captured),
        "encoded": timing.map(|timing| timing.encoded),
        "relayed": timing.map(|timing| timing.relayed),
        "received": picture.received,
        "decode_started": picture.decode_started,
        "decoded": picture.decoded,
        "taken": picture.taken,
        "drawn": at,
        "direct": true,
        "skipped": picture.skipped,
        "width": picture.width,
        "height": picture.height,
    } }));
}

/// While tracing, an element that notes when it is painted the picture as drawn, and
/// where the page shows in the window, in device pixels.
pub(super) fn drawn(picture: Option<Picture>, page: Option<Bounds<Pixels>>) -> Option<AnyElement> {
    if !enabled() {
        return None;
    }
    let element = canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            let drawn = now();
            if let Some(page) = page {
                area(page, window);
            }
            if let Some(picture) = picture {
                let timing = picture.timing.as_ref();
                if let Some(captured) = timing.map(|timing| timing.captured) {
                    window.on_frame_submitted(move || {
                        write(&json!({ "submitted": { "captured": captured, "at": now() } }));
                    });
                    window.on_frame_presented(move |at| {
                        write(&json!({ "presented": { "captured": captured, "at": at } }));
                    });
                }
                write(&json!({ "picture": {
                    "captured": timing.map(|timing| timing.captured),
                    "encoded": timing.map(|timing| timing.encoded),
                    "relayed": timing.map(|timing| timing.relayed),
                    "received": picture.received,
                    "decode_started": picture.decode_started,
                    "decoded": picture.decoded,
                    "taken": picture.taken,
                    "drawn": drawn,
                    "skipped": picture.skipped,
                    "width": picture.width,
                    "height": picture.height,
                } }));
            }
        },
    )
    .absolute()
    .size_full();
    Some(element.into_any_element())
}

fn area(page: Bounds<Pixels>, window: &Window) {
    let Some(trace) = trace() else {
        return;
    };
    let scale = window.scale_factor();
    let device = |value: Pixels| (f32::from(value) * scale).round() as i64;
    let window_size = window.viewport_size();
    let area = [
        device(page.origin.x),
        device(page.origin.y),
        device(page.size.width),
        device(page.size.height),
        device(window_size.width),
        device(window_size.height),
    ];
    let mut trace = trace.lock().unwrap_or_else(|e| e.into_inner());
    if trace.area == Some(area) {
        return;
    }
    if trace.area.is_none() {
        if let Some(gpu) = window.gpu_specs() {
            let line = json!({ "gpu": gpu });
            let _ = writeln!(trace.file, "{line}");
        }
    }
    trace.area = Some(area);
    let [x, y, width, height, window_width, window_height] = area;
    let line = json!({ "area": {
        "x": x,
        "y": y,
        "width": width,
        "height": height,
        "windowWidth": window_width,
        "windowHeight": window_height,
    } });
    let _ = writeln!(trace.file, "{line}");
}

//! Wall-clock timestamps for every target.
//!
//! `std::time::SystemTime::now()` panics on wasm32-unknown-unknown ("time not
//! implemented on this platform"), so browser builds read the JS clock instead.

/// Unix seconds.
#[cfg(target_arch = "wasm32")]
pub(crate) fn now_seconds() -> i64 {
    (js_sys::Date::now() / 1000.0) as i64
}
/// Unix seconds.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn now_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_secs() as i64)
        .unwrap_or(0)
}

/// Monotonic-ish nanosecond stamp for identifiers.
#[cfg(target_arch = "wasm32")]
pub(crate) fn now_nanos() -> u128 {
    (js_sys::Date::now() as u128) * 1_000_000
}
/// Monotonic-ish nanosecond stamp for identifiers.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn now_nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0)
}

/// Minutes the local clock is ahead of UTC at `at` (unix seconds). Zero where
/// the platform gives no time zone (server rendering, tests).
#[cfg(target_arch = "wasm32")]
pub(crate) fn utc_offset_minutes(at: i64) -> i32 {
    let date = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(at as f64 * 1000.0));
    -(date.get_timezone_offset() as i32)
}
/// Minutes the local clock is ahead of UTC at `at` (unix seconds).
#[cfg(all(target_os = "linux", feature = "webview", not(feature = "server")))]
pub(crate) fn utc_offset_minutes(at: i64) -> i32 {
    gio::glib::DateTime::from_unix_local(at)
        .map(|time| time.utc_offset().as_minutes() as i32)
        .unwrap_or(0)
}
/// Minutes the local clock is ahead of UTC; unknown here, so zero.
#[cfg(not(any(
    target_arch = "wasm32",
    all(target_os = "linux", feature = "webview", not(feature = "server"))
)))]
pub(crate) fn utc_offset_minutes(_at: i64) -> i32 {
    0
}

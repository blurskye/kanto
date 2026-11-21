//! Bounded, content-free diagnostics for native interaction failures.
pub(crate) fn media(message: impl AsRef<str>) {
    let message = message.as_ref();
    #[cfg(target_os = "android")]
    {
        #[link(name = "log")]
        unsafe extern "C" {
            fn __android_log_write(
                priority: i32,
                tag: *const std::ffi::c_char,
                text: *const std::ffi::c_char,
            ) -> i32;
        }
        // Callers supply lifecycle/range counters, never names, URLs or secrets.
        let end = message.floor_char_boundary(message.len().min(2048));
        if let Ok(text) = std::ffi::CString::new(&message[..end]) {
            // Both pointers are valid NUL-terminated strings for this call.
            unsafe {
                __android_log_write(4, c"KantoMedia".as_ptr(), text.as_ptr());
            }
        }
    }
    #[cfg(not(target_os = "android"))]
    dioxus::logger::tracing::info!(target: "kanto_media", "{message}");
}

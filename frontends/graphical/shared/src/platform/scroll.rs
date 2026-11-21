//! Renderer measurements and lifecycle; transcript follow policy lives in its feature.
#[cfg(any(
    target_arch = "wasm32",
    all(feature = "webview", not(feature = "server")),
    all(
        target_os = "android",
        feature = "remote-client",
        not(feature = "server")
    )
))]
use dioxus::prelude::*;
#[cfg(all(
    any(
        feature = "webview",
        all(target_os = "android", feature = "remote-client")
    ),
    not(feature = "server")
))]
pub(crate) mod webview;

#[derive(Clone, Debug)]
pub(crate) struct ScrollSnapshot {
    pub top: f64,
    pub maximum: f64,
    pub width: f64,
    pub height: f64,
    pub anchors: Vec<(String, f64, f64)>,
}

#[derive(Clone, Copy)]
// `following` is only read back by the webview renderer's follow policy;
// `top`/`smooth` are read wherever a renderer applies them.
#[cfg_attr(
    not(all(
        any(
            feature = "webview",
            all(target_os = "android", feature = "remote-client")
        ),
        not(feature = "server")
    )),
    allow(dead_code)
)]
pub(crate) struct ScrollTarget {
    pub top: f64,
    pub smooth: bool,
    /// Read back by the webview renderer's follow policy; other renderers
    /// derive follow state from `top`, so the field is written but unread there.
    pub following: bool,
}

pub(crate) fn observe(
    id: String,
    decide: impl FnMut(ScrollSnapshot, bool) -> ScrollTarget + 'static,
) {
    #[cfg(target_arch = "wasm32")]
    browser::observe(id, decide);
    #[cfg(all(
        any(
            feature = "webview",
            all(target_os = "android", feature = "remote-client")
        ),
        not(feature = "server")
    ))]
    {
        let _ = id;
        webview::observe(decide);
    }
    // SSR has no scrollable document; hydration installs the browser observer.
    #[cfg(not(any(
        all(feature = "webview", not(feature = "server")),
        target_arch = "wasm32",
        all(
            target_os = "android",
            feature = "remote-client",
            not(feature = "server")
        )
    )))]
    let _ = (id, decide);
}

#[cfg(target_arch = "wasm32")]
mod browser;

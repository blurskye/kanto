//! Platform appearance facts, never a second appearance policy.
use crate::features::appearance::SystemAppearance;
use dioxus::prelude::*;
pub(crate) mod boot;

#[cfg(all(
    target_os = "android",
    feature = "remote-client",
    not(feature = "server")
))]
mod android;
#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(all(feature = "webview", not(feature = "server"), target_os = "linux"))]
mod linux;

/// Paint the native window and system bars with the colour the shell currently
/// shows.
pub(crate) fn paint_native_chrome(hex: &str) {
    crate::platform::chrome::paint(hex);
}

pub(crate) fn observe_system(system: Signal<SystemAppearance>) {
    #[cfg(target_arch = "wasm32")]
    browser::observe(system);
    #[cfg(all(
        target_os = "android",
        feature = "remote-client",
        not(feature = "server")
    ))]
    android::observe(system);
    #[cfg(all(feature = "webview", not(feature = "server"), target_os = "linux"))]
    {
        let error = use_signal(|| None::<String>);
        use_effect(move || {
            spawn(async move {
                let _ =
                    crate::features::appearance::retry_device_read(|| linux::watch(system, error))
                        .await;
            });
        });
    }
    let _ = system;
}

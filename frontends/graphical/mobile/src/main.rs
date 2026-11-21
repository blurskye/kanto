use dioxus::prelude::*;
use kanto_ui::{AppPlatform, KantoBotApp};
#[cfg(all(feature = "remote-client", feature = "webview", target_os = "android"))]
mod app_files;

fn main() {
    #[cfg(feature = "webview")]
    dioxus::LaunchBuilder::desktop()
        .with_cfg(
            dioxus_desktop::Config::new()
                .with_window(dioxus_desktop::WindowBuilder::new().with_title("Kanto Bot"))
                .with_menu(None)
                .with_navigation_handler(|_| false),
        )
        .launch(App);

    #[cfg(not(feature = "webview"))]
    dioxus::launch(App);
}

#[component]
fn App() -> Element {
    #[cfg(all(feature = "remote-client", feature = "webview", target_os = "android"))]
    {
        // Resolve from THIS Activity after the native loop is initialized. Do
        // not mount pairing/preferences consumers before actual files custody.
        let initialized = use_resource(app_files::initialize);
        match initialized.read().as_ref() {
            Some(Ok(())) => {}
            Some(Err(message)) => return rsx! { div { role: "alert", "{message}" } },
            None => {
                return rsx! { div { role: "status", "Verifying this app's private files directory…" } }
            }
        };
    }
    rsx! {
        KantoBotApp { platform: AppPlatform::Mobile }
    }
}

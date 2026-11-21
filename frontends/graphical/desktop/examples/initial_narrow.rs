//! Test-only launch size, using the production root and viewport adapter unchanged.
//! Build/bundle with `dx build --package kanto-desktop --example initial_narrow
//! --platform linux --renderer webview --frozen --fullstack true --codesign false`.
//! Run the bundled example using the isolated capture harness.
#[allow(dead_code)]
mod production {
    include!("../src/main.rs");

    pub fn root() -> dioxus::prelude::Element {
        App()
    }
}

#[cfg(all(feature = "webview", not(feature = "server")))]
fn main() {
    dioxus::LaunchBuilder::desktop()
        .with_cfg(
            dioxus_desktop::Config::new()
                .with_window(
                    dioxus_desktop::WindowBuilder::new()
                        .with_title("Kanto Bot")
                        .with_inner_size(dioxus_desktop::LogicalSize::new(360.0, 720.0)),
                )
                .with_menu(None)
                .with_navigation_handler(|_| false),
        )
        .launch(production::root);
}

#[cfg(not(all(feature = "webview", not(feature = "server"))))]
fn main() {
    panic!("initial_narrow runs the system WebView launcher; build with the webview feature.");
}

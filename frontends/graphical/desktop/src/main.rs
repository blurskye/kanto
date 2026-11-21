use dioxus::prelude::*;
use kanto_ui::{AppPlatform, KantoBotApp};

#[cfg(feature = "server")]
compile_error!("kanto-desktop is a client, not a companion server. Build with the webview feature; install kanto-daemon or use kanto-web for standalone hosting.");

#[cfg(not(any(feature = "webview", feature = "server")))]
compile_error!("kanto-desktop renders through the system WebView: build with the webview feature.");

fn main() {
    #[cfg(not(feature = "server"))]
    dioxus::LaunchBuilder::desktop()
        .with_cfg(desktop_config())
        .launch(App);

    #[cfg(feature = "server")]
    dioxus::launch(App);
}

#[cfg(not(feature = "server"))]
fn desktop_config() -> dioxus_desktop::Config {
    let config = dioxus_desktop::Config::new()
        .with_window(
            dioxus_desktop::WindowBuilder::new()
                .with_title("Kanto Bot")
                .with_inner_size(dioxus_desktop::LogicalSize::new(1200.0, 800.0)),
        )
        .with_menu(None)
        .with_disable_context_menu(false)
        // Dioxus 0.7.10 opens HTTP(S) links externally before this callback.
        // Never navigate the privileged application document to other schemes.
        .with_navigation_handler(|_| false);
    #[cfg(all(target_os = "linux", feature = "webview"))]
    let config = match web_extension_dir() {
        Some(dir) => config.with_extensions_path(dir),
        None => config,
    };
    config
}

/// Native text insertion runs in a WebKit web process extension packaged beside
/// this executable. Resolve it at runtime: a compile-time path would point into
/// the build tree, and a relative path would load code from the working directory.
#[cfg(all(target_os = "linux", feature = "webview"))]
fn web_extension_dir() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.join("webkit-extension"))
}

#[component]
fn App() -> Element {
    #[cfg(not(feature = "server"))]
    let mut webview_size = {
        let window = dioxus_desktop::use_window();
        let initial = window.inner_size().to_logical::<f64>(window.scale_factor());
        let size = use_signal(|| (initial.width, initial.height));
        use_context_provider(|| kanto_ui::Viewport(size.into()));
        size
    };
    // NativeEntry, below KantoBotApp's retained authority Relay, owns the one
    // automatic installed-runtime producer and its original request lifetime.
    #[cfg(all(feature = "webview", not(feature = "server")))]
    return rsx! {
        // WebKit's CSS pixels can differ from Tao's logical pixels at fractional
        // GTK DPI. Cancel inherited zoom on this viewport-sized probe; the
        // shared viewport provider applies the user's scale exactly once.
        div {
            aria_hidden: "true",
            style: "position:fixed;left:0;top:0;width:100vw;height:100dvh;zoom:calc(1 / var(--ui-scale,1));visibility:hidden;pointer-events:none;contain:strict",
            onresize: move |event: ResizeEvent| {
                if let Ok(size) = event.data().get_border_box_size() {
                    let next = (size.width, size.height);
                    if next.0 > 0.0 && next.1 > 0.0 && *webview_size.peek() != next {
                        webview_size.set(next);
                    }
                }
            },
        }
        KantoBotApp { platform: AppPlatform::Desktop }
    };
    #[cfg(not(all(feature = "webview", not(feature = "server"))))]
    rsx! { KantoBotApp { platform: AppPlatform::Desktop } }
}

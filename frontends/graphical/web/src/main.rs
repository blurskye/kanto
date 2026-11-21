use dioxus::prelude::*;
use kanto_ui::{AppPlatform, KantoBotApp};

const FAVICON: Asset = asset!("/assets/favicon.svg");

fn main() {
    #[cfg(feature = "server")]
    if let Err(error) = launch_server() {
        eprintln!("Kanto Bot server failed: {error}");
        std::process::exit(1);
    }

    #[cfg(not(feature = "server"))]
    dioxus::launch(App);
}

#[cfg(feature = "server")]
fn launch_server() -> Result<(), Box<dyn std::error::Error>> {
    // Managed startup bypasses dioxus::launch, which normally installs this.
    dioxus::logger::initialize_default();
    let arguments = std::env::args_os().skip(1).collect::<Vec<_>>();
    let installed = std::env::current_exe()?
        .file_name()
        .is_some_and(|name| name == "kanto-daemon");
    let managed = arguments == [std::ffi::OsString::from("--managed-daemon")]
        || (arguments.is_empty() && installed);
    if managed {
        #[cfg(target_os = "linux")]
        {
            return kanto_daemon::installation::launch(App).map_err(Into::into);
        }
        #[cfg(not(target_os = "linux"))]
        {
            return Err("Managed local startup is currently supported on Linux only.".into());
        }
    }
    if !arguments.is_empty() && arguments != [std::ffi::OsString::from("--standalone")] {
        return Err("Usage: kanto-daemon [--managed-daemon | --standalone]".into());
    }
    kanto_daemon::launch_ssr(App).map_err(Into::into)
}

#[component]
fn App() -> Element {
    // Server rendering receives the daemon's authenticated in-process client.
    // Browser hydration keeps its own same-origin transport.
    #[cfg(feature = "server")]
    {
        let connection = use_hook(kanto_daemon::presentation::in_process_connection);
        kanto_ui::provide_in_process_client(connection);
    }
    rsx! {
        document::Title { "Kanto Bot" }
        document::Link { rel: "icon", r#type: "image/svg+xml", href: FAVICON }
        KantoBotApp { platform: AppPlatform::Web }
    }
}

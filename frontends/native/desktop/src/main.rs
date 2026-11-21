//! Kanto's native desktop client, built with GPUI. It talks to the installed
//! runtime through kanto-client, the same calls the Dioxus desktop app makes.

mod app;
mod avatar;
mod call;
mod chat;
mod composer;
mod dashboard;
mod dropdown;
mod editor;
mod git_picker;
mod icons;
mod live;
mod model_settings;
mod motion;
mod navigation;
mod net;
mod search;
mod session;
mod settings;
mod sidebar;
mod single_line;
mod theme;
mod workspace;

use gpui::{
    px, size, App, AppContext, Application, Bounds, KeyBinding, TitlebarOptions, WindowBounds,
    WindowOptions,
};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};

/// Set when the window's close is accepted. GPUI returns from `run` after the last window closes,
/// and also when the display connection breaks; then it only logs the error and returns normally.
/// This flag tells a normal quit from a broken connection.
static CLOSE_ACCEPTED: AtomicBool = AtomicBool::new(false);

/// Only the disposable debug capture binary can inject rejected actions.
fn captures_failure(case: &str) -> bool {
    #[cfg(debug_assertions)]
    {
        option_env!("KANTO_BUILD_DESKTOP_FAILURE_CAPTURE").is_some()
            && std::env::var("KANTO_CAPTURE_DESKTOP_FAILURE").as_deref() == Ok(case)
    }
    #[cfg(not(debug_assertions))]
    {
        let _ = case;
        false
    }
}

fn main() -> ExitCode {
    // One tokio runtime serves every request for the life of the process.
    // `Application::run` returns only when the app quits, so it stays alive.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("the Kanto client runtime starts");
    let handle = runtime.handle().clone();

    Application::new()
        .with_assets(icons::Assets)
        .run(move |cx: &mut App| {
            cx.set_global(net::Runtime(handle));
            settings::prefs::init();
            theme::install_fonts(cx.text_system());
            cx.bind_keys(composer::input::key_bindings());
            cx.bind_keys(editor::input::key_bindings());
            cx.bind_keys([KeyBinding::new("ctrl-o", app::ToggleTools, None)]);
            // The web app's desktop reference size, so the two can be compared pixel for pixel.
            let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Kanto".into()),
                        ..Default::default()
                    }),
                    app_id: Some("kanto".into()),
                    ..Default::default()
                },
                |window, cx| {
                    // Wayland ignores the titlebar title at creation, so set it on the window.
                    window.set_window_title("Kanto");
                    // The close request is answered before the window goes away, so a return from
                    // `run` after it is a normal quit.
                    window.on_window_should_close(cx, |_, _| {
                        CLOSE_ACCEPTED.store(true, Ordering::SeqCst);
                        true
                    });
                    // The system's light or dark setting can arrive after the first frame, and
                    // GPUI does not redraw for it on its own. Redraw so the theme follows it.
                    window
                        .observe_window_appearance(|window, _cx| window.refresh())
                        .detach();
                    cx.new(app::AppView::new)
                },
            )
            .expect("the Kanto window opens");
            cx.activate(true);
        });
    drop(runtime);
    if CLOSE_ACCEPTED.load(Ordering::SeqCst) {
        ExitCode::SUCCESS
    } else {
        eprintln!("Kanto lost its connection to the desktop and stopped.");
        ExitCode::FAILURE
    }
}

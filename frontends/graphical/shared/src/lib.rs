//! Shared Kanto Bot UI used by web, desktop, and future mobile shells.

mod app;
mod components;
mod features;
mod models;
#[cfg(all(
    target_os = "linux",
    feature = "desktop-client",
    not(feature = "server")
))]
pub mod native;
mod platform;
mod primitives;
pub(crate) mod routes;

#[cfg(any(
    all(target_os = "android", feature = "remote-client"),
    all(
        target_os = "linux",
        feature = "desktop-client",
        not(feature = "server")
    )
))]
pub(crate) mod mobile;

pub use app::KantoBotApp;
pub use models::AppPlatform;
pub use platform::viewport::Viewport;

/// Server rendering: inject the daemon composition's authenticated in-process
/// client before the application mounts. Browser and remote builds build their
/// own transports and never call this.
#[cfg(feature = "server")]
pub fn provide_in_process_client(
    connection: Result<
        kanto_client::in_process::InProcessConnection,
        kanto_client::connection::ClientError,
    >,
) {
    features::session::provide_injected(connection);
}

#[cfg(all(test, feature = "webview", target_os = "linux"))]
mod interaction_fixture;
#[cfg(all(
    test,
    not(feature = "webview"),
    any(target_os = "linux", target_arch = "wasm32")
))]
mod rendering_fixture;

// Only the harness=false test executable uses this entry point; it is absent
// from normal library/client/server builds and cannot change their bootstrap.
#[cfg(all(test, any(target_os = "linux", target_arch = "wasm32")))]
fn main() {
    #[cfg(not(feature = "webview"))]
    rendering_fixture::run();
    #[cfg(all(feature = "webview", target_os = "linux"))]
    interaction_fixture::run();
}

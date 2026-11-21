#[cfg(all(
    target_os = "android",
    feature = "remote-client",
    not(feature = "server")
))]
pub(crate) mod android;
pub(crate) mod appearance;
pub(crate) mod avatar;
pub(crate) mod browser_video;
pub(crate) mod cache;
pub(crate) mod chrome;
pub(crate) mod clipboard;
pub(crate) mod clock;
pub(crate) mod device_dir;
pub(crate) mod device_preferences;
pub(crate) mod diagnostics;
pub(crate) mod external_editor;
#[cfg(all(
    target_os = "android",
    feature = "remote-client",
    not(feature = "server")
))]
pub(crate) mod files;
pub(crate) mod frame;
pub(crate) mod input;
pub(crate) mod media_audio;
pub(crate) mod notifications;
pub(crate) mod preferences;
#[cfg(any(
    test,
    all(
        target_os = "android",
        feature = "remote-client",
        not(feature = "server")
    )
))]
pub(crate) mod qr;
pub(crate) mod scroll;
pub(crate) mod submission_identity;
#[cfg(all(
    target_os = "android",
    feature = "remote-client",
    not(feature = "server")
))]
pub(crate) mod touch;
pub(crate) mod update_metadata;
#[cfg(all(
    target_os = "android",
    feature = "remote-client",
    not(feature = "server")
))]
pub(crate) mod video;
pub(crate) mod viewport;

//! A hidden cage compositor for headful Chromium, never the user's desktop.
use std::path::Path;

pub(crate) fn environment(directory: &Path) -> [(&'static str, String); 4] {
    let gpu = std::fs::read_dir("/dev/dri").is_ok_and(|entries| {
        entries
            .flatten()
            .any(|entry| entry.file_name().to_string_lossy().starts_with("renderD"))
    });
    [
        ("XDG_RUNTIME_DIR", directory.to_string_lossy().into_owned()),
        ("WLR_BACKENDS", "headless".to_owned()),
        ("WLR_LIBINPUT_NO_DEVICES", "1".to_owned()),
        (
            "WLR_RENDERER",
            if gpu { "gles2" } else { "pixman" }.to_owned(),
        ),
    ]
}

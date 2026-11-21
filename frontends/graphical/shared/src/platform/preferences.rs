//! Bounded, atomically saved device-local records. Features own their formats.
pub(crate) const MAX_BYTES: usize = 4096;
#[derive(Clone, Copy)]
pub(crate) enum Preference {
    General,
    Appearance,
    ChatBackground,
    Shortcuts,
    FavoriteModels,
    Developer,
    TranscriptVisibility,
    Workspace,
    Editor,
    RecentPages,
}
impl Preference {
    fn limit(self) -> usize {
        match self {
            Self::ChatBackground => 6 * 1024 * 1024,
            Self::RecentPages => 64 * 1024,
            _ => MAX_BYTES,
        }
    }
    #[cfg(target_arch = "wasm32")]
    fn key(self) -> &'static str {
        match self {
            Self::General => "kanto.general",
            Self::Appearance => "kanto.appearance",
            Self::ChatBackground => "kanto.chat-background",
            Self::Shortcuts => "kanto.shortcuts",
            Self::FavoriteModels => "kanto.favorite-models",
            Self::Developer => "kanto.developer",
            Self::TranscriptVisibility => "kanto.transcript-visibility",
            Self::Workspace => "kanto.workspace-layout",
            Self::Editor => "kanto.editor-layout",
            Self::RecentPages => "kanto.browser-recent",
        }
    }
    #[cfg(all(
        any(feature = "webview", feature = "device-store"),
        not(feature = "server"),
        not(target_arch = "wasm32")
    ))]
    fn file(self) -> &'static str {
        match self {
            Self::General => "general.json",
            Self::Appearance => "appearance.json",
            Self::ChatBackground => "chat-background.json",
            Self::Shortcuts => "shortcuts.json",
            Self::FavoriteModels => "favorite-models.json",
            Self::Developer => "developer.json",
            Self::TranscriptVisibility => "transcript-visibility.json",
            Self::Workspace => "workspace-layout.json",
            Self::Editor => "editor-layout.json",
            Self::RecentPages => "browser-recent.json",
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn storage() -> Result<web_sys::Storage, String> {
    web_sys::window()
        .ok_or("No browser window.")?
        .local_storage()
        .map_err(|_| "Device storage access was denied.".to_owned())?
        .ok_or_else(|| "Device storage is unavailable.".to_owned())
}

#[cfg(target_arch = "wasm32")]
pub(crate) async fn load(record: Preference) -> Result<Option<String>, String> {
    let value = storage()?
        .get_item(record.key())
        .map_err(|_| "Could not read device preferences.".to_owned())?;
    if value.as_ref().is_some_and(|raw| raw.len() > record.limit()) {
        return Err("Saved device preferences exceed 4 KiB.".into());
    }
    Ok(value)
}

#[cfg(target_arch = "wasm32")]
pub(crate) async fn save(record: Preference, value: String) -> Result<(), String> {
    if value.len() > record.limit() {
        return Err("Device preferences exceed 4 KiB.".into());
    }
    storage()?
        .set_item(record.key(), &value)
        .map_err(|_| "Couldn't save device settings. The previous setting was kept.".into())
}

#[cfg(all(
    any(feature = "webview", feature = "device-store"),
    not(feature = "server"),
    not(target_arch = "wasm32")
))]
mod native;

#[cfg(all(
    any(feature = "webview", feature = "device-store"),
    not(feature = "server"),
    not(target_arch = "wasm32")
))]
pub(crate) async fn load(record: Preference) -> Result<Option<String>, String> {
    native::load_record(record.file().into(), record.limit()).await
}
#[cfg(all(
    any(feature = "webview", feature = "device-store"),
    not(feature = "server"),
    not(target_arch = "wasm32")
))]
pub(crate) fn load_initial(record: Preference) -> Result<Option<String>, String> {
    native::load_initial(record)
}
#[cfg(all(
    any(feature = "webview", feature = "device-store"),
    not(feature = "server"),
    not(target_arch = "wasm32")
))]
pub(crate) async fn save(record: Preference, value: String) -> Result<(), String> {
    native::save_record(record.file().into(), value, record.limit()).await
}

#[cfg(all(
    not(target_arch = "wasm32"),
    any(
        feature = "server",
        not(any(feature = "webview", feature = "device-store"))
    )
))]
pub(crate) async fn load(_: Preference) -> Result<Option<String>, String> {
    Ok(None)
}
#[cfg(all(
    not(target_arch = "wasm32"),
    any(
        feature = "server",
        not(any(feature = "webview", feature = "device-store"))
    )
))]
pub(crate) async fn save(_: Preference, _: String) -> Result<(), String> {
    Err("Device preferences cannot be saved by the server renderer.".into())
}

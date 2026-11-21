//! The single base directory for device-local records (cache, preferences).
//! Paired mobile shells provide their app files directory; desktop shells use
//! the platform configuration directory. Server and wasm builds never compile
//! this module's callers.

#[cfg(any(feature = "webview", feature = "device-store"))]
pub(crate) fn kanto_dir() -> Result<std::path::PathBuf, String> {
    #[cfg(target_os = "android")]
    {
        // data_dir() is NOT proof of app initialization: it can resolve an
        // environment/HOME fallback. Only the native shell's initialized files
        // directory may establish this device's custody address.
        let path = kanto_client::machines_client::initialized_data_dir()
            .ok_or_else(|| "App storage isn't ready. Reopen the app.".to_owned())?;
        if !path.is_absolute() {
            return Err("App storage isn't available. Reopen the app.".into());
        }
        Ok(path)
    }
    #[cfg(not(target_os = "android"))]
    {
        // Preserve the existing OS-configured preference/cache location. Never
        // substitute the selected runtime's installation root or the process cwd.
        let path = dirs::config_dir()
            .map(|path| path.join("kanto"))
            .ok_or_else(|| {
                "This device does not provide an application configuration directory.".to_owned()
            })?;
        if !path.is_absolute() {
            return Err("The app's data folder must be an absolute path.".into());
        }
        Ok(path)
    }
}

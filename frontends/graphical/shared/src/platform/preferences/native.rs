//! OS adapter for the bounded device preference records.
use std::path::{Path, PathBuf};

#[cfg(any(target_os = "linux", target_os = "android"))]
use kanto_platform::device_records::{RecordError, Root};

#[cfg(all(
    test,
    target_os = "linux",
    any(feature = "webview", feature = "device-store"),
    not(feature = "server")
))]
fn with_root<T>(operation: impl FnOnce(&Root, &Path) -> Result<T, String>) -> Result<T, String> {
    let lease = crate::platform::device_preferences::fixtures::capture()
        .ok_or("Native test requires disposable device-record custody.")?;
    operation(lease.root(), &lease.physical_path())
}

#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    not(all(
        test,
        target_os = "linux",
        any(feature = "webview", feature = "device-store"),
        not(feature = "server")
    ))
))]
fn with_root<T>(operation: impl FnOnce(&Root, &Path) -> Result<T, String>) -> Result<T, String> {
    use std::sync::{Mutex, OnceLock};
    // Device storage only, independent of runtime/principal selection. Keep the
    // same root and lock address across every await and selection change.
    static ROOT: OnceLock<Mutex<Option<(Root, PathBuf)>>> = OnceLock::new();
    let mut captured = ROOT
        .get_or_init(|| Mutex::new(None))
        .lock()
        .map_err(|_| "Device storage isn't available.".to_owned())?;
    if captured.is_none() {
        let path = crate::platform::device_dir::kanto_dir()?;
        *captured = Some((
            Root::capture(&path).map_err(|error| error.to_string())?,
            path,
        ));
    }
    let (root, path) = captured.as_ref().expect("captured root");
    operation(root, path)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub(super) fn read_bounded(
    root: &Root,
    record: &Path,
    limit: usize,
) -> Result<Option<String>, String> {
    root.read(record, limit)
        .map_err(|error| error.to_string())?
        .map(|bytes| {
            String::from_utf8(bytes)
                .map_err(|_| "Saved device settings couldn't be read.".to_owned())
        })
        .transpose()
}
#[cfg(any(target_os = "linux", target_os = "android"))]
pub(super) fn write_bounded(
    root: &Root,
    record: &Path,
    value: &str,
    limit: usize,
) -> Result<(), String> {
    if value.len() > limit {
        return Err("Saved device settings are too large to read.".into());
    }
    // A malformed/oversized existing text record is not a license to reset it.
    // Formats remain feature-owned; this OS adapter validates only exact UTF-8.
    match root.read(record, limit) {
        Ok(Some(bytes)) => {
            std::str::from_utf8(&bytes)
                .map_err(|_| "Saved device settings couldn't be read.".to_owned())?;
        }
        Ok(None) => {}
        Err(RecordError::UncertainPublication) => {
            // Confirmation is exact inode+bytes read/fsync, not another rename.
            return root
                .reconcile(record, value.as_bytes(), limit)
                .map(|_| ())
                .map_err(|failure| failure.to_string());
        }
        Err(error) => return Err(error.to_string()),
    }
    match root.write(record, value.as_bytes(), limit) {
        Ok(_) => Ok(()),
        // A later same-value save can CONFIRM the original inode and bytes with
        // fsync, not replay a rename. Different bytes remain blocked by custody.
        Err(error) if error.cause == RecordError::UncertainPublication => root
            .reconcile(record, value.as_bytes(), limit)
            .map(|_| ())
            .map_err(|error| error.to_string()),
        Err(error) => Err(error.to_string()),
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub(super) fn load_initial(record: super::Preference) -> Result<Option<String>, String> {
    with_root(|root, _| read_bounded(root, Path::new(record.file()), super::MAX_BYTES))
}
#[cfg(any(target_os = "linux", target_os = "android"))]
pub(super) async fn load_record(record: PathBuf, limit: usize) -> Result<Option<String>, String> {
    #[cfg(all(
        test,
        target_os = "linux",
        any(feature = "webview", feature = "device-store"),
        not(feature = "server")
    ))]
    let lease = crate::platform::device_preferences::fixtures::capture()
        .ok_or("Native test requires disposable device-record custody.")?;
    blocking::unblock(move || {
        #[cfg(all(
            test,
            target_os = "linux",
            any(feature = "webview", feature = "device-store"),
            not(feature = "server")
        ))]
        {
            let result = read_bounded(lease.root(), &record, limit);
            drop(lease);
            result
        }
        #[cfg(not(all(
            test,
            target_os = "linux",
            any(feature = "webview", feature = "device-store"),
            not(feature = "server")
        )))]
        with_root(|root, _| read_bounded(root, &record, limit))
    })
    .await
}
#[cfg(any(target_os = "linux", target_os = "android"))]
pub(super) async fn save_record(
    record: PathBuf,
    value: String,
    limit: usize,
) -> Result<(), String> {
    #[cfg(all(
        test,
        target_os = "linux",
        any(feature = "webview", feature = "device-store"),
        not(feature = "server")
    ))]
    let lease = crate::platform::device_preferences::fixtures::capture()
        .ok_or("Native test requires disposable device-record custody.")?;
    blocking::unblock(move || {
        #[cfg(all(
            test,
            target_os = "linux",
            any(feature = "webview", feature = "device-store"),
            not(feature = "server")
        ))]
        {
            let result = write_bounded(lease.root(), &record, &value, limit);
            drop(lease);
            result
        }
        #[cfg(not(all(
            test,
            target_os = "linux",
            any(feature = "webview", feature = "device-store"),
            not(feature = "server")
        )))]
        with_root(|root, _| write_bounded(root, &record, &value, limit))
    })
    .await
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub(super) fn load_initial(_: super::Preference) -> Result<Option<String>, String> {
    Err("Device settings storage is not supported on this platform. Nothing was read.".into())
}
#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub(super) async fn load_record(_: PathBuf, _: usize) -> Result<Option<String>, String> {
    Err("Device settings storage is not supported on this platform. Nothing was read.".into())
}
#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub(super) async fn save_record(_: PathBuf, _: String, _: usize) -> Result<(), String> {
    Err("Device settings storage is not supported on this platform. Nothing was saved.".into())
}

#[cfg(all(test, target_os = "linux"))]
pub(super) mod tests;

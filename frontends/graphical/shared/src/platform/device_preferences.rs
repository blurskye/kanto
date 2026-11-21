//! Independent native device records. Never touches profiles or pairing.
#[derive(Clone, Copy)]
pub(crate) enum Record {
    Preferences,
    NotificationReceipts,
    UpdateIntent,
}
impl Record {
    fn name(self) -> &'static str {
        match self {
            Self::Preferences => "device-experience.json",
            Self::NotificationReceipts => "notification-receipts.json",
            Self::UpdateIntent => "update-intent.json",
        }
    }
}
const LIMIT: usize = 16384;
#[cfg(all(
    test,
    target_os = "linux",
    any(feature = "webview", feature = "device-store"),
    not(feature = "server")
))]
pub(crate) mod fixtures;
/// Native bootstrap calls before mounting a runtime. Never applies a current
/// selection or opens profiles/credentials; the existing roster owns eligibility.
pub(crate) async fn startup_preferences(
) -> Result<kanto_contracts::device_preferences::GeneralPreferences, String> {
    let raw = load(Record::Preferences).await?;
    let value = raw
        .as_ref()
        .map(|r| {
            kanto_contracts::device_preferences::DevicePreferences::from_saved_json(r)
                .map_err(|_| "Saved startup settings couldn't be read.".to_owned())
        })
        .transpose()?
        .unwrap_or_default();
    value.validate().map_err(str::to_owned)?;
    Ok(value.general)
}
const FAILURE: &str = "Couldn't confirm the save. Reload before trying again.";

#[cfg(target_arch = "wasm32")]
pub(crate) async fn load(record: Record) -> Result<Option<String>, String> {
    let storage = web_sys::window()
        .ok_or("No device window.")?
        .local_storage()
        .map_err(|_| FAILURE)?
        .ok_or(FAILURE)?;
    let value = storage
        .get_item(&format!("kanto.{}", record.name()))
        .map_err(|_| FAILURE)?;
    if value.as_ref().is_some_and(|s| s.len() > LIMIT) {
        return Err("Saved device settings are too large to read.".into());
    }
    Ok(value)
}
#[cfg(target_arch = "wasm32")]
pub(crate) async fn save(
    record: Record,
    previous: Option<String>,
    next: String,
) -> Result<(), String> {
    if next.len() > LIMIT {
        return Err(FAILURE.into());
    }
    // Browser has no OS notification bridge on the Linux/Android targets. No secret
    // is stored here, and the synchronous compare/write never yields a Rust task.
    let storage = web_sys::window()
        .ok_or("No device window.")?
        .local_storage()
        .map_err(|_| FAILURE)?
        .ok_or(FAILURE)?;
    let key = format!("kanto.{}", record.name());
    if storage.get_item(&key).map_err(|_| FAILURE)? != previous {
        return Err("Device settings changed in another window. Your edits were kept.".into());
    }
    storage.set_item(&key, &next).map_err(|_| FAILURE.into())
}
#[cfg(all(
    any(feature = "webview", feature = "device-store"),
    not(feature = "server"),
    not(target_arch = "wasm32")
))]
mod native {
    use super::*;
    use std::{
        fs::{self, OpenOptions},
        io::{Read, Write},
        path::{Path, PathBuf},
        sync::atomic::{AtomicU64, Ordering},
    };
    pub(super) fn read(path: &Path) -> Result<Option<String>, String> {
        match fs::symlink_metadata(path) {
            Ok(meta) if !meta.is_file() || meta.file_type().is_symlink() => {
                return Err(FAILURE.into())
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(FAILURE.into()),
            _ => (),
        }
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            use std::os::unix::fs::OpenOptionsExt;
            // Linux/Android kernel ABI O_NOFOLLOW | O_NONBLOCK. The second
            // prevents a raced FIFO/device from blocking this bounded reader.
            options.custom_flags(0x20000 | 0x800);
        }
        let file = options.open(path).map_err(|_| FAILURE)?;
        let metadata = file.metadata().map_err(|_| FAILURE)?;
        if !metadata.is_file() {
            return Err(FAILURE.into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if metadata.nlink() != 1 {
                return Err(FAILURE.into());
            }
        }
        let mut raw = String::new();
        file.take(LIMIT as u64 + 1)
            .read_to_string(&mut raw)
            .map_err(|_| FAILURE)?;
        if raw.len() > LIMIT {
            return Err("Saved device settings are too large to read.".into());
        }
        Ok(Some(raw))
    }
    pub(super) fn write(path: &Path, previous: Option<&str>, next: &str) -> Result<(), String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        if next.len() > LIMIT {
            return Err(FAILURE.into());
        }
        let parent = path.parent().ok_or(FAILURE)?;
        fs::create_dir_all(parent).map_err(|_| FAILURE)?;
        let lock_path = path.with_extension("write-lock");
        if fs::symlink_metadata(&lock_path)
            .is_ok_and(|m| !m.is_file() || m.file_type().is_symlink())
        {
            return Err(FAILURE.into());
        }
        let mut lock_options = OpenOptions::new();
        lock_options.write(true).create(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            lock_options.mode(0o600);
        }
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            use std::os::unix::fs::OpenOptionsExt;
            lock_options.custom_flags(0x20000 | 0x800);
        }
        let lock_file = lock_options.open(&lock_path).map_err(|_| FAILURE)?;
        let metadata = lock_file.metadata().map_err(|_| FAILURE)?;
        if !metadata.is_file() {
            return Err(FAILURE.into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if metadata.nlink() != 1 {
                return Err(FAILURE.into());
            }
        }
        // A concurrent fork can briefly inherit a lock until exec closes its
        // descriptors. Retry short contention, but never wait indefinitely for
        // another frontend or turn a stale comparison into a blind overwrite.
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(100);
        let mut delay = std::time::Duration::from_millis(1);
        loop {
            match kanto_platform::private_file::try_lock(&lock_file) {
                Ok(()) => break,
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                    ) && std::time::Instant::now() < deadline =>
                {
                    std::thread::sleep(delay);
                    delay = (delay * 2).min(std::time::Duration::from_millis(16));
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    return Err(
                        "Another window is saving device settings. Try again in a moment.".into(),
                    )
                }
                Err(error) => return Err(format!("Couldn't save device settings: {error}")),
            }
        }
        // Kernel lock is released on descriptor drop, including process crash.
        // Keep the lock inode: unlinking it would allow a second concurrent lock.
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        if read(path)?.as_deref() != previous {
            return Err("Device settings changed in another window. Your edits were kept.".into());
        }
        let temp = parent.join(format!(
            ".device-experience-{}-{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let result = (|| -> std::io::Result<()> {
            let mut file = options.open(&temp)?;
            file.write_all(next.as_bytes())?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, path)?;
            fs::File::open(parent)?.sync_all()
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result.map_err(|_| FAILURE.into())
    }
    pub(super) fn path(record: Record) -> Result<PathBuf, String> {
        crate::platform::device_dir::kanto_dir().map(|p| p.join(record.name()))
    }
}
#[cfg(all(
    any(feature = "webview", feature = "device-store"),
    not(feature = "server"),
    not(target_arch = "wasm32")
))]
pub(crate) async fn load(record: Record) -> Result<Option<String>, String> {
    #[cfg(all(test, target_os = "linux"))]
    let lease =
        fixtures::capture().ok_or("Native test requires disposable device-record custody.")?;
    #[cfg(all(test, target_os = "linux"))]
    let path = lease.record_path(record)?;
    #[cfg(not(all(test, target_os = "linux")))]
    let path = native::path(record)?;
    blocking::unblock(move || {
        let result = native::read(&path);
        #[cfg(all(test, target_os = "linux"))]
        drop(lease);
        result
    })
    .await
}
#[cfg(all(
    any(feature = "webview", feature = "device-store"),
    not(feature = "server"),
    not(target_arch = "wasm32")
))]
pub(crate) async fn save(
    record: Record,
    previous: Option<String>,
    next: String,
) -> Result<(), String> {
    #[cfg(all(test, target_os = "linux"))]
    let lease =
        fixtures::capture().ok_or("Native test requires disposable device-record custody.")?;
    #[cfg(all(test, target_os = "linux"))]
    let path = lease.record_path(record)?;
    #[cfg(not(all(test, target_os = "linux")))]
    let path = native::path(record)?;
    blocking::unblock(move || {
        let result = native::write(&path, previous.as_deref(), &next);
        #[cfg(all(test, target_os = "linux"))]
        drop(lease);
        result
    })
    .await
}
#[cfg(all(
    not(target_arch = "wasm32"),
    any(
        feature = "server",
        not(any(feature = "webview", feature = "device-store"))
    )
))]
pub(crate) async fn load(_: Record) -> Result<Option<String>, String> {
    Err("The server renderer cannot read this device's preferences.".into())
}
#[cfg(all(
    not(target_arch = "wasm32"),
    any(
        feature = "server",
        not(any(feature = "webview", feature = "device-store"))
    )
))]
pub(crate) async fn save(_: Record, _: Option<String>, _: String) -> Result<(), String> {
    Err("The server renderer cannot save this device's preferences.".into())
}

#[cfg(all(
    test,
    target_os = "linux",
    any(feature = "webview", feature = "device-store"),
    not(feature = "server")
))]
mod tests {
    use super::*;
    #[test]
    fn atomic_cas_preserves_unrelated_records_and_rejects_stale_bytes() {
        let dir = std::env::temp_dir().join(format!(
            "kanto-device-experience-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join(Record::Preferences.name());
        let unrelated = dir.join("draft.json");
        let exact = "Ω\r\n你好\n\n";
        std::fs::write(&unrelated, exact).unwrap();
        native::write(&path, None, "first").unwrap();
        assert!(native::write(&path, None, "stale").is_err());
        assert_eq!(native::read(&path).unwrap().as_deref(), Some("first"));
        native::write(&path, Some("first"), "second").unwrap();
        assert!(native::write(&path, Some("second"), &"x".repeat(LIMIT + 1)).is_err());
        assert_eq!(std::fs::read_to_string(&unrelated).unwrap(), exact);
        assert_eq!(native::read(&path).unwrap().as_deref(), Some("second"));
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn brief_native_lock_contention_retries_without_losing_the_expected_revision() {
        let dir = std::env::temp_dir().join(format!(
            "kanto-device-short-lock-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join(Record::Preferences.name());
        native::write(&path, None, "accepted").unwrap();
        let lock = std::fs::OpenOptions::new()
            .write(true)
            .open(path.with_extension("write-lock"))
            .unwrap();
        kanto_platform::private_file::try_lock(&lock).unwrap();
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(20));
            drop(lock);
        });
        let result = native::write(&path, Some("accepted"), "next");
        release.join().unwrap();
        result.unwrap();
        assert_eq!(native::read(&path).unwrap().as_deref(), Some("next"));
        assert!(native::write(&path, Some("accepted"), "stale").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn concurrent_native_writers_and_symlink_records_fail_without_replacement() {
        let dir = std::env::temp_dir().join(format!(
            "kanto-device-lock-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join(Record::Preferences.name());
        native::write(&path, None, "accepted").unwrap();
        let lock = std::fs::OpenOptions::new()
            .write(true)
            .open(path.with_extension("write-lock"))
            .unwrap();
        kanto_platform::private_file::try_lock(&lock).unwrap();
        assert!(native::write(&path, Some("accepted"), "overlap").is_err());
        assert_eq!(native::read(&path).unwrap().as_deref(), Some("accepted"));
        drop(lock);
        let target = dir.join("unrelated");
        std::fs::write(&target, "Ω\r\nkept\n").unwrap();
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&target, &path).unwrap();
        assert!(native::read(&path).is_err());
        assert!(native::write(&path, None, "replace").is_err());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "Ω\r\nkept\n");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

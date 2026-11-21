//! Device-local read-through cache for server payloads (bootstrap, transcripts).
//! Entries never leave the device: they carry a format version, are bounded by
//! a payload budget, and are only ever read back into local view state.

/// Bounded local startup read, before the first VDOM. Never dials a machine.
#[cfg(all(
    target_os = "android",
    feature = "remote-client",
    not(feature = "server")
))]
pub(crate) fn load_initial(scope: &str) -> Result<Option<String>, String> {
    native::load_initial(scope)
}
#[cfg(any(
    target_arch = "wasm32",
    all(
        any(feature = "webview", feature = "device-store"),
        not(feature = "server")
    ),
    test
))]
const MAX_BYTES: usize = 2 * 1024 * 1024;
#[cfg(any(
    target_arch = "wasm32",
    all(
        any(feature = "webview", feature = "device-store"),
        not(feature = "server")
    ),
    test
))]
const VERSION: u32 = 1;

#[cfg(any(
    target_arch = "wasm32",
    all(
        any(feature = "webview", feature = "device-store"),
        not(feature = "server")
    ),
    test
))]
#[derive(serde::Serialize, serde::Deserialize)]
struct Envelope {
    version: u32,
    payload: String,
}

#[cfg(target_arch = "wasm32")]
fn entry_key(scope: &str) -> String {
    format!("kanto.cache.{scope}")
}

#[cfg(all(
    any(feature = "webview", feature = "device-store"),
    not(feature = "server"),
    not(target_arch = "wasm32")
))]
fn file_name(scope: &str) -> String {
    let mut name = String::with_capacity(scope.len() + 5);
    for ch in scope.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
            name.push(ch);
        } else {
            name.push('_');
        }
    }
    name.push_str(".json");
    name
}

#[cfg(any(
    target_arch = "wasm32",
    all(
        any(feature = "webview", feature = "device-store"),
        not(feature = "server")
    ),
    test
))]
fn encode(scope: &str, payload: String) -> Result<String, String> {
    if payload.len() > MAX_BYTES {
        return Err(format!("The {scope} cache is too large for this device."));
    }
    serde_json::to_string(&Envelope {
        version: VERSION,
        payload,
    })
    .map_err(|_| "Could not encode the cache entry.".to_owned())
}

#[cfg(any(
    target_arch = "wasm32",
    all(
        any(feature = "webview", feature = "device-store"),
        not(feature = "server")
    ),
    test
))]
fn decode(raw: &str) -> Option<String> {
    let envelope: Envelope = serde_json::from_str(raw).ok()?;
    (envelope.version == VERSION && envelope.payload.len() <= MAX_BYTES).then_some(envelope.payload)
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
pub(crate) async fn load(scope: &str) -> Result<Option<String>, String> {
    let value = storage()?
        .get_item(&entry_key(scope))
        .map_err(|_| "Could not read the device cache.".to_owned())?;
    Ok(value.as_deref().and_then(decode))
}

#[cfg(target_arch = "wasm32")]
pub(crate) async fn save(scope: &str, payload: String) -> Result<(), String> {
    let raw = encode(scope, payload)?;
    storage()?
        .set_item(&entry_key(scope), &raw)
        .map_err(|_| "Could not save to the device cache.".to_owned())
}

#[cfg(all(
    any(feature = "webview", feature = "device-store"),
    not(feature = "server"),
    not(target_arch = "wasm32")
))]
mod native {
    use std::{
        fs::{self, OpenOptions},
        io::{Read, Write},
        path::{Path, PathBuf},
        sync::atomic::{AtomicU64, Ordering},
    };

    fn path(scope: &str) -> Result<PathBuf, String> {
        crate::platform::device_dir::kanto_dir()
            .map(|path| path.join("cache").join(super::file_name(scope)))
    }

    pub(super) fn read(path: &Path) -> Result<Option<String>, String> {
        let file = match fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err("Could not read the device cache.".into()),
        };
        let mut raw = String::new();
        file.take(super::MAX_BYTES as u64 + 1)
            .read_to_string(&mut raw)
            .map_err(|_| "Could not read the device cache.".to_owned())?;
        Ok(super::decode(&raw))
    }

    pub(super) fn write(path: &Path, raw: &str) -> Result<(), String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let operation = || -> std::io::Result<()> {
            let parent = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
            fs::create_dir_all(parent)?;
            let temporary = parent.join(format!(
                ".cache-{}-{}.tmp",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&temporary)?;
            let result = (|| {
                file.write_all(raw.as_bytes())?;
                file.sync_all()?;
                drop(file);
                fs::rename(&temporary, path)
            })();
            if result.is_err() {
                let _ = fs::remove_file(&temporary);
            }
            result
        };
        operation().map_err(|_| "Could not save to the device cache.".to_owned())
    }

    #[cfg(target_os = "android")]
    pub(super) fn load_initial(scope: &str) -> Result<Option<String>, String> {
        read(&path(scope)?)
    }

    pub(super) async fn load(scope: &str) -> Result<Option<String>, String> {
        #[cfg(all(test, target_os = "linux"))]
        let lease = crate::platform::device_preferences::fixtures::capture()
            .ok_or("Native test requires disposable device-record custody.")?;
        #[cfg(all(test, target_os = "linux"))]
        let path = lease
            .physical_path()
            .join("cache")
            .join(super::file_name(scope));
        #[cfg(not(all(test, target_os = "linux")))]
        let path = path(scope)?;
        blocking::unblock(move || {
            let result = read(&path);
            #[cfg(all(test, target_os = "linux"))]
            drop(lease);
            result
        })
        .await
    }

    pub(super) async fn save(scope: &str, raw: String) -> Result<(), String> {
        #[cfg(all(test, target_os = "linux"))]
        let lease = crate::platform::device_preferences::fixtures::capture()
            .ok_or("Native test requires disposable device-record custody.")?;
        #[cfg(all(test, target_os = "linux"))]
        let path = lease
            .physical_path()
            .join("cache")
            .join(super::file_name(scope));
        #[cfg(not(all(test, target_os = "linux")))]
        let path = path(scope)?;
        blocking::unblock(move || {
            let result = write(&path, &raw);
            #[cfg(all(test, target_os = "linux"))]
            drop(lease);
            result
        })
        .await
    }
}

#[cfg(all(
    any(feature = "webview", feature = "device-store"),
    not(feature = "server"),
    not(target_arch = "wasm32")
))]
pub(crate) async fn load(scope: &str) -> Result<Option<String>, String> {
    native::load(scope).await
}
#[cfg(all(
    any(feature = "webview", feature = "device-store"),
    not(feature = "server"),
    not(target_arch = "wasm32")
))]
pub(crate) async fn save(scope: &str, payload: String) -> Result<(), String> {
    let raw = encode(scope, payload)?;
    native::save(scope, raw).await
}

#[cfg(all(
    not(target_arch = "wasm32"),
    any(
        feature = "server",
        not(any(feature = "webview", feature = "device-store"))
    )
))]
pub(crate) async fn load(_: &str) -> Result<Option<String>, String> {
    Ok(None)
}
#[cfg(all(
    not(target_arch = "wasm32"),
    any(
        feature = "server",
        not(any(feature = "webview", feature = "device-store"))
    )
))]
pub(crate) async fn save(_: &str, _: String) -> Result<(), String> {
    Err("The server renderer has no device cache.".into())
}

#[cfg(test)]
mod tests {
    use super::{decode, encode, MAX_BYTES};

    #[test]
    fn envelope_round_trips_and_rejects_stale_or_oversized_payloads() {
        let raw = encode("bootstrap", "{\"a\":1}".to_owned()).unwrap();
        assert_eq!(decode(&raw).as_deref(), Some("{\"a\":1}"));
        assert_eq!(decode("{\"version\":0,\"payload\":\"x\"}"), None);
        assert_eq!(decode("not-json"), None);
        assert!(encode("bootstrap", "x".repeat(MAX_BYTES + 1)).is_err());
    }
}

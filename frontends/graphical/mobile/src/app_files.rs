//! Actual Activity files custody, resolved after the system WebView loop exists.
//! No package/user-index guess, environment/HOME fallback, JS, or new app store.
use std::{
    future::poll_fn,
    os::unix::fs::MetadataExt,
    path::PathBuf,
    sync::{Arc, Mutex},
    task::{Poll, Waker},
};

#[derive(Default)]
struct Reply {
    result: Option<Result<PathBuf, String>>,
    waker: Option<Waker>,
    settled: bool,
}
struct Pending(Arc<Mutex<Reply>>);
impl Drop for Pending {
    fn drop(&mut self) {
        if let Ok(mut state) = self.0.lock() {
            state.settled = true;
            state.result = None;
            state.waker = None;
        }
    }
}

pub(crate) async fn initialize() -> Result<(), String> {
    let old = activity_files("getFilesDir").await?;
    let path = activity_files("getNoBackupFilesDir").await?;
    // Move existing enrollments on APK replacement; Android never backs up this directory.
    for name in ["client-profiles.json", "iroh-client-secret"] {
        let source = old.join(name);
        let destination = path.join(name);
        if source.exists() && !destination.exists() {
            std::fs::rename(&source, &destination)
                .map_err(|error| format!("Couldn't move {name} to no-backup storage: {error}"))?;
        }
    }
    kanto_client::machines_client::set_verified_data_dir(path)
        .map_err(|_| "The Activity files directory differs from captured device custody. No alternate path was selected.".into())
}

async fn activity_files(method: &'static str) -> Result<PathBuf, String> {
    let reply = Arc::new(Mutex::new(Reply::default()));
    let _pending = Pending(reply.clone());
    let timeout = reply.clone();
    // Bounded OS response wait only, not an executor/backend or background feed.
    std::thread::Builder::new().name("kanto-app-files-timeout".into()).spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(15));
        finish(&timeout, Err("The native Activity files directory was not confirmed in time. Reopen the app; no fallback location was selected.".into()));
    }).map_err(|_| "The native files verification deadline could not be started. No alternate path was selected.".to_owned())?;
    let mut dispatched = false;
    poll_fn(move |context| {
        let mut state = match reply.lock() {
            Ok(state) => state,
            Err(_) => return Poll::Ready(Err("Native files custody response is unavailable.".into())),
        };
        if let Some(result) = state.result.take() { state.settled = true; state.waker = None; return Poll::Ready(result); }
        state.waker = Some(context.waker().clone());
        drop(state);
        if !dispatched {
            dispatched = true;
            let response = reply.clone();
            dioxus_desktop::wry::prelude::dispatch(move |env, activity, _webview| {
                if response.lock().map_or(true, |state| state.settled || state.result.is_some()) { return; }
                // JNI types are inferred from the PINNED wry reexport. No raw
                // VM/activity pointers and no application-authored bridge script.
                // Do not clear another native consumer's pre-existing exception.
                if env.exception_check().unwrap_or(true) {
                    finish(&response, Err("The native Activity is not ready for files verification. No alternate path was selected.".into()));
                    return;
                }
                let result = (|| {
                    let file = env.call_method(activity, method, "()Ljava/io/File;", &[]).map_err(|_| ())?.l().map_err(|_| ())?;
                    if file.is_null() { return Err(()); }
                    let path = env.call_method(&file, "getAbsolutePath", "()Ljava/lang/String;", &[]).map_err(|_| ())?.l().map_err(|_| ())?;
                    if path.is_null() { return Err(()); }
                    let path: String = env.get_string(&path.into()).map_err(|_| ())?.into();
                    let original = PathBuf::from(path);
                    if !original.is_absolute() { return Err(()); }
                    let before = std::fs::symlink_metadata(&original).map_err(|_| ())?;
                    if !before.is_dir() || before.file_type().is_symlink() { return Err(()); }
                    // Android's app mount namespace can make a system user-folder
                    // alias a symlink. Resolve THIS Activity File, then confirm the
                    // same physical directory; device-record capture stays strict.
                    let path = env.call_method(&file, "getCanonicalPath", "()Ljava/lang/String;", &[]).map_err(|_| ())?.l().map_err(|_| ())?;
                    if path.is_null() { return Err(()); }
                    let path: String = env.get_string(&path.into()).map_err(|_| ())?.into();
                    let path = PathBuf::from(path);
                    if !path.is_absolute() { return Err(()); }
                    let after = std::fs::symlink_metadata(&path).map_err(|_| ())?;
                    if !after.is_dir() || after.file_type().is_symlink()
                        || (before.dev(), before.ino()) != (after.dev(), after.ino()) { return Err(()); }
                    Ok(path)
                })().map_err(|()| "The native Activity files directory could not be verified. No device path was guessed or changed.".to_owned());
                if result.is_err() && env.exception_check().unwrap_or(false) { let _ = env.exception_clear(); }
                finish(&response, result);
            });
        }
        Poll::Pending
    }).await
}

fn finish(reply: &Mutex<Reply>, result: Result<PathBuf, String>) {
    let wake = {
        let Ok(mut state) = reply.lock() else {
            return;
        };
        if state.settled || state.result.is_some() {
            return;
        }
        state.result = Some(result);
        state.waker.take()
    };
    if let Some(waker) = wake {
        waker.wake();
    }
}

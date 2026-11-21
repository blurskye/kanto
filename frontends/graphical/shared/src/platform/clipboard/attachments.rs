//! Clipboard file acquisition. Never replaces the editor's text paste.
use super::super::notifications::Permit;
use kanto_client::connection::ClientError;
/// Capture browser File handles synchronously: clipboardData is only readable
/// during the paste gesture. The existing upload reads bounded chunks later.
#[cfg(target_arch = "wasm32")]
pub(crate) fn browser_files(
    event: &dioxus::prelude::ClipboardEvent,
) -> Result<Vec<web_sys::File>, ClientError> {
    use wasm_bindgen::JsCast;
    let event = event
        .downcast::<web_sys::Event>()
        .and_then(|event| event.dyn_ref::<web_sys::ClipboardEvent>())
        .ok_or(ClientError::Incompatible)?;
    let files = event
        .clipboard_data()
        .and_then(|clipboard| clipboard.files())
        .ok_or(ClientError::Incompatible)?;
    if files.length() > 32 {
        return Err(ClientError::InvalidRequest);
    }
    let mut remaining = 512.0 * 1024.0 * 1024.0;
    (0..files.length())
        .map(|index| {
            let file = files.get(index).ok_or(ClientError::InvalidResponse)?;
            let size = file.size();
            if !size.is_finite() || size < 0.0 || size > remaining {
                return Err(ClientError::InvalidRequest);
            }
            remaining -= size;
            Ok(file)
        })
        .collect()
}

pub(crate) enum Acquired {
    Image(Vec<u8>),
    #[cfg(all(target_os = "linux", feature = "webview", not(feature = "server")))]
    Files(Vec<kanto_platform::native_files::SelectedFile>),
    #[cfg(all(
        target_os = "android",
        feature = "remote-client",
        not(feature = "server")
    ))]
    Android(Vec<crate::platform::files::Picked>),
}
pub(crate) const SUPPORTED: bool = cfg!(any(
    all(
        target_os = "linux",
        feature = "webview",
        not(feature = "server")
    ),
    all(
        target_os = "android",
        feature = "remote-client",
        not(feature = "server")
    )
));
pub(crate) async fn acquire(permit: Permit) -> Result<Option<Acquired>, ClientError> {
    if !permit.current() {
        return Err(ClientError::StaleContext);
    }
    #[cfg(all(target_os = "linux", feature = "webview", not(feature = "server")))]
    {
        return linux::acquire(permit).await;
    }
    #[cfg(all(
        target_os = "android",
        feature = "remote-client",
        not(feature = "server")
    ))]
    {
        return android(permit).await;
    }
    #[cfg(not(any(
        all(target_os = "linux", feature = "webview", not(feature = "server")),
        all(
            target_os = "android",
            feature = "remote-client",
            not(feature = "server")
        )
    )))]
    {
        Err(ClientError::Incompatible)
    }
}
#[cfg(all(target_os = "linux", feature = "webview", not(feature = "server")))]
mod linux {
    use super::*;
    use std::ffi::{c_char, c_void};
    // GTK3 is already part of the pinned Linux system-WebView. Native Rust FFI,
    // not a spawned clipboard command or app-authored WebView script.
    #[link(name = "gtk-3")]
    unsafe extern "C" {
        fn gtk_clipboard_get(atom: *mut c_void) -> *mut c_void;
        fn gtk_clipboard_request_contents(
            clipboard: *mut c_void,
            target: *mut c_void,
            callback: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void),
            user: *mut c_void,
        );
        fn gtk_selection_data_get_length(data: *mut c_void) -> i32;
        fn gtk_selection_data_get_data(data: *mut c_void) -> *const u8;
        fn gtk_clipboard_request_image(
            clipboard: *mut c_void,
            callback: unsafe extern "C" fn(
                *mut c_void,
                *mut gdk_pixbuf::ffi::GdkPixbuf,
                *mut c_void,
            ),
            user: *mut c_void,
        );
    }
    #[link(name = "gdk-3")]
    unsafe extern "C" {
        fn gdk_atom_intern_static_string(name: *const c_char) -> *mut c_void;
    }
    struct Request {
        permit: Permit,
        send: futures_channel::oneshot::Sender<Result<Option<Acquired>, ClientError>>,
    }
    unsafe extern "C" fn image(
        _clipboard: *mut c_void,
        pixbuf: *mut gdk_pixbuf::ffi::GdkPixbuf,
        user: *mut c_void,
    ) {
        // GTK invokes each request callback once; this is the sole Box owner.
        let request = unsafe { Box::from_raw(user.cast::<Request>()) };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if !request.permit.current() {
                return Err(ClientError::StaleContext);
            }
            if pixbuf.is_null() {
                return Ok(None);
            }
            use gio::glib::translate::from_glib_none;
            let pixbuf: gdk_pixbuf::Pixbuf = unsafe { from_glib_none(pixbuf) };
            if pixbuf.width() <= 0
                || pixbuf.height() <= 0
                || i64::from(pixbuf.width()) * i64::from(pixbuf.height()) > 16_777_216
            {
                return Err(ClientError::InvalidRequest);
            }
            let bytes = pixbuf
                .save_to_bufferv("png", &[])
                .map_err(|_| ClientError::InvalidRequest)?;
            if bytes.len() > 32 * 1024 * 1024 {
                return Err(ClientError::InvalidRequest);
            }
            Ok(Some(Acquired::Image(bytes)))
        }))
        .unwrap_or(Err(ClientError::InvalidRequest));
        let _ = request.send.send(result);
    }
    unsafe extern "C" fn contents(clipboard: *mut c_void, data: *mut c_void, user: *mut c_void) {
        let request = unsafe { Box::from_raw(user.cast::<Request>()) };
        if !request.permit.current() {
            let _ = request.send.send(Err(ClientError::StaleContext));
            return;
        }
        let length = unsafe { gtk_selection_data_get_length(data) };
        if length <= 0 {
            // Files are tried first; image fallback remains in the same GTK
            // owner and never asks for plain text or synthesizes Paste.
            let user = Box::into_raw(request).cast();
            unsafe { gtk_clipboard_request_image(clipboard, image, user) };
            return;
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if length > 65536 {
                return Err(ClientError::InvalidRequest);
            }
            let bytes = unsafe { gtk_selection_data_get_data(data) };
            if bytes.is_null() {
                return Err(ClientError::InvalidResponse);
            }
            let text =
                std::str::from_utf8(unsafe { std::slice::from_raw_parts(bytes, length as usize) })
                    .map_err(|_| ClientError::InvalidResponse)?;
            use gio::prelude::FileExt;
            let mut files = Vec::new();
            for uri in text
                .lines()
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
            {
                if files.len() >= 32 || !uri.starts_with("file:///") {
                    return Err(ClientError::InvalidRequest);
                }
                let path = gio::File::for_uri(uri)
                    .path()
                    .ok_or(ClientError::InvalidRequest)?;
                if !request.permit.current() {
                    return Err(ClientError::StaleContext);
                }
                files.push(
                    kanto_platform::native_files::SelectedFile::capture(&path)
                        .map_err(|_| ClientError::InvalidRequest)?,
                );
            }
            if files.is_empty() {
                Ok(None)
            } else {
                Ok(Some(Acquired::Files(files)))
            }
        }))
        .unwrap_or(Err(ClientError::InvalidRequest));
        let _ = request.send.send(result);
    }
    pub(super) async fn acquire(permit: Permit) -> Result<Option<Acquired>, ClientError> {
        // Context access proves this call is on the owning native WebView task,
        // not server rendering or a worker thread.
        let _window = dioxus::prelude::try_consume_context::<dioxus_desktop::DesktopContext>()
            .ok_or(ClientError::Incompatible)?;
        let (send, receive) = futures_channel::oneshot::channel();
        let request = Box::new(Request {
            permit: permit.clone(),
            send,
        });
        unsafe {
            let clipboard = gtk_clipboard_get(gdk_atom_intern_static_string(c"CLIPBOARD".as_ptr()));
            if clipboard.is_null() {
                return Err(ClientError::Incompatible);
            }
            if !permit.current() {
                return Err(ClientError::StaleContext);
            }
            gtk_clipboard_request_contents(
                clipboard,
                gdk_atom_intern_static_string(c"text/uri-list".as_ptr()),
                contents,
                Box::into_raw(request).cast(),
            );
        }
        let result = receive.await.map_err(|_| ClientError::InvalidResponse)?;
        if !permit.current() {
            return Err(ClientError::StaleContext);
        }
        result
    }
}
#[cfg(all(
    target_os = "android",
    feature = "remote-client",
    not(feature = "server")
))]
async fn android(permit: Permit) -> Result<Option<Acquired>, ClientError> {
    let returned = crate::platform::android::call(move |env, activity| {
        if !permit.current() {
            return Ok(None);
        }
        let class = env.find_class("dev/dioxus/main/AttachmentClipboard")?;
        let bridge = env.new_object(class, "(Landroid/app/Activity;)V", &[activity.into()])?;
        // FDs transfer directly inside this callback. Any subsequent rejection
        // drops all File owners instead of leaking a detached descriptor.
        #[derive(serde::Deserialize)]
        struct Row {
            name: String,
            content_type: String,
            size: u64,
        }
        let result = (|| {
            let text = env
                .call_method(&bridge, "acquire", "()Ljava/lang/String;", &[])?
                .l()?;
            let text: String = env.get_string(&text.into())?.into();
            let rows: Option<Vec<Row>> = serde_json::from_str(&text).map_err(|_| gio_error())?;
            let Some(rows) = rows else {
                return Ok(None);
            };
            if rows.len() > 32 || text.len() > 65536 {
                return Err(gio_error());
            }
            use std::os::fd::FromRawFd;
            let mut files = Vec::new();
            for (index, row) in rows.into_iter().enumerate() {
                if !permit.current() {
                    return Ok(None);
                }
                let fd = env
                    .call_method(&bridge, "takeDescriptor", "(I)I", &[(index as i32).into()])?
                    .i()?;
                if fd < 0 {
                    return Err(gio_error());
                }
                files.push(crate::platform::files::Picked {
                    name: row.name,
                    content_type: row.content_type,
                    size: row.size,
                    preview: None,
                    file: unsafe { std::fs::File::from_raw_fd(fd) },
                });
            }
            if !permit.current() {
                return Ok(None);
            }
            Ok(Some(Acquired::Android(files)))
        })();
        // Always close Kotlin-owned descriptors that were not transferred. File
        // owners already transferred to Rust close on every error/disposal path.
        if result.is_err() {
            let _ = env.exception_clear();
        }
        let closed = env.call_method(&bridge, "close", "()V", &[]);
        if result.is_err() {
            let _ = closed;
        } else {
            closed?;
        }
        result
    })
    .await
    .map_err(|_| ClientError::InvalidRequest)?;
    Ok(returned)
}
#[cfg(all(
    target_os = "android",
    feature = "remote-client",
    not(feature = "server")
))]
fn gio_error() -> dioxus::mobile::wry::prelude::jni::errors::Error {
    dioxus::mobile::wry::prelude::jni::errors::Error::NullPtr("clipboard metadata")
}

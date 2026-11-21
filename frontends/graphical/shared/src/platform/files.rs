//! Android selection uses the requesting Activity's user-granted resolver.
//! JNI carries metadata and a small thumbnail, never the entire file payload.
use kanto_client::connection::ClientError;

pub(crate) struct Picked {
    pub name: String,
    pub content_type: String,
    pub size: u64,
    pub preview: Option<String>,
    pub file: std::fs::File,
}

pub(crate) async fn pick(mime: &'static str) -> Result<Option<Picked>, ClientError> {
    pick_mode(mime, false).await
}
pub(crate) async fn avatar() -> Result<Option<String>, ClientError> {
    let Some(picked) = pick_mode("image/*", true).await? else {
        return Ok(None);
    };
    let vector = picked.content_type == "image/svg+xml"
        || picked.name.to_ascii_lowercase().ends_with(".svg");
    if !vector {
        if let Some(preview) = picked
            .preview
            .filter(|p| kanto_contracts::avatars::raster(p))
        {
            return Ok(Some(preview));
        }
    }
    blocking::unblock(move || {
        use std::io::Read;
        let mut bytes = Vec::new();
        picked
            .file
            .take(super::avatar::MAX_SVG_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| ClientError::InvalidRequest)?;
        super::avatar::svg(&bytes).map(Some)
    })
    .await
}
async fn pick_mode(mime: &'static str, avatar: bool) -> Result<Option<Picked>, ClientError> {
    use dioxus::mobile::wry::WebViewExtAndroid;
    let handle = {
        let window = dioxus::prelude::try_consume_context::<dioxus::mobile::DesktopContext>()
            .ok_or(ClientError::Incompatible)?;
        window.webview.handle()
    };
    let (send, receive) = futures_channel::oneshot::channel();
    handle.exec(move |env, activity, _| {
        let result: Result<_, ClientError> = (|| {
            let mime = env
                .new_string(mime)
                .map_err(|_| ClientError::InvalidRequest)?;
            let future = env
                .call_method(
                    activity,
                    if avatar {
                        "pickAvatarAttachment"
                    } else {
                        "pickAttachment"
                    },
                    "(Ljava/lang/String;)Ljava/util/concurrent/CompletableFuture;",
                    &[(&mime).into()],
                )
                .and_then(|v| v.l())
                .map_err(|_| ClientError::InvalidRequest)?;
            let future = env
                .new_global_ref(future)
                .map_err(|_| ClientError::InvalidRequest)?;
            let activity = env
                .new_global_ref(activity)
                .map_err(|_| ClientError::InvalidRequest)?;
            let vm = env.get_java_vm().map_err(|_| ClientError::InvalidRequest)?;
            Ok((future, activity, vm))
        })();
        if result.is_err() {
            let _ = env.exception_clear();
        }
        let _ = send.send(result);
    });
    let (future, activity, vm) = receive.await.map_err(|_| ClientError::InvalidRequest)??;
    // The blocking closure constructs the File before returning. If its receiver
    // was disposed while the picker was open, dropping its result closes the FD.
    blocking::unblock(move || {
        let mut env = vm
            .attach_current_thread()
            .map_err(|_| ClientError::InvalidRequest)?;
        let result: Result<_, ClientError> = (|| {
            let object = env
                .call_method(future.as_obj(), "get", "()Ljava/lang/Object;", &[])
                .and_then(|v| v.l())
                .map_err(|_| ClientError::InvalidRequest)?;
            let text: String = env
                .get_string(&object.into())
                .map_err(|_| ClientError::InvalidRequest)?
                .into();
            #[derive(serde::Deserialize)]
            struct Metadata {
                name: String,
                content_type: String,
                size: u64,
                preview: Option<String>,
                uri: String,
            }
            let Some(metadata) = serde_json::from_str::<Option<Metadata>>(&text)
                .map_err(|_| ClientError::InvalidResponse)?
            else {
                return Ok(None);
            };
            let uri = env
                .new_string(metadata.uri)
                .map_err(|_| ClientError::InvalidRequest)?;
            let fd = env
                .call_method(
                    activity.as_obj(),
                    "openAttachmentDescriptor",
                    "(Ljava/lang/String;)I",
                    &[(&uri).into()],
                )
                .and_then(|v| v.i())
                .map_err(|_| ClientError::InvalidRequest)?;
            if fd < 0 {
                return Err(ClientError::InvalidResponse);
            }
            use std::os::fd::FromRawFd;
            // SAFETY: openAttachmentDescriptor calls ParcelFileDescriptor.detachFd;
            // this is its sole ownership transfer. File closes it exactly once.
            let file = unsafe { std::fs::File::from_raw_fd(fd) };
            Ok(Some(Picked {
                name: metadata.name,
                content_type: metadata.content_type,
                size: metadata.size,
                preview: metadata.preview,
                file,
            }))
        })();
        if result.is_err() {
            let _ = env.exception_clear();
        }
        result
    })
    .await
}

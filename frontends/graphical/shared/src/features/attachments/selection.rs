//! Frontend-selected byte custody. Preview resources and readers are local to
//! the choosing window; only bounded byte chunks cross the daemon connection.
use super::*;
use std::{future::Future, pin::Pin, rc::Rc};

type ReadChunk = Pin<Box<dyn Future<Output = Result<Vec<u8>, ClientError>>>>;
pub(crate) struct Selection {
    pub file: StoredAttachment,
    pub(super) image: Option<Rc<Image>>,
    pub(super) video: Option<super::video::Local>,
    pub read: Box<dyn Fn(u64) -> ReadChunk>,
}
#[derive(PartialEq, Eq)]
pub(super) struct Image(pub String);
impl std::fmt::Display for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
impl Drop for Image {
    fn drop(&mut self) {
        #[cfg(target_arch = "wasm32")]
        if self.0.starts_with("blob:") {
            let _ = web_sys::Url::revoke_object_url(&self.0);
        }
    }
}
impl Image {
    pub(super) fn data(mime: &str, bytes: &[u8]) -> Rc<Self> {
        Rc::new(Self(format!(
            "data:{mime};base64,{}",
            STANDARD.encode(bytes)
        )))
    }
}

pub(crate) fn file(
    file: FileData,
) -> Pin<Box<dyn Future<Output = Result<Option<Selection>, ClientError>>>> {
    let metadata = StoredAttachment {
        id: String::new(),
        name: file.name(),
        size: file.size(),
        content_type: file
            .content_type()
            .unwrap_or_else(|| "application/octet-stream".into()),
    };
    #[cfg(target_arch = "wasm32")]
    {
        let selected = file.inner().downcast_ref::<web_sys::File>().cloned();
        return Box::pin(async move {
            let file = selected.ok_or(ClientError::InvalidRequest)?;
            Ok(Some(browser_file(file, metadata)))
        });
    }
    #[cfg(all(not(target_arch = "wasm32"), feature = "webview"))]
    {
        // Capture the descriptor now, not a path to reopen after the queue moves.
        let selected = kanto_platform::native_files::SelectedFile::capture(&file.path())
            .map_err(|_| ClientError::InvalidRequest);
        return Box::pin(async move {
            let selected = std::sync::Arc::new(selected?);
            let mut metadata = metadata;
            metadata.size = selected.size;
            metadata.name = selected.name.clone();
            #[cfg(all(target_os = "linux", feature = "webview"))]
            let image = {
                static DECODERS: async_lock::Semaphore = async_lock::Semaphore::new(4);
                let decoder = DECODERS.acquire().await;
                let file = selected.clone();
                blocking::unblock(move || {
                    let _decoder = decoder;
                    let stream = gio::ReadInputStream::new_seekable(file.duplicate().ok()?);
                    let image = gdk_pixbuf::Pixbuf::from_stream_at_scale(
                        &stream,
                        256,
                        256,
                        true,
                        None::<&gio::Cancellable>,
                    )
                    .ok()?;
                    let image = image.apply_embedded_orientation().unwrap_or(image);
                    image.save_to_bufferv("png", &[]).ok()
                })
                .await
                .map(|bytes| Image::data("image/png", &bytes))
            };
            #[cfg(not(all(target_os = "linux", feature = "webview")))]
            let image = None;
            let video = metadata
                .is_video()
                .then(|| {
                    selected
                        .duplicate()
                        .ok()
                        .map(|file| super::video::Local(std::sync::Arc::new(file)))
                })
                .flatten();
            Ok(Some(Selection {
                file: metadata,
                image,
                video,
                read: Box::new(move |offset| {
                    let file = selected.clone();
                    Box::pin(async move {
                        blocking::unblock(move || {
                            file.read_chunk(offset)
                                .map_err(|_| ClientError::InvalidRequest)
                        })
                        .await
                    })
                }),
            }))
        });
    }
    #[cfg(all(not(target_arch = "wasm32"), not(feature = "webview")))]
    {
        let _ = metadata;
        Box::pin(async { Err(ClientError::Incompatible) })
    }
}

#[cfg(target_arch = "wasm32")]
pub(super) fn browser_file(file: web_sys::File, metadata: StoredAttachment) -> Selection {
    let image = if metadata.is_image() {
        web_sys::Url::create_object_url_with_blob(&file)
            .ok()
            .map(|url| Rc::new(Image(url)))
    } else {
        None
    };
    let video = metadata
        .is_video()
        .then(|| {
            web_sys::Url::create_object_url_with_blob(&file)
                .ok()
                .map(|url| super::video::Local(Rc::new(Image(url))))
        })
        .flatten();
    Selection {
        file: metadata,
        image,
        video,
        read: Box::new(move |offset| {
            let file = file.clone();
            Box::pin(async move {
                let end = offset
                    .checked_add(ATTACHMENT_CHUNK_BYTES as u64)
                    .ok_or(ClientError::InvalidRequest)?;
                let blob = file
                    .slice_with_f64_and_f64(offset as f64, end as f64)
                    .map_err(|_| ClientError::InvalidRequest)?;
                let buffer = wasm_bindgen_futures::JsFuture::from(blob.array_buffer())
                    .await
                    .map_err(|_| ClientError::InvalidRequest)?;
                Ok(web_sys::js_sys::Uint8Array::new(&buffer).to_vec())
            })
        }),
    }
}

#[cfg(all(
    target_os = "android",
    feature = "remote-client",
    not(feature = "server")
))]
pub(crate) async fn android(mime: &'static str) -> Result<Option<Selection>, ClientError> {
    let Some(picked) = crate::platform::files::pick(mime).await? else {
        return Ok(None);
    };
    let file = StoredAttachment {
        id: String::new(),
        name: picked.name,
        content_type: picked.content_type,
        size: picked.size,
    };
    let image = picked.preview.map(|url| Rc::new(Image(url)));
    let video = file
        .is_video()
        .then(|| {
            picked
                .file
                .try_clone()
                .ok()
                .map(|file| super::video::Local(std::sync::Arc::new(file)))
        })
        .flatten();
    let reader = std::sync::Arc::new(std::sync::Mutex::new((picked.file, 0u64)));
    Ok(Some(Selection {
        file,
        image,
        video,
        read: Box::new(move |offset| {
            let reader = reader.clone();
            Box::pin(async move {
                blocking::unblock(move || {
                    use std::io::Read;
                    let mut reader = reader.lock().map_err(|_| ClientError::InvalidRequest)?;
                    if reader.1 != offset {
                        return Err(ClientError::InvalidRequest);
                    }
                    let mut bytes = Vec::with_capacity(ATTACHMENT_CHUNK_BYTES);
                    (&mut reader.0)
                        .take(ATTACHMENT_CHUNK_BYTES as u64)
                        .read_to_end(&mut bytes)
                        .map_err(|_| ClientError::InvalidRequest)?;
                    reader.1 += bytes.len() as u64;
                    Ok(bytes)
                })
                .await
            })
        }),
    }))
}

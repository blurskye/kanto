//! Saved preference gate around the existing acquisition/upload owner. Text
//! paste, native selection/Undo/IME and composer bytes remain untouched.
use super::*;
use crate::{
    features::device_preferences::DeviceExperience,
    platform::{
        clipboard::attachments::{self as native, Acquired},
        notifications::Permit,
    },
};
use std::rc::Rc;
#[component]
pub(crate) fn PasteAttachment(app: Signal<AppState>) -> Element {
    let device = try_consume_context::<DeviceExperience>();
    let allowed = native::SUPPORTED
        && device.is_some_and(|d| (d.ready)() && (d.value)().chat.paste_attachments);
    rsx! {Button {r#type:"button",class:"composer-menu-row hover:bg-kanto-hover",disabled:!allowed,onclick:move |_|paste_attachment(app),
        "Paste attachment" }
        if !native::SUPPORTED {span {class:"settings-release-help","Pasting attachments from the clipboard is not available here."}}
        else if device.is_none() {span {class:"settings-release-help","Pasting attachments is not available right now."}}
        else if !allowed {span {class:"settings-release-help","Attachment paste is turned off, or your device settings have not loaded."}}
    }
}
pub(crate) fn paste_attachment(mut app: Signal<AppState>) {
    let Some(device) = try_consume_context::<DeviceExperience>() else {
        app.write().chat.attachment_error =
            Some("Device attachment settings have not loaded.".into());
        return;
    };
    let Some(permit) = device.paste_permit() else {
        app.write().chat.attachment_error =
            Some("Attachment paste is turned off, or your device settings have not loaded.".into());
        return;
    };
    let Some(owner) = acquisition::capture(app) else {
        permit.revoke();
        return;
    };
    let revision = device.value.peek().revision;
    let source = owner.source.clone();
    source.spawn(async move {
        if !owner.current() || !permit.current(){permit.revoke();return;}
        let result=native::acquire(permit.clone()).await;
        if !owner.current() || !permit.current() || !device.ready.try_peek().is_ok_and(|v|*v) || !device.value.try_peek().is_ok_and(|v|v.revision==revision && v.chat.paste_attachments) {permit.revoke();return;}
        match result {
            Ok(Some(acquired))=>match selections(acquired,permit.clone()) {
                Ok(rows)=>for row in rows {let metadata=row.file.clone();begin_upload(app,owner.clone(),metadata,std::future::ready(Ok(Some(row))));},
                Err(_)=> {permit.revoke();app.write().chat.attachment_error=Some("The clipboard attachment could not be added. Your draft was kept.".into());},
            },
            Ok(None)=>{permit.revoke();app.write().chat.attachment_error=Some("The clipboard has no file to attach.".into());},
            Err(_)=>{permit.revoke();app.write().chat.attachment_error=Some("Couldn't read the clipboard. Check clipboard access or choose the file instead.".into());},
        }
    });
}
struct ReaderPermit(Permit);
impl Drop for ReaderPermit {
    fn drop(&mut self) {
        self.0.revoke();
    }
}
fn selections(
    acquired: Acquired,
    permit: Permit,
) -> Result<Vec<selection::Selection>, ClientError> {
    // Keep native custody live until the existing upload drops its last reader.
    // Afterwards the root prunes the permit; successful pastes do not exhaust a
    // forever-growing acquisition list.
    let guard = Rc::new(ReaderPermit(permit));
    match acquired {
        Acquired::Image(bytes) => {
            if bytes.is_empty() || bytes.len() > 32 * 1024 * 1024 {
                return Err(ClientError::InvalidRequest);
            }
            let bytes = Rc::new(bytes);
            let image = selection::Image::data("image/png", &bytes);
            Ok(vec![selection::Selection {
                file: StoredAttachment {
                    id: String::new(),
                    name: "Clipboard image.png".into(),
                    content_type: "image/png".into(),
                    size: bytes.len() as u64,
                },
                image: Some(image),
                video: None,
                read: Box::new(move |offset| {
                    let bytes = bytes.clone();
                    let guard = guard.clone();
                    Box::pin(async move {
                        if !guard.0.current() {
                            return Err(ClientError::StaleContext);
                        }
                        let start =
                            usize::try_from(offset).map_err(|_| ClientError::InvalidRequest)?;
                        if start > bytes.len() {
                            return Err(ClientError::InvalidRequest);
                        }
                        Ok(bytes[start
                            ..bytes
                                .len()
                                .min(start.saturating_add(ATTACHMENT_CHUNK_BYTES))]
                            .to_vec())
                    })
                }),
            }])
        }
        #[cfg(all(target_os = "linux", feature = "webview", not(feature = "server")))]
        Acquired::Files(files) => Ok(files
            .into_iter()
            .map(|file| {
                let file = std::sync::Arc::new(file);
                let guard = guard.clone();
                selection::Selection {
                    file: StoredAttachment {
                        id: String::new(),
                        name: file.name.clone(),
                        size: file.size,
                        content_type: "application/octet-stream".into(),
                    },
                    image: None,
                    video: None,
                    read: Box::new(move |offset| {
                        let file = file.clone();
                        let guard = guard.clone();
                        Box::pin(async move {
                            let permit = guard.0.clone();
                            blocking::unblock(move || {
                                if !permit.current() {
                                    return Err(ClientError::StaleContext);
                                }
                                let bytes = file
                                    .read_chunk(offset)
                                    .map_err(|_| ClientError::InvalidRequest)?;
                                if !permit.current() {
                                    return Err(ClientError::StaleContext);
                                }
                                Ok(bytes)
                            })
                            .await
                        })
                    }),
                }
            })
            .collect()),
        #[cfg(all(
            target_os = "android",
            feature = "remote-client",
            not(feature = "server")
        ))]
        Acquired::Android(files) => Ok(files
            .into_iter()
            .map(|picked| {
                let metadata = StoredAttachment {
                    id: String::new(),
                    name: picked.name,
                    content_type: picked.content_type,
                    size: picked.size,
                };
                let reader = std::sync::Arc::new(std::sync::Mutex::new((picked.file, 0u64)));
                let guard = guard.clone();
                selection::Selection {
                    file: metadata,
                    image: None,
                    video: None,
                    read: Box::new(move |offset| {
                        let reader = reader.clone();
                        let guard = guard.clone();
                        Box::pin(async move {
                            let permit = guard.0.clone();
                            blocking::unblock(move || {
                                use std::io::Read;
                                if !permit.current() {
                                    return Err(ClientError::StaleContext);
                                }
                                let mut reader =
                                    reader.lock().map_err(|_| ClientError::InvalidRequest)?;
                                if reader.1 != offset {
                                    return Err(ClientError::InvalidRequest);
                                }
                                let mut bytes = Vec::new();
                                (&mut reader.0)
                                    .take(ATTACHMENT_CHUNK_BYTES as u64)
                                    .read_to_end(&mut bytes)
                                    .map_err(|_| ClientError::InvalidRequest)?;
                                reader.1 += bytes.len() as u64;
                                if !permit.current() {
                                    return Err(ClientError::StaleContext);
                                }
                                Ok(bytes)
                            })
                            .await
                        })
                    }),
                }
            })
            .collect()),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn captured_acquisition_reads_exact_chunks_and_revocation_blocks_later_upload() {
        use std::task::{Context, Poll, Waker};
        let permit = Permit::default();
        let bytes = (0..ATTACHMENT_CHUNK_BYTES + 7)
            .map(|i| (i % 251) as u8)
            .collect::<Vec<_>>();
        let mut rows = selections(Acquired::Image(bytes.clone()), permit.clone()).unwrap();
        let selection = rows.remove(0);
        let mut context = Context::from_waker(Waker::noop());
        let mut first = (selection.read)(0);
        assert_eq!(
            first.as_mut().poll(&mut context),
            Poll::Ready(Ok(bytes[..ATTACHMENT_CHUNK_BYTES].to_vec()))
        );
        permit.revoke();
        let mut tail = (selection.read)(ATTACHMENT_CHUNK_BYTES as u64);
        assert_eq!(
            tail.as_mut().poll(&mut context),
            Poll::Ready(Err(ClientError::StaleContext))
        );
    }
}

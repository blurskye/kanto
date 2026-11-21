//! Native media controls over local custody or authenticated bounded ranges.
use super::*;
use crate::platform::diagnostics::media as log;
use std::rc::Rc;
mod cache;
pub(super) use cache::Cache;

// A random-access source streams these containers without downloading all bytes.
// Unknown containers retain the file-descriptor fallback; codec support is still
// decided by the OS, never inferred from a filename.
#[cfg(any(target_os = "android", test))]
fn streamable(content_type: &str) -> bool {
    matches!(
        content_type,
        "video/mp4"
            | "video/webm"
            | "video/x-matroska"
            | "video/3gpp"
            | "video/3gpp2"
            | "video/quicktime"
            | "video/mp2t"
            | "video/mpeg"
    )
}

#[cfg(all(
    target_os = "android",
    feature = "remote-client",
    not(feature = "server")
))]
mod android;
#[cfg(all(
    target_os = "android",
    feature = "remote-client",
    not(feature = "server")
))]
pub(super) use android::Player;

#[derive(Clone)]
pub(super) struct Local(
    #[cfg(target_arch = "wasm32")] pub Rc<selection::Image>,
    #[cfg(not(target_arch = "wasm32"))] pub std::sync::Arc<std::fs::File>,
);
impl PartialEq for Local {
    fn eq(&self, other: &Self) -> bool {
        #[cfg(target_arch = "wasm32")]
        {
            Rc::ptr_eq(&self.0, &other.0)
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            std::sync::Arc::ptr_eq(&self.0, &other.0)
        }
    }
}

#[cfg(unix)]
impl Local {
    fn read(&self, offset: u64, count: usize) -> Result<Vec<u8>, ClientError> {
        use std::os::unix::fs::FileExt;
        if count > ATTACHMENT_CHUNK_BYTES {
            return Err(ClientError::InvalidRequest);
        }
        let mut bytes = vec![0; count];
        self.0
            .read_exact_at(&mut bytes, offset)
            .map_err(|_| ClientError::InvalidRequest)?;
        Ok(bytes)
    }
}

// Browsing tiles must not allocate decoders, issue range reads or register
// native asset handlers. Playback belongs only to the explicit root preview.
#[component]
pub(super) fn Poster() -> Element {
    rsx! {
        div { class: "attachment-video-poster", aria_hidden: "true",
            svg { view_box: "0 0 24 24", width: "28", height: "28", fill: "none", stroke: "currentColor", stroke_width: "1.5", stroke_linejoin: "round",
                rect { x: "3", y: "6", width: "13", height: "12", rx: "2" }
                path { d: "M16 9l5-3v12l-5-3" }
            }
        }
    }
}

#[cfg(not(all(
    target_os = "android",
    feature = "remote-client",
    not(feature = "server")
)))]
#[component]
pub(super) fn Player(
    app: Signal<AppState>,
    file: StoredAttachment,
    #[props(default)] local: Option<Local>,
    #[props(default)] poster: Option<Rc<selection::Image>>,
) -> Element {
    let target = Target::capture(&app.peek());
    let source = run_view::capture(app);
    let mut failed = use_signal(|| false);
    let media_id = use_hook(|| {
        let id = crate::platform::clock::now_nanos();
        log(format!(
            "player={id} mount local={} bytes={}",
            local.is_some(),
            file.size
        ));
        id
    });
    use_drop(move || log(format!("player={media_id} unmount")));
    let pending_source = file.id.is_empty() && (local.is_none() || file.size == 0);
    #[cfg(any(
        all(
            target_os = "android",
            feature = "remote-client",
            not(feature = "server")
        ),
        all(feature = "webview", not(feature = "server"))
    ))]
    let url = {
        #[cfg(not(target_os = "android"))]
        use dioxus::desktop as host;
        #[cfg(target_os = "android")]
        use dioxus::mobile as host;
        use host::wry::http::Response;
        let name = use_hook(|| format!("kanto-media-{}", crate::platform::clock::now_nanos()));
        let media = file.clone();
        host::use_asset_handler(&name, move |request, responder| {
            let local = local.clone();
            let file = media.clone();
            let source = source.clone();
            let target = target.clone();
            spawn(async move {
                let started = std::time::Instant::now();
                log(format!(
                    "player={media_id} range start head={}",
                    request.method() == "HEAD"
                ));
                let result = async {
                    if !source.authority_current()
                        || !target.current(&app.peek())
                        || !file.is_video()
                    {
                        return Err(ClientError::StaleContext);
                    }
                    if request.method() != "GET" && request.method() != "HEAD" {
                        return Err(ClientError::InvalidRequest);
                    }
                    let total = file.size;
                    let header = request
                        .headers()
                        .get("range")
                        .map(|h| h.to_str())
                        .transpose()
                        .map_err(|_| ClientError::InvalidRequest)?;
                    let (offset, count) =
                        kanto_contracts::attachments::media::byte_range(header, total)
                            .ok_or(ClientError::InvalidRequest)?;
                    log(format!(
                        "player={media_id} range offset={offset} count={count} total={total}"
                    ));
                    let mut bytes = if request.method() == "HEAD" {
                        Vec::new()
                    } else if let Some(local) = local {
                        blocking::unblock(move || local.read(offset, count)).await?
                    } else {
                        let c = source
                            .connection
                            .endpoint
                            .as_ref()
                            .map_err(Clone::clone)?
                            .attachment_chunk(
                                target
                                    .directory(&app.peek())
                                    .ok_or(ClientError::InvalidRequest)?,
                                file.id,
                                offset,
                            )
                            .await?;
                        if c.total != total {
                            return Err(ClientError::InvalidResponse);
                        }
                        STANDARD
                            .decode(c.data_base64)
                            .map_err(|_| ClientError::InvalidResponse)?
                    };
                    if !source.authority_current() || !target.current(&app.peek()) {
                        return Err(ClientError::StaleContext);
                    }
                    bytes.truncate(count);
                    if request.method() != "HEAD" && bytes.len() != count {
                        return Err(ClientError::InvalidResponse);
                    }
                    let mut response = Response::builder()
                        .status(if request.method() == "HEAD" { 200 } else { 206 })
                        .header("content-type", file.content_type)
                        .header("accept-ranges", "bytes")
                        .header("cache-control", "no-store")
                        .header("x-content-type-options", "nosniff");
                    if request.method() == "HEAD" {
                        response = response.header("content-length", total);
                    } else {
                        response = response.header("content-length", count).header(
                            "content-range",
                            format!("bytes {offset}-{}/{total}", offset + count as u64 - 1),
                        );
                    }
                    response
                        .body(bytes)
                        .map_err(|_| ClientError::InvalidResponse)
                }
                .await;
                match &result {
                    Ok(response) => log(format!(
                        "player={media_id} range complete status={} bytes={} ms={}",
                        response.status(),
                        response.body().len(),
                        started.elapsed().as_millis()
                    )),
                    Err(error) => log(format!(
                        "player={media_id} range failed kind={error:?} ms={}",
                        started.elapsed().as_millis()
                    )),
                }
                responder.respond(result.unwrap_or_else(|_| {
                    Response::builder()
                        .status(403)
                        .header("cache-control", "no-store")
                        .body(Vec::new())
                        .unwrap()
                }));
            });
        });
        format!("/{name}")
    };
    #[cfg(not(any(
        all(
            target_os = "android",
            feature = "remote-client",
            not(feature = "server")
        ),
        all(feature = "webview", not(feature = "server"))
    )))]
    let url = {
        let _ = source;
        #[cfg(target_arch = "wasm32")]
        let original = local.as_ref().map(|file| file.0 .0.clone());
        #[cfg(not(target_arch = "wasm32"))]
        let original = None::<String>;
        original
            .or_else(|| {
                let binding = target.binding.as_ref()?;
                let project = target.directory(&app.peek())?;
                if file.id.is_empty() {
                    return None;
                }
                use kanto_contracts::attachments::media::encode_segment as e;
                Some(format!(
                    "/media/attachments/{}/{}/{}/{}",
                    e(&binding.runtime_id),
                    e(&binding.session_id),
                    e(&project),
                    e(&file.id)
                ))
            })
            .unwrap_or_default()
    };
    let waiting = pending_source || url.is_empty();
    rsx! {
        if !waiting && !failed() {
            crate::primitives::controls::Video { class: "media-preview-video",
                src: url, poster: poster.as_ref().map(ToString::to_string), controls: true,
                playsinline: true, preload: "metadata",
                aria_label: "Play {file.name}", tabindex: "0",
                onloadedmetadata: move |_| log(format!("player={media_id} metadata ready")),
                onplaying: move |_| log(format!("player={media_id} playing")),
                onpause: move |_| log(format!("player={media_id} paused")),
                onseeking: move |_| log(format!("player={media_id} seeking")),
                onseeked: move |_| log(format!("player={media_id} seeked")),
                onstalled: move |_| log(format!("player={media_id} stalled")),
                onended: move |_| log(format!("player={media_id} ended")),
                onerror: move |_| { log(format!("player={media_id} media error")); failed.set(true); },
            }
        }
        if failed() { p { class: "media-preview-error", role: "alert", "This video could not be played on this device." } }
        if waiting { p { class: "media-preview-error", role: "status", "Video will be ready when the upload finishes." } }
    }
}

#[cfg(any(target_os = "android", all(test, unix)))]
fn anonymous_spool(directory: &std::path::Path) -> Result<std::fs::File, ClientError> {
    use std::os::unix::fs::OpenOptionsExt;
    let path = directory.join(format!(
        ".video-{}-{}",
        std::process::id(),
        crate::platform::clock::now_nanos()
    ));
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .map_err(|_| ClientError::InvalidRequest)?;
    // No named payload survives cancellation, activity destruction or process death.
    std::fs::remove_file(path).map_err(|_| ClientError::InvalidRequest)?;
    Ok(file)
}

#[cfg(any(target_os = "android", all(test, unix)))]
fn decode_chunk(
    chunk: kanto_contracts::attachments::AttachmentChunk,
    id: &str,
    offset: u64,
    total: u64,
) -> Result<Vec<u8>, ClientError> {
    if chunk.id != id
        || chunk.offset != offset
        || chunk.total != total
        || offset >= total
        || chunk.data_base64.len() > ATTACHMENT_CHUNK_BYTES.div_ceil(3) * 4
    {
        return Err(ClientError::InvalidResponse);
    }
    let bytes = STANDARD
        .decode(chunk.data_base64)
        .map_err(|_| ClientError::InvalidResponse)?;
    if bytes.len() as u64 != (total - offset).min(ATTACHMENT_CHUNK_BYTES as u64) {
        return Err(ClientError::InvalidResponse);
    }
    Ok(bytes)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn native_spool_is_anonymous_and_chunks_are_exact_and_context_bound() {
        use kanto_contracts::attachments::AttachmentChunk;
        let dir = std::env::temp_dir().join(format!(
            "kanto-spool-test-{}-{}",
            std::process::id(),
            crate::platform::clock::now_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let file = anonymous_spool(&dir).unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        assert!(file.metadata().is_ok());
        drop(file);
        std::fs::remove_dir(dir).unwrap();
        let chunk = AttachmentChunk {
            id: "a".into(),
            offset: 3,
            total: 6,
            data_base64: STANDARD.encode(b"abc"),
        };
        assert_eq!(decode_chunk(chunk.clone(), "a", 3, 6).unwrap(), b"abc");
        for (id, offset, total) in [
            ("b", 3, 6),
            ("a", 2, 6),
            ("a", 3, 7),
            ("a", 6, 6),
            ("a", u64::MAX, 6),
        ] {
            assert!(decode_chunk(chunk.clone(), id, offset, total).is_err());
        }
        let mut short = chunk.clone();
        short.data_base64 = STANDARD.encode(b"ab");
        assert!(decode_chunk(short, "a", 3, 6).is_err());
        let mut large = chunk;
        large.data_base64 = "a".repeat(ATTACHMENT_CHUNK_BYTES.div_ceil(3) * 4 + 1);
        assert!(decode_chunk(large, "a", 3, 6).is_err());
    }

    #[test]
    fn playback_seeking_does_not_move_the_upload_descriptor() {
        use std::io::{Read, Seek, Write};
        let path = std::env::temp_dir().join(format!(
            "kanto-media-{}-{}",
            std::process::id(),
            crate::platform::clock::now_nanos()
        ));
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        std::fs::remove_file(path).unwrap();
        file.write_all(b"abcdef").unwrap();
        file.rewind().unwrap();
        let local = Local(std::sync::Arc::new(file.try_clone().unwrap()));
        let mut read = [0; 2];
        file.read_exact(&mut read).unwrap();
        assert_eq!(&read, b"ab");
        assert_eq!(local.read(4, 2).unwrap(), b"ef");
        file.read_exact(&mut read).unwrap();
        assert_eq!(&read, b"cd");
        assert!(local.read(0, ATTACHMENT_CHUNK_BYTES + 1).is_err());
        assert!(local.read(u64::MAX, 2).is_err());
    }
}

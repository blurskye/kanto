//! Native random-access decoding with root-owned cached pages. Only unknown
//! containers use the full-file fallback; both paths use the same bounded reads.
use super::*;
use crate::platform::video::{Presentation, Session};
use std::sync::Arc;

async fn page(
    app: Signal<AppState>,
    source: &run_view::Source,
    target: &Target,
    scope: &super::super::library::Scope,
    cache: &Cache,
    file: &StoredAttachment,
    offset: u64,
) -> Result<Arc<Vec<u8>>, ClientError> {
    if !source.authority_current()
        || !target.current(&app.peek())
        || super::super::library::scope(&app.peek()).as_ref() != Some(scope)
    {
        return Err(ClientError::StaleContext);
    }
    if offset >= file.size || offset % ATTACHMENT_CHUNK_BYTES as u64 != 0 {
        return Err(ClientError::InvalidRequest);
    }
    if let Some(bytes) = cache.get(scope, &file.id, file.size, offset) {
        log(format!(
            "native page hit offset={offset} bytes={}",
            bytes.len()
        ));
        return Ok(bytes);
    }
    let started = std::time::Instant::now();
    let chunk = source
        .connection
        .endpoint
        .as_ref()
        .map_err(Clone::clone)?
        .attachment_chunk(
            target
                .directory(&app.peek())
                .ok_or(ClientError::InvalidRequest)?,
            file.id.clone(),
            offset,
        )
        .await?;
    if !source.authority_current() || !target.current(&app.peek()) {
        return Err(ClientError::StaleContext);
    }
    let bytes = Arc::new(decode_chunk(chunk, &file.id, offset, file.size)?);
    log(format!(
        "native page fetched offset={offset} bytes={} ms={}",
        bytes.len(),
        started.elapsed().as_millis()
    ));
    cache.insert(
        scope.clone(),
        file.id.clone(),
        file.size,
        offset,
        bytes.clone(),
    );
    Ok(bytes)
}

#[component]
pub(in crate::features::attachments) fn Player(
    app: Signal<AppState>,
    file: StoredAttachment,
    #[props(default)] local: Option<Local>,
    #[props(default)] poster: Option<Rc<selection::Image>>,
    #[props(default)] return_to: String,
) -> Element {
    let appearance = try_consume_context::<crate::features::appearance::Appearance>();
    let reduced = appearance.is_some_and(|a| a.value().reduce_motion(*a.system.read()));
    let mut presented = use_signal(|| false);
    let session = use_hook(|| Session::new().map(Rc::new));
    let cleanup = session.clone();
    use_drop(move || {
        if let Ok(session) = cleanup {
            session.close();
        }
    });
    let mut failed = use_signal(|| false);
    let waiting = file.size == 0 || (file.id.is_empty() && local.is_none());
    use_future(move || {
        let session = session.clone();
        let file = file.clone();
        let local = local.clone();
        let poster = poster.clone();
        let return_to = return_to.clone();
        let source = run_view::capture(app);
        let target = Target::capture(&app.peek());
        async move {
            if waiting {
                return;
            }
            let Ok(session) = session else {
                failed.set(true);
                return;
            };
            let current = || source.authority_current() && target.current(&app.peek());
            let result: Result<(), ClientError> = async {
                if !current() || !file.is_video() {
                    return Err(ClientError::StaleContext);
                }
                let streaming = local.is_none() && streamable(&file.content_type);
                let origin = crate::primitives::focus::current().rect(&return_to).await;
                if !current() {
                    return Err(ClientError::StaleContext);
                }
                let poster = poster
                    .as_ref()
                    .and_then(|image| {
                        if !image.0.starts_with("data:image/") {
                            return None;
                        }
                        let (_, data) = image.0.split_once(";base64,")?;
                        (data.len() <= ATTACHMENT_PREVIEW_BYTES)
                            .then(|| STANDARD.decode(data).ok())
                            .flatten()
                    })
                    .unwrap_or_default();
                session
                    .open(
                        local.as_ref().map(|l| l.0.clone()),
                        file.size,
                        file.name.clone(),
                        streaming,
                        Presentation {
                            origin,
                            poster,
                            reduced,
                        },
                    )
                    .await?;
                presented.set(true);
                // Upgrade only the native owner's poster, in parallel with first
                // range authorization/decoding. Never delay or replay its entry.
                if !file.id.is_empty() {
                    let session = session.clone();
                    let source = source.clone();
                    let target = target.clone();
                    let id = file.id.clone();
                    spawn(async move {
                        let (Ok(endpoint), Some(project)) =
                            (&source.connection.endpoint, target.directory(&app.peek()))
                        else {
                            return;
                        };
                        let Ok(preview) =
                            endpoint.attachment_preview(project, id.clone(), true).await
                        else {
                            return;
                        };
                        if !source.authority_current()
                            || !target.current(&app.peek())
                            || preview.id != id
                        {
                            return;
                        }
                        let Some(png) = preview
                            .png_base64
                            .filter(|png| png.len() <= ATTACHMENT_EXPANDED_PREVIEW_BYTES)
                        else {
                            return;
                        };
                        if let Ok(bytes) = STANDARD.decode(png) {
                            session.poster(bytes);
                        }
                    });
                }
                if local.is_some() {
                    return Ok(());
                }
                let scope =
                    super::super::library::scope(&app.peek()).ok_or(ClientError::StaleContext)?;
                let cache = app.peek().attachment_state.cache.videos.clone();
                // Reauthorize with one useful range, independently of optional
                // poster decoding. Cached bytes alone are never permission.
                let authorized = source
                    .connection
                    .endpoint
                    .as_ref()
                    .map_err(Clone::clone)?
                    .attachment_chunk(
                        target
                            .directory(&app.peek())
                            .ok_or(ClientError::InvalidRequest)?,
                        file.id.clone(),
                        0,
                    )
                    .await;
                if !current() {
                    return Err(ClientError::StaleContext);
                }
                match authorized.and_then(|chunk| decode_chunk(chunk, &file.id, 0, file.size)) {
                    Ok(bytes) => cache.insert(
                        scope.clone(),
                        file.id.clone(),
                        file.size,
                        0,
                        Arc::new(bytes),
                    ),
                    Err(error) => {
                        cache.remove(&file.id);
                        return Err(error);
                    }
                }
                if streaming {
                    while let Some((ticket, offset)) = session.next_read().await? {
                        let bytes =
                            page(app, &source, &target, &scope, &cache, &file, offset).await?;
                        session.reply(ticket, bytes).await?;
                    }
                } else {
                    let directory = crate::platform::device_dir::kanto_dir()
                        .map_err(|_| ClientError::InvalidRequest)?;
                    let spool =
                        Arc::new(blocking::unblock(move || anonymous_spool(&directory)).await?);
                    let mut offset = 0;
                    while offset < file.size {
                        if !current() || !session.is_open().await? {
                            return Err(ClientError::StaleContext);
                        }
                        let bytes =
                            page(app, &source, &target, &scope, &cache, &file, offset).await?;
                        let count = bytes.len() as u64;
                        let output = spool.clone();
                        blocking::unblock(move || {
                            use std::os::unix::fs::FileExt;
                            output
                                .write_all_at(&bytes, offset)
                                .map_err(|_| ClientError::InvalidRequest)
                        })
                        .await?;
                        offset += count;
                    }
                    if !current() {
                        return Err(ClientError::StaleContext);
                    }
                    session.attach_file(spool).await?;
                }
                Ok(())
            }
            .await;
            if let Err(error) = result {
                log(format!("native playback unavailable kind={error:?}"));
                if !current() {
                    session.close();
                    return;
                }
                session.fail();
                failed.set(true);
            }
            loop {
                if !current() {
                    session.close();
                    break;
                }
                match session.is_open().await {
                    Ok(true) => {
                        futures_timer::Delay::new(std::time::Duration::from_millis(250)).await
                    }
                    _ => {
                        super::super::viewer::close(app);
                        break;
                    }
                }
            }
        }
    });
    rsx! {
        if !presented() {
            div { class: "native-video-loading", role: if failed() { "alert" } else { "status" }, aria_label: "Loading video",
                if failed() { p { "Couldn’t play this video." } }
                else { span { class: "media-loading-spinner", aria_hidden: "true" } }
                Button { class: "image-preview-control", aria_label: "Close video preview", onclick: move |_| super::super::viewer::close(app),
                    crate::features::settings_controls::SettingsBackIcon {}
                }
            }
        }
    }
}

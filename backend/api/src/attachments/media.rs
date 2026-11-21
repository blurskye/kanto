//! Session-bound browser playback. No bearer tokens, filesystem paths or
//! unrestricted attachment URLs are given to the renderer.
use super::*;
use crate::auth::http::{self, HttpState};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use dioxus::server::axum::{
    body::Body,
    extract::Path,
    http::{HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
    Extension,
};
use kanto_runtime::identity::Principal;

pub(crate) async fn serve(
    Extension(state): Extension<HttpState>,
    Extension(resources): Extension<crate::resources::RuntimeResources>,
    Extension(principal): Extension<Principal>,
    Path((runtime, session, project, id)): Path<(String, String, String, String)>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    if runtime != state.runtime_id || !http::session_matches(&headers, &session) {
        return StatusCode::PRECONDITION_FAILED.into_response();
    }
    let database = &resources.store.database;
    let Ok(a) =
        kanto_runtime::attachments::service::scoped(database, &principal, &project, &id).await
    else {
        return StatusCode::FORBIDDEN.into_response();
    };
    if a.retired || !a.file.is_video() {
        return StatusCode::FORBIDDEN.into_response();
    }
    let total = a.file.size;
    let range_header = match headers.get("range") {
        Some(value) => match value.to_str() {
            Ok(value) => Some(value),
            Err(_) => return StatusCode::RANGE_NOT_SATISFIABLE.into_response(),
        },
        None => None,
    };
    let Some((start, count)) = kanto_contracts::attachments::media::byte_range(range_header, total)
    else {
        return Response::builder()
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header("content-range", format!("bytes */{total}"))
            .body(Body::empty())
            .unwrap();
    };
    let partial = range_header.is_some();
    let end = if partial { start + count as u64 } else { total };
    let mut response = Response::builder()
        .status(if partial {
            StatusCode::PARTIAL_CONTENT
        } else {
            StatusCode::OK
        })
        .header("content-type", &a.file.content_type)
        .header("content-length", end - start)
        .header("accept-ranges", "bytes")
        .header("cache-control", "private, no-store")
        .header("x-content-type-options", "nosniff")
        .header("cross-origin-resource-policy", "same-origin");
    if partial {
        response = response.header(
            "content-range",
            format!("bytes {start}-{}/{total}", end - 1),
        );
    }
    if method == Method::HEAD {
        return response
            .body(Body::empty())
            .unwrap_or_else(|_| StatusCode::BAD_REQUEST.into_response());
    }
    let store = resources.store.clone();
    let data_dir = resources.data_dir.clone();
    let blobs = resources.handles.blobs.clone();
    let stream = futures_util::stream::try_unfold(start, move |offset| {
        let state = state.clone();
        let headers = headers.clone();
        let store = store.clone();
        let data_dir = data_dir.clone();
        let blobs = blobs.clone();
        let principal = principal.clone();
        let project = project.clone();
        let id = id.clone();
        async move {
            if offset >= end {
                return Ok(None);
            }
            // Recheck revocation at each bounded read, not just at playback start.
            let current = http::principal(&state, &headers)
                .await
                .map_err(|_| std::io::Error::other("Playback authorization failed"))?;
            let principal = current
                .filter(|p| p.user_id() == principal.user_id())
                .ok_or_else(|| std::io::Error::other("Playback session ended"))?;
            let chunk = kanto_runtime::attachments::service::read(
                &store.database,
                &data_dir,
                &blobs,
                &principal,
                &project,
                &id,
                offset,
            )
            .await
            .map_err(|_| std::io::Error::other("Playback read failed"))?;
            let mut bytes = STANDARD
                .decode(chunk.data_base64)
                .map_err(|_| std::io::Error::other("Invalid media bytes"))?;
            if chunk.total != total || bytes.is_empty() {
                return Err(std::io::Error::other("Media changed"));
            }
            bytes.truncate((end - offset).min(ATTACHMENT_CHUNK_BYTES as u64) as usize);
            let next = offset + bytes.len() as u64;
            Ok::<_, std::io::Error>(Some((bytes, next)))
        }
    });
    response
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| StatusCode::BAD_REQUEST.into_response())
}

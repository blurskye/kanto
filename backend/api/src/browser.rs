//! Authenticated browser session routes. The verified principal owns every session, and
//! the verified session credential or paired device names the client that holds or views
//! it. These handlers decode requests and call the runtime's browser service, which checks
//! grants, input ownership and bounds. Chromium sends media directly to viewers;
//! the stream carries state and silent fallback pictures.
#[cfg(all(feature = "server", target_os = "linux"))]
use crate::auth::http::ContinuationAuthority;
#[cfg(feature = "server")]
use crate::auth::http::{HttpState, VerifiedDevice};
use dioxus::fullstack::JsonStream;
#[cfg(feature = "server")]
use dioxus::prelude::dioxus_server;
use dioxus::prelude::{dioxus_fullstack, post, ServerFnError};
#[cfg(feature = "server")]
use dioxus::server::axum::{http::HeaderMap, Extension};
use kanto_contracts::attachments::Attachment;
use kanto_contracts::browser::*;
#[cfg(feature = "server")]
use kanto_runtime::identity::caller::AuthenticatedCaller;
#[cfg(feature = "server")]
use kanto_runtime::identity::Principal;
#[cfg(all(feature = "server", target_os = "linux"))]
use kanto_runtime::projects::effect::LiveAuthority;
#[cfg(all(feature = "server", target_os = "linux"))]
use std::sync::Arc;

#[post("/api/browser/session", principal: Extension<Principal>, state: Extension<HttpState>, headers: HeaderMap, device: Option<Extension<VerifiedDevice>>)]
pub async fn browser_session(
    request: BrowserSessionRequest,
) -> Result<BrowserResult<BrowserSessionView>, ServerFnError> {
    #[cfg(all(feature = "server", target_os = "linux"))]
    {
        use kanto_runtime::browser::service;
        let resources = runtime_resources()?;
        let database = &resources.store.database;
        let handles = &resources.handles;
        let data_dir = &resources.data_dir;
        let owner = principal.user_id();
        let profile = &request.profile;
        Ok(match request.action {
            BrowserSessionAction::Open => {
                service::open_human(
                    database,
                    handles,
                    data_dir,
                    owner,
                    (!profile.is_empty()).then_some(profile.as_str()),
                )
                .await
            }
            BrowserSessionAction::View => service::view(database, handles, owner, profile).await,
            BrowserSessionAction::Close => {
                let authority = person_authority(
                    state.0,
                    headers,
                    principal.0.clone(),
                    device.map(|device| device.0),
                );
                service::close(handles, owner, profile, authority).await
            }
            action => {
                let Some(client) = client_of(&headers, device.as_ref().map(|device| &device.0))
                else {
                    return Ok(Err(BrowserError::Unauthorized));
                };
                let authority = person_authority(
                    state.0,
                    headers,
                    principal.0.clone(),
                    device.map(|device| device.0),
                );
                match action {
                    BrowserSessionAction::Input { lease, command } => {
                        service::person_command(
                            database,
                            data_dir,
                            handles,
                            &principal.0,
                            profile,
                            &client,
                            authority,
                            lease,
                            command,
                        )
                        .await
                    }
                    BrowserSessionAction::Resize {
                        width,
                        height,
                        device_scale_factor,
                    } => {
                        service::resize(
                            handles,
                            owner,
                            profile,
                            &client,
                            authority,
                            BrowserCommand::Resize {
                                width,
                                height,
                                device_scale_factor,
                            },
                        )
                        .await
                    }
                    BrowserSessionAction::Control { control } => {
                        service::control(handles, owner, profile, &client, authority, control).await
                    }
                    _ => unreachable!(),
                }
            }
        })
    }
    #[cfg(all(feature = "server", not(target_os = "linux")))]
    {
        let _ = (principal, state, request, headers, device);
        Ok(Err(unsupported()))
    }
    #[cfg(not(feature = "server"))]
    unreachable!("client calls verified browser ingress")
}

#[post("/api/browser/session/selection", principal: Extension<Principal>, state: Extension<HttpState>, headers: HeaderMap, device: Option<Extension<VerifiedDevice>>)]
pub async fn browser_selection(
    request: BrowserSelectionRequest,
) -> Result<BrowserResult<Option<String>>, ServerFnError> {
    #[cfg(all(feature = "server", target_os = "linux"))]
    {
        let resources = runtime_resources()?;
        let Some(client) = client_of(&headers, device.as_ref().map(|device| &device.0)) else {
            return Ok(Err(BrowserError::Unauthorized));
        };
        let authority = person_authority(
            state.0,
            headers,
            principal.0.clone(),
            device.map(|device| device.0),
        );
        Ok(kanto_runtime::browser::service::selection(
            &resources.handles,
            principal.user_id(),
            &client,
            authority,
            request,
        )
        .await)
    }
    #[cfg(all(feature = "server", not(target_os = "linux")))]
    {
        let _ = (principal, state, headers, device, request);
        Ok(Err(unsupported()))
    }
    #[cfg(not(feature = "server"))]
    unreachable!("client calls verified browser ingress")
}

/// Live input for a session over WebRTC. The body is the viewer's complete input offer.
/// While it is connected, the session stream carries the live picture and sound.
#[post("/api/browser/session/webrtc", principal: Extension<Principal>, state: Extension<HttpState>, headers: HeaderMap, device: Option<Extension<VerifiedDevice>>)]
pub async fn browser_session_video(
    request: BrowserVideoRequest,
) -> Result<BrowserResult<BrowserVideoAnswer>, ServerFnError> {
    #[cfg(all(feature = "server", target_os = "linux"))]
    {
        let resources = runtime_resources()?;
        let Some(client) = client_of(&headers, device.as_ref().map(|device| &device.0)) else {
            return Ok(Err(BrowserError::Unauthorized));
        };
        let authority = person_authority(
            state.0,
            headers,
            principal.0.clone(),
            device.map(|device| device.0),
        );
        Ok(kanto_runtime::browser::service::video(
            &resources.handles,
            principal.user_id(),
            &request.profile,
            &client,
            authority,
            &request.input_offer,
        )
        .await)
    }
    #[cfg(all(feature = "server", not(target_os = "linux")))]
    {
        let _ = (principal, state, request, headers, device);
        Ok(Err(unsupported()))
    }
    #[cfg(not(feature = "server"))]
    unreachable!("client calls verified browser ingress")
}

#[post("/api/browser/profiles", principal: Extension<Principal>, state: Extension<HttpState>, headers: HeaderMap, device: Option<Extension<VerifiedDevice>>)]
pub async fn browser_profiles() -> Result<BrowserResult<BrowserProfiles>, ServerFnError> {
    #[cfg(all(feature = "server", target_os = "linux"))]
    {
        let resources = runtime_resources()?;
        let authority = person_authority(
            state.0,
            headers,
            principal.0.clone(),
            device.map(|device| device.0),
        );
        Ok(kanto_runtime::browser::service::browser_profiles(
            &resources.store.database,
            &resources.data_dir,
            &principal.0,
            authority,
        )
        .await)
    }
    #[cfg(all(feature = "server", not(target_os = "linux")))]
    {
        let _ = (principal, state, headers, device);
        Ok(Err(unsupported()))
    }
    #[cfg(not(feature = "server"))]
    unreachable!("client calls verified browser ingress")
}

#[post("/api/browser/profiles/change", principal: Extension<Principal>, state: Extension<HttpState>, headers: HeaderMap, device: Option<Extension<VerifiedDevice>>)]
pub async fn change_browser_profiles(
    request: ChangeBrowserProfiles,
) -> Result<BrowserResult<BrowserProfiles>, ServerFnError> {
    #[cfg(all(feature = "server", target_os = "linux"))]
    {
        let resources = runtime_resources()?;
        let authority = person_authority(
            state.0,
            headers,
            principal.0.clone(),
            device.map(|device| device.0),
        );
        Ok(kanto_runtime::browser::service::change_browser_profiles(
            &resources.store.database,
            &resources.handles,
            &resources.data_dir,
            &principal.0,
            authority,
            request,
        )
        .await)
    }
    #[cfg(all(feature = "server", not(target_os = "linux")))]
    {
        let _ = (principal, state, headers, device, request);
        Ok(Err(unsupported()))
    }
    #[cfg(not(feature = "server"))]
    unreachable!("client calls verified browser ingress")
}

#[post("/api/browser/session/grant", principal: Extension<Principal>, state: Extension<HttpState>, headers: HeaderMap, device: Option<Extension<VerifiedDevice>>)]
pub async fn set_browser_grant(
    request: BrowserGrantRequest,
) -> Result<BrowserResult<BrowserGrant>, ServerFnError> {
    #[cfg(all(feature = "server", target_os = "linux"))]
    {
        let resources = runtime_resources()?;
        let authority = person_authority(
            state.0,
            headers,
            principal.0.clone(),
            device.map(|device| device.0),
        );
        if !principal.is_admin() || authority().await.is_err() {
            return Ok(Err(BrowserError::Unauthorized));
        }
        if let Err(error) = kanto_runtime::browser::service::resolve_human_profile(
            &resources.store.database,
            &resources.data_dir,
            principal.user_id(),
            &request.profile,
        )
        .await
        {
            return Ok(Err(error));
        }
        Ok(kanto_runtime::browser::service::set_grant(
            &resources.store.database,
            &resources.handles,
            principal.user_id(),
            &request.profile,
            request.grant,
        )
        .await)
    }
    #[cfg(all(feature = "server", not(target_os = "linux")))]
    {
        let _ = (principal, state, headers, device, request);
        Ok(Err(unsupported()))
    }
    #[cfg(not(feature = "server"))]
    unreachable!("client calls verified browser ingress")
}

/// The owner's downloads for one profile. The list works while the browser is closed.
#[post("/api/browser/downloads/list", principal: Extension<Principal>)]
pub async fn list_browser_downloads(
    request: BrowserProfileRef,
) -> Result<BrowserResult<Vec<BrowserDownload>>, ServerFnError> {
    #[cfg(all(feature = "server", target_os = "linux"))]
    {
        let resources = runtime_resources()?;
        Ok(kanto_runtime::browser::service::list_downloads(
            &resources.store.database,
            principal.user_id(),
            &request.profile,
        )
        .await)
    }
    #[cfg(all(feature = "server", not(target_os = "linux")))]
    {
        let _ = (principal, request);
        Ok(Err(unsupported()))
    }
    #[cfg(not(feature = "server"))]
    unreachable!("client calls verified browser ingress")
}

/// Saves one of the owner's ready downloads as an attachment of the project and chat named.
#[post("/api/browser/downloads/save", principal: Extension<Principal>, caller: Extension<AuthenticatedCaller>)]
pub async fn save_browser_download(
    request: BrowserDownloadSaveRequest,
) -> Result<BrowserResult<Attachment>, ServerFnError> {
    #[cfg(all(feature = "server", target_os = "linux"))]
    {
        let resources = runtime_resources()?;
        Ok(kanto_runtime::browser::service::save_download(
            &resources.store.database,
            &resources.data_dir,
            &resources.handles,
            &principal.0,
            &caller.0,
            &request,
        )
        .await)
    }
    #[cfg(all(feature = "server", not(target_os = "linux")))]
    {
        let _ = (principal, caller, request);
        Ok(Err(unsupported()))
    }
    #[cfg(not(feature = "server"))]
    unreachable!("client calls verified browser ingress")
}

/// Removes one of the owner's unsaved downloads and its file.
#[post("/api/browser/downloads/discard", principal: Extension<Principal>)]
pub async fn discard_browser_download(
    request: BrowserDownloadRef,
) -> Result<BrowserResult<()>, ServerFnError> {
    #[cfg(all(feature = "server", target_os = "linux"))]
    {
        let resources = runtime_resources()?;
        Ok(kanto_runtime::browser::service::discard_download(
            &resources.store.database,
            &resources.data_dir,
            principal.user_id(),
            &request.profile,
            &request.id,
        )
        .await)
    }
    #[cfg(all(feature = "server", not(target_os = "linux")))]
    {
        let _ = (principal, request);
        Ok(Err(unsupported()))
    }
    #[cfg(not(feature = "server"))]
    unreachable!("client calls verified browser ingress")
}

/// Live frames, audio and state for one session. Starting or viewing never depends on
/// this stream: closing it does not stop the browser, though it ends any input this
/// client holds.
#[post("/api/browser/session/stream", principal: Extension<Principal>, state: Extension<HttpState>, headers: HeaderMap, device: Option<Extension<VerifiedDevice>>)]
pub async fn browser_session_stream(
    request: BrowserProfileRef,
) -> Result<JsonStream<BrowserStreamEvent>, ServerFnError> {
    #[cfg(all(feature = "server", target_os = "linux"))]
    {
        let resources = runtime_resources()?;
        let subscription = match client_of(&headers, device.as_ref().map(|device| &device.0)) {
            Some(client) => kanto_runtime::browser::service::subscribe(
                &resources.handles,
                principal.user_id(),
                &request.profile,
                &client,
            ),
            None => Err(BrowserError::Unauthorized),
        };
        let authority = person_authority(
            state.0,
            headers,
            principal.0.clone(),
            device.map(|device| device.0),
        );
        let lifecycle = resources.handles.lifecycle.clone();
        let events: futures_util::stream::BoxStream<'static, BrowserStreamEvent> =
            match subscription {
                Ok(subscription) => Box::pin(futures_util::stream::unfold(
                    Some((
                        subscription,
                        authority,
                        lifecycle,
                        tokio::time::Instant::now(),
                    )),
                    |state| async move {
                        let (mut subscription, authority, lifecycle, mut next_check) = state?;
                        loop {
                            tokio::select! {
                                () = lifecycle.wait_for_stop() => return None,
                                event = subscription.next() => {
                                    let event = event?;
                                    // Revalidate a continuous stream on a fixed cadence,
                                    // rather than querying authentication for every PCM
                                    // packet. A gap also forces the next frame to recheck.
                                    if tokio::time::Instant::now() >= next_check {
                                        if authority().await.is_err() {
                                            return Some((BrowserStreamEvent::Ended { detail: "Browser viewing authorization ended.".into() }, None));
                                        }
                                        next_check = tokio::time::Instant::now() + std::time::Duration::from_secs(1);
                                    }
                                    if matches!(&event, BrowserStreamEvent::Gap { .. }) { next_check = tokio::time::Instant::now(); }
                                    return Some((event, Some((subscription, authority, lifecycle, next_check))));
                                }
                                _ = tokio::time::sleep_until(next_check) => {
                                    if authority().await.is_err() {
                                        return Some((BrowserStreamEvent::Ended { detail: "Browser viewing authorization ended.".into() }, None));
                                    }
                                    next_check = tokio::time::Instant::now() + std::time::Duration::from_secs(1);
                                }
                            }
                        }
                    },
                )),
                // A viewer that finds no session learns why in the stream itself.
                Err(error) => Box::pin(futures_util::stream::once(async move {
                    BrowserStreamEvent::Ended {
                        detail: error.to_string(),
                    }
                })),
            };
        Ok(JsonStream::new(events))
    }
    #[cfg(all(feature = "server", not(target_os = "linux")))]
    {
        let _ = (principal, state, request, headers, device);
        Ok(JsonStream::new(futures_util::stream::once(async {
            BrowserStreamEvent::Ended {
                detail: unsupported().to_string(),
            }
        })))
    }
    #[cfg(not(feature = "server"))]
    unreachable!("client calls verified browser ingress")
}

/// The client that holds or views a session. A paired device is its own client, so two
/// devices of one owner have separate input clients; browser tabs share a session credential.
/// Each Take replaces the control token, and any client of the owner can release it.
/// Nothing in the request body can name the client.
#[cfg(all(feature = "server", target_os = "linux"))]
fn client_of(headers: &HeaderMap, device: Option<&VerifiedDevice>) -> Option<String> {
    match device {
        Some(device) => device.device_binding(),
        None => crate::auth::http::session_client(headers),
    }
}

/// Captures the HTTP session or paired device behind a person's request. The runtime
/// rechecks it right before each take and input effect, so a session revoked while the
/// request waited cannot still act.
#[cfg(all(feature = "server", target_os = "linux"))]
fn person_authority(
    state: HttpState,
    headers: HeaderMap,
    principal: Principal,
    device: Option<VerifiedDevice>,
) -> LiveAuthority {
    let captured = ContinuationAuthority::capture(state, headers, principal, device);
    let authority: LiveAuthority = Arc::new(move || {
        let captured = captured.clone();
        Box::pin(async move { captured.revalidate().await })
    });
    authority
}

#[cfg(all(feature = "server", target_os = "linux"))]
fn runtime_resources() -> Result<kanto_runtime::resources::RuntimeResources, ServerFnError> {
    crate::resources::current().map_err(|_| ServerFnError::new("Runtime resources unavailable."))
}

#[cfg(all(feature = "server", not(target_os = "linux")))]
fn unsupported() -> BrowserError {
    BrowserError::Unavailable {
        detail: "Browser automation runs on Linux runtimes only.".into(),
    }
}

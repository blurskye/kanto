//! Exposes authenticated project terminal creation, output reads and terminal commands.
//! `start_terminal`, `read_terminal` and `command_terminal` pass the verified user,
//! runtime ID and request to the installed terminal owner.
//! It does not own pseudoterminals or supervise shell processes;
//! `kanto_runtime::execution::terminal` implements those Linux operations.
#[cfg(feature = "server")]
use crate::auth::http::{ContinuationAuthority, HttpState, VerifiedDevice};
use dioxus::prelude::*;
#[cfg(feature = "server")]
use dioxus::server::axum::{http::HeaderMap, Extension};
use kanto_contracts::projects::terminal::*;
#[cfg(feature = "server")]
use kanto_runtime::identity::Principal;

#[cfg(all(feature = "server", target_os = "linux"))]
fn authority(
    state: HttpState,
    headers: HeaderMap,
    expected: Principal,
    device: Option<VerifiedDevice>,
) -> kanto_runtime::execution::terminal::Authority {
    let captured = ContinuationAuthority::capture(state, headers, expected, device);
    std::sync::Arc::new(move || {
        let captured = captured.clone();
        Box::pin(async move { captured.revalidate().await })
    })
}

#[post("/api/projects/terminal/start", principal: Extension<Principal>, state: Extension<HttpState>, headers: HeaderMap, device: Option<Extension<VerifiedDevice>>)]
pub async fn start_terminal(
    request: StartTerminal,
) -> Result<TerminalResult<TerminalSnapshot>, ServerFnError> {
    #[cfg(all(feature = "server", target_os = "linux"))]
    {
        let resources = crate::resources::current()
            .map_err(|_| ServerFnError::new("Runtime resources unavailable."))?;
        Ok(resources
            .handles
            .terminals
            .start(
                resources.store.database.clone(),
                principal.0.clone(),
                authority(state.0.clone(), headers, principal.0, device.map(|v| v.0)),
                &state.runtime_id,
                resources.handles.lifecycle.clone(),
                request,
            )
            .await)
    }
    #[cfg(all(feature = "server", not(target_os = "linux")))]
    {
        let _ = (principal, state, request);
        Ok(Err(TerminalError::Unavailable))
    }
    #[cfg(not(feature = "server"))]
    unreachable!("client calls verified terminal ingress")
}
#[post("/api/projects/terminal/read", principal: Extension<Principal>, state: Extension<HttpState>)]
pub async fn read_terminal(
    request: ReadTerminal,
) -> Result<TerminalResult<TerminalSnapshot>, ServerFnError> {
    #[cfg(all(feature = "server", target_os = "linux"))]
    {
        let resources = crate::resources::current()
            .map_err(|_| ServerFnError::new("Runtime resources unavailable."))?;
        Ok(resources
            .handles
            .terminals
            .read(
                &resources.store.database,
                &principal,
                &state.runtime_id,
                request,
            )
            .await)
    }
    #[cfg(all(feature = "server", not(target_os = "linux")))]
    {
        let _ = (principal, state, request);
        Ok(Err(TerminalError::Unavailable))
    }
    #[cfg(not(feature = "server"))]
    unreachable!("client calls verified terminal ingress")
}
#[post("/api/projects/terminal/command", principal: Extension<Principal>, state: Extension<HttpState>, headers: HeaderMap, device: Option<Extension<VerifiedDevice>>)]
pub async fn command_terminal(
    request: TerminalCommand,
) -> Result<TerminalResult<TerminalSnapshot>, ServerFnError> {
    #[cfg(all(feature = "server", target_os = "linux"))]
    {
        let resources = crate::resources::current()
            .map_err(|_| ServerFnError::new("Runtime resources unavailable."))?;
        Ok(resources
            .handles
            .terminals
            .command(
                &resources.store.database,
                &principal,
                &state.runtime_id,
                request,
                authority(
                    state.0.clone(),
                    headers,
                    principal.0.clone(),
                    device.map(|v| v.0),
                ),
            )
            .await)
    }
    #[cfg(all(feature = "server", not(target_os = "linux")))]
    {
        let _ = (principal, state, request);
        Ok(Err(TerminalError::Unavailable))
    }
    #[cfg(not(feature = "server"))]
    unreachable!("client calls verified terminal ingress")
}

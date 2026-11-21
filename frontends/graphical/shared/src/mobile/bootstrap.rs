//! One retained paired application, verified before private consumers mount.
//! Retries read the ORIGINAL session; neither cached DTOs nor equal labels grant
//! authority or replace the root, draft, writer or notification reader.
use super::{shell, MobileSession, SETUP_COPY};
use crate::primitives::controls::Button;
use crate::{
    features::{
        authority_retirement::{Epoch, Relay},
        bootstrap::{self, AppBootstrap},
        session::{operations, verify_paired_owner, OwnerIdentity, VerifiedPairedOwner},
    },
    models::AppState,
};
use dioxus::prelude::*;
use kanto_client::{connection::ClientError, identity::IdentityConnection};

#[component]
pub(super) fn MobileBootstrap(
    session: MobileSession,
    machine: String,
    authority: Epoch,
) -> Element {
    use_context_provider(|| session.clone());
    let relay = use_context::<Relay>();
    let mut control = use_context::<crate::features::machines::MachineControl>();
    let retry_relay = relay.clone();
    let owner = operations::use_owner();
    let expected = session.0.context().clone();
    let mut epoch = use_signal(|| authority.clone());
    let mut requested = use_signal(|| owner.begin(authority));
    let mut initial = use_signal(|| {
        let mut state = AppState::default();
        state.auth.principal_id = Some(expected.principal_id.clone());
        state.ui.bootstrap_loading = true;
        state
    });
    let mut app = use_signal(|| initial.peek().clone());
    let mut has_state = use_signal(|| false);
    let paired = use_signal(|| None::<VerifiedPairedOwner>);
    let mut error = use_signal(|| None::<String>);
    let retry = use_callback(move |()| {
        if !owner.alive() {
            return;
        }
        // Metadata IO cannot mutate authority. A later merge that WOULD change
        // authority/selection must pass the existing actual root custody guard.
        match owner.begin(retry_relay.capture()) {
            Ok(invocation) => {
                requested.set(Ok(invocation));
                error.set(None);
                app.write().ui.bootstrap_loading = true;
            }
            Err(refusal) => error.set(Some(refusal.message().into())),
        }
    });
    use_context_provider(|| bootstrap::notice::RefreshStatus { error });
    let request = use_resource({
        let session = session.clone();
        let scope = bootstrap::cache_scope(&machine);
        move || {
            let session = session.clone();
            let request = requested();
            let scope = scope.clone();
            let view = operations::View::capture(&app.peek());
            // Android's UI thread has a small stack, including in debug builds.
            Box::pin(async move {
                let invocation = match request {
                    Ok(invocation) => invocation,
                    Err(_) => return (None, view, Err(ClientError::StaleContext)),
                };
                let (view, result) = Box::pin(verified_bootstrap(
                    &session,
                    &invocation,
                    view,
                    app,
                    initial,
                    has_state,
                    paired,
                    scope,
                ))
                .await;
                (Some(invocation), view, result)
            })
        }
    });
    use_effect({
        let scope = bootstrap::cache_scope(&machine);
        let relay = relay.clone();
        move || {
            let Some((invocation, view, result)) = request() else {
                return;
            };
            let Some(invocation) = invocation else {
                error.set(Some(ClientError::StaleContext.to_string()));
                return;
            };
            if !invocation.current() {
                return;
            }
            if !view.current(app) {
                // This original invocation still owns the loading notice, but
                // not the changed selection. Publish no metadata or authority.
                app.write().ui.bootstrap_loading = false;
                error.set(Some(
                    "This project refresh is out of date. Check your session again.".into(),
                ));
                return;
            }
            app.write().ui.bootstrap_loading = false;
            let bootstrap = match result {
                Ok(bootstrap) => bootstrap,
                Err(failure) => {
                    if matches!(
                        failure,
                        ClientError::Unauthorized
                            | ClientError::StaleContext
                            | ClientError::InvalidResponse
                    ) {
                        let _ = relay.suspend(&invocation.epoch);
                    }
                    error.set(Some(failure.to_string()));
                    return;
                }
            };
            // Rearming a retired SAME root needs explicit successful original
            // verification and actual custody checks. Polling/cache is not it.
            let mounted = epoch.peek().clone();
            let captured = &invocation.epoch;
            let current = if mounted != *captured && !mounted.current() {
                match captured.relay().and_then(|relay| relay.retire(captured)) {
                    Ok(current) => current,
                    Err(refusal) => {
                        error.set(Some(refusal.message().into()));
                        return;
                    }
                }
            } else {
                captured.clone()
            };
            match crate::features::authority_retirement::bootstrap::apply(
                app,
                &initial.peek(),
                bootstrap.clone(),
                &current,
            ) {
                Ok(current) => {
                    epoch.set(current.clone());
                    error.set(None);
                    let scope = scope.clone();
                    spawn(async move {
                        if !current.current() {
                            return;
                        }
                        let mut cached = bootstrap;
                        cached.binding = None;
                        if let Some(raw) = bootstrap::encode_bootstrap(&cached) {
                            let _ = crate::platform::cache::save(&scope, raw).await;
                        }
                    });
                }
                Err(refusal) => error.set(Some(refusal.message().into())),
            }
        }
    });
    // Context is published in this mounted ancestor BEFORE ApplicationRoot can
    // consume it. A hook initializer containing None would not update later.
    if let Some(proof) = paired() {
        provide_context(proof);
    }
    if has_state() {
        rsx! { crate::app::ApplicationRoot { app, platform: crate::AppPlatform::Mobile, authority: epoch() } }
    } else {
        shell(
            "Connecting",
            rsx! {
                p { class: SETUP_COPY, role: "status", "Checking your session…" }
                if let Some(message) = error() {
                    p { role: "alert", "{message}" }
                    Button { onclick: move |_| retry.call(()), "Check session again" }
                    Button { onclick: move |_| { control.select(None, &relay.capture()); }, "Choose another machine" }
                }
            },
        )
    }
}

async fn verified_bootstrap(
    session: &MobileSession,
    invocation: &operations::Invocation,
    mut view: operations::View,
    mut app: Signal<AppState>,
    mut initial: Signal<AppState>,
    mut has_state: Signal<bool>,
    mut paired: Signal<Option<VerifiedPairedOwner>>,
    scope: String,
) -> (operations::View, Result<AppBootstrap, ClientError>) {
    let result = async {
        if !invocation.current() || !view.current(app) {
            return Err(ClientError::StaleContext);
        }
        let proof = verify_paired_owner(session.0.clone()).await?;
        if !invocation.current() || !view.current(app) {
            return Err(ClientError::StaleContext);
        }
        let identity: OwnerIdentity = proof.clone().into();
        let status = session.0.connection().auth_status().await?;
        if !invocation.current() || !view.current(app) || !identity.matches_status(&status) {
            return Err(ClientError::StaleContext);
        }
        if *has_state.peek() && app.peek().auth.owner_identity().as_ref() != Some(&identity) {
            return Err(ClientError::StaleContext);
        }
        if !*has_state.peek() {
            if invocation
                .epoch
                .relay()
                .map_err(|_| ClientError::StaleContext)?
                .entry_epoch()
                .as_ref()
                != Some(&invocation.epoch)
            {
                return Err(ClientError::StaleContext);
            }
            let mut state = app.try_write().map_err(|_| ClientError::StaleContext)?;
            state.auth.set_paired_owner(proof.clone());
            state.auth.username = status.username.clone();
            // Allocate the existing first draft owner before root mount, not
            // after a metadata reply has captured some newer editor ticket.
            crate::features::chat_sessions::state::synchronize(&mut state);
            drop(state);
            view = operations::View::capture(&app.peek());
            paired.set(Some(proof));
            initial.set(app.peek().clone());
            has_state.set(true);
            let before = app.peek().clone();
            let raw = crate::platform::cache::load(&scope).await;
            if invocation.current() && view.current(app) && *app.peek() == before {
                if let Some(cached) = raw
                    .ok()
                    .flatten()
                    .and_then(|raw| bootstrap::cached_bootstrap(&raw))
                {
                    if let Some(state) =
                        bootstrap::display_cache(&before, cached, &identity.principal_id)
                    {
                        app.set(state);
                    }
                }
            }
        }
        if !invocation.current() || !view.current(app) {
            return Err(ClientError::StaleContext);
        }
        let value = bootstrap::load_connected_bootstrap(session.0.connection()).await?;
        if !invocation.current()
            || !view.current(app)
            || !crate::features::authority_retirement::bootstrap::matches(
                &value,
                session.0.context(),
                false,
            )
        {
            return Err(ClientError::StaleContext);
        }
        let status = session.0.connection().auth_status().await?;
        if !invocation.current() || !view.current(app) || !identity.matches_status(&status) {
            return Err(ClientError::StaleContext);
        }
        Ok(value)
    }
    .await;
    (view, result)
}

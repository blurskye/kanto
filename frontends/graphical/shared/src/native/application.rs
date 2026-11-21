//! Retained native application bootstrap. The existing pure merge owns policy;
//! this owner fences original requests and never replaces mounted user work.
use super::{
    operations,
    recovery::{self, Expected},
    IdentityControl, NativeAccountButton, NativeSession,
};
use crate::features::authority_retirement::{Epoch, Relay};
use crate::features::session::{verify_paired_owner, OwnerIdentity, VerifiedPairedOwner};
use crate::primitives::controls::{Button, Div};
use dioxus::prelude::*;
use kanto_client::{connection::ClientError, identity::IdentityConnection};
use kanto_contracts::identity::SessionBinding;

#[component]
pub(super) fn NativeApplication(session: NativeSession, authority: Epoch) -> Element {
    use_context_provider(|| session.clone());
    let relay = use_context::<Relay>();
    let expected = session.0.context().clone();
    let runtime_id = expected.runtime_id.clone();
    let mut epoch = use_signal(|| authority.clone());
    let operations = operations::use_owner();
    let mut requested = use_signal(|| operations.begin(authority));
    let initial = use_signal(|| {
        let mut state = crate::models::AppState::default();
        state.auth.principal_id = Some(expected.principal_id.clone());
        state.ui.bootstrap_loading = true;
        state
    });
    let mut app = use_signal(|| initial.peek().clone());
    let mut has_state = use_signal(|| false);
    let paired = use_signal(|| None::<VerifiedPairedOwner>);
    let mut error = use_signal(|| None::<String>);
    let retry_relay = relay.clone();
    let mut recovery = recovery::provide(session.clone(), app, epoch);
    let identity = try_consume_context::<IdentityControl>();
    let retry = use_callback(move |()| {
        if !operations.alive() {
            return;
        }
        // A sign-out in flight owns the authority epoch; a refresh must not supersede it.
        if identity
            .as_ref()
            .is_some_and(|control| *control.in_flight.peek())
        {
            error.set(Some("A sign-out is still in progress.".into()));
            return;
        }
        // Original-session metadata IO is read-only. Custody is checked by
        // publish_bootstrap before any authority/selection change, not by
        // refusing a metadata refresh merely because the user typed a draft.
        let current = retry_relay.capture();
        match operations.begin(current) {
            Ok(invocation) => {
                app.write().ui.bootstrap_loading = true;
                requested.set(Ok(invocation));
                error.set(None);
            }
            Err(refusal) => error.set(Some(refusal.message().into())),
        }
    });
    use_context_provider(|| crate::features::bootstrap::notice::RefreshStatus { error });
    let request = use_resource({
        let source = session.clone();
        let scope = crate::features::bootstrap::cache_scope(&runtime_id);
        move || {
            let source = source.clone();
            let request = requested();
            let scope = scope.clone();
            let binding = app.peek().auth.binding.clone();
            let view = operations::View::capture(&app.peek());
            async move {
                let invocation = match request {
                    Ok(invocation) => invocation,
                    Err(_) => return (None, view, Err(ClientError::StaleContext)),
                };
                let (view, result) = verified_bootstrap(
                    &source,
                    binding,
                    &invocation,
                    view,
                    app,
                    initial,
                    has_state,
                    paired,
                    scope,
                )
                .await;
                (Some(invocation), view, result)
            }
        }
    });
    use_effect({
        let scope = crate::features::bootstrap::cache_scope(&runtime_id);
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
                // The notice belongs to this original invocation, while the
                // changed selection owns its data. Do not publish old metadata.
                app.write().ui.bootstrap_loading = false;
                error.set(Some(
                    "This project refresh is out of date. Check your session again.".into(),
                ));
                return;
            }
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
                        recovery.revoked.set(true);
                    }
                    app.write().ui.bootstrap_loading = false;
                    error.set(Some(failure.to_string()));
                    return;
                }
            };
            let baseline = initial.peek().clone();
            let mounted = epoch.peek().clone();
            match publish_bootstrap(
                app,
                &baseline,
                bootstrap.clone(),
                &mounted,
                &invocation,
                &view,
            ) {
                Ok(current) => {
                    app.write().ui.bootstrap_loading = false;
                    epoch.set(current.clone());
                    has_state.set(true);
                    error.set(None);
                    recovery.revoked.set(false);
                    let scope = scope.clone();
                    spawn(async move {
                        if !current.current() {
                            return;
                        }
                        // Display cache NEVER carries a cookie/session binding.
                        let mut cached = bootstrap;
                        cached.binding = None;
                        if let Some(raw) = crate::features::bootstrap::encode_bootstrap(&cached) {
                            let _ = crate::platform::cache::save(&scope, raw).await;
                        }
                    });
                }
                Err(refusal) => error.set(Some(refusal.message().into())),
            }
        }
    });
    // Non-hook context publication happens before the SAME root can mount.
    // This opaque proof is minted only by the exact retained session's live
    // verification; cache/labels cannot publish a paired owner.
    if let Some(owner) = paired() {
        provide_context(owner);
    }
    rsx! {
        if has_state() { crate::app::ApplicationRoot { app, platform: crate::AppPlatform::Desktop, authority: epoch() } }
        else { p { role: "status", "Loading your project…" } NativeAccountButton {} }
        if !has_state() {
            if let Some(message) = error() {
                Div { role: "alert", "{message}"
                    Button { onclick: move |_| retry.call(()), "Check session and refresh project" }
                }
            }
        }
    }
}

pub(super) use crate::features::bootstrap::display_cache as cached_display;

pub(super) fn publish_bootstrap(
    app: Signal<crate::models::AppState>,
    initial: &crate::models::AppState,
    bootstrap: crate::features::bootstrap::AppBootstrap,
    mounted: &Epoch,
    invocation: &operations::Invocation,
    view: &operations::View,
) -> Result<Epoch, crate::features::authority_retirement::Refusal> {
    invocation.check()?;
    if !view.current(app) {
        return Err(crate::features::authority_retirement::Refusal::Stale);
    }
    let captured = &invocation.epoch;
    // Recovery of a retired SAME mounted root needs an explicit new epoch,
    // after verified IO and a current actual custody guard. Equal cookies
    // alone are not rearm. No ApplicationRoot key/editor is replaced.
    let current = if mounted != captured && !mounted.current() {
        captured.relay()?.retire(captured)?
    } else {
        captured.clone()
    };
    crate::features::authority_retirement::bootstrap::apply(app, initial, bootstrap, &current)
}

async fn verified_bootstrap(
    session: &NativeSession,
    binding: Option<SessionBinding>,
    invocation: &operations::Invocation,
    mut view: operations::View,
    mut app: Signal<crate::models::AppState>,
    mut initial: Signal<crate::models::AppState>,
    mut has_state: Signal<bool>,
    mut paired: Signal<Option<VerifiedPairedOwner>>,
    scope: String,
) -> (
    operations::View,
    Result<crate::features::bootstrap::AppBootstrap, ClientError>,
) {
    let result = async {
        let connection = session.0.connection();
        let mut expected = Expected {
            context: session.0.context().clone(),
            binding,
            cookie: connection.uses_cookie_identity(),
        };
        if !invocation.current() || !view.current(app) {
            return Err(ClientError::StaleContext);
        }
        let status = connection.auth_status().await?;
        if !invocation.current() || !view.current(app) {
            return Err(ClientError::StaleContext);
        }
        expected.check(&status)?;
        expected.binding = status.binding.clone();
        let owner = if expected.cookie {
            None
        } else {
            let owner = verify_paired_owner(session.0.clone()).await?;
            if !invocation.current()
                || !view.current(app)
                || !OwnerIdentity::from(owner.clone()).matches_status(&status)
            {
                return Err(ClientError::StaleContext);
            }
            Some(owner)
        };
        if *has_state.peek()
            && !app.peek().auth.owner_identity().is_some_and(|identity| {
                identity.matches_status(&status) && identity.paired() == owner.as_ref()
            })
        {
            return Err(ClientError::StaleContext);
        }
        if !*has_state.peek() {
            // A cache never mounts an authenticated root. Admit the ORIGINAL
            // live status first, while no root is registered, then retain that
            // SAME root/editor even if project metadata loading fails. Its
            // binding comes from this exact credential, never cached bytes.
            view =
                admit_initial_status(app, &status, &expected, invocation, &view, owner.as_ref())?;
            paired.set(owner);
            // Retain the original admitted baseline BEFORE mounting editors or
            // awaiting project metadata; no reply recaptures a newer ticket.
            initial.set(app.peek().clone());
            has_state.set(true);
            let before = app.peek().clone();
            let raw = crate::platform::cache::load(&scope).await;
            if invocation.current() && view.current(app) && *app.peek() == before {
                if let Some(bootstrap) = raw
                    .ok()
                    .flatten()
                    .and_then(|raw| crate::features::bootstrap::cached_bootstrap(&raw))
                {
                    if let Some(state) =
                        cached_display(&before, bootstrap, &expected.context.principal_id)
                    {
                        app.set(state);
                    }
                }
            }
        }
        if !invocation.current() || !view.current(app) {
            return Err(ClientError::StaleContext);
        }
        let bootstrap = crate::features::bootstrap::load_connected_bootstrap(connection).await?;
        if !invocation.current()
            || !view.current(app)
            || !crate::features::authority_retirement::bootstrap::matches(
                &bootstrap,
                &expected.context,
                expected.cookie,
            )
            || bootstrap.binding != expected.binding
        {
            return Err(ClientError::StaleContext);
        }
        let final_status = connection.auth_status().await?;
        if !invocation.current() || !view.current(app) {
            return Err(ClientError::StaleContext);
        }
        expected.check(&final_status)?;
        Ok(bootstrap)
    }
    .await;
    (view, result)
}

pub(super) fn admit_initial_status(
    mut app: Signal<crate::models::AppState>,
    status: &kanto_contracts::identity::AuthStatus,
    expected: &Expected,
    invocation: &operations::Invocation,
    view: &operations::View,
    paired: Option<&VerifiedPairedOwner>,
) -> Result<operations::View, ClientError> {
    expected.check(status)?;
    if expected.cookie && paired.is_some()
        || !expected.cookie
            && !paired
                .is_some_and(|owner| OwnerIdentity::from(owner.clone()).matches_status(status))
    {
        return Err(ClientError::StaleContext);
    }
    if !invocation.current()
        || !view.current(app)
        || invocation
            .epoch
            .relay()
            .ok()
            .and_then(|relay| relay.entry_epoch())
            .as_ref()
            != Some(&invocation.epoch)
    {
        return Err(ClientError::StaleContext);
    }
    let mut state = app.try_write().map_err(|_| ClientError::StaleContext)?;
    if let Some(owner) = paired {
        state.auth.set_paired_owner(owner.clone());
    } else {
        state.auth.paired_owner = None;
        state.auth.binding = status.binding.clone();
    }
    // Delegate the FIRST editor-owner allocation to its existing pure owner
    // before the root mounts. Otherwise its normal mount would invalidate the
    // metadata request's original source/policy revisions during bootstrap.
    crate::features::chat_sessions::state::synchronize(&mut state);
    drop(state);
    Ok(operations::View::capture(&app.peek()))
}

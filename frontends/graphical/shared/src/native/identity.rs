//! Native identity effects retain THIS operation/daemon/login credential.
use super::{
    application::NativeApplication,
    operations::{self, Owner},
    NativeAuthority, NativeSession,
};
use crate::features::{
    authority_retirement::{Epoch, Relay},
    identity::IdentityFailure,
};
use crate::primitives::controls::{Button, Div};
use dioxus::prelude::*;
use kanto_client::{
    connection::{ClientError, ClientSession, ResourceContext},
    http::HttpConnection,
    local::LocalDaemon,
};
use kanto_contracts::daemon::DaemonPrincipal;
use std::{rc::Rc, sync::Arc};

#[derive(Clone)]
enum Identity {
    Setup,
    SignedOut(Option<String>),
    Authenticated(NativeSession),
}
#[derive(Clone)]
pub(crate) struct IdentityControl {
    state: Signal<Option<Result<Identity, String>>>,
    pending: Signal<Option<NativeSession>>,
    runtime: String,
    pub(super) owner: ScopeId,
    pub(super) operations: Owner,
    pub(super) in_flight: Signal<bool>,
    uncertain: Signal<bool>,
    edit: Signal<crate::features::draft::Edit>,
    authority: Signal<Epoch>,
    failure: Signal<Option<String>>,
}
impl IdentityControl {
    fn session(&self, principal: DaemonPrincipal, connection: HttpConnection) -> NativeSession {
        NativeSession(Rc::new(ClientSession::new(
            connection.into(),
            ResourceContext {
                runtime_id: self.runtime.clone(),
                principal_id: principal.user_id,
                project_directory_id: None,
            },
        )))
    }
    fn stage(&mut self, principal: DaemonPrincipal, connection: HttpConnection, epoch: Epoch) {
        self.authority.set(epoch);
        self.uncertain.set(false);
        self.pending.set(Some(self.session(principal, connection)));
    }
    pub(crate) fn pending(&self) -> Option<NativeSession> {
        self.pending.try_peek().ok().and_then(|v| v.clone())
    }
    pub(super) fn is_active(&self, session: &NativeSession) -> bool {
        self.state.try_peek().is_ok_and(|state| matches!(state.as_ref(), Some(Ok(Identity::Authenticated(active))) if active == session))
    }
    fn enter(&mut self) {
        if let Some(session) = self.pending() {
            let epoch = self.authority.peek().clone();
            if epoch.relay().and_then(|relay| relay.check(&epoch)).is_err() {
                self.failure
                    .set(Some("Couldn't sign in. Try again.".into()));
                return;
            }
            self.failure.set(None);
            self.edit.set(Default::default());
            self.state.set(Some(Ok(Identity::Authenticated(session))));
            self.pending.set(None);
        }
    }
    pub(super) fn signed_out(&mut self, epoch: Epoch) {
        if !self.operations.alive() {
            return;
        }
        if epoch.relay().and_then(|relay| relay.check(&epoch)).is_err() {
            self.failure
                .set(Some("Couldn't sign out. Try again.".into()));
            return;
        }
        self.authority.set(epoch);
        self.edit.set(Default::default());
        self.pending.set(None);
        self.uncertain.set(false);
        self.state.set(Some(Ok(Identity::SignedOut(None))));
    }
    fn verify_identity_status(&mut self, daemon: Arc<LocalDaemon>) {
        if !self.operations.alive() {
            return;
        }
        if *self.in_flight.peek() {
            return;
        }
        let relay = match self.authority.peek().relay() {
            Ok(relay) => relay,
            Err(refusal) => {
                self.failure.set(Some(refusal.message().into()));
                return;
            }
        };
        let epoch = relay.capture();
        let invocation = match relay
            .check(&epoch)
            .and_then(|_| self.operations.begin(epoch))
        {
            Ok(invocation) => invocation,
            Err(refusal) => {
                self.failure.set(Some(refusal.message().into()));
                return;
            }
        };
        let mut control = self.clone();
        self.in_flight.set(true);
        dioxus::core::Runtime::current().spawn(self.owner, async move {
            let result = daemon.setup_required().await;
            if !invocation.current() { return; }
            control.in_flight.set(false);
            match result {
                Ok(false) => match invocation.epoch.relay().and_then(|relay| relay.retire(&invocation.epoch)) {
                    Ok(epoch) => control.signed_out(epoch),
                    Err(refusal) => control.failure.set(Some(refusal.message().into())),
                },
                Ok(true) => {
                    control.uncertain.set(false);
                    control.failure.set(Some("This machine still needs an owner account. Correct the setup code and try again.".into()));
                },
                Err(_) => control.failure.set(Some("Couldn't check the machine's status.".into())),
            }
        });
    }
}

/// Capture synchronously at the user event, before a transient form unmounts.
pub(crate) fn authenticate(
    username: String,
    password: String,
) -> impl std::future::Future<Output = Result<(), String>> {
    let operation = identity_request(IdentityRequest::Login { username, password });
    async move {
        operation
            .await
            .map_err(|failure| failure.message(crate::app::sign_in_error))
    }
}
pub(crate) fn initialize(
    request: kanto_contracts::identity::InitializeRuntimeRequest,
) -> impl std::future::Future<Output = Result<(), ClientError>> {
    let operation = identity_request(IdentityRequest::Initialize(request));
    async move { operation.await.map_err(IdentityFailure::setup) }
}
// Non-Debug/non-serializable: protected write-only input, never ordinary views.
enum IdentityRequest {
    Login { username: String, password: String },
    Initialize(kanto_contracts::identity::InitializeRuntimeRequest),
}
fn identity_request(
    request: IdentityRequest,
) -> impl std::future::Future<Output = Result<(), IdentityFailure>> {
    use IdentityFailure::{Blocked, Request};
    let blocked = || Blocked("Couldn't sign in. Try again.".into());
    let daemon = consume_context::<Arc<LocalDaemon>>();
    let mut control = consume_context::<IdentityControl>();
    let edit = control.edit.peek().clone();
    let relay = consume_context::<Relay>();
    let (send, receive) = futures_channel::oneshot::channel();
    if *control.in_flight.peek() || *control.uncertain.peek() || control.pending().is_some() {
        let _ = send.send(Err(blocked()));
    } else {
        match relay
            .retire(&relay.capture())
            .and_then(|epoch| control.operations.begin(epoch))
        {
            Err(_) => {
                let _ = send.send(Err(blocked()));
            }
            Ok(invocation) => {
                control.in_flight.set(true);
                dioxus::core::Runtime::current().spawn(control.owner, async move {
                    if !invocation.current() {
                        // No user cancel control: a retired request is a stale sign-in.
                        let _ = send.send(Err(blocked()));
                        return;
                    }
                    let login = matches!(&request, IdentityRequest::Login { .. });
                    let result = match request {
                        IdentityRequest::Login { username, password } => {
                            daemon.authenticate(&username, &password).await
                        }
                        IdentityRequest::Initialize(request) => daemon.initialize(request).await,
                    };
                    if !invocation.current()
                        || !control
                            .edit
                            .try_peek()
                            .is_ok_and(|current| *current == edit)
                    {
                        let _ = send.send(Err(blocked()));
                        return;
                    }
                    control.in_flight.set(false);
                    let result = result
                        .map_err(|error| {
                            if let Some(rejection) =
                                error.downcast_ref::<kanto_client::local::AuthenticationRejected>()
                            {
                                control.uncertain.set(false);
                                if !login {
                                    control.failure.set(None);
                                    return Request(ClientError::Rejected(rejection.0));
                                }
                                control.failure.set(None);
                                return if rejection.0 == 401 {
                                    Request(ClientError::Unauthorized)
                                } else {
                                    blocked()
                                };
                            }
                            control.uncertain.set(true);
                            blocked()
                        })
                        .and_then(|(principal, connection)| {
                            // Preserve THIS returned credential even if newer
                            // custody refuses entry. Never substitute the shared
                            // saved file or replay login to recover that session.
                            control.stage(principal, connection, invocation.epoch.clone());
                            invocation
                                .epoch
                                .relay()
                                .and_then(|relay| relay.check(&invocation.epoch))
                                .map_err(|_| blocked())?;
                            if login {
                                control.enter();
                            }
                            Ok(())
                        });
                    let _ = send.send(result);
                });
            }
        }
    }
    async move { receive.await.unwrap_or_else(|_| Err(blocked())) }
}

#[component]
pub(super) fn AuthorityEntry(authority: NativeAuthority, epoch: Epoch) -> Element {
    let daemon = authority.daemon.clone();
    use_context_provider(|| daemon.clone());
    let mut state = use_signal(|| None::<Result<Identity, String>>);
    let operations = operations::use_owner();
    let control = IdentityControl {
        state,
        pending: use_signal(|| None::<NativeSession>),
        runtime: daemon.ready.installation_id.clone(),
        owner: operations.scope,
        operations: operations.clone(),
        in_flight: use_signal(|| false),
        uncertain: use_signal(|| false),
        edit: use_signal(crate::features::draft::Edit::default),
        authority: use_signal(|| epoch.clone()),
        failure: use_signal(|| None::<String>),
    };
    use_context_provider(|| control.clone());
    use_context_provider(|| crate::features::provider_catalog::setup::SetupOwner(control.owner));
    let invocation = use_hook(|| operations.begin(epoch).expect("accepted local source"));
    let source = control.clone();
    let restore_daemon = daemon.clone();
    use_resource(move || {
        let daemon = restore_daemon.clone();
        let source = source.clone();
        let invocation = invocation.clone();
        let edit = source.edit.peek().clone();
        async move {
            let result = async {
                invocation
                    .check()
                    .map_err(|refusal| refusal.message().to_owned())?;
                if daemon
                    .setup_required()
                    .await
                    .map_err(|_| "Couldn't check whether this machine is set up.".to_owned())?
                {
                    return Ok(Identity::Setup);
                }
                invocation
                    .check()
                    .map_err(|refusal| refusal.message().to_owned())?;
                // Initial-only saved credential restore. There is NO restart or
                // retry of this resource after login/logout/network failure.
                Ok(match daemon.connection().await {
                    Ok((principal, connection)) => {
                        Identity::Authenticated(source.session(principal, connection))
                    }
                    Err(_) => Identity::SignedOut(Some(
                        "Your session couldn't be verified. Sign in again.".into(),
                    )),
                })
            }
            .await;
            if invocation.current()
                && source.edit.try_peek().is_ok_and(|current| *current == edit)
                && source.in_flight.try_peek().is_ok_and(|pending| !*pending)
            {
                state.set(Some(result));
            }
        }
    });
    let setup_app = use_signal(crate::models::AppState::default);
    let mut on_setup = control.clone();
    let mut on_login = control.clone();
    let mut on_existing_owner = control.clone();
    let mut on_continue = control.clone();
    let relay = use_context::<Relay>();
    let view = match state() {
        None => rsx! { p { role: "status", "Checking your session…" } },
        Some(Err(error)) => rsx! {
            Div { role: "alert", p { "{error}" }
                Button { onclick: move |_| match relay.retire(&relay.capture()) {
                    Ok(epoch) => on_existing_owner.signed_out(epoch),
                    Err(refusal) => on_existing_owner.failure.set(Some(refusal.message().into())),
                }, "Sign in without using saved credentials" }
            }
        },
        Some(Ok(Identity::Setup)) => rsx! {
            Button { class: "fixed left-4 top-4 z-50 min-h-11 rounded-md border border-kanto-border bg-kanto-raised px-4", disabled: *control.in_flight.read(),
                onclick: move |_| match relay.retire(&relay.capture()) { Ok(epoch) => on_existing_owner.signed_out(epoch), Err(refusal) => on_existing_owner.failure.set(Some(refusal.message().into())) }, "Sign in to an existing account" }
            if control.pending.read().is_some() {
                Button { class: "fixed right-4 top-4 z-50 min-h-11 rounded-md border border-kanto-border bg-kanto-raised px-4", disabled: *control.in_flight.read(), onclick: move |_| on_login.enter(), "Continue with authenticated session" }
            }
            crate::features::onboarding::FirstRunOnboarding { app: setup_app, platform: crate::AppPlatform::Desktop, on_complete: move |_| on_setup.enter() }
        },
        Some(Ok(Identity::SignedOut(error))) => rsx! {
            crate::app::EnterScreen { session_error: error, on_authenticated: move |_| on_login.enter() }
            if control.pending.read().is_some() {
                Button { disabled: *control.in_flight.read(), onclick: move |_| on_continue.enter(), "Continue with this session" }
            }
        },
        Some(Ok(Identity::Authenticated(session))) => {
            let key = format!("{:p}", Rc::as_ptr(&session.0));
            rsx! { NativeApplication { key: "{key}", session, authority: (control.authority)() } }
        }
    };
    let mut status_control = control.clone();
    rsx! {
        if let Some(message) = (control.failure)() { p { role: "alert", "{message}" } }
        if (control.uncertain)() {
            Button { disabled: *control.in_flight.read(), onclick: move |_| status_control.verify_identity_status(daemon.clone()), "Check machine status" }
        }
        {view}
    }
}

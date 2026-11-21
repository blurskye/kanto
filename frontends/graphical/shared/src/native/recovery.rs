//! Explicit read-only verification of the ORIGINAL session. Errors/cache/equal
//! labels never rearm a retired root; no saved credential or identity replay.
use super::{
    operations::{self, Invocation, Owner},
    IdentityControl, NativeSession,
};
use crate::features::authority_retirement::{Epoch, Refusal, Relay};
use crate::primitives::controls::{Button, Div};
use dioxus::prelude::*;
use kanto_client::{
    connection::{ClientError, ResourceContext},
    identity::IdentityConnection,
};
use kanto_contracts::identity::{AuthStatus, SessionBinding};

#[derive(Clone)]
pub(super) struct Expected {
    pub(super) context: ResourceContext,
    pub(super) binding: Option<SessionBinding>,
    pub(super) cookie: bool,
}
impl Expected {
    pub(super) fn check(&self, status: &AuthStatus) -> Result<(), ClientError> {
        if !status.authenticated {
            return Err(ClientError::Unauthorized);
        }
        if status.setup_required
            || self.context.runtime_id.len() != 32
            || !self
                .context
                .runtime_id
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
            || self.context.principal_id.is_empty()
            || self.context.principal_id.len() > 256
            || self.context.principal_id.chars().any(char::is_control)
            || status.runtime_id != self.context.runtime_id
            || status.principal_id.as_deref() != Some(self.context.principal_id.as_str())
        {
            return Err(ClientError::StaleContext);
        }
        match &status.binding {
            Some(binding)
                if self.cookie
                    && binding.is_valid()
                    && binding.runtime_id == self.context.runtime_id
                    && binding.principal_id == self.context.principal_id
                    && self
                        .binding
                        .as_ref()
                        .is_none_or(|original| original == binding) =>
            {
                Ok(())
            }
            None if !self.cookie && self.binding.is_none() => Ok(()),
            _ => Err(ClientError::StaleContext),
        }
    }
}
/// The opaque verified reply cannot be constructed by a button/cache/label.
pub(super) struct Verified {
    invocation: Invocation,
    view: operations::View,
}
pub(super) async fn verify(
    endpoint: &impl IdentityConnection,
    expected: &Expected,
    invocation: Invocation,
    view: operations::View,
) -> Result<Verified, ClientError> {
    if !invocation.current() {
        return Err(ClientError::StaleContext);
    }
    let status = endpoint.auth_status().await?;
    if !invocation.current() {
        return Err(ClientError::StaleContext);
    }
    expected.check(&status)?;
    Ok(Verified { invocation, view })
}
impl Verified {
    pub(super) fn publish(self, app: Signal<crate::models::AppState>) -> Result<Epoch, Refusal> {
        self.invocation.check()?;
        if !self.view.current(app) {
            return Err(Refusal::Stale);
        }
        // SAME actual retained root guard AND physical retirement, after the
        // read-only live verification. No labels bless an old invocation.
        self.invocation
            .epoch
            .relay()?
            .retire(&self.invocation.epoch)
    }
}

#[derive(Clone)]
pub(super) struct Recovery {
    operations: Owner,
    session: NativeSession,
    app: Signal<crate::models::AppState>,
    pub(super) epoch: Signal<Epoch>,
    pub(super) error: Signal<Option<String>>,
    pending: Signal<bool>,
    pub(super) revoked: Signal<bool>,
}
pub(super) fn provide(
    session: NativeSession,
    app: Signal<crate::models::AppState>,
    epoch: Signal<Epoch>,
) -> Recovery {
    let operations = operations::use_owner();
    let error = use_signal(|| None::<String>);
    let pending = use_signal(|| false);
    let revoked = use_signal(|| false);
    use_context_provider(|| Recovery {
        operations,
        session,
        app,
        epoch,
        error,
        pending,
        revoked,
    })
}
impl Recovery {
    pub(super) fn invalidate(&mut self) {
        if !self.operations.alive() {
            return;
        }
        self.operations.invalidate();
        self.pending.set(false);
    }
    pub(super) fn verify(&mut self) {
        if !self.operations.alive() {
            return;
        }
        if *self.pending.peek() {
            return;
        }
        if try_consume_context::<IdentityControl>().is_some_and(|control| *control.in_flight.peek())
        {
            self.error
                .set(Some("The earlier sign-in is still in progress.".into()));
            return;
        }
        let relay = match self.epoch.peek().relay() {
            Ok(relay) => relay,
            Err(refusal) => {
                self.error.set(Some(refusal.message().into()));
                return;
            }
        };
        let captured = relay.capture();
        let invocation = match relay
            .check(&captured)
            .and_then(|_| self.operations.begin(captured))
        {
            Ok(invocation) => invocation,
            Err(refusal) => {
                self.error.set(Some(refusal.message().into()));
                return;
            }
        };
        let cookie = self.session.0.connection().uses_cookie_identity();
        if !cookie
            && !self
                .app
                .peek()
                .auth
                .paired_owner
                .as_ref()
                .is_some_and(|owner| owner.matches_session(&self.session.0))
        {
            self.error
                .set(Some("This machine hasn't been verified yet.".into()));
            return;
        }
        let expected = Expected {
            context: self.session.0.context().clone(),
            binding: self.app.peek().auth.binding.clone(),
            cookie,
        };
        let view = operations::View::capture(&self.app.peek());
        let mut owner = self.clone();
        self.pending.set(true);
        self.error.set(None);
        dioxus::core::Runtime::current().spawn(self.operations.scope, async move {
            let result = verify(
                owner.session.0.connection(),
                &expected,
                invocation.clone(),
                view.clone(),
            )
            .await;
            if !invocation.current() {
                return;
            }
            owner.pending.set(false);
            if !view.current(owner.app) {
                return;
            }
            match result {
                Ok(verified) => match verified.publish(owner.app) {
                    Ok(epoch) => {
                        owner.epoch.set(epoch);
                        owner.revoked.set(false);
                        owner.error.set(None);
                    }
                    Err(refusal) => owner.error.set(Some(refusal.message().into())),
                },
                Err(ClientError::Unauthorized) => {
                    owner.revoked.set(true);
                    owner.error.set(Some(
                        "Your session expired or was revoked. Save your work, then sign in again."
                            .into(),
                    ));
                }
                Err(_) => owner.error.set(Some(
                    "Your session couldn't be verified. Your data is safe.".into(),
                )),
            }
        });
    }
}

#[component]
pub(super) fn RecoveryNotice() -> Element {
    let mut owner = use_context::<Recovery>();
    let control = try_consume_context::<IdentityControl>();
    let relay = use_context::<Relay>();
    let identity_pending = control
        .as_ref()
        .is_some_and(|control| *control.in_flight.read());
    let retired = !(owner.epoch)().current();
    let mut verify_owner = owner.clone();
    rsx! {
        if retired || (owner.error)().is_some() || (owner.revoked)() {
            Div { class: "account-session-recovery", role: "status",
                if let Some(message) = (owner.error)() { p { "{message}" } }
                else { p { "The connection ended. Your editor and pending work were kept." } }
                Button { disabled: (owner.pending)() || identity_pending,
                    title: "Checks this window's session.",
                    onclick: move |_| verify_owner.verify(), "Check session" }
                if (owner.revoked)() {
                    if let Some(mut control) = control {
                        Button { disabled: identity_pending || relay.blocked(), onclick: move |_| {
                            match relay.retire(&relay.capture()) {
                                Ok(epoch) => control.signed_out(epoch),
                                Err(refusal) => owner.error.set(Some(refusal.message().into())),
                            }
                        }, "Sign in normally" }
                    } else { p { "Save your work, then reconnect this machine." } }
                }
            }
        }
    }
}

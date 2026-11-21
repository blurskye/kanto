//! Native identity composition. Protected handles never enter AppState or SSR.
use crate::features::authority_retirement::{Epoch, Refusal, Relay};
use crate::primitives::controls::{Button, Div};
use dioxus::prelude::*;
use kanto_client::connection::{ClientSession, ResourceContext};
use kanto_client::{identity::IdentityConnection, local::LocalDaemon};
use std::{rc::Rc, sync::Arc};

mod application;
mod identity;
mod operations;
mod recovery;
mod startup;
#[cfg(all(test, not(any(feature = "webview", feature = "device-store"))))]
mod tests;

use application::NativeApplication;
use identity::AuthorityEntry;
pub(crate) use identity::{authenticate, initialize, IdentityControl};
use startup::NativeStartup;

#[derive(Clone)]
struct NativeAuthority {
    daemon: Arc<LocalDaemon>,
    original: Rc<startup::OriginalInstallation>,
    invocation: operations::Invocation,
}
impl PartialEq for NativeAuthority {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.daemon, &other.daemon) && Rc::ptr_eq(&self.original, &other.original)
    }
}
impl NativeAuthority {
    fn key(&self) -> String {
        format!("{:p}", Arc::as_ptr(&self.daemon))
    }
}
#[derive(Clone)]
pub(crate) struct NativeSession(pub Rc<ClientSession<kanto_client::native::NativeConnection>>);
impl PartialEq for NativeSession {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

#[component]
pub(crate) fn NativeEntry() -> Element {
    let mut control = crate::features::machines::provide();
    let relay = use_context::<Relay>();
    let original = use_hook(|| relay.capture());
    // BELOW the retained ancestor Relay and ABOVE selectable entry lifetimes.
    // Native code is cfg-excluded from SSR/browser; only this producer starts.
    let mut startup = startup::provide(original);
    let authority = (control.authority)();
    // Selection writes mark THIS retained producer scope dirty before task
    // polling. Cancel stale attach/start futures synchronously on that render;
    // reading a Resource never creates a new startup invocation.
    startup.producer.cancel_retired();
    let key = authority.key();
    rsx! {
        if let Some(machine) = (control.selected)() { RemoteEntry { key: "{machine}:{key}", machine, authority } }
        else { LocalEntry { key: "{key}" } }
        if (control.adding)() {
            crate::mobile::PairMachine { on_paired: move |(id, epoch)| { if control.select(Some(id), &epoch) { control.adding.set(false); } } }
        }
    }
}

#[component]
fn RemoteEntry(machine: String, authority: Epoch) -> Element {
    let mut control = use_context::<crate::features::machines::MachineControl>();
    let relay = use_context::<Relay>();
    let owner = operations::use_owner();
    let mut requested = use_signal(|| {
        owner
            .begin(authority)
            .expect("current selected native entry")
    });
    let mut accepted = use_signal(|| None::<(NativeSession, Epoch)>);
    let mut error = use_signal(|| None::<String>);
    let original = use_hook(move || {
        let connection = kanto_client::machines_client::saved_connection(&machine)
            .map_err(|_| "Couldn't open this machine.".to_owned())?;
        let principal = kanto_client::machines_client::paired_principal(&machine)
            .map_err(|_| "The account for this machine isn't available.".to_owned())?;
        Ok::<_, String>((connection, principal))
    });
    let request = use_resource(move || {
        let original = original.clone();
        let invocation = requested();
        async move {
            let result = async {
                invocation
                    .check()
                    .map_err(|refusal| refusal.message().to_owned())?;
                // Retries verify the ORIGINAL protected pairing/transport, not
                // credentials a different window subsequently saved.
                let (connection, principal) = original?;
                let verified = connection
                    .verify_paired_device(&principal)
                    .await
                    .map_err(|_| "The machine didn't accept this device.".to_owned())?;
                invocation
                    .check()
                    .map_err(|refusal| refusal.message().to_owned())?;
                if verified.runtime_id.is_empty() || verified.principal_id.is_empty() {
                    return Err("The machine couldn't confirm your account.".into());
                }
                Ok(NativeSession(Rc::new(ClientSession::new(
                    connection.into(),
                    ResourceContext {
                        runtime_id: verified.runtime_id,
                        principal_id: verified.principal_id,
                        project_directory_id: None,
                    },
                ))))
            }
            .await;
            (invocation, result)
        }
    });
    let commit = relay.clone();
    use_effect(move || {
        let Some((invocation, result)) = request() else {
            return;
        };
        if !invocation.current() {
            return;
        }
        match result {
            Ok(session) => {
                if let Some((old, _)) = accepted.peek().as_ref() {
                    if old.0.context() != session.0.context() {
                        error.set(Some("The machine or account changed. Save or discard your work, then choose the machine again.".into()));
                    } else {
                        error.set(None);
                    }
                    // A read-only verification cannot replace the SAME retained
                    // ClientSession or resurrect its root/notification epoch.
                    return;
                }
                match commit.check(&invocation.epoch) {
                    Ok(()) => {
                        accepted.set(Some((session, invocation.epoch)));
                        error.set(None);
                    }
                    Err(refusal) => error.set(Some(refusal.message().into())),
                }
            }
            Err(failure) => error.set(Some(failure)),
        }
    });
    let retry = relay.clone();
    rsx! {
        if let Some((session, authority)) = accepted() {
            NativeApplication { session, authority }
        } else { p { role: "status", "Connecting to remote machine…" } }
        if let Some(message) = error() {
            Div { role: "alert", "{message}"
                Button { onclick: move |_| {
                    let epoch = retry.capture();
                    match retry.check(&epoch).and_then(|_| owner.begin(epoch)) {
                        Ok(invocation) => { requested.set(invocation); error.set(None); }
                        Err(refusal) => error.set(Some(refusal.message().into())),
                    }
                }, "Verify selected pairing" }
            }
        }
        Button { onclick: move |_| { control.select(None, &relay.capture()); }, "Back to this computer" }
        if let Some(message) = (control.error)() { p { role: "alert", "{message}" } }
    }
}

#[component]
fn LocalEntry() -> Element {
    let relay = use_context::<Relay>();
    let mut startup = use_context::<NativeStartup>();
    let mut accepted = use_signal(|| None::<(NativeAuthority, Epoch)>);
    let mut error = use_signal(|| None::<String>);
    let reply = startup.producer.reply;
    let resource_state = reply.state();
    use_effect(move || {
        let state = resource_state();
        let Some(reply) = reply() else {
            if state == UseResourceState::Stopped {
                error.set(Some(
                    "Startup was cancelled. Check the installation and reopen the app.".into(),
                ));
            }
            return;
        };
        if let Ok(authority) = &reply.value {
            if accepted
                .peek()
                .as_ref()
                .is_some_and(|(old, _)| old == authority)
            {
                return;
            }
        }
        // This is the ORIGINAL producer ticket, not a new epoch captured by
        // LocalEntry around a Resource value from another selection lifetime.
        if !reply.invocation.current() {
            if state == UseResourceState::Pending {
                return;
            }
            error.set(Some(
                "Startup didn't finish. Check the installation and reopen the app.".into(),
            ));
            return;
        }
        match reply.value {
            Ok(authority) => {
                if authority.invocation != reply.invocation {
                    error.set(Some(Refusal::Stale.message().into()));
                    return;
                }
                let next = startup::publication_epoch(&reply.invocation, accepted.peek().is_some());
                match next {
                    Ok(epoch) => {
                        accepted.set(Some((authority, epoch)));
                        error.set(None);
                    }
                    Err(refusal) => error.set(Some(refusal.message().into())),
                }
            }
            Err(failure) => error.set(Some(failure)),
        }
    });
    rsx! {
        if let Some((authority, epoch)) = accepted() {
            AuthorityEntry { key: "{authority.key()}", authority, epoch }
        } else { p { role: "status", "Connecting to the local daemon…" } }
        if let Some(message) = error() {
            Div { role: "alert", "{message}"
                Button { onclick: move |_| match startup.producer.verify(&relay) {
                    Ok(()) => error.set(None),
                    Err(refusal) => error.set(Some(refusal.message().into())),
                }, "Check local installation" }
            }
        }
    }
}

#[component]
pub(crate) fn NativeAccountButton() -> Element {
    let session = use_context::<NativeSession>();
    let control = try_consume_context::<IdentityControl>();
    let recovery = use_context::<recovery::Recovery>();
    let mut error = use_signal(|| None::<String>);
    let recovery_epoch = recovery.epoch;
    use_effect(move || {
        // Only the explicit verified root publisher changes this signal. An
        // error/equal-cookie response never clears its own unknown outcome.
        if recovery_epoch().current() {
            error.set(None);
        }
    });
    let relay = use_context::<Relay>();
    let reason = relay.blocker();
    let blocked = reason.is_some();
    let Some(control) = control else {
        let mut machines = consume_context::<crate::features::machines::MachineControl>();
        return rsx! {
            recovery::RecoveryNotice {}
            Button { class: "account-menu-item", disabled: blocked,
                title: if blocked { "Send or discard drafts and wait for running work before disconnecting." } else { "Disconnect remote machine" },
                onclick: move |_| { machines.select(None, &relay.capture()); }, "Disconnect remote machine" }
        };
    };
    let pending = *control.in_flight.read();
    rsx! {
        recovery::RecoveryNotice {}
        Div { class: "account-signout",
            if let Some(message) = error() { span { role: "alert", "{message}" } }
            Button {
                id: "account-sign-out", r#type: "button", class: "account-menu-item",
                disabled: pending || blocked,
                title: reason.unwrap_or("Log out"),
                onclick: move |_| {
                    let source = session.clone(); let mut control = control.clone(); let mut recovery = recovery.clone();
                    if *control.in_flight.peek() { return; }
                    let epoch = match relay.retire(&relay.capture()) {
                        Ok(epoch) => epoch,
                        Err(_) => { error.set(Some("Couldn't sign out. Try again.".into())); return; }
                    };
                    let invocation = match control.operations.begin(epoch) {
                        Ok(invocation) => invocation,
                        Err(_) => { error.set(Some("Couldn't sign out. Try again.".into())); return; }
                    };
                    recovery.invalidate();
                    control.in_flight.set(true); error.set(None);
                    dioxus::core::Runtime::current().spawn(control.owner, async move {
                        let result = source.0.connection().logout().await;
                        // Clear the flag on every exit, or sign-out stays disabled until restart.
                        if let Ok(mut flag) = control.in_flight.try_write() { *flag = false; }
                        if !invocation.current() || !control.is_active(&source) { return; }
                        match result {
                            Ok(()) | Err(kanto_client::connection::ClientError::Unauthorized) => {
                                recovery.revoked.set(true);
                                if invocation.epoch.relay().and_then(|relay| relay.check(&invocation.epoch)).is_err() {
                                    if let Ok(mut value) = error.try_write() { *value = Some("You were signed out, but unsaved work is still open. Save or discard it, then sign in again.".into()); }
                                } else { control.signed_out(invocation.epoch); }
                            }
                            Err(_) => {
                                if let Ok(mut value) = error.try_write() { *value = Some("Couldn't confirm you were logged out. Your data is safe; check this session before trying again.".into()); }
                            }
                        }
                    });
                },
                crate::components::shared::icons::IconLogOut {}
                span { "Log out" }
            }
            if let Some(reason) = reason { span { class: "account-signout-reason", "{reason}" } }
        }
    }
}

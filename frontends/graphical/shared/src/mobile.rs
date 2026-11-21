//! Android remote-client composition: pair with a machine, remember it, and run
//! the shared UI against it over the Iroh application transport.
//!
//! The device never executes agent work locally; it connects to a paired host.
//! A saved default opens directly. The account picker can switch machines or
//! reuse this pairing flow; cancelling it leaves the current app mounted.
use crate::components::shared::icons::KantoMark;
use crate::features::onboarding::{
    SETUP_ACTIONS, SETUP_CONTENT, SETUP_COPY, SETUP_FIELD, SETUP_KICKER, SETUP_PRIMARY,
    SETUP_SECONDARY,
};
use crate::primitives::controls::{Button, Div, Header, Input, Main, Section, Textarea};
use dioxus::prelude::*;
#[cfg(target_os = "android")]
use kanto_client::connection::{ClientSession, ResourceContext};
#[cfg(target_os = "android")]
use kanto_contracts::machines::SavedMachine;
use kanto_contracts::machines::{
    ClaimRemoteOwnerRequest, IrohTicketInspection, RemoteServerProfile,
};
#[cfg(target_os = "android")]
use std::rc::Rc;
#[cfg(target_os = "android")]
mod bootstrap;
#[cfg(target_os = "android")]
use bootstrap::MobileBootstrap;

/// The Android WebView does not resolve the `asset!` protocol, so the built
/// Tailwind sheet is inlined into the document on this platform.
#[cfg(target_os = "android")]
pub(crate) const ANDROID_CSS: &str = concat!(
    include_str!("../assets/tailwind.css"),
    "\n",
    include_str!("../assets/settings-release.css"),
);

#[cfg(target_os = "android")]
#[derive(Clone)]
pub(crate) struct MobileSession(pub Rc<ClientSession<kanto_client::iroh::IrohConnection>>);
#[cfg(target_os = "android")]
impl PartialEq for MobileSession {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// The setup shell shared with first-run onboarding: canvas, panel, mark.
fn shell(title: &'static str, body: Element) -> Element {
    let control = try_consume_context::<crate::features::machines::MachineControl>();
    rsx! {
        Div { role: "dialog", aria_modal: "true", aria_label: title,
            class: "fixed inset-0 z-[7000] grid place-items-center overflow-y-auto bg-kanto-canvas p-7 font-sans text-kanto-primary max-[620px]:items-start max-[620px]:px-5 max-[620px]:py-[22px]",
            if let Some(mut control) = control {
                if (control.adding)() { Button { class: "machine-pair-cancel", onclick: move |_| control.adding.set(false), "Cancel" } }
            }
            Main { class: "flex min-h-[540px] w-[min(560px,100%)] flex-col",
                Header { class: "mb-[54px] flex min-h-11 items-center justify-between max-[620px]:mb-[38px]",
                    Div { class: "flex items-center gap-2 text-[15px] font-semibold tracking-[-0.01em]",
                        span { class: "grid size-6 place-items-center [&_svg]:size-6", KantoMark {} }
                        span { "Kanto Bot" }
                    }
                    span { class: "text-[11px] text-kanto-muted", "{title}" }
                }
                Section { class: SETUP_CONTENT, {body} }
            }
        }
    }
}

#[cfg(target_os = "android")]
#[component]
pub(crate) fn MobileEntry() -> Element {
    let mut control = crate::features::machines::provide();
    let authority = (control.authority)();
    let key = authority.key();
    rsx! {
        if let Some(machine) = (control.selected)() { MobileApplication { key: "{machine}:{key}", machine, authority } }
        else { MobileMachineStartup {} }
        if (control.adding)() {
            PairMachine { on_paired: move |(id, epoch)| { if control.select(Some(id), &epoch) { control.adding.set(false); } } }
        }
    }
}
#[cfg(target_os = "android")]
#[component]
fn MobileMachineStartup() -> Element {
    let mut machines = use_resource(|| async {
        kanto_client::machines_client::list_machines().map_err(|error| error.to_string())
    });
    match machines() {
        None => shell(
            "Connecting",
            rsx! { p { class: SETUP_COPY, role: "status", "Loading paired machines…" } },
        ),
        Some(Err(error)) => shell(
            "Connect",
            rsx! {
                p { class: SETUP_KICKER, "Connection" }
                h1 { "The machine list could not be loaded" }
                p { class: "mt-4 text-xs text-kanto-danger", role: "alert", "{error}" }
                Div { class: SETUP_ACTIONS,
                    Button { class: SETUP_PRIMARY, onclick: move |_| machines.restart(), "Retry" }
                }
            },
        ),
        Some(Ok(list)) if list.is_empty() => {
            rsx! { PairMachine { on_paired: move |_| machines.restart() } }
        }
        Some(Ok(list)) => rsx! { SavedMachines { machines: list } },
    }
}

#[cfg(target_os = "android")]
#[component]
fn SavedMachines(machines: Vec<SavedMachine>) -> Element {
    let mut control = use_context::<crate::features::machines::MachineControl>();
    let relay = use_context::<crate::features::authority_retirement::Relay>();
    let startup_epoch = use_hook(|| relay.capture());
    let selected = control.selected;
    let default = machines
        .iter()
        .find(|machine| machine.is_default)
        .map(|m| m.profile.id.clone());
    use_effect(move || {
        if *control.initial.peek() && startup_epoch.current() {
            control.initial.set(false);
            if selected.peek().is_none() {
                control.select(default.clone(), &startup_epoch);
            }
        }
    });
    shell(
        "Choose a machine",
        rsx! {
            p { class: SETUP_KICKER, "Machines" }
            h1 { "Which machine should this device use?" }
            p { class: SETUP_COPY, "Choose a saved machine, or connect another one." }
            Button { class: SETUP_SECONDARY, onclick: move |_| control.adding.set(true), "+ Add remote machine" }
            Div { class: "border-t border-kanto-border",
                for machine in machines {
                    Button {
                        key: "{machine.profile.id}",
                        class: "flex min-h-[74px] w-full cursor-pointer items-center justify-between gap-5 border-0 border-b border-kanto-border bg-transparent px-0 text-left text-inherit hover:bg-kanto-hover focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-kanto-accent",
                        onclick: {
                            let id = machine.profile.id.clone();
                            let relay = relay.clone();
                            move |_| { control.select(Some(id.clone()), &relay.capture()); }
                        },
                        span { class: "grid gap-1",
                            strong { class: "text-sm font-medium", "{machine.profile.label}" }
                            small { class: "text-xs text-kanto-muted", "{machine.profile.endpoint_fingerprint} · {machine.profile.role}" }
                        }
                        span { class: "text-lg text-kanto-muted", aria_hidden: "true", "›" }
                    }
                }
            }
        },
    )
}

#[derive(Clone, PartialEq)]
enum PairStep {
    Ticket,
    Owner(IrohTicketInspection),
    Device(IrohTicketInspection),
    Paired(RemoteServerProfile),
}

#[component]
pub(crate) fn PairMachine(
    on_paired: EventHandler<(String, crate::features::authority_retirement::Epoch)>,
) -> Element {
    let relay = use_context::<crate::features::authority_retirement::Relay>();
    let mut epoch = use_signal(|| relay.capture());
    let mut step = use_signal(|| PairStep::Ticket);
    let mut ticket = use_signal(String::new);
    // The ticket that passed inspection; confirmation submits only this text.
    let mut verified_ticket = use_signal(String::new);
    let mut username = use_signal(String::new);
    let mut password = use_signal(String::new);
    let saved_profile = use_hook(|| {
        kanto_client::machines_client::profile::load()
            .map_err(|_| "Couldn't read your device name. Enter one below.".to_owned())
    });
    let mut device_name = use_signal(|| match &saved_profile {
        Ok(Some(profile)) => profile.name.clone(),
        Ok(None) => if cfg!(target_os = "android") {
            "Android device"
        } else {
            "Desktop app"
        }
        .to_owned(),
        Err(_) => String::new(),
    });
    let owned_name = crate::features::identity::device_name();
    let display_name = owned_name.clone().unwrap_or_else(|| device_name());
    let mut busy = use_signal(|| false);
    let mut error = use_signal(|| saved_profile.err());
    let can_create_admin = username().trim().len() >= 2 && password().len() >= 10;
    let control = try_consume_context::<crate::features::machines::MachineControl>();
    crate::features::back::use_back_handler(move || {
        if let Some(mut control) = control {
            if *control.adding.peek() {
                control.adding.set(false);
                return true;
            }
        }
        false
    });

    match step() {
        PairStep::Ticket => shell(
            "1 of 2",
            rsx! {
                p { class: SETUP_KICKER, "Connect" }
                h1 { "Paste a connection ticket" }
                p { class: SETUP_COPY, "On your computer, create a ticket in Kanto Bot under Settings → Access & devices. A new install also prints one when it starts." }
                label { class: SETUP_FIELD,
                    span { "Connection ticket" }
                    Textarea {
                        autofocus: true,
                        autocomplete: "off",
                        spellcheck: "false",
                        value: "{ticket}",
                        placeholder: "kanto…",
                        oninput: move |event: FormEvent| ticket.set(event.value()),
                    }
                    small { "Keep this ticket private. It works once." }
                }
                if let Some(message) = error() {
                    p { class: "mt-4 text-xs text-kanto-danger", role: "alert", "{message}" }
                }
                Div { class: SETUP_ACTIONS,
                    if cfg!(target_os = "android") {
                    Button {
                        class: SETUP_SECONDARY,
                        disabled: busy(),
                        onclick: move |_| {
                            error.set(None);
                            #[cfg(target_os = "android")]
                            {
                                busy.set(true);
                                let captured = epoch.peek().clone();
                                spawn(async move {
                                    let result = crate::platform::qr::scan().await;
                                    if !captured.current() { error.set(Some("The ticket changed. Scan again.".into())); busy.set(false); return; }
                                    match result {
                                        Ok(Some(value)) => ticket.set(value),
                                        Ok(None) => {},
                                        Err(message) => error.set(Some(message.to_owned())),
                                    }
                                    busy.set(false);
                                });
                            }
                        },
                        "Scan QR code"
                    }
                    }
                    Button {
                        class: SETUP_PRIMARY,
                        disabled: busy() || ticket().trim().is_empty(),
                        onclick: move |_| {
                            busy.set(true);
                            error.set(None);
                            let value = ticket();
                            let captured = epoch.peek().clone();
                            spawn(async move {
                                let result = kanto_client::machines_client::inspect_ticket(&value).await;
                                if !captured.current() { error.set(Some("The ticket changed. Check it again.".into())); busy.set(false); return; }
                                // An edit made during the check means this reply is for other text.
                                if *ticket.peek() != value { error.set(Some("The ticket changed while checking. Check it again.".into())); busy.set(false); return; }
                                verified_ticket.set(value);
                                match result {
                                    Ok(inspection) if inspection.purpose == "bootstrap_owner" && !inspection.owner_configured => {
                                        step.set(PairStep::Owner(inspection));
                                    }
                                    Ok(inspection) => step.set(PairStep::Device(inspection)),
                                    Err(error_value) => error.set(Some(error_value.to_string())),
                                }
                                busy.set(false);
                            });
                        },
                        if busy() { "Verifying…" } else { "Verify and connect" }
                    }
                }
            },
        ),
        PairStep::Owner(inspection) => shell(
            "2 of 2",
            rsx! {
                p { class: SETUP_KICKER, "Account" }
                h1 { "Create the admin account" }
                Identity { inspection: inspection.clone() }
                Div { class: "mt-4 grid gap-[18px]",
                    label { class: SETUP_FIELD,
                        span { "Username" }
                        Input { autocomplete: "username", value: "{username}", oninput: move |event: FormEvent| username.set(event.value()) }
                    }
                    label { class: SETUP_FIELD,
                        span { "Password" }
                        Input { r#type: "password", autocomplete: "new-password", value: "{password}", oninput: move |event: FormEvent| password.set(event.value()) }
                        small { "At least 10 characters" }
                    }
                    label { class: SETUP_FIELD,
                        span { "Device name" }
                        Input { autocomplete: "off", value: "{display_name}", readonly: owned_name.is_some(), oninput: move |event: FormEvent| device_name.set(event.value()) }
                        if owned_name.is_some() { small { "Uses your device profile. Rename it in Settings." } }
                    }
                }
                if let Some(message) = error() {
                    p { class: "mt-4 text-xs text-kanto-danger", role: "alert", "{message}" }
                }
                Div { class: SETUP_ACTIONS,
                    Button {
                        class: SETUP_SECONDARY,
                        disabled: busy(),
                        onclick: move |_| { error.set(None); step.set(PairStep::Ticket); },
                        "Change ticket"
                    }
                    Button {
                        class: SETUP_PRIMARY,
                        disabled: busy() || !can_create_admin || device_name().trim().is_empty(),
                        onclick: move |_| {
                            busy.set(true);
                            error.set(None);
                            let source = epoch.peek().clone();
                            let captured = match source.relay().and_then(|relay| relay.retire(&source)) {
                                Ok(captured) => { epoch.set(captured.clone()); captured }
                                Err(refusal) => { busy.set(false); error.set(Some(refusal.message().into())); return; }
                            };
                            let request = ClaimRemoteOwnerRequest {
                                ticket: verified_ticket(),
                                username: username(),
                                password: password(),
                                device_name: device_name(),
                            };
                            spawn(async move {
                                let result = kanto_client::machines_client::claim_owner(request).await;
                                if !captured.current() { error.set(Some("The ticket changed. Check your saved machines.".into())); busy.set(false); return; }
                                match result {
                                    Ok(profile) => {
                                        password.set(String::new());
                                        step.set(PairStep::Paired(profile));
                                    }
                                    Err(error_value) => error.set(Some(error_value.to_string())),
                                }
                                busy.set(false);
                            });
                        },
                        if busy() { "Pairing…" } else { "Create account and pair" }
                    }
                }
            },
        ),
        PairStep::Device(inspection) => shell(
            "2 of 2",
            rsx! {
                p { class: SETUP_KICKER, "Pair this device" }
                h1 { "Pair with this computer" }
                Identity { inspection: inspection.clone() }
                Div { class: "mt-4 grid gap-[18px]",
                    label { class: SETUP_FIELD,
                        span { "Device name" }
                        Input { autocomplete: "off", value: "{display_name}", readonly: owned_name.is_some(), oninput: move |event: FormEvent| device_name.set(event.value()) }
                        if owned_name.is_some() { small { "Uses your device profile. Rename it in Settings." } }
                    }
                }
                if let Some(message) = error() {
                    p { class: "mt-4 text-xs text-kanto-danger", role: "alert", "{message}" }
                }
                Div { class: SETUP_ACTIONS,
                    Button {
                        class: SETUP_SECONDARY,
                        disabled: busy(),
                        onclick: move |_| { error.set(None); step.set(PairStep::Ticket); },
                        "Change ticket"
                    }
                    Button {
                        class: SETUP_PRIMARY,
                        disabled: busy() || device_name().trim().is_empty(),
                        onclick: move |_| {
                            busy.set(true);
                            error.set(None);
                            let source = epoch.peek().clone();
                            let captured = match source.relay().and_then(|relay| relay.retire(&source)) {
                                Ok(captured) => { epoch.set(captured.clone()); captured }
                                Err(refusal) => { busy.set(false); error.set(Some(refusal.message().into())); return; }
                            };
                            let value = verified_ticket();
                            let name = device_name();
                            spawn(async move {
                                let result = kanto_client::machines_client::pair_device(&value, name).await;
                                if !captured.current() { error.set(Some("The ticket changed. Check your saved machines.".into())); busy.set(false); return; }
                                match result {
                                    Ok(profile) => step.set(PairStep::Paired(profile)),
                                    Err(error_value) => error.set(Some(error_value.to_string())),
                                }
                                busy.set(false);
                            });
                        },
                        if busy() { "Pairing…" } else { "Pair device" }
                    }
                }
            },
        ),
        PairStep::Paired(profile) => shell(
            "Paired",
            rsx! {
                Div { class: "mb-[22px] grid size-11 place-items-center rounded-full bg-kanto-raised text-xl text-kanto-success", "✓" }
                h1 { "This device is paired" }
                p { class: SETUP_COPY, "You can now use {profile.label} from this device." }
                Div { class: SETUP_ACTIONS,
                    Button {
                        class: SETUP_PRIMARY,
                        onclick: move |_| {
                            let captured = epoch.peek().clone();
                            if captured.current() { on_paired.call((profile.id.clone(), captured)); }
                            else { error.set(Some("The ticket changed. Reopen your saved machines.".into())); }
                        },
                        "Open {profile.label}"
                    }
                }
            },
        ),
    }
}

#[component]
fn Identity(inspection: IrohTicketInspection) -> Element {
    rsx! {
        Div { class: "mt-5 flex items-center justify-between gap-5 border-y border-kanto-border py-3",
            span { class: "grid gap-0.5",
                strong { class: "text-[13px] font-medium", "{inspection.server_name}" }
                small { class: "text-[11px] text-kanto-muted", "Computer {inspection.endpoint_fingerprint}" }
            }
            span { class: "text-[11px] font-medium text-kanto-success", "Verified" }
        }
    }
}

#[cfg(target_os = "android")]
#[component]
fn MobileApplication(
    machine: String,
    authority: crate::features::authority_retirement::Epoch,
) -> Element {
    let mut control = use_context::<crate::features::machines::MachineControl>();
    let connection = use_hook({
        let machine = machine.clone();
        move || {
            // Capture the original credential/peer and principal once. Retry
            // may verify these, never reload a changed saved account around it.
            let connection = kanto_client::machines_client::saved_connection(&machine)
                .map_err(|error| error.to_string())?;
            let principal = kanto_client::machines_client::paired_principal(&machine)
                .map_err(|error| error.to_string())?;
            Ok::<_, String>((connection, principal))
        }
    });
    let relay = use_context::<crate::features::authority_retirement::Relay>();
    let mut request_epoch = use_signal(|| authority);
    let mut accepted = use_signal(|| {
        None::<(
            kanto_client::iroh::PairedDeviceIdentity,
            crate::features::authority_retirement::Epoch,
        )>
    });
    let mut verification_error = use_signal(|| None::<String>);
    // Verify this saved credential/peer, retaining its ORIGINAL generation.
    let identity = use_resource({
        let connection = connection.clone();
        move || {
            let connection = connection.clone();
            let epoch = request_epoch();
            async move {
                let result = async {
                    if !epoch.current() {
                        return Err(crate::features::authority_retirement::Refusal::Stale
                            .message()
                            .to_owned());
                    }
                    let (connection, principal) = connection?;
                    connection
                        .verify_paired_device(&principal)
                        .await
                        .map_err(|error| error.to_string())
                }
                .await;
                (epoch, result)
            }
        }
    });
    let commit = relay.clone();
    use_effect(move || {
        let Some((epoch, result)) = identity() else {
            return;
        };
        if !epoch.current() {
            return;
        }
        match result {
            Ok(verified) => {
                if accepted.peek().as_ref().is_some_and(|(old, _)| {
                    old.runtime_id != verified.runtime_id
                        || old.principal_id != verified.principal_id
                }) {
                    verification_error.set(Some("This machine's identity changed. Save or discard your work, then choose it again.".into()));
                    return;
                }
                match commit.check(&epoch) {
                    Ok(()) => {
                        accepted.set(Some((verified, epoch)));
                        verification_error.set(None);
                    }
                    Err(refusal) => verification_error.set(Some(refusal.message().into())),
                }
            }
            Err(error) => verification_error.set(Some(error)),
        }
    });
    // One verified machine mount owns exactly one session. Re-renders from
    // machine-control changes and verification retries reuse this owner, so
    // the provided feature context, bootstrap loading and retry share one
    // epoch instead of racing a newer session with the same machine.
    let session_owner = use_hook(|| {
        crate::features::session::MountedSession::<kanto_client::iroh::IrohConnection>::new()
    });
    let connection = match connection {
        Ok((connection, _)) => connection,
        Err(error) => {
            return shell(
                "Connect",
                rsx! {
                    p { class: SETUP_KICKER, "Connection" }
                    h1 { "The machine could not be reached" }
                    p { class: "mt-4 text-xs text-kanto-danger", role: "alert", "{error}" }
                    Div { class: SETUP_ACTIONS,
                        Button { class: SETUP_SECONDARY, onclick: move |_| { control.select(None, &relay.capture()); }, "Choose another machine" }
                    }
                },
            );
        }
    };
    let Some((verified, authority)) = accepted() else {
        if let Some(error) = verification_error() {
            let retry = relay.clone();
            return shell(
                "Connect",
                rsx! {
                    p { role: "alert", "{error}" }
                    Div { class: SETUP_ACTIONS,
                        Button { class: SETUP_SECONDARY, onclick: move |_| match retry.retire(&retry.capture()) {
                            Ok(epoch) => { request_epoch.set(epoch); verification_error.set(None); }
                            Err(refusal) => verification_error.set(Some(refusal.message().into())),
                        }, "Retry verification" }
                        Button { class: SETUP_SECONDARY, onclick: move |_| { control.select(None, &relay.capture()); }, "Choose another machine" }
                    }
                },
            );
        }
        return shell(
            "Connecting",
            rsx! { p { class: SETUP_COPY, role: "status", "Connecting…" } },
        );
    };

    let session = MobileSession(session_owner.verified(
        connection,
        ResourceContext {
            runtime_id: verified.runtime_id.clone(),
            principal_id: verified.principal_id.clone(),
            project_directory_id: None,
        },
    ));
    rsx! { MobileBootstrap { session, machine, authority } }
}

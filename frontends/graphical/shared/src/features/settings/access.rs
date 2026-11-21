//! Selected-runtime paired-client inspection/revocation using the existing owner.

use crate::{
    features::{
        draft::Edit,
        run_view::{self, Source},
    },
    models::AppState,
    primitives::controls::{Button, Div, Input, Section},
};
use dioxus::prelude::*;
use kanto_client::machines::MachinesConnection;
use kanto_contracts::machines::{PairedDevice, PairingOffer};

#[derive(Clone)]
struct Snapshot {
    source: Source,
    rows: Vec<PairedDevice>,
}
fn refresh(
    app: Signal<AppState>,
    mut snapshot: Signal<Option<Snapshot>>,
    mut busy: Signal<bool>,
    mut error: Signal<Option<&'static str>>,
    mut generation: Signal<Edit>,
    requested: bool,
) {
    if *busy.peek() {
        return;
    }
    let source = run_view::capture(app);
    let ticket = Edit::default();
    generation.set(ticket.clone());
    busy.set(true);
    error.set(None);
    source.clone().spawn(async move {
        let result = async {
            source.revalidate_runtime().await?;
            let result = source
                .connection
                .endpoint
                .as_ref()
                .map_err(Clone::clone)?
                .paired_devices()
                .await;
            source.revalidate_runtime().await?;
            result
        }
        .await;
        if !generation.try_peek().is_ok_and(|g| *g == ticket) {
            return;
        }
        if let Ok(mut flag) = busy.try_write() {
            *flag = false;
        }
        if !source.runtime_current() {
            if requested {
                if let Ok(mut message) = error.try_write() {
                    *message = Some("The machine or session changed. Refresh to continue.");
                }
            }
            return;
        }
        match result {
            Ok(rows) => snapshot.set(Some(Snapshot { source, rows })),
            Err(_) if requested => error.set(Some("Couldn't refresh paired devices. Try again.")),
            Err(_) => {}
        }
    });
}

#[component]
pub(super) fn AccessDevicesPanel(
    app: Signal<AppState>,
    active: bool,
    #[props(default)] embedded: bool,
    #[props(default = true)] compact: bool,
) -> Element {
    let snapshot = use_signal(|| None::<Snapshot>);
    let busy = use_signal(|| false);
    let error = use_signal(|| None::<&'static str>);
    let generation = use_signal(Edit::default);
    let mut attempted = use_signal(|| false);
    let mut pending = use_signal(|| None::<PairedDevice>);
    let mut pairing = use_signal(|| None::<(Source, PairingOffer)>);
    let pairing_busy = use_signal(|| false);
    use_effect(use_reactive!(|active| {
        if active && !*attempted.peek() {
            attempted.set(true);
            refresh(app, snapshot, busy, error, generation, false);
        }
    }));
    let current = snapshot().filter(|s| s.source.runtime_current());
    let pending_current = pending().filter(|device| {
        active
            && current.as_ref().is_some_and(|s| {
                s.rows.iter().any(|row| {
                    row.id == device.id
                        && row.enabled == device.enabled
                        && row.endpoint_id == device.endpoint_id
                })
            })
    });
    rsx! {
        Div { class: if embedded { "settings-paired-heading settings-release-toolbar" } else { "settings-release-toolbar" },
            if embedded { h2 { "Paired devices" } }
            else { p { class: "settings-release-help", "Devices paired with the selected machine. Removing one doesn't delete chats." } }
            Div { class: "settings-paired-actions",
                Button { class: "settings-release-action", disabled: busy(), onclick: move |_| if active { refresh(app, snapshot, busy, error, generation, true); }, if busy() { "Reading access…" } else if embedded { "Refresh" } else { "Refresh access" } }
                if embedded {
                    Button { class: "settings-release-action settings-primary", disabled: !active || pairing_busy(),
                        onclick: move |_| if active { pair(app, pairing, pairing_busy, error); },
                        if pairing_busy() { "Creating…" } else { "Add device" } }
                }
            }
        }
        if let Some(message) = error() { p { class: "settings-release-error", role: "alert", "{message}" } }
        Section { class: if embedded { "settings-paired-card settings-release-section" } else { "settings-release-section" }, aria_label: "Paired clients",
            if !embedded { h2 { "Paired clients" } }
            match current {
                None => rsx! {},
                Some(snapshot) if snapshot.rows.is_empty() => rsx! { p { class: "settings-release-help", "No paired devices." } },
                Some(snapshot) => rsx! { for device in snapshot.rows {
                    Div { key: "{device.id}", class: "settings-release-device",
                        if !compact && embedded { span { class: "settings-row-icon", crate::features::settings_controls::SettingsMenuIcon { name: "laptop" } } }
                        Div { strong { "{device.name}" } if !embedded || !device.enabled { small { if device.enabled { "Access enabled" } else { "Revoked" } } } }
                        Button { class: "settings-release-action", disabled: busy() || !device.enabled, aria_label: "Revoke access for {device.name}",
                            onclick: move |_| if active { crate::primitives::focus::current().remember(); pending.set(Some(device.clone())); }, if !compact && embedded { "Revoke" } else { "Revoke…" } }
                    }
                } },
            }
        }
        if let Some((_, offer)) = pairing().filter(|(source, _)| active && source.runtime_current()) {
            crate::features::dialogs::SettingsDialog { title: "Add a device", desktop: !compact, on_close: move |_| pairing.set(None),
                label { class: "settings-release-field", span { "Pairing ticket" }
                    textarea { class: "kanto-field", readonly: true, rows: "6", value: offer.ticket.clone() }
                }
                p { class: "settings-release-help", "On the new device, choose Add a machine and paste this. It works once and expires after 15 minutes." }
                crate::components::shared::copy_button::CopyButton { content: offer.ticket.clone(), label: "Copy ticket", copied_label: "Copied" }
            }
        }
        crate::primitives::motion::Presented { open: pending_current.is_some(),
        if let Some(device) = pending_current {
            crate::features::dialogs::ConfirmSettingsActionDialog {
                title: format!("Revoke {}?", device.name),
                description: "Remove this device's access? It will need to pair again.".to_owned(),
                action: "Revoke access".to_owned(),
                on_cancel: move |_| { pending.set(None); crate::primitives::focus::current().restore(); },
                on_confirm: move |_| if active { revoke(app, &device, Owner { snapshot, busy, error, generation }, pending); },
            }
        }
        }
    }
}

/// The paired-device list's signals, shared by the phone and wide pages.
#[derive(Clone, Copy)]
struct Owner {
    snapshot: Signal<Option<Snapshot>>,
    busy: Signal<bool>,
    error: Signal<Option<&'static str>>,
    generation: Signal<Edit>,
}

/// Asks the selected machine for a one-time pairing ticket.
fn pair(
    app: Signal<AppState>,
    mut pairing: Signal<Option<(Source, PairingOffer)>>,
    mut pairing_busy: Signal<bool>,
    mut error: Signal<Option<&'static str>>,
) {
    if *pairing_busy.peek() {
        return;
    }
    let source = run_view::capture(app);
    pairing_busy.set(true);
    source.clone().spawn(async move {
        let result = async {
            source.revalidate_runtime().await?;
            let offer = source.endpoint()?.create_pairing_offer().await?;
            source.revalidate_runtime().await?;
            Ok::<_, kanto_client::connection::ClientError>(offer)
        }
        .await;
        pairing_busy.set(false);
        if !source.runtime_current() {
            return;
        }
        match result {
            Ok(offer) => pairing.set(Some((source, offer))),
            Err(_) => error.set(Some("Couldn't create a pairing ticket. Try again.")),
        }
    });
}

/// Revokes one device, if the list still shows it enabled, then reads the list again.
fn revoke(
    app: Signal<AppState>,
    device: &PairedDevice,
    owner: Owner,
    mut pending: Signal<Option<PairedDevice>>,
) {
    let Owner {
        mut snapshot,
        mut busy,
        mut error,
        mut generation,
    } = owner;
    if *busy.peek() {
        return;
    }
    let Some(saved) = snapshot
        .peek()
        .clone()
        .filter(|s| s.source.runtime_current())
    else {
        return;
    };
    if !saved
        .rows
        .iter()
        .any(|row| row.id == device.id && row.enabled && row.endpoint_id == device.endpoint_id)
    {
        return;
    }
    let source = saved.source.clone();
    let id = device.id.clone();
    let ticket = Edit::default();
    generation.set(ticket.clone());
    busy.set(true);
    pending.set(None);
    error.set(None);
    source.clone().spawn(async move {
        let result = async {
            source.revalidate_runtime().await?;
            let result = source
                .connection
                .endpoint
                .as_ref()
                .map_err(Clone::clone)?
                .revoke_device(id)
                .await;
            source.revalidate_runtime().await?;
            result
        }
        .await;
        if !generation.try_peek().is_ok_and(|g| *g == ticket) {
            return;
        }
        if let Ok(mut flag) = busy.try_write() {
            *flag = false;
        }
        if !source.runtime_current() {
            return;
        }
        snapshot.set(None);
        match result {
            Ok(true) => {
                error.set(None);
                refresh(app, snapshot, busy, error, generation, false);
            }
            Ok(false) => error.set(Some("Could not revoke access. Refresh to see whether this device is already revoked or unavailable.")),
            Err(_) => error.set(Some("Couldn't confirm the removal. Refresh to check.")),
        }
    });
}

/// Paired devices on the wide Machines page: a refresh and Add device in the
/// section head, one row per device with Revoke, and the pairing code in a dialog.
#[component]
pub(super) fn DesktopPairedDevices(app: Signal<AppState>, active: bool) -> Element {
    use super::kit::{SkIcon, SkRow, SkSection};
    let snapshot = use_signal(|| None::<Snapshot>);
    let busy = use_signal(|| false);
    let error = use_signal(|| None::<&'static str>);
    let generation = use_signal(Edit::default);
    let mut attempted = use_signal(|| false);
    let mut pending = use_signal(|| None::<PairedDevice>);
    let mut pairing = use_signal(|| None::<(Source, PairingOffer)>);
    let pairing_busy = use_signal(|| false);
    let owner = Owner {
        snapshot,
        busy,
        error,
        generation,
    };
    use_effect(use_reactive!(|active| {
        if active && !*attempted.peek() {
            attempted.set(true);
            refresh(app, snapshot, busy, error, generation, false);
        }
    }));
    let current = snapshot().filter(|s| s.source.runtime_current());
    let pending_current = pending().filter(|device| {
        active
            && current.as_ref().is_some_and(|s| {
                s.rows.iter().any(|row| {
                    row.id == device.id && row.enabled && row.endpoint_id == device.endpoint_id
                })
            })
    });
    rsx! {
        SkSection { title: "Paired devices",
            actions: rsx! {
                div { class: "sk-toolbar",
                    Button { r#type: "button", class: "sk-btn ghost", aria_label: "Refresh", title: "Refresh", disabled: busy(),
                        onclick: move |_| if active { refresh(app, snapshot, busy, error, generation, true); },
                        SkIcon { name: "refresh" } }
                    Button { r#type: "button", class: "sk-btn", disabled: !active || pairing_busy(),
                        onclick: move |_| if active { pair(app, pairing, pairing_busy, error); },
                        SkIcon { name: "plus" } if pairing_busy() { "Creating…" } else { "Add device" } }
                }
            },
            div { class: "sk-card",
                match current {
                    None => rsx! {},
                    Some(snapshot) if snapshot.rows.is_empty() => rsx! { div { class: "sk-empty", "No paired devices" } },
                    Some(snapshot) => rsx! { for device in snapshot.rows {
                        SkRow { key: "{device.id}", title: device.name.clone(),
                            end: rsx! {
                                if device.enabled {
                                    Button { r#type: "button", class: "sk-btn", disabled: busy(), aria_label: "Revoke access for {device.name}",
                                        onclick: { let device = device.clone(); move |_| if active { crate::primitives::focus::current().remember(); pending.set(Some(device.clone())); } },
                                        "Revoke" }
                                } else {
                                    span { class: "sk-chip", "Revoked" }
                                }
                            } }
                    } },
                }
            }
            if let Some(message) = error() { p { class: "sk-alert", role: "alert", "{message}" } }
        }
        if let Some((_, offer)) = pairing().filter(|(source, _)| active && source.runtime_current()) {
            crate::features::dialogs::SettingsDialog { title: "Add device", desktop: true, on_close: move |_| pairing.set(None),
                div { class: "sk-form",
                    div { class: "sk-field", span { "Pairing code" }
                        span { class: "sk-secret",
                            Input { class: "sk-input mono", readonly: true, aria_label: "Pairing code", value: offer.ticket.clone() }
                            span { class: "sk-secret-eye",
                                crate::components::shared::copy_button::CopyButton { content: offer.ticket.clone(), label: "Copy", copied_label: "Copied", class: "sk-copy" } }
                        }
                    }
                }
            }
        }
        crate::primitives::motion::Presented { open: pending_current.is_some(),
            if let Some(device) = pending_current {
                crate::features::dialogs::ConfirmSettingsActionDialog {
                    title: format!("Revoke {}?", device.name),
                    description: "It has to pair again to reconnect. Its chats stay.".to_owned(),
                    action: "Revoke".to_owned(),
                    on_cancel: move |_| { pending.set(None); crate::primitives::focus::current().restore(); },
                    on_confirm: move |_| if active { revoke(app, &device, owner, pending); },
                }
            }
        }
    }
}

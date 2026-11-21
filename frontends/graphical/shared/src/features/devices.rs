//! Settings → Machine → Devices: pair phones and other machines with this runtime.
use crate::primitives::controls::{Button, Div};
use dioxus::prelude::*;
use kanto_client::machines::MachinesConnection;

const COPY: &str = "mt-2 max-w-[64ch] text-[13px] leading-5 text-kanto-muted";
const SECTION: &str = "mt-6 border-t border-kanto-border pt-5";
const ROW: &str =
    "flex min-h-[58px] items-center justify-between gap-4 border-b border-kanto-border";

/// Render a QR code as a standalone SVG. Pure Rust, so the browser and native
/// builds share it.
fn qr_svg(text: &str) -> Option<String> {
    use qrcodegen::{QrCode, QrCodeEcc};
    let code = QrCode::encode_text(text, QrCodeEcc::Medium).ok()?;
    let border = 2;
    let size = code.size() + border * 2;
    let mut path = String::new();
    for y in 0..code.size() {
        for x in 0..code.size() {
            if code.get_module(x, y) {
                path.push_str(&format!("M{},{}h1v1h-1z", x + border, y + border));
            }
        }
    }
    // Explicit pixels: percentage sizing depends on the parent chain resolving,
    // which left the SVG invisible in Firefox.
    let pixels = 224;
    Some(format!(
        r##"<svg class="qr-code" xmlns="http://www.w3.org/2000/svg" width="{pixels}" height="{pixels}" viewBox="0 0 {size} {size}" shape-rendering="crispEdges"><rect width="{size}" height="{size}" fill="#ffffff"/><path d="{path}" fill="#000000"/></svg>"##
    ))
}

fn ago(seconds: i64) -> String {
    let now = crate::platform::clock::now_seconds();
    let delta = now.saturating_sub(seconds).max(0);
    match delta {
        0..=59 => "just now".to_owned(),
        60..=3599 => format!("{} min ago", delta / 60),
        3600..=86_399 => format!("{} h ago", delta / 3600),
        _ => format!("{} d ago", delta / 86_400),
    }
}

fn fingerprint(endpoint_id: &str) -> String {
    let compact = endpoint_id
        .chars()
        .filter(|value| *value != '-')
        .collect::<String>();
    let prefix = compact.get(..8).unwrap_or(&compact);
    let suffix_start = compact.len().saturating_sub(8);
    format!("{prefix}…{}", &compact[suffix_start..])
}

fn expires_in(expires_at: i64) -> String {
    let remaining = (expires_at - crate::platform::clock::now_seconds()).max(0);
    format!("{}:{:02}", remaining / 60, remaining % 60)
}

#[component]
pub(crate) fn DevicesPanel() -> Element {
    let connection = use_context::<crate::features::session::Connection>();
    // Every asynchronous call flows through one resource keyed by these signals,
    // so results render by construction instead of through detached tasks.
    let mut reload = use_signal(|| 0u64);
    let mut requested = use_signal(|| 0u64);
    let mut revoke_target = use_signal(|| None::<String>);
    let clipboard = use_context::<crate::platform::clipboard::Clipboard>();
    let mut copy_error = use_signal(|| None::<&'static str>);

    let snapshot = use_resource({
        let connection = connection.clone();
        move || {
            let connection = connection.clone();
            let _ = reload();
            let request = requested();
            let target = revoke_target();
            async move {
                let endpoint = match &connection.endpoint {
                    Ok(endpoint) => endpoint.clone(),
                    Err(error) => {
                        let message = error.to_string();
                        return (Err(message.clone()), Err(message.clone()), Err(message));
                    }
                };
                if let Some(id) = target {
                    let _ = endpoint.revoke_device(id).await;
                }
                let info = endpoint
                    .machine_connection_info()
                    .await
                    .map_err(|error| error.to_string());
                let devices = endpoint
                    .paired_devices()
                    .await
                    .map_err(|error| error.to_string());
                let offer = if request == 0 {
                    Ok(None)
                } else {
                    endpoint
                        .create_pairing_offer()
                        .await
                        .map(Some)
                        .map_err(|error| error.to_string())
                };
                (info, devices, offer)
            }
        }
    });

    let state = snapshot();
    let busy =
        requested() > 0 && matches!(&state, None | Some((_, _, Err(_))) | Some((_, _, Ok(None))));
    let (info_result, devices_result, offer_result) = match state {
        Some((info, devices, offer)) => (Some(info), Some(devices), Some(offer)),
        None => (None, None, None),
    };

    rsx! {
        h1 { "Devices" }
        p { class: COPY, "Devices that can connect to this machine. Tickets work once and expire after 15 minutes." }
        Div { class: SECTION,
            Div { class: "flex items-center justify-between gap-4",
                span { class: "grid gap-0.5",
                    strong { class: "text-[13px] font-medium text-kanto-primary", "Connected machine" }
                    small { class: "text-[11px] text-kanto-muted",
                        match info_result {
                            None => String::new(),
                            Some(Ok(value)) => format!(
                                "Node {} · API v{}",
                                fingerprint(&value.endpoint_id),
                                value.protocol_version
                            ),
                            Some(Err(error)) => format!("Endpoint unavailable: {error}"),
                        }
                    }
                }
                Button {
                    class: "kanto-button bg-kanto-primary font-medium text-kanto-inverse hover:enabled:opacity-90",
                    disabled: busy,
                    // `requested` is a resource dependency, so one write re-runs it
                    // with the new offer request; `reload` is for revoke refreshes only.
                    onclick: move |_| requested += 1,
                    if busy { "Creating…" } else { "Pair a device" }
                }
            }
            match offer_result {
                Some(Err(error)) => rsx! {
                    p { class: "mt-4 text-xs text-kanto-danger", role: "alert", "{error}" }
                },
                Some(Ok(Some(value))) => rsx! {
                    Div { class: "mt-5 grid gap-4 sm:grid-cols-[240px_1fr]",
                        Div { class: "rounded-lg bg-white p-2", style: "width:240px;height:240px",
                            if let Some(svg) = qr_svg(&value.ticket) {
                                div { dangerous_inner_html: svg }
                            }
                        }
                        Div { class: "grid content-start gap-3",
                            label { class: "grid gap-1.5 text-[13px] font-medium text-kanto-primary",
                                span { "Pairing ticket" }
                                textarea {
                                    readonly: true,
                                    rows: "6",
                                    class: "w-full resize-none rounded-md border border-kanto-border bg-kanto-input p-2 font-mono text-[11px] leading-4 text-kanto-primary",
                                    value: "{value.ticket}",
                                }
                                small { class: "text-[11px] font-normal text-kanto-muted",
                                    "Open Kanto Bot on the new device, choose Connect to a machine, and scan the code or paste the ticket. Expires in {expires_in(value.expires_at)}."
                                }
                            }
                            Div { class: "flex gap-2",
                                Button {
                                    class: "kanto-button bg-kanto-selected text-kanto-primary hover:enabled:bg-kanto-hover",
                                    onclick: {
                                        let ticket = value.ticket.clone();
                                        move |_| {
                                            let write = clipboard.write(ticket.clone());
                                            async move { copy_error.set(write.await.err()); }
                                        }
                                    },
                                    "Copy ticket"
                                }
                                if let Some(error) = copy_error() {
                                    p { role: "alert", class: "text-xs text-kanto-danger", "{error}" }
                                }
                                Button {
                                    class: "kanto-button bg-transparent text-kanto-secondary hover:enabled:bg-kanto-hover",
                                    onclick: move |_| requested.set(0),
                                    "Hide"
                                }
                            }
                        }
                    }
                },
                _ => rsx! {},
            }
        }
        Div { class: SECTION,
            h2 { class: "text-[13px] font-semibold text-kanto-primary", "Paired devices" }
            match devices_result {
                None => rsx! {},
                Some(Err(error)) => rsx! {
                    p { class: "mt-2 text-xs text-kanto-danger", role: "alert", "{error}" }
                },
                Some(Ok(list)) if list.is_empty() => rsx! {
                    p { class: COPY, "No devices are paired with this machine yet." }
                },
                Some(Ok(list)) => rsx! {
                    Div { class: "mt-2",
                        for device in list {
                            Div { key: "{device.id}", class: ROW,
                                span { class: "grid gap-0.5",
                                    strong { class: "text-[13px] font-medium text-kanto-primary", "{device.name}" }
                                    small { class: "text-[11px] text-kanto-muted",
                                        "{fingerprint(&device.endpoint_id)} · last seen {ago(device.last_seen_at)}"
                                        if !device.enabled { " · disabled" }
                                    }
                                }
                                Button {
                                    class: "kanto-button bg-transparent text-kanto-danger hover:enabled:bg-kanto-hover",
                                    onclick: {
                                        let id = device.id.clone();
                                        move |_| {
                                            revoke_target.set(Some(id.clone()));
                                            reload += 1;
                                        }
                                    },
                                    "Revoke"
                                }
                            }
                        }
                    }
                },
            }
        }
    }
}

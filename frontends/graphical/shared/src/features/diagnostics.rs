//! Bounded, redacted runtime diagnostic bundle through existing typed ingress.
use crate::primitives::controls::Button;
use crate::{
    features::storage::maintenance::RequestStamp, models::AppState, platform::clipboard::Clipboard,
};
use dioxus::prelude::*;
use kanto_contracts::data_maintenance::DiagnosticsView;

async fn observe(
    stamp: &RequestStamp,
    generation: Signal<u64>,
) -> Result<DiagnosticsView, kanto_client::connection::ClientError> {
    let owner = super::settings_services::RequestOwner::runtime(stamp.source.clone());
    owner
        .revalidate()
        .await
        .map_err(|_| kanto_client::connection::ClientError::StaleContext)?;
    if !stamp.current(generation()) {
        return Err(kanto_client::connection::ClientError::StaleContext);
    }
    let result = owner.endpoint()?.diagnostics_bundle().await;
    owner
        .revalidate()
        .await
        .map_err(|_| kanto_client::connection::ClientError::StaleContext)?;
    if !owner.current() || !stamp.current(generation()) {
        return Err(kanto_client::connection::ClientError::StaleContext);
    }
    result
}
#[cfg(all(
    test,
    target_os = "linux",
    not(target_arch = "wasm32"),
    any(
        feature = "server",
        not(any(
            feature = "desktop-client",
            feature = "webview",
            feature = "device-store"
        ))
    )
))]
mod paired_tests;

#[component]
pub(crate) fn DiagnosticsSettingsPanel(
    app: Signal<AppState>,
    #[props(default = true)] active: bool,
    #[props(default = true)] compact: bool,
) -> Element {
    let mut details_open = use_signal(|| false);
    let mut bundle = use_signal(|| None::<DiagnosticsView>);
    let mut source = use_signal(|| None::<RequestStamp>);
    let mut generation = use_signal(|| 0u64);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let clipboard = try_consume_context::<Clipboard>().unwrap_or_default();
    let _context = app.read().runtime.selection_epoch.clone();
    let current = source
        .read()
        .as_ref()
        .is_some_and(|s| s.current(generation()));
    let refresh = move |_| {
        if !active || busy() {
            return;
        }
        generation += 1;
        let stamp = RequestStamp::capture(app, generation());
        busy.set(true);
        spawn(async move {
            let response = observe(&stamp, generation).await;
            if matches!(
                response,
                Err(kanto_client::connection::ClientError::StaleContext
                    | kanto_client::connection::ClientError::Unauthorized)
            ) || !stamp.current(generation())
            {
                return;
            }
            match response {
                Ok(value) => {
                    bundle.set(Some(value));
                    source.set(Some(stamp));
                    error.set(None);
                }
                Err(_) => error.set(Some("Couldn't load diagnostics.".into())),
            }
            busy.set(false);
        });
    };
    let copying = clipboard.clone();
    let copy = move |_| {
        if !active {
            return;
        }
        let Some(stamp) = source.peek().clone().filter(|s| s.current(generation())) else {
            return;
        };
        let Some(value) = bundle() else {
            return;
        };
        let owner = super::settings_services::RequestOwner::runtime(stamp.source.clone());
        let clipboard = copying.clone();
        spawn(async move {
            if owner.revalidate().await.is_err() || !owner.current() || !stamp.current(generation())
            {
                return;
            }
            let Ok(text) = serde_json::to_string_pretty(&value) else {
                error.set(Some("Couldn't create the diagnostics report.".into()));
                return;
            };
            let result = clipboard.write(text).await;
            if owner.revalidate().await.is_err() || !owner.current() || !stamp.current(generation())
            {
                return;
            }
            if result.is_err() {
                error.set(Some("Couldn't copy diagnostics.".into()));
            }
        });
    };
    if !compact {
        return rsx! { DesktopDiagnostics { app, active, bundle, source, generation, busy, error } };
    }
    let report = rsx! {
            if current {
                if let Some(value)=bundle(){
                    p {class:"mt-3 text-xs text-kanto-muted","Version {value.runtime_version} · checked {value.observed_at}"}
                    dl {class:"mt-3 text-sm",for check in value.checks {dt {class:"mt-3 font-medium","{check.name} · {check.state}"} dd {class:"text-xs text-kanto-muted","{check.explanation}"}}}
                    h2 {class:"mt-5 font-semibold","Safe maintenance events"}
                    table {class:"mt-2 w-full text-left text-xs",
                        caption {class:"text-kanto-muted","Your last 100 events. Messages, request bodies and URLs are left out."}
                        thead {tr {th {"Time"} th {"Operation"} th {"Observed outcome"}}}
                        tbody {for event in value.events {tr {td {"{event.at}"} td {"{event.operation}"} td {"{event.outcome}"}}}}
                    }
                    ul {class:"mt-3 text-xs text-kanto-muted",for item in value.exclusions {li {"{item}"}}}
                    p {class:"mt-3 text-xs text-kanto-warning","{value.protected_backup_support}"}
                    Button {class:"kanto-button mt-3",disabled:!active,onclick:copy,"Copy redacted diagnostic JSON"}
                }
            } else {p {class:"mt-3 text-xs text-kanto-muted","No diagnostics yet."}}
            details {class:"mt-5 text-xs text-kanto-muted",summary {"Unavailable diagnostics"}
                p {"Provider checks, logs and file export aren't available here yet."}
            }
    };
    rsx! {
        section {class:"settings-diagnostics",aria_label:"Diagnostics",
            if compact {
                h1 {"Diagnostics"}
                p {class:"mt-2 text-xs text-kanto-muted","Selected machine · admins only"}
                Button {class:"kanto-button mt-3",disabled:!active||busy(),onclick:refresh,"Refresh safe diagnostics"}
            } else {
                div {class:"settings-section-head",
                    h2 {"Diagnostics"}
                    div {class:"flex items-center gap-2",
                        Button {class:"kanto-button",disabled:!active,onclick:move |_|details_open.set(true),"Details"}
                        Button {class:"kanto-button",disabled:!active||busy(),onclick:refresh,if busy(){"Checking…"}else{"Run check"}}
                    }
                }
                div {class:"settings-card settings-diagnostics-summary",role:"status",
                    if busy() {"Checking the server…"}
                    else if current {if let Some(value)=bundle(){"Version {value.runtime_version} · checked {value.observed_at}"}}
                    else {"Run a check to see the server's health"}
                }
            }
            if let Some(message)=error(){p {role:"alert",class:"mt-3 text-xs text-kanto-danger","{message}"}}
            if compact {{report}} else {
                crate::features::settings_controls::SettingsModal {
                    title:"Diagnostics",open:active && details_open(),on_close:move |_|details_open.set(false),
                    p {class:"settings-release-help","Selected machine · admins only. Reports leave out messages, request bodies and URLs."}
                    {report}
                }
            }
        }
    }
}

/// Checks that are fine or only informative; anything else is shown.
fn trouble(state: &str) -> bool {
    !matches!(
        state,
        "available" | "present" | "not observed" | "not tested" | "unavailable"
    )
}

/// The wide layout: one button reads the machine and copies the report. Only
/// checks that need attention are listed.
#[component]
fn DesktopDiagnostics(
    app: Signal<AppState>,
    active: bool,
    bundle: Signal<Option<DiagnosticsView>>,
    source: Signal<Option<RequestStamp>>,
    generation: Signal<u64>,
    busy: Signal<bool>,
    error: Signal<Option<String>>,
) -> Element {
    let clipboard = try_consume_context::<Clipboard>().unwrap_or_default();
    let mut copied = use_signal(|| false);
    let mut generation = generation;
    let mut busy = busy;
    let mut error = error;
    let mut bundle = bundle;
    let mut source = source;
    let current = source
        .read()
        .as_ref()
        .is_some_and(|s| s.current(generation()));
    let copy = move |_| {
        if !active || busy() {
            return;
        }
        generation += 1;
        let stamp = RequestStamp::capture(app, generation());
        busy.set(true);
        copied.set(false);
        error.set(None);
        let clipboard = clipboard.clone();
        spawn(async move {
            let response = observe(&stamp, generation).await;
            if stamp.generation == generation() {
                busy.set(false);
            }
            if !stamp.current(generation()) {
                return;
            }
            let value = match response {
                Ok(value) => value,
                Err(_) => {
                    error.set(Some("Couldn't read the machine.".into()));
                    return;
                }
            };
            bundle.set(Some(value.clone()));
            source.set(Some(stamp));
            let Ok(text) = serde_json::to_string_pretty(&value) else {
                error.set(Some("Couldn't create the diagnostics report.".into()));
                return;
            };
            match clipboard.write(text).await {
                Ok(_) => copied.set(true),
                Err(_) => error.set(Some("Couldn't copy diagnostics.".into())),
            }
        });
    };
    let problems: Vec<_> = bundle()
        .filter(|_| current)
        .map(|value| {
            value
                .checks
                .into_iter()
                .filter(|c| trouble(&c.state))
                .collect()
        })
        .unwrap_or_default();
    use crate::features::settings::kit::{SkCard, SkIcon, SkRow, SkSection};
    rsx! {
        SkSection { title: "Diagnostics",
            actions: rsx! {
                Button { r#type: "button", class: "sk-btn", disabled: !active || busy(), onclick: copy,
                    SkIcon { name: if copied() { "check" } else { "copy" }, size: 14 }
                    if copied() { "Copied" } else if busy() { "Checking…" } else { "Copy diagnostics" }
                }
            },
            if let Some(message) = error() { p { role: "alert", class: "sk-alert", "{message}" } }
            if !problems.is_empty() {
                SkCard {
                    for check in problems {
                        SkRow { key: "{check.name}", title: check.name.clone(), meta: check.explanation.clone(),
                            end: rsx! { span { class: "sk-chip bad", "{check.state}" } } }
                    }
                }
            }
        }
    }
}

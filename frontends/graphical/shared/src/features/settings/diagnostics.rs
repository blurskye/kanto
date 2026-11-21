//! Metadata-only connection inspection. Export is a closed safe projection.
use super::panels::SettingsFact;
use crate::{
    features::{
        draft::Edit,
        run_view::{self, Source},
    },
    models::{AppPlatform, AppState},
    primitives::controls::{Button, Div},
};
use dioxus::prelude::*;
use kanto_client::{identity::IdentityConnection, machines::MachinesConnection};

#[derive(Clone)]
pub(super) struct Inspection {
    source: Source,
    authenticated: Option<bool>,
    identity_matches: Option<bool>,
    protocol: Option<u16>,
    measured_at: i64,
    renderer: &'static str,
}
impl Inspection {
    pub(super) fn export(&self) -> String {
        fn fact(value: Option<bool>) -> &'static str {
            match value {
                Some(true) => "yes",
                Some(false) => "no",
                None => "unavailable",
            }
        }
        format!("Kanto connection diagnostics\nFrontend package: {}\nArchitecture: Rust / {}\nMeasured at (Unix seconds): {}\nAuthenticated: {}\nSession match: {}\nMachine protocol version: {}\nDaemon release/build: unavailable\nProvider health/quota: not probed\nOS media/notification permission: not probed\nNo inference, connector request, reset redemption or update was requested.\nNo logs, prompts, headers, tokens, secret values, paths, device roster or session identifiers are included.\n",
            env!("CARGO_PKG_VERSION"), self.renderer, self.measured_at, fact(self.authenticated), fact(self.identity_matches), self.protocol.map_or_else(|| "unavailable".into(), |value| value.to_string()))
    }
}
pub(super) async fn observe(
    source: Source,
    renderer: &'static str,
) -> Result<Inspection, kanto_client::connection::ClientError> {
    source.revalidate_runtime().await?;
    let endpoint = source.connection.endpoint.as_ref().map_err(Clone::clone)?;
    let auth = endpoint.auth_status().await;
    source.revalidate_runtime().await?;
    let auth = auth?;
    // Public labels describe ONLY the original captured verified owner. Today's
    // cookie/profile/epoch cannot turn a late response into current authority.
    if !source
        .identity()
        .is_some_and(|identity| identity.matches_status(&auth))
    {
        return Err(kanto_client::connection::ClientError::StaleContext);
    }
    source.revalidate_runtime().await?;
    let machine = endpoint.machine_connection_info().await;
    source.revalidate_runtime().await?;
    Ok(Inspection {
        source,
        authenticated: Some(auth.authenticated),
        identity_matches: Some(true),
        protocol: machine.ok().map(|m| m.protocol_version),
        measured_at: crate::platform::clock::now_seconds(),
        renderer,
    })
}

fn inspect(
    app: Signal<AppState>,
    mut report: Signal<Option<Inspection>>,
    mut busy: Signal<bool>,
    mut error: Signal<Option<&'static str>>,
    mut generation: Signal<Edit>,
) {
    if *busy.peek() {
        return;
    }
    let source = run_view::capture(app);
    let platform = try_consume_context::<AppPlatform>().unwrap_or(AppPlatform::Web);
    let renderer = if platform == AppPlatform::Web {
        "browser"
    } else {
        "system WebView"
    };
    let ticket = Edit::default();
    generation.set(ticket.clone());
    busy.set(true);
    error.set(None);
    source.clone().spawn(async move {
        let result = observe(source.clone(), renderer).await;
        if !generation.try_peek().is_ok_and(|g| *g == ticket) {
            return;
        }
        if let Ok(mut flag) = busy.try_write() {
            *flag = false;
        }
        if !source.runtime_current() {
            if let Ok(mut message) = error.try_write() {
                *message = Some("Something changed while checking. Try again.");
            }
            return;
        }
        match result {
            Ok(observation) => report.set(Some(observation)),
            Err(_) => {
                report.set(None);
                error.set(Some("Couldn't check the connection."));
            }
        }
    });
}

#[component]
pub(super) fn DiagnosticsPanel(app: Signal<AppState>, active: bool) -> Element {
    let report = use_signal(|| None::<Inspection>);
    let busy = use_signal(|| false);
    let error = use_signal(|| None::<&'static str>);
    let generation = use_signal(Edit::default);
    let mut details = use_signal(|| false);
    let current = report().filter(|report| report.source.runtime_current());
    rsx! {
        section { class: "settings-release-section", aria_label: "Diagnostics",
        Div { class: "mb-2 flex items-center justify-between gap-2",
            h2 { class: "text-xs font-medium text-kanto-muted", "Diagnostics" }
            Div { class: "flex items-center gap-2",
                Button { class: "kanto-button", disabled: !active, onclick: move |_| details.set(true), "Details" }
                Button { class: "kanto-button", disabled: !active || busy(), onclick: move |_| if active { inspect(app, report, busy, error, generation); }, if busy() { "Checking…" } else { "Run check" } }
            }
        }
        if current.is_none() && error().is_none() {
            Div { class: "rounded-xl border border-kanto-border bg-kanto-panel p-8 text-center text-xs text-kanto-muted", "Run a check to see the server's health" }
        }
        if let Some(error) = error() { p { class: "settings-release-error", role: "alert", "{error}" } }
        if let Some(current) = current {
            if current.authenticated != Some(true) {
                p { role: "alert", class: "settings-release-error", if current.authenticated == Some(false) { "Not signed in." } else { "Sign-in details are unavailable." } }
            }
            Div { class: "rounded-xl border border-kanto-border bg-kanto-panel px-3",
                SettingsFact { label: "Machine protocol version", value: current.protocol.map_or_else(|| "Unavailable".into(), |v| v.to_string()) }
                SettingsFact { label: "Last updated", value: format!("{} Unix seconds", current.measured_at) }
            }
        }
        if active && details() {
            crate::features::dialogs::SettingsDialog { title: "Diagnostics", on_close: move |_| details.set(false),
                p { class: "text-xs text-kanto-muted", "Checks the connection and machine protocol. No inference or connector request is sent." }
                if let Some(current) = report().filter(|r| r.source.runtime_current()) {
                    pre { class: "whitespace-pre-wrap break-words text-xs", "{current.export()}" }
                    crate::components::shared::copy_button::CopyButton { content: current.export(), label: "Copy diagnostics", copied_label: "Copied" }
                } else { p { class: "text-xs text-kanto-muted", "Run a check to see the server's health" } }
            }
        }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn safe_export_has_unknown_not_zero_and_no_identity_or_context_payload() {
        fn scene() -> Element {
            let mut app = use_signal(AppState::default);
            use_hook(move || {
                app.write().chat.input = "private prompt 🔒\r\n".into();
                app.write().auth.username = Some("private name".into());
                app.write().machine_name = "private machine".into();
                let report = Inspection {
                    source: run_view::capture(app),
                    authenticated: None,
                    identity_matches: None,
                    protocol: None,
                    measured_at: 5,
                    renderer: "owner fixture (not native validation)",
                };
                let exported = report.export();
                assert!(
                    exported.contains("Authenticated: unavailable")
                        && exported.contains("Machine protocol version: unavailable")
                );
                assert!(
                    !exported.contains("private prompt")
                        && !exported.contains("private name")
                        && !exported.contains("private machine")
                );
                assert!(!exported.contains("session_id") && !exported.contains("Bearer"));
            });
            rsx! {}
        }
        let mut dom = VirtualDom::new(scene);
        dom.rebuild_in_place();
    }
    #[test]
    fn observed_report_rejects_a_b_a_selection_epochs() {
        fn scene() -> Element {
            let relay = crate::features::authority_retirement::provide();
            crate::features::authority_retirement::provide_root_authority(&relay.capture());
            let mut app = use_signal(|| {
                let mut state = AppState::default();
                state.auth.binding = Some(kanto_contracts::identity::SessionBinding {
                    runtime_id: "a".repeat(32),
                    principal_id: "owner".into(),
                    session_id: "1".repeat(64),
                });
                state
            });
            use_hook(move || {
                let source = run_view::capture(app);
                assert!(
                    source.runtime_current(),
                    "positive current root precedes A-B-A assertion"
                );
                let a = app.peek().runtime.provider.clone();
                app.write().runtime.provider = "B".into();
                app.write().runtime.selection_epoch = Edit::default();
                app.write().runtime.provider = a;
                app.write().runtime.selection_epoch = Edit::default();
                assert!(
                    !source.runtime_current(),
                    "returning to the same labels cannot adopt an older response"
                );
            });
            rsx! {}
        }
        let mut dom = VirtualDom::new(scene);
        dom.rebuild_in_place();
    }
}

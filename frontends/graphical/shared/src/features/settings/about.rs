//! Actual supplied installed provenance; updates use the installation owner.
use super::panels::SettingsFact;
use crate::{
    features::update_metadata::Updates,
    models::{AppPlatform, AppState},
    primitives::controls::{Button, Div, Input, Section, Summary},
};
use dioxus::prelude::*;
use kanto_contracts::update_metadata::*;

mod desktop;

#[component]
pub(super) fn AboutUpdatesPanel(
    app: Signal<AppState>,
    active: bool,
    #[props(default = true)] compact: bool,
) -> Element {
    if !compact {
        return rsx! { desktop::DesktopAbout { app, active } };
    }
    let platform = try_consume_context::<AppPlatform>().unwrap_or(AppPlatform::Web);
    let renderer = if platform == AppPlatform::Web {
        "Rust / Dioxus 0.7.10 / browser"
    } else {
        "Rust / Dioxus 0.7.10 / system WebView"
    };
    let owner = try_consume_context::<Updates>();
    let mut licences_open = use_signal(|| false);
    let mut build_open = use_signal(|| false);
    rsx! {
        Div { class: "grid gap-7 [&>.settings-release-section]:m-0",
        if let Some(owner) = owner {
            InstallationUpdates { app, owner, active, compact }
            if let Some(error) = (owner.frontend_error)() { p { role: "alert", class: "settings-release-error", "{error}" } }
        }
        Section { class: "grid gap-2", aria_label: "This app",
            h2 { class: "flex min-h-7 items-center text-[13px] font-medium text-kanto-muted", "This app" }
            Button { class: "kanto-setting-row w-full rounded-xl border border-kanto-border bg-kanto-panel px-3 text-left", aria_label: "Version and build details", onclick: move |_| build_open.set(true),
                span { "Version" } small { class: "text-xs text-kanto-muted", {env!("CARGO_PKG_VERSION")} }
            }
            if active && build_open() {
            crate::features::dialogs::SettingsDialog { title: "Build details", desktop: !compact, on_close: move |_| build_open.set(false),
                SettingsFact { label: "Built with", value: renderer }
                if let Some(owner) = owner { if let Some(build) = (owner.frontend)() { InstalledBuildFacts { label: "Installed frontend", installed: build } } }
            }}
        }
        super::diagnostics::DiagnosticsPanel { app, active }
        Button { class: "kanto-setting-row w-full rounded-xl border border-kanto-border bg-kanto-panel px-3 text-left", onclick: move |_| licences_open.set(true),
            span { class: "flex items-center gap-3", span { class: "grid size-7 place-items-center rounded-md bg-kanto-raised", crate::features::settings_controls::SettingsMenuIcon { name: "file-code" } }
            span { span { class: "block text-[13px] font-medium", "Licenses" } small { class: "text-xs text-kanto-muted", "Open-source software in Kanto" } } }
            span { aria_hidden: "true", "›" }
        }
        if active && licences_open() {
        crate::features::dialogs::SettingsDialog { title: "Licences", desktop: !compact, large: !compact, on_close: move |_| licences_open.set(false),
            if let Some(owner) = owner { if owner.current() {
                if let Some(licences) = (owner.licences)() { PackagedLicences { licences } }
                if let Some(error) = (owner.licence_error)() { p { role: "status", class: "settings-release-help", "{error}" } }
            } }
            p { class: "settings-release-help", "These bundled notices are not a full list of third-party licences." }
            for (name, text) in [("Feather icons", include_str!("../../../../../../licenses/feather.txt")), ("QuickJS", include_str!("../../../../../../licenses/quickjs.txt")), ("Bubblewrap", include_str!("../../../../../../licenses/bubblewrap.txt"))] {
                details { key: "{name}", class: "settings-release-licence", Summary { "{name}" } pre { "{text}" }
                    crate::components::shared::copy_button::CopyButton { content: text.to_owned(), label: "Copy licence notice", copied_label: "Licence notice copied" }
                }
            }
        }
        }
        }
    }
}
#[component]
fn PackagedLicences(licences: InstalledLicences) -> Element {
    rsx! { Section { class: "settings-release-section", aria_label: "Background service licences",
        h2 { "Background service licences" }
        SettingsFact { label: "Artifact", value: licences.build_id }
        p { class: "settings-release-help", if licences.complete { "This is the complete licence list for the installed build." } else { "The licence list for the installed build may be incomplete." } }
        for notice in licences.notices {
            details { class: "settings-release-licence", Summary { "{notice.package} {notice.version} · {notice.expression}" }
                pre { "{notice.notice}" }
                crate::components::shared::copy_button::CopyButton { content: notice.notice, label: "Copy installed licence notice", copied_label: "Licence notice copied" }
            }
        }
    } }
}
#[component]
fn InstalledBuildFacts(label: &'static str, installed: InstalledBuild) -> Element {
    rsx! { Section { class: "settings-release-section", aria_label: label,
        Div { class: "rounded-xl border border-kanto-border bg-kanto-panel px-3", SettingsFact { label, value: format!("Version {}", installed.version) } }
        details { class: "settings-release-more", summary { "Installation details" }
            SettingsFact { label: "Artifact build", value: installed.build_id }
            SettingsFact { label: "Source revision", value: installed.source_revision }
            SettingsFact { label: "Target", value: installed.target }
            if let Some(installed_at) = installed.installed_at { SettingsFact { label: "Installed at", value: installed_at } }
        }
    } }
}
#[component]
fn InstallationUpdates(
    app: Signal<AppState>,
    owner: Updates,
    active: bool,
    compact: bool,
) -> Element {
    let current = owner.current();
    let metadata = if current { (owner.metadata)() } else { None };
    let check = if current { (owner.check)() } else { None };
    let preview = if current { (owner.preview)() } else { None };
    let outcome = if current { (owner.outcome)() } else { None };
    let pending = (owner.pending)() || owner.intent_in_flight();
    let mut reviewed = use_signal(|| None::<String>);
    let mut installation_open = use_signal(|| false);
    let ready_apply = preview
        .as_ref()
        .is_some_and(|p| p.can_apply && reviewed().as_deref() == Some(p.preview_id.as_str()));
    let retained = owner.has_current_intent(app);
    let version = metadata
        .as_ref()
        .map(|m| format!("Version {}", m.daemon.version));
    let can_check = metadata
        .as_ref()
        .is_some_and(|m| matches!(m.update_support, UpdateSupport::InstallationOwner { .. }));
    use_effect(move || {
        if active
            && (owner.metadata)().is_none()
            && !(owner.pending)()
            && (owner.error)().is_none()
            && (owner.ready)()
        {
            owner.load(app);
        }
    });
    use_effect(move || {
        if active
            && owner.current()
            && (owner.metadata)().is_some_and(|m| {
                matches!(m.update_support, UpdateSupport::InstallationOwner { .. })
            })
            && (owner.check)().is_none()
            && !(owner.pending)()
            && (owner.error)().is_none()
            && (owner.ready)()
        {
            owner.check_now(app);
        }
    });
    let apply_allowed = ready_apply && !pending && !retained && (owner.ready)();
    rsx! {
        Section { class: "grid gap-2", aria_label: "Update server",
            h2 { class: "flex min-h-7 items-center text-[13px] font-medium text-kanto-muted", "Update server" }
            Div { class: "settings-tool-row flex items-center gap-3 rounded-xl border border-kanto-border bg-kanto-panel",
                span { class: "grid size-7 place-items-center rounded-md bg-kanto-raised", crate::features::settings_controls::SettingsMenuIcon { name: "download" } }
                Button { class: "flex-1 bg-transparent text-left", aria_label: "Kanto server installation details", onclick: move |_| installation_open.set(true),
                    span { class: "block text-[13px] font-medium", "Kanto server" } if let Some(version) = version { small { class: "block text-xs text-kanto-muted", "{version}" } }
                }
                Button { class: "kanto-button", disabled: pending, onclick: move |_| if can_check { owner.check_now(app) } else { owner.load(app) }, if pending { "Checking…" } else if can_check { "Check for updates" } else { "Refresh" } }
            }
            if let Some(metadata) = metadata {
                if active && installation_open() {
                    crate::features::dialogs::SettingsDialog { title: "Installation details", desktop: !compact, on_close: move |_| installation_open.set(false),
                        InstalledBuildFacts { label: "Background service", installed: metadata.daemon }
                        match metadata.update_support.clone() {
                            UpdateSupport::Manual { reason } => rsx! { p { class: "settings-release-help", "{reason}" } },
                            UpdateSupport::InstallationOwner { policy } => rsx! { SettingsFact { label: "Update policy", value: policy } },
                        }
                    }
                }
                if let UpdateSupport::Manual { reason } = metadata.update_support { p { class: "settings-release-help", "{reason}" } }
            }
            if let Some(check) = check {
                match check {
                    UpdateCheck::Current { .. } => rsx! {},
                    UpdateCheck::Available { checked_at, candidate, .. } => rsx! {
                        SettingsFact { label: "Checked at", value: checked_at }
                        InstalledBuildFacts { label: "Available artifact", installed: candidate }
                        Button { class: "settings-release-action", disabled: pending || retained, onclick: move |_| owner.preview_now(app), "Review update" }
                    },
                    UpdateCheck::Unavailable { reason } => rsx! { p { class: "settings-release-help", "{reason}" } },
                }
            }
            if let Some(preview) = preview {
                p { class: "settings-release-help", "{preview.impact.explanation}" }
                SettingsFact { label: "Frontend reconnect", value: if preview.impact.frontend_reconnect { "Required" } else { "Not required by this preview" } }
                SettingsFact { label: "Background service restart", value: if preview.impact.daemon_restart { "Required" } else { "Not required by this preview" } }
                p { class: "settings-release-help", "Finish drafts, uploads, terminals and running work before updating." }
                if let Some(reason) = preview.blocked_reason { p { role: "status", class: "settings-release-help", "{reason}" } }
                label { class: "settings-release-switch-row", span { "I understand Kanto will restart" }
                    Input { r#type: "checkbox", aria_label: "I understand Kanto will restart", checked: reviewed().as_deref() == Some(preview.preview_id.as_str()), disabled: pending || !preview.can_apply || retained,
                        onchange: move |e: FormEvent| reviewed.set(if e.checked() { Some(preview.preview_id.clone()) } else { None }) }
                }
                Button { class: "settings-release-action", disabled: !apply_allowed, onclick: move |_| owner.apply(app), "Install update" }
            }
            if retained {
                p { class: "settings-release-help", "An earlier update wasn't confirmed. Check its status." }
                Button { class: "settings-release-action", disabled: pending, onclick: move |_| owner.reconcile(app), "Reload update status" }
            }
            if let Some(outcome) = outcome {
                p { role: "status", class: "settings-release-help",
                    match outcome {
                        UpdateOutcome::Accepted { .. } => "Updating…".to_owned(),
                        UpdateOutcome::Applied { installed, .. } => format!("Updated to build {}.", installed.build_id),
                        UpdateOutcome::Blocked { reason, .. } => reason,
                        UpdateOutcome::Unknown { .. } => "Couldn't confirm the update. Check its status.".to_owned(),
                    }
                }
            }
            if pending { p { role: "status", class: "settings-release-help", "Waiting for the installer…" } }
            if let Some(error) = (owner.error)() {
                p { role: "alert", class: "settings-release-error", "{error}" }
                if !(owner.ready)() { Button { class: "settings-release-action", disabled: pending, onclick: move |_| owner.read_retained_intent(app), "Check pending update" } }
            }
        }
    }
}

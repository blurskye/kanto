//! Device preferences and actual native permission/delivery owner.
mod phone;
use super::general::DeviceSaveFeedback;
use crate::{
    features::{
        device_preferences::{Change, DeviceExperience, DeviceSetting},
        notifications::Notifications,
    },
    models::AppState,
    platform::notifications::Permission,
    primitives::controls::{Button, Input, Section},
};
use dioxus::prelude::*;
use kanto_contracts::device_preferences::{NotificationKind, QuietHours};

// This requests the EXISTING reader's fresh committed baseline; it neither
// fetches a second feed nor recovers application/root/native device authority.
pub(super) async fn request_baseline(
    source: &crate::features::run_view::Source,
    owner: &Notifications,
    device: DeviceExperience,
    revision: u64,
) -> Result<(), kanto_client::connection::ClientError> {
    use kanto_client::connection::ClientError;
    if !*owner.ready.peek()
        || !*device.ready.peek()
        || *device.saving.peek()
        || device.value.peek().revision != revision
    {
        return Err(ClientError::InvalidRequest);
    }
    source.revalidate_runtime().await?;
    if !*owner.ready.peek()
        || !*device.ready.peek()
        || *device.saving.peek()
        || device.value.peek().revision != revision
    {
        return Err(ClientError::StaleContext);
    }
    if owner.retired() {
        owner.verified_baseline(source);
    } else {
        owner.resubscribe();
    }
    Ok(())
}

/// Asks the existing reader for a fresh baseline after the feed went stale.
fn reconnect(
    app: Signal<AppState>,
    owner: Notifications,
    device: DeviceExperience,
    mut pending: Signal<bool>,
    mut failed: Signal<bool>,
) {
    if *pending.peek() || !*owner.ready.peek() || !*device.ready.peek() || *device.saving.peek() {
        return;
    }
    let source = crate::features::run_view::capture(app);
    if !source.runtime_current() || source.identity().is_none() {
        return;
    }
    pending.set(true);
    failed.set(false);
    let revision = device.value.peek().revision;
    source.clone().spawn(async move {
        let result = request_baseline(&source, &owner, device, revision).await;
        if let Ok(mut pending) = pending.try_write() {
            *pending = false;
        }
        if source.runtime_current() && result.is_err() {
            if let Ok(mut failed) = failed.try_write() {
                *failed = true;
            }
        }
    });
}

fn set_kind(
    next: &mut kanto_contracts::device_preferences::NotificationPreferences,
    kind: NotificationKind,
    enabled: bool,
) {
    match kind {
        NotificationKind::Completion => next.completion = enabled,
        NotificationKind::BotAsk => next.bot_ask = enabled,
        NotificationKind::Question => next.question = enabled,
        NotificationKind::Failure => next.failure = enabled,
        NotificationKind::Schedule => next.schedule = enabled,
        NotificationKind::LowQuota | NotificationKind::ExhaustedQuota => next.quota = enabled,
        NotificationKind::ResetExpiry => next.reset_expiry = enabled,
    }
}

#[component]
fn NotificationActionError(failed: bool, message: &'static str) -> Element {
    rsx! {
        if failed {
            p { role: "alert", class: "sk-alert", "{message}" }
        }
    }
}

#[component]
fn PermissionControl(#[props(default)] compact: bool) -> Element {
    let owner = use_context::<Notifications>();
    use super::kit::SkRow;
    let permission = owner.permission();
    let mut failed = use_signal(|| false);
    let observed = owner.permission;
    use_effect(move || {
        if observed().deliverable() {
            failed.set(false);
        }
    });
    let requestable = permission.requestable();
    if !requestable && !matches!(permission, Permission::AndroidDenied { requestable: false }) {
        return rsx! {};
    }
    let action = rsx! {
        Button {
            r#type: "button",
            class: if requestable { "sk-btn primary" } else { "sk-btn" },
            disabled: (owner.permission_pending)(),
            onclick: move |_| if requestable { owner.refresh_permission(Some(failed)) }
                else { owner.open_permission_settings(failed) },
            if requestable { "Allow" } else { "Open settings" }
        }
    };
    rsx! {
        div { class: if compact { "sk-card sk-notification-action phone-settings-card" } else { "sk-card sk-notification-action" },
            SkRow { title: if requestable { "Allow notifications" } else { "Notifications are blocked" }, icon: "bell", end: action }
            NotificationActionError { failed: failed(), message: "Couldn't change notifications. Try again." }
        }
    }
}

#[component]
fn ReconnectControl(#[props(default)] compact: bool) -> Element {
    use super::kit::SkRow;
    let owner = use_context::<Notifications>();
    let device = use_context::<DeviceExperience>();
    let app = use_context::<Signal<AppState>>();
    let pending = use_signal(|| false);
    let failed = use_signal(|| false);
    let busy = pending() || !(owner.ready)() || !(device.ready)() || (device.saving)();

    rsx! {
        div { class: if compact { "sk-card sk-notification-action phone-settings-card" } else { "sk-card sk-notification-action" },
            SkRow { title: "Notifications are disconnected", icon: "error",
                end: rsx! {
                    Button { r#type: "button", class: "sk-btn", disabled: busy,
                        onclick: move |_| reconnect(app, owner.clone(), device, pending, failed),
                        "Reconnect" }
                }
            }
            NotificationActionError { failed: failed(), message: "Couldn't reconnect. Try again." }
        }
    }
}

/// App › Notifications on the wide layout: what to hear about, then quiet hours.
#[component]
fn DesktopNotificationsPanel() -> Element {
    let device = use_context::<DeviceExperience>();
    let owner = use_context::<Notifications>();
    let app = use_context::<Signal<AppState>>();
    use super::kit::{SkCard, SkPage, SkRow, SkSection, SkSwitch};
    use crate::components::shared::dropdown::{Dropdown, DropdownOption};
    const KINDS: [(NotificationKind, &str); 7] = [
        (NotificationKind::Completion, "Run finished"),
        (NotificationKind::BotAsk, "A bot needs your OK"),
        (NotificationKind::Question, "Agent has a question"),
        (NotificationKind::Failure, "Run failed"),
        (NotificationKind::LowQuota, "Quota low"),
        (NotificationKind::Schedule, "Scheduled results"),
        (NotificationKind::ResetExpiry, "Expiring reset benefits"),
    ];
    let prefs = device.value().notifications;
    let permission = owner.permission();
    let busy = !(device.ready)() || (device.saving)();
    let source = crate::features::run_view::capture(app);
    let mut quiet_error = use_signal(|| None::<&'static str>);
    let save =
        move |edit: &dyn Fn(&mut kanto_contracts::device_preferences::NotificationPreferences)| {
            let mut next = device.value.peek().notifications;
            edit(&mut next);
            device.change(
                app,
                device.value.peek().revision,
                Change::Notifications(next),
            );
        };
    let mut set_quiet = move |start: Option<u16>, end: Option<u16>| {
        let Some(mut hours) = device.value.peek().notifications.quiet_hours else {
            return;
        };
        hours.start_minute = start.unwrap_or(hours.start_minute);
        hours.end_minute = end.unwrap_or(hours.end_minute);
        if !hours.valid() {
            quiet_error.set(Some("Start and end can't be the same."));
            return;
        }
        quiet_error.set(None);
        save(&|next| next.quiet_hours = Some(hours));
    };
    let times = move |minute: u16| {
        let mut minutes: Vec<u16> = (0..1440).step_by(30).collect();
        if !minutes.contains(&minute) {
            minutes.push(minute);
            minutes.sort_unstable();
        }
        minutes
            .into_iter()
            .map(|m| DropdownOption {
                value: time_string(m),
                label: time_string(m),
            })
            .collect::<Vec<_>>()
    };
    let feed_current = owner.feed_current();
    rsx! {
        SkPage { label: "Notifications",
            PermissionControl {}
            if !feed_current && owner.retired() && source.runtime_current() {
                ReconnectControl {}
            }
            SkSection { title: "Notify me about",
                SkCard {
                    for (kind, label) in KINDS {
                        SkRow { key: "{label}", title: label,
                            end: rsx! { SkSwitch { label, value: prefs.enabled(kind), disabled: busy,
                                on_change: move |enabled: bool| save(&|next| set_kind(next, kind, enabled)) } }
                        }
                        DeviceSaveFeedback { app, device, setting: DeviceSetting::Notification(kind) }
                    }
                    SkRow { title: "Sound when a chat ends",
                        end: rsx! { SkSwitch { label: "Sound when a chat ends", value: prefs.sound, disabled: busy || !permission.sound_supported(),
                            on_change: move |enabled: bool| save(&|next| set_sound(next, enabled)) } }
                    }
                    DeviceSaveFeedback { app, device, setting: DeviceSetting::Sound }
                }
            }
            SkSection { title: "Quiet hours",
                SkCard {
                    SkRow { title: "Mute on a schedule",
                        end: rsx! { SkSwitch { label: "Quiet hours", value: prefs.quiet_hours.is_some(), disabled: busy,
                            on_change: move |on: bool| { quiet_error.set(None); save(&|next| next.quiet_hours = on.then_some(QuietHours { start_minute: 1320, end_minute: 420 })) } } }
                    }
                    DeviceSaveFeedback { app, device, setting: DeviceSetting::QuietSchedule }
                    if let Some(hours) = prefs.quiet_hours {
                        SkRow { title: "From",
                            end: rsx! { div { class: "sk-control-narrow",
                                Dropdown { value: time_string(hours.start_minute), options: times(hours.start_minute), aria_label: "Quiet hours start",
                                    on_change: move |raw: String| if !busy { if let Some(minute) = parse_time(&raw) { set_quiet(Some(minute), None) } } }
                            } }
                        }
                        DeviceSaveFeedback { app, device, setting: DeviceSetting::QuietStart }
                        SkRow { title: "Until",
                            end: rsx! { div { class: "sk-control-narrow",
                                Dropdown { value: time_string(hours.end_minute), options: times(hours.end_minute), aria_label: "Quiet hours end",
                                    on_change: move |raw: String| if !busy { if let Some(minute) = parse_time(&raw) { set_quiet(None, Some(minute)) } } }
                            } }
                        }
                        DeviceSaveFeedback { app, device, setting: DeviceSetting::QuietEnd }
                    }
                }
                if let Some(message) = quiet_error() { p { role: "alert", class: "sk-alert", "{message}" } }
            }

        }
    }
}

#[component]
pub(super) fn NotificationsPanel(#[props(default)] compact: bool) -> Element {
    let device = try_consume_context::<DeviceExperience>();
    let owner = try_consume_context::<Notifications>();
    let app = try_consume_context::<Signal<AppState>>();
    let (Some(device), Some(owner), Some(app)) = (device, owner, app) else {
        return rsx! {};
    };
    if !compact {
        return rsx! { DesktopNotificationsPanel {} };
    }
    let prefs = device.value();
    let permission = owner.permission();
    // Saving a preference does not require permission to deliver it on this device.
    // Compact clients retain their existing delivery-aware controls.
    let device_busy = !(device.ready)() || (device.saving)();
    let busy = device_busy
        || (compact && (!(owner.ready)() || !owner.feed_current() || !permission.deliverable()));
    let sound_busy = if cfg!(target_arch = "wasm32") {
        device_busy
    } else {
        busy
    };
    let source = crate::features::run_view::capture(app);
    rsx! {
        PermissionControl { compact: true }
        if !owner.feed_current() && owner.retired() && source.runtime_current() {
            ReconnectControl { compact: true }
        }
        Section { class: "settings-release-section", aria_label: "Notify me about",
            h2 { "Notify me about" }
            div { class: "settings-card",
            for (kind, label) in [(NotificationKind::Completion, "Run finished"), (NotificationKind::BotAsk, "A bot needs your OK"), (NotificationKind::Question, "Agent has a question"), (NotificationKind::Failure, "Run failed"), (NotificationKind::LowQuota, "Quota low")] {
                label { class: "settings-release-switch-row", span { "{label}" }
                    Input { r#type: "checkbox", role: "switch", aria_label: label, checked: prefs.notifications.enabled(kind), disabled: busy,
                        onchange: move |e: FormEvent| {
                            let mut next = device.value.peek().notifications; let enabled = e.checked();
                            match kind { NotificationKind::Completion => next.completion = enabled, NotificationKind::BotAsk => next.bot_ask = enabled, NotificationKind::Question => next.question = enabled, NotificationKind::Failure => next.failure = enabled, NotificationKind::Schedule => next.schedule = enabled, NotificationKind::LowQuota | NotificationKind::ExhaustedQuota => next.quota = enabled, NotificationKind::ResetExpiry => next.reset_expiry = enabled }
                            device.change(app, device.value.peek().revision, Change::Notifications(next));
                        } }
                }
                DeviceSaveFeedback { app, device, setting: DeviceSetting::Notification(kind), compact: true }
            }
            }
        }
        phone::PhoneQuietHoursEditor { app, device, disabled: busy, compact: true }
        p { class: "settings-release-help", "Kanto needs to be running and connected to notify you." }
        details { class: if compact { "phone-settings-notification-more" } else { "settings-release-more settings-notification-options" }, summary { "More notifications" }
            div { class: "settings-card",
            for (kind, label) in [(NotificationKind::Schedule, "Scheduled prompt results"), (NotificationKind::ResetExpiry, "Expiring reset benefits")] {
                label { class: "settings-release-switch-row", span { "{label}" }
                    Input { r#type: "checkbox", role: "switch", aria_label: label, checked: prefs.notifications.enabled(kind), disabled: busy,
                        onchange: move |e: FormEvent| {
                            let mut next = device.value.peek().notifications;
                            if kind == NotificationKind::Schedule { next.schedule = e.checked(); } else { next.reset_expiry = e.checked(); }
                            device.change(app, device.value.peek().revision, Change::Notifications(next));
                        }
                    }
                }
                DeviceSaveFeedback { app, device, setting: DeviceSetting::Notification(kind), compact: true }
            }
            label { class: "settings-release-switch-row", span { "Sound" }
                Input { r#type: "checkbox", role: "switch", aria_label: "Notification sound", checked: prefs.notifications.sound, disabled: sound_busy || !permission.sound_supported(),
                    onchange: move |e: FormEvent| { let mut next = device.value.peek().notifications; set_sound(&mut next, e.checked()); device.change(app, device.value.peek().revision, Change::Notifications(next)); } }
            }
            DeviceSaveFeedback { app, device, setting: DeviceSetting::Sound, compact: true }
            }
        }
    }
}
fn set_sound(
    prefs: &mut kanto_contracts::device_preferences::NotificationPreferences,
    enabled: bool,
) {
    #[cfg(target_arch = "wasm32")]
    if enabled {
        crate::platform::notifications::prepare_chat_end_sound();
    }
    prefs.sound = enabled;
}

fn time_string(minute: u16) -> String {
    format!("{:02}:{:02}", minute / 60, minute % 60)
}
fn parse_time(raw: &str) -> Option<u16> {
    let (h, m) = raw.split_once(':')?;
    if h.len() != 2 || m.len() != 2 {
        return None;
    }
    let h: u16 = h.parse().ok()?;
    let m: u16 = m.parse().ok()?;
    (h < 24 && m < 60).then_some(h * 60 + m)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn background_delivery_and_read_failures_have_no_alert() {
        fn scene(delivery: crate::platform::notifications::Delivery) -> Element {
            let app = use_signal(AppState::default);
            use_context_provider(|| app);
            crate::features::device_preferences::provide(app);
            let mut owner = crate::features::notifications::retained_state_for_test();
            owner.last_delivery.set(Some(delivery));
            owner.error.set(Some("storage detail".into()));
            rsx! { DesktopNotificationsPanel {} }
        }
        use crate::platform::notifications::Delivery;
        for delivery in [Delivery::Suppressed, Delivery::Unknown] {
            let mut dom = VirtualDom::new_with_props(scene, delivery);
            dom.rebuild_in_place();
            let html = dioxus::ssr::render(&dom);
            assert!(!html.contains("role=\"status\"") && !html.contains("role=\"alert\""));
            assert!(!html.contains("Check notification status"));
            assert!(!html.contains("Check permission"));
        }
    }

    #[test]
    fn clock_editor_preserves_valid_minutes_and_rejects_invalid_times() {
        for minute in [0, 1, 419, 1320, 1439] {
            assert_eq!(parse_time(&time_string(minute)), Some(minute));
        }
        for invalid in ["", "24:00", "12:60", "1:00", "12:00:00", "Ω:00"] {
            assert_eq!(parse_time(invalid), None);
        }
    }
}

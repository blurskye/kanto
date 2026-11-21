//! Phone quiet hours with retained, explicitly saved time edits.
use super::*;

#[component]
pub(super) fn PhoneQuietHoursEditor(
    app: Signal<AppState>,
    device: DeviceExperience,
    disabled: bool,
    #[props(default)] compact: bool,
) -> Element {
    let saved = device.value().notifications.quiet_hours;
    let mut start = use_signal(|| time_string(saved.map(|q| q.start_minute).unwrap_or(1320)));
    let mut end = use_signal(|| time_string(saved.map(|q| q.end_minute).unwrap_or(420)));
    let mut dirty = use_signal(|| false);
    let mut baseline = use_signal(|| saved);
    let mut submitted = use_signal(|| None::<Option<QuietHours>>);
    use_effect(move || {
        let next = device.value().notifications.quiet_hours;
        if !(device.saving)()
            && (device.error)().is_none()
            && submitted().is_some_and(|value| value == next)
        {
            dirty.set(false);
            submitted.set(None);
        }
        if !dirty() {
            baseline.set(next);
            if let Some(q) = next {
                start.set(time_string(q.start_minute));
                end.set(time_string(q.end_minute));
            }
        }
    });
    let candidate = parse_time(&start())
        .zip(parse_time(&end()))
        .map(|(start_minute, end_minute)| QuietHours {
            start_minute,
            end_minute,
        })
        .filter(|q| q.valid());
    let conflict = dirty() && baseline() != saved;
    rsx! {
        Section { class: "settings-release-section", aria_label: "Quiet hours",
            h2 { "Quiet hours" }
            if compact {
                label { class: "settings-release-switch-row",
                    span { "Mute notifications at set times" }
                    Input { r#type: "checkbox", role: "switch", aria_label: "Quiet hours", checked: saved.is_some(), disabled: disabled || dirty(),
                        onchange: move |e: FormEvent| {
                            let quiet = if e.checked() { candidate } else { None };
                            let mut next = device.value.peek().notifications;
                            next.quiet_hours = quiet;
                            submitted.set(Some(quiet));
                            device.change(app, device.value.peek().revision, Change::Notifications(next));
                        }
                    }
                }
                DeviceSaveFeedback { app, device, setting: DeviceSetting::QuietSchedule, compact: true }
            } else {
                p { class: "settings-release-help", "Mute notifications during these hours on this device." }
            }
            div { class: "phone-settings-quiet-editor", hidden: compact && saved.is_none(),
            div { class: "settings-release-time-row",
                label { "Start" Input { r#type: "time", aria_label: "Quiet hours start", value: start(), disabled,
                    oninput: move |e: FormEvent| { dirty.set(true); start.set(e.value()); } } }
                label { "End" Input { r#type: "time", aria_label: "Quiet hours end", value: end(), disabled,
                    oninput: move |e: FormEvent| { dirty.set(true); end.set(e.value()); } } }
            }
            div { class: "settings-release-choice-group",
                Button { class: "settings-release-action", disabled: disabled || candidate.is_none() || conflict || candidate == saved,
                    onclick: move |_| if let Some(q) = candidate { let mut next = device.value.peek().notifications; next.quiet_hours = Some(q); submitted.set(Some(Some(q))); device.change(app, device.value.peek().revision, Change::Notifications(next)); }, "Save quiet hours" }
                Button { class: "settings-release-action", disabled: disabled || saved.is_none(),
                    onclick: move |_| { let mut next = device.value.peek().notifications; next.quiet_hours = None; submitted.set(Some(None)); device.change(app, device.value.peek().revision, Change::Notifications(next)); }, "Turn off quiet hours" }
                Button { class: "settings-release-action", disabled: !dirty(), onclick: move |_| { dirty.set(false); submitted.set(None); baseline.set(saved); start.set(time_string(saved.map(|q| q.start_minute).unwrap_or(1320))); end.set(time_string(saved.map(|q| q.end_minute).unwrap_or(420))); }, "Discard changes" }
            }
            if !compact {
                DeviceSaveFeedback { app, device, setting: DeviceSetting::QuietSchedule, compact: true }
            }
            DeviceSaveFeedback { app, device, setting: DeviceSetting::QuietStart, compact: true }
            DeviceSaveFeedback { app, device, setting: DeviceSetting::QuietEnd, compact: true }
            if conflict { p { role: "alert", class: "settings-release-error", "Quiet hours changed elsewhere. Discard to see the saved times." } }
            if candidate.is_none() { p { class: "settings-release-help", "Choose two distinct valid times." } }
            }
        }
    }
}

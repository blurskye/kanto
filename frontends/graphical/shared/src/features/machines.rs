//! Native clients choose machines; a web app belongs to its serving daemon.
#[cfg(any(feature = "remote-client", feature = "desktop-client"))]
use crate::features::settings::kit::SkIcon;
use crate::features::settings::kit::{SkCard, SkRow, SkSection};
#[cfg(any(feature = "remote-client", feature = "desktop-client"))]
use crate::primitives::controls::Button;
use crate::primitives::controls::Div;
use dioxus::prelude::*;

pub(crate) fn switch_blocked(state: &crate::models::AppState) -> bool {
    switch_blocker(state).is_some()
}

/// Why switching account or machine must wait, in a few words.
pub(crate) fn switch_blocker(state: &crate::models::AppState) -> Option<&'static str> {
    if crate::features::chat_sessions::state::blocks_owner_retirement(state)
        || state.chat.conversation_pending
        || state.chat.goal_pending.is_some()
    {
        Some("Send or clear your chat drafts first.")
    } else if state.projects.pending.is_some() {
        Some("A project change is still saving.")
    } else if crate::features::attachments::blocks_retirement(state) {
        Some("Finish or remove attachment uploads first.")
    } else if crate::features::configuration::operations::blocks_retirement(state)
        || state.configuration_pending
        || state.configuration_edit.composing
        || crate::features::configuration::draft_changed(state)
    {
        Some("Save or discard your settings changes first.")
    } else {
        None
    }
}

/// This window works on another machine than the one it runs on. A web app
/// belongs to its serving daemon, so it never does.
pub(crate) fn remote_selected() -> bool {
    #[cfg(any(
        all(target_os = "android", feature = "remote-client"),
        all(
            target_os = "linux",
            feature = "desktop-client",
            not(feature = "server")
        )
    ))]
    {
        try_consume_context::<MachineControl>()
            .is_some_and(|control| control.selected.read().is_some())
    }
    #[cfg(not(any(
        all(target_os = "android", feature = "remote-client"),
        all(
            target_os = "linux",
            feature = "desktop-client",
            not(feature = "server")
        )
    )))]
    {
        false
    }
}

#[cfg(any(feature = "remote-client", feature = "desktop-client"))]
fn draft_pending(guard: Option<crate::features::workspace::Retirement>) -> bool {
    crate::features::workspace::retirement_blocked(guard)
}

#[cfg(any(
    all(target_os = "android", feature = "remote-client"),
    all(
        target_os = "linux",
        feature = "desktop-client",
        not(feature = "server")
    )
))]
#[derive(Clone, Copy)]
pub(crate) struct MachineControl {
    pub selected: Signal<Option<String>>,
    pub adding: Signal<bool>,
    pub authority: Signal<crate::features::authority_retirement::Epoch>,
    pub error: Signal<Option<String>>,
    #[cfg(target_os = "android")]
    pub initial: Signal<bool>,
}
#[cfg(any(
    all(target_os = "android", feature = "remote-client"),
    all(
        target_os = "linux",
        feature = "desktop-client",
        not(feature = "server")
    )
))]
pub(crate) fn provide() -> MachineControl {
    let selected = use_signal(|| {
        #[cfg(target_os = "android")]
        {
            kanto_client::machines_client::default_machine()
                .ok()
                .flatten()
                .map(|m| m.profile.id)
        }
        #[cfg(not(target_os = "android"))]
        {
            None
        }
    });
    let adding = use_signal(|| false);
    let relay = consume_context::<crate::features::authority_retirement::Relay>();
    let authority = use_signal(|| relay.capture());
    let error = use_signal(|| None::<String>);
    #[cfg(target_os = "android")]
    let initial = use_signal(|| selected.peek().is_none());
    use_context_provider(|| MachineControl {
        selected,
        adding,
        authority,
        error,
        #[cfg(target_os = "android")]
        initial,
    })
}

#[cfg(any(
    all(target_os = "android", feature = "remote-client"),
    all(
        target_os = "linux",
        feature = "desktop-client",
        not(feature = "server")
    )
))]
impl MachineControl {
    /// All native selection mutations use this same real retained-root guard.
    /// An async pairing callback supplies its ORIGINAL epoch, not a fresh one.
    pub(crate) fn select(
        &mut self,
        selected: Option<String>,
        expected: &crate::features::authority_retirement::Epoch,
    ) -> bool {
        let result = expected.relay().and_then(|relay| {
            relay.check(expected)?;
            if *self.selected.peek() == selected {
                return Ok(expected.clone());
            }
            relay.retire(expected)
        });
        match result {
            Ok(epoch) => {
                self.authority.set(epoch);
                self.selected.set(selected);
                self.error.set(None);
                true
            }
            Err(refusal) => {
                self.error.set(Some(refusal.message().into()));
                false
            }
        }
    }
}

#[component]
pub(crate) fn MachinesPanel(
    #[props(default)] picker: bool,
    #[props(default)] compact: bool,
    /// The wide layout's machine popup: one row per machine, then its actions.
    #[props(default)]
    menu: bool,
    /// Wide settings header: one segment per machine, shown when there are two or more.
    #[props(default)]
    header: bool,
    /// Wide Settings › Machines: the "Machines" section, one row per machine.
    #[props(default)]
    rows: bool,
    #[props(default)] on_close: EventHandler<()>,
) -> Element {
    #[cfg(any(
        all(target_os = "android", feature = "remote-client"),
        all(
            target_os = "linux",
            feature = "desktop-client",
            not(feature = "server")
        )
    ))]
    {
        return rsx! { NativeMachines { picker, menu, header, rows, on_close } };
    }
    #[cfg(not(any(
        all(target_os = "android", feature = "remote-client"),
        all(
            target_os = "linux",
            feature = "desktop-client",
            not(feature = "server")
        )
    )))]
    rsx! { ServingMachine { picker, compact, menu, header, rows, on_close } }
}

/// No connection roster or browser-stored credentials: the origin is the daemon.
#[component]
fn ServingMachine(
    #[props(default)] picker: bool,
    #[props(default)] compact: bool,
    #[props(default)] menu: bool,
    #[props(default)] header: bool,
    #[props(default)] rows: bool,
    #[props(default)] on_close: EventHandler<()>,
) -> Element {
    if header {
        // A browser reaches only the machine serving it: nothing to switch.
        return rsx! {};
    }
    let app = try_consume_context::<Signal<crate::models::AppState>>();
    let name = app
        .and_then(|app| {
            app.read()
                .configuration
                .as_ref()
                .and_then(|c| c.machine_name.clone())
        })
        .unwrap_or_else(|| "This machine".into());
    let mut origin = use_signal(String::new);
    // Keep SSR and the initial hydration tree identical.
    use_effect(move || {
        #[cfg(target_arch = "wasm32")]
        origin.set(
            web_sys::window()
                .and_then(|w| w.location().origin().ok())
                .unwrap_or_default(),
        );
        #[cfg(not(target_arch = "wasm32"))]
        let _ = &mut origin;
    });
    if picker {
        return rsx! { Div { class: "phone-settings-serving-machine", aria_label: "Machine", "{name}" } };
    }
    if rows {
        // A browser can't pair or switch: the one machine is the one serving it.
        return rsx! {
            SkSection { title: "Machines",
                SkCard { SkRow { title: name, meta: "This machine" } }
            }
        };
    }
    if menu {
        // The daemon serving this page is the only machine a browser can use.
        return rsx! {
            crate::primitives::controls::Button { r#type: "button", role: "menuitemradio", aria_checked: "true", onclick: move |_| on_close.call(()),
                MenuIcon { d: LAPTOP }
                span { class: "menu-label", span { "{name}" } }
                MenuIcon { d: CHECK }
            }
            Div { class: "popup-separator", role: "separator" }
            UsageRow { on_close }
        };
    }
    if compact {
        return rsx! {
            Div { class: "phone-machine-summary",
                span { class: "settings-row-icon", crate::features::settings_controls::SettingsMenuIcon { name: "server" } }
                span { class: "settings-row-copy", strong { "{name}" } small { "Local runtime" } }
                span { class: "settings-machine-current", "In use" }
            }
        };
    }
    rsx! {
        Div { class: "machine-list",
            h2 { class: "text-xs font-medium text-kanto-muted", "Connected machines" }
            Div { class: "machine-choice rounded-xl border border-kanto-border bg-kanto-panel px-3",
                span { strong { "{name}" } small { "Kanto is running on this computer" } }
                span { aria_hidden: "true", "✓" }
            }
            if !origin().is_empty() { details { summary { "Address" } p { class: "machine-hint", "{origin}" } } }
        }
    }
}

#[cfg(any(
    all(target_os = "android", feature = "remote-client"),
    all(
        target_os = "linux",
        feature = "desktop-client",
        not(feature = "server")
    )
))]
#[component]
fn NativeMachines(
    #[props(default)] picker: bool,
    #[props(default)] menu: bool,
    #[props(default)] header: bool,
    #[props(default)] rows: bool,
    #[props(default)] on_close: EventHandler<()>,
) -> Element {
    let control = try_consume_context::<MachineControl>();
    let mut machines = use_resource(move || async move {
        if control.is_none() {
            return Ok(Vec::new());
        }
        kanto_client::machines_client::list_machines().map_err(|e| e.to_string())
    });
    let Some(mut control) = control else {
        return rsx! {};
    };
    let app = try_consume_context::<Signal<crate::models::AppState>>();
    let guard = crate::features::workspace::capture_retirement(app);
    let blocked = draft_pending(guard);
    let relay = use_context::<crate::features::authority_retirement::Relay>();
    let blocked = blocked || relay.blocked();
    let selected_name = app.and_then(|app| {
        app.read()
            .configuration
            .as_ref()
            .and_then(|c| c.machine_name.clone())
    });
    use crate::components::shared::dropdown::{Dropdown, DropdownOption};
    let mut options = Vec::new();
    if cfg!(target_os = "linux") {
        options.push(DropdownOption {
            value: String::new(),
            label: "This computer".into(),
        });
    }
    if let Some(Ok(rows)) = machines() {
        options.extend(rows.into_iter().map(|machine| {
            let label = if (control.selected)().as_deref() == Some(machine.profile.id.as_str()) {
                selected_name.clone().unwrap_or(machine.profile.label)
            } else {
                machine.profile.label
            };
            DropdownOption {
                value: machine.profile.id,
                label,
            }
        }));
    }
    if header {
        if options.len() < 2 {
            return rsx! {};
        }
        let current = (control.selected)().unwrap_or_default();
        let waiting = blocked.then_some(
            "Finish drafts and editor changes, and close terminals, before switching machines.",
        );
        return rsx! {
            Div { class: "settings-release-scope settings-release-machines",
                Div { class: "sk-seg", role: "group", aria_label: "Settings for machine",
                    for option in options {
                        Button { key: "{option.value}", r#type: "button", class: if option.value == current { "on" } else { "" },
                            aria_pressed: (option.value == current).to_string(), disabled: blocked && option.value != current, title: waiting,
                            onclick: { let id = option.value.clone(); let relay = relay.clone(); move |_| {
                                if draft_pending(guard) { return; }
                                let selected = if id.is_empty() { None } else { Some(id.clone()) };
                                if selected != *control.selected.peek() { control.select(selected, &relay.capture()); }
                            } },
                            "{option.label}"
                        }
                    }
                }
            }
        };
    }
    if rows {
        let current = (control.selected)().unwrap_or_default();
        let waiting = blocked.then_some(
            "Finish drafts and editor changes, and close terminals, before switching machines.",
        );
        return rsx! {
            SkSection { title: "Machines",
                actions: rsx! {
                    Button { r#type: "button", class: "sk-btn", disabled: blocked, title: waiting,
                        onclick: move |_| { if !draft_pending(guard) { control.adding.set(true); } },
                        SkIcon { name: "plus" } "Add machine" }
                },
                SkCard {
                    for option in options {
                        SkRow { key: "{option.value}", title: option.label.clone(),
                            meta: if option.value.is_empty() { "This machine" } else { "Remote · paired" },
                            onclick: (option.value != current && !blocked).then(|| {
                                let id = option.value.clone();
                                let relay = relay.clone();
                                EventHandler::new(move |_| {
                                    if draft_pending(guard) { return; }
                                    let selected = if id.is_empty() { None } else { Some(id.clone()) };
                                    control.select(selected, &relay.capture());
                                })
                            }) }
                    }
                }
                match machines() {
                    Some(Err(error)) => rsx! { p { role: "alert", class: "sk-alert", "{error}" } },
                    _ => rsx! {},
                }
                if let Some(error) = (control.error)() { p { role: "alert", class: "sk-alert", "{error}" } }
            }
        };
    }
    if menu {
        let current = (control.selected)().unwrap_or_default();
        let waiting = blocked.then_some(
            "Finish drafts and editor changes, and close terminals, before switching machines.",
        );
        return rsx! {
            for option in options {
                Button { key: "{option.value}", r#type: "button", role: "menuitemradio", aria_checked: (option.value == current).to_string(),
                    disabled: blocked, title: waiting,
                    onclick: { let id = option.value.clone(); let relay = relay.clone(); move |_| {
                        if draft_pending(guard) { return; }
                        let selected = if id.is_empty() { None } else { Some(id.clone()) };
                        if selected == *control.selected.peek() || control.select(selected, &relay.capture()) { on_close.call(()); }
                    } },
                    MenuIcon { d: if option.value.is_empty() { LAPTOP } else { MONITOR } }
                    span { class: "menu-label", span { "{option.label}" } }
                    if option.value == current { MenuIcon { d: CHECK } }
                }
            }
            match machines() {
                None => rsx! { p { role: "status", class: "machine-hint", "Loading machines…" } },
                Some(Err(error)) => rsx! { p { role: "alert", class: "machine-hint", "{error}" }
                    Button { r#type: "button", onclick: move |_| machines.restart(), "Retry" }
                },
                Some(Ok(_)) => rsx! {},
            }
            if let Some(error) = (control.error)() { p { role: "alert", class: "machine-hint", "{error}" } }
            Div { class: "popup-separator", role: "separator" }
            Button { r#type: "button", role: "menuitem", disabled: blocked, title: waiting,
                onclick: move |_| { if !draft_pending(guard) { control.adding.set(true); on_close.call(()); } },
                MenuIcon { d: PLUS } "Add machine"
            }
            UsageRow { on_close }
        };
    }
    rsx! {
        Div { class: "machine-list",
            Div { inert: if blocked { Some("") } else { None },
                Dropdown { value: (control.selected)().unwrap_or_default(), options, aria_label: "Select machine", searchable: true,
                    on_change: move |id: String| {
                        if !draft_pending(guard) {
                            let selected = if id.is_empty() { None } else { Some(id) };
                            if selected == *control.selected.peek() { return; }
                            control.select(selected, &relay.capture());
                        }
                    } }
            }
            match machines() {
                None => rsx! { p { role: "status", class: "machine-hint", "Loading machines…" } },
                Some(Err(error)) => rsx! { p { role: "alert", class: "machine-hint", "{error}" }
                    Button { class: "account-menu-item", onclick: move |_| machines.restart(), "Retry" }
                },
                Some(Ok(_)) => rsx! {},
            }
            if !picker {
                Button { class: "account-menu-item machine-add", disabled: blocked, onclick: move |_| { if !draft_pending(guard) { control.adding.set(true); } },
                    span { aria_hidden: "true", "+" } "Add remote machine"
                }
            }
            if let Some(error) = (control.error)() { p { role: "alert", class: "machine-hint", "{error}" } }
            if blocked { p { class: "machine-hint", "Finish drafts and editor changes, and close terminals, before switching machines." } }
        }
    }
}

/// Lucide laptop, monitor, check, plus and chart-no-axes-column.
const LAPTOP: &str = "M18 5a2 2 0 0 1 2 2v8.526a2 2 0 0 0 .212.897l1.068 2.127a1 1 0 0 1-.9 1.45H3.62a1 1 0 0 1-.9-1.45l1.068-2.127A2 2 0 0 0 4 15.526V7a2 2 0 0 1 2-2zM20.054 15.987H3.946";
#[cfg(any(
    all(target_os = "android", feature = "remote-client"),
    all(
        target_os = "linux",
        feature = "desktop-client",
        not(feature = "server")
    )
))]
const MONITOR: &str =
    "M4 3h16a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2zM8 21h8M12 17v4";
const CHECK: &str = "M20 6 9 17l-5-5";
#[cfg(any(
    all(target_os = "android", feature = "remote-client"),
    all(
        target_os = "linux",
        feature = "desktop-client",
        not(feature = "server")
    )
))]
const PLUS: &str = "M5 12h14M12 5v14";
const USAGE: &str = "M18 20V10M12 20V4M6 20v-6";

#[component]
fn MenuIcon(d: &'static str) -> Element {
    rsx! {
        svg { style: crate::components::shared::icons::OUTLINE_ICON_STYLE, width: "14", height: "14",
            view_box: "0 0 24 24", "aria-hidden": "true", path { d } }
    }
}

/// The popup's last row: usage and quota live in Settings.
#[component]
fn UsageRow(on_close: EventHandler<()>) -> Element {
    let router = use_hook(|| try_consume_context::<dioxus_router::RouterContext>());
    let navigator = router.map(|_| use_navigator());
    rsx! {
        crate::primitives::controls::Button { r#type: "button", role: "menuitem", disabled: navigator.is_none(),
            onclick: move |_| {
                if let Some(navigator) = navigator {
                    navigator.push(crate::routes::AppRoute::SettingsSection { section: "quota-usage".into() });
                    on_close.call(());
                }
            },
            MenuIcon { d: USAGE } "Usage & quota"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn switching_rechecks_draft_upload_ime_and_selection_work() {
        let mut state = crate::models::AppState::default();
        assert!(!switch_blocked(&state));
        state.chat.input = " ".into();
        assert!(switch_blocked(&state), "whitespace is still an unsent edit");
        state.chat.input.clear();
        state.chat.attachment_uploads = 1;
        assert!(switch_blocked(&state));
        state.chat.attachment_uploads = 0;
        state.chat.draft_activity.composing = true;
        assert!(switch_blocked(&state));
        state.chat.draft_activity.composing = false;
        state.chat.conversation_pending = true;
        assert!(switch_blocked(&state));
        state.chat.conversation_pending = false;
        assert!(!switch_blocked(&state));
    }
    #[test]
    fn a_fresh_session_with_no_saved_default_can_log_out() {
        let mut state = crate::models::AppState::default();
        state.configuration = Some(kanto_contracts::configuration::Configuration {
            revision: 1,
            preferences: state.preferences.clone(),
            ..Default::default()
        });
        // Startup derives the new-chat model even when none is saved.
        state.remember_empty_runtime();
        assert!(state.empty_runtime.is_some());
        assert_eq!(switch_blocker(&state), None);
        state.machine_name = "Edited".into();
        assert_eq!(
            switch_blocker(&state),
            Some("Save or discard your settings changes first.")
        );
    }

    #[test]
    fn phone_settings_web_machine_bar_shows_the_saved_name_without_a_fake_picker() {
        fn scene() -> Element {
            let app = use_signal(|| {
                let mut state = crate::models::AppState::default();
                state.configuration = Some(kanto_contracts::configuration::Configuration {
                    machine_name: Some("Research VPS".into()),
                    ..Default::default()
                });
                state.machine_name = "Unsaved name".into();
                state
            });
            use_context_provider(|| app);
            rsx! { ServingMachine { picker: true } }
        }
        let mut dom = VirtualDom::new(scene);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(html.contains("Research VPS"), "{html}");
        assert!(
            !html.contains("Unsaved name") && !html.contains("<button") && !html.contains("<input")
        );
    }

    #[test]
    fn phone_machine_summary_has_compact_metadata_without_native_pairing_controls() {
        let mut dom = VirtualDom::new(|| rsx! { ServingMachine { compact: true } });
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(html.contains("settings-row-icon") && html.contains("Local runtime"));
        assert!(html.contains("In use"));
        assert!(!html.contains("Address") && !html.contains("<button"));
    }

    #[test]
    fn web_machine_is_bound_to_daemon_not_a_native_pairing_roster() {
        let mut dom = VirtualDom::new(|| rsx! { ServingMachine {} });
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(html.contains("Kanto is running on this computer"));
        assert!(!html.contains("<button"));
        assert!(!html.contains("<input"));
    }
}

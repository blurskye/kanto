mod phone;
use super::{
    bindings::{editable, MAX_BINDINGS},
    Bindings, Chord, Shortcuts,
};
use crate::{
    models::AppState,
    primitives::controls::{Button, Div, Input, Section},
};
use dioxus::prelude::*;
use kanto_frontend_shared::commands::shortcuts::{
    shortcut_spec, ShortcutAction, ShortcutPlatform, SHORTCUTS,
};

#[derive(Clone, Copy, PartialEq)]
struct EditTarget {
    action: ShortcutAction,
    index: Option<usize>,
    remove: bool,
}

#[component]
pub(crate) fn ShortcutSettingsPanel(
    app: Signal<AppState>,
    #[props(default)] compact: bool,
) -> Element {
    if compact {
        return rsx! { phone::PhoneShortcutSettingsPanel { app } };
    }
    rsx! { DesktopShortcutSettingsPanel { app } }
}

#[component]
fn DesktopShortcutSettingsPanel(app: Signal<AppState>) -> Element {
    let shortcuts = use_context::<Shortcuts>();
    let mut query = use_signal(String::new);
    let mut editing = use_signal(|| None::<EditTarget>);
    let mut resetting = use_signal(|| false);
    let platform = crate::platform::input::shortcut_platform();
    let map = shortcuts.value.read().clone();
    let unavailable = !*shortcuts.ready.read() || *shortcuts.saving.read();
    let needle = query().trim().to_lowercase();
    let visible = settings_catalog(true)
        .copied()
        .filter(|spec| {
            needle.is_empty()
                || format!(
                    "{} {} {} {}",
                    spec.title,
                    spec.description,
                    spec.category,
                    map.chords(spec.action, platform)
                        .iter()
                        .map(|chord| chord.label(platform))
                        .collect::<Vec<_>>()
                        .join(" ")
                )
                .to_lowercase()
                .contains(&needle)
        })
        .collect::<Vec<_>>();

    let web = try_consume_context::<crate::models::AppPlatform>()
        .unwrap_or(crate::models::AppPlatform::Web)
        == crate::models::AppPlatform::Web;
    let composer = [
        ("Earlier prompt", "↑", "Composer is empty"),
        ("Mention a file or agent", "@", "In the composer"),
        ("Remove a chip", "Backspace", "After a chip"),
    ]
    .into_iter()
    .filter(|(title, key, when)| {
        web && format!("Composer {title} {key} {when}")
            .to_lowercase()
            .contains(&needle)
    })
    .collect::<Vec<_>>();

    rsx! {
        h1 { "Keyboard shortcuts" }
        Div { class: "shortcut-search",
            span { class: "shortcut-search-icon", aria_hidden: "true", ShortcutIcon { kind: "search" } }
            Input { class: "shortcut-search-input", r#type: "search", aria_label: "Search keyboard shortcuts", placeholder: "Search keybindings", value: "{query}",
                oninput: move |event: FormEvent| query.set(event.value()),
            }
            Button { class: "settings-release-action", disabled: unavailable || !SHORTCUTS.iter().chain(Some(shortcut_spec(ShortcutAction::Leader))).any(|spec| editable(spec.action) && map.chords(spec.action, platform).len() < MAX_BINDINGS),
                onclick: move |_| {
                    if let Some(spec) = SHORTCUTS.iter().chain(Some(shortcut_spec(ShortcutAction::Leader))).find(|spec| editable(spec.action) && shortcuts.value.peek().chords(spec.action, platform).len() < MAX_BINDINGS) {
                        editing.set(Some(EditTarget { action: spec.action, index: None, remove: false }));
                    }
                }, ShortcutIcon { kind: "add" } "Add keybinding"
            }
            Button { class: "shortcut-icon-button", r#type: "button", aria_label: "Restore default shortcuts", title: "Restore defaults on this device", disabled: unavailable,
                onclick: move |_| resetting.set(true), ShortcutIcon { kind: "reset" }
            }
        }
        Section { class: "shortcut-list", aria_label: "Keyboard shortcuts on this device", aria_busy: *shortcuts.saving.read(),
            if visible.is_empty() && composer.is_empty() { p { class: "kanto-search-empty", role: "status", "No matching shortcuts." } }
            for group in ["Focus", "General", "Navigation", "Chat", "Runtime", "Transcript"] {
                if visible.iter().any(|spec| display_group(spec.action) == group) {
                section { class: "shortcut-group",
                    if group != "Focus" { h2 { class: "shortcut-group-title", "{group}" } }
                    div { class: "settings-card",
            for spec in visible.iter().copied().filter(|spec| display_group(spec.action) == group) {
                Div { key: "{spec.action.id()}", id: "shortcut-{spec.action.id()}", tabindex: "-1", class: "shortcut-setting-row",
                    Div { class: "shortcut-copy", title: spec.description,
                        h3 { "{display_title(spec.action)}" }
                        if !matches!(when_label(spec.action), "Always" | "Something is open") {
                            p { class: "shortcut-when", "{when_label(spec.action)}" }
                        }
                    }
                    Div { class: "shortcut-bindings",
                        for (index, chord) in map.chords(spec.action, platform).into_iter().enumerate() {
                            Div { key: "{chord.label(platform)}", class: "shortcut-binding",
                                span { class: "shortcut-keys", aria_label: chord.label(platform),
                                    for key in chord.label(platform).split('+') { kbd { class: "shortcut-pill", "{key}" } }
                                }
                                if editable(spec.action) {
                                    Button { class: "shortcut-icon-button", r#type: "button", aria_label: if spec.action == ShortcutAction::Leader && index == 0 { "Edit Leader key".to_owned() } else { format!("Edit {} for {}", chord.label(platform), spec.title) }, title: "Edit shortcut", disabled: unavailable,
                                        onclick: move |_| editing.set(Some(EditTarget { action: spec.action, index: Some(index), remove: false })), ShortcutIcon { kind: "edit" }
                                    }
                                    if index == 0 && map.chords(spec.action, platform).len() < MAX_BINDINGS {
                                        Button { class: "shortcut-icon-button shortcut-add", r#type: "button", aria_label: "Add another shortcut for {spec.title}", title: "Add another shortcut", disabled: unavailable,
                                            onclick: move |_| editing.set(Some(EditTarget { action: spec.action, index: None, remove: false })), ShortcutIcon { kind: "add" }
                                        }
                                    }
                                    Button { class: "shortcut-icon-button shortcut-remove", r#type: "button", aria_label: "Remove {chord.label(platform)} for {spec.title}", title: "Remove shortcut", disabled: unavailable,
                                        onclick: move |_| editing.set(Some(EditTarget { action: spec.action, index: Some(index), remove: true })), ShortcutIcon { kind: "remove" } span { "Remove" }
                                    }
                                } else { span { class: "shortcut-built-in", title: "Escape always closes the top surface before stopping a run", "Built-in" } }
                            }
                        }
                        if map.chords(spec.action, platform).is_empty() {
                            Div { class: "shortcut-binding",
                                span { class: "shortcut-unassigned", "Unassigned" }
                                Button { class: "shortcut-icon-button", r#type: "button", aria_label: "Assign shortcut for {spec.title}", title: "Assign shortcut", disabled: unavailable,
                                    onclick: move |_| editing.set(Some(EditTarget { action: spec.action, index: None, remove: false })), ShortcutIcon { kind: "edit" }
                                }
                            }
                        }
                    }
                }
            }
        }
            } } }
            if !composer.is_empty() {
                section { class: "shortcut-group", aria_labelledby: "shortcut-group-composer",
                    h2 { id: "shortcut-group-composer", class: "shortcut-group-title", "Composer" }
                    div { class: "settings-card",
                        for (title, key, when) in composer {
                            div { class: "shortcut-setting-row", key: "{key}",
                                div { class: "shortcut-copy",
                                    h3 { "{title}" }
                                    p { class: "shortcut-when", "{when}" }
                                }
                                div { class: "shortcut-bindings",
                                    div { class: "shortcut-binding",
                                        span { class: "shortcut-keys", kbd { class: "shortcut-pill", "{key}" } }
                                        span { class: "shortcut-built-in", "Built-in" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        crate::primitives::motion::Presented { open: editing().is_some(),
        if let Some(target) = editing() {
            ShortcutEditor { key: "{target.action.id()}-{target.index:?}-{target.remove}", target, shortcuts, platform, on_close: move |_| editing.set(None) }
        }
        }
        crate::primitives::motion::Presented { open: resetting(),
        if resetting() {
            RestoreShortcuts { shortcuts, platform, on_close: move |_| resetting.set(false) }
        }
        }
    }
}

#[component]
fn RestoreShortcuts(
    shortcuts: Shortcuts,
    platform: ShortcutPlatform,
    on_close: EventHandler<()>,
) -> Element {
    let mut submitted = use_signal(|| false);
    let error = use_signal(|| None::<String>);
    use_effect(move || {
        if submitted() && !*shortcuts.saving.read() && error.read().is_none() {
            on_close.call(());
        }
    });
    rsx! {
        crate::features::settings_controls::SettingsModal {
            title: "Restore all shortcuts?", subtitle: "Your custom shortcuts are replaced.", open: true, on_close,
            footer: rsx! {
                Button { class: "settings-release-action", autofocus: true, onclick: move |_| on_close.call(()), "Cancel" }
                Button { class: "settings-release-action settings-primary", disabled: !*shortcuts.ready.read() || *shortcuts.saving.read(),
                    onclick: move |_| submitted.set(shortcuts.change(Bindings::default(), platform, error)),
                    "Restore"
                }
            },
            if let Some(error) = error() {
                p { class: "settings-release-error", role: "alert", "{error}" }
            }
        }
    }
}

fn settings_catalog(
    leader: bool,
) -> impl Iterator<Item = &'static kanto_frontend_shared::commands::shortcuts::ShortcutSpec> {
    leader
        .then(|| shortcut_spec(ShortcutAction::Leader))
        .into_iter()
        .chain(SHORTCUTS.iter())
}

fn display_group(action: ShortcutAction) -> &'static str {
    match action {
        ShortcutAction::CommandPalette
        | ShortcutAction::NewChat
        | ShortcutAction::ToggleSidebar
        | ShortcutAction::OpenSettings
        | ShortcutAction::ShowShortcuts => "General",
        _ if shortcut_spec(action).category == "Runtime" => "Chat",
        _ => shortcut_spec(action).category,
    }
}
fn display_title(action: ShortcutAction) -> &'static str {
    match action {
        ShortcutAction::CommandPalette => "All commands",
        ShortcutAction::ToggleSidebar => "Sidebar",
        ShortcutAction::OpenSettings => "Settings",
        ShortcutAction::ShowShortcuts => "All shortcuts",
        _ if shortcut_spec(action).title == "Choose Main agent" => "Choose main agent",
        _ => shortcut_spec(action).title,
    }
}
fn when_label(action: ShortcutAction) -> &'static str {
    match action {
        ShortcutAction::SurfaceClose => "Something is open",
        ShortcutAction::RunStop => "A run is going",
        _ if super::bindings::available_while_typing(action) => "Always",
        _ => "Not typing",
    }
}

#[component]
fn ShortcutEditor(
    target: EditTarget,
    mut shortcuts: Shortcuts,
    platform: ShortcutPlatform,
    on_close: EventHandler<()>,
) -> Element {
    let mut action = use_signal(|| target.action);
    let mut index = use_signal(|| target.index);
    let mut candidate = use_signal(|| None::<Chord>);
    let mut recording =
        use_signal(|| target.action != ShortcutAction::Leader || target.index.is_none());
    let mut error = use_signal(|| None::<String>);
    let mut submitted = use_signal(|| false);
    use_hook(move || shortcuts.recording.set(true));
    use_effect(move || {
        if !target.remove {
            return;
        }
        if *submitted.peek() || error.peek().is_some() {
            return;
        }
        match shortcuts
            .value
            .peek()
            .changed(target.action, target.index, None, platform)
        {
            Ok(next) => submitted.set(shortcuts.change(next, platform, error)),
            Err(message) => error.set(Some(message)),
        }
    });

    use_drop(move || {
        if let Ok(mut recording) = shortcuts.recording.try_write() {
            *recording = false;
        }
    });
    use_effect(move || {
        if submitted() && !*shortcuts.saving.read() && error.read().is_none() {
            on_close.call(());
        }
    });
    let title = display_title(action());
    let choices = settings_catalog(true)
        .filter(|spec| {
            editable(spec.action)
                && shortcuts.value.read().chords(spec.action, platform).len() < MAX_BINDINGS
        })
        .map(|spec| crate::components::shared::dropdown::DropdownOption {
            value: spec.action.id().into(),
            label: display_title(spec.action).into(),
        })
        .collect::<Vec<_>>();
    let busy = *shortcuts.saving.read();
    rsx! {
        crate::features::settings_controls::SettingsModal {
            title: if target.index.is_none() { "Add keybinding" } else { title }, open: true,
            hide_close: true,
            on_close,
            Div { class: "settings-shortcut-form",
                if target.index.is_none() {
                    label { class: "settings-provider-field", span { "Command" }
                        crate::components::shared::dropdown::Dropdown { value: action().id().to_owned(), options: choices, aria_label: "Command".to_owned(), searchable: true,
                            on_change: move |id: String| if let Some(spec) = settings_catalog(true).find(|spec| spec.action.id() == id) {
                                action.set(spec.action); index.set(None); candidate.set(None); error.set(None);
                            }
                        }
                    }
                } else {
                    for (position, chord) in shortcuts.value.read().chords(action(), platform).into_iter().enumerate() {
                        Div { class: "settings-shortcut-binding",
                            Button { class: "settings-release-action", aria_pressed: index() == Some(position), onclick: move |_| { index.set(Some(position)); candidate.set(None); error.set(None); recording.set(true); crate::primitives::focus::request("shortcut-recorder"); }, "{chord.label(platform)}" }
                            Button { class: "settings-release-action", disabled: busy, onclick: move |_| {
                                match shortcuts.value.peek().changed(action(), Some(position), None, platform) {
                                    Ok(next) => { submitted.set(shortcuts.change(next, platform, error)); }
                                    Err(message) => error.set(Some(message)),
                                }
                            }, "Remove" }
                        }
                    }
                    if shortcuts.value.read().chords(action(), platform).len() < MAX_BINDINGS {
                        Button { class: "settings-release-action", onclick: move |_| { index.set(None); candidate.set(None); error.set(None); recording.set(true); crate::primitives::focus::request("shortcut-recorder"); }, "Add shortcut" }
                    }
                }
                p { class: "sr-only", id: "shortcut-record-help", if target.index.is_none() { "Pick a command, then press the keys you want." } else { "Choose a binding, then press the keys you want." } }
                if recording() { Div { id: "shortcut-recorder", class: "shortcut-recorder", tabindex: "0", role: "button", autofocus: true, aria_label: "Record shortcut", aria_describedby: "shortcut-record-help",
                    onkeydown: move |event: KeyboardEvent| {
                        if event.key() == Key::Escape || event.key() == Key::Tab || event.code() == Code::Tab { return; }
                        event.prevent_default();
                        event.stop_propagation();
                        if busy { return; }
                        if let Some(chord) = capture(&event) {
                            submitted.set(false);
                            match shortcuts.value.peek().changed(action(), index(), Some(chord.clone()), platform) {
                                Ok(_) => { candidate.set(Some(chord)); error.set(None); }
                                Err(message) => { candidate.set(None); error.set(Some(message)); }
                            }
                        }
                    },
                    kbd { aria_live: "polite", if let Some(chord) = candidate() { "{chord.label(platform)}" } else { "Press shortcut…" } }
                }
                }
                if let Some(message) = error() { p { class: "mt-2 text-xs text-kanto-danger", role: "alert", "{message}" } }
                Div { class: "settings-modal-actions",
                    Button { class: "settings-release-action", onclick: move |_| on_close.call(()), "Cancel" }
                    Button { class: "sk-btn primary shortcut-save", disabled: busy || candidate().is_none(), onclick: move |_| {
                        let Some(chord) = candidate() else { return; };
                        let next = shortcuts.value.peek().changed(action(), index(), Some(chord), platform);
                        match next {
                            Ok(next) => { submitted.set(shortcuts.change(next, platform, error)); }
                            Err(message) => error.set(Some(message)),
                        }
                    }, if target.index.is_none() { "Add" } else { "Save" } }
                }
            }
        }
    }
}

fn capture(event: &KeyboardEvent) -> Option<Chord> {
    if event.is_composing() || event.is_auto_repeating() {
        return None;
    }
    let key = match event.key() {
        Key::Control
        | Key::Alt
        | Key::Shift
        | Key::Meta
        | Key::AltGraph
        | Key::Dead
        | Key::Unidentified
        | Key::Escape
        | Key::Tab => return None,
        Key::Character(key) => key.to_lowercase(),
        key => key.to_string(),
    };
    let modifiers = event.modifiers();
    Some(Chord {
        key,
        control: modifiers.contains(Modifiers::CONTROL),
        meta: modifiers.contains(Modifiers::META),
        alt: modifiers.contains(Modifiers::ALT),
        shift: modifiers.contains(Modifiers::SHIFT),
    })
}

#[component]
fn ShortcutIcon(kind: &'static str) -> Element {
    let path = match kind {
        "edit" => "m14 4 6 6M4 20l4-1L20 7a2.1 2.1 0 0 0-3-3L5 16z",
        "remove" => "M3 6h18M9 6V3h6v3M5 6l1 15h12l1-15M10 10v7m4-7v7",
        "add" => "M12 5v14M5 12h14",
        "reset" => "M3 4v6h6M3 10a9 9 0 1 1 1 8",
        _ => "M21 21l-5-5M18 10a8 8 0 1 1-16 0 8 8 0 0 1 16 0",
    };
    rsx! { svg { view_box: "0 0 24 24", "aria-hidden": "true", path { d: path } } }
}

#[cfg(all(test, feature = "webview"))]
mod tests {
    use super::*;
    use dioxus::html::SerializedKeyboardData;
    #[test]
    fn recorder_ignores_composition_repeat_modifiers_and_escape() {
        let key = |value, repeat, composing| {
            Event::new(
                std::rc::Rc::new(KeyboardData::new(SerializedKeyboardData::new(
                    value,
                    Code::KeyJ,
                    Location::Standard,
                    repeat,
                    Modifiers::CONTROL | Modifiers::ALT,
                    composing,
                ))),
                true,
            )
        };
        let recorded = capture(&key(Key::Character("J".into()), false, false)).unwrap();
        assert_eq!(recorded.key, "j");
        assert!(recorded.control && recorded.alt);
        for value in [
            Key::Escape,
            Key::Tab,
            Key::Control,
            Key::Shift,
            Key::AltGraph,
            Key::Dead,
        ] {
            assert!(capture(&key(value, false, false)).is_none());
        }
        assert!(capture(&key(Key::Character("j".into()), true, false)).is_none());
        assert!(capture(&key(Key::Character("j".into()), false, true)).is_none());
    }
}

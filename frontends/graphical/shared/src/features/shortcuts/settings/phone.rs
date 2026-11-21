//! Phone shortcut rows and editor, using the shared binding owner.
use super::*;

#[component]
pub(super) fn PhoneShortcutSettingsPanel(app: Signal<AppState>) -> Element {
    let shortcuts = use_context::<Shortcuts>();
    let mut query = use_signal(String::new);
    let mut editing = use_signal(|| None::<EditTarget>);
    let mut resetting = use_signal(|| false);
    let mut adding = use_signal(|| false);
    let platform = crate::platform::input::shortcut_platform();
    let map = shortcuts.value.read().clone();
    let unavailable = !*shortcuts.ready.read() || *shortcuts.saving.read();
    let needle = query().trim().to_lowercase();
    let web = try_consume_context::<crate::models::AppPlatform>()
        .unwrap_or(crate::models::AppPlatform::Web)
        == crate::models::AppPlatform::Web;
    let mut visible = settings_catalog(web)
        .copied()
        .filter(|spec| spec.action != ShortcutAction::AddSelection)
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
    visible.sort_by_key(|spec| phone_order(spec.action));

    let groups = {
        ["General", "Navigation", "Chat", "Runtime", "Transcript"]
            .into_iter()
            .map(|group| {
                (
                    group,
                    visible
                        .iter()
                        .copied()
                        .filter(|spec| phone_group(spec.action) == group)
                        .collect::<Vec<_>>(),
                )
            })
            .filter(|(_, rows)| !rows.is_empty())
            .collect::<Vec<_>>()
    };
    let empty = groups.iter().all(|(_, rows)| rows.is_empty());
    rsx! {
        Div { class: "phone-shortcut-toolbar",
        Div { class: "shortcut-search",
            span { class: "shortcut-search-icon", aria_hidden: "true", ShortcutIcon { kind: "search" } }
            Input { class: "shortcut-search-input", r#type: "search", aria_label: "Search keyboard shortcuts", placeholder: "Search keybindings", value: "{query}",
                oninput: move |event: FormEvent| query.set(event.value()),
            }

        }
        Fragment {
            Button { class: "settings-release-action", disabled: unavailable,
                onclick: move |_| adding.set(true),
                ShortcutIcon { kind: "add" } "Add keybinding"
            }
            Button { class: "shortcut-icon-button", r#type: "button", aria_label: "Restore default shortcuts", title: "Restore defaults on this device", disabled: unavailable,
                onclick: move |_| resetting.set(true), ShortcutIcon { kind: "reset" }
            }
        }
        }
        Section { class: "shortcut-list", aria_label: "Keyboard shortcuts on this device", aria_busy: *shortcuts.saving.read(),
            if empty { p { class: "kanto-search-empty", role: "status", "No matching shortcuts." } }
            for (group, rows) in groups {
                h2 { class: "phone-shortcut-group-title", "{group}" }
                Div { class: "phone-shortcut-group",
            for spec in rows {
                Div { key: "{spec.action.id()}", id: "shortcut-{spec.action.id()}", tabindex: "-1", class: "shortcut-setting-row",
                    Div { class: "shortcut-copy",
                        if editable(spec.action) {
                            Button { class: "phone-shortcut-row-edit", disabled: unavailable, aria_label: "Edit {spec.title}",
                                onclick: move |_| editing.set(Some(EditTarget { action: spec.action, index: Some(0), remove: false })),
                                h2 { "{phone_title(spec.action)}" }
                                p { "{phone_when(spec.action)}" }
                            }
                        } else {
                            h2 { "{phone_title(spec.action)}" }
                            p { "{phone_when(spec.action)}" }
                        }
                    }
                    Div { class: "shortcut-bindings",
                        for (index, chord) in map.chords(spec.action, platform).into_iter().enumerate() {
                            Div { key: "{chord.label(platform)}", class: "shortcut-binding",
                                if editable(spec.action) {
                                    Button { class: "phone-shortcut-keys", disabled: unavailable, aria_label: "Edit shortcut for {spec.title}",
                                        onclick: move |_| editing.set(Some(EditTarget { action: spec.action, index: Some(index), remove: false })),
                                        for key in chord.label(platform).split('+') { kbd { class: "shortcut-cap", "{key}" } }
                                    }
                                } else { kbd { class: "shortcut-pill", "{chord.label(platform)}" } }
                                if editable(spec.action) {
                                    Button { class: "shortcut-icon-button phone-shortcut-wide-edit", r#type: "button", aria_label: "Edit {chord.label(platform)} for {spec.title}", title: "Edit shortcut", disabled: unavailable,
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
            }
            }
        p { class: "mt-3 text-xs text-kanto-muted", "Shortcuts pause while typing; Escape stays available." }
        crate::primitives::motion::Presented { open: adding(),
            if adding() {
                Div { class: "phone-shortcut-picker", role: "presentation", onclick: move |_| adding.set(false),
                    onkeydown: move |event: KeyboardEvent| if event.key() == Key::Escape { event.prevent_default(); event.stop_propagation(); adding.set(false); },
                    Section { class: "kanto-dialog", role: "dialog", aria_modal: "true", aria_label: "Add keybinding", onclick: move |event: MouseEvent| event.stop_propagation(),
                        h2 { "Add keybinding" }
                        for spec in settings_catalog(web).filter(|spec| spec.action != ShortcutAction::AddSelection && editable(spec.action)) {
                            Button { class: "phone-shortcut-command", disabled: unavailable || map.chords(spec.action, platform).len() >= MAX_BINDINGS,
                                onclick: { let action = spec.action; move |_| { adding.set(false); editing.set(Some(EditTarget { action, index: None, remove: false })); } },
                                "{phone_title(spec.action)}"
                            }
                        }
                        Button { class: "settings-release-action", autofocus: true, onclick: move |_| adding.set(false), "Cancel" }
                    }
                }
            }
        }
        crate::primitives::motion::Presented { open: editing().is_some(),
        if let Some(target) = editing() {
            PhoneShortcutEditor { key: "{target.action.id()}-{target.index:?}-{target.remove}", target, shortcuts, platform, on_close: move |_| editing.set(None) }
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
fn PhoneShortcutEditor(
    target: EditTarget,
    mut shortcuts: Shortcuts,
    platform: ShortcutPlatform,
    on_close: EventHandler<()>,
) -> Element {
    let mut selected = use_signal(|| target.index);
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
    let title = phone_title(target.action);
    let busy = *shortcuts.saving.read();
    let chords = shortcuts.value.read().chords(target.action, platform);
    rsx! {
        Div { class: "kanto-search-overlay fixed inset-0 z-[6500] grid place-items-center p-3", onclick: move |_| on_close.call(()),
            onkeydown: move |event: KeyboardEvent| if event.key() == Key::Escape { event.prevent_default(); event.stop_propagation(); on_close.call(()); },
            Section { class: "kanto-dialog phone-shortcut-editor", role: "dialog", aria_modal: "true", aria_labelledby: "shortcut-editor-title", aria_describedby: "shortcut-record-help", onclick: move |event: MouseEvent| event.stop_propagation(),
                Div { class: "phone-shortcut-sheet-head",
                    h2 { class: "kanto-dialog-title", id: "shortcut-editor-title", "{title}" }
                    p { class: "mt-2 text-xs text-kanto-muted", id: "shortcut-record-help", "Choose a binding, then press the keys you want." }
                }
                Fragment {
                    Div { class: "phone-shortcut-sheet-bindings",
                        for (index, chord) in chords.iter().enumerate() {
                            Div { class: "shortcut-binding",
                                Button { class: "settings-release-action", aria_pressed: selected() == Some(index), disabled: busy,
                                    onclick: move |_| { selected.set(Some(index)); candidate.set(None); error.set(None); recording.set(true); crate::primitives::focus::request("shortcut-recorder"); },
                                    "{chord.label(platform)}"
                                }
                                Button { class: "settings-release-action", aria_label: "Remove {chord.label(platform)}", disabled: busy,
                                    onclick: move |_| match shortcuts.value.peek().changed(target.action, Some(index), None, platform) {
                                        Ok(next) => { submitted.set(shortcuts.change(next, platform, error)); }
                                        Err(message) => error.set(Some(message)),
                                    }, "Remove"
                                }
                            }
                        }
                        if chords.len() < MAX_BINDINGS {
                            Button { class: "settings-release-action", disabled: busy,
                                onclick: move |_| { selected.set(None); candidate.set(None); error.set(None); recording.set(true); crate::primitives::focus::request("shortcut-recorder"); },
                                "Add shortcut"
                            }
                        }
                    }
                }
                if recording() { Div { id: "shortcut-recorder", class: "shortcut-recorder", tabindex: "0", role: "button", autofocus: true, aria_label: "Record shortcut", aria_describedby: "shortcut-record-help",
                    onkeydown: move |event: KeyboardEvent| {
                        if event.key() == Key::Escape || event.key() == Key::Tab || event.code() == Code::Tab { return; }
                        event.prevent_default();
                        event.stop_propagation();
                        if busy { return; }
                        if let Some(chord) = capture(&event) {
                            submitted.set(false);
                            match shortcuts.value.peek().changed(target.action, selected(), Some(chord.clone()), platform) {
                                Ok(_) => { candidate.set(Some(chord)); error.set(None); }
                                Err(message) => { candidate.set(None); error.set(Some(message)); }
                            }
                        }
                    },
                    kbd { aria_live: "polite", if let Some(chord) = candidate() { "{chord.label(platform)}" } else if selected().is_some() { "Press keys to replace…" } else { "Press keys to add…" } }
                }
                }
                if let Some(message) = error() { p { class: "mt-2 text-xs text-kanto-danger", role: "alert", "{message}" } }
                Div { class: "kanto-dialog-actions",
                    Fragment {
                        Button { class: "settings-release-action phone-shortcut-restore", disabled: busy || !shortcuts.value.read().is_custom(target.action),
                            onclick: move |_| match shortcuts.value.peek().restored(target.action, platform) {
                                Ok(next) => { submitted.set(shortcuts.change(next, platform, error)); }
                                Err(message) => error.set(Some(message)),
                            }, "Restore default"
                        }
                    }
                    Button { class: "kanto-button bg-transparent hover:bg-kanto-hover", onclick: move |_| on_close.call(()), "Cancel" }
                    Button { class: if busy || candidate().is_none() { "kanto-button bg-transparent text-kanto-muted" } else { "kanto-button bg-kanto-primary text-kanto-inverse" }, disabled: busy || candidate().is_none(), onclick: move |_| {
                        let Some(chord) = candidate() else { return; };
                        let next = shortcuts.value.peek().changed(target.action, selected(), Some(chord), platform);
                        match next {
                            Ok(next) => { submitted.set(shortcuts.change(next, platform, error)); }
                            Err(message) => error.set(Some(message)),
                        }
                    }, "Save" }
                }
            }
        }
    }
}

fn phone_order(action: ShortcutAction) -> usize {
    use ShortcutAction::*;
    [
        CommandPalette,
        NewChat,
        ToggleSidebar,
        OpenSettings,
        ShowShortcuts,
        SurfaceClose,
        SearchChats,
        SearchProjects,
        FocusLeft,
        FocusDown,
        FocusUp,
        FocusRight,
        Leader,
        RunStop,
        FocusComposer,
        SelectModel,
        SelectMainAgent,
        SelectThinking,
        ToggleTools,
        ToggleReasoning,
        CopyLastResponse,
    ]
    .iter()
    .position(|candidate| *candidate == action)
    .unwrap_or(usize::MAX)
}
fn phone_group(action: ShortcutAction) -> &'static str {
    use ShortcutAction::*;
    match action {
        CommandPalette | NewChat | ToggleSidebar | OpenSettings | ShowShortcuts => "General",
        SurfaceClose | SearchChats | SearchProjects | FocusLeft | FocusDown | FocusUp
        | FocusRight | Leader => "Navigation",
        RunStop | FocusComposer | AddSelection => "Chat",
        SelectModel | SelectMainAgent | SelectThinking => "Runtime",
        ToggleTools | ToggleReasoning | CopyLastResponse => "Transcript",
        _ => shortcut_spec(action).category,
    }
}
fn phone_title(action: ShortcutAction) -> &'static str {
    use ShortcutAction::*;
    match action {
        CommandPalette => "All commands",
        ToggleSidebar => "Sidebar",
        OpenSettings => "Settings",
        ShowShortcuts => "All shortcuts",
        _ => shortcut_spec(action).title,
    }
}
fn phone_when(action: ShortcutAction) -> &'static str {
    use ShortcutAction::*;
    match action {
        SurfaceClose => "Something is open",
        RunStop => "A run is going",
        CommandPalette | NewChat | ToggleSidebar | OpenSettings | Leader => "Always",
        _ => "Not typing",
    }
}

#[cfg(test)]
mod phone_tests {
    use super::*;

    #[test]
    fn phone_shortcut_editor_offers_existing_bindings_add_remove_and_restore() {
        fn scene() -> Element {
            let shortcuts = crate::features::shortcuts::state();
            rsx! { PhoneShortcutEditor {
                target: EditTarget { action: ShortcutAction::NewChat, index: Some(0), remove: false },
                shortcuts, platform: ShortcutPlatform::WindowsLinux, on_close: |_| {},
            } }
        }
        let mut dom = VirtualDom::new(scene);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(html.contains("phone-shortcut-editor") && html.contains("aria-modal=\"true\""));
        for label in [
            "New chat",
            "Choose a binding",
            "Add shortcut",
            "Remove",
            "Restore default",
            "Press keys to replace…",
            "Cancel",
            "Save",
        ] {
            assert!(html.contains(label), "{label}: {html}");
        }
        assert!(html.contains("id=\"shortcut-recorder\"") && html.contains("Record shortcut"));
    }

    #[test]
    fn leader_shortcut_does_not_capture_until_editing_a_binding() {
        fn scene() -> Element {
            let shortcuts = crate::features::shortcuts::state();
            rsx! { PhoneShortcutEditor {
                target: EditTarget { action: ShortcutAction::Leader, index: Some(0), remove: false },
                shortcuts, platform: ShortcutPlatform::WindowsLinux, on_close: |_| {},
            } }
        }
        let mut dom = VirtualDom::new(scene);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(html.contains("Add shortcut"));
        assert!(!html.contains("Record shortcut"));
    }

    #[test]
    fn settings_phone_shortcuts_group_every_action_once_and_keep_keybinding_controls() {
        fn scene() -> Element {
            let _ = crate::features::shortcuts::state();
            let app = use_signal(AppState::default);
            rsx! { ShortcutSettingsPanel { app, compact: true } }
        }
        let mut dom = VirtualDom::new(scene);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert_eq!(html.matches("class=\"phone-shortcut-group\"").count(), 5);
        let navigation = html.split(">Navigation</h2>").nth(1).unwrap();
        let navigation = navigation.split(">Chat</h2>").next().unwrap();
        let leader = format!("id=\"shortcut-{}\"", ShortcutAction::Leader.id());
        assert_eq!(html.matches(&leader).count(), 1);
        assert!(navigation.contains(&leader));
        for action in [
            ShortcutAction::FocusLeft,
            ShortcutAction::FocusDown,
            ShortcutAction::FocusUp,
            ShortcutAction::FocusRight,
        ] {
            assert!(!html.contains(&format!("id=\"shortcut-{}\"", action.id())));
        }
        for spec in SHORTCUTS
            .iter()
            .filter(|spec| spec.action != ShortcutAction::AddSelection)
        {
            assert_eq!(
                html.matches(&format!("id=\"shortcut-{}\"", spec.action.id()))
                    .count(),
                1
            );
        }
        assert!(html.contains("Edit Leader key"));
        assert!(html.contains("Search keybindings") && html.contains("Add keybinding"));
        assert!(
            html.contains("Restore default shortcuts")
                && html.contains("Edit shortcut for New chat")
        );
        assert!(!html.contains("When Always") && html.contains("Something is open"));
        assert!(html.find(">All commands<").unwrap() < html.find(">New chat<").unwrap());
        assert!(!html.contains("<h1"));
    }
}

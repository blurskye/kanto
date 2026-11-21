//! Phone rows and sheets sharing the editor feature's retained draft and save path.
use super::*;
use crate::{
    features::settings_controls::SettingsChevronIcon,
    primitives::controls::{Fieldset, Section},
};

#[derive(Clone, Copy, PartialEq)]
enum Sheet {
    Editor,
    Shell,
    Language(usize),
    Advanced,
}

#[component]
pub(super) fn PhoneEditorSettings(
    app: Signal<AppState>,
    mut draft: Signal<Option<Draft>>,
    error: Signal<Option<String>>,
    current: bool,
    on_vim: EventHandler<()>,
    children: Element,
) -> Element {
    let mut sheet = use_signal(|| None::<Sheet>);
    let mut was_pending = use_signal(|| false);
    use_effect(move || {
        let value = draft.read();
        let Some(value) = value.as_ref() else {
            return;
        };
        if *was_pending.peek()
            && !value.pending
            && value.value == value.base.preferences.editor
            && error.read().is_none()
        {
            sheet.set(None);
        }
        was_pending.set(value.pending);
    });
    let Some(value) = draft() else {
        return rsx! {};
    };
    let blocked = !current || value.pending || value.composing;
    let dirty = value.value != value.base.preferences.editor;
    let preferences = value.value.clone();
    let title = match sheet() {
        Some(Sheet::Editor) => "External editor".to_owned(),
        Some(Sheet::Shell) => "Shell".to_owned(),
        Some(Sheet::Language(index)) => preferences
            .language_servers
            .get(index)
            .map(|row| {
                if row.language.is_empty() {
                    "Add language".to_owned()
                } else {
                    row.language.clone()
                }
            })
            .unwrap_or_else(|| "Language".to_owned()),
        _ => "Editor settings".to_owned(),
    };
    rsx! {
        Div { class: "phone-editor-settings",
            oncompositionstart: move |_| draft.with_mut(|d| if let Some(d) = d { d.composing = true; d.edited(); }),
            oncompositionend: move |_| draft.with_mut(|d| if let Some(d) = d { d.composing = false; d.edited(); }),
            if !current { p { role: "status", "The machine or session changed. Your edits weren't applied." } }
            if let Some(message) = error() { p { role: "alert", class: "settings-release-error", "{message}" } }
            PhoneEditorRows { preferences, vim: value.base.preferences.editor.vim_mode, blocked,
                on_editor: move |_| sheet.set(Some(Sheet::Editor)),
                on_shell: move |_| sheet.set(Some(Sheet::Shell)), on_vim,
                on_language: move |index| sheet.set(Some(Sheet::Language(index))),
                on_add: move |_| {
                    let index = draft.with_mut(|d| {
                        let d = d.as_mut()?;
                        if d.pending || d.composing || d.value.language_servers.len() >= 32 { return None; }
                        let index = d.value.language_servers.len();
                        d.value.language_servers.push(LanguageServerChoice { language: String::new(), server_id: None, formatting: true, diagnostics: true });
                        d.edited();
                        Some(index)
                    });
                    if let Some(index) = index { sheet.set(Some(Sheet::Language(index))); }
                }
            }
            if sheet().is_none() {
                details { class: "phone-editor-more",
                    summary { "More settings" }
                    Button { class: "settings-release-action", disabled: blocked, onclick: move |_| sheet.set(Some(Sheet::Advanced)), "Language server access" }
                    {children.clone()}
                }
                if dirty { p { role: "status", class: "settings-release-help", "You have unsaved editor changes." } }
            }
            if let Some(open) = sheet() {
                Div { class: "phone-editor-backdrop", onclick: move |_| sheet.set(None),
                    onkeydown: move |event: KeyboardEvent| if event.key() == Key::Escape {
                        event.prevent_default(); event.stop_propagation(); sheet.set(None);
                    },
                    Section { class: "kanto-dialog phone-editor-sheet", role: "dialog", aria_modal: "true", aria_labelledby: "phone-editor-sheet-title",
                        onclick: move |event: MouseEvent| event.stop_propagation(),
                        Div { class: "phone-editor-sheet-head",
                            h2 { id: "phone-editor-sheet-title", "{title}" }
                            Button { class: "settings-release-action", autofocus: true, onclick: move |_| sheet.set(None), "Close" }
                        }
                        Fieldset { class: "phone-editor-sheet-fields", disabled: !current || value.pending,
                            match open {
                                Sheet::Editor | Sheet::Shell => rsx! {
                                    PhoneCommandFields { label: if open == Sheet::Shell { "Shell" } else { "External editor" }, shell: open == Sheet::Shell,
                                        value: if open == Sheet::Shell { value.value.shell.clone() } else { value.value.external_editor.clone() }, draft, compact: true }
                                    p { class: "settings-release-help", if open == Sheet::Shell { "New terminals use this. Running terminals are not restarted." } else { "Graphical editors need a wait option, like code --wait." } }
                                },
                                Sheet::Language(index) => rsx! {
                                    if let Some(row) = value.value.language_servers.get(index) {
                                        PhoneLanguageChoiceRow { index, row: row.clone(), draft, compact: true }
                                        p { class: "settings-release-help", "Leave the server empty to turn this language off." }
                                    }
                                },
                                Sheet::Advanced => rsx! {
                                    label { class: "settings-release-switch-row", span { "Code tools for the agent" }
                                        Input { r#type: "checkbox", role: "switch", checked: value.value.code_tools, disabled: blocked,
                                            onchange: move |_| draft.with_mut(|d| if let Some(d) = d { d.value.code_tools = !d.value.code_tools; d.edited(); }) }
                                    }
                                    p { class: "settings-release-help", "Lets the agent use the language servers below. Requires unrestricted access. Takes effect for new runs." }
                                    label { class: "settings-release-switch-row", span { "Format files after agent edits" }
                                        Input { r#type: "checkbox", role: "switch", checked: value.value.format_after_edits, disabled: blocked,
                                            onchange: move |_| draft.with_mut(|d| if let Some(d) = d { d.value.format_after_edits = !d.value.format_after_edits; d.edited(); }) }
                                    }
                                    LanguageServerTrust { app, draft, error }
                                },
                            }
                        }
                        if let Some(message) = error() { p { role: "alert", class: "settings-release-error", "{message}" } }
                        Div { class: "phone-editor-sheet-foot", {children} }
                    }
                }
            }
        }
    }
}

#[component]
fn PhoneEditorRows(
    preferences: EditorPreferences,
    vim: bool,
    blocked: bool,
    on_editor: EventHandler<()>,
    on_shell: EventHandler<()>,
    on_vim: EventHandler<()>,
    on_language: EventHandler<usize>,
    on_add: EventHandler<()>,
) -> Element {
    rsx! {
        Section { class: "phone-settings-section", aria_label: "Editor",
            h2 { "Editor" }
            Div { class: "phone-settings-card",
                ProgramRow { title: "External editor", description: preferences.external_editor.as_ref().map(|command| command.executable.clone()).unwrap_or_else(|| "Built-in editor".into()), blocked, onclick: on_editor }
                label { class: "settings-release-switch-row", span { "Vim keys" small { "In the terminal editor" } }
                    Input { r#type: "checkbox", role: "switch", checked: vim, disabled: blocked, onchange: move |_| on_vim.call(()) }
                }
            }
        }
        Section { class: "phone-settings-section", aria_label: "Terminal",
            h2 { "Terminal" }
            Div { class: "phone-settings-card",
                ProgramRow { title: "Shell", description: preferences.shell.as_ref().map(|command| command.executable.clone()).unwrap_or_else(|| "System default".into()), blocked, onclick: on_shell }
            }
        }
        Section { class: "phone-settings-section", aria_label: "Language servers",
            Div { class: "phone-editor-section-head",
                h2 { "Language servers" }
                Button { class: "settings-release-action", disabled: blocked || preferences.language_servers.len() >= 32, onclick: move |_| on_add.call(()), span { aria_hidden: "true", "+" } "Add language" }
            }
            Div { class: "phone-settings-card",
                if preferences.language_servers.is_empty() { p { class: "phone-editor-empty", "Using the default for each language" } }
                for (index, row) in preferences.language_servers.iter().enumerate() {
                    ProgramRow { title: row.language.clone(), description: row.server_id.clone().unwrap_or_else(|| "Off".into()), blocked, onclick: move |_| on_language.call(index) }
                }
            }
        }
    }
}

#[component]
fn ProgramRow(
    title: String,
    description: String,
    blocked: bool,
    onclick: EventHandler<()>,
) -> Element {
    rsx! { Button { class: "phone-editor-row", disabled: blocked, onclick: move |_| onclick.call(()),
        span { strong { "{title}" } small { "{description}" } }
        SettingsChevronIcon {}
    } }
}

#[component]
fn PhoneCommandFields(
    label: String,
    shell: bool,
    value: Option<EditorCommand>,
    mut draft: Signal<Option<Draft>>,
    #[props(default)] compact: bool,
) -> Element {
    let command = value.unwrap_or(EditorCommand {
        executable: String::new(),
        arguments: Vec::new(),
    });
    rsx! { Div { class: "grid gap-2",
        label { if compact { "Program" } else { "{label} executable (empty = inherit)" } Input { class: "kanto-field", value: command.executable, oninput: move |e: FormEvent| draft.with_mut(|d| if let Some(d) = d {
            let target = if shell { &mut d.value.shell } else { &mut d.value.external_editor };
            if e.value().is_empty() { *target = None; } else { target.get_or_insert(EditorCommand { executable: String::new(), arguments: Vec::new() }).executable = e.value(); } d.edited();
        }) } }
        label { if compact { "Arguments, one per line" } else { "Arguments · one exact argument per line" } Textarea { class: "kanto-field", value: command.arguments.join("\n"), oninput: move |e: FormEvent| draft.with_mut(|d| if let Some(d) = d {
            let target = if shell { &mut d.value.shell } else { &mut d.value.external_editor };
            if let Some(command) = target { let text = e.value(); command.arguments = if text.is_empty() { Vec::new() } else { text.split('\n').map(str::to_owned).collect() }; } d.edited();
        }) } }
    } }
}
#[component]
fn PhoneLanguageChoiceRow(
    index: usize,
    row: LanguageServerChoice,
    mut draft: Signal<Option<Draft>>,
    #[props(default)] compact: bool,
) -> Element {
    rsx! { Div { class: "grid gap-2",
        label { class: "grid gap-1", span { "Language" }
            Input { class: "kanto-field", value: row.language, oninput: move |e: FormEvent| draft.with_mut(|d| if let Some(d) = d { if let Some(row) = d.value.language_servers.get_mut(index) { row.language = e.value(); d.edited(); } }) }
        }
        label { class: "grid gap-1", span { if compact { "Server" } else { "Language server ID" } }
            Input { class: "kanto-field", value: row.server_id.unwrap_or_default(), oninput: move |e: FormEvent| draft.with_mut(|d| if let Some(d) = d { if let Some(row) = d.value.language_servers.get_mut(index) { row.server_id = (!e.value().is_empty()).then(|| e.value()); d.edited(); } }) }
        }
        if compact {
            label { class: "settings-release-switch-row", span { "Formatting" }
                Input { r#type: "checkbox", role: "switch", checked: row.formatting, onchange: move |_| draft.with_mut(|d| if let Some(d) = d { if let Some(row) = d.value.language_servers.get_mut(index) { row.formatting = !row.formatting; d.edited(); } }) }
            }
        }
        label { class: "settings-release-switch-row", span { if compact { "Diagnostics" } else { "Errors and warnings" } }
            Input { r#type: "checkbox", role: compact.then_some("switch"), checked: row.diagnostics, onchange: move |_| draft.with_mut(|d| if let Some(d) = d { if let Some(row) = d.value.language_servers.get_mut(index) { row.diagnostics = !row.diagnostics; d.edited(); } }) }
        }
        Button { class: "kanto-button", r#type: "button", onclick: move |_| draft.with_mut(|d| if let Some(d) = d { if index < d.value.language_servers.len() { d.value.language_servers.remove(index); d.edited(); } }), "Remove" }
    } }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene(preferences: EditorPreferences) -> Element {
        rsx! { PhoneEditorRows { preferences, vim: false, blocked: false, on_editor: |_| {}, on_shell: |_| {}, on_vim: |_| {}, on_language: |_| {}, on_add: |_| {} } }
    }

    #[test]
    fn phone_settings_editor_uses_grouped_rows_and_the_real_default_values() {
        let mut dom = VirtualDom::new_with_props(scene, EditorPreferences::default());
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        for label in [
            "External editor",
            "Built-in editor",
            "Vim keys",
            "In the terminal editor",
            "Shell",
            "System default",
            "Language servers",
            "Add language",
            "Using the default for each language",
        ] {
            assert!(html.contains(label), "{label}: {html}");
        }
        assert_eq!(html.matches("class=\"phone-settings-card\"").count(), 3);
        assert!(!html.contains("textarea") && !html.contains("executable"));
    }

    #[test]
    fn phone_settings_editor_displays_saved_programs_and_language_overrides() {
        let mut preferences = EditorPreferences::default();
        preferences.external_editor = Some(EditorCommand {
            executable: "code".into(),
            arguments: vec!["--wait".into()],
        });
        preferences.shell = Some(EditorCommand {
            executable: "/bin/zsh".into(),
            arguments: vec![],
        });
        preferences.language_servers.push(LanguageServerChoice {
            language: "rust".into(),
            server_id: Some("rust-analyzer".into()),
            formatting: true,
            diagnostics: true,
        });
        let mut dom = VirtualDom::new_with_props(scene, preferences);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        for label in [">code<", ">/bin/zsh<", ">rust<", ">rust-analyzer<"] {
            assert!(html.contains(label), "{html}");
        }
        assert!(!html.contains("Using the default for each language"));
    }
}

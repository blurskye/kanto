//! Wide Editor & terminal page: rows that save as soon as they change, and
//! dialogs for a custom program and for one language's server.
use super::*;
use crate::{
    components::shared::dropdown::{Dropdown, DropdownOption},
    features::{
        settings::kit::{SkCard, SkIcon, SkPage, SkRow, SkSection, SkSwitch},
        settings_controls::SettingsModal,
    },
};

/// Editors offered by name. The known graphical ones open with `--wait`, so
/// Kanto waits for the file to close.
const EDITORS: [(&str, &str); 4] = [
    ("builtin", "Built-in"),
    ("code", "VS Code"),
    ("zed", "Zed"),
    ("custom", "Custom…"),
];

/// Language ids as the language servers name them, the name shown, and the
/// usual server for each.
pub(super) const LANGUAGES: [(&str, &str, &str); 24] = [
    ("typescript", "TypeScript", "typescript-language-server"),
    ("javascript", "JavaScript", "typescript-language-server"),
    ("python", "Python", "pyright"),
    ("rust", "Rust", "rust-analyzer"),
    ("go", "Go", "gopls"),
    ("c", "C", "clangd"),
    ("cpp", "C++", "clangd"),
    ("java", "Java", "jdtls"),
    ("kotlin", "Kotlin", "kotlin-language-server"),
    ("swift", "Swift", "sourcekit-lsp"),
    ("ruby", "Ruby", "solargraph"),
    ("php", "PHP", "intelephense"),
    ("csharp", "C#", "omnisharp"),
    ("lua", "Lua", "lua-language-server"),
    ("zig", "Zig", "zls"),
    ("haskell", "Haskell", "haskell-language-server"),
    ("elixir", "Elixir", "elixir-ls"),
    ("svelte", "Svelte", "svelteserver"),
    ("html", "HTML", "vscode-html-language-server"),
    ("css", "CSS", "vscode-css-language-server"),
    ("json", "JSON", "vscode-json-language-server"),
    ("yaml", "YAML", "yaml-language-server"),
    ("markdown", "Markdown", "marksman"),
    ("sql", "SQL", "sqls"),
];

/// The name a language row is shown with.
pub(super) fn language_name(id: &str) -> String {
    LANGUAGES
        .iter()
        .find(|(known, _, _)| known.eq_ignore_ascii_case(id))
        .map(|(_, name, _)| (*name).to_owned())
        .unwrap_or_else(|| id.to_owned())
}

fn usual_server(id: &str) -> Option<&'static str> {
    LANGUAGES
        .iter()
        .find(|(known, _, _)| known.eq_ignore_ascii_case(id))
        .map(|(_, _, server)| *server)
}

/// Which editor menu entry the saved editor is.
pub(super) fn editor_kind(editor: Option<&EditorCommand>) -> &'static str {
    match editor.map(|command| command.executable.as_str()) {
        None => "builtin",
        Some("code") => "code",
        Some("zed") => "zed",
        Some(_) => "custom",
    }
}

fn one_line(command: &EditorCommand) -> String {
    std::iter::once(command.executable.as_str())
        .chain(command.arguments.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Clone, Copy, PartialEq)]
enum Program {
    Editor,
    Shell,
}

#[component]
pub(super) fn EditorPage(
    app: Signal<AppState>,
    draft: Signal<Option<Draft>>,
    error: Signal<Option<String>>,
    current: bool,
    // Saves the form; `Some` saves only the Vim switch.
    on_save: Callback<Option<bool>>,
    actions: Element,
    show_actions: bool,
) -> Element {
    let mut draft = draft;
    let mut program = use_signal(|| None::<Program>);
    let mut language = use_signal(|| None::<usize>);
    let Some(value) = draft() else {
        return rsx! {};
    };
    let blocked = !current || value.pending || value.composing;
    let saved = value.base.preferences.editor.clone();
    let kind = editor_kind(saved.external_editor.as_ref());
    let mut edit = move |change: Box<dyn FnOnce(&mut EditorPreferences)>| {
        draft.with_mut(|d| {
            if let Some(d) = d {
                change(&mut d.value);
                d.edited();
            }
        });
        on_save.call(None);
    };
    let options: Vec<DropdownOption> = EDITORS
        .iter()
        .map(|(value, label)| DropdownOption {
            value: (*value).to_owned(),
            label: (*label).to_owned(),
        })
        .collect();
    let custom = saved
        .external_editor
        .as_ref()
        .map(one_line)
        .unwrap_or_default();
    let shell = saved
        .shell
        .as_ref()
        .map(|command| command.executable.clone())
        .unwrap_or_else(|| "System default".to_owned());
    let vim = saved.vim_mode;
    let count = value.value.language_servers.len();
    rsx! {
        style { dangerous_inner_html: crate::features::permissions_settings::TOOLS_CSS }
        SkPage { label: "Editor and terminal",
            if !current { p { class: "sk-alert", role: "alert", "The machine changed. Your edits weren't applied." } }
            if let Some(message) = error() { p { class: "sk-alert", role: "alert", "{message}" } }
            if show_actions { div { {actions} } }
            SkSection { title: "Editor",
                SkCard {
                    SkRow { title: "Editor",
                        end: rsx! { div { class: "sk-control-narrow",
                            Dropdown { aria_label: "Editor", value: kind.to_owned(), options,
                                on_change: move |picked: String| {
                                    if blocked { return; }
                                    match picked.as_str() {
                                        "custom" => program.set(Some(Program::Editor)),
                                        "builtin" => edit(Box::new(|v| v.external_editor = None)),
                                        name => {
                                            let name = name.to_owned();
                                            edit(Box::new(move |v| v.external_editor = Some(EditorCommand { executable: name, arguments: vec!["--wait".into()] })));
                                        }
                                    }
                                } }
                        } }
                    }
                    if kind == "custom" {
                        SkRow { title: "Command", meta: custom, onclick: move |_| if !blocked { program.set(Some(Program::Editor)) } }
                    }
                    SkRow { title: "Vim keys",
                        end: rsx! { SkSwitch { label: "Vim keys", value: vim, disabled: blocked, on_change: move |on: bool| on_save.call(Some(on)) } }
                    }
                }
            }
            SkSection { title: "Terminal",
                SkCard {
                    SkRow { title: "Shell", meta: shell, onclick: move |_| if !blocked { program.set(Some(Program::Shell)) } }
                }
            }
            SkSection { title: "Language servers",
                actions: rsx! {
                    Button { r#type: "button", class: "sk-btn", disabled: blocked || count >= 32,
                        onclick: move |_| language.set(Some(count)),
                        SkIcon { name: "plus", size: 14 } "Add language" }
                },
                SkCard {
                    for (index, row) in value.value.language_servers.iter().enumerate() {
                        SkRow { key: "{row.language}", title: language_name(&row.language), meta: row.server_id.clone().unwrap_or_default(),
                            onclick: move |_| if !blocked { language.set(Some(index)) },
                            end: rsx! {
                                if row.server_id.is_none() { span { class: "sk-chip", "Off" } }
                                SkIcon { name: "right", size: 15 }
                            }
                        }
                    }
                    if value.value.language_servers.is_empty() { div { class: "sk-empty", "No overrides" } }
                    FoundServers { app, draft, error }
                }
            }
            SkSection { title: "Agent",
                SkCard {
                    SkRow { title: "Code tools for the agent",
                        end: rsx! { SkSwitch { label: "Code tools for the agent", value: saved.code_tools, disabled: blocked,
                            on_change: move |on: bool| edit(Box::new(move |v| v.code_tools = on)) } }
                    }
                    SkRow { title: "Format files after agent edits",
                        end: rsx! { SkSwitch { label: "Format files after agent edits", value: saved.format_after_edits, disabled: blocked,
                            on_change: move |on: bool| edit(Box::new(move |v| v.format_after_edits = on)) } }
                    }
                }
            }
        }
        if let Some(kind) = program() {
            ProgramModal { kind, blocked, value: if kind == Program::Editor { saved.external_editor.clone() } else { saved.shell.clone() },
                on_close: move |_| program.set(None),
                on_save: move |next: Option<EditorCommand>| {
                    program.set(None);
                    edit(Box::new(move |v| if kind == Program::Editor { v.external_editor = next } else { v.shell = next }));
                } }
        }
        if let Some(index) = language() {
            LanguageModal { index, blocked, rows: value.value.language_servers.clone(),
                on_close: move |_| language.set(None),
                on_save: move |rows: Vec<LanguageServerChoice>| {
                    language.set(None);
                    edit(Box::new(move |v| v.language_servers = rows));
                } }
        }
    }
}

#[component]
fn ProgramModal(
    kind: Program,
    blocked: bool,
    value: Option<EditorCommand>,
    on_close: EventHandler<()>,
    on_save: EventHandler<Option<EditorCommand>>,
) -> Element {
    let initial = value.clone();
    let mut name = use_signal(|| {
        initial
            .as_ref()
            .map(|c| c.executable.clone())
            .unwrap_or_default()
    });
    let mut arguments = use_signal(|| {
        value
            .as_ref()
            .map(|c| c.arguments.join(" "))
            .unwrap_or_default()
    });
    let editor = kind == Program::Editor;
    rsx! {
        SettingsModal { title: if editor { "Custom editor" } else { "Shell" }, open: true, on_close: move |_| on_close.call(()),
            footer: rsx! {
                span { class: "settings-modal-grow" }
                Button { r#type: "button", class: "sk-btn", onclick: move |_| on_close.call(()), "Cancel" }
                Button { r#type: "button", class: "sk-btn primary", disabled: blocked,
                    onclick: move |_| {
                        let executable = name().trim().to_owned();
                        on_save.call((!executable.is_empty()).then(|| EditorCommand {
                            executable,
                            arguments: arguments().split_whitespace().map(str::to_owned).collect(),
                        }));
                    }, "Save" }
            },
            div { class: "sk-form",
                label { class: "sk-field", span { "Program" }
                    Input { class: "sk-input mono", placeholder: if editor { "code" } else { "/bin/zsh" }, autofocus: true, value: name(), oninput: move |e: FormEvent| name.set(e.value()) } }
                label { class: "sk-field", span { "Arguments" }
                    Input { class: "sk-input mono", placeholder: if editor { "--wait" } else { "-l" }, value: arguments(), oninput: move |e: FormEvent| arguments.set(e.value()) } }
            }
        }
    }
}

/// The Language menu: the known languages, with one not on the list first
/// when the row already names it. Adding leaves out languages already added.
pub(super) fn language_options(
    rows: &[LanguageServerChoice],
    index: usize,
    chosen: &str,
) -> Vec<DropdownOption> {
    let adding = index >= rows.len();
    let own =
        (!chosen.is_empty() && !LANGUAGES.iter().any(|(id, _, _)| *id == chosen)).then(|| {
            DropdownOption {
                value: chosen.to_owned(),
                label: chosen.to_owned(),
            }
        });
    own.into_iter()
        .chain(
            LANGUAGES
                .iter()
                .filter(|(id, _, _)| {
                    !adding || !rows.iter().any(|row| row.language.eq_ignore_ascii_case(id))
                })
                .map(|(id, name, _)| DropdownOption {
                    value: (*id).to_owned(),
                    label: (*name).to_owned(),
                }),
        )
        .collect()
}

#[component]
fn LanguageModal(
    index: usize,
    blocked: bool,
    rows: Vec<LanguageServerChoice>,
    on_close: EventHandler<()>,
    on_save: EventHandler<Vec<LanguageServerChoice>>,
) -> Element {
    let existing = rows.get(index).cloned();
    let adding = existing.is_none();
    let mut row = use_signal(|| {
        existing.clone().unwrap_or(LanguageServerChoice {
            language: String::new(),
            server_id: None,
            formatting: true,
            diagnostics: true,
        })
    });
    let mut problem = use_signal(|| None::<&'static str>);
    let options = language_options(&rows, index, &row().language);
    let title = existing
        .as_ref()
        .map(|r| language_name(&r.language))
        .unwrap_or_else(|| "Add language".to_owned());
    let save_rows = rows.clone();
    let remove_rows = rows.clone();
    rsx! {
        SettingsModal { title, open: true, on_close: move |_| on_close.call(()),
            footer: rsx! {
                if !adding {
                    Button { r#type: "button", class: "sk-btn danger", disabled: blocked,
                        onclick: move |_| { let mut rows = remove_rows.clone(); rows.remove(index); on_save.call(rows); }, "Remove" }
                }
                span { class: "settings-modal-grow" }
                Button { r#type: "button", class: "sk-btn", onclick: move |_| on_close.call(()), "Cancel" }
                Button { r#type: "button", class: "sk-btn primary", disabled: blocked,
                    onclick: move |_| {
                        let mut next = row();
                        next.language = next.language.trim().to_owned();
                        next.server_id = next.server_id.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
                        if next.language.is_empty() { problem.set(Some("Choose a language.")); return; }
                        if save_rows.iter().enumerate().any(|(at, r)| at != index && r.language.eq_ignore_ascii_case(&next.language)) {
                            problem.set(Some("That language is already set up.")); return;
                        }
                        let mut rows = save_rows.clone();
                        if index < rows.len() { rows[index] = next; } else { rows.push(next); }
                        on_save.call(rows);
                    }, if adding { "Add" } else { "Save" } }
            },
            div { class: "sk-form",
                div { class: "sk-grid",
                    div { class: "sk-field", span { "Language" }
                        Dropdown { aria_label: "Language", searchable: true, placeholder: "Choose", value: row().language, options,
                            on_change: move |picked: String| {
                                let was = usual_server(&row.peek().language);
                                let mut next = row();
                                let keep = next.server_id.as_deref().is_some_and(|s| !s.is_empty() && Some(s) != was);
                                if adding && !keep { next.server_id = usual_server(&picked).map(str::to_owned); }
                                next.language = picked;
                                row.set(next);
                            } }
                    }
                    label { class: "sk-field", span { "Server" }
                        Input { class: "sk-input mono", placeholder: "Off if empty", value: row().server_id.unwrap_or_default(),
                            oninput: move |e: FormEvent| row.write().server_id = Some(e.value()) }
                    }
                }
                div { class: "sk-inline", span { "Formatting" }
                    SkSwitch { label: "Formatting", value: row().formatting, on_change: move |on: bool| row.write().formatting = on } }
                div { class: "sk-inline", span { "Diagnostics" }
                    SkSwitch { label: "Diagnostics", value: row().diagnostics, on_change: move |on: bool| row.write().diagnostics = on } }
                if let Some(message) = problem() { p { class: "sk-alert", role: "alert", "{message}" } }
            }
        }
    }
}

/// Servers found on the computer Kanto runs on that are not set up yet. Kanto
/// only runs a server after it is set up, so each gets a Set up button.
#[component]
fn FoundServers(
    app: Signal<AppState>,
    draft: Signal<Option<Draft>>,
    error: Signal<Option<String>>,
) -> Element {
    let source = use_hook(move || {
        super::super::settings_services::RequestOwner::runtime(run_view::capture(app))
    });
    let trusted = use_signal(Vec::<TrustedServerView>::new);
    let mut found = use_signal(Vec::<KnownLspServer>::new);
    let status = use_signal(|| None::<String>);
    let busy = use_signal(|| false);
    let signals = TrustSignals {
        app,
        draft,
        error,
        trusted,
        status,
        busy,
    };
    let load_source = source.clone();
    use_effect(move || {
        let source = load_source.clone();
        spawn(async move {
            let listed = async {
                source.revalidate().await?;
                let endpoint = source.endpoint()?;
                let servers = endpoint.trusted_language_servers().await?;
                let known = endpoint.known_language_servers().await?;
                Ok::<_, kanto_client::connection::ClientError>((servers, known))
            }
            .await;
            if let Ok((servers, known)) = listed {
                let mut trusted = signals.trusted;
                trusted.set(servers);
                found.set(known);
            }
        });
    });
    let current = source.current();
    let waiting: Vec<KnownLspServer> = found()
        .into_iter()
        .filter(|server| {
            server.path.is_some() && !trusted().iter().any(|view| view.id == server.id)
        })
        .collect();
    rsx! {
        for server in waiting {
            SkRow { key: "found-{server.id}", title: server.id.clone(), meta: format!("Found for {}", language_name(&server.language_id)),
                end: rsx! {
                    Button { r#type: "button", class: "sk-btn", disabled: !current || busy(),
                        onclick: { let source = source.clone(); let server = server.clone(); move |_| set_up(signals, source.clone(), server.clone()) },
                        "Set up" }
                } }
        }
        if let Some(message) = status() { p { class: "sk-note", role: "status", "{message}" } }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(configuration: Configuration) -> String {
        fn scene(configuration: Configuration) -> Element {
            let app = use_signal(AppState::default);
            let draft = use_signal(|| Some(Draft::new(configuration.clone())));
            let error = use_signal(|| None::<String>);
            let on_save = use_callback(|_: Option<bool>| {});
            rsx! { EditorPage { app, draft, error, current: true, on_save, actions: rsx! {}, show_actions: false } }
        }
        let mut dom = VirtualDom::new_with_props(scene, configuration);
        dom.rebuild_in_place();
        dioxus::ssr::render(&dom)
    }

    #[test]
    fn editor_settings_page_shows_editor_terminal_and_language_rows() {
        let mut configuration = Configuration {
            revision: 1,
            ..Default::default()
        };
        configuration.preferences.editor.language_servers = vec![
            LanguageServerChoice {
                language: "rust".into(),
                server_id: Some("rust-analyzer".into()),
                formatting: true,
                diagnostics: true,
            },
            LanguageServerChoice {
                language: "python".into(),
                server_id: None,
                formatting: true,
                diagnostics: true,
            },
        ];
        let html = page(configuration);
        for text in [
            "Editor",
            "Built-in",
            "Vim keys",
            "Terminal",
            "Shell",
            "System default",
            "Language servers",
            "Add language",
            "Rust",
            "rust-analyzer",
            "Python",
            "Code tools for the agent",
            "Format files after agent edits",
        ] {
            assert!(html.contains(text), "missing {text}: {html}");
        }
        assert_eq!(html.matches(">Off<").count(), 1, "{html}");
        assert!(!html.contains("<select") && !html.contains("No overrides"));
        assert!(!html.contains(">Command<"));
    }

    #[test]
    fn editor_settings_custom_editor_shows_its_command_row() {
        let mut configuration = Configuration::default();
        configuration.preferences.editor.external_editor = Some(EditorCommand {
            executable: "nvim-qt".into(),
            arguments: vec!["--nofork".into()],
        });
        let html = page(configuration);
        assert!(html.contains(">Command<") && html.contains("nvim-qt --nofork"));
        assert!(html.contains("No overrides"));
    }

    #[test]
    fn editor_settings_menus_name_known_editors_and_languages() {
        let code = EditorCommand {
            executable: "code".into(),
            arguments: vec!["--wait".into()],
        };
        assert_eq!(editor_kind(None), "builtin");
        assert_eq!(editor_kind(Some(&code)), "code");
        let rows = vec![LanguageServerChoice {
            language: "rust".into(),
            server_id: None,
            formatting: true,
            diagnostics: true,
        }];
        let adding = language_options(&rows, 1, "");
        assert!(!adding.iter().any(|o| o.value == "rust"));
        assert!(adding.iter().any(|o| o.value == "cpp" && o.label == "C++"));
        let editing = language_options(&rows, 0, "rust");
        assert!(editing.iter().any(|o| o.value == "rust"));
        let own = language_options(&rows, 0, "nix");
        assert_eq!(own[0].value, "nix");
        assert_eq!(language_name("nix"), "nix");
        assert_eq!(language_name("csharp"), "C#");
    }
}

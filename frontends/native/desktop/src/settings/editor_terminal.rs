//! Editor & terminal: the terminal editor's keys, the editor and shell commands the app runs, whether
//! the agent's edits are checked and formatted, and the language servers it may use. Saves publish the
//! whole revisioned configuration, as the Agents page does.

use super::language_servers::{registration, server_state, ServerState};
use super::layout::{
    alert, card, compact_row, compact_section, fact_row, input_at, labelled, note, outline_button,
    run, select, switch, tall_box,
};
use super::models::retry_read;
use crate::composer::input::{InputEvent, TextInput};
use crate::session::Session;
use crate::theme::{px, Theme};
use gpui::{
    div, prelude::*, AnyElement, App, ClickEvent, Context, Div, Entity, Render, Subscription,
    Window,
};
use kanto_client::configuration::ConfigurationConnection;
use kanto_client::projects::language::LanguageConnection;
use kanto_contracts::configuration::{
    AppPreferences, Configuration, EditorCommand, EditorPreferences, LanguageServerChoice,
};
use kanto_contracts::lsp::KnownLspServer;
use kanto_contracts::projects::language::TrustedServerView;

/// Most language servers one configuration holds.
const MAX_LANGUAGES: usize = 32;
const SAVE_ERROR: &str = "Couldn't save the editor settings. Try again.";
const TRUST_ERROR: &str = "Couldn't set up the language server. Try again.";

/// The inputs for one command: the program, and its arguments one per line.
struct CommandInputs {
    executable: Entity<TextInput>,
    arguments: Entity<TextInput>,
}

/// One trusted language server. Its inputs hold the text until a save.
struct LanguageRow {
    id: u64,
    language: Entity<TextInput>,
    server_id: Entity<TextInput>,
    _server_changes: Subscription,
    formatting: bool,
    diagnostics: bool,
}

/// The editor and terminal settings page.
#[cfg(test)]
mod tests;

#[derive(Clone, Copy)]
enum EditorDialog {
    Editor,
    Shell,
    Language(u64),
}

pub struct EditorTerminalPage {
    session: Session,
    dialog: Option<EditorDialog>,
    focus: gpui::FocusHandle,
    focus_pending: bool,
    choosing_editor: bool,
    /// The configuration as saved. Its revision is the one a save must name.
    saved: Option<Configuration>,
    busy: bool,
    message: Option<&'static str>,
    trust_error: Option<(u64, String, bool)>,
    vim_mode: bool,
    code_tools: bool,
    format_after_edits: bool,
    external_editor: CommandInputs,
    shell: CommandInputs,
    languages: Vec<LanguageRow>,
    /// The language servers the daemon can run.
    servers: Vec<TrustedServerView>,
    /// The servers the daemon knows, each with its path on the daemon's machine when installed.
    known: Vec<KnownLspServer>,
    next_row: u64,
}

impl EditorTerminalPage {
    /// Reads the page's daemon data again. The settings window calls this each time the page opens.
    pub fn on_open(&mut self, cx: &mut Context<Self>) {
        self.reload(cx);
    }

    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        let external_editor = command_inputs(cx);
        let shell = command_inputs(cx);
        Self {
            session,
            dialog: None,
            focus: cx.focus_handle(),
            focus_pending: false,
            choosing_editor: false,
            saved: None,
            busy: false,
            message: None,
            trust_error: None,
            vim_mode: false,
            code_tools: false,
            format_after_edits: false,
            external_editor,
            shell,
            languages: Vec::new(),
            servers: Vec::new(),
            known: Vec::new(),
            next_row: 0,
        }
    }

    /// Reads the saved configuration, and shows its editor settings.
    fn reload(&mut self, cx: &mut Context<Self>) {
        self.reload_servers(cx);
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                retry_read(|| connection.load_configuration())
                    .await
                    .map_err(|_| String::new())
            },
            |page, result, cx| {
                if let Ok(configuration) = result {
                    page.show(configuration, cx);
                    cx.notify();
                }
            },
        );
    }

    /// Reads which language servers the daemon can run, so each row can show its state.
    fn reload_servers(&mut self, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                let (trusted, known) = futures_util::join!(
                    retry_read(|| connection.trusted_language_servers()),
                    retry_read(|| connection.known_language_servers()),
                );
                Ok((trusted.ok(), known.ok()))
            },
            |page, result, cx| {
                let (trusted, known) = result.unwrap_or_default();
                page.apply_servers(trusted, known);
                cx.notify();
            },
        );
    }

    fn apply_servers(
        &mut self,
        trusted: Option<Vec<TrustedServerView>>,
        known: Option<Vec<KnownLspServer>>,
    ) {
        if let Some(trusted) = trusted {
            self.servers = trusted;
        }
        if let Some(known) = known {
            self.known = known;
        }
    }

    /// Shows a configuration's editor settings unless the controls hold unsaved edits. Then the edits
    /// and their original saved revision stay together.
    fn show(&mut self, configuration: Configuration, cx: &mut Context<Self>) {
        let edited = match &self.saved {
            Some(saved) => !self.matches_saved(saved, cx),
            None => false,
        };
        if !edited {
            self.show_saved(configuration, cx);
        }
    }

    /// Whether the controls still show the saved configuration's editor settings.
    fn matches_saved(&self, saved: &Configuration, cx: &Context<Self>) -> bool {
        let editor = &saved.preferences.editor;
        self.vim_mode == editor.vim_mode
            && self.code_tools == editor.code_tools
            && self.format_after_edits == editor.format_after_edits
            && read_command(&self.external_editor, cx) == editor.external_editor
            && read_command(&self.shell, cx) == editor.shell
            && self.languages.len() == editor.language_servers.len()
            && self
                .languages
                .iter()
                .zip(&editor.language_servers)
                .all(|(row, choice)| {
                    row.language.read(cx).text() == choice.language
                        && row.server_id.read(cx).text()
                            == choice.server_id.as_deref().unwrap_or("")
                        && row.formatting == choice.formatting
                        && row.diagnostics == choice.diagnostics
                })
    }

    /// Puts a configuration's editor settings into the controls, and keeps it as the saved one.
    fn show_saved(&mut self, configuration: Configuration, cx: &mut Context<Self>) {
        let editor = configuration.preferences.editor.clone();
        self.vim_mode = editor.vim_mode;
        self.code_tools = editor.code_tools;
        self.format_after_edits = editor.format_after_edits;
        set_command(&self.external_editor, editor.external_editor.as_ref(), cx);
        set_command(&self.shell, editor.shell.as_ref(), cx);
        let mut languages = Vec::new();
        for choice in &editor.language_servers {
            let id = self.next_row;
            self.next_row += 1;
            let language = cx.new(|cx| TextInput::new(cx, "Language", false, false));
            language.update(cx, |input, cx| input.set_text(&choice.language, cx));
            let server_id = cx.new(|cx| TextInput::new(cx, "Server", false, false));
            let _server_changes = watch_server_input(&server_id, cx);
            server_id.update(cx, |input, cx| {
                input.set_text(choice.server_id.as_deref().unwrap_or(""), cx)
            });
            languages.push(LanguageRow {
                id,
                language,
                server_id,
                _server_changes,
                formatting: choice.formatting,
                diagnostics: choice.diagnostics,
            });
        }
        self.languages = languages;
        self.saved = Some(configuration);
    }

    /// Checks the controls, then publishes the whole configuration under the revision it was read at.
    fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(saved) = self.saved.clone() else {
            return;
        };
        let mut language_servers = Vec::new();
        for row in &self.languages {
            let language = row.language.read(cx).text().trim().to_owned();
            let server_id = row.server_id.read(cx).text().trim().to_owned();
            language_servers.push(LanguageServerChoice {
                language,
                // An empty server ID turns language servers off for that language.
                server_id: (!server_id.is_empty()).then_some(server_id),
                formatting: row.formatting,
                diagnostics: row.diagnostics,
            });
        }
        let editor = EditorPreferences {
            vim_mode: self.vim_mode,
            external_editor: read_command(&self.external_editor, cx),
            shell: read_command(&self.shell, cx),
            language_servers,
            code_tools: self.code_tools,
            format_after_edits: self.format_after_edits,
        };
        if !editor.valid() {
            self.message = Some(SAVE_ERROR);
            cx.notify();
            return;
        }
        let configuration = Configuration {
            preferences: AppPreferences {
                editor,
                ..saved.preferences.clone()
            },
            ..saved
        };
        let submitted = configuration.clone();
        self.busy = true;
        self.message = None;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                if super::capture_settings_failures() {
                    return Err(String::new());
                }
                connection
                    .save_configuration(configuration)
                    .await
                    .map_err(|_| String::new())
            },
            move |page, result, cx| page.finish_save(result, &submitted, cx),
        );
    }

    fn finish_save(
        &mut self,
        result: Result<Configuration, String>,
        submitted: &Configuration,
        cx: &mut Context<Self>,
    ) {
        self.busy = false;
        match result {
            Ok(updated) => {
                if self.matches_saved(submitted, cx) {
                    self.show_saved(updated, cx);
                } else {
                    self.saved = Some(updated);
                }
                self.dialog = None;
                self.message = None;
                self.trust_error = None;
            }
            Err(_) => self.message = Some(SAVE_ERROR),
        }
        cx.notify();
    }

    /// Puts the saved values back, dropping unsaved edits.
    fn discard(&mut self, cx: &mut Context<Self>) {
        if let Some(saved) = self.saved.clone() {
            self.show_saved(saved, cx);
            self.reload(cx);
            self.message = None;
            self.trust_error = None;
            cx.notify();
        }
    }

    fn add_language(&mut self, cx: &mut Context<Self>) {
        if self.languages.len() >= MAX_LANGUAGES {
            return;
        }
        self.message = None;
        self.trust_error = None;
        let id = self.next_row;
        self.next_row += 1;
        let language = cx.new(|cx| TextInput::new(cx, "Language", false, false));
        let server_id = cx.new(|cx| TextInput::new(cx, "Server", false, false));
        let _server_changes = watch_server_input(&server_id, cx);
        self.languages.push(LanguageRow {
            id,
            language,
            server_id,
            _server_changes,
            formatting: false,
            diagnostics: false,
        });
        self.dialog = Some(EditorDialog::Language(id));
        self.focus_pending = true;
        cx.notify();
    }

    fn remove_language(&mut self, id: u64, cx: &mut Context<Self>) {
        self.languages.retain(|row| row.id != id);
        self.save(cx);
        cx.notify();
    }

    fn set_vim_mode(&mut self, value: bool, cx: &mut Context<Self>) {
        self.vim_mode = value;
        cx.notify();
    }

    fn set_code_tools(&mut self, value: bool, cx: &mut Context<Self>) {
        self.code_tools = value;
        cx.notify();
    }

    fn set_format_after_edits(&mut self, value: bool, cx: &mut Context<Self>) {
        self.format_after_edits = value;
        cx.notify();
    }

    fn set_formatting(&mut self, id: u64, value: bool, cx: &mut Context<Self>) {
        if let Some(row) = self.languages.iter_mut().find(|row| row.id == id) {
            row.formatting = value;
        }
        cx.notify();
    }

    fn set_diagnostics(&mut self, id: u64, value: bool, cx: &mut Context<Self>) {
        if let Some(row) = self.languages.iter_mut().find(|row| row.id == id) {
            row.diagnostics = value;
        }
        cx.notify();
    }

    /// Fills the row for the server's language with the server, registers it, turns its errors on and
    /// saves the settings. The row for that language is reused when there is one.
    fn use_detected(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(server) = self.known.iter().find(|known| known.id == id).cloned() else {
            return;
        };
        let index = match self
            .languages
            .iter()
            .position(|row| row.language.read(cx).text().trim() == server.language_id)
        {
            Some(index) => index,
            None => {
                if self.languages.len() >= MAX_LANGUAGES {
                    return;
                }
                self.add_language(cx);
                self.languages.len() - 1
            }
        };
        let (row_id, language, server_id) = {
            let row = &self.languages[index];
            (row.id, row.language.clone(), row.server_id.clone())
        };
        language.update(cx, |input, cx| input.set_text(&server.language_id, cx));
        server_id.update(cx, |input, cx| input.set_text(&server.id, cx));
        self.languages[index].diagnostics = true;
        self.register_server(row_id, true, cx);
    }

    /// The servers the daemon found installed that no one has trusted yet, each with its button.
    fn detected_servers(&self, theme: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.known
            .iter()
            .filter(|server| {
                matches!(
                    server_state(&server.id, &self.servers, &self.known),
                    ServerState::Installed { .. }
                )
            })
            .enumerate()
            .map(|(index, server)| {
                let id = server.id.clone();
                let use_server =
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.use_detected(&id, cx));
                let label = format!("Use for {}", language_label(&server.language_id));
                let can_add = self.languages.len() < MAX_LANGUAGES
                    || self
                        .languages
                        .iter()
                        .any(|row| row.language.read(cx).text().trim() == server.language_id);
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(note(format!("{} found", server.id), theme))
                    .child(if can_add {
                        outline_button(("use-detected-server", index), &label, theme)
                            .on_click(use_server)
                    } else {
                        outline_button(("use-detected-server", index), &label, theme)
                            .opacity(0.45)
                            .cursor_default()
                    })
                    .children(
                        self.trust_feedback(None, &server.id)
                            .map(|text| alert(text.into(), theme)),
                    )
                    .into_any_element()
            })
            .collect()
    }

    /// Registers the installed server a row names, at the full path it is installed at. The user
    /// has just confirmed it here, and only an administrator can register a server.
    fn register_server(&mut self, id: u64, then_save: bool, cx: &mut Context<Self>) {
        let Some(row) = self.languages.iter().find(|row| row.id == id) else {
            return;
        };
        let server = row.server_id.read(cx).text().trim().to_owned();
        let ServerState::Installed { server: known } =
            server_state(&server, &self.servers, &self.known)
        else {
            return;
        };
        let Some(config) = registration(&known) else {
            return;
        };
        self.trust_error = None;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                if super::capture_settings_failures() {
                    return Err(String::new());
                }
                connection
                    .register_language_server(config)
                    .await
                    .map_err(|_| String::new())
            },
            move |page, result, cx| page.finish_registration(id, server, then_save, result, cx),
        );
        cx.notify();
    }

    fn finish_registration(
        &mut self,
        id: u64,
        server: String,
        then_save: bool,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        let same_row = self
            .languages
            .iter()
            .any(|row| row.id == id && row.server_id.read(cx).text().trim() == server.as_str());
        if result.is_ok() {
            if then_save && same_row {
                self.save(cx);
            }
            self.reload_servers(cx);
        } else if same_row {
            self.trust_error = Some((id, server, then_save));
        }
        cx.notify();
    }

    fn trust_feedback(&self, row: Option<u64>, server_id: &str) -> Option<&'static str> {
        self.trust_error
            .as_ref()
            .and_then(|(id, server, detected)| {
                (server == server_id
                    && if *detected {
                        row.is_none()
                    } else {
                        row == Some(*id)
                    })
                .then_some(TRUST_ERROR)
            })
    }
}

impl Render for EditorTerminalPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        if std::mem::take(&mut self.focus_pending) {
            window.focus(&self.focus);
        }
        let page = div()
            .id("editor-settings")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap(px(32.))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && this.dialog.is_some() {
                    this.dialog = None;
                    this.discard(cx);
                    cx.stop_propagation();
                }
            }));
        if self.saved.is_none() {
            return page;
        }
        let add = cx.listener(|this, _: &ClickEvent, _, cx| this.add_language(cx));
        let mut page = page;
        let vim = switch("vim", self.vim_mode, theme).on_click(cx.listener(
            |this, _: &ClickEvent, _, cx| {
                if !this.busy {
                    this.set_vim_mode(!this.vim_mode, cx);
                    this.save(cx);
                }
            },
        ));
        let code_tools = switch("code-tools", self.code_tools, theme).on_click(cx.listener(
            |this, _: &ClickEvent, _, cx| {
                this.set_code_tools(!this.code_tools, cx);
            },
        ));
        let format = switch("format-after-edits", self.format_after_edits, theme).on_click(
            cx.listener(|this, _: &ClickEvent, _, cx| {
                this.set_format_after_edits(!this.format_after_edits, cx);
            }),
        );
        let mut languages = card(theme);
        for row in &self.languages {
            let id = row.id;
            let server = row.server_id.read(cx).text().trim().to_owned();
            languages = languages.child(
                div()
                    .id(("language", id as usize))
                    .cursor_pointer()
                    .hover(move |s| s.bg(theme.hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.message = None;
                        this.dialog = Some(EditorDialog::Language(id));
                        this.focus_pending = true;
                        cx.notify();
                    }))
                    .child(compact_row(
                        row.language.read(cx).text(),
                        &server,
                        note("›", theme),
                        theme,
                    )),
            );
        }
        let languages = if self.languages.is_empty() {
            note("No overrides", theme).pt(px(4.))
        } else {
            languages
        };
        let editor_kind = match read_command(&self.external_editor, cx)
            .as_ref()
            .map(|c| c.executable.as_str())
        {
            None => 0,
            Some("code") => 1,
            Some("zed") => 2,
            Some(_) => 3,
        };
        let editor_picker = select(
            "editor-choice",
            super::layout::CONTROL_NARROW,
            &[
                "Built-in".into(),
                "VS Code".into(),
                "Zed".into(),
                "Custom…".into(),
            ],
            Some(editor_kind),
            self.choosing_editor,
            self.busy,
            theme,
            cx,
            |page, open, cx| {
                page.choosing_editor = open;
                cx.notify();
            },
            |page, choice, cx| {
                page.message = None;
                if choice == 3 {
                    page.dialog = Some(EditorDialog::Editor);
                    page.focus_pending = true;
                    cx.notify();
                } else {
                    let command = match choice {
                        1 => Some("code"),
                        2 => Some("zed"),
                        _ => None,
                    }
                    .map(|executable| EditorCommand {
                        executable: executable.into(),
                        arguments: vec!["--wait".into()],
                    });
                    set_command(&page.external_editor, command.as_ref(), cx);
                    page.save(cx);
                }
            },
        );
        let shell_label = read_command(&self.shell, cx)
            .map(|c| c.executable)
            .unwrap_or_else(|| "System default".into());
        page = page
            .child(compact_section(
                "Editor",
                div(),
                card(theme)
                    .child(compact_row("Editor", "", editor_picker, theme))
                    .child(
                        div()
                            .border_t_1()
                            .border_color(theme.line)
                            .child(compact_row("Vim keys", "", vim, theme))
                            .children(
                                self.message
                                    .filter(|_| self.dialog.is_none())
                                    .map(|text| alert(text.into(), theme).px(px(12.))),
                            ),
                    ),
                theme,
            ))
            .child(compact_section(
                "Terminal",
                div(),
                card(theme).child(
                    div()
                        .id("open-shell")
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.message = None;
                            this.dialog = Some(EditorDialog::Shell);
                            this.focus_pending = true;
                            cx.notify();
                        }))
                        .child(compact_row("Shell", &shell_label, note("›", theme), theme)),
                ),
                theme,
            ))
            .child(compact_section(
                "Language servers",
                {
                    let button = outline_button("editor-add-language", "", theme)
                        .gap(px(6.))
                        .child(crate::icons::icon(
                            crate::icons::KIT_PLUS,
                            px(14.),
                            theme.secondary,
                        ))
                        .child("Add language");
                    if self.languages.len() < MAX_LANGUAGES {
                        button.on_click(add)
                    } else {
                        button.opacity(0.45).cursor_default()
                    }
                },
                languages,
                theme,
            ));
        if let Some(dialog) = self.dialog {
            let (title, body) = match dialog {
                EditorDialog::Editor => (
                    "External editor",
                    command_section(
                        &self.external_editor,
                        "Built-in editor when empty",
                        "Graphical editors need a wait option, like code --wait.",
                        theme,
                    ),
                ),
                EditorDialog::Shell => ("Shell", command_section(&self.shell, "", "", theme)),
                EditorDialog::Language(id) => {
                    let mut body = div().flex().flex_col().gap(px(12.));
                    if let Some(row) = self.languages.iter().find(|r| r.id == id) {
                        let server = row.server_id.read(cx).text().trim().to_owned();
                        body = body.child(language_row(
                            row,
                            server_status(id, &server, self, cx, theme),
                            cx,
                            theme,
                        ));
                    }
                    body = body
                        .children(self.detected_servers(theme, cx))
                        .child(labelled("Code tools for the agent", code_tools, theme))
                        .child(labelled("Format files after agent edits", format, theme));
                    ("Language server", body)
                }
            };
            let footer = div()
                .flex()
                .justify_end()
                .items_center()
                .gap(px(8.))
                .children(self.message.map(|text| alert(text.into(), theme).flex_1()))
                .child(
                    outline_button("editor-cancel", "Cancel", theme).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            this.dialog = None;
                            this.discard(cx);
                        },
                    )),
                )
                .child(
                    outline_button(
                        "editor-save",
                        if self.busy { "Saving…" } else { "Save" },
                        theme,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.save(cx))),
                );
            page = page.child(super::modal::render(
                title,
                body,
                footer,
                theme,
                window,
                cx,
                |this, cx| {
                    this.dialog = None;
                    this.discard(cx);
                },
            ));
        }
        page
    }
}

fn watch_server_input(
    input: &Entity<TextInput>,
    cx: &mut Context<EditorTerminalPage>,
) -> Subscription {
    cx.subscribe(input, |page, _, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Changed) {
            page.trust_error = None;
            cx.notify();
        }
    })
}

fn command_inputs(cx: &mut Context<EditorTerminalPage>) -> CommandInputs {
    CommandInputs {
        executable: cx.new(|cx| TextInput::new(cx, "Program", false, false)),
        arguments: cx.new(|cx| TextInput::new(cx, "One argument per line", true, false)),
    }
}

fn set_command(
    inputs: &CommandInputs,
    command: Option<&EditorCommand>,
    cx: &mut Context<EditorTerminalPage>,
) {
    let executable = command.map(|c| c.executable.clone()).unwrap_or_default();
    let arguments = command.map(|c| c.arguments.join("\n")).unwrap_or_default();
    inputs
        .executable
        .update(cx, |input, cx| input.set_text(&executable, cx));
    inputs
        .arguments
        .update(cx, |input, cx| input.set_text(&arguments, cx));
}

/// The command the inputs hold: None when the program is empty, which means inherit. Empty argument
/// lines are left out.
fn read_command(inputs: &CommandInputs, cx: &App) -> Option<EditorCommand> {
    let executable = inputs.executable.read(cx).text().trim().to_owned();
    if executable.is_empty() {
        return None;
    }
    let arguments = inputs
        .arguments
        .read(cx)
        .text()
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    Some(EditorCommand {
        executable,
        arguments,
    })
}

/// A program field, then its arguments in a box below, with a note above the box.
fn command_section(
    inputs: &CommandInputs,
    help: &'static str,
    arguments_note: &'static str,
    theme: Theme,
) -> Div {
    div()
        .flex()
        .flex_col()
        .child(fact_row(
            "Program",
            help,
            input_at(inputs.executable.clone(), theme, 320.),
            theme,
        ))
        .child(div().mt(px(12.)).child(note("Arguments", theme)))
        .when(!arguments_note.is_empty(), |body| {
            body.child(note(arguments_note, theme))
        })
        .child(tall_box(inputs.arguments.clone(), theme))
}

/// One trusted language server: its language and server ID, what that ID means on this computer, the
/// two proposal switches, and removal.
fn language_row(
    row: &LanguageRow,
    status: Option<Div>,
    cx: &mut Context<EditorTerminalPage>,
    theme: Theme,
) -> Div {
    let id = row.id;
    let formatting_enabled = row.formatting;
    let formatting = switch(("formatting", id as usize), formatting_enabled, theme).on_click(
        cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.set_formatting(id, !formatting_enabled, cx);
        }),
    );
    let diagnostics_enabled = row.diagnostics;
    let diagnostics = switch(("diagnostics", id as usize), diagnostics_enabled, theme).on_click(
        cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.set_diagnostics(id, !diagnostics_enabled, cx);
        }),
    );
    let remove = cx.listener(move |this, _: &ClickEvent, _, cx| this.remove_language(id, cx));
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .py(px(12.))
        .border_b_1()
        .border_color(theme.line)
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(8.))
                .child(input_at(row.language.clone(), theme, 220.))
                .child(input_at(row.server_id.clone(), theme, 220.)),
        )
        .children(status)
        .child(labelled("Formatting proposals", formatting, theme))
        .child(labelled("Errors and warnings", diagnostics, theme))
        .child(div().child(
            outline_button(("remove-language", id as usize), "Remove", theme).on_click(remove),
        ))
}

/// A language ID as a name for a button: "rust" becomes "Rust".
fn language_label(language_id: &str) -> String {
    let mut chars = language_id.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// What a server ID means on this computer, in plain words, with the action that fixes it. An empty
/// ID has no status.
fn server_status(
    id: u64,
    server: &str,
    page: &EditorTerminalPage,
    cx: &mut Context<EditorTerminalPage>,
    theme: Theme,
) -> Option<Div> {
    if server.is_empty() {
        return None;
    }
    let state = server_state(server, &page.servers, &page.known);
    let text = match &state {
        ServerState::Registered { command } => format!("Ready to use. It runs {command}."),
        ServerState::Installed { .. } => {
            format!("{server} is installed where Kanto runs. Trust it so the editor can use it.")
        }
        ServerState::Missing { command } => {
            format!("{command} is not installed where Kanto runs.")
        }
        ServerState::Unknown => {
            "This server isn't suggested here. An administrator can register it by its full path."
                .to_owned()
        }
    };
    let line = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .child(note(text, theme));
    let line = match state {
        ServerState::Installed { .. } => {
            let register =
                cx.listener(move |this, _: &ClickEvent, _, cx| this.register_server(id, false, cx));
            line.child(
                outline_button(
                    ("register-server", id as usize),
                    "Trust and register",
                    theme,
                )
                .on_click(register),
            )
            .children(
                page.trust_feedback(Some(id), server)
                    .map(|text| alert(text.into(), theme)),
            )
        }
        _ => line,
    };
    Some(line)
}

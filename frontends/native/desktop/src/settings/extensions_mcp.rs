//! Installed extensions and MCP servers, with installation, grants and discovery in dialogs.

use super::layout::{
    card, change_failure, compact_row, compact_section, empty, input_box, labelled, note, on_off,
    outline_button, run, switch, tall_box,
};
use super::modal::render as modal;
use crate::composer::input::TextInput;
use crate::icons::{icon, CHEVRON_RIGHT, SET_CONNECTORS, SET_EXTENSIONS};
use crate::session::Session;
use crate::theme::{px, Theme};
use gpui::{div, prelude::*, ClickEvent, Context, Div, Entity, Render, Window};
use kanto_client::connection::ClientError;
use kanto_client::extension_settings::ExtensionSettingsConnection;
use kanto_client::mcp_settings::McpSettingsConnection;
use kanto_contracts::extension_settings::{
    ConfigureExtension, ExtensionBundle, ExtensionView, InstallExtension, RollbackExtension,
};
use kanto_contracts::mcp_settings::{
    ConfigureMcpServer, DiscoverMcpTools, McpDefinition, McpServerView, McpTransport, SaveMcpServer,
};
use kanto_frontend_shared::presentation::extensions::extension_kind_label;
use kanto_frontend_shared::presentation::mcp::discovery_label;
use std::future::Future;

/// Which kind of item a removal names.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Extension,
    Server,
}

#[derive(Clone, Copy)]
enum AddDialog {
    Choose,
    Instructions,
    Bundle,
    Server,
}

struct InstallInputs {
    name: Entity<TextInput>,
    version: Entity<TextInput>,
    text: Entity<TextInput>,
    address: Entity<TextInput>,
    arguments: Entity<TextInput>,
    project: Entity<TextInput>,
}

/// The extensions and MCP settings page.
pub struct ExtensionsMcpPage {
    session: Session,
    extensions: Vec<ExtensionView>,
    servers: Vec<McpServerView>,
    /// A removal waits for a second click on the same item.
    confirming: Option<(Kind, String)>,
    selected: Option<(Kind, usize)>,
    adding: Option<AddDialog>,
    inputs: InstallInputs,
    local: bool,
    busy: bool,
    edit_id: Option<(String, i64)>,
    new_id: u64,
    focus: gpui::FocusHandle,
    focus_pending: bool,
    loaded: bool,
    failed: bool,
    message: Option<String>,
}

impl ExtensionsMcpPage {
    /// Reads the page's daemon data again. The settings window calls this each time the page opens.
    pub fn on_open(&mut self, cx: &mut Context<Self>) {
        self.reload(cx);
    }

    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        Self {
            session,
            extensions: Vec::new(),
            servers: Vec::new(),
            confirming: None,
            selected: None,
            adding: None,
            inputs: InstallInputs {
                name: cx.new(|cx| TextInput::new(cx, "Name", false, false)),
                version: cx.new(|cx| TextInput::new(cx, "1", false, false)),
                text: cx.new(|cx| TextInput::new(cx, "", true, false)),
                address: cx.new(|cx| TextInput::new(cx, "https://example.com/mcp", false, false)),
                arguments: cx.new(|cx| TextInput::new(cx, "One argument per line", true, false)),
                project: cx.new(|cx| TextInput::new(cx, "Project directory ID", false, false)),
            },
            local: false,
            busy: false,
            edit_id: None,
            new_id: 0,
            focus: cx.focus_handle(),
            focus_pending: false,
            loaded: false,
            failed: false,
            message: None,
        }
    }

    /// Reads every extension and every MCP server, page by page.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                let mut extensions = Vec::new();
                let mut after = None;
                loop {
                    let page = connection
                        .list_extensions(after.clone())
                        .await
                        .map_err(|error| error.to_string())?;
                    extensions.extend(page.items);
                    match page.next_after {
                        Some(next) if after.as_ref() != Some(&next) => after = Some(next),
                        _ => break,
                    }
                }
                let mut servers = Vec::new();
                let mut after = None;
                loop {
                    let page = connection
                        .list_mcp_settings(after.clone())
                        .await
                        .map_err(|error| error.to_string())?;
                    servers.extend(page.items);
                    match page.next_after {
                        Some(next) if after.as_ref() != Some(&next) => after = Some(next),
                        _ => break,
                    }
                }
                Ok::<(Vec<ExtensionView>, Vec<McpServerView>), String>((extensions, servers))
            },
            |page, result, cx| {
                match result {
                    Ok((extensions, servers)) => {
                        page.extensions = extensions;
                        page.servers = servers;
                        page.loaded = true;
                        page.failed = false;
                    }
                    Err(_) => page.failed = true,
                }
                cx.notify();
            },
        );
    }

    /// Runs one change, then reloads both lists. A failure keeps the lists and says what failed.
    fn perform<F>(&mut self, cx: &mut Context<Self>, action: &'static str, work: F)
    where
        F: Future<Output = Result<(), ClientError>> + Send + 'static,
    {
        if self.busy {
            return;
        }
        self.busy = true;
        let submitted = (self.input_texts(cx), self.local);
        self.message = None;
        self.confirming = None;
        run(
            cx,
            async move { work.await.map_err(change_failure) },
            move |page, result, cx| {
                page.busy = false;
                match result {
                    Ok(()) => {
                        if (page.input_texts(cx), page.local) == submitted {
                            page.adding = None;
                        }
                        page.reload(cx);
                    }
                    Err(error) => page.message = Some(format!("Couldn't {action}: {error}")),
                }
                cx.notify();
            },
        );
    }

    /// The first click asks for confirmation; the second confirms the removal.
    fn confirmed(&mut self, kind: Kind, id: &str, cx: &mut Context<Self>) -> bool {
        if self.busy {
            return false;
        }
        let key = (kind, id.to_owned());
        if self.confirming.as_ref() == Some(&key) {
            self.confirming = None;
            return true;
        }
        self.confirming = Some(key);
        cx.notify();
        false
    }

    fn input_texts(&self, cx: &gpui::App) -> Vec<String> {
        [
            &self.inputs.name,
            &self.inputs.version,
            &self.inputs.text,
            &self.inputs.address,
            &self.inputs.arguments,
            &self.inputs.project,
        ]
        .into_iter()
        .map(|input| input.read(cx).text().to_owned())
        .collect()
    }

    fn begin_add(&mut self, kind: AddDialog, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.adding = Some(kind);
        self.selected = None;
        self.edit_id = None;
        self.message = None;
        self.local = false;
        for input in [
            &self.inputs.name,
            &self.inputs.text,
            &self.inputs.address,
            &self.inputs.arguments,
            &self.inputs.project,
        ] {
            input.update(cx, |input, cx| input.set_text("", cx));
        }
        self.inputs
            .version
            .update(cx, |input, cx| input.set_text("1", cx));
        self.focus_pending = true;
        cx.notify();
    }

    fn edit_server(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(server) = self.servers.get(index).cloned() else {
            return;
        };
        self.begin_add(AddDialog::Server, cx);
        self.edit_id = Some((server.reference.id.clone(), server.reference.revision));
        self.inputs
            .name
            .update(cx, |input, cx| input.set_text(&server.definition.label, cx));
        match server.definition.transport {
            McpTransport::StreamableHttp { endpoint, .. } => {
                self.inputs
                    .address
                    .update(cx, |input, cx| input.set_text(&endpoint, cx));
            }
            McpTransport::Stdio {
                executable,
                arguments,
                project_id,
                ..
            } => {
                self.local = true;
                self.inputs
                    .address
                    .update(cx, |input, cx| input.set_text(&executable, cx));
                self.inputs
                    .arguments
                    .update(cx, |input, cx| input.set_text(&arguments.join("\n"), cx));
                self.inputs
                    .project
                    .update(cx, |input, cx| input.set_text(&project_id, cx));
            }
        }
        cx.notify();
    }

    fn install(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(kind) = self.adding else {
            return;
        };
        self.new_id += 1;
        let id = self
            .edit_id
            .as_ref()
            .map(|(id, _)| id.clone())
            .unwrap_or_else(|| {
                format!(
                    "desktop-{}-{}",
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_micros(),
                    self.new_id
                )
            });
        let expected_revision = self.edit_id.as_ref().map(|(_, revision)| *revision);
        let connection = self.session.connection.clone();
        match kind {
            AddDialog::Choose => {}
            AddDialog::Instructions | AddDialog::Bundle => {
                let bundle = if matches!(kind, AddDialog::Bundle) {
                    match serde_json::from_str::<ExtensionBundle>(self.inputs.text.read(cx).text())
                    {
                        Ok(bundle) => bundle,
                        Err(_) => {
                            self.message =
                                Some("Paste a Kanto ExtensionBundle JSON object.".into());
                            cx.notify();
                            return;
                        }
                    }
                } else {
                    ExtensionBundle::Instructions {
                        id: id.clone(),
                        name: self.inputs.name.read(cx).text().trim().to_owned(),
                        version: self.inputs.version.read(cx).text().trim().to_owned(),
                        text: self.inputs.text.read(cx).text().to_owned(),
                    }
                };
                if expected_revision.is_some() && bundle.id() != id {
                    self.message = Some("An update must keep the installed ID.".into());
                    cx.notify();
                    return;
                }
                self.perform(cx, "install the extension", async move {
                    connection
                        .install_extension(InstallExtension {
                            expected_revision,
                            bundle,
                        })
                        .await
                        .map(|_| ())
                });
            }
            AddDialog::Server => {
                let transport = if self.local {
                    McpTransport::Stdio {
                        executable: self.inputs.address.read(cx).text().trim().to_owned(),
                        arguments: self
                            .inputs
                            .arguments
                            .read(cx)
                            .text()
                            .lines()
                            .map(str::to_owned)
                            .collect(),
                        project_id: self.inputs.project.read(cx).text().trim().to_owned(),
                        environment: self
                            .servers
                            .iter()
                            .find(|server| server.definition.id == id)
                            .and_then(|server| match &server.definition.transport {
                                McpTransport::Stdio { environment, .. } => {
                                    Some(environment.clone())
                                }
                                _ => None,
                            })
                            .unwrap_or_default(),
                    }
                } else {
                    McpTransport::StreamableHttp {
                        endpoint: self.inputs.address.read(cx).text().trim().to_owned(),
                        bearer: self
                            .servers
                            .iter()
                            .find(|server| server.definition.id == id)
                            .and_then(|server| match &server.definition.transport {
                                McpTransport::StreamableHttp { bearer, .. } => bearer.clone(),
                                _ => None,
                            }),
                    }
                };
                let definition = McpDefinition {
                    id,
                    label: self.inputs.name.read(cx).text().trim().to_owned(),
                    transport,
                };
                self.perform(cx, "save the server", async move {
                    connection
                        .save_mcp_settings(SaveMcpServer {
                            expected_revision,
                            definition,
                        })
                        .await
                        .map(|_| ())
                });
            }
        }
    }

    fn discover(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(reference) = self.servers.get(index).map(|s| s.reference.clone()) else {
            return;
        };
        if !self.confirmed(Kind::Server, &format!("discover-{}", reference.id), cx) {
            return;
        }
        let operation_id = format!(
            "discover-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_micros()
        );
        let connection = self.session.connection.clone();
        self.perform(cx, "find the server's tools", async move {
            connection
                .discover_mcp_settings(DiscoverMcpTools {
                    reference,
                    operation_id,
                })
                .await
                .map(|_| ())
        });
    }

    fn set_extension_enabled(&mut self, index: usize, enabled: bool, cx: &mut Context<Self>) {
        let Some(extension) = self.extensions.get(index).cloned() else {
            return;
        };
        let connection = self.session.connection.clone();
        self.perform(cx, "change the extension", async move {
            connection
                .configure_extension(ConfigureExtension {
                    reference: extension.reference,
                    enabled,
                    granted_tools: extension.granted_tools,
                    instructions_granted: extension.instructions_granted,
                })
                .await
                .map(|_| ())
        });
    }

    fn set_extension_tool(
        &mut self,
        index: usize,
        tool: String,
        granted: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(extension) = self.extensions.get(index).cloned() else {
            return;
        };
        let granted_tools = with_grant(&extension.granted_tools, &tool, granted);
        let connection = self.session.connection.clone();
        self.perform(cx, "change the tool grants", async move {
            connection
                .configure_extension(ConfigureExtension {
                    reference: extension.reference,
                    enabled: extension.enabled,
                    granted_tools,
                    instructions_granted: extension.instructions_granted,
                })
                .await
                .map(|_| ())
        });
    }

    fn set_extension_instructions(&mut self, index: usize, granted: bool, cx: &mut Context<Self>) {
        let Some(extension) = self.extensions.get(index).cloned() else {
            return;
        };
        let connection = self.session.connection.clone();
        self.perform(cx, "change the instruction grant", async move {
            connection
                .configure_extension(ConfigureExtension {
                    reference: extension.reference,
                    enabled: extension.enabled,
                    granted_tools: extension.granted_tools,
                    instructions_granted: granted,
                })
                .await
                .map(|_| ())
        });
    }

    fn uninstall_extension(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(reference) = self.extensions.get(index).map(|e| e.reference.clone()) else {
            return;
        };
        if !self.confirmed(Kind::Extension, &reference.id.clone(), cx) {
            return;
        }
        let connection = self.session.connection.clone();
        self.selected = None;
        self.perform(cx, "uninstall the extension", async move {
            connection.uninstall_extension(reference).await
        });
    }

    fn set_server_enabled(&mut self, index: usize, enabled: bool, cx: &mut Context<Self>) {
        let Some(server) = self.servers.get(index).cloned() else {
            return;
        };
        let connection = self.session.connection.clone();
        self.perform(cx, "change the MCP server", async move {
            connection
                .configure_mcp_settings(ConfigureMcpServer {
                    reference: server.reference,
                    enabled,
                    granted_tools: server.granted_tools,
                })
                .await
                .map(|_| ())
        });
    }

    fn set_server_tool(
        &mut self,
        index: usize,
        tool: String,
        granted: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(server) = self.servers.get(index).cloned() else {
            return;
        };
        let granted_tools = with_grant(&server.granted_tools, &tool, granted);
        let connection = self.session.connection.clone();
        self.perform(cx, "change the tool grants", async move {
            connection
                .configure_mcp_settings(ConfigureMcpServer {
                    reference: server.reference,
                    enabled: server.enabled,
                    granted_tools,
                })
                .await
                .map(|_| ())
        });
    }

    fn remove_server(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(reference) = self.servers.get(index).map(|s| s.reference.clone()) else {
            return;
        };
        if !self.confirmed(Kind::Server, &reference.id.clone(), cx) {
            return;
        }
        let connection = self.session.connection.clone();
        self.selected = None;
        self.perform(cx, "remove the MCP server", async move {
            connection.remove_mcp_settings(reference).await
        });
    }
}

impl Render for ExtensionsMcpPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        if std::mem::take(&mut self.focus_pending) {
            window.focus(&self.focus);
        }
        let page = div()
            .id("extensions-settings")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap(px(28.))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape"
                    && (this.selected.is_some() || this.adding.is_some())
                    && !this.busy
                {
                    this.selected = None;
                    this.adding = None;
                    cx.stop_propagation();
                    cx.notify();
                }
            }));
        if self.failed {
            let retry = cx.listener(|this, _: &ClickEvent, _, cx| this.reload(cx));
            return page
                .child(note("Couldn't load extensions and MCP servers.", theme))
                .child(outline_button("ext-retry", "Try again", theme).on_click(retry));
        }
        if !self.loaded {
            return page.child(note("Loading…", theme));
        }
        let mut page = page;
        if let Some(message) = &self.message {
            page = page.child(note(message.clone(), theme));
        }
        let mut page = page
            .child(self.extensions_section(cx, theme))
            .child(self.servers_section(cx, theme));
        if self.adding.is_some() {
            page = page.child(self.install_dialog(window, cx, theme));
        } else if let Some((kind, index)) = self.selected {
            let detail = match kind {
                Kind::Extension => self.extensions.get(index).map(|entry| {
                    (
                        entry.name.clone(),
                        self.extension_row(index, entry, cx, theme),
                    )
                }),
                Kind::Server => self.servers.get(index).map(|entry| {
                    (
                        entry.definition.label.clone(),
                        self.server_row(index, entry, cx, theme),
                    )
                }),
            };
            if let Some((title, body)) = detail {
                let close = |this: &mut Self, cx: &mut Context<Self>| {
                    if !this.busy {
                        this.selected = None;
                        cx.notify();
                    }
                };
                let body = div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(body)
                    .when_some(self.message.clone(), |s, message| {
                        s.child(note(message, theme))
                    });
                page = page.child(modal(
                    &title,
                    body,
                    outline_button("extensions-close", "Close", theme).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            if !this.busy {
                                this.selected = None;
                                cx.notify();
                            }
                        },
                    )),
                    theme,
                    window,
                    cx,
                    close,
                ));
            }
        }
        page
    }
}

impl ExtensionsMcpPage {
    fn install_dialog(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
        theme: Theme,
    ) -> gpui::AnyElement {
        let kind = self.adding.unwrap();
        let title = match kind {
            AddDialog::Choose => "Add extension",
            AddDialog::Instructions => "Add instruction bundle",
            AddDialog::Bundle => "Import extension",
            AddDialog::Server if self.edit_id.is_some() => "Edit definition",
            AddDialog::Server => "Add server",
        };
        let mut body = div().flex().flex_col().gap(px(12.));
        match kind {
            AddDialog::Choose => {
                body = body
                    .child(
                        outline_button("extension-instructions", "Add instruction bundle", theme)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.begin_add(AddDialog::Instructions, cx)
                            })),
                    )
                    .child(
                        outline_button("extension-import", "Import extension", theme).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.begin_add(AddDialog::Bundle, cx)
                            }),
                        ),
                    );
            }
            AddDialog::Instructions => {
                body = body
                    .child(note("Starts off", theme))
                    .child(note("Name", theme))
                    .child(input_box(self.inputs.name.clone(), theme))
                    .child(note("Version", theme))
                    .child(input_box(self.inputs.version.clone(), theme))
                    .child(note("Instructions", theme))
                    .child(tall_box(self.inputs.text.clone(), theme));
            }
            AddDialog::Bundle => {
                body = body
                    .child(note("ExtensionBundle JSON · Starts off", theme))
                    .child(tall_box(self.inputs.text.clone(), theme));
            }
            AddDialog::Server => {
                body = body
                    .child(note("Name", theme))
                    .child(input_box(self.inputs.name.clone(), theme))
                    .child(labelled(
                        "Local command",
                        switch("mcp-local", self.local, theme).on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                if !this.busy {
                                    this.local = !this.local;
                                    cx.notify();
                                }
                            },
                        )),
                        theme,
                    ))
                    .child(note(if self.local { "Command" } else { "Address" }, theme))
                    .child(input_box(self.inputs.address.clone(), theme));
                if self.local {
                    body = body
                        .child(note("Arguments (one per line)", theme))
                        .child(tall_box(self.inputs.arguments.clone(), theme))
                        .child(note("Project directory ID", theme))
                        .child(input_box(self.inputs.project.clone(), theme));
                }
                body = body.child(note(
                    "Starts off. Find tools after saving; nothing gets allowed automatically.",
                    theme,
                ));
            }
        }
        if let Some(message) = &self.message {
            body = body.child(note(message.clone(), theme));
        }
        let close = |this: &mut Self, cx: &mut Context<Self>| {
            if !this.busy {
                this.adding = None;
                cx.notify();
            }
        };
        let mut footer = div().flex().justify_end().gap(px(8.)).child(
            outline_button("install-cancel", "Cancel", theme).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    if !this.busy {
                        this.adding = None;
                        cx.notify();
                    }
                },
            )),
        );
        if !matches!(kind, AddDialog::Choose) {
            footer = footer.child(
                outline_button(
                    "install-save",
                    if self.busy {
                        "Saving…"
                    } else if matches!(kind, AddDialog::Server) {
                        "Save"
                    } else {
                        "Install"
                    },
                    theme,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.install(cx))),
            );
        }
        modal(title, body, footer, theme, window, cx, close)
    }

    fn extensions_section(&self, cx: &mut Context<Self>, theme: Theme) -> impl IntoElement {
        let mut list = card(theme);
        if self.extensions.is_empty() {
            list = list.child(empty("Nothing installed", theme));
        }
        for (index, extension) in self.extensions.iter().enumerate() {
            let meta = format!(
                "{} · Version {}",
                if extension.kind
                    == kanto_contracts::extension_settings::ExtensionKind::Instructions
                {
                    "Instructions".to_owned()
                } else {
                    format!(
                        "{} of {} tools allowed",
                        extension.granted_tools.len(),
                        extension.available_tools.len()
                    )
                },
                extension.version
            );
            list = list.child(
                div()
                    .id(("extension-open", index))
                    .cursor_pointer()
                    .hover(move |s| s.bg(theme.hover))
                    .when(index > 0, |s| s.border_t_1().border_color(theme.line))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.selected = Some((Kind::Extension, index));
                        this.focus_pending = true;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .pl(px(13.))
                            .gap(px(10.))
                            .child(
                                div()
                                    .size(px(28.))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(6.))
                                    .bg(theme.hover)
                                    .child(icon(SET_EXTENSIONS, px(18.), theme.text)),
                            )
                            .child(
                                compact_row(
                                    &extension.name,
                                    &meta,
                                    note(if extension.enabled { "" } else { "Off" }, theme),
                                    theme,
                                )
                                .flex_1(),
                            ),
                    ),
            );
        }
        compact_section(
            "Extensions",
            outline_button("extension-add", "+ Add extension", theme)
                .bg(theme.text)
                .text_color(theme.panel)
                .on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.begin_add(AddDialog::Choose, cx)
                    }),
                ),
            list,
            theme,
        )
    }

    fn extension_row(
        &self,
        index: usize,
        extension: &ExtensionView,
        cx: &mut Context<Self>,
        theme: Theme,
    ) -> Div {
        let enable_on = cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.set_extension_enabled(index, true, cx)
        });
        let enable_off = cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.set_extension_enabled(index, false, cx)
        });
        let confirming = self
            .confirming
            .as_ref()
            .is_some_and(|(kind, id)| *kind == Kind::Extension && *id == extension.reference.id);
        let remove_label = if confirming {
            "Confirm uninstall"
        } else {
            "Uninstall"
        };
        let uninstall =
            cx.listener(move |this, _: &ClickEvent, _, cx| this.uninstall_extension(index, cx));
        let mut row = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .py(px(12.))
            .border_b_1()
            .border_color(theme.line)
            .child(
                div()
                    .text_size(px(14.))
                    .text_color(theme.text)
                    .child(extension.name.clone()),
            )
            .child(note(
                format!(
                    "{} · version {}",
                    extension_kind_label(extension.kind),
                    extension.version
                ),
                theme,
            ))
            .child(labelled(
                "Enabled",
                on_off(
                    ("ext-enabled", index),
                    extension.enabled,
                    theme,
                    enable_on,
                    enable_off,
                ),
                theme,
            ));
        if !extension.available_tools.is_empty() {
            row = row.child(note("Tools the agent may use", theme));
            for (tool_index, tool) in extension.available_tools.iter().enumerate() {
                row = row.child(self.grant_row(
                    ("ext-tool", index * 1000 + tool_index),
                    tool,
                    extension.granted_tools.contains(tool),
                    cx,
                    theme,
                    move |this, tool, granted, cx| {
                        this.set_extension_tool(index, tool, granted, cx)
                    },
                ));
            }
        }
        if extension.kind == kanto_contracts::extension_settings::ExtensionKind::Instructions {
            let grant_on = cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.set_extension_instructions(index, true, cx)
            });
            let grant_off = cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.set_extension_instructions(index, false, cx)
            });
            row = row.child(labelled(
                "Instructions granted",
                on_off(
                    ("ext-instructions", index),
                    extension.instructions_granted,
                    theme,
                    grant_on,
                    grant_off,
                ),
                theme,
            ));
        }
        for revision in &extension.versions {
            if *revision == extension.reference.revision {
                continue;
            }
            let revision = *revision;
            let reference = extension.reference.clone();
            row = row.child(outline_button(("ext-restore", revision as usize), &format!("Restore install {revision}"), theme).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if !this.confirmed(Kind::Extension, &format!("{}-{revision}", reference.id), cx) { this.message = Some("Restore this install? It turns off and its tools need allowing again. Click Restore again to confirm.".into()); return; }
                let connection = this.session.connection.clone();
                let reference = reference.clone();
                this.perform(cx, "restore the extension", async move { connection.rollback_extension(RollbackExtension { reference, version_revision: revision }).await.map(|_| ()) });
            })));
        }
        row.child(div().child(
            outline_button(("ext-uninstall", index), remove_label, theme).on_click(uninstall),
        ))
    }

    fn servers_section(&self, cx: &mut Context<Self>, theme: Theme) -> impl IntoElement {
        let mut list = card(theme);
        if self.servers.is_empty() {
            list = list.child(empty("No servers yet", theme));
        }
        for (index, server) in self.servers.iter().enumerate() {
            list = list.child(
                div()
                    .id(("server-open", index))
                    .cursor_pointer()
                    .hover(move |s| s.bg(theme.hover))
                    .when(index > 0, |s| s.border_t_1().border_color(theme.line))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.selected = Some((Kind::Server, index));
                        this.focus_pending = true;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .pl(px(13.))
                            .gap(px(10.))
                            .child(
                                div()
                                    .size(px(28.))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(6.))
                                    .bg(theme.hover)
                                    .child(icon(SET_CONNECTORS, px(18.), theme.text)),
                            )
                            .child(
                                compact_row(
                                    &server.definition.label,
                                    &format!(
                                        "{} of {} tools allowed",
                                        server.granted_tools.len(),
                                        server.tools.len()
                                    ),
                                    icon(CHEVRON_RIGHT, px(14.), theme.muted),
                                    theme,
                                )
                                .flex_1(),
                            ),
                    ),
            );
        }
        compact_section(
            "MCP servers",
            outline_button("server-add", "+ Add server", theme)
                .bg(theme.text)
                .text_color(theme.panel)
                .on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.begin_add(AddDialog::Server, cx)
                    }),
                ),
            list,
            theme,
        )
    }

    fn server_row(
        &self,
        index: usize,
        server: &McpServerView,
        cx: &mut Context<Self>,
        theme: Theme,
    ) -> Div {
        let enable_on = cx
            .listener(move |this, _: &ClickEvent, _, cx| this.set_server_enabled(index, true, cx));
        let enable_off = cx
            .listener(move |this, _: &ClickEvent, _, cx| this.set_server_enabled(index, false, cx));
        let confirming = self
            .confirming
            .as_ref()
            .is_some_and(|(kind, id)| *kind == Kind::Server && *id == server.reference.id);
        let remove_label = if confirming {
            "Confirm remove"
        } else {
            "Remove"
        };
        let remove = cx.listener(move |this, _: &ClickEvent, _, cx| this.remove_server(index, cx));
        let mut row = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .py(px(12.))
            .border_b_1()
            .border_color(theme.line)
            .child(
                div()
                    .text_size(px(14.))
                    .text_color(theme.text)
                    .child(server.definition.label.clone()),
            )
            .child(
                outline_button(
                    ("mcp-discover", index),
                    if self.confirming.as_ref().is_some_and(|(kind, id)| {
                        *kind == Kind::Server && *id == format!("discover-{}", server.reference.id)
                    }) {
                        "Confirm: contact server"
                    } else {
                        "Find tools"
                    },
                    theme,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.discover(index, cx))),
            )
            .child(note(
                format!(
                    "{} · tools {}",
                    transport_label(&server.definition.transport),
                    discovery_label(server.discovery).to_lowercase()
                ),
                theme,
            ))
            .child(labelled(
                "Enabled",
                on_off(
                    ("mcp-enabled", index),
                    server.enabled,
                    theme,
                    enable_on,
                    enable_off,
                ),
                theme,
            ));
        if !server.tools.is_empty() {
            row = row.child(note("Tools the agent may use", theme));
            for (tool_index, tool) in server.tools.iter().enumerate() {
                row = row.child(self.grant_row(
                    ("mcp-tool", index * 1000 + tool_index),
                    &tool.name,
                    server.granted_tools.contains(&tool.name),
                    cx,
                    theme,
                    move |this, tool, granted, cx| this.set_server_tool(index, tool, granted, cx),
                ));
            }
        }
        row.child(
            div()
                .flex()
                .gap(px(8.))
                .child(outline_button(("mcp-remove", index), remove_label, theme).on_click(remove))
                .child(
                    outline_button(("mcp-edit", index), "Edit definition", theme).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.edit_server(index, cx)),
                    ),
                ),
        )
    }

    /// One tool: its name, and whether the agent may use it.
    fn grant_row(
        &self,
        id: (&'static str, usize),
        tool: &str,
        granted: bool,
        cx: &mut Context<Self>,
        theme: Theme,
        change: impl Fn(&mut Self, String, bool, &mut Context<Self>) + Clone + 'static,
    ) -> Div {
        let tool_name = tool.to_owned();
        compact_row(
            tool,
            "",
            switch(id, granted, theme).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                change(this, tool_name.clone(), !granted, cx)
            })),
            theme,
        )
    }
}

/// The grant list with one tool added or taken out.
fn with_grant(granted: &[String], tool: &str, value: bool) -> Vec<String> {
    let mut tools: Vec<String> = granted
        .iter()
        .filter(|name| name.as_str() != tool)
        .cloned()
        .collect();
    if value {
        tools.push(tool.to_owned());
    }
    tools
}

fn transport_label(transport: &McpTransport) -> &'static str {
    match transport {
        McpTransport::StreamableHttp { .. } => "Remote server",
        McpTransport::Stdio { .. } => "Local program",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn granting_one_tool_preserves_other_grants_without_duplicates() {
        let grants = vec!["read".into(), "write".into()];
        assert_eq!(with_grant(&grants, "read", true), vec!["write", "read"]);
        assert_eq!(
            with_grant(&grants, "search", true),
            vec!["read", "write", "search"]
        );
        assert_eq!(with_grant(&grants, "read", false), vec!["write"]);
    }

    #[test]
    fn instruction_bundle_keeps_exact_text_and_typed_module_import_rejects_unknown_fields() {
        let text = "日本語\r\n\nend\r\n";
        let bundle = ExtensionBundle::Instructions {
            id: "bundle".into(),
            name: "Instructions".into(),
            version: "1".into(),
            text: text.into(),
        };
        let json = serde_json::to_string(&bundle).unwrap();
        assert_eq!(
            serde_json::from_str::<ExtensionBundle>(&json).unwrap(),
            bundle
        );
        assert!(serde_json::from_str::<ExtensionBundle>(
            &json.replace("\"kind\":", "\"command\":\"sh\",\"kind\":")
        )
        .is_err());
    }
}

//! The add and edit form for a named secret, and the uses a secret can be given to. A value is
//! typed into a masked field and sent in one save. A saved value is never shown.

use super::layout::{
    input_at, input_box, labelled, note, on_off, outline_button, section, segment,
};
use super::secrets::SecretsPage;
use crate::composer::input::TextInput;
use crate::theme::{px, Theme};
use gpui::{div, prelude::*, App, ClickEvent, Context, Div, Entity};
use kanto_client::mcp_settings::McpSettingsConnection;
use kanto_client::native::NativeConnection;
use kanto_client::network_settings::NetworkSettingsConnection;
use kanto_contracts::mcp_settings::{McpServerView, McpTransport};
use kanto_contracts::secrets::{
    SecretConsumer, SecretConsumerKind, SecretDefinition, SecretInput, SecretView,
};

/// The most MCP server pages read for the uses list.
const MAX_PAGES: usize = 20;

/// One place a secret can be used, with the name the form shows for it.
#[derive(Clone)]
pub(super) struct ConsumerChoice {
    pub(super) consumer: SecretConsumer,
    pub(super) label: String,
}

impl ConsumerChoice {
    /// Proxy passwords, connector credentials and HTTP bearer tokens stay on this computer, so a
    /// project secret cannot use them.
    pub(super) fn machine_only(&self) -> bool {
        matches!(
            self.consumer.kind,
            SecretConsumerKind::ProxyPassword | SecretConsumerKind::ConnectorCredential
        ) || (self.consumer.kind == SecretConsumerKind::McpEnvironment
            && self.consumer.slot == "BEARER_TOKEN")
    }
}

/// The uses offered by this computer's proxies and MCP servers. A read that fails leaves its uses
/// out and returns a note that says so.
pub(super) async fn load_choices(
    connection: &NativeConnection,
) -> (Vec<ConsumerChoice>, Option<&'static str>) {
    let mut choices = Vec::new();
    let mut notice = None;
    match connection.load_network_settings().await {
        Ok(view) => {
            for proxy in view.configuration.proxies {
                choices.push(ConsumerChoice {
                    consumer: SecretConsumer {
                        kind: SecretConsumerKind::ProxyPassword,
                        id: proxy.id,
                        slot: "password".to_owned(),
                    },
                    label: format!("Proxy {} · password (this machine)", proxy.label),
                });
            }
        }
        Err(_) => notice = notice.or(Some("Some uses aren't available right now.")),
    }
    let mut after: Option<String> = None;
    let mut pages = 0;
    loop {
        match connection.list_mcp_settings(after.take()).await {
            Ok(page) => {
                pages += 1;
                for row in &page.items {
                    push_mcp_uses(row, &mut choices);
                }
                match page.next_after {
                    Some(next) if pages < MAX_PAGES => after = Some(next),
                    Some(_) => {
                        notice = notice.or(Some(
                            "Only some MCP servers are listed. See Extensions & MCP for the rest.",
                        ));
                        break;
                    }
                    None => break,
                }
            }
            Err(_) => {
                notice = notice.or(Some("Some uses aren't available right now."));
                break;
            }
        }
    }
    choices.sort_by(|a, b| a.consumer.cmp(&b.consumer));
    choices.dedup_by(|a, b| a.consumer == b.consumer);
    (choices, notice)
}

/// The uses one MCP server offers: its bearer token over HTTP, or each environment variable it
/// reads when it runs as a local program.
fn push_mcp_uses(row: &McpServerView, choices: &mut Vec<ConsumerChoice>) {
    let id = &row.reference.id;
    let label = &row.definition.label;
    match &row.definition.transport {
        McpTransport::StreamableHttp { .. } => choices.push(ConsumerChoice {
            consumer: SecretConsumer {
                kind: SecretConsumerKind::McpEnvironment,
                id: id.clone(),
                slot: "BEARER_TOKEN".to_owned(),
            },
            label: format!("MCP {label} · bearer token (this machine)"),
        }),
        McpTransport::Stdio { environment, .. } => {
            for binding in environment {
                choices.push(ConsumerChoice {
                    consumer: SecretConsumer {
                        kind: SecretConsumerKind::McpEnvironment,
                        id: id.clone(),
                        slot: binding.name.clone(),
                    },
                    label: format!("MCP {label} · {}", binding.name),
                });
            }
        }
    }
}

/// The short name a use's kind has in the form.
fn kind_label(kind: SecretConsumerKind) -> &'static str {
    match kind {
        SecretConsumerKind::ToolEnvironment => "tool",
        SecretConsumerKind::HookEnvironment => "hook",
        SecretConsumerKind::ConnectorCredential => "connector",
        SecretConsumerKind::McpEnvironment => "MCP server",
        SecretConsumerKind::ProxyPassword => "proxy",
    }
}

/// An ID for a new record. The app makes it, so a retried save finds the same record. A clock
/// reading and a counter keep two adds from matching.
fn new_id() -> String {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or_default();
    format!("secret-{millis}-{sequence}")
}

/// A single-line field, filled with `text` when there is some.
fn field(
    cx: &mut Context<SecretsPage>,
    placeholder: &'static str,
    masked: bool,
    text: &str,
) -> Entity<TextInput> {
    let input = cx.new(|cx| TextInput::new(cx, placeholder, false, masked));
    if !text.is_empty() {
        input.update(cx, |input, cx| input.set_text(text, cx));
    }
    input
}

/// The form for one secret. What is typed stays here until a save is accepted or the form is
/// discarded.
pub(super) struct SecretEditor {
    /// The record's ID: the saved one when editing, a new one otherwise. A retried save reuses it.
    pub(super) id: String,
    /// The revision being replaced. None for a new record.
    pub(super) expected_revision: Option<i64>,
    /// The saved definition, with its uses sorted. None for a new record.
    pub(super) baseline: Option<SecretDefinition>,
    /// The project the secret belongs to. None means this computer only.
    pub(super) project_id: Option<String>,
    pub(super) consumers: Vec<SecretConsumer>,
    pub(super) name: Entity<TextInput>,
    pub(super) expiry: Entity<TextInput>,
    /// The value to write. Blank keeps the saved value.
    pub(super) value: Entity<TextInput>,
    pub(super) message: Option<String>,
}

impl SecretEditor {
    /// An empty form for a new secret in the given scope.
    pub(super) fn add(project_id: Option<String>, cx: &mut Context<SecretsPage>) -> Self {
        Self {
            id: new_id(),
            expected_revision: None,
            baseline: None,
            project_id,
            consumers: Vec::new(),
            name: field(cx, "Name", false, ""),
            expiry: field(cx, "Unix seconds, optional", false, ""),
            value: field(cx, "Value", true, ""),
            message: None,
        }
    }

    /// The form for a saved secret. Its value is never loaded, so a blank value keeps it.
    pub(super) fn edit(view: &SecretView, cx: &mut Context<SecretsPage>) -> Self {
        let mut baseline = view.definition.clone();
        baseline.consumers.sort();
        let expiry = baseline
            .expires_at
            .map(|at| at.to_string())
            .unwrap_or_default();
        Self {
            id: view.reference.id.clone(),
            expected_revision: Some(view.reference.revision),
            project_id: baseline.project_id.clone(),
            consumers: baseline.consumers.clone(),
            name: field(cx, "Name", false, &baseline.name),
            expiry: field(cx, "Unix seconds, optional", false, &expiry),
            value: field(cx, "Leave blank to keep the value", true, ""),
            message: None,
            baseline: Some(baseline),
        }
    }

    /// The typed values as a definition, and the value to write (None keeps the saved one).
    pub(super) fn definition(
        &self,
        cx: &App,
    ) -> Result<(SecretDefinition, Option<SecretInput>), String> {
        let name = self.name.read(cx).text().trim().to_owned();
        if name.is_empty() {
            return Err("Give the secret a name.".to_owned());
        }
        let expiry = self.expiry.read(cx).text().trim();
        let expires_at = if expiry.is_empty() {
            None
        } else {
            let seconds = expiry
                .parse::<i64>()
                .map_err(|_| "Expiry must be whole Unix seconds, or blank.".to_owned())?;
            Some(seconds)
        };
        let value = self.value.read(cx).text();
        let replacement = (!value.is_empty()).then(|| SecretInput::new(value.to_owned()));
        let mut consumers = self.consumers.clone();
        consumers.sort();
        let definition = SecretDefinition {
            name,
            project_id: self.project_id.clone(),
            consumers,
            expires_at,
        };
        Ok((definition, replacement))
    }
}

/// The add or edit form. `uses` are the choices for this scope. A saved use that is not among
/// them is shown with a way to remove it.
pub(super) fn form(
    editor: &SecretEditor,
    uses: &[ConsumerChoice],
    project_available: bool,
    busy: bool,
    cx: &mut Context<SecretsPage>,
    theme: Theme,
) -> impl IntoElement {
    let machine_scope = segment(
        ("secret-scope", 0_usize),
        "This machine",
        editor.project_id.is_none(),
        theme,
    )
    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.set_scope(false, cx)));
    let project_scope = segment(
        ("secret-scope", 1_usize),
        "This project",
        editor.project_id.is_some(),
        theme,
    );
    let project_scope = if project_available {
        project_scope.on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.set_scope(true, cx)))
    } else {
        project_scope
    };
    let scope = div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(6.))
                .child(machine_scope)
                .child(project_scope),
        )
        .when(!project_available, |scope| {
            scope.child(note(
                "Choose a project above to scope a secret to it.",
                theme,
            ))
        });

    let mut uses_list = div().flex().flex_col();
    if uses.is_empty() {
        uses_list = uses_list.child(note("No uses are available for this scope.", theme));
    }
    for (index, choice) in uses.iter().enumerate() {
        let selected = editor.consumers.contains(&choice.consumer);
        let allow_consumer = choice.consumer.clone();
        let deny_consumer = choice.consumer.clone();
        let allow = cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.set_use(allow_consumer.clone(), true, cx)
        });
        let deny = cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.set_use(deny_consumer.clone(), false, cx)
        });
        let toggle = on_off(("secret-use", index), selected, theme, allow, deny);
        uses_list = uses_list.child(
            div()
                .py(px(8.))
                .border_b_1()
                .border_color(theme.line)
                .child(labelled(choice.label.clone(), toggle, theme)),
        );
    }
    for (index, consumer) in editor.consumers.iter().enumerate() {
        if uses.iter().any(|choice| choice.consumer == *consumer) {
            continue;
        }
        let remove_consumer = consumer.clone();
        let remove = cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.set_use(remove_consumer.clone(), false, cx)
        });
        uses_list = uses_list.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .py(px(8.))
                .child(note(
                    format!(
                        "Saved use not available right now: {} {} {}",
                        kind_label(consumer.kind),
                        consumer.id,
                        consumer.slot
                    ),
                    theme,
                ))
                .child(
                    outline_button(("secret-unlink", index), "Remove use", theme).on_click(remove),
                ),
        );
    }

    let discard = cx.listener(|this, _: &ClickEvent, _, cx| this.discard(cx));
    let save = cx.listener(|this, _: &ClickEvent, _, cx| this.save(cx));
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(field_row("Name", input_box(editor.name.clone(), theme), theme))
        .child(field_row("Scope", scope, theme))
        .child(field_row(
            "New value (write-only)",
            input_box(editor.value.clone(), theme),
            theme,
        ))
        .child(note(
            "Leave blank to keep the current value. Revoking is separate. This field does not accept multi-line secrets such as key files.",
            theme,
        ))
        .child(field_row(
            "Expiry (Unix seconds, optional)",
            input_at(editor.expiry.clone(), theme, 220.),
            theme,
        ))
        .child(section("Where this secret can be used", uses_list))
        .child(note(
            "A process you allow may reveal the secret it receives. Allowing a use does not add sandboxing, network access or tool and connector permissions.",
            theme,
        ));
    if busy {
        body = body.child(note("Saving…", theme));
    }
    if let Some(message) = &editor.message {
        body = body.child(note(message.clone(), theme));
    }
    body = body.child(
        div()
            .flex()
            .flex_row()
            .gap(px(8.))
            .child(outline_button("secret-discard", "Cancel", theme).on_click(discard))
            .child(outline_button("secret-save", "Save", theme).on_click(save)),
    );
    body
}

/// A field with its name above it.
fn field_row(title: &'static str, control: impl IntoElement, theme: Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .text_size(px(13.))
                .text_color(theme.secondary)
                .child(title),
        )
        .child(control)
}

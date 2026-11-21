//! Secrets: the named secrets the daemon keeps for tools, hooks, connectors and servers. The page
//! lists them, adds and changes them, shows each one's activity, and revokes or deletes one after a
//! second click. Values are typed once and never shown again.

use super::layout::{change_failure, note, outline_button, run, section, segment};
use super::secrets_editor::{self, ConsumerChoice, SecretEditor};
use crate::session::Session;
use crate::theme::{px, Theme};
use gpui::{div, prelude::*, ClickEvent, Context, Div, Render, Window};
use kanto_client::projects::ProjectConnection;
use kanto_client::secrets::SecretsConnection;
use kanto_contracts::projects::ProjectDirectory;
use kanto_contracts::secrets::{
    ChangeSecretRequest, SaveSecretRequest, SecretAuditAction, SecretAuditView, SecretConsumer,
    SecretView,
};
use kanto_frontend_shared::presentation::secrets::state_label;

/// The two ways a secret leaves use.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Removal {
    Revoke,
    Delete,
}

impl Removal {
    fn label(self) -> &'static str {
        match self {
            Self::Revoke => "Revoke",
            Self::Delete => "Delete",
        }
    }

    fn confirm_label(self) -> &'static str {
        match self {
            Self::Revoke => "Confirm revoke",
            Self::Delete => "Confirm delete",
        }
    }

    fn failure(self) -> &'static str {
        match self {
            Self::Revoke => "revoke the secret",
            Self::Delete => "delete the secret",
        }
    }
}

/// The redacted history of one secret, read a page at a time.
struct Activity {
    id: String,
    entries: Vec<SecretAuditView>,
    next_before: Option<i64>,
}

/// The secrets settings page.
pub struct SecretsPage {
    session: Session,
    focus: gpui::FocusHandle,
    focus_pending: bool,
    projects: Vec<ProjectDirectory>,
    /// The project the page works in: the scope of a new secret, and the list filter.
    chosen: usize,
    /// Whether the list shows only the chosen project's secrets.
    project_only: bool,
    secrets: Vec<SecretView>,
    next_after: Option<String>,
    choices: Vec<ConsumerChoice>,
    /// Set when some uses could not be read.
    notice: Option<&'static str>,
    editor: Option<SecretEditor>,
    activity: Option<Activity>,
    /// A revoke or delete waits for a second click on the same secret.
    confirming: Option<(String, Removal)>,
    busy: bool,
    loaded: bool,
    failed: bool,
    message: Option<String>,
}

impl SecretsPage {
    /// Reads the page's daemon data again. The settings window calls this each time the page opens.
    pub fn on_open(&mut self, cx: &mut Context<Self>) {
        self.reload(cx);
    }

    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        Self {
            session,
            focus: cx.focus_handle(),
            focus_pending: false,
            projects: Vec::new(),
            chosen: 0,
            project_only: false,
            secrets: Vec::new(),
            next_after: None,
            choices: Vec::new(),
            notice: None,
            editor: None,
            activity: None,
            confirming: None,
            busy: false,
            loaded: false,
            failed: false,
            message: None,
        }
    }

    fn selected_project(&self) -> Option<String> {
        self.projects
            .get(self.chosen)
            .map(|project| project.id.clone())
    }

    /// Reads the projects, the first page of secrets in the chosen scope, and the uses offered.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        let chosen = self.chosen;
        let project_only = self.project_only;
        run(
            cx,
            async move {
                let projects = connection
                    .projects()
                    .await
                    .map_err(|error| error.to_string())?;
                let chosen = chosen.min(projects.len().saturating_sub(1));
                let project = projects.get(chosen).map(|project| project.id.clone());
                let filter = if project_only { project } else { None };
                let list = connection
                    .list_secrets(filter, None)
                    .await
                    .map_err(|error| error.to_string())?;
                let (choices, notice) = secrets_editor::load_choices(&connection).await;
                Ok::<_, String>((projects, chosen, list, choices, notice))
            },
            |page, result, cx| {
                match result {
                    Ok((projects, chosen, list, choices, notice)) => {
                        page.projects = projects;
                        page.chosen = chosen;
                        page.secrets = list.items;
                        page.next_after = list.next_after;
                        page.choices = choices;
                        page.notice = notice;
                        page.loaded = true;
                        page.failed = false;
                    }
                    Err(_) => page.failed = true,
                }
                cx.notify();
            },
        );
    }

    /// Reads the next page of the list.
    fn more(&mut self, cx: &mut Context<Self>) {
        let Some(after) = self.next_after.clone() else {
            return;
        };
        let project = if self.project_only {
            self.selected_project()
        } else {
            None
        };
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                connection
                    .list_secrets(project, Some(after))
                    .await
                    .map_err(|error| error.to_string())
            },
            |page, result, cx| {
                match result {
                    Ok(list) => {
                        page.secrets.extend(list.items);
                        page.next_after = list.next_after;
                    }
                    Err(_) => page.message = Some("Couldn't load more secrets.".to_owned()),
                }
                cx.notify();
            },
        );
    }

    fn choose_project(&mut self, index: usize, cx: &mut Context<Self>) {
        if index == self.chosen || self.editor.is_some() {
            return;
        }
        self.chosen = index;
        self.confirming = None;
        self.reload(cx);
    }

    fn set_project_only(&mut self, project_only: bool, cx: &mut Context<Self>) {
        if project_only == self.project_only || self.editor.is_some() {
            return;
        }
        self.project_only = project_only;
        self.reload(cx);
    }

    /// Opens an empty form. Its scope follows the list filter.
    fn add(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.editor.is_some() || self.choices.is_empty() {
            return;
        }
        let project_id = if self.project_only {
            self.selected_project()
        } else {
            None
        };
        self.editor = Some(SecretEditor::add(project_id, cx));
        self.focus_pending = true;
        self.message = None;
        cx.notify();
    }

    /// Opens the form for a saved secret, at the revision the page shows.
    fn edit(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.busy || self.editor.is_some() {
            return;
        }
        let Some(view) = self.secrets.get(index) else {
            return;
        };
        self.editor = Some(SecretEditor::edit(view, cx));
        self.focus_pending = true;
        self.message = None;
        cx.notify();
    }

    pub(super) fn discard(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.editor = None;
        cx.notify();
    }

    /// Sets the form's scope. The project scope needs a chosen project.
    pub(super) fn set_scope(&mut self, project: bool, cx: &mut Context<Self>) {
        let project_id = if project {
            self.selected_project()
        } else {
            None
        };
        if project && project_id.is_none() {
            return;
        }
        if let Some(editor) = self.editor.as_mut() {
            editor.project_id = project_id;
            cx.notify();
        }
    }

    /// Allows or refuses one use in the open form.
    pub(super) fn set_use(
        &mut self,
        consumer: SecretConsumer,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        editor.consumers.retain(|used| *used != consumer);
        if enabled {
            editor.consumers.push(consumer);
        }
        editor.message = None;
        cx.notify();
    }

    /// Sends the open form. The form stays open with its input when the save fails, and a retry
    /// reuses the record's ID.
    pub(super) fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        let (definition, replacement) = match editor.definition(cx) {
            Ok(parts) => parts,
            Err(message) => {
                editor.message = Some(message);
                cx.notify();
                return;
            }
        };
        if definition.consumers.is_empty() {
            editor.message = Some("Choose at least one place this secret can be used.".to_owned());
            cx.notify();
            return;
        }
        if editor.baseline.as_ref() == Some(&definition) && replacement.is_none() {
            editor.message = Some("Nothing has changed.".to_owned());
            cx.notify();
            return;
        }
        let request = SaveSecretRequest {
            id: editor.id.clone(),
            expected_revision: editor.expected_revision,
            definition,
            replacement,
        };
        editor.message = None;
        let connection = self.session.connection.clone();
        self.busy = true;
        run(
            cx,
            async move {
                connection
                    .save_secret(request)
                    .await
                    .map(|_| ())
                    .map_err(change_failure)
            },
            |page, result, cx| {
                page.busy = false;
                match result {
                    Ok(()) => {
                        page.editor = None;
                        page.reload(cx);
                    }
                    Err(error) => {
                        if let Some(editor) = page.editor.as_mut() {
                            editor.message = Some(format!(
                                "Couldn't save the secret: {error}. Your input was kept. Check the saved record before saving again."
                            ));
                        }
                    }
                }
                cx.notify();
            },
        );
    }

    /// The first click asks for confirmation; the second revokes or deletes the secret.
    fn remove(&mut self, index: usize, kind: Removal, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(secret) = self.secrets.get(index) else {
            return;
        };
        let key = (secret.reference.id.clone(), kind);
        if self.confirming.as_ref() != Some(&key) {
            self.confirming = Some(key);
            cx.notify();
            return;
        }
        self.confirming = None;
        let request = ChangeSecretRequest {
            reference: secret.reference.clone(),
        };
        let connection = self.session.connection.clone();
        self.busy = true;
        self.message = None;
        run(
            cx,
            async move {
                let result = match kind {
                    Removal::Revoke => connection.revoke_secret(request).await,
                    Removal::Delete => connection.delete_secret(request).await,
                };
                result.map(|_| ()).map_err(change_failure)
            },
            move |page, result, cx| {
                page.busy = false;
                match result {
                    Ok(()) => page.reload(cx),
                    Err(error) => {
                        page.message = Some(format!("Couldn't {}: {error}", kind.failure()));
                    }
                }
                cx.notify();
            },
        );
    }

    /// Reads the first page of one secret's activity.
    fn open_activity(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(secret) = self.secrets.get(index) else {
            return;
        };
        let id = secret.reference.id.clone();
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                let history = connection
                    .secret_audit(id.clone(), None)
                    .await
                    .map_err(|error| error.to_string())?;
                Ok::<_, String>((id, history))
            },
            |page, result, cx| {
                match result {
                    Ok((id, history)) => {
                        page.activity = Some(Activity {
                            id,
                            entries: history.entries,
                            next_before: history.next_before,
                        });
                    }
                    Err(error) => {
                        page.message = Some(format!("Couldn't read the activity: {error}"))
                    }
                }
                cx.notify();
            },
        );
    }

    /// Reads the next, older page of the open activity.
    fn more_activity(&mut self, cx: &mut Context<Self>) {
        let Some(activity) = self.activity.as_ref() else {
            return;
        };
        let Some(before) = activity.next_before else {
            return;
        };
        let id = activity.id.clone();
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                connection
                    .secret_audit(id, Some(before))
                    .await
                    .map_err(|error| error.to_string())
            },
            |page, result, cx| {
                match result {
                    Ok(history) => {
                        if let Some(activity) = page.activity.as_mut() {
                            activity.entries.extend(history.entries);
                            activity.next_before = history.next_before;
                        }
                    }
                    Err(error) => {
                        page.message = Some(format!("Couldn't read the activity: {error}"))
                    }
                }
                cx.notify();
            },
        );
    }

    fn close_activity(&mut self, cx: &mut Context<Self>) {
        self.activity = None;
        cx.notify();
    }

    /// The label a removal button shows. While that removal waits for its second click, it asks
    /// for the click.
    fn removal_label(&self, id: &str, kind: Removal) -> &'static str {
        let waiting = self
            .confirming
            .as_ref()
            .is_some_and(|(waiting_id, waiting_kind)| waiting_id == id && *waiting_kind == kind);
        if waiting {
            kind.confirm_label()
        } else {
            kind.label()
        }
    }

    fn toolbar(&self, cx: &mut Context<Self>, theme: Theme) -> Div {
        let add_ready = !self.busy && self.editor.is_none() && !self.choices.is_empty();
        let add = cx.listener(|this, _: &ClickEvent, _, cx| this.add(cx));
        let mut row = div().flex().flex_row().items_center().gap(px(8.));
        if !self.projects.is_empty() {
            let on = cx.listener(|this, _: &ClickEvent, _, cx| this.set_project_only(true, cx));
            let off = cx.listener(|this, _: &ClickEvent, _, cx| this.set_project_only(false, cx));
            row = row.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(2.))
                    .p(px(2.))
                    .rounded(px(8.))
                    .bg(theme.raised)
                    .child(segment("secrets-all", "All", !self.project_only, theme).on_click(off))
                    .child(
                        segment(
                            "secrets-project-only",
                            "This project",
                            self.project_only,
                            theme,
                        )
                        .on_click(on),
                    ),
            );
        }
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(note("Secrets", theme))
            .child(
                row.child(
                    outline_button("secrets-add", "+ Add secret", theme)
                        .bg(theme.primary)
                        .text_color(theme.on_primary)
                        .when(!add_ready, |button| button.opacity(0.5))
                        .on_click(add),
                ),
            )
    }

    fn project_section(&self, cx: &mut Context<Self>, theme: Theme) -> impl IntoElement {
        let mut choices = div().flex().flex_row().flex_wrap().gap(px(6.));
        for (index, project) in self.projects.iter().enumerate() {
            let choose =
                cx.listener(move |this, _: &ClickEvent, _, cx| this.choose_project(index, cx));
            choices = choices.child(
                segment(
                    ("secrets-project", index),
                    &project.label,
                    index == self.chosen,
                    theme,
                )
                .on_click(choose),
            );
        }
        section("Project", choices)
    }

    fn list_section(&self, cx: &mut Context<Self>, theme: Theme) -> impl IntoElement {
        let mut list = div()
            .flex()
            .flex_col()
            .rounded(px(12.))
            .border_1()
            .border_color(theme.line)
            .bg(theme.panel)
            .overflow_hidden();
        if self.secrets.is_empty() {
            list = list.child(
                div()
                    .h(px(76.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(note("No secrets yet", theme)),
            );
        }
        for (index, secret) in self.secrets.iter().enumerate() {
            list = list.child(
                div()
                    .id(("secret-open", index))
                    .cursor_pointer()
                    .hover(move |s| s.bg(theme.hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.edit(index, cx)))
                    .child(super::layout::compact_row(
                        &secret.definition.name,
                        &format!(
                            "{} · {} permitted uses",
                            state_label(secret.state),
                            secret.definition.consumers.len()
                        ),
                        note("›", theme),
                        theme,
                    )),
            );
        }
        let mut body = div().flex().flex_col().gap(px(8.)).child(list);
        if self.next_after.is_some() {
            let more = cx.listener(|this, _: &ClickEvent, _, cx| this.more(cx));
            body = body.child(
                div().child(outline_button("secrets-more", "More secrets", theme).on_click(more)),
            );
        }
        body
    }

    fn secret_row(
        &self,
        index: usize,
        secret: &SecretView,
        cx: &mut Context<Self>,
        theme: Theme,
    ) -> Div {
        let mut details = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(14.))
                    .text_color(theme.text)
                    .child(secret.definition.name.clone()),
            )
            .child(note(
                format!(
                    "{} · {} permitted uses · stored in a protected file",
                    state_label(secret.state),
                    secret.definition.consumers.len()
                ),
                theme,
            ));
        if let Some(expires_at) = secret.definition.expires_at {
            details = details.child(note(format!("Expiry (Unix seconds): {expires_at}"), theme));
        }
        let edit = cx.listener(move |this, _: &ClickEvent, _, cx| this.edit(index, cx));
        let activity =
            cx.listener(move |this, _: &ClickEvent, _, cx| this.open_activity(index, cx));
        let revoke =
            cx.listener(move |this, _: &ClickEvent, _, cx| this.remove(index, Removal::Revoke, cx));
        let delete =
            cx.listener(move |this, _: &ClickEvent, _, cx| this.remove(index, Removal::Delete, cx));
        let revoke_label = self.removal_label(&secret.reference.id, Removal::Revoke);
        let delete_label = self.removal_label(&secret.reference.id, Removal::Delete);
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(13.))
            .py(px(8.))
            .border_b_1()
            .border_color(theme.line)
            .child(details)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(6.))
                    .child(outline_button(("secret-edit", index), "Edit", theme).on_click(edit))
                    .child(
                        outline_button(("secret-activity", index), "Activity", theme)
                            .on_click(activity),
                    )
                    .child(
                        outline_button(("secret-revoke", index), revoke_label, theme)
                            .on_click(revoke),
                    )
                    .child(
                        outline_button(("secret-delete", index), delete_label, theme)
                            .on_click(delete),
                    ),
            )
    }

    fn activity_section(
        &self,
        activity: &Activity,
        cx: &mut Context<Self>,
        theme: Theme,
    ) -> impl IntoElement {
        let mut body = div().flex().flex_col().gap(px(8.));
        if activity.entries.is_empty() {
            body = body.child(note("No activity yet.", theme));
        }
        for entry in &activity.entries {
            body = body.child(note(
                format!(
                    "{} · {} · version {}",
                    entry.at,
                    action_label(&entry.action),
                    entry.reference.revision
                ),
                theme,
            ));
        }
        if activity.next_before.is_some() {
            let older = cx.listener(|this, _: &ClickEvent, _, cx| this.more_activity(cx));
            body = body.child(
                outline_button("secrets-activity-older", "Older activity", theme).on_click(older),
            );
        }
        let close = cx.listener(|this, _: &ClickEvent, _, cx| this.close_activity(cx));
        body = body.child(
            outline_button("secrets-activity-close", "Close activity", theme).on_click(close),
        );
        section("Redacted activity", body)
    }
}

/// What an audit entry says happened, in plain words.
fn action_label(action: &SecretAuditAction) -> &'static str {
    match action {
        SecretAuditAction::Created => "Created",
        SecretAuditAction::Replaced => "Value replaced",
        SecretAuditAction::MetadataChanged => "Details changed",
        SecretAuditAction::Revoked => "Revoked",
        SecretAuditAction::Deleted => "Deleted",
        SecretAuditAction::Resolved => "Provided to a use",
    }
}

impl Render for SecretsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        if std::mem::take(&mut self.focus_pending) {
            window.focus(&self.focus);
        }
        if self.failed {
            let retry = cx.listener(|this, _: &ClickEvent, _, cx| this.reload(cx));
            return div()
                .flex()
                .flex_col()
                .child(note("Couldn't load the secrets.", theme))
                .child(outline_button("secrets-retry", "Try again", theme).on_click(retry));
        }
        if !self.loaded {
            return div().flex().flex_col().child(note("Loading…", theme));
        }
        let mut page = div().flex().flex_col().gap(px(8.));
        if self.project_only && self.projects.len() > 1 {
            page = page.child(self.project_section(cx, theme));
        }
        page = page.child(self.toolbar(cx, theme));
        if let Some(message) = &self.message {
            page = page.child(note(message.clone(), theme));
        }
        if let Some(notice) = self.notice {
            page = page.child(note(notice, theme));
        }
        if self.editor.is_some() && self.choices.is_empty() {
            page = page.child(note(
                "Adding a secret needs a tool, hook, connector, MCP server or proxy that accepts one. Secrets are not shared with every process.",
                theme,
            ));
        }
        page = page.child(self.list_section(cx, theme));
        if let Some(editor) = self.editor.as_ref().filter(|_| self.activity.is_none()) {
            let project_scope = editor.project_id.is_some();
            let uses: Vec<ConsumerChoice> = self
                .choices
                .iter()
                .filter(|choice| !(project_scope && choice.machine_only()))
                .cloned()
                .collect();
            let mut body = div().child(secrets_editor::form(
                editor,
                &uses,
                self.selected_project().is_some(),
                self.busy,
                cx,
                theme,
            ));
            if let Some((index, secret)) = self
                .secrets
                .iter()
                .enumerate()
                .find(|(_, s)| s.reference.id == editor.id)
            {
                body = body.child(self.secret_row(index, secret, cx, theme));
            }
            page = page.child(super::modal::render(
                if editor.baseline.is_some() {
                    "Edit secret"
                } else {
                    "Add secret"
                },
                body,
                div(),
                theme,
                window,
                cx,
                Self::discard,
            ));
        }
        if let Some(activity) = &self.activity {
            page = page.child(super::modal::render(
                "Activity",
                self.activity_section(activity, cx, theme),
                div(),
                theme,
                window,
                cx,
                Self::close_activity,
            ));
        }
        div().child(
            page.id("secrets-settings")
                .track_focus(&self.focus)
                .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" {
                        if this.activity.is_some() {
                            this.close_activity(cx);
                        } else if this.editor.is_some() {
                            this.discard(cx);
                        }
                        cx.stop_propagation();
                    }
                })),
        )
    }
}

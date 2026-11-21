//! Hooks are revisioned definitions. Editing, importing and testing use the same calls as the web UI.

use super::layout::{
    card, change_failure, compact_row, compact_section, empty, input_box, note, outline_button,
    run, switch, tall_box,
};
use super::modal::render as modal;
use crate::composer::input::TextInput;
use crate::dropdown;
use crate::icons::{icon, CHECK, SEND, SET_HOOKS, TOOL_EDIT};
use crate::session::Session;
use crate::theme::{px, Theme};
use gpui::{div, prelude::*, AnyElement, ClickEvent, Context, Div, Entity, Render, Window};
use kanto_client::connection::ClientError;
use kanto_client::hooks::HooksConnection;
use kanto_contracts::hooks::*;
use std::future::Future;

const EVENTS: [HookEventKind; 7] = [
    HookEventKind::BeforeRun,
    HookEventKind::BeforeTool,
    HookEventKind::AfterTool,
    HookEventKind::AfterFileEdit,
    HookEventKind::BeforeSuccess,
    HookEventKind::Finished,
    HookEventKind::Failed,
];

struct HookEditor {
    id: Option<String>,
    revision: i64,
    baseline: HookDraft,
    name: Entity<TextInput>,
    command: Entity<TextInput>,
    arguments: Entity<TextInput>,
    directory: Entity<TextInput>,
    cwd: Entity<TextInput>,
    globs: Entity<TextInput>,
    timeout: Entity<TextInput>,
    scope_id: Entity<TextInput>,
    action_json: Entity<TextInput>,
    bot: Entity<TextInput>,
    destination: Entity<TextInput>,
    event: HookEventKind,
    scope: usize,
    required: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Menu {
    Event,
    Scope,
}

pub struct HooksPage {
    session: Session,
    hooks: Vec<HookDefinition>,
    query: Entity<TextInput>,
    import_text: Entity<TextInput>,
    editor: Option<HookEditor>,
    importing: bool,
    permissions_open: bool,
    import_preview: Option<Vec<HookDraft>>,
    menu: Option<Menu>,
    activity: Option<HookActivityPage>,
    activity_tab: bool,
    test_preview: Option<HookTestPreview>,
    confirming: bool,
    discard_confirming: bool,
    focus: gpui::FocusHandle,
    focus_pending: bool,
    loaded: bool,
    failed: bool,
    busy: bool,
    message: Option<String>,
}

impl HooksPage {
    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| TextInput::new(cx, "Search hooks", false, false));
        cx.observe(&query, |_, _, cx| cx.notify()).detach();
        Self {
            session,
            hooks: Vec::new(),
            query,
            import_text: cx.new(|cx| TextInput::new(cx, "Hooks as JSON", true, false)),
            editor: None,
            importing: false,
            permissions_open: false,
            import_preview: None,
            menu: None,
            activity: None,
            activity_tab: false,
            test_preview: None,
            confirming: false,
            discard_confirming: false,
            focus: cx.focus_handle(),
            focus_pending: false,
            loaded: false,
            failed: false,
            busy: false,
            message: None,
        }
    }

    pub fn on_open(&mut self, cx: &mut Context<Self>) {
        self.reload(cx);
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        run(
            cx,
            async move { connection.hooks().await.map_err(change_failure) },
            |page, result, cx| {
                match result {
                    Ok(mut hooks) => {
                        hooks.sort_by(|a, b| (a.draft.order, &a.id).cmp(&(b.draft.order, &b.id)));
                        page.hooks = hooks;
                        page.loaded = true;
                        page.failed = false;
                    }
                    Err(error) => {
                        page.failed = true;
                        page.message = Some(error.to_string());
                    }
                }
                cx.notify();
            },
        );
    }

    fn perform<F>(&mut self, cx: &mut Context<Self>, action: &'static str, work: F)
    where
        F: Future<Output = Result<(), ClientError>> + Send + 'static,
    {
        if self.busy {
            return;
        }
        self.busy = true;
        self.message = None;
        self.confirming = false;
        run(
            cx,
            async move { work.await.map_err(change_failure) },
            move |page, result, cx| {
                page.busy = false;
                match result {
                    Ok(()) => {
                        if action == "remove the hook" {
                            page.editor = None;
                        }
                        if action == "test the hook" {
                            page.load_activity(false, cx);
                        }
                        page.reload(cx);
                    }
                    Err(error) => page.message = Some(format!("Couldn't {action}: {error}")),
                }
                cx.notify();
            },
        );
    }

    fn set_enabled(&mut self, index: usize, enabled: bool, cx: &mut Context<Self>) {
        let Some(hook) = self.hooks.get(index) else {
            return;
        };
        let (id, expected_revision) = (hook.id.clone(), hook.revision);
        let connection = self.session.connection.clone();
        self.perform(cx, "change the hook", async move {
            let mutation_id = connection.hook_identity().await?;
            connection
                .enable_hook(HookEnableRequest {
                    id,
                    expected_revision,
                    mutation_id,
                    enabled,
                })
                .await
                .map(|_| ())
        });
    }

    fn open(&mut self, index: Option<usize>, template: usize, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let saved = index.and_then(|index| self.hooks.get(index)).cloned();
        let draft = saved
            .as_ref()
            .map(|hook| hook.draft.clone())
            .unwrap_or_else(|| {
                new_draft(
                    template,
                    self.hooks.iter().map(|h| h.draft.order).max().unwrap_or(-1) + 1,
                )
            });
        self.editor = Some(HookEditor::new(
            saved.as_ref().map(|hook| hook.id.clone()),
            saved.as_ref().map_or(0, |hook| hook.revision),
            draft,
            cx,
        ));
        self.activity = None;
        self.activity_tab = false;
        self.test_preview = None;
        self.confirming = false;
        self.discard_confirming = false;
        self.message = None;
        self.focus_pending = true;
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let dirty = self.editor.as_ref().is_some_and(|editor| {
            editor.id.is_none() || !editor.value(cx).is_ok_and(|draft| draft == editor.baseline)
        }) || (self.importing && !self.import_text.read(cx).text().is_empty());
        if dirty && !self.discard_confirming {
            self.discard_confirming = true;
            self.message =
                Some("Discard hook edits? Your changes are lost. Choose Discard to close.".into());
        } else {
            self.editor = None;
            self.importing = false;
            self.import_preview = None;
            self.menu = None;
            self.message = None;
            self.discard_confirming = false;
        }
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(editor) = &self.editor else {
            return;
        };
        let draft = match editor.value(cx) {
            Ok(draft) => draft,
            Err(error) => {
                self.message = Some(error);
                cx.notify();
                return;
            }
        };
        let saved_id = editor.id.clone();
        let expected_revision = editor.revision;
        let connection = self.session.connection.clone();
        self.busy = true;
        self.message = None;
        run(
            cx,
            async move {
                let id = match saved_id {
                    Some(id) => id,
                    None => connection.hook_identity().await.map_err(change_failure)?,
                };
                let mutation_id = connection.hook_identity().await.map_err(change_failure)?;
                connection
                    .save_hook(HookSaveRequest {
                        id,
                        expected_revision,
                        mutation_id,
                        draft,
                    })
                    .await
                    .map_err(change_failure)
            },
            |page, result, cx| {
                page.busy = false;
                match result {
                    Ok(saved) => {
                        // Preserve text typed while the save was in flight.
                        if page
                            .editor
                            .as_ref()
                            .is_some_and(|e| e.value(cx).is_ok_and(|draft| draft == saved.draft))
                        {
                            page.editor = None;
                        } else if let Some(editor) = &mut page.editor {
                            editor.id = Some(saved.id);
                            editor.revision = saved.revision;
                            editor.baseline = saved.draft;
                        }
                        page.reload(cx);
                    }
                    Err(error) => page.message = Some(format!("Couldn't save the hook: {error}")),
                }
                cx.notify();
            },
        );
    }

    fn move_hook(&mut self, index: usize, by: isize, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let target = index as isize + by;
        if target < 0 || target as usize >= self.hooks.len() {
            return;
        }
        let mut hooks = self.hooks.clone();
        hooks.swap(index, target as usize);
        let connection = self.session.connection.clone();
        self.perform(cx, "move the hook", async move {
            for (order, hook) in hooks.into_iter().enumerate() {
                if hook.draft.order == order as i32 {
                    continue;
                }
                let mut draft = hook.draft;
                draft.order = order as i32;
                let mutation_id = connection.hook_identity().await?;
                connection
                    .save_hook(HookSaveRequest {
                        id: hook.id,
                        expected_revision: hook.revision,
                        mutation_id,
                        draft,
                    })
                    .await?;
            }
            Ok(())
        });
    }

    fn delete(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(editor) = &self.editor else {
            return;
        };
        let Some(id) = editor.id.clone() else {
            return;
        };
        let expected_revision = editor.revision;
        if !self.confirming {
            self.confirming = true;
            cx.notify();
            return;
        }
        let connection = self.session.connection.clone();
        self.perform(cx, "remove the hook", async move {
            let mutation_id = connection.hook_identity().await?;
            connection
                .delete_hook(HookDeleteRequest {
                    id,
                    expected_revision,
                    mutation_id,
                    confirmed: true,
                })
                .await
        });
    }

    fn review_import(&mut self, cx: &mut Context<Self>) {
        match parse_import(self.import_text.read(cx).text()) {
            Ok(definitions) => {
                self.import_preview = Some(definitions);
                self.message = None;
            }
            Err(error) => {
                self.import_preview = None;
                self.message = Some(error);
            }
        }
        cx.notify();
    }

    fn import(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(drafts) = &self.import_preview else {
            return;
        };
        if parse_import(self.import_text.read(cx).text()).as_ref() != Ok(drafts) {
            self.review_import(cx);
            return;
        }
        let drafts = drafts.clone();
        let submitted = self.import_text.read(cx).text().to_owned();
        let connection = self.session.connection.clone();
        self.busy = true;
        run(
            cx,
            async move {
                let mut definitions = Vec::new();
                for draft in drafts {
                    definitions.push(HookSaveRequest {
                        id: connection.hook_identity().await.map_err(change_failure)?,
                        expected_revision: 0,
                        mutation_id: connection.hook_identity().await.map_err(change_failure)?,
                        draft,
                    });
                }
                connection
                    .import_hooks(HookImportRequest { definitions })
                    .await
                    .map_err(change_failure)
            },
            move |page, result, cx| {
                page.busy = false;
                match result {
                    Ok(_) => {
                        if page.import_text.read(cx).text() == submitted {
                            page.importing = false;
                            page.import_text
                                .update(cx, |input, cx| input.set_text("", cx));
                        }
                        page.import_preview = None;
                        page.reload(cx);
                    }
                    Err(error) => page.message = Some(format!("Couldn't import hooks: {error}")),
                }
                cx.notify();
            },
        );
    }

    fn load_activity(&mut self, more: bool, cx: &mut Context<Self>) {
        let Some(id) = self.editor.as_ref().and_then(|editor| editor.id.clone()) else {
            return;
        };
        let before_sequence = if more {
            self.activity.as_ref().and_then(|a| a.next_before)
        } else {
            None
        };
        let connection = self.session.connection.clone();
        let expected_id = id.clone();
        run(
            cx,
            async move {
                connection
                    .hook_activity(HookActivityRequest {
                        hook_id: Some(id),
                        before_sequence,
                        limit: 20,
                    })
                    .await
                    .map_err(change_failure)
            },
            move |page, result, cx| {
                if page.editor.as_ref().and_then(|e| e.id.as_deref()) != Some(expected_id.as_str())
                {
                    return;
                }
                match result {
                    Ok(mut activity) => {
                        if more {
                            if let Some(previous) = &page.activity {
                                let mut rows = previous.invocations.clone();
                                rows.append(&mut activity.invocations);
                                activity.invocations = rows;
                            }
                        }
                        page.activity = Some(activity);
                    }
                    Err(error) => page.message = Some(format!("Couldn't load activity: {error}")),
                }
                cx.notify();
            },
        );
    }

    fn test(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(editor) = &self.editor else {
            return;
        };
        let Some(id) = editor.id.clone() else {
            return;
        };
        if !editor.value(cx).is_ok_and(|draft| draft == editor.baseline) {
            self.message = Some("Save your edits before testing.".into());
            cx.notify();
            return;
        }
        let expected_revision = editor.revision;
        let connection = self.session.connection.clone();
        if let Some(preview) = self.test_preview.take() {
            if !preview.support.available {
                return;
            }
            self.perform(cx, "test the hook", async move {
                let operation_id = connection.hook_identity().await?;
                connection
                    .test_hook(HookTestRequest {
                        id,
                        expected_revision,
                        operation_id,
                        confirmed_effects: true,
                    })
                    .await
                    .map(|_| ())
            });
        } else {
            self.busy = true;
            run(
                cx,
                async move {
                    connection
                        .preview_hook_test(id, expected_revision)
                        .await
                        .map_err(change_failure)
                },
                |page, result, cx| {
                    page.busy = false;
                    match result {
                        Ok(preview) => page.test_preview = Some(preview),
                        Err(error) => {
                            page.message = Some(format!("Couldn't preview this test: {error}"))
                        }
                    }
                    cx.notify();
                },
            );
        }
    }

    fn choice(&self, menu: Menu, label: &str, cx: &mut Context<Self>, theme: Theme) -> AnyElement {
        let trigger = outline_button(
            if menu == Menu::Event {
                "hook-event"
            } else {
                "hook-scope"
            },
            &format!("{label}  ⌄"),
            theme,
        )
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            if !this.busy {
                this.menu = if this.menu == Some(menu) {
                    None
                } else {
                    Some(menu)
                };
                cx.notify();
            }
        }));
        let mut options = dropdown::surface(theme).min_w(px(220.));
        if self.menu == Some(menu) {
            let labels: Vec<&str> = if menu == Menu::Event {
                EVENTS.iter().map(|event| event_label(*event)).collect()
            } else {
                vec!["Everywhere", "One project", "One bot"]
            };
            for (index, label) in labels.into_iter().enumerate() {
                options = options.child(
                    outline_button(("hook-choice", index), label, theme)
                        .border_0()
                        .justify_start()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if let Some(editor) = &mut this.editor {
                                if menu == Menu::Event {
                                    editor.event = EVENTS[index];
                                    if !editor.event.is_gate() {
                                        editor.required = false;
                                    }
                                } else {
                                    editor.scope = index;
                                }
                            }
                            this.menu = None;
                            this.test_preview = None;
                            cx.notify();
                        })),
                );
            }
        }
        let mut choice = div().flex().flex_col().gap(px(4.)).child(trigger);
        if self.menu == Some(menu) {
            choice = choice.child(options);
        }
        choice.into_any_element()
    }

    fn editor_dialog(&self, window: &Window, cx: &mut Context<Self>, theme: Theme) -> AnyElement {
        let editor = self.editor.as_ref().unwrap();
        let mut body = div().flex().flex_col().gap(px(12.));
        if editor.id.is_some() {
            body = body.child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        outline_button("hook-setup", "Setup", theme).on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.activity_tab = false;
                                cx.notify();
                            },
                        )),
                    )
                    .child(outline_button("hook-activity", "Activity", theme).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.activity_tab = true;
                            this.load_activity(false, cx);
                            cx.notify();
                        }),
                    )),
            );
        }
        if self.activity_tab {
            body = body.child(
                outline_button(
                    "hook-test",
                    if self.test_preview.is_some() {
                        "Confirm test"
                    } else {
                        "Test"
                    },
                    theme,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.test(cx))),
            );
            if let Some(preview) = &self.test_preview {
                body = body
                    .child(note(preview.consequence.clone(), theme))
                    .child(note(preview.support.reason.clone(), theme));
            }
            let mut list = card(theme);
            match &self.activity {
                None => {}
                Some(activity) => {
                    if activity.invocations.is_empty() {
                        list = list.child(empty("Hasn't run yet", theme));
                    }
                    for entry in &activity.invocations {
                        list = list.child(compact_row(
                            entry.state.label(),
                            &entry.summary,
                            div(),
                            theme,
                        ));
                    }
                    if activity.next_before.is_some() {
                        list = list.child(
                            outline_button("hook-activity-more", "Show more", theme).on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.load_activity(true, cx)
                                }),
                            ),
                        );
                    }
                }
            }
            body = body.child(list);
        } else {
            body = body
                .child(field("Name", editor.name.clone(), false, theme))
                .child(
                    div()
                        .flex()
                        .gap(px(12.))
                        .child(div().flex_1().child(note("When", theme)).child(self.choice(
                            Menu::Event,
                            event_label(editor.event),
                            cx,
                            theme,
                        )))
                        .child(
                            div()
                                .flex_1()
                                .child(note("Where", theme))
                                .child(self.choice(
                                    Menu::Scope,
                                    ["Everywhere", "One project", "One bot"][editor.scope],
                                    cx,
                                    theme,
                                )),
                        ),
                );
            if editor.scope != 0 {
                body = body.child(field(
                    if editor.scope == 1 {
                        "Project directory ID"
                    } else {
                        "Bot ID"
                    },
                    editor.scope_id.clone(),
                    false,
                    theme,
                ));
            }
            if matches!(
                editor.baseline.action,
                HookAction::Command { .. }
                    | HookAction::ManagedFormatter { .. }
                    | HookAction::Check {
                        check: HookCheck::Command { .. }
                    }
            ) {
                body = body
                    .child(note("Run a command", theme))
                    .child(field("Command", editor.command.clone(), false, theme))
                    .child(field(
                        "Arguments (one per line)",
                        editor.arguments.clone(),
                        true,
                        theme,
                    ))
                    .child(field(
                        "Project directory ID",
                        editor.directory.clone(),
                        false,
                        theme,
                    ))
                    .child(field("Working directory", editor.cwd.clone(), false, theme));
            } else if matches!(
                editor.baseline.action,
                HookAction::ConnectorNotification { .. }
            ) {
                body = body
                    .child(field(
                        "Bot ID (not an agent profile)",
                        editor.bot.clone(),
                        false,
                        theme,
                    ))
                    .child(field(
                        "Allowed destination (source, conversation, thread, direct)",
                        editor.destination.clone(),
                        true,
                        theme,
                    ));
            } else {
                body = body.child(field(
                    "Action (typed JSON)",
                    editor.action_json.clone(),
                    true,
                    theme,
                ));
            }
            if editor.event == HookEventKind::AfterFileEdit {
                body = body.child(field(
                    "Files (optional, one pattern per line)",
                    editor.globs.clone(),
                    true,
                    theme,
                ));
            }
            let mut policy = card(theme);
            if editor.event.is_gate() {
                policy = policy.child(compact_row(
                    "Stop if this fails",
                    "",
                    switch("hook-required", editor.required, theme).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            if !this.busy {
                                if let Some(editor) = &mut this.editor {
                                    editor.required = !editor.required;
                                }
                                cx.notify();
                            }
                        },
                    )),
                    theme,
                ));
            }
            body = body.child(
                policy.child(compact_row(
                    "Timeout",
                    "Seconds",
                    div()
                        .w(px(80.))
                        .child(input_box(editor.timeout.clone(), theme)),
                    theme,
                )),
            );
        }
        if let Some(message) = &self.message {
            body = body.child(note(message.clone(), theme));
        }
        let mut footer = div().flex().items_center().justify_between().gap(px(8.));
        if editor.id.is_some() {
            footer = footer.child(
                outline_button(
                    "hook-remove",
                    if self.confirming {
                        "Confirm remove"
                    } else {
                        "Remove"
                    },
                    theme,
                )
                .text_color(theme.danger)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.delete(cx))),
            );
        }
        footer = footer.child(
            div()
                .flex()
                .gap(px(8.))
                .child(
                    outline_button(
                        "hook-cancel",
                        if self.discard_confirming {
                            "Discard"
                        } else {
                            "Cancel"
                        },
                        theme,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx))),
                )
                .child(
                    outline_button(
                        "hook-save",
                        if self.busy {
                            "Saving…"
                        } else if editor.id.is_some() {
                            "Save"
                        } else {
                            "Create"
                        },
                        theme,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.save(cx))),
                ),
        );
        modal(
            if editor.id.is_some() {
                &editor.baseline.name
            } else {
                "New hook"
            },
            body,
            footer,
            theme,
            window,
            cx,
            Self::close,
        )
    }
}

impl HookEditor {
    fn new(
        id: Option<String>,
        revision: i64,
        draft: HookDraft,
        cx: &mut Context<HooksPage>,
    ) -> Self {
        let input = |text: &str, multiline: bool, cx: &mut Context<HooksPage>| {
            let field = cx.new(|cx| TextInput::new(cx, "", multiline, false));
            field.update(cx, |input, cx| input.set_text(text, cx));
            cx.observe(&field, |page, _, cx| {
                page.discard_confirming = false;
                page.test_preview = None;
                page.confirming = false;
                cx.notify();
            })
            .detach();
            field
        };
        let command = match &draft.action {
            HookAction::Command { command }
            | HookAction::ManagedFormatter { command }
            | HookAction::Check {
                check: HookCheck::Command { command },
            } => Some(command),
            _ => None,
        };
        let (scope, scope_id) = match &draft.scope {
            HookScope::Machine => (0, ""),
            HookScope::Project { directory_id } => (1, directory_id.as_str()),
            HookScope::Bot { bot_id } => (2, bot_id.as_str()),
        };
        Self {
            id,
            revision,
            name: input(&draft.name, false, cx),
            command: input(command.map_or("", |c| c.executable.as_str()), false, cx),
            arguments: input(
                &command.map_or(String::new(), |c| c.arguments.join("\n")),
                true,
                cx,
            ),
            directory: input(command.map_or("", |c| c.directory_id.as_str()), false, cx),
            cwd: input(command.map_or(".", |c| c.cwd.as_str()), false, cx),
            globs: input(&draft.filter.file_globs.join("\n"), true, cx),
            timeout: input(&draft.timeout_seconds.to_string(), false, cx),
            scope_id: input(scope_id, false, cx),
            action_json: input(
                &serde_json::to_string_pretty(&draft.action).unwrap(),
                true,
                cx,
            ),
            bot: input(
                match &draft.action {
                    HookAction::ConnectorNotification { bot_id, .. } => bot_id,
                    _ => "",
                },
                false,
                cx,
            ),
            destination: input(
                &match &draft.action {
                    HookAction::ConnectorNotification { destination, .. } => {
                        serde_json::to_string_pretty(destination).unwrap()
                    }
                    _ => String::new(),
                },
                true,
                cx,
            ),
            event: draft.event,
            scope,
            required: draft.failure_policy == HookFailurePolicy::Required,
            baseline: draft,
        }
    }

    fn value(&self, cx: &gpui::App) -> Result<HookDraft, String> {
        let mut draft = self.baseline.clone();
        draft.name = self.name.read(cx).text().trim().to_owned();
        if draft.name.is_empty() {
            return Err("Add a name.".into());
        }
        draft.event = self.event;
        draft.scope = match self.scope {
            1 => HookScope::Project {
                directory_id: self.scope_id.read(cx).text().to_owned(),
            },
            2 => HookScope::Bot {
                bot_id: self.scope_id.read(cx).text().to_owned(),
            },
            _ => HookScope::Machine,
        };
        draft.timeout_seconds = self
            .timeout
            .read(cx)
            .text()
            .parse()
            .map_err(|_| "Timeout must be an integer in seconds.".to_owned())?;
        draft.failure_policy = if self.required && self.event.is_gate() {
            HookFailurePolicy::Required
        } else {
            HookFailurePolicy::Warn
        };
        draft.filter.file_globs = self
            .globs
            .read(cx)
            .text()
            .lines()
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect();
        match &mut draft.action {
            HookAction::Command { command }
            | HookAction::ManagedFormatter { command }
            | HookAction::Check {
                check: HookCheck::Command { command },
            } => {
                command.executable = self.command.read(cx).text().to_owned();
                let arguments = self.arguments.read(cx).text();
                if arguments != command.arguments.join("\n") {
                    command.arguments = arguments.split('\n').map(str::to_owned).collect();
                }
                command.directory_id = self.directory.read(cx).text().to_owned();
                command.cwd = self.cwd.read(cx).text().to_owned();
            }
            HookAction::ConnectorNotification {
                bot_id,
                destination,
            } => {
                *bot_id = self.bot.read(cx).text().to_owned();
                *destination =
                    serde_json::from_str(self.destination.read(cx).text()).map_err(|_| {
                        "Destination needs source_id, conversation_id, thread_id and direct."
                            .to_owned()
                    })?;
            }
            _ => {
                draft.action = serde_json::from_str(self.action_json.read(cx).text())
                    .map_err(|_| "Use a typed HookAction JSON object.".to_owned())?;
            }
        }
        Ok(draft)
    }
}

impl Render for HooksPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        if std::mem::take(&mut self.focus_pending) {
            window.focus(&self.focus);
        }
        let mut page = div()
            .id("hooks-settings")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap(px(24.))
            .mt(px(-2.))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && (this.editor.is_some() || this.importing) {
                    if this.menu.take().is_some() {
                        cx.notify();
                    } else {
                        this.close(cx);
                    }
                    cx.stop_propagation();
                }
            }));
        if self.failed {
            return page.child(note("Couldn't load hooks.", theme)).child(
                outline_button("hooks-retry", "Reload", theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.reload(cx))),
            );
        }
        if !self.loaded {
            return page.child(note("Loading…", theme));
        }
        let import_button = outline_button("hooks-import", "Import", theme).on_click(cx.listener(
            |this, _: &ClickEvent, _, cx| {
                if !this.busy {
                    this.importing = true;
                    this.import_preview = None;
                    this.discard_confirming = false;
                    this.message = None;
                    this.focus_pending = true;
                    cx.notify();
                }
            },
        ));
        let new_button = outline_button("hooks-new", "+ New hook", theme)
            .bg(theme.text)
            .text_color(theme.panel)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.open(None, 0, cx)));
        page = page.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().flex_1().child(input_box(self.query.clone(), theme)))
                .child(import_button)
                .child(new_button),
        );
        if !self.hooks.is_empty() {
            let mut list = card(theme);
            let query = self.query.read(cx).text().to_lowercase();
            let mut shown = 0;
            for (index, hook) in self.hooks.iter().enumerate() {
                let meta = format!(
                    "{} · {}",
                    event_label(hook.draft.event),
                    action_label(&hook.draft.action)
                );
                if !format!("{} {meta}", hook.draft.name)
                    .to_lowercase()
                    .contains(&query)
                {
                    continue;
                }
                let mut controls = div().flex().items_center().gap(px(8.));
                for (label, by, enabled) in
                    [("↑", -1, index > 0), ("↓", 1, index + 1 < self.hooks.len())]
                {
                    controls = controls.child(
                        outline_button(
                            (if by < 0 { "hook-up" } else { "hook-down" }, index),
                            label,
                            theme,
                        )
                        .border_0()
                        .px(px(3.))
                        .opacity(if enabled { 1. } else { 0.3 })
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| this.move_hook(index, by, cx),
                        )),
                    );
                }
                let enabled = hook.enabled;
                controls = controls.child(
                    switch(("hook-enabled", index), enabled, theme).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| this.set_enabled(index, !enabled, cx),
                    )),
                );
                list = list.child(
                    div()
                        .flex()
                        .items_center()
                        .pl(px(13.))
                        .when(shown > 0, |s| s.border_t_1().border_color(theme.line))
                        .child(icon(SET_HOOKS, px(18.), theme.text))
                        .child(
                            div()
                                .id(("hook-open", index))
                                .flex_1()
                                .cursor_pointer()
                                .hover(move |s| s.bg(theme.hover))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.open(Some(index), 0, cx)
                                }))
                                .child(compact_row(&hook.draft.name, &meta, div(), theme)),
                        )
                        .child(controls.pr(px(13.))),
                );
                shown += 1;
            }
            if shown == 0 {
                list = list.child(empty("No hooks match", theme));
            }
            page = page.child(list);
        } else {
            page = page.child(card(theme).child(empty("No hooks yet", theme)));
        }
        let mut templates = div().flex().gap(px(8.));
        for (index, title, detail, glyph) in [
            (2, "Lint after edits", "Check changed files", TOOL_EDIT),
            (1, "Run tests before finishing", "Stop if tests fail", CHECK),
            (3, "Message me when a run ends", "To a connected chat", SEND),
        ] {
            templates = templates.child(
                div()
                    .id(("hook-template", index))
                    .flex_1()
                    .min_w_0()
                    .p(px(12.))
                    .h(px(94.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(theme.line)
                    .bg(theme.panel)
                    .cursor_pointer()
                    .hover(move |s| s.bg(theme.hover))
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.open(None, index, cx)),
                    )
                    .child(icon(glyph, px(16.), theme.text))
                    .child(div().text_size(px(13.)).line_height(px(18.)).child(title))
                    .child(note(detail, theme).text_size(px(11.)).line_height(px(16.))),
            );
        }
        page = page
            .child(compact_section("Add from a template", div(), templates, theme).gap(px(10.)));
        page = page.child(
            div().flex().flex_col().gap(px(8.)).child(
                div().id("hook-permissions").text_size(px(13.)).text_color(theme.secondary)
                    .cursor_pointer().on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.permissions_open = !this.permissions_open;
                        cx.notify();
                    })).child("Hook permissions"),
            ).when(self.permissions_open, |s| s
                .child(note("Checks and actions that run when something happens. Hooks don't run in bot or connector chats unless the bot allows it.", theme))
                .child(outline_button("hook-permissions-refresh", "Refresh", theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.reload(cx))))),
        );
        if self.editor.is_none() && !self.importing {
            if let Some(message) = &self.message {
                page = page.child(note(message.clone(), theme));
            }
        }
        if self.editor.is_some() {
            page = page.child(self.editor_dialog(window, cx, theme));
        }
        if self.importing {
            let mut body = div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(note("Imported hooks start off", theme))
                .child(field(
                    "Hooks as JSON",
                    self.import_text.clone(),
                    true,
                    theme,
                ));
            if let Some(preview) = &self.import_preview {
                for draft in preview {
                    body = body.child(compact_row(
                        &draft.name,
                        event_label(draft.event),
                        note("Off", theme),
                        theme,
                    ));
                }
            }
            if let Some(message) = &self.message {
                body = body.child(note(message.clone(), theme));
            }
            let previewing = self.import_preview.is_some();
            let footer = div()
                .flex()
                .justify_end()
                .gap(px(8.))
                .child(
                    outline_button(
                        "hooks-import-cancel",
                        if self.discard_confirming {
                            "Discard"
                        } else {
                            "Cancel"
                        },
                        theme,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx))),
                )
                .child(
                    outline_button(
                        "hooks-import-save",
                        if previewing { "Import" } else { "Preview" },
                        theme,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            if previewing {
                                this.import(cx);
                            } else {
                                this.review_import(cx);
                            }
                        },
                    )),
                );
            page = page.child(modal(
                "Import hooks",
                body,
                footer,
                theme,
                window,
                cx,
                Self::close,
            ));
        }
        page
    }
}

fn field(label: &str, input: Entity<TextInput>, multiline: bool, theme: Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(note(label.to_owned(), theme))
        .child(if multiline {
            tall_box(input, theme)
        } else {
            input_box(input, theme)
        })
}

fn event_label(event: HookEventKind) -> &'static str {
    match event {
        HookEventKind::BeforeTool => "Before a tool",
        HookEventKind::AfterFileEdit => "After a file edit",
        HookEventKind::BeforeSuccess => "Before finishing",
        HookEventKind::Finished => "When a run ends",
        _ => event.label(),
    }
}
fn action_label(action: &HookAction) -> &'static str {
    match action {
        HookAction::Command { .. } => "Run a command",
        HookAction::ConnectorNotification { .. } => "Send a message",
        _ => action.label(),
    }
}
fn new_draft(template: usize, order: i32) -> HookDraft {
    HookDraft {
        schema_version: HOOK_SCHEMA_VERSION,
        name: match template {
            1 => "Run tests before finishing",
            2 => "Lint after edits",
            3 => "Message me when a run ends",
            _ => "",
        }
        .into(),
        event: match template {
            2 => HookEventKind::AfterFileEdit,
            3 => HookEventKind::Finished,
            _ => HookEventKind::BeforeSuccess,
        },
        scope: HookScope::Machine,
        filter: HookFilter::default(),
        action: if template == 3 {
            HookAction::ConnectorNotification {
                bot_id: String::new(),
                destination: kanto_contracts::connectors::ExternalDestination {
                    source_id: String::new(),
                    conversation_id: String::new(),
                    thread_id: None,
                    direct: false,
                },
            }
        } else {
            HookAction::Command {
                command: HookCommand {
                    executable: String::new(),
                    arguments: Vec::new(),
                    directory_id: String::new(),
                    cwd: ".".into(),
                    secrets: Vec::new(),
                },
            }
        },
        timeout_seconds: 30,
        failure_policy: if template == 2 || template == 3 {
            HookFailurePolicy::Warn
        } else {
            HookFailurePolicy::Required
        },
        order,
    }
}
fn parse_import(text: &str) -> Result<Vec<HookDraft>, String> {
    if text.len() > 1024 * 1024 {
        return Err("Hooks JSON is over 1 MiB.".into());
    }
    let drafts: Vec<HookDraft> = serde_json::from_str(text)
        .map_err(|_| "Paste a list of HookDraft definitions.".to_owned())?;
    if drafts.is_empty() || drafts.len() > 32 {
        return Err("Paste a list of 1–32 hooks.".into());
    }
    Ok(drafts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn empty_hooks_render_search_actions_and_templates(cx: &mut gpui::TestAppContext) {
        let page = cx.add_window(|_, cx| {
            let mut page = HooksPage::new(crate::settings::tests::session(), cx);
            page.loaded = true;
            page
        });
        page.update(cx, |page, window, cx| {
            let _ = page.render(window, cx);
        })
        .unwrap();
    }

    #[test]
    fn templates_keep_checks_required_only_before_finishing() {
        let test = new_draft(1, 3);
        assert_eq!(test.event, HookEventKind::BeforeSuccess);
        assert_eq!(test.failure_policy, HookFailurePolicy::Required);
        assert_eq!(test.order, 3);
        let lint = new_draft(2, 4);
        assert_eq!(lint.event, HookEventKind::AfterFileEdit);
        assert_eq!(lint.failure_policy, HookFailurePolicy::Warn);
        let notification = new_draft(3, 5);
        assert_eq!(notification.name, "Message me when a run ends");
        assert_eq!(notification.event, HookEventKind::Finished);
        assert_eq!(notification.failure_policy, HookFailurePolicy::Warn);
        assert!(matches!(
            notification.action,
            HookAction::ConnectorNotification { .. }
        ));
    }
    #[test]
    fn import_accepts_only_bounded_typed_definitions_and_preserves_command_arguments() {
        let mut draft = new_draft(1, 0);
        draft.name = "日本語".into();
        if let HookAction::Command { command } = &mut draft.action {
            command.arguments = vec!["a  b".into(), "".into(), "é\r\n".into()];
        }
        let json = serde_json::to_string(&vec![draft.clone()]).unwrap();
        assert_eq!(parse_import(&json).unwrap(), vec![draft]);
        assert!(parse_import("[]").is_err());
        assert!(parse_import("{}").is_err());
        assert!(parse_import(&serde_json::to_string(&vec![new_draft(0, 0); 33]).unwrap()).is_err());
    }
}

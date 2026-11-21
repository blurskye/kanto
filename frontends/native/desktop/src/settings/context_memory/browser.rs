//! Scoped saved-memory search, export and revisioned record edits.
#[cfg(test)]
mod tests;
use super::super::layout::{alert, input_box, segment, segments};
use super::*;
use gpui::{App, ClipboardItem, EventEmitter};
use kanto_contracts::memory::operations::DeleteMemory;
use kanto_contracts::memory::{MemoryKind, MemoryLifecycle, MemoryPage, StoredMemory};
use kanto_frontend_shared::memory::{meta, pin_toggle, RecordFields, KINDS};

const EXPORT_ERROR: &str = "Couldn't export the memories. Try again.";
const SAVE_ERROR: &str = "Couldn't save the memory. Try again.";
const UNCONFIRMED: &str = "Couldn't confirm the change.";

pub(super) enum BrowserEvent {
    Close,
}

struct Editor {
    base: StoredMemory,
    title: Entity<TextInput>,
    folder: Entity<TextInput>,
    when: Entity<TextInput>,
    content: Entity<TextInput>,
    kind: MemoryKind,
    _changes: Vec<Subscription>,
}

impl Editor {
    fn fields<'a>(&'a self, cx: &'a App) -> RecordFields<'a> {
        RecordFields {
            title: self.title.read(cx).text(),
            folder: self.folder.read(cx).text(),
            kind: self.kind,
            when: self.when.read(cx).text(),
            content: self.content.read(cx).text(),
        }
    }
    fn dirty(&self, cx: &App) -> bool {
        self.fields(cx).changed(&self.base)
    }
}

pub(super) struct MemoryBrowser {
    session: Session,
    chat: i64,
    search: Entity<TextInput>,
    _changes: Subscription,
    records: Option<MemoryPage>,
    query: String,
    editor: Option<Editor>,
    busy: bool,
    error: Option<String>,
    exported: Option<(String, MemoryPage)>,
    export_error: bool,
    pending: Option<SubmitMemoryOperation>,
    confirm_delete: bool,
    confirm_close: bool,
}

impl EventEmitter<BrowserEvent> for MemoryBrowser {}

impl MemoryBrowser {
    pub(super) fn new(session: Session, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextInput::new(cx, "Search memories", false, false));
        let changes = cx.subscribe(&search, |this: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Submit) {
                this.load(false, cx);
            }
            cx.notify();
        });
        Self {
            session,
            chat: 0,
            search,
            _changes: changes,
            records: None,
            query: String::new(),
            editor: None,
            busy: false,
            error: None,
            exported: None,
            export_error: false,
            pending: None,
            confirm_delete: false,
            confirm_close: false,
        }
    }

    pub(super) fn open(&mut self, chat: Option<i64>, cx: &mut Context<Self>) {
        let chat = chat.unwrap_or(0);
        if chat != self.chat && self.pending.is_none() && !self.busy {
            self.chat = chat;
            self.records = None;
            self.query.clear();
            self.editor = None;
            self.exported = None;
            self.export_error = false;
        }
        if self.pending.is_some() {
            self.check(cx);
        } else {
            self.load(false, cx);
        }
    }

    pub(super) fn request_close(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            self.error = Some(UNCONFIRMED.into());
        } else if self.busy {
            self.error = Some(
                "Wait for the memory change to finish, or check its status before closing.".into(),
            );
        } else if self.editor.as_ref().is_some_and(|editor| editor.dirty(cx)) {
            self.confirm_close = true;
        } else {
            cx.emit(BrowserEvent::Close);
        }
        cx.notify();
    }

    fn load(&mut self, append: bool, cx: &mut Context<Self>) {
        if self.busy || self.pending.is_some() {
            return;
        }
        let query = self.search.read(cx).text().to_owned();
        if append && (query != self.query || !self.records.as_ref().is_some_and(|page| page.more)) {
            return;
        }
        let after = append
            .then(|| {
                self.records
                    .as_ref()
                    .and_then(|page| page.records.last().map(|record| record.id.clone()))
            })
            .flatten();
        let connection = self.session.connection.clone();
        let chat = self.chat;
        let requested = query.clone();
        self.busy = true;
        run(
            cx,
            async move {
                retry_read(|| {
                    connection.inspect_context_memories(chat, requested.clone(), after.clone())
                })
                .await
                .map_err(|_| String::new())
            },
            move |this, result, cx| {
                this.busy = false;
                if this.search.read(cx).text() == query {
                    this.apply_page(result, query, append);
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    fn apply_page(&mut self, result: Result<MemoryPage, String>, query: String, append: bool) {
        match result {
            Ok(mut page) => {
                if append {
                    if let Some(previous) = &self.records {
                        let mut records = previous.records.clone();
                        for record in page.records {
                            if !records.iter().any(|saved| saved.id == record.id) {
                                records.push(record);
                            }
                        }
                        page.records = records;
                    }
                }
                self.records = Some(page);
                self.query = query;
            }
            Err(_) => {}
        }
    }

    fn edit(&mut self, record: StoredMemory, cx: &mut Context<Self>) {
        let mut changes = Vec::new();
        let mut field = |text: &str, multiline| {
            let input = cx.new(|cx| TextInput::new(cx, "", multiline, false));
            input.update(cx, |input, cx| input.set_text(text, cx));
            changes.push(cx.subscribe(&input, |_: &mut Self, _, _: &InputEvent, cx| cx.notify()));
            input
        };
        self.editor = Some(Editor {
            title: field(&record.title, false),
            folder: field(&record.folder, false),
            when: field(record.when.as_deref().unwrap_or_default(), false),
            content: field(&record.content, true),
            kind: record.kind,
            base: record,
            _changes: changes,
        });
        self.error = None;
        self.export_error = false;
        self.confirm_delete = false;
        cx.notify();
    }

    fn export(&mut self, next: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let after = if next {
            let Some((_, page)) = &self.exported else {
                return;
            };
            if !page.more {
                return;
            }
            page.records.last().map(|record| record.id.clone())
        } else {
            None
        };
        let connection = self.session.connection.clone();
        let chat = self.chat;
        self.busy = true;
        if self.pending.is_none() {
            self.error = None;
        }
        self.export_error = false;
        run(
            cx,
            async move {
                if super::super::capture_settings_failures() {
                    return Err(String::new());
                }
                let text = connection
                    .export_context_memory(chat, after)
                    .await
                    .map_err(|_| String::new())?;
                let page = serde_json::from_str::<MemoryPage>(&text).map_err(|_| String::new())?;
                Ok((text, page))
            },
            |this, result, cx| {
                this.finish_export(result);
                cx.notify();
            },
        );
        cx.notify();
    }

    fn finish_export(&mut self, result: Result<(String, MemoryPage), String>) {
        self.busy = false;
        match result {
            Ok(export) => self.exported = Some(export),
            Err(_) => self.export_error = true,
        }
    }

    fn export_feedback(&self) -> Option<&'static str> {
        (self.error.is_none() && self.export_error).then_some(EXPORT_ERROR)
    }

    fn change(&mut self, action: &str, cx: &mut Context<Self>) {
        if self.busy || self.pending.is_some() || self.chat == 0 {
            return;
        }
        let Some(editor) = &self.editor else {
            return;
        };
        let id = kanto_frontend_shared::presentation::provider_accounts::operation_id(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |time| time.as_nanos()),
        );
        let intent = match action {
            "delete" => MemoryOperationIntent::Delete(DeleteMemory {
                chat_id: self.chat,
                id: editor.base.id.clone(),
                expected_version: editor.base.version,
                mutation_id: id,
                confirmed: true,
            }),
            "pin" => MemoryOperationIntent::Correct(pin_toggle(&editor.base, self.chat, id)),
            _ => {
                if let Some(problem) = editor.fields(cx).problem() {
                    self.error = Some(problem.into());
                    cx.notify();
                    return;
                }
                MemoryOperationIntent::Correct(editor.fields(cx).correction(
                    &editor.base,
                    self.chat,
                    id,
                ))
            }
        };
        let reference = match reference(self.session.runtime_id.clone(), &intent) {
            Ok(reference) => reference,
            Err(_) => {
                self.error = Some(SAVE_ERROR.into());
                cx.notify();
                return;
            }
        };
        let submitted = SubmitMemoryOperation { reference, intent };
        self.pending = Some(submitted.clone());
        self.busy = true;
        self.error = None;
        self.confirm_delete = false;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move { Ok(connection.submit_memory_operation(submitted).await) },
            |this, result, cx| this.changed(result.unwrap_or(Err(ClientError::Offline)), cx),
        );
        cx.notify();
    }

    pub(super) fn check(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(submitted) = &self.pending else {
            return;
        };
        let reference = submitted.reference.clone();
        let connection = self.session.connection.clone();
        self.busy = true;
        run(
            cx,
            async move {
                Ok(retry_read(|| connection.memory_operation_status(reference.clone())).await)
            },
            |this, result, cx| {
                if let Ok(Ok(status)) = result {
                    this.changed(Ok(status), cx);
                } else {
                    this.busy = false;
                    cx.notify();
                }
            },
        );
        cx.notify();
    }

    fn changed(
        &mut self,
        result: Result<MemoryOperationStatus, ClientError>,
        cx: &mut Context<Self>,
    ) {
        self.busy = false;
        let outcome = match result {
            Ok(status)
                if self
                    .pending
                    .as_ref()
                    .is_some_and(|request| status.matches(request)) =>
            {
                Some(status.outcome)
            }
            Err(error) if error.definitely_rejected() => Some(MemoryOperationOutcome::Refused(
                kanto_contracts::memory::operations::MemoryOperationRefusal::InvalidIntent,
            )),
            _ => None,
        };
        match outcome {
            Some(MemoryOperationOutcome::ConfirmedMemory(saved)) => {
                // A reply only replaces the fields that were actually submitted.
                let sent = self.pending.take().unwrap();
                if let Some(page) = &mut self.records {
                    page.records.retain(|record| {
                        record.id != saved.id || saved.lifecycle == MemoryLifecycle::Active
                    });
                    if let Some(record) =
                        page.records.iter_mut().find(|record| record.id == saved.id)
                    {
                        *record = saved.clone();
                    }
                }
                if saved.lifecycle == MemoryLifecycle::Deleted {
                    self.editor = None;
                } else if let Some(editor) = &mut self.editor {
                    let unchanged = match &sent.intent {
                        MemoryOperationIntent::Correct(request) => {
                            editor.fields(cx).correction(
                                &editor.base,
                                self.chat,
                                request.mutation_id.clone(),
                            ) == *request
                        }
                        _ => false,
                    };
                    editor.base = saved.clone();
                    if unchanged {
                        self.edit(saved, cx);
                    }
                }
                self.error = None;
            }
            Some(MemoryOperationOutcome::Refused(_)) => {
                self.pending = None;
                self.error = Some(SAVE_ERROR.into());
            }
            _ => self.error = Some(UNCONFIRMED.into()),
        }
        cx.notify();
    }
}

impl Render for MemoryBrowser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        let mut body = div().flex().flex_col().gap(px(16.));
        if let Some(error) = self.error.as_ref().filter(|_| self.editor.is_none()) {
            body = body.child(alert(error.clone(), theme));
        }
        if self.confirm_close {
            return body.child(note("Discard your changes?", theme)).child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        outline_button("memory-keep-editing", "Keep editing", theme).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.confirm_close = false;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        primary_button("memory-confirm-discard", "Discard", theme).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.editor = None;
                                this.confirm_close = false;
                                cx.emit(BrowserEvent::Close);
                            }),
                        ),
                    ),
            );
        }
        if let Some(editor) = &self.editor {
            let readonly = self.chat == 0;
            let mut fields = div().flex().flex_col().gap(px(16.));
            if readonly {
                fields = fields
                    .child(note(
                        "Open Settings from a saved chat to edit memories.",
                        theme,
                    ))
                    .child(div().text_size(px(14.)).child(editor.base.title.clone()))
                    .child(div().text_size(px(13.)).child(editor.base.content.clone()));
            } else {
                for (label, input) in [
                    ("Title", editor.title.clone()),
                    ("Folder", editor.folder.clone()),
                    ("When it applies", editor.when.clone()),
                ] {
                    fields = fields.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(note(label, theme))
                            .child(input_box(input, theme)),
                    );
                }
                let mut kinds = segments(theme);
                for kind in KINDS {
                    kinds = kinds.child(
                        segment(kind.as_str(), kind.label(), kind == editor.kind, theme).on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if let Some(editor) = &mut this.editor {
                                    editor.kind = kind;
                                }
                                cx.notify();
                            }),
                        ),
                    );
                }
                fields = fields
                    .child(kinds)
                    .child(tall_box(editor.content.clone(), theme));
                let blocked = self.busy || self.pending.is_some();
                fields = fields.child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            primary_button("memory-record-save", "Save", theme)
                                .when(blocked, |s| s.opacity(0.5))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.change("save", cx)
                                })),
                        )
                        .child(
                            outline_button(
                                "memory-record-pin",
                                if editor.base.pinned { "Unpin" } else { "Pin" },
                                theme,
                            )
                            .when(blocked, |s| s.opacity(0.5))
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.change("pin", cx)),
                            ),
                        )
                        .child(
                            outline_button("memory-record-delete", "Delete", theme)
                                .when(blocked, |s| s.opacity(0.5))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    if !this.busy && this.pending.is_none() {
                                        this.confirm_delete = true;
                                        cx.notify();
                                    }
                                })),
                        ),
                );
                if self.confirm_delete {
                    fields = fields
                        .child(note(
                            "Delete this memory? Past conversations are not changed.",
                            theme,
                        ))
                        .child(
                            outline_button("memory-delete-cancel", "Cancel", theme).on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.confirm_delete = false;
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            primary_button("memory-delete-confirm", "Delete memory", theme)
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.change("delete", cx)
                                })),
                        );
                }
            }
            if let Some(error) = &self.error {
                fields = fields.child(alert(error.clone(), theme));
            }
            if self.pending.is_some() {
                fields = fields.child(
                    outline_button("memory-record-check", "Check", theme)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.check(cx))),
                );
            }
            return body.child(fields).child(
                outline_button(
                    "memory-record-back",
                    if editor.dirty(cx) {
                        "Discard changes"
                    } else {
                        "All memories"
                    },
                    theme,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if !this.busy && this.pending.is_none() {
                        this.editor = None;
                        this.error = None;
                        this.confirm_delete = false;
                        cx.notify();
                    }
                })),
            );
        }
        if let Some((text, page)) = &self.exported {
            let text = text.clone();
            body = body
                .child(div().text_size(px(12.)).child(text.clone()))
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            outline_button("memory-export-copy", "Copy", theme).on_click(
                                move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()))
                                },
                            ),
                        )
                        .when(page.more, |s| {
                            s.child(
                                outline_button("memory-export-next", "Next page", theme).on_click(
                                    cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.export(true, cx)
                                    }),
                                ),
                            )
                        })
                        .child(
                            outline_button("memory-export-back", "All memories", theme).on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.exported = None;
                                    this.export_error = false;
                                    cx.notify();
                                }),
                            ),
                        ),
                );
            return body.when_some(self.export_feedback(), |body, message| {
                body.child(alert(message.into(), theme))
            });
        }
        body = body.child(
            div()
                .flex()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(input_box(self.search.clone(), theme)),
                )
                .child(
                    outline_button("memory-search", "Search", theme)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.load(false, cx))),
                )
                .child(
                    outline_button("memory-export", "Export", theme).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.export(false, cx)),
                    ),
                ),
        );
        body = body.when_some(self.export_feedback(), |body, message| {
            body.child(alert(message.into(), theme))
        });
        let mut list = card(theme);
        if let Some(page) = &self.records {
            for (index, record) in page.records.iter().enumerate() {
                let record = record.clone();
                list = list.child(
                    row(theme, index + 1 == page.records.len())
                        .id(("saved-memory", index))
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.hover))
                        .child(row_text(record.title.clone(), meta(&record), theme))
                        .child(icons::icon(icons::CHEVRON_RIGHT, px(14.), theme.muted))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.edit(record.clone(), cx)
                        })),
                );
            }
            if page.records.is_empty() {
                list = list.child(
                    note(
                        if self.query.is_empty() {
                            "Nothing saved yet"
                        } else {
                            "No memories match this search."
                        },
                        theme,
                    )
                    .p(px(32.)),
                );
            }
            body = body.child(list);
            if page.more {
                body = body.child(
                    outline_button("memory-more", "Show more", theme)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.load(true, cx))),
                );
            }
        }
        body
    }
}

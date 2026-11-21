//! Saved memories in Direct and Agent mode: the list, search and export, and the
//! pin, edit and delete actions on each memory.
use super::*;
use crate::components::shared::dropdown::{Dropdown, DropdownOption};
use crate::features::settings::kit::{SkCard, SkRow};
use crate::features::settings_controls::SettingsModal;
use kanto_frontend_shared::memory::KINDS;

#[component]
pub(super) fn MemoryListSection(
    editor: MemoryEditor,
    chat_id: i64,
    #[props(default)] compact: bool,
) -> Element {
    let MemoryEditor {
        owner,
        records,
        mut query,
        mut query_generation,
        records_generation,
        exported,
        export_generation,
        error,
        ..
    } = editor;
    let owners = owner.peek().as_ref().unwrap().clone();
    let view = owners.view;
    let chat_current = view.current() && owners.chat == chat_id;
    // Without a chat only the user's own memories are listed, and they are edited from a chat.
    let read_only = chat_id == 0;
    let search_owner = view.clone();
    let more_owner = view.clone();
    let export_owner = view.clone();
    let next_owner = view;
    if !compact {
        return rsx! {
            div { class: "sk-form", aria_label: "Saved memories",
                if !chat_current {
                    p { class: "sk-note", "Open the saved chat or project these memories belong to." }
                } else if read_only {
                    p { class: "sk-note", "Open a saved chat to see its project and chat memories." }
                }
                div { class: "sk-toolbar", hidden: !chat_current, inert: (!chat_current).then_some(""),
                    Input { class: "sk-input", aria_label: "Search memories", placeholder: "Search memories", value: query(),
                        oninput: move |e: FormEvent| {
                            query.set(e.value());
                            query_generation += 1;
                            search_records(search_owner.clone(), chat_id, query, query_generation, records, records_generation, false);
                        } }
                    Button { r#type: "button", class: "sk-btn",
                        onclick: move |_| export_page(export_owner.clone(), chat_id, None, exported, export_generation, error), "Export" }
                }
                if chat_current {
                    match records().page {
                        Some(page) if page.records.is_empty() => rsx! {
                            p { class: "sk-empty", if query().is_empty() { "No memories" } else { "No memories match" } }
                        },
                        Some(_) => rsx! {},
                        None => rsx! {},
                    }
                }
                // A change made from another chat can only be checked from here.
                if !chat_current {
                    for record in records().retained.into_iter().filter(|r| r.editor.peek().flight.is_some()) {
                        div { key: "{record.observed.id}", class: "sk-context-alert",
                            p { role: "status", class: "sk-alert", "A memory change wasn't confirmed." }
                            Button { r#type: "button", class: "sk-btn", disabled: record.editor.peek().checking,
                                onclick: move |_| original::check_record(record.editor, records, error), "Check" }
                        }
                    }
                }
                SkCard {
                    for record in records().retained {
                        MemoryRecordRow { key: "{record.observed.id}",
                            visible: chat_current && (records.peek().page.as_ref().is_some_and(|p| p.records.iter().any(|m| m.id == record.observed.id))
                                || record.editor.peek().dirty() || record.editor.peek().composing || record.editor.peek().flight.is_some()),
                            memory: record.observed.clone(), editor: record.editor, chat_id, read_only, records, records_generation, error,
                        }
                    }
                }
                if chat_current && records().page.is_some_and(|p| p.more) {
                    Button { r#type: "button", class: "sk-btn ghost", disabled: !records.read().can_append(&query()),
                        onclick: move |_| search_records(more_owner.clone(), chat_id, query, query_generation, records, records_generation, true), "Show more" }
                }
                if let Some(page) = exported() {
                    if page.owner.current() {
                        Textarea { class: "sk-input mono", aria_label: "Memory export (JSON)", readonly: true, rows: "8", value: page.text.clone() }
                        div { class: "sk-toolbar",
                            Button { r#type: "button", class: "sk-btn", onclick: move |_| copy_export(exported, export_generation, error), "Copy export" }
                            if page.more {
                                Button { r#type: "button", class: "sk-btn",
                                    onclick: move |_| {
                                        let after = exported.peek().as_ref().and_then(|p| p.after.clone());
                                        export_page(next_owner.clone(), chat_id, after, exported, export_generation, error);
                                    }, "Export next page" }
                            }
                        }
                    }
                }
            }
        };
    }
    rsx! {
        Section { class: "settings-release-section", aria_label: "Saved memories",
            h2 { "Saved memories" }
            if !chat_current {
                p { class: "settings-release-help", "Open the saved chat or project these memories belong to. Your current edits were kept." }
            } else if read_only {
                p { class: "settings-release-help", "Project and chat memories are listed when Settings is opened from a saved chat, where memories can also be edited." }
            }
            Div { hidden: !chat_current, inert: (!chat_current).then_some(""),
                Div { class: "flex gap-2",
                    Input { class: "kanto-field", aria_label: "Search memories", placeholder: "Search memories", value: query(),
                        oninput: move |e: FormEvent| { query.set(e.value()); query_generation += 1; } }
                    Button { class: "settings-release-action",
                        onclick: move |_| search_records(search_owner.clone(), chat_id, query, query_generation, records, records_generation, false), "Search" }
                }
                if let Some(page) = records().page {
                    if page.records.is_empty() {
                        p { role: "status", class: "settings-release-help",
                            if query().is_empty() { "No saved memories yet." } else { "No memories match this search." }
                        }
                    }
                    if page.more {
                        Button { class: "settings-release-action", disabled: !records.read().can_append(&query()),
                            onclick: move |_| search_records(more_owner.clone(), chat_id, query, query_generation, records, records_generation, true), "More memories" }
                    }
                }
            }
            for record in records().retained {
                Div { key: "{record.observed.id}",
                    if record.editor.peek().flight.is_some() && !chat_current {
                        p { role: "status", class: "settings-release-help", "A memory change wasn't confirmed. Check on the machine it was made on." }
                        Button { class: "settings-release-action", disabled: record.editor.peek().checking,
                            onclick: move |_| original::check_record(record.editor, records, error), "Check or retry memory change" }
                    }
                    MemoryRecordRow {
                        visible: chat_current && (records.peek().page.as_ref().is_some_and(|p| p.records.iter().any(|m| m.id == record.observed.id))
                            || record.editor.peek().dirty() || record.editor.peek().composing || record.editor.peek().flight.is_some()),
                        memory: record.observed, editor: record.editor, chat_id, read_only, records, records_generation, error, compact,
                    }
                }
            }
            Div { hidden: !chat_current, inert: (!chat_current).then_some(""),
                Div { class: "settings-release-actions",
                    Button { class: "settings-release-action",
                        onclick: move |_| export_page(export_owner.clone(), chat_id, None, exported, export_generation, error), "Export" }
                    if exported().as_ref().is_some_and(|p| p.more) {
                        Button { class: "settings-release-action",
                            onclick: move |_| {
                                let after = exported.peek().as_ref().and_then(|p| p.after.clone());
                                export_page(next_owner.clone(), chat_id, after, exported, export_generation, error);
                            }, "Export next page" }
                    }
                }
            }
            if let Some(page) = exported() {
                if page.owner.current() {
                    label { class: "settings-release-field settings-release-field-wide",
                        Textarea { aria_label: "Memory export (JSON)", readonly: true, rows: "8", value: page.text.clone() }
                    }
                    Div { class: "settings-release-actions",
                        Button { class: "settings-release-action", onclick: move |_| copy_export(exported, export_generation, error), "Copy export" }
                    }
                    p { class: "settings-release-help", "One page of the export. Copy it before loading the next." }
                } else {
                    p { class: "settings-release-help", "This export is hidden because the chat or project it came from changed." }
                }
            }
        }
    }
}

pub(super) fn search_records(
    owner: RequestOwner,
    chat: i64,
    query: Signal<String>,
    query_generation: Signal<u64>,
    mut records: Signal<RecordPages>,
    mut generation: Signal<u64>,
    append: bool,
) {
    if !owner.current() {
        return;
    }
    let q = query.peek().clone();
    if append && !records.peek().can_append(&q) {
        return;
    }
    let edit = query_generation();
    let after = if append {
        records
            .peek()
            .page
            .as_ref()
            .and_then(|p| p.records.last().map(|m| m.id.clone()))
    } else {
        None
    };
    let records_scope = records.origin_scope();
    generation += 1;
    let expected = generation();
    spawn(async move {
        let fence = || owner.current() && generation() == expected && query_generation() == edit;
        let result = retry_read(fence, || {
            requests::records(&owner, fence, chat, q.clone(), after.clone())
        })
        .await;
        if fence() {
            if let Ok(next) = result {
                records.with_mut(|p| {
                    p.query = q;
                    p.publish(next, append, records_scope);
                });
            }
        }
    });
}
pub(super) fn export_page(
    owner: RequestOwner,
    chat: i64,
    after: Option<String>,
    mut page: Signal<Option<ExportPage>>,
    mut generation: Signal<u64>,
    mut error: Signal<Option<String>>,
) {
    if !owner.current() {
        return;
    }
    generation += 1;
    let expected = generation();
    owner.clone().spawn(async move {
        let result = requests::export(&owner, || generation() == expected, chat, after).await;
        if !owner.current() || generation() != expected {
            return;
        }
        match result {
            Ok(text) => match serde_json::from_str::<MemoryPage>(&text) {
                Ok(value) => page.set(Some(ExportPage {
                    owner,
                    generation: expected,
                    after: value.records.last().map(|m| m.id.clone()),
                    more: value.more,
                    text,
                })),
                Err(_) => error.set(Some("Couldn't read the export.".into())),
            },
            Err(_) => error.set(Some("Couldn't load the export.".into())),
        }
    });
}
fn copy_export(
    page: Signal<Option<ExportPage>>,
    generation: Signal<u64>,
    mut error: Signal<Option<String>>,
) {
    let Some(original) = page.peek().clone() else {
        return;
    };
    let clipboard = consume_context::<crate::platform::clipboard::Clipboard>();
    original.owner.clone().spawn(async move {
        let fence = || {
            generation() == original.generation
                && page
                    .peek()
                    .as_ref()
                    .is_some_and(|p| p.generation == original.generation)
        };
        if original.owner.revalidate().await.is_err() || !original.owner.current() || !fence() {
            return;
        }
        let result = clipboard.write(original.text).await;
        if original.owner.revalidate().await.is_err() || !original.owner.current() || !fence() {
            return;
        }
        if result.is_err() {
            error.set(Some(
                "Could not copy to the clipboard. Check this device's clipboard permission.".into(),
            ));
        }
    });
}

#[component]
fn MemoryRecordRow(
    memory: StoredMemory,
    chat_id: i64,
    read_only: bool,
    visible: bool,
    mut editor: Signal<RecordEditor>,
    records: Signal<RecordPages>,
    records_generation: Signal<u64>,
    error: Signal<Option<String>>,
    #[props(default)] compact: bool,
) -> Element {
    let owner = use_context::<ScopedOwner>().0;
    let observed = memory;
    let observed_newer = observed.version > editor.peek().base.version;
    let observed_content = observed.content.clone();
    let value = editor();
    let mut editing = use_signal(|| false);
    let mut confirm = use_signal(|| None::<RecordFlight>);
    let pin_owner = owner.clone();
    let correction_owner = owner.clone();
    let deletion_owner = owner.clone();
    let review_owner = owner.clone();
    let hidden = !visible || !owner.current();
    let busy = value.flight.is_some() || value.composing;
    let base = &value.base;
    let meta = meta(base);
    let title = base.title.clone();
    let pinned = base.pinned;
    let pin_label = format!("{} {title}", if pinned { "Unpin" } else { "Pin" });
    let pin = EventHandler::new(move |()| {
        let d = editor.peek().clone();
        if d.flight.is_some() || d.composing || !pin_owner.current() {
            return;
        }
        let Ok(mutation_id) = original::operation_id() else {
            return;
        };
        let request = d.pin_toggle(chat_id, mutation_id);
        mutate_record(
            editor,
            RecordFlight {
                identity: Default::default(),
                owner: pin_owner.clone(),
                request: RecordRequest::Correct(request),
                edit: d.edit,
            },
            records,
            records_generation,
            error,
        );
    });
    let delete = EventHandler::new(move |()| {
        let d = editor.peek();
        if d.flight.is_some() || d.composing || !deletion_owner.current() {
            return;
        }
        let Ok(mutation) = original::operation_id() else {
            return;
        };
        confirm.set(Some(RecordFlight {
            identity: Default::default(),
            owner: deletion_owner.clone(),
            request: RecordRequest::Delete {
                chat: chat_id,
                id: d.base.id.clone(),
                version: d.base.version,
                mutation,
            },
            edit: d.edit,
        }));
    });
    let save = EventHandler::new(move |()| {
        let d = editor.peek().clone();
        if d.flight.is_some()
            || d.composing
            || !d.dirty()
            || d.problem().is_some()
            || !correction_owner.current()
        {
            return;
        }
        let Ok(mutation_id) = original::operation_id() else {
            return;
        };
        let request = d.correction(chat_id, mutation_id);
        mutate_record(
            editor,
            RecordFlight {
                identity: Default::default(),
                owner: correction_owner.clone(),
                request: RecordRequest::Correct(request),
                edit: d.edit,
            },
            records,
            records_generation,
            error,
        );
    });
    let close = EventHandler::new(move |()| {
        editor.with_mut(|e| {
            if e.flight.is_none() && !e.composing && e.dirty() {
                e.discard();
            }
        });
        editing.set(false);
    });
    let confirm_dialog = rsx! {
        crate::primitives::motion::Presented { open: confirm().is_some(),
        if let Some(flight) = confirm() {
            ConfirmSettingsActionDialog { title: "Delete this memory?", description: "Removes it from memory and its search index. Past conversations are not changed.", action: "Delete memory",
                on_cancel: move |_| confirm.set(None),
                on_confirm: move |_| { confirm.set(None); mutate_record(editor, flight.clone(), records, records_generation, error); } }
        }
        }
    };
    let rebase = move |_| {
        if review_owner.current() {
            editor.with_mut(|e| e.rebase(&observed));
        }
    };
    if !compact {
        return rsx! { Div { hidden: hidden, inert: hidden.then_some(""),
            SkRow { title: title.clone(), meta: meta.clone(), onclick: EventHandler::new(move |()| editing.set(true)) }
            if value.flight.is_some() {
                div { class: "sk-context-alert",
                    p { role: "status", class: "sk-alert", "This change wasn't confirmed." }
                    Button { r#type: "button", class: "sk-btn", disabled: value.checking, onclick: move |_| original::check_record(editor, records, error), "Check" }
                }
            }
            SettingsModal { title: "Saved memories", open: editing() && !hidden, large: true,
                on_close: move |_| if !busy { editing.set(false); },
                div { class: "sk-form",
                    oncompositionstart: move |_| editor.with_mut(|e| { e.composing = true; e.edited(); }),
                    oncompositionend: move |_| editor.with_mut(|e| { e.composing = false; e.edited(); }),
                    Button { r#type: "button", class: "sk-back", disabled: busy, onclick: move |_| editing.set(false),
                        crate::features::settings_controls::SettingsBackIcon {} "All memories"
                    }
                    p { class: "sk-note",
                        "{base.kind.label()} · {kanto_frontend_shared::memory::scope_label(base.scope)} · From {base.provenance}"
                        if !base.sources.is_empty() { " · {base.sources.len()} sources" }
                    }
                    if observed_newer {
                        div { class: "sk-context-alert",
                            p { role: "status", class: "sk-alert", "This memory changed after you opened it." }
                            Button { r#type: "button", class: "sk-btn", disabled: busy, onclick: rebase, "Use the new version" }
                        }
                    }
                    label { class: "sk-field", span { "Title" }
                        Input { class: "sk-input", aria_label: "Memory title", readonly: read_only, value: value.title.clone(), oninput: move |e: FormEvent| editor.with_mut(|d| { d.title = e.value(); d.edited(); }) } }
                    label { class: "sk-field", span { "Memory" }
                        Textarea { class: "sk-input", rows: "8", aria_label: "Full memory content", readonly: read_only, value: value.content.clone(), oninput: move |e: FormEvent| editor.with_mut(|d| { d.content = e.value(); d.edited(); }) } }
                    if !read_only {
                        div { class: "sk-grid",
                            label { class: "sk-field", span { "Folder" }
                                Input { class: "sk-input", placeholder: "personal/health", value: value.folder.clone(), oninput: move |e: FormEvent| editor.with_mut(|d| { d.folder = e.value(); d.edited(); }) } }
                            div { class: "sk-field", span { "Kind" }
                                Dropdown { value: value.kind.as_str().to_owned(), aria_label: "Kind".to_owned(),
                                    options: KINDS.into_iter().map(|k| DropdownOption { value: k.as_str().into(), label: k.label().into() }).collect::<Vec<_>>(),
                                    on_change: move |chosen: String| if let Some(kind) = KINDS.into_iter().find(|k| k.as_str() == chosen) { editor.with_mut(|d| { d.kind = kind; d.edited(); }); } }
                            }
                        }
                        label { class: "sk-field", span { "When it applies" }
                            Input { class: "sk-input", value: value.when.clone(), oninput: move |e: FormEvent| editor.with_mut(|d| { d.when = e.value(); d.edited(); }) } }
                    }
                    if value.dirty() {
                        if let Some(problem) = value.problem() { p { role: "status", class: "sk-alert", "{problem}" } }
                    }
                    div { class: "sk-toolbar",
                        if !read_only {
                            Button { r#type: "button", class: "sk-btn danger", disabled: busy, aria_label: "Delete {title}", onclick: move |_| delete.call(()), "Delete" }
                            Button { r#type: "button", class: "sk-btn", disabled: busy, aria_label: pin_label, onclick: move |_| pin.call(()), if pinned { "Unpin" } else { "Pin" } }
                        }
                        span { class: "sk-spacer" }
                        Button { r#type: "button", class: "sk-btn", disabled: busy, onclick: move |_| close.call(()), if read_only { "Close" } else { "Cancel" } }
                        if !read_only {
                            Button { r#type: "button", class: "sk-btn primary", disabled: busy || !value.dirty() || value.problem().is_some(), onclick: move |_| save.call(()), "Save" }
                        }
                    }
                }
            }
            {confirm_dialog}
        } };
    }
    rsx! { Div { hidden: hidden, inert: hidden.then_some(""),
        Div { class: "settings-memory-list-row",
            Button { class: "settings-row-button", aria_label: "Open {title}", aria_expanded: editing(),
                onclick: move |_| editing.set(true),
                span { class: "settings-row-icon", crate::features::settings_controls::SettingsMenuIcon { name: "memory" } }
                span { class: "settings-row-copy", strong { "{title}" } small { "{meta}" } }
                span { class: "settings-row-chevron", crate::features::settings_controls::SettingsChevronIcon {} }
            }
            if value.flight.is_some() {
                p { role: "status", class: "settings-release-help", "This change wasn't confirmed. Check its status." }
                Button { class: "settings-release-action", disabled: value.checking, onclick: move |_| original::check_record(editor, records, error), "Check or retry memory change" }
            }
            if observed_newer {
                p { role: "status", class: "settings-release-help", "This memory changed after you opened it. Your edit is still based on the older version." }
                label { class: "settings-release-field settings-release-field-wide",
                    span { "New saved text" }
                    Textarea { aria_label: "New saved text", readonly: true, rows: "4", value: observed_content.clone() }
                }
                Button { class: "settings-release-action", disabled: busy,
                    onclick: rebase,
                    "Keep my edit on the new version" }
            }
            crate::features::settings_controls::SettingsModal {
                title: "Saved memories", open: editing() && !hidden, compact, large: true,
                on_close: move |_| if !busy { editing.set(false); },
                Div { class: "settings-memory-record",
                    Button { class: "settings-memory-back", disabled: busy, onclick: move |_| editing.set(false),
                        crate::features::settings_controls::SettingsBackIcon {} "All memories"
                    }
                    p { class: "settings-release-help",
                        "{base.kind.label()} · {kanto_frontend_shared::memory::scope_label(base.scope)} · From {base.provenance}"
                        if !base.sources.is_empty() { " · {base.sources.len()} sources" }
                    }
                    if !read_only {
                    Div { class: "settings-memory-record-actions",
                        Button { class: "settings-release-action min-w-20", disabled: busy, aria_label: pin_label,
                            onclick: move |_| pin.call(()),
                            if pinned { "Unpin" } else { "Pin" }
                        }
                        Button { class: "settings-release-action", disabled: busy, aria_label: "Delete {title}",
                            onclick: move |_| delete.call(()), "Delete" }
                    }
                    }
                    Div { class: "settings-memory-record-fields",
                    oncompositionstart: move |_| editor.with_mut(|e| { e.composing = true; e.edited(); }),
                    oncompositionend: move |_| editor.with_mut(|e| { e.composing = false; e.edited(); }),
                    label { class: "settings-form-field", span { "Title" }
                        Input { class: "kanto-field", aria_label: "Memory title", readonly: read_only, value: value.title.clone(), oninput: move |e: FormEvent| editor.with_mut(|d| { d.title = e.value(); d.edited(); }) } }
                    label { class: "settings-form-field", span { "Memory" }
                        Textarea { class: "kanto-field", rows: "8", aria_label: "Full memory content", readonly: read_only, value: value.content.clone(), oninput: move |e: FormEvent| editor.with_mut(|d| { d.content = e.value(); d.edited(); }) } }
                    details { class: "settings-release-more", hidden: read_only, inert: read_only.then_some(""), summary { "Details" }
                    label { class: "grid gap-1 text-sm", "Folder"
                        Input { class: "kanto-field", placeholder: "personal/health", value: value.folder.clone(), oninput: move |e: FormEvent| editor.with_mut(|d| { d.folder = e.value(); d.edited(); }) } }
                    label { class: "grid gap-1 text-sm", "Kind"
                        Select { class: "kanto-field", value: value.kind.as_str(),
                            onchange: move |e: FormEvent| { if let Some(kind) = KINDS.into_iter().find(|k| k.as_str() == e.value()) { editor.with_mut(|d| { d.kind = kind; d.edited(); }); } },
                            for kind in KINDS { option { key: "{kind.as_str()}", value: kind.as_str(), "{kind.label()}" } }
                        } }
                    label { class: "grid gap-1 text-sm", "When it applies"
                        Input { class: "kanto-field", value: value.when.clone(), oninput: move |e: FormEvent| editor.with_mut(|d| { d.when = e.value(); d.edited(); }) } }
                    }
                    if value.dirty() {
                        if let Some(problem) = value.problem() {
                            p { role: "status", class: "settings-release-help", "{problem}" }
                        }
                    }
                    }
                    Div { class: "settings-modal-actions",
                        Button { class: "settings-release-action settings-primary", disabled: read_only || busy || !value.dirty() || value.problem().is_some(),
                            onclick: move |_| save.call(()), "Save" }
                        Button { class: "settings-release-action", disabled: busy,
                            onclick: move |_| close.call(()),
                            if value.dirty() { "Discard changes" } else { "Close" } }
                    }
                }
            }
        }
        {confirm_dialog}
    } }
}
pub(super) fn mutate_record(
    mut editor: Signal<RecordEditor>,
    flight: RecordFlight,
    records: Signal<RecordPages>,
    mut generation: Signal<u64>,
    mut error: Signal<Option<String>>,
) {
    if !flight.owner.current()
        || editor.peek().flight.is_some()
        || editor.peek().edit != flight.edit
        || editor.peek().composing
        || editor.peek().base.id != flight.request.id()
        || editor.peek().base.version != flight.request.version()
    {
        return;
    }
    let intent = match &flight.request {
        RecordRequest::Correct(r) => MemoryOperationIntent::Correct(r.clone()),
        RecordRequest::Delete {
            chat,
            id,
            version,
            mutation,
        } => MemoryOperationIntent::Delete(DeleteMemory {
            chat_id: *chat,
            id: id.clone(),
            expected_version: *version,
            mutation_id: mutation.clone(),
            confirmed: true,
        }),
    };
    let Ok(original) = original::capture(intent) else {
        return;
    };
    editor.with_mut(|e| {
        e.flight = Some(flight.clone());
        e.original = Some(original.clone());
        e.receipt = None;
        e.checking = false;
    });
    generation += 1;
    let expected = generation();
    flight.owner.clone().spawn(async move {
        let fence =
            || generation() == expected && editor.try_peek().is_ok_and(|e| e.current(&flight));
        let response = requests::submit(&flight.owner, fence, original.submitted.clone()).await;
        if !editor.peek().owns(&flight) {
            return;
        }
        match response {
            requests::Attempt::NotDispatched(_) => {
                editor.write().flight = None;
                error.set(Some("The change was not sent. Your edit was kept.".into()));
            }
            requests::Attempt::Received(Ok(status))
                if original::settle_record(editor, &flight, &original, status.clone(), records) =>
            {
                error.set(
                    if matches!(status.outcome, MemoryOperationOutcome::Refused(_)) {
                        Some(
                            "The change was refused. Review the saved version; your edit was kept."
                                .into(),
                        )
                    } else {
                        None
                    },
                );
            }
            _ => error.set(Some(
                "Couldn't confirm the change. Use Check or retry memory change.".into(),
            )),
        }
    });
}

//! Editor for one saved or unsaved workflow. Saves, retries and retirement go
//! through `actions`. This component shows state and forwards intent only.
use super::{
    actions,
    model::{
        definition_error, Confirm, Draft, Opening, Panel, Replacement, Request, Settle, SyncState,
    },
    run::RunSection,
};
use crate::primitives::controls::{Button, Div, Input, Section, Textarea};
use dioxus::prelude::*;

#[component]
pub(super) fn Editor(panel: Panel, compact: bool, on_open_chat: EventHandler<i64>) -> Element {
    let Some(editing) = panel.editing() else {
        let opening = panel.opening();
        return rsx! {
            Section { class: "flex min-h-0 flex-1 flex-col gap-3 p-4", aria_label: "Workflow editor",
                if compact {
                    BackToList { panel }
                }
                if let Some(Opening::Failed(message)) = &opening {
                    p { role: "alert", class: "m-0 text-sm text-kanto-danger", "Could not open this workflow: {message}" }
                }
                if opening.is_none() {
                    Div { class: "flex flex-1 items-center justify-center p-6 text-sm text-kanto-muted",
                        "Choose a saved workflow, or start a new one."
                    }
                }
            }
        };
    };
    let key = editing.key;
    let held = actions::held_write(panel, &editing);
    let draft = editing.draft;
    // A held save or retire freezes the text. A held save can be retried exactly;
    // a held retire is retried from the Not confirmed list.
    let frozen = held.is_some() || draft.sync == SyncState::Pending;
    let editable = draft.editable() && !frozen;
    let sending = draft.sync == SyncState::Pending
        || held
            .as_ref()
            .is_some_and(|entry| entry.state == Settle::Sending);
    let save_retry = held.as_ref().is_some_and(|entry| {
        entry.state == Settle::Unconfirmed && matches!(entry.request, Request::Save(_))
    });
    let retire_held = held
        .as_ref()
        .is_some_and(|entry| matches!(entry.request, Request::Retire(_)));
    let heading = if draft.buffer.title.trim().is_empty() {
        "Untitled workflow".to_owned()
    } else {
        draft.buffer.title.clone()
    };
    let status = status_line(&draft);
    let problem = if draft.dirty() {
        definition_error(&draft.buffer)
    } else {
        None
    };
    let workflow_id = draft.workflow_id();
    let has_reference = draft.reference().is_some();
    let retired = draft.retired();
    rsx! {
        Section { class: "flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto p-4", aria_label: "Workflow editor",
            if compact {
                BackToList { panel }
            }
            Div { class: "flex flex-col gap-1",
                h2 { class: "m-0 truncate text-base font-semibold text-kanto-primary", "{heading}" }
                p { class: "m-0 text-xs text-kanto-muted", "{status}" }
            }
            if retired {
                p { class: "m-0 text-xs text-kanto-muted",
                    "Retired. Its versions stay readable, and no new runs can start from it."
                }
            } else if has_reference && !draft.editable() {
                p { class: "m-0 text-xs text-kanto-muted",
                    "Older revision, read only. Open the workflow from the list to edit its latest version."
                }
            }
            label { class: "block text-xs text-kanto-muted", "Title",
                Input {
                    class: "kanto-field mt-1 w-full",
                    aria_label: "Workflow title",
                    value: "{draft.buffer.title}",
                    disabled: !editable,
                    oninput: move |event: FormEvent| {
                        actions::update_draft(panel, key, move |d| d.buffer.title = event.value())
                    },
                }
            }
            label { class: "block text-xs text-kanto-muted", "Description",
                Textarea {
                    class: "kanto-field mt-1 min-h-16 w-full",
                    aria_label: "Workflow description",
                    value: "{draft.buffer.description}",
                    disabled: !editable,
                    oninput: move |event: FormEvent| {
                        actions::update_draft(panel, key, move |d| d.buffer.description = event.value())
                    },
                }
            }
            label { class: "block text-xs text-kanto-muted", "JavaScript script",
                Textarea {
                    class: "kanto-field mt-1 min-h-72 w-full font-mono text-[13px]",
                    aria_label: "JavaScript script",
                    value: "{draft.buffer.code}",
                    disabled: !editable,
                    oninput: move |event: FormEvent| {
                        actions::update_draft(panel, key, move |d| d.buffer.code = event.value())
                    },
                }
            }
            if let Some(problem) = problem {
                p { class: "m-0 text-xs text-kanto-muted", "{problem}" }
            }
            Div { class: "flex flex-wrap gap-2",
                Button {
                    r#type: "button",
                    class: "kanto-button",
                    disabled: sending || retire_held || (!save_retry && !draft.can_save()),
                    onclick: move |_| actions::save(panel, on_open_chat),
                    if save_retry {
                        "Retry save"
                    } else if sending {
                        "Saving…"
                    } else {
                        "Save"
                    }
                }
                Button {
                    r#type: "button",
                    class: "kanto-button",
                    disabled: !editable || !draft.dirty(),
                    onclick: move |_| actions::ask(panel, Confirm::Revert),
                    "Revert"
                }
                if draft.editable() && has_reference {
                    Button {
                        r#type: "button",
                        class: "kanto-button text-kanto-danger",
                        disabled: !editable,
                        onclick: move |_| actions::ask(panel, Confirm::Retire),
                        "Retire"
                    }
                }
                Button {
                    r#type: "button",
                    class: "kanto-button",
                    onclick: move |_| actions::request_close(panel),
                    "Close"
                }
            }
            if save_retry {
                p { role: "status", class: "m-0 text-xs text-kanto-secondary",
                    "Couldn't confirm the save. Retrying is safe."
                }
            }
            if retire_held {
                p { role: "status", class: "m-0 text-xs text-kanto-secondary",
                    "Couldn't confirm retiring. Retry it under Not confirmed."
                }
            }
            if draft.sync == SyncState::Conflict {
                p { role: "alert", class: "m-0 text-xs text-kanto-danger",
                    "This workflow changed since you opened it. Your edits are still here. Load the latest version to replace them."
                }
                if let Some(id) = workflow_id.clone() {
                    Button {
                        r#type: "button",
                        class: "kanto-button self-start",
                        onclick: move |_| actions::ask(panel, Confirm::Replace(Replacement::Latest(id.clone()))),
                        "Load latest version"
                    }
                }
            }
            if let SyncState::Failed(message) = &draft.sync {
                p { role: "alert", class: "m-0 text-xs text-kanto-danger", "Save failed: {message}" }
            }
            if has_reference && !retired {
                RunSection { panel, on_open_chat }
            }
        }
    }
}

/// The way back to the list. Compact layouts always render it, including while a
/// version loads and after a failed load, so the list is never out of reach.
#[component]
fn BackToList(panel: Panel) -> Element {
    rsx! {
        Button {
            r#type: "button",
            class: "kanto-button self-start",
            onclick: move |_| actions::back_to_list(panel),
            "Back to workflows"
        }
    }
}

/// Plain status for the header: saved revision, read-only, unsaved, or new.
fn status_line(draft: &Draft) -> String {
    let Some(reference) = draft.reference() else {
        return "Not saved yet".into();
    };
    let revision = reference.revision;
    if draft.retired() {
        format!("Retired · revision {revision}")
    } else if !draft.editable() {
        format!("Revision {revision} · read only")
    } else if draft.dirty() {
        format!("Unsaved changes · revision {revision}")
    } else {
        format!("Revision {revision}")
    }
}

//! Run controls for the saved version on screen, the writes not yet settled, and the
//! persisted runs on the owning runtime. Objectives and limits are typed by the user and
//! never filled in here.
use super::{
    actions, discovery,
    model::{
        status_label, ListStatus, Panel, Replacement, Request, RunControl, RunForm, RunNotice,
        Settle, Unresolved,
    },
};
use crate::{
    features::{conversations::composer::context::AccessStatus, projects::ProjectPicker},
    primitives::controls::{Button, Div, Input, Section, Textarea},
};
use dioxus::prelude::*;
use kanto_contracts::runs::RunLifecycleState;

#[component]
pub(super) fn RunSection(panel: Panel, on_open_chat: EventHandler<i64>) -> Element {
    let Some(editing) = panel.editing() else {
        return rsx! {};
    };
    if editing.draft.reference().is_none() || editing.draft.retired() {
        return rsx! {};
    }
    let key = editing.key;
    // While a start for this version is held, the typed inputs are frozen, so the
    // retry matches what was first sent.
    let held = actions::held_start_for(panel, &editing);
    let sending = held
        .as_ref()
        .is_some_and(|entry| entry.state == Settle::Sending);
    let unconfirmed = held
        .as_ref()
        .is_some_and(|entry| entry.state == Settle::Unconfirmed);
    let frozen = sending || unconfirmed;
    let draft = editing.draft;
    let form = draft.run.clone();
    let (provider, model) = {
        let state = panel.app.read();
        (state.effective_provider(), state.effective_model())
    };
    rsx! {
        Section { class: "flex flex-col gap-3 border-t border-kanto-border pt-4", aria_label: "Run this version",
            h2 { class: "m-0 text-sm font-semibold text-kanto-primary", "Run this version" }
            if draft.dirty() {
                p { class: "m-0 text-xs text-kanto-muted",
                    "Save changes first. A run uses the saved version, not unsaved text."
                }
            }
            p { class: "m-0 text-xs text-kanto-muted",
                "Model: {provider} / {model}"
            }
            label { class: "block text-xs text-kanto-muted", "Objective",
                Textarea {
                    class: "kanto-field mt-1 min-h-20 w-full",
                    aria_label: "Run objective",
                    value: "{form.objective}",
                    disabled: frozen,
                    oninput: move |event: FormEvent| edit_run(panel, key, move |run| run.objective = event.value()),
                }
            }
            label { class: "block text-xs text-kanto-muted", "Arguments (JSON object)",
                Textarea {
                    class: "kanto-field mt-1 min-h-16 w-full font-mono text-[13px]",
                    aria_label: "Run arguments",
                    value: "{form.args}",
                    disabled: frozen,
                    oninput: move |event: FormEvent| edit_run(panel, key, move |run| run.args = event.value()),
                }
            }
            label { class: "block text-xs text-kanto-muted", "Acceptance criteria, one per line",
                Textarea {
                    class: "kanto-field mt-1 min-h-16 w-full",
                    aria_label: "Run acceptance criteria",
                    value: "{form.criteria}",
                    disabled: frozen,
                    oninput: move |event: FormEvent| edit_run(panel, key, move |run| run.criteria = event.value()),
                }
            }
            Div { class: "grid grid-cols-2 gap-2 text-xs",
                label { "Model attempts",
                    Input {
                        class: "kanto-field w-full",
                        inputmode: "numeric",
                        placeholder: "Required",
                        aria_label: "Run model attempt limit",
                        value: "{form.model_attempts}",
                        disabled: frozen,
                        oninput: move |event: FormEvent| edit_run(panel, key, move |run| run.model_attempts = event.value()),
                    }
                }
                label { "Tool operations",
                    Input {
                        class: "kanto-field w-full",
                        inputmode: "numeric",
                        placeholder: "Required",
                        aria_label: "Run tool operation limit",
                        value: "{form.tool_operations}",
                        disabled: frozen,
                        oninput: move |event: FormEvent| edit_run(panel, key, move |run| run.tool_operations = event.value()),
                    }
                }
                label { "Parallel workers",
                    Input {
                        class: "kanto-field w-full",
                        inputmode: "numeric",
                        placeholder: "Required",
                        aria_label: "Run worker limit",
                        value: "{form.parallel_workers}",
                        disabled: frozen,
                        oninput: move |event: FormEvent| edit_run(panel, key, move |run| run.parallel_workers = event.value()),
                    }
                }
                label { "Elapsed seconds",
                    Input {
                        class: "kanto-field w-full",
                        inputmode: "numeric",
                        placeholder: "Required",
                        aria_label: "Run elapsed time limit",
                        value: "{form.elapsed_seconds}",
                        disabled: frozen,
                        oninput: move |event: FormEvent| edit_run(panel, key, move |run| run.elapsed_seconds = event.value()),
                    }
                }
            }
            Div { class: "flex flex-wrap items-center gap-2 text-xs text-kanto-muted",
                ProjectPicker { app: panel.app }
                AccessStatus { app: panel.app }
            }
            Div { class: "flex flex-wrap gap-2",
                Button {
                    r#type: "button",
                    class: "kanto-button",
                    disabled: sending || (!unconfirmed && !draft.can_run()),
                    onclick: move |_| actions::start_run(panel, on_open_chat),
                    if sending {
                        "Starting…"
                    } else if unconfirmed {
                        "Retry same start"
                    } else {
                        "Start run"
                    }
                }
            }
            if let RunNotice::Invalid(message) = &form.notice {
                p { role: "alert", class: "m-0 text-xs text-kanto-danger", "{message}" }
            }
            if let RunNotice::Failed(message) = &form.notice {
                p { role: "alert", class: "m-0 text-xs text-kanto-danger", "Start failed: {message}" }
            }
            if unconfirmed {
                p { role: "status", class: "m-0 text-xs text-kanto-secondary",
                    "Couldn't confirm the run started. Retrying won't start a second run."
                }
            }
            if form.notice == RunNotice::Started {
                p { role: "status", class: "m-0 text-xs text-kanto-muted",
                    "Run started. It is listed under Workflow runs."
                }
            }
        }
    }
}

/// Writes not yet settled, then runs started from this pane, newest first. Only the
/// signed-in owner's entries are listed. The list scrolls within its own bounded
/// region, so a short phone workspace still reaches every run and its controls.
#[component]
pub(super) fn RunsPanel(panel: Panel, on_open_chat: EventHandler<i64>) -> Element {
    let owner = panel.signed_in();
    let held = panel
        .unresolved
        .read()
        .iter()
        .filter(|entry| owner.as_ref() == Some(&entry.owner))
        .map(|entry| entry.ticket)
        .collect::<Vec<_>>();
    let run_ids = panel
        .runs
        .read()
        .iter()
        .filter(|run| owner.as_ref() == Some(&run.owner))
        .map(|run| run.run_id.clone())
        .collect::<Vec<_>>();
    let listing = panel.run_listing.read();
    let owned = owner.is_some() && listing.owner == owner;
    let status = if owned {
        listing.status.clone()
    } else {
        ListStatus::Idle
    };
    let more = owned && listing.next_before.is_some();
    drop(listing);
    rsx! {
        Div { class: "flex max-h-[40vh] shrink-0 flex-col overflow-y-auto border-t border-kanto-border",
            Div { class: "flex items-center justify-between px-3 pt-2 text-xs",
                h2 { class: "m-0 font-semibold text-kanto-muted", "Workflow runs" }
                Button {
                    r#type: "button", class: "kanto-button",
                    disabled: owner.is_none() || status == ListStatus::Loading,
                    onclick: move |_| discovery::reload(panel, None), "Refresh runs"
                }
            }
            if let ListStatus::Failed(message) = &status {
                p { role: "alert", class: "m-0 px-3 py-2 text-xs text-kanto-danger", "Runs unavailable: {message}" }
            }
            if run_ids.is_empty() && status == ListStatus::Ready {
                p { class: "m-0 px-3 py-2 text-xs text-kanto-muted", "No workflow runs yet." }
            }
            if !held.is_empty() {
                Section { class: "flex flex-col", aria_label: "Not confirmed",
                    h2 { class: "m-0 px-3 pt-3 pb-1 text-xs font-semibold text-kanto-muted", "Not confirmed" }
                    for ticket in held {
                        HeldRow { key: "{ticket}", panel, ticket, on_open_chat }
                    }
                }
            }
            if !run_ids.is_empty() {
                Section { class: "flex flex-col", aria_label: "Workflow runs",
                    for run_id in run_ids {
                        RunItem { key: "{run_id}", panel, run_id, on_open_chat }
                    }
                }
            }
            if more {
                Button {
                    r#type: "button", class: "kanto-button m-2 self-start",
                    disabled: status == ListStatus::Loading,
                    onclick: move |_| discovery::more(panel), "Older runs"
                }
            }
        }
    }
}

/// Retry sends the exact request whose reply was lost.
#[component]
fn HeldRow(panel: Panel, ticket: u64, on_open_chat: EventHandler<i64>) -> Element {
    let Some(entry) = panel
        .unresolved
        .read()
        .iter()
        .find(|entry| entry.ticket == ticket)
        .cloned()
    else {
        return rsx! {};
    };
    let label = held_label(&entry);
    let unconfirmed = entry.state == Settle::Unconfirmed;
    rsx! {
        Div { class: "flex flex-col gap-1 border-b border-kanto-border px-3 py-2 text-xs",
            span { class: "truncate text-sm text-kanto-primary", "{entry.title}" }
            span { class: "text-kanto-muted", "{label}" }
            Div { class: "flex flex-wrap gap-2",
                if unconfirmed {
                    Button {
                        r#type: "button",
                        class: "kanto-button",
                        onclick: move |_| actions::send(panel, ticket, on_open_chat),
                        "Retry"
                    }
                }
            }
        }
    }
}

#[component]
fn RunItem(panel: Panel, run_id: String, on_open_chat: EventHandler<i64>) -> Element {
    let owner = panel.signed_in();
    let Some(run) = panel
        .runs
        .read()
        .iter()
        .find(|run| run.run_id == run_id && owner.as_ref() == Some(&run.owner))
        .cloned()
    else {
        return rsx! {};
    };
    let chat_id = run.chat_id;
    let live = run.is_live();
    let stopping = matches!(run.status(), Some(RunLifecycleState::Cancelling));
    // Controls stay in place and are disabled while an inspection or control is in flight,
    // so they do not flicker away under the pointer.
    let controllable = live && !stopping;
    let paused = run.paused();
    let status = run.status().map_or("Checking…", status_label);
    let error = run.view.as_ref().and_then(|view| view.error.clone());
    let has_result = run.view.as_ref().is_some_and(|view| view.result.is_some());
    let reference = run.reference().cloned();
    let pause_id = run.run_id.clone();
    let stop_id = run.run_id.clone();
    rsx! {
        Div { class: "flex flex-col gap-1 border-b border-kanto-border px-3 py-2 text-xs",
            span { class: "truncate text-sm text-kanto-primary", "{run.title}" }
            span { class: "text-kanto-muted", "{status}" }
            if paused && live {
                span { class: "text-kanto-muted", "Paused. Running workers will finish." }
            }
            if let Some(error) = error {
                p { class: "m-0 text-kanto-danger", "{error}" }
            }
            if has_result {
                p { class: "m-0 text-kanto-muted", "Result is in the chat." }
            }
            if let Some(notice) = &run.notice {
                p { role: "status", class: "m-0 text-kanto-secondary", "{notice}" }
            }
            Div { class: "flex flex-wrap gap-2",
                Button {
                    r#type: "button",
                    class: "kanto-button",
                    onclick: move |_| on_open_chat.call(chat_id),
                    "Open chat"
                }
                if let Some(reference) = reference {
                    Button {
                        r#type: "button",
                        class: "kanto-button",
                        onclick: move |_| actions::request_replace(panel, Replacement::Revision(reference.clone())),
                        "Open script version"
                    }
                }
                if controllable {
                    Button {
                        r#type: "button",
                        class: "kanto-button",
                        disabled: run.busy,
                        title: "Starts no new work. Running workers finish.",
                        onclick: move |_| actions::control_run(panel, pause_id.clone(), RunControl::Pause(!paused)),
                        if paused {
                            "Resume"
                        } else {
                            "Pause"
                        }
                    }
                    Button {
                        r#type: "button",
                        class: "kanto-button text-kanto-danger",
                        disabled: run.busy,
                        title: "Stops this run's workers. Completed results are kept.",
                        onclick: move |_| actions::control_run(panel, stop_id.clone(), RunControl::Stop),
                        "Stop"
                    }
                }
            }
        }
    }
}

/// Plain state for one held write: what it is and where it stands.
fn held_label(entry: &Unresolved) -> String {
    let kind = match entry.request {
        Request::Save(_) => "Save",
        Request::Start(_) => "Run",
        Request::Retire(_) => "Retire",
    };
    let state = match entry.state {
        Settle::Sending => "sending",
        Settle::Unconfirmed => "unknown",
    };
    format!("{kind} {state}")
}

/// Writes one typed run input into the visible draft. Stale keys are ignored.
fn edit_run(panel: Panel, key: u64, apply: impl FnOnce(&mut RunForm)) {
    actions::update_draft(panel, key, |draft| apply(&mut draft.run));
}

//! The web composer outbox. Like native mobile, unsent items live in this
//! chat's frontend session; only admission of a message goes to the server.
use super::{run, state::RunEnding};
use crate::{
    features::{chat_sessions, run_view},
    models::AppState,
};
use dioxus::prelude::*;
use kanto_contracts::{
    attachments::StoredAttachment,
    providers::SpeedVariant,
    runs::submissions::{ComposerStartup, ComposerSubmissionReference},
};

#[cfg(test)]
mod tests;

const MAX_ITEMS: usize = 32;
const FAILURE: &str = "Couldn't send the queued message. Try again.";

#[derive(Clone, PartialEq)]
pub(super) struct Item {
    pub reference: ComposerSubmissionReference,
    pub text: String,
    pub files: Vec<StoredAttachment>,
    pub speed: SpeedVariant,
    directory: Option<String>,
    worktree: Option<String>,
}

#[derive(Clone, Default, PartialEq)]
enum Phase {
    Waiting(String),
    Ready,
    #[default]
    Paused,
}

#[derive(Clone, Default, PartialEq)]
pub(crate) struct Queue {
    items: Vec<Item>,
    phase: Phase,
    sending: Option<ComposerSubmissionReference>,
    failed: bool,
}

impl Queue {
    pub(crate) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    fn push(&mut self, item: Item, run: &str) {
        if self.is_empty() {
            self.phase = Phase::Waiting(run.into());
        }
        self.items.push(item);
    }

    fn begin(&mut self, reference: &ComposerSubmissionReference) -> bool {
        if self.sending.is_some() || !self.items.iter().any(|item| item.reference == *reference) {
            return false;
        }
        self.failed = false;
        self.sending = Some(reference.clone());
        true
    }

    pub(crate) fn admitted(
        &mut self,
        reference: &ComposerSubmissionReference,
        run: &str,
        start: ComposerStartup,
    ) {
        if self.sending.as_ref() != Some(reference) {
            return;
        }
        self.items.retain(|item| item.reference != *reference);
        self.sending = None;
        self.phase = if start == ComposerStartup::BoundaryFailed {
            Phase::Paused
        } else {
            Phase::Waiting(run.into())
        };
    }

    pub(crate) fn rejected(&mut self, reference: &ComposerSubmissionReference) {
        if self.sending.as_ref() == Some(reference) {
            self.sending = None;
            self.phase = Phase::Paused;
            self.failed = true;
        }
    }

    pub(super) fn waiting_run(&self) -> Option<&str> {
        match &self.phase {
            Phase::Waiting(run) if !self.is_empty() && self.sending.is_none() => Some(run),
            _ => None,
        }
    }

    pub(crate) fn pause_waiting(&mut self) {
        if matches!(self.phase, Phase::Waiting(_)) {
            self.phase = Phase::Paused;
        }
    }

    fn settle(&mut self, run: &str, ending: RunEnding) {
        if matches!(&self.phase, Phase::Waiting(waiting) if waiting == run) {
            self.phase = if ending == RunEnding::Completed {
                Phase::Ready
            } else {
                Phase::Paused
            };
        }
    }

    fn next(&self) -> Option<Item> {
        if self.sending.is_none() && self.phase == Phase::Ready {
            self.items.first().cloned()
        } else {
            None
        }
    }
}

pub(crate) fn can_enqueue(state: &AppState) -> bool {
    state.chat.selected_chat > 0
        && state.chat.pending_run_chat_id == Some(state.chat.selected_chat as i64)
        && state
            .chat
            .activity_run
            .as_ref()
            .is_some_and(|(chat, _, _)| *chat == state.chat.selected_chat as i64)
        && !state.chat.loading_chat
        && !state.chat.conversation_pending
        && state.projects.pending.is_none()
        && state.chat.pending_submission.is_none()
        && !state.chat.draft_activity.composing
        && state.chat.attachment_uploads == 0
        && !crate::features::attachments::blocks_send(state)
        && (!state.chat.input.trim().is_empty() || !state.chat.attachments.is_empty())
        && kanto_frontend_shared::commands::goal::parse(&state.chat.input).is_none()
        && state.chat.queue.items.len() < MAX_ITEMS
}

pub(crate) fn enqueue(mut app: Signal<AppState>) {
    let source = run_view::capture(app);
    let state = app.peek();
    let Some(owner) = chat_sessions::active_owner(&state) else {
        return;
    };
    if !source.current() || !can_enqueue(&state) {
        return;
    }
    let Some(binding) = state.auth.owner_identity() else {
        return;
    };
    let Ok(reference) = crate::platform::submission_identity::new_reference(&binding.runtime_id)
    else {
        drop(state);
        app.write().chat.submission_notice = Some("Couldn't queue the message. Try again.".into());
        return;
    };
    let item = Item {
        reference,
        text: state.chat.input.trim().into(),
        files: state.chat.attachments.clone(),
        speed: state.effective_speed(),
        directory: state.projects.selected_id.clone(),
        worktree: state.chat.worktree.clone(),
    };
    let run = state.chat.activity_run.as_ref().unwrap().1.clone();
    drop(state);
    app.with_mut(|state| {
        state.chat.queue.push(item, &run);
        chat_sessions::state::edit(state, owner, String::new());
        // No upload is in flight. Don't change the live run observer's epoch.
        state.chat.attachments.clear();
        state.chat.attachment_error = None;
    });
}

pub(super) fn settled(source: &run_view::Source, run_id: &str, ending: RunEnding) {
    if !source.current() || source.app.peek().chat.queue.is_empty() {
        return;
    }
    let mut app = source.app;
    app.write().chat.queue.settle(run_id, ending);
    send_next(app);
}

fn idle(state: &AppState) -> bool {
    state.chat.pending_run_chat_id.is_none()
        && state.chat.pending_submission.is_none()
        && state.chat.activity_run.is_none()
        && !state.chat.loading_chat
        && !state.chat.conversation_pending
        && state.projects.pending.is_none()
        && chat_sessions::active_owner(state).is_some()
}

fn send_next(app: Signal<AppState>) {
    let item = app.peek().chat.queue.next();
    if let Some(item) = item {
        send(app, item);
    }
}

fn send(mut app: Signal<AppState>, item: Item) {
    let source = run_view::capture(app);
    let state = app.peek();
    if !idle(&state) || !source.current() {
        return;
    }
    let same_project =
        state.projects.selected_id == item.directory && state.chat.worktree == item.worktree;
    drop(state);
    if !app.write().chat.queue.begin(&item.reference) {
        return;
    }
    let reference = item.reference.clone();
    if same_project {
        run::submit_queued(app, item);
    }
    // A local refusal never added an in-flight receipt; keep the message to edit or resume.
    if app.peek().chat.pending_submission.is_none() {
        app.write().chat.queue.rejected(&reference);
    }
}

fn edit(mut app: Signal<AppState>, reference: &ComposerSubmissionReference, text: &str) {
    let text = text.trim();
    if kanto_frontend_shared::commands::goal::parse(text).is_some() {
        app.write().chat.submission_notice =
            Some("Couldn't edit the queued message. Try again.".into());
        return;
    }
    let queue = &mut app.write().chat.queue;
    if queue.sending.as_ref() == Some(reference) {
        return;
    }
    let Some(index) = queue
        .items
        .iter()
        .position(|item| item.reference == *reference)
    else {
        return;
    };
    if text.is_empty() && queue.items[index].files.is_empty() {
        queue.items.remove(index);
    } else if text != queue.items[index].text {
        // An edited item is a different admission, just as on native mobile.
        let Ok(new) = crate::platform::submission_identity::new_reference(&reference.runtime_id)
        else {
            return;
        };
        queue.items[index].reference = new;
        queue.items[index].text = text.into();
    }
}

#[component]
pub(crate) fn Tray(mut app: Signal<AppState>) -> Element {
    use crate::primitives::controls::{Button, Textarea};
    let mut edit_id = use_signal(|| None::<ComposerSubmissionReference>);
    let mut text = use_signal(String::new);
    let state = app.read();
    let queue = state.chat.queue.clone();
    let idle = idle(&state);
    let busy = queue.sending.is_some();
    let can_send = idle && !busy;
    let inactive = state.chat.loading_chat || state.chat.conversation_pending;
    if queue.is_empty() || chat_sessions::active_owner(&state).is_none() {
        return rsx! {};
    }
    let paused = queue.phase == Phase::Paused;
    let count = queue.items.len();
    drop(state);
    rsx! {
        style { {include_str!("queue.css")} }
        div { class: "composer-queue",
            div { class: "composer-queue-head",
                span { if paused { "Paused · {count}" } else { "Queued · {count}" } }
                if paused {
                    Button { r#type: "button", disabled: !can_send,
                        onclick: move |_| {
                            if !self::idle(&app.peek()) { return; }
                            app.write().chat.queue.phase = Phase::Ready;
                            send_next(app);
                        },
                        "Resume"
                    }
                }
            }
            if queue.failed { p { role: "status", "{FAILURE}" } }
            ol { aria_label: "Queued messages",
                for (index, item) in queue.items.into_iter().enumerate() {
                    {
                        let id = item.reference.clone();
                        let is_editing = edit_id.read().as_ref() == Some(&id);
                        let locked = inactive || queue.sending.as_ref() == Some(&id);
                        let yes = id.clone();
                        let change = id.clone();
                        let cancel = id.clone();
                        let move_id = id.clone();
                        let remove_id = id.clone();
                        let label = if item.text.is_empty() {
                            item.files.iter().map(|file| file.name.as_str()).collect::<Vec<_>>().join(", ")
                        } else { item.text.clone() };
                        rsx! {
                            li { key: "{id.nonce}", class: "composer-queue-row",
                                span { aria_hidden: "true", "{index + 1}" }
                                if is_editing {
                                    Textarea { aria_label: "Edit queued message", rows: "2", disabled: locked, value: text(),
                                        onmounted: move |event: MountedEvent| {
                                            let node = event.data();
                                            spawn(async move { let _ = node.set_focus(true).await; });
                                        },
                                        oninput: move |event: FormEvent| text.set(event.value()),
                                        onkeydown: move |event: KeyboardEvent| {
                                            if !event.is_composing() && event.key() == Key::Enter && event.modifiers().is_empty() {
                                                event.prevent_default();
                                                event.stop_propagation();
                                                edit(app, &yes, &text.peek());
                                                edit_id.set(None);
                                            } else if event.key() == Key::Escape {
                                                event.prevent_default();
                                                event.stop_propagation();
                                                edit_id.set(None);
                                            }
                                        },
                                        onblur: move |_| {
                                            if edit_id.peek().as_ref() == Some(&cancel) {
                                                edit(app, &cancel, &text.peek());
                                                edit_id.set(None);
                                            }
                                        }
                                    }
                                } else {
                                    Button { class: "composer-queue-text", title: "{label}", r#type: "button", disabled: locked,
                                        onclick: { let text_value = item.text.clone(); move |_| {
                                            text.set(text_value.clone());
                                            edit_id.set(Some(change.clone()));
                                        } },
                                        "{label}"
                                    }
                                    div { class: "composer-queue-actions",
                                        if index > 0 {
                                            Button { r#type: "button", title: "Move up", aria_label: "Move up", disabled: locked || busy,
                                                onclick: move |_| {
                                                    let queue = &mut app.write().chat.queue;
                                                    if queue.sending.is_none() {
                                                        if let Some(index) = queue.items.iter().position(|item| item.reference == move_id).filter(|i| *i > 0) {
                                                            queue.items.swap(index - 1, index);
                                                        }
                                                    }
                                                },
                                                "↑"
                                            }
                                        }
                                        Button { r#type: "button", title: "Edit", aria_label: "Edit", disabled: locked,
                                            onclick: { let original = item.text.clone(); move |_| {
                                                text.set(original.clone());
                                                edit_id.set(Some(id.clone()));
                                            } },
                                            "✎"
                                        }
                                        Button { r#type: "button", title: "Send now", aria_label: "Send now", disabled: locked || !can_send,
                                            onclick: move |_| send(app, item.clone()),
                                            crate::components::shared::icons::IconSend {}
                                        }
                                        Button { r#type: "button", title: "Remove", aria_label: "Remove", disabled: locked,
                                            onclick: move |_| {
                                                let queue = &mut app.write().chat.queue;
                                                if queue.sending.as_ref() != Some(&remove_id) {
                                                    queue.items.retain(|item| item.reference != remove_id);
                                                }
                                            },
                                            crate::components::shared::icons::IconClose {}
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

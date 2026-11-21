//! View-owned transcript pages, captured to the authenticated chat generation.
use crate::{
    features::run_view,
    models::AppState,
    primitives::controls::{Button, Div},
};
use dioxus::prelude::*;
use kanto_client::conversations::ConversationConnection;
use kanto_contracts::conversations::transcript::*;
use std::collections::BTreeMap;
mod content;
#[cfg(test)]
mod tests;
pub(crate) use content::{copy_message, ContinueMessage, MessageCopy};

#[derive(Clone, PartialEq)]
struct Replacement {
    page: TranscriptPage,
    through: i64,
    // Exact accepted view, captured synchronously with the canonical response.
    binding: Option<kanto_contracts::identity::SessionBinding>,
    project: Option<String>,
    account: crate::features::draft::Edit,
    runtime: crate::features::draft::Edit,
    attachments: u64,
    chat: usize,
    received: Vec<crate::features::conversations::state::ChatMessage>,
}
impl Replacement {
    fn current(&self, state: &AppState) -> bool {
        self.binding == state.auth.binding
            && self.project == state.projects.selected_id
            && self.account == state.auth.selection_epoch
            && self.runtime == state.runtime.selection_epoch
            && self.attachments == state.chat.attachment_epoch
            && self.chat == state.chat.selected_chat
    }
}

#[derive(Clone, Default, PartialEq)]
pub(crate) struct History {
    pub chat: i64,
    pub before: Option<i64>,
    pub through: i64,
    pub entries: BTreeMap<usize, (u64, bool)>,
    pub failed_runs: BTreeMap<usize, kanto_contracts::conversations::transcript::FailedRunNotice>,
    pub content_offsets: BTreeMap<usize, u32>,
    pub pending: bool,
    pub epoch: u64,
    replacement: Option<Replacement>,
    replacement_pending: bool,
    generation: crate::features::draft::Edit,
}

pub(crate) fn replace(state: &mut AppState, page: TranscriptPage, through: i64) {
    // Local stream IDs are NOT database IDs, even after the stream settles.
    // Stage a bounded canonical page instead of replacing received long text
    // with previews. CanonicalSync reads each row by its authoritative ID.
    let long_received = (state.chat.history.chat == 0
        || state.chat.history.chat == state.chat.selected_chat as i64)
        && state.chat.messages.iter().any(|m| {
            matches!(
                m.role,
                crate::features::conversations::state::MessageRole::Assistant
                    | crate::features::conversations::state::MessageRole::Thinking
            ) && m.content.chars().count() > CONTENT_CHARS as usize
        });
    let truncated = page.entries.iter().any(|e| {
        matches!(e.message.role.as_str(), "assistant" | "thinking" | "user")
            && (e.message.content.chars().count() as u64) < e.content_chars
    });
    if long_received && truncated
        || page.entries.iter().any(|e| {
            e.presentation_deferred
                && matches!(e.message.tool_name.as_deref(), Some("show" | "ask_user"))
        })
    {
        state.chat.history.epoch = state.chat.history.epoch.wrapping_add(1);
        state.chat.history.generation = Default::default();
        state.chat.history.pending = false;
        state.chat.history.replacement = Some(Replacement {
            page,
            through,
            binding: state.auth.binding.clone(),
            project: state.projects.selected_id.clone(),
            account: state.auth.selection_epoch.clone(),
            runtime: state.runtime.selection_epoch.clone(),
            attachments: state.chat.attachment_epoch,
            chat: state.chat.selected_chat,
            received: state.chat.messages.clone(),
        });
        state.chat.history.replacement_pending = false;
        return;
    }
    apply_page(state, page, through);
}

fn apply_page(state: &mut AppState, page: TranscriptPage, through: i64) {
    if let Some(selection) = page.project {
        crate::features::projects::apply_chat_snapshot(state, selection);
    }
    let old = std::mem::take(&mut state.chat.history);
    let same_chat = old.chat == state.chat.selected_chat as i64;
    // Only history.entries binds a row to its canonical ID. Streamed local IDs
    // can collide with database IDs and must never supply retained content.
    let mut canonical: BTreeMap<_, _> = std::mem::take(&mut state.chat.messages)
        .into_iter()
        .filter(|row| same_chat && old.entries.contains_key(&row.id))
        .map(|row| (row.id, row))
        .collect();
    let first = page.entries.first().map(|entry| entry.message.id as usize);
    let older_ids: Vec<_> = canonical
        .keys()
        .copied()
        .filter(|id| first.is_some_and(|first| *id < first))
        .collect();
    state.chat.history = History {
        chat: state.chat.selected_chat as i64,
        through,
        before: if older_ids.is_empty() {
            page.next_before
        } else {
            old.before
        },
        epoch: old.epoch.wrapping_add(1),
        ..Default::default()
    };
    for id in older_ids {
        state.chat.history.entries.insert(id, old.entries[&id]);
        if let Some(notice) = old.failed_runs.get(&id) {
            state.chat.history.failed_runs.insert(id, notice.clone());
        }
        if let Some(offset) = old.content_offsets.get(&id) {
            state.chat.history.content_offsets.insert(id, *offset);
        }
        state.chat.messages.push(canonical.remove(&id).unwrap());
    }
    for entry in page.entries {
        let id = entry.message.id as usize;
        let metadata = (entry.content_chars, entry.presentation_deferred);
        if let Some(notice) = &entry.failed_run {
            state.chat.history.failed_runs.insert(id, notice.clone());
        }
        let mut message = project(entry);
        let mut deferred = metadata.1;
        if let Some(retained) = canonical.remove(&id) {
            if retained.role == message.role && old.entries[&id].0 == metadata.0 {
                if retained.content.chars().count() > message.content.chars().count()
                    || old.content_offsets.contains_key(&id)
                {
                    message.content = retained.content;
                    if let Some(offset) = old.content_offsets.get(&id) {
                        state.chat.history.content_offsets.insert(id, *offset);
                    }
                }
                if deferred && !old.entries[&id].1 {
                    message.tool = retained.tool;
                    deferred = false;
                }
            }
        }
        state
            .chat
            .history
            .entries
            .insert(id, (metadata.0, deferred));
        state.chat.messages.push(message);
    }
    state
        .chat
        .opened_tool_runs
        .retain(|id| same_chat && state.chat.history.entries.contains_key(id));
    state
        .chat
        .tool_overrides
        .retain(|id, _| same_chat && state.chat.history.entries.contains_key(id));
    state.chat.next_message_id = state
        .chat
        .messages
        .iter()
        .map(|m| m.id)
        .max()
        .unwrap_or(0)
        .saturating_add(1);
}

fn project(entry: TranscriptEntry) -> crate::features::conversations::state::ChatMessage {
    let mut message = crate::features::conversations::state::chat_message_from_store(entry.message);
    if let (Some(tool), Some(id)) = (&mut message.tool, entry.tool_call_id) {
        tool.id = id;
    }
    message
}

#[component]
pub(crate) fn OlderMessages(mut app: Signal<AppState>) -> Element {
    // Copy the few scalars this pager needs; never clone the history maps.
    let mut visible = use_signal(|| false);
    let (chat, selected, before, pending, replacing) = {
        let state = app.read();
        (
            state.chat.history.chat,
            state.chat.selected_chat as i64,
            state.chat.history.before,
            state.chat.history.pending,
            state.chat.history.replacement.is_some(),
        )
    };
    use_effect(use_reactive!(|chat,
                              selected,
                              before,
                              pending,
                              replacing| {
        if visible() && chat == selected && before.is_some() && !pending && !replacing {
            older(app);
        }
    }));
    rsx! {
        CanonicalSync { app }
        if chat == selected && before.is_some() && !replacing {
            Div { class: "history-auto-sentinel", aria_hidden: "true",
                onvisible: move |event: VisibleEvent| visible.set(event.is_intersecting().unwrap_or(false)),
            }

        }
    }
}

// Retry only the captured read, never a write or a newly selected view.
async fn quiet_read<T, E, F: std::future::Future<Output = Result<T, E>>>(
    current: impl Fn() -> bool,
    mut read: impl FnMut() -> F,
) -> Option<T> {
    let mut delay = 250;
    while current() {
        let result = read().await;
        if !current() {
            return None;
        }
        if let Ok(value) = result {
            return Some(value);
        }
        futures_timer::Delay::new(std::time::Duration::from_millis(delay)).await;
        delay = (delay * 2).min(4000);
    }
    None
}

#[component]
fn CanonicalSync(mut app: Signal<AppState>) -> Element {
    let (replacement, pending, epoch, current) = {
        let state = app.read();
        (
            state.chat.history.replacement.is_some(),
            state.chat.history.replacement_pending,
            state.chat.history.epoch,
            state
                .chat
                .history
                .replacement
                .as_ref()
                .is_some_and(|r| r.current(&state)),
        )
    };
    use_effect(use_reactive!(|replacement, pending, epoch, current| {
        if !replacement || pending || !current {
            return;
        }
        let source = run_view::capture(app);
        let Some(replacement) = app.peek().chat.history.replacement.clone() else {
            return;
        };
        app.write().chat.history.replacement_pending = true;
        source.clone().spawn(async move {
            let result = quiet_read(
                || {
                    source.current()
                        && app.peek().chat.history.epoch == epoch
                        && app.peek().chat.messages == replacement.received
                },
                || content::hydrate_replacement(&source, replacement.page.clone(), epoch),
            )
            .await;
            if !source.current() || app.peek().chat.history.epoch != epoch {
                return;
            }
            app.with_mut(|state| {
                state.chat.history.replacement_pending = false;
                if let Some(page) = result {
                    apply_page(state, page, replacement.through);
                } else {
                    // New received output wins over an earlier canonical response.
                    state.chat.history.replacement = None;
                }
            });
        });
    }));
    rsx! {}
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn replacing(history: &History) -> bool {
    history.replacement.is_some()
}

pub(crate) fn older(mut app: Signal<AppState>) -> bool {
    let source = run_view::capture(app);
    let (before, pending, chat, through, generation, epoch, replacing) = {
        let state = app.peek();
        let history = &state.chat.history;
        (
            history.before,
            history.pending,
            history.chat,
            history.through,
            history.generation.clone(),
            history.epoch,
            history.replacement.is_some(),
        )
    };
    let Some(before) = before.filter(|_| !pending && !replacing && chat == source.chat_id) else {
        return false;
    };
    app.write().chat.history.pending = true;
    source.clone().spawn(async move {
        let result = quiet_read(
            || {
                source.current()
                    && app.peek().chat.history.generation == generation
                    && app.peek().chat.history.epoch == epoch
            },
            || async {
                let mut page = source
                    .endpoint()?
                    .transcript_page(TranscriptRequest {
                        chat_id: source.chat_id,
                        before: Some(before),
                        through,
                        limit: PAGE_SIZE,
                    })
                    .await?;
                content::restore_question_cards(&source, &mut page).await?;
                Ok::<_, kanto_client::connection::ClientError>(page)
            },
        )
        .await;
        if !source.current()
            || app.peek().chat.history.generation != generation
            || app.peek().chat.history.epoch != epoch
        {
            return;
        }
        app.with_mut(|state| {
            state.chat.history.pending = false;
            if let Some(page) = result {
                state.chat.history.before = page.next_before;
                let mut older = Vec::new();
                for entry in page.entries {
                    if state
                        .chat
                        .messages
                        .iter()
                        .any(|m| m.persisted && m.id == entry.message.id as usize)
                    {
                        continue;
                    }
                    state.chat.history.entries.insert(
                        entry.message.id as usize,
                        (entry.content_chars, entry.presentation_deferred),
                    );
                    if let Some(notice) = &entry.failed_run {
                        state
                            .chat
                            .history
                            .failed_runs
                            .insert(entry.message.id as usize, notice.clone());
                    }
                    older.push(project(entry));
                }
                older.append(&mut state.chat.messages);
                state.chat.messages = older;
            }
        });
    });
    true
}

/// Paging state for one message, computed by the transcript so `MessagePages`
/// props can memoize instead of subscribing every row to the whole app state.
pub(crate) fn page_metadata(state: &AppState, message_id: usize) -> (Option<(u64, bool)>, u32) {
    let history = &state.chat.history;
    let metadata = (history.chat == state.chat.selected_chat as i64)
        .then(|| history.entries.get(&message_id).copied())
        .flatten();
    let offset = history
        .content_offsets
        .get(&message_id)
        .copied()
        .unwrap_or(0);
    (metadata, offset)
}

/// Replaces one displayed chunk, rather than accumulating a giant body in the view.
/// `body_chars` is the character count of the body actually rendered beside this
/// control, so the shown range and the forward page bound match the real DOM
/// body instead of assuming a full chunk.
#[component]
pub(crate) fn MessagePages(
    mut app: Signal<AppState>,
    message_id: usize,
    metadata: Option<(u64, bool)>,
    epoch: u64,
    offset: u32,
    body_chars: u64,
) -> Element {
    #[cfg(test)]
    crate::features::conversations::transcript::message_pages_renders_add();
    let mut pending = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let Some((total, deferred)) = metadata else {
        return rsx! {};
    };
    let start = u64::from(offset);
    // Never claim a range past the rendered body or past the durable total; an
    // empty fetched chunk still keeps "Earlier text" reachable.
    let shown_end = start.saturating_add(body_chars).min(total).max(start);
    let more_text = total > shown_end;
    let paging = more_text || deferred || offset > 0;
    let mut fetch = move |next: u32| {
        if pending() {
            return;
        }
        let source = run_view::capture(app);
        pending.set(true);
        error.set(None);
        spawn(async move {
            let result = async {
                source
                    .endpoint()?
                    .content_page(ContentRequest {
                        chat_id: source.chat_id,
                        message_id: message_id as i64,
                        offset: next,
                    })
                    .await
            }
            .await;
            if !source.current() || app.peek().chat.history.epoch != epoch {
                return;
            }
            pending.set(false);
            match result {
                Ok(page) => {
                    app.with_mut(|state| {
                        if let Some(message) = state
                            .chat
                            .messages
                            .iter_mut()
                            .find(|m| m.persisted && m.id == message_id)
                        {
                            message.content = page.text.clone();
                            if let Some(tool) = &mut message.tool {
                                tool.details = page.text;
                            }
                            state.chat.history.content_offsets.insert(message_id, next);
                        }
                    });
                }
                Err(_) => error.set(Some("Couldn't open more. Try again.".into())),
            }
        });
    };
    rsx! {
        if paging {
            Div { class: "message-content-pager", aria_label: "Message content pages",
                if more_text || offset > 0 {
                    Button { class: "kanto-button", disabled: pending() || offset==0, onclick: move |_| fetch(offset.saturating_sub(CONTENT_CHARS)), "Earlier text" }
                    span { "Characters {start+1}–{shown_end} of {total}" }
                    Button { class: "kanto-button", disabled: pending() || !more_text, onclick: move |_| fetch(offset.saturating_add(CONTENT_CHARS)), "Later text" }
                    span { class: "text-kanto-muted", "Copy copies the displayed text" }
                }
                if deferred {
                    Button { class: "kanto-button", disabled: pending(), onclick: move |_| {
                        if pending() { return; }
                        let source = run_view::capture(app);
                        pending.set(true);
                        error.set(None);
                        spawn(async move {
                            let result = async { source.endpoint()?.tool_presentation(source.chat_id,message_id as i64).await }.await;
                            if !source.current() || app.peek().chat.history.epoch != epoch { return; }
                            pending.set(false);
                            match result {
                                Ok(Some(presentation)) => app.with_mut(|state| {
                                    if let Some(tool) = state.chat.messages.iter_mut().find(|m| m.persisted && m.id==message_id).and_then(|m| m.tool.as_mut()) { tool.presentation_json = Some(presentation); }
                                    if let Some(meta) = state.chat.history.entries.get_mut(&message_id) { meta.1 = false; }
                                }),
                                Ok(None) | Err(_) => {},
                            }
                        });
                    }, "Load rich tool details" }
                }
                if let Some(message) = error() { span { role: "status", crate::features::errors::InlineError { message } } }
            }
        }
    }
}

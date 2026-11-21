//! Memory settings: how Kanto remembers things between chats, the memory file in
//! File mode, and the saved memories in Direct and Agent mode.
use crate::{
    features::{
        dialogs::ConfirmSettingsActionDialog,
        run_view,
        settings_services::{retry_read, RequestOwner},
    },
    models::AppState,
    primitives::controls::{Button, Div, Input, Section, Select, Textarea},
};
use dioxus::prelude::*;
use kanto_client::connection::ClientError;
use kanto_contracts::{
    memory::{
        EmbeddingDescriptor, MemoryKind, MemoryMode, MemorySettings, StoredMemory,
        UpdateMemoryRequest,
    },
    memory::{EmbeddingInitializationState, MemoryPage, MemorySettingsSnapshot},
    providers::pools::ModelSelection,
};
use kanto_frontend_shared::memory::{
    agent_model_name, budget_tokens,
    file::{FileDraft, FileState},
    meta, mode_help, mode_label, pin_toggle, RecordFields, BUDGET_TOKENS, MODES,
};
mod agent_model;
mod desktop;
mod file;
mod original;
mod records;
mod requests;
mod state;
use kanto_contracts::memory::operations::*;
use state::*;

/// The SAME feature-owned signal graph may be allocated in the existing root
/// and passed through Settings. No secret Debug/Serialize and no second feed.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct MemoryEditor {
    owner: Signal<Option<MemoryOwners>>,
    draft: Signal<Option<SettingsDraft>>,
    file: Signal<Option<FileDraft>>,
    /// Whether a file read is running; only one runs at a time.
    file_reading: Signal<bool>,
    records: Signal<RecordPages>,
    descriptors: Signal<Vec<EmbeddingDescriptor>>,
    query: Signal<String>,
    query_generation: Signal<u64>,
    records_generation: Signal<u64>,
    exported: Signal<Option<ExportPage>>,
    export_generation: Signal<u64>,
    initialization_intent: Signal<Option<EmbeddingIntent>>,
    initialization: Signal<Option<kanto_contracts::memory::EmbeddingInitialization>>,
    initialization_generation: Signal<u64>,
    error: Signal<Option<String>>,
    retry: Signal<u64>,
    reviewed: Signal<Option<SettingsReview>>,
    review_generation: Signal<u64>,
}
#[derive(Clone)]
struct MemoryOwners {
    runtime: RequestOwner,
    view: RequestOwner,
    chat: i64,
}
impl MemoryEditor {
    pub(crate) fn new() -> Self {
        Self::in_scope(dioxus::core::current_scope_id())
    }
    /// Parent physical-root retirement guards consume custody, never grants.
    pub(crate) fn blocks_retirement(&self) -> bool {
        !self.draft.try_peek().is_ok_and(|d| {
            d.as_ref()
                .is_none_or(|d| !d.pending && !d.composing && !d.dirty())
        }) || !self
            .file
            .try_peek()
            .is_ok_and(|f| f.as_ref().is_none_or(|f| !f.unsaved()))
            || !self.records.try_peek().is_ok_and(|records| {
                records.retained.iter().all(|r| {
                    r.editor
                        .try_peek()
                        .is_ok_and(|e| e.flight.is_none() && !e.composing && !e.dirty())
                })
            })
            || !self.initialization_intent.try_peek().is_ok_and(|intent| {
                intent.is_none()
                    || self.initialization.try_peek().is_ok_and(|state| {
                        state.as_ref().is_some_and(|s| {
                            matches!(
                                s.state,
                                EmbeddingInitializationState::Completed
                                    | EmbeddingInitializationState::Failed
                            )
                        })
                    })
            })
    }
    fn in_scope(scope: ScopeId) -> Self {
        Self {
            owner: Signal::new_in_scope(None, scope),
            draft: Signal::new_in_scope(None, scope),
            file: Signal::new_in_scope(None, scope),
            file_reading: Signal::new_in_scope(false, scope),
            records: Signal::new_in_scope(RecordPages::default(), scope),
            descriptors: Signal::new_in_scope(vec![], scope),
            query: Signal::new_in_scope(String::new(), scope),
            query_generation: Signal::new_in_scope(0, scope),
            records_generation: Signal::new_in_scope(0, scope),
            exported: Signal::new_in_scope(None, scope),
            export_generation: Signal::new_in_scope(0, scope),
            initialization_intent: Signal::new_in_scope(None, scope),
            initialization: Signal::new_in_scope(None, scope),
            initialization_generation: Signal::new_in_scope(0, scope),
            error: Signal::new_in_scope(None, scope),
            retry: Signal::new_in_scope(0, scope),
            reviewed: Signal::new_in_scope(None, scope),
            review_generation: Signal::new_in_scope(0, scope),
        }
    }
}
#[component]
pub(crate) fn MemorySettingsPanel(
    chat_id: i64,
    #[props(default)] editor: Option<MemoryEditor>,
    #[props(default)] compact: bool,
) -> Element {
    let mut editing_options = use_signal(|| false);
    let mut browsing = use_signal(|| false);
    let app = use_context::<Signal<AppState>>();
    let source = use_hook(move || run_view::capture(app));
    let scope = source.connection.owner;
    let mut retained = use_hook(move || {
        editor
            .or_else(try_consume_context::<MemoryEditor>)
            .unwrap_or_else(|| MemoryEditor::in_scope(scope))
    });
    if retained.owner.peek().is_none() {
        retained.owner.set(Some(MemoryOwners {
            runtime: RequestOwner::runtime(source.clone()),
            view: RequestOwner::view(source.clone()),
            chat: source.chat_id,
        }));
    }
    let owners = retained.owner.peek().as_ref().unwrap().clone();
    let runtime = owners.runtime;
    let view = owners.view;
    let original_chat = owners.chat;
    use_context_provider(|| ScopedOwner(view.clone()));
    let MemoryEditor {
        mut draft,
        mut file,
        file_reading,
        mut records,
        mut descriptors,
        query,
        query_generation,
        mut records_generation,
        mut initialization_intent,
        mut initialization,
        mut initialization_generation,
        error,
        mut retry,
        mut reviewed,
        review_generation,
        ..
    } = retained;
    let mut error = error;
    // Visibility reacts to actual identity/scope epochs; authority still comes
    // from the ORIGINAL capture and is checked synchronously at every effect.
    let _context = {
        let state = app.read();
        (
            state.runtime.selection_epoch.clone(),
            state.auth.selection_epoch.clone(),
            state.chat_sessions.authority.clone(),
            state.ui.project_selection_view.clone(),
            state.chat.selected_chat,
            state.chat.attachment_epoch,
            state.projects.selected_id.clone(),
        )
    };
    let load_runtime = runtime.clone();
    let load_view = view.clone();
    let records_scope = records.origin_scope();
    let view_lifetime = use_signal(|| ());
    use_effect(move || {
        let generation = retry();
        let runtime = load_runtime.clone();
        let view = load_view.clone();
        records_generation.with_mut(|g| {
            *g = g
                .checked_add(1)
                .expect("memory record generation exhausted")
        });
        let records_request = *records_generation.peek();
        let q = query.peek().clone();
        let query_edit = *query_generation.peek();
        spawn(async move {
            let current = || runtime.current() && generation == retry();
            if draft.peek().is_none() {
                let result = retry_read(current, || requests::settings(&runtime, current)).await;
                if !current() {
                    return;
                }
                let Ok(value) = result else {
                    return;
                };
                if draft.peek().is_none() {
                    draft.set(Some(SettingsDraft::new(value)));
                }
            }
            let mode = draft
                .peek()
                .as_ref()
                .map_or(MemoryMode::Off, |d| d.base.settings.mode);
            let descriptor_read = async {
                if let Ok(items) =
                    retry_read(current, || requests::descriptors(&runtime, current)).await
                {
                    if current() {
                        descriptors.set(items);
                    }
                }
            };
            let memory_read = async {
                if mode == MemoryMode::File {
                    // Keep the flight as long as the file editor lives, so its busy flag is
                    // always released. Retrying requires this particular page to stay open.
                    let runtime = runtime.clone();
                    runtime.clone().spawn(async move {
                        let current = || {
                            view_lifetime.try_peek().is_ok()
                                && runtime.current()
                                && generation == retry()
                        };
                        let _ = file::read_file(&runtime, file, file_reading, true, current).await;
                    });
                }
                if mode.uses_records()
                    && original_chat == chat_id
                    && view.current()
                    && records.peek().page.is_none()
                {
                    let current = || {
                        current()
                            && view.current()
                            && records_generation() == records_request
                            && query_generation() == query_edit
                    };
                    let result = retry_read(current, || {
                        requests::records(&view, current, chat_id, q.clone(), None)
                    })
                    .await;
                    if current() {
                        if let Ok(value) = result {
                            records.with_mut(|p| {
                                p.query = q;
                                p.publish(value, false, records_scope);
                            });
                        }
                    }
                }
            };
            futures_util::join!(descriptor_read, memory_read);
        });
    });
    // Initial loading already fetches the descriptors. A confirmed mode
    // change repeats that load; a same-mode save only refreshes consent-bound
    // choices. Observing the initial revision must not issue a second read.
    let saved_binding = use_memo(move || {
        draft
            .read()
            .as_ref()
            .map(|d| (d.base.revision, d.base.settings.mode))
    });
    let mut seen_binding = use_signal(|| None);
    let descriptor_owner = runtime.clone();
    use_effect(move || {
        let Some((revision, mode)) = saved_binding() else {
            return;
        };
        let previous = *seen_binding.peek();
        seen_binding.set(Some((revision, mode)));
        let Some((old_revision, old_mode)) = previous else {
            return;
        };
        if old_mode != mode {
            retry += 1;
            return;
        }
        if old_revision == revision {
            return;
        }
        let owner = descriptor_owner.clone();
        spawn(async move {
            let fence = || {
                owner.current()
                    && draft
                        .peek()
                        .as_ref()
                        .is_some_and(|d| d.base.revision == revision)
            };
            if let Ok(items) = retry_read(fence, || requests::descriptors(&owner, fence)).await {
                if owner.current() && fence() {
                    descriptors.set(items);
                }
            }
        });
    });
    let file_unsaved = use_memo(move || file.read().as_ref().is_some_and(FileDraft::unsaved));
    // Desktop saves each finished change once; a refused save waits for the
    // next change instead of retrying in a loop.
    let mut tried = use_signal(|| None::<u64>);
    let auto_owner = runtime.clone();
    use_effect(move || {
        if compact {
            return;
        }
        let unsaved_file = file_unsaved();
        let Some(edit) = draft.read().as_ref().map(|d| {
            let leaves_file = d.base.settings.mode == MemoryMode::File
                && d.value.mode != MemoryMode::File
                && unsaved_file;
            (d.request().is_some() && !leaves_file).then_some(d.edit)
        }) else {
            tried.set(None);
            return;
        };
        if let Some(edit) = edit.filter(|edit| *tried.peek() != Some(*edit)) {
            tried.set(Some(edit));
            let owner = auto_owner.clone();
            spawn(async move { save_settings(draft, error, owner) });
        }
    });
    if !compact {
        return desktop::section(desktop::Page {
            app,
            editor: retained,
            runtime: runtime.clone(),
            chat_id,
            browsing,
            file_unsaved,
        });
    }
    let Some(value) = draft() else {
        return rsx! {
            Section { class: "settings-release-section", aria_label: "Memory settings",
                h2 { "Memory" }
            }
        };
    };
    let current = runtime.current();
    let save_owner = runtime.clone();
    let review_owner = runtime.clone();
    let model_owner = runtime.clone();
    let (low, high) = (BUDGET_TOKENS.start(), BUDGET_TOKENS.end());
    let shown = value.base.settings.mode;
    let mode = value.value.mode;
    // Leaving File mode would hide file text that has not been saved.
    let leaves_file = shown == MemoryMode::File && mode != MemoryMode::File && file_unsaved();
    let review_text = reviewed().map(|r| saved_summary(&r.saved.settings, &descriptors.peek()));
    let missing_choice = value
        .value
        .embedding_descriptor
        .as_ref()
        .is_some_and(|id| !descriptors.peek().iter().any(|d| &d.id == id));
    let provider_choice = descriptors
        .peek()
        .iter()
        .find(|d| Some(&d.id) == value.value.embedding_descriptor.as_ref())
        .and_then(|d| d.provider.clone());
    let remote_selected = value
        .value
        .embedding_descriptor
        .as_deref()
        .is_some_and(|id| id.starts_with("provider-"));
    rsx! {
        Section { class: "settings-release-section", aria_label: "Memory settings",
            h2 { "Memory" }
            if let Some(message) = error() { p { role: "alert", class: "settings-release-error", "{message}" } }
            if !current { p { role: "status", class: "settings-release-help", "The machine or session changed. Your edits weren't applied." } }
            if value.pending {
                p { role: "status", class: "settings-release-help", "The last save may not have gone through. Check below." }
                Button { class: "settings-release-action", disabled: value.checking, onclick: move |_| original::check_settings(draft, error), "Check or retry save" }
            }
            Div { class: "settings-card",
                div { class: "settings-media-row",
                    Button { class: "settings-media-title", onclick: move |_| editing_options.set(true),
                        span { class: "settings-row-icon", crate::features::settings_controls::SettingsMenuIcon { name: "memory" } }
                        span { class: "settings-row-copy", strong { "Memory" } small { if !mode.enabled() { "Off until you turn it on" } else { "{mode_label(mode)}" } } }
                    }
                    Input { r#type: "checkbox", role: "switch", aria_label: "Enable memory", checked: mode.enabled(), disabled: !current || value.pending || value.composing || file_unsaved(),
                        onchange: move |event: FormEvent| draft.with_mut(|d| if let Some(d) = d {
                            d.value.mode = if event.checked() { if d.base.settings.mode.enabled() { d.base.settings.mode } else { MemoryMode::Direct } } else { MemoryMode::Off };
                            d.edited();
                        })
                    }
                }
                label { class: "settings-media-row", span { "Tokens per lookup" }
                    Input { class: "settings-memory-budget", aria_label: "Tokens per lookup", r#type: "number", min: "{low}", max: "{high}", value: value.budget.clone(), disabled: !current || value.pending,
                        oninput: move |e: FormEvent| draft.with_mut(|d| if let Some(d) = d { d.budget = e.value(); d.edited(); }) }
                }
                if shown != MemoryMode::File {
                    Button { class: "settings-row-button", disabled: !shown.uses_records(), onclick: move |_| browsing.set(true),
                        span { class: "settings-row-icon", crate::features::settings_controls::SettingsMenuIcon { name: "data" } }
                        span { class: "settings-row-copy", strong { "Saved memories" }
                            small { if !shown.uses_records() { "Turn on memory to browse" } else if let Some(page) = records().page { "{page.records.len()} here" if page.more { " · More available" } } else { "Not loaded" } }
                        }
                        span { class: "settings-row-chevron", "›" }
                    }
                }
            }
            crate::features::settings_controls::SettingsModal {
                title: "Memory", open: editing_options(), compact,
                on_close: move |_| editing_options.set(false),
                footer: rsx! { Button { class: "settings-release-action settings-primary", onclick: move |_| editing_options.set(false), "Done" } },
            Div { class: "grid gap-3",
                oncompositionstart: move |_| draft.with_mut(|d| if let Some(d) = d { d.composing = true; d.edited(); }),
                oncompositionend: move |_| draft.with_mut(|d| if let Some(d) = d { d.composing = false; d.edited(); }),
                Div { class: "grid gap-1",
                    label { class: "grid gap-1 text-sm", "Mode"
                        Select { class: "kanto-field", value: mode.as_str(),
                            onchange: move |e: FormEvent| {
                                if let Some(next) = MODES.into_iter().find(|m| m.as_str() == e.value()) {
                                    draft.with_mut(|d| if let Some(d) = d { d.value.mode = next; d.edited(); });
                                }
                            },
                            for option_mode in MODES { option { key: "{option_mode.as_str()}", value: option_mode.as_str(), "{mode_label(option_mode)}" } }
                        }
                    }
                    p { class: "text-xs text-kanto-muted", "{mode_help(mode)}" }
                }
                if mode == MemoryMode::Agent { agent_model::AgentModelPicker { app, draft, active: current } }
                if value.budget_shown() {
                    label { class: "grid gap-1 text-sm", "Memory budget (tokens)",
                        Input { class: "kanto-field", r#type: "number", min: "{low}", max: "{high}", value: value.budget.clone(),
                            oninput: move |e: FormEvent| draft.with_mut(|d| if let Some(d) = d { d.budget = e.value(); d.edited(); }) }
                    }
                    if !value.numbers_valid() { p { role: "status", class: "text-xs text-kanto-muted", "Enter a budget between {low} and {high} tokens to save." } }
                }
                if mode.uses_records() {
                    label { class: "grid gap-1 text-sm", "Embeddings",
                        Select { class: "kanto-field", value: value.value.embedding_descriptor.clone().unwrap_or_default(),
                            onchange: move |e: FormEvent| draft.with_mut(|d| if let Some(d) = d { d.value.embedding_descriptor = (!e.value().is_empty()).then(|| e.value()); d.value.provider_embedding=None; d.edited(); }),
                            option { value: "", "Off · text search" }
                            if missing_choice { option { value: value.value.embedding_descriptor.clone().unwrap_or_default(), disabled: true, "Saved model · not in the list" } }
                            for descriptor in descriptors() { option { key: "{descriptor.id}", value: descriptor.id,
                                "{descriptor.label} · {descriptor.dimensions} dimensions · {descriptor.source}" } }
                        }
                    }
                    if let Some(binding) = provider_choice {
                        p { class: "text-xs text-kanto-muted", "Your memories are sent to this OpenAI account to build search. This may cost money." }
                        label { class: "flex items-center gap-2 text-sm",
                            Input { r#type: "checkbox", checked: value.value.provider_embedding.as_ref()==Some(&binding),
                                onchange: move |event: FormEvent| draft.with_mut(|d| if let Some(d)=d {
                                    if event.checked() {d.value.provider_embedding=Some(binding.clone());}
                                    else {d.value.provider_embedding=None;d.value.embedding_descriptor=None;}
                                    d.edited();
                                }) }
                            "I allow this account and model to process my memory text and queries."
                        }
                        p { class: "text-xs text-kanto-muted", "Memories over 8 KB use text search only. Choose Off and save to stop sending them." }
                    } else if remote_selected {
                        p { class: "text-xs text-kanto-muted", "The saved model isn't available. Choose a model and allow it again, or choose Off." }
                    } else if !remote_selected {
                        p { class: "text-xs text-kanto-muted", "Local search runs on this machine. Set up the model to download it." }
                    }
                    Div { class: "settings-release-actions",
                        Button { class: "settings-release-action",
                            disabled: remote_selected || !current || value.pending || value.composing || initialization_intent().is_some() || value.value.embedding_descriptor.is_none() || value.value.embedding_descriptor != value.base.settings.embedding_descriptor,
                            onclick: move |_| initialize_embedding(draft, initialization_intent, initialization, initialization_generation, error, model_owner.clone()),
                            "Prepare saved embedding model" }
                        if initialization_intent().is_some() {
                            Button { class: "settings-release-action", disabled: !current,
                                onclick: move |_| check_embedding(initialization_intent, initialization, initialization_generation, error), "Check setup status" }
                        }
                    }
                    if let Some(intent) = initialization_intent() {
                        if let Some(state) = initialization() {
                            p { role: "status", class: "text-xs text-kanto-muted", "Embedding model setup: {setup_state_label(state.state)}" }
                            if state.state == EmbeddingInitializationState::Failed {
                                Div { class: "settings-release-actions",
                                    Button { class: "settings-release-action", disabled: !intent.owner.current(),
                                        onclick: move |_| {
                                            if initialization.peek().as_ref().is_some_and(|s| intent.accepts(s) && s.state == EmbeddingInitializationState::Failed) && intent.owner.current() {
                                                initialization_generation += 1;
                                                initialization_intent.set(None);
                                                initialization.set(None);
                                            }
                                        }, "Try setting up the embedding model again" }
                                }
                            }
                        } else {
                            p { role: "status", class: "text-xs text-kanto-muted", "Search model setup hasn't finished." }
                        }
                    }
                }
                if leaves_file { p { role: "status", class: "text-xs text-kanto-muted", "Save or reload the memory file before changing the mode." } }
                Div { class: "settings-release-actions",
                    Button { class: "settings-release-action", disabled: value.pending || value.composing || !value.dirty(),
                        onclick: move |_| draft.with_mut(|d| if let Some(d) = d {
                            if !d.pending && !d.composing {
                                d.value = d.base.settings.clone();
                                d.budget = d.base.settings.context_budget_tokens.to_string();
                                d.agent_model_label = None;
                                d.edited();
                            }
                        }), "Discard changes" }
                    Button { class: "settings-release-action", disabled: !current || value.request().is_none() || leaves_file,
                        onclick: move |_| save_settings(draft, error, save_owner.clone()),
                        "Save memory settings" }
                    Button { class: "settings-release-action", disabled: !current || value.composing,
                        onclick: move |_| review_settings(draft, reviewed, review_generation, error, review_owner.clone()), "Review saved version" }
                }
                if let (Some(review), Some(text)) = (reviewed(), review_text) {
                    p { class: "text-xs text-kanto-muted", "Saved version: {text}. Your edits are unchanged." }
                    Div { class: "settings-release-actions",
                        Button { class: "settings-release-action", disabled: value.pending || !review.current(&value, review_generation()) || review.saved.revision < value.base.revision,
                            onclick: move |_| draft.with_mut(|d| if let Some(d) = d {
                                if !d.pending && review.current(d, review_generation()) && review.saved.revision >= d.base.revision {
                                    d.base = review.saved.clone();
                                    d.edited();
                                    reviewed.set(None);
                                }
                            }), "Keep my edits on this version" }
                    }
                }
            }
            }
            if value.dirty() || value.pending {
                Div { class: "settings-savebar",
                    Button { class: "settings-release-action", disabled: value.pending || value.composing, onclick: move |_| draft.with_mut(|d| if let Some(d) = d {
                        d.value = d.base.settings.clone(); d.budget = d.base.settings.context_budget_tokens.to_string(); d.agent_model_label = None; d.edited();
                    }), "Discard changes" }
                    Button { class: "settings-release-action settings-primary", disabled: !current || value.request().is_none() || leaves_file,
                        onclick: { let owner = runtime.clone(); move |_| save_settings(draft, error, owner.clone()) }, "Save" }
                }
            }
        }
        if shown == MemoryMode::File { file::MemoryFileSection { editor: retained, compact } }
        if shown != MemoryMode::File {
            crate::features::settings_controls::SettingsModal {
                title: "Saved memories", subtitle: "Past chats are never changed", open: browsing(), large: true, compact,
                on_close: move |_| browsing.set(false),
                records::MemoryListSection { editor: retained, chat_id, compact }
            }
        }
    }
}

fn setup_state_label(state: EmbeddingInitializationState) -> &'static str {
    match state {
        EmbeddingInitializationState::Accepted => "started",
        EmbeddingInitializationState::Running => "in progress",
        EmbeddingInitializationState::Completed => "finished",
        EmbeddingInitializationState::Failed => "failed",
        EmbeddingInitializationState::Unknown => "unknown",
    }
}
/// The saved settings in one plain line, for comparing with unsaved edits.
fn saved_summary(settings: &MemorySettings, descriptors: &[EmbeddingDescriptor]) -> String {
    let mut parts = vec![mode_label(settings.mode).to_owned()];
    if settings.mode == MemoryMode::Agent {
        parts.push(format!("agent model: {}", agent_model_name(settings, None)));
    }
    if settings.mode.enabled() {
        parts.push(format!(
            "memory budget {} tokens",
            settings.context_budget_tokens
        ));
    }
    if settings.mode.uses_records() {
        parts.push(match &settings.embedding_descriptor {
            None => "embeddings off".into(),
            Some(id) => format!(
                "embeddings: {}",
                descriptors
                    .iter()
                    .find(|d| &d.id == id)
                    .map_or("saved model", |d| d.label.as_str())
            ),
        });
    }
    parts.join(" · ")
}

fn embedding_current(
    intent: Signal<Option<EmbeddingIntent>>,
    original: &EmbeddingIntent,
    generation: Signal<u64>,
    expected: u64,
) -> bool {
    generation() == expected
        && intent.try_peek().is_ok_and(|value| {
            value.as_ref().is_some_and(|i| {
                i.operation == original.operation
                    && i.revision == original.revision
                    && i.descriptor == original.descriptor
            })
        })
}
fn initialize_embedding(
    draft: Signal<Option<SettingsDraft>>,
    mut initialization_intent: Signal<Option<EmbeddingIntent>>,
    mut initialization: Signal<Option<kanto_contracts::memory::EmbeddingInitialization>>,
    mut generation: Signal<u64>,
    mut error: Signal<Option<String>>,
    owner: RequestOwner,
) {
    if !owner.current() || initialization_intent.peek().is_some() {
        return;
    }
    let Some(d) = draft.peek().clone().filter(|d| {
        !d.pending
            && !d.composing
            && d.value.embedding_descriptor == d.base.settings.embedding_descriptor
    }) else {
        return;
    };
    let Some(descriptor) = d.base.settings.embedding_descriptor.clone() else {
        return;
    };
    let intent = EmbeddingIntent {
        owner,
        operation: memory_mutation_id("embedding", &descriptor),
        revision: d.base.revision,
        descriptor,
        edit: d.edit,
    };
    initialization_intent.set(Some(intent.clone()));
    generation += 1;
    let expected = generation();
    intent.owner.clone().spawn(async move {
        let fence = || {
            embedding_current(initialization_intent, &intent, generation, expected)
                && draft.peek().as_ref().is_some_and(|d| {
                    d.edit == intent.edit
                        && !d.composing
                        && d.base.revision == intent.revision
                        && d.base.settings.embedding_descriptor.as_ref() == Some(&intent.descriptor)
                })
        };
        let response = requests::initialize(
            &intent.owner,
            fence,
            intent.operation.clone(),
            intent.revision,
            intent.descriptor.clone(),
        )
        .await;
        if !embedding_current(initialization_intent, &intent, generation, expected) {
            return;
        }
        match response {
            requests::Attempt::NotDispatched(_) => {
                initialization_intent.set(None);
                error.set(Some(
                    "The embedding model could not be set up. Nothing was downloaded.".into(),
                ));
            }
            requests::Attempt::Received(Err(ClientError::Conflict)) => {
                initialization_intent.set(None);
                initialization.set(None);
                error.set(Some("Setup was refused because the saved embedding settings changed. Review saved version before trying again.".into()));
            }
            requests::Attempt::Received(Ok(value))
                if intent.owner.current() && fence() && intent.accepts(&value) =>
            {
                initialization.set(Some(value));
                error.set(None);
            }
            _ => error.set(Some(
                "Couldn't tell if setup started. Use Check setup status.".into(),
            )),
        }
    });
}
fn check_embedding(
    mut intent: Signal<Option<EmbeddingIntent>>,
    mut state: Signal<Option<kanto_contracts::memory::EmbeddingInitialization>>,
    mut generation: Signal<u64>,
    mut error: Signal<Option<String>>,
) {
    let Some(original) = intent.peek().clone() else {
        return;
    };
    generation += 1;
    let expected = generation();
    original.owner.clone().spawn(async move {
        let result = requests::embedding_status(
            &original.owner,
            || embedding_current(intent, &original, generation, expected),
            original.operation.clone(),
        )
        .await;
        if !original.owner.current() || !embedding_current(intent, &original, generation, expected)
        {
            return;
        }
        match result {
            Ok(value) if original.accepts(&value) => {
                state.set(Some(value));
                error.set(None);
            }
            _ => error.set(Some("Couldn't confirm the search model setup.".into())),
        }
    });
}
fn save_settings(
    mut draft: Signal<Option<SettingsDraft>>,
    mut error: Signal<Option<String>>,
    owner: RequestOwner,
) {
    let Some(current) = draft.peek().clone() else {
        return;
    };
    if !owner.current() {
        return;
    }
    let Some(request) = current.request() else {
        return;
    };
    let Ok(operation_id) = original::operation_id() else {
        error.set(Some("Could not start the save. Nothing was sent.".into()));
        return;
    };
    let Ok(original) = original::capture(MemoryOperationIntent::Settings(SaveMemorySettings {
        operation_id,
        value: request.clone(),
    })) else {
        return;
    };
    let flight = SettingsFlight {
        id: Default::default(),
        owner,
        request,
        edit: current.edit,
    };
    draft.with_mut(|d| {
        if let Some(d) = d {
            d.pending = true;
            d.flight = Some(flight.clone());
            d.original = Some(original.clone());
            d.receipt = None;
            d.checking = false;
        }
    });
    flight.owner.clone().spawn(async move {
        let response = requests::submit(
            &flight.owner,
            || {
                draft
                    .try_peek()
                    .is_ok_and(|d| d.as_ref().is_some_and(|d| d.current(&flight)))
            },
            original.submitted.clone(),
        )
        .await;
        if !draft.peek().as_ref().is_some_and(|d| d.owns(&flight)) {
            return;
        }
        match response {
            requests::Attempt::NotDispatched(_) => {
                draft.with_mut(|d| {
                    if let Some(d) = d {
                        if d.owns(&flight) {
                            d.pending = false;
                            d.flight = None;
                        }
                    }
                });
                error.set(Some("The save was not sent. Your edits were kept.".into()));
            }
            requests::Attempt::Received(Ok(status))
                if original::settle_settings(draft, &flight, &original, status.clone()) =>
            {
                error.set(
                    if matches!(status.outcome, MemoryOperationOutcome::Refused(_)) {
                        Some(
                            "The save was refused. Review the saved version; your edits were kept."
                                .into(),
                        )
                    } else {
                        None
                    },
                );
            }
            _ => error.set(Some(
                "Couldn't tell if it saved. Use Check or retry save.".into(),
            )),
        }
    });
}
fn review_settings(
    draft: Signal<Option<SettingsDraft>>,
    mut reviewed: Signal<Option<SettingsReview>>,
    mut generation: Signal<u64>,
    mut error: Signal<Option<String>>,
    owner: RequestOwner,
) {
    let Some(d) = draft.peek().clone() else {
        return;
    };
    if d.composing || !owner.current() {
        return;
    }
    generation += 1;
    let expected = generation();
    let edit = d.edit;
    let revision = d.base.revision;
    let operation = d.flight.as_ref().map(|f| f.id.clone());
    owner.clone().spawn(async move {
        let fence = || {
            generation() == expected
                && draft.peek().as_ref().is_some_and(|d| {
                    d.edit == edit
                        && !d.composing
                        && d.base.revision == revision
                        && d.flight.as_ref().map(|f| f.id.clone()) == operation
                })
        };
        let result = requests::settings(&owner, fence).await;
        if !owner.current() || !fence() {
            return;
        }
        match result {
            Ok(saved) if saved.revision >= revision => reviewed.set(Some(SettingsReview {
                saved,
                owner,
                edit,
                revision,
                operation,
                generation: expected,
            })),
            _ => error.set(Some(
                "Couldn't load memory settings. Your edits were kept.".into(),
            )),
        }
    });
}
pub(crate) fn memory_mutation_id(operation: &str, id: &str) -> String {
    format!(
        "ui:{operation}:{id}:{}",
        crate::platform::clock::now_nanos()
    )
}

#[cfg(all(
    test,
    target_os = "linux",
    not(target_arch = "wasm32"),
    any(
        feature = "server",
        not(any(
            feature = "desktop-client",
            feature = "webview",
            feature = "device-store"
        ))
    )
))]
mod original_tests;
#[cfg(all(
    test,
    target_os = "linux",
    not(target_arch = "wasm32"),
    any(
        feature = "server",
        not(any(
            feature = "desktop-client",
            feature = "webview",
            feature = "device-store"
        ))
    )
))]
mod paired_tests;
#[cfg(test)]
mod tests;

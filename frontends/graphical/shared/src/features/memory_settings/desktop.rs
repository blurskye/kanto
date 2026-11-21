//! Wide Memory section: one card of rows that save as they change, then the
//! memory file or the saved memories.
use super::*;
use crate::components::shared::dropdown::{Dropdown, DropdownOption};
use crate::features::settings::kit::{SkCard, SkRow, SkSection, SkSeg, SkSwitch};
use crate::features::settings_controls::SettingsModal;

/// Memory sizes as the mock names them, in tokens per lookup.
const SIZES: [(&str, u32); 3] = [("Small", 1024), ("Medium", 2048), ("Large", 4096)];

fn size_index(tokens: u32) -> usize {
    match tokens {
        ..1536 => 0,
        ..3072 => 1,
        _ => 2,
    }
}

pub(super) struct Page {
    pub app: Signal<AppState>,
    pub editor: MemoryEditor,
    pub runtime: RequestOwner,
    pub chat_id: i64,
    pub browsing: Signal<bool>,
    pub file_unsaved: Memo<bool>,
}

pub(super) fn section(page: Page) -> Element {
    let Page {
        app,
        editor,
        runtime,
        chat_id,
        mut browsing,
        file_unsaved,
    } = page;
    let MemoryEditor {
        mut draft,
        records,
        descriptors,
        mut initialization_intent,
        mut initialization,
        mut initialization_generation,
        mut error,
        mut retry,
        ..
    } = editor;
    let Some(value) = draft() else {
        return rsx! {
            SkSection { title: "Memory" }
        };
    };
    let current = runtime.current();
    let locked = !current || value.pending || value.composing;
    let shown = value.base.settings.mode;
    let mode = value.value.mode;
    let enabled = mode.enabled();
    let descriptor = value.value.embedding_descriptor.clone();
    let listed = descriptors();
    let provider = listed
        .iter()
        .find(|d| Some(&d.id) == descriptor.as_ref())
        .and_then(|d| d.provider.clone());
    let remote = descriptor
        .as_deref()
        .is_some_and(|id| id.starts_with("provider-"));
    let mut search_options = vec![DropdownOption {
        value: String::new(),
        label: "Off · text search".into(),
    }];
    if let Some(id) = descriptor
        .as_ref()
        .filter(|id| !listed.iter().any(|d| &d.id == *id))
    {
        search_options.push(DropdownOption {
            value: id.clone(),
            label: "Saved model · not in the list".into(),
        });
    }
    search_options.extend(listed.iter().map(|d| DropdownOption {
        value: d.id.clone(),
        label: format!("{} · {}", d.label, d.source),
    }));
    let mode_options = MODES
        .into_iter()
        .filter(|m| m.enabled())
        .map(|m| DropdownOption {
            value: m.as_str().into(),
            label: mode_label(m).into(),
        })
        .collect::<Vec<_>>();
    let budget = budget_tokens(&value.budget);
    // Local search models are downloaded once the choice is saved.
    let setup = (mode.uses_records()
        && !remote
        && descriptor.is_some()
        && descriptor == value.base.settings.embedding_descriptor)
        .then(|| initialization().map(|s| s.state))
        .filter(|state| *state != Some(EmbeddingInitializationState::Completed));
    let saved_count = records().page.map(|page| page.records.len());
    let setup_owner = runtime.clone();
    rsx! {
        SkSection { title: "Memory",
            if let Some(message) = error() {
                div { class: "sk-context-alert",
                    p { role: "alert", class: "sk-alert", "{message}" }
                    Button { r#type: "button", class: "sk-btn", onclick: move |_| { error.set(None); retry += 1; }, "Reload" }
                }
            }
            if value.pending {
                div { class: "sk-context-alert",
                    p { role: "status", class: "sk-alert", "The last memory change may not have saved." }
                    Button { r#type: "button", class: "sk-btn", disabled: value.checking, onclick: move |_| original::check_settings(draft, error), "Check" }
                }
            }
            SkCard {
                SkRow { title: "Memory",
                    end: rsx! { SkSwitch { label: "Enable memory", value: enabled, disabled: locked || file_unsaved(),
                        on_change: move |on: bool| draft.with_mut(|d| if let Some(d) = d {
                            d.value.mode = if !on { MemoryMode::Off } else if d.base.settings.mode.enabled() { d.base.settings.mode } else { MemoryMode::Direct };
                            d.edited();
                        }) } },
                }
                if enabled {
                    SkRow { title: "Mode", meta: mode_help(mode),
                        end: rsx! { div { class: "sk-control", inert: (locked || file_unsaved()).then_some(""),
                            Dropdown { value: mode.as_str().to_owned(), options: mode_options, aria_label: "Mode".to_owned(),
                                on_change: move |chosen: String| if let Some(next) = MODES.into_iter().find(|m| m.as_str() == chosen) {
                                    draft.with_mut(|d| if let Some(d) = d { d.value.mode = next; d.edited(); });
                                } }
                        } },
                    }
                    if mode == MemoryMode::Agent {
                        agent_model::AgentModelPicker { app, draft, active: current, row: true }
                    }
                    if value.budget_shown() {
                        SkRow { title: "Memory size", meta: budget.map(|t| format!("{t} tokens per lookup")).unwrap_or_default(),
                            end: rsx! { SkSeg { label: "Memory size", labels: SIZES.iter().map(|(label, _)| *label).collect(),
                                selected: budget.map(size_index), disabled: locked,
                                on_change: move |index: usize| draft.with_mut(|d| if let Some(d) = d { d.budget = SIZES[index].1.to_string(); d.edited(); }) } },
                        }
                    }
                    if mode.uses_records() {
                        SkRow { title: "Embeddings", meta: if descriptor.is_none() { "Search by words only" } else if remote { "Runs on the provider" } else { "Runs on this machine" },
                            end: rsx! { div { class: "sk-control", inert: locked.then_some(""),
                                Dropdown { value: descriptor.clone().unwrap_or_default(), options: search_options, aria_label: "Embeddings".to_owned(),
                                    on_change: move |chosen: String| draft.with_mut(|d| if let Some(d) = d {
                                        d.value.embedding_descriptor = (!chosen.is_empty()).then_some(chosen);
                                        d.value.provider_embedding = None;
                                        d.edited();
                                    }) }
                            } },
                        }
                        if let Some(binding) = provider {
                            SkRow { title: "Send memories to this account", meta: "Memories and searches go to the provider. This may cost money.",
                                end: rsx! { SkSwitch { label: "Send memories to this account", value: value.value.provider_embedding.as_ref() == Some(&binding), disabled: locked,
                                    on_change: move |on: bool| draft.with_mut(|d| if let Some(d) = d {
                                        if on { d.value.provider_embedding = Some(binding.clone()); } else { d.value.provider_embedding = None; d.value.embedding_descriptor = None; }
                                        d.edited();
                                    }) } },
                            }
                        }
                        if let Some(state) = setup {
                            SkRow { title: "Search model", meta: state.map_or("", setup_state_label_short),
                                end: rsx! {
                                    if initialization_intent().is_none() {
                                        Button { r#type: "button", class: "sk-btn", disabled: locked,
                                            onclick: move |_| initialize_embedding(draft, initialization_intent, initialization, initialization_generation, error, setup_owner.clone()),
                                            "Set up" }
                                    } else if state == Some(EmbeddingInitializationState::Failed) {
                                        Button { r#type: "button", class: "sk-btn", disabled: !current,
                                            onclick: move |_| { initialization_generation += 1; initialization_intent.set(None); initialization.set(None); },
                                            "Try again" }
                                    } else {
                                        Button { r#type: "button", class: "sk-btn", disabled: !current,
                                            onclick: move |_| check_embedding(initialization_intent, initialization, initialization_generation, error),
                                            "Check" }
                                    }
                                },
                            }
                        }
                    }
                }
                if shown != MemoryMode::File {
                    SkRow { title: "Saved memories",
                        meta: match saved_count { Some(0) | None => "None".to_owned(), Some(n) => n.to_string() },
                        onclick: shown.uses_records().then(|| EventHandler::new(move |()| browsing.set(true))),
                    }
                }
            }
            if enabled && value.budget_shown() && budget.is_none() {
                p { role: "status", class: "sk-alert", "Pick a memory size to save." }
            }
        }
        if shown == MemoryMode::File { file::MemoryFileSection { editor } }
        if shown != MemoryMode::File {
            SettingsModal { title: "Saved memories", open: browsing(), large: true,
                on_close: move |_| browsing.set(false),
                records::MemoryListSection { editor, chat_id }
            }
        }
    }
}

fn setup_state_label_short(state: EmbeddingInitializationState) -> &'static str {
    match state {
        EmbeddingInitializationState::Accepted | EmbeddingInitializationState::Running => {
            "Setting up"
        }
        EmbeddingInitializationState::Failed => "Setup failed",
        EmbeddingInitializationState::Completed | EmbeddingInitializationState::Unknown => {
            "Setup status unknown"
        }
    }
}

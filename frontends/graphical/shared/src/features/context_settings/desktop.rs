//! Wide Context & memory page: instructions, compaction and limits as rows,
//! then the memory section. Each change saves on its own.
use super::*;
use crate::features::settings::kit::{SkCard, SkPage, SkRow, SkSection, SkSwitch};
use crate::features::settings_controls::SettingsModal;
use kanto_contracts::extension_settings::{ExtensionKind, ExtensionView};

pub(super) struct Page {
    pub app: Signal<AppState>,
    pub chat_id: i64,
    pub draft: Signal<Option<Draft>>,
    pub error: Signal<Option<String>>,
    pub retry: Signal<u64>,
    pub source: super::super::settings_services::RequestOwner,
    pub bundles: Signal<Vec<ExtensionView>>,
    pub bundles_after: Signal<Option<String>>,
    pub bundles_loaded: Signal<bool>,
    pub bundles_generation: Signal<u64>,
    pub instructions: Signal<Option<String>>,
}

pub(super) fn page(page: Page) -> Element {
    let Page {
        app,
        chat_id,
        mut draft,
        mut error,
        mut retry,
        source,
        bundles,
        bundles_after,
        bundles_loaded,
        mut bundles_generation,
        mut instructions,
    } = page;
    let style = rsx! { style { dangerous_inner_html: include_str!("../../../assets/settings-ai-context-media.css") } };
    let Some(value) = draft() else {
        return rsx! {
            {style}
            SkPage { label: "Context and memory" }
        };
    };
    let allowed = source.current();
    let locked = value.pending || value.composing || !allowed;
    let common = value.common.trim().to_owned();
    let first_line = common.lines().next().unwrap_or("None").to_owned();
    let native = value.base.preferences.compaction == CompactionMode::Native;
    let budget = value.chat_budget.clone();
    let reload = move |_| {
        error.set(None);
        draft.set(None);
        bundles_generation += 1;
        retry += 1;
    };
    let switch_source = source.clone();
    let more_source = source.clone();
    let listed = bundles();
    let missing = value
        .instruction_bundles
        .iter()
        .filter(|r| {
            bundles_loaded()
                && bundles_after().is_none()
                && !listed.iter().any(|b| &b.reference.id == &r.id)
        })
        .cloned()
        .collect::<Vec<_>>();
    rsx! {
        {style}
        SkPage { label: "Context and memory",
            if let Some(message) = error() {
                div { class: "sk-context-alert",
                    p { role: "alert", class: "sk-alert", "{message}" }
                    Button { r#type: "button", class: "sk-btn", disabled: value.composing, onclick: reload, "Reload" }
                }
            } else if !allowed {
                div { class: "sk-context-alert",
                    p { role: "alert", class: "sk-alert", "These settings are out of date." }
                    Button { r#type: "button", class: "sk-btn", onclick: reload, "Reload" }
                }
            }
            section { aria_label: "Instructions",
                SkCard {
                    SkRow { title: "Instructions for every agent", meta: first_line,
                        onclick: (!locked).then(|| EventHandler::new(move |()| instructions.set(Some(draft.peek().as_ref().map(|d| d.common.clone()).unwrap_or_default())))),
                    }
                    for (id, selected, bundle) in listed.into_iter().filter(|b| b.kind == ExtensionKind::Instructions)
                        .map(|b| (b.reference.id.clone(), value.instruction_bundles.contains(&b.reference), b))
                    {
                        BundleRow { key: "{id}", draft, locked, selected, bundle }
                    }
                    for (id, reference) in missing.into_iter().map(|r| (r.id.clone(), r)) {
                        SkRow { key: "{id}", title: id.clone(), meta: "Not installed",
                            end: rsx! { SkSwitch { label: format!("Use {id}"), value: true, disabled: locked,
                                on_change: move |_| draft.with_mut(|d| if let Some(d) = d { d.select_instructions(reference.clone(), false); }) } },
                        }
                    }
                }
                if bundles_after().is_some() {
                    Button { r#type: "button", class: "sk-btn ghost", disabled: !allowed,
                        onclick: move |_| load_more(more_source.clone(), bundles, bundles_after, bundles_generation),
                        "More installed instructions" }
                }
            }
            SkSection { title: "Compaction",
                SkCard {
                    SkRow { title: "Make room at", meta: "Summarize earlier messages when the chat fills to this point.",
                        end: rsx! { span { class: "sk-suffix sk-control-narrow",
                            Input { class: "sk-input", r#type: "number", min: "50", max: "95", aria_label: "Make room at", value: value.compaction_percent.clone(), disabled: locked,
                                onchange: move |e: FormEvent| draft.with_mut(|d| if let Some(d) = d { d.compaction_percent = e.value(); d.edited(); }) }
                            small { "%" }
                        } },
                    }
                    SkRow { title: "Let the model provider summarize", meta: "Use the provider's own summary when available.",
                        end: rsx! { SkSwitch { label: "Let the model provider summarize", value: native, disabled: locked,
                            on_change: move |_| save(app, draft, error, switch_source.clone(), Some(!native)) } },
                    }
                }
            }
            SkSection { title: "Limits",
                SkCard {
                    SkRow { title: "Max turns per goal", meta: "Stop after this many turns if the goal is still open.",
                        end: rsx! { Input { class: "sk-input sk-control-narrow", r#type: "number", min: "1", max: "10000", aria_label: "Max turns per goal", value: value.goal_turns.clone(), disabled: locked,
                            onchange: move |e: FormEvent| draft.with_mut(|d| if let Some(d) = d { d.goal_turns = e.value(); d.edited(); }) } },
                    }
                    SkRow { title: "Set per-chat limits", meta: "Limit model attempts, tool calls, or time.",
                        end: rsx! { SkSwitch { label: "Set per-chat limits", value: budget.selected, disabled: locked,
                            on_change: move |on| draft.with_mut(|d| if let Some(d) = d { d.chat_budget.selected = on; d.edited(); }) } },
                    }
                    if budget.selected {
                        LimitRow { title: "Model attempts", meta: "", unit: "", value: budget.model_attempts.clone(), disabled: locked,
                            on_change: move |v| draft.with_mut(|d| if let Some(d) = d { d.chat_budget.model_attempts = v; d.edited(); }) }
                        LimitRow { title: "Tool calls", meta: "Hooks count too. 0 means none.", unit: "", value: budget.tool_calls.clone(), disabled: locked,
                            on_change: move |v| draft.with_mut(|d| if let Some(d) = d { d.chat_budget.tool_calls = v; d.edited(); }) }
                        LimitRow { title: "Time limit", meta: "", unit: "seconds", value: budget.elapsed_seconds.clone(), disabled: locked,
                            on_change: move |v| draft.with_mut(|d| if let Some(d) = d { d.chat_budget.elapsed_seconds = v; d.edited(); }) }
                    }
                }
                if !value.context_numbers_valid() || (budget.selected && budget.policy().is_err()) {
                    p { role: "status", class: "sk-alert", "Not saved: compact at 50–95%, goal turns 1–10000, limits are whole numbers." }
                }
            }
            crate::features::memory_settings::MemorySettingsPanel { chat_id, compact: false }
        }
        SettingsModal { title: "Instructions for every agent", large: true, open: instructions().is_some(),
            on_close: move |_| instructions.set(None),
            footer: rsx! {
                Button { r#type: "button", class: "sk-btn", onclick: move |_| instructions.set(None), "Cancel" }
                Button { r#type: "button", class: "sk-btn primary", disabled: locked, onclick: move |_| {
                    if let Some(text) = instructions() {
                        draft.with_mut(|d| if let Some(d) = d { if d.common != text { d.common = text; d.edited(); } });
                    }
                    instructions.set(None);
                }, "Save" }
            },
            Textarea { class: "sk-input", aria_label: "Common instructions", rows: "12", value: instructions().unwrap_or_default(),
                oninput: move |e: FormEvent| instructions.set(Some(e.value())) }
        }
    }
}

/// One installed instructions bundle; a bundle that is off links to Extensions.
#[component]
fn BundleRow(
    bundle: ExtensionView,
    selected: bool,
    locked: bool,
    mut draft: Signal<Option<Draft>>,
) -> Element {
    let router = use_hook(|| try_consume_context::<dioxus_router::RouterContext>());
    let navigator = router.map(|_| use_navigator());
    let ready = bundle.enabled && bundle.instructions_granted;
    let reference = bundle.reference.clone();
    rsx! {
        SkRow { title: bundle.name.clone(), meta: format!("Version {}", bundle.version),
            end: rsx! {
                if !ready {
                    if let Some(navigator) = navigator {
                        Button { r#type: "button", class: "sk-btn", onclick: move |_| {
                            navigator.push(crate::routes::AppRoute::SettingsSection { section: "extensions".into() });
                        }, "Turn on first" }
                    }
                }
                SkSwitch { label: format!("Use {}", bundle.name), value: selected, disabled: locked || (!ready && !selected),
                    on_change: move |on| draft.with_mut(|d| if let Some(d) = d { d.select_instructions(reference.clone(), on); }) }
            },
        }
    }
}

/// A whole-number limit, written when the field is left.
#[component]
fn LimitRow(
    title: &'static str,
    meta: &'static str,
    unit: &'static str,
    value: String,
    disabled: bool,
    on_change: EventHandler<String>,
) -> Element {
    let input = rsx! {
        Input { class: "sk-input", r#type: "text", inputmode: "numeric", aria_label: title, value, disabled,
            onchange: move |e: FormEvent| on_change.call(e.value()) }
    };
    rsx! {
        SkRow { title: title.to_owned(), meta: meta.to_owned(),
            end: rsx! {
                if unit.is_empty() {
                    span { class: "sk-control-narrow", {input} }
                } else {
                    span { class: "sk-suffix sk-control-narrow", {input} small { "{unit}" } }
                }
            },
        }
    }
}

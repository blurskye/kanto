//! Retained machine-context editor. Settings composes; this owner performs CAS.
mod budget;
mod desktop;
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
mod state;
use crate::{
    features::{
        run_view,
        settings_services::{retry_read, RequestOwner},
    },
    models::AppState,
    primitives::controls::{Button, Div, Input, Section, Textarea},
};
use dioxus::prelude::*;
use kanto_client::{
    configuration::ConfigurationConnection, connection::ClientError,
    extension_settings::ExtensionSettingsConnection,
};
use kanto_contracts::configuration::{CompactionMode, Configuration, TailFile};
use state::{Draft, Reviewed};

#[component]
pub(crate) fn ContextSettingsPanel(
    mut app: Signal<AppState>,
    chat_id: i64,
    #[props(default)] compact: bool,
) -> Element {
    let mut editing_common = use_signal(|| false);
    let mut draft = use_signal(|| None::<Draft>);
    let mut error = use_signal(|| None::<String>);
    let mut retry = use_signal(|| 0u64);
    let mut reviewed = use_signal(|| None::<Reviewed>);
    let mut review_generation = use_signal(|| 0u64);
    let mut bundles =
        use_signal(|| Vec::<kanto_contracts::extension_settings::ExtensionView>::new());
    let mut bundles_after = use_signal(|| None::<String>);
    let mut bundles_loaded = use_signal(|| false);
    let mut bundles_generation = use_signal(|| 0u64);
    let source =
        use_hook(move || super::settings_services::RequestOwner::runtime(run_view::capture(app)));
    let load_source = source.clone();
    use_effect(move || {
        let generation = retry();
        if draft.peek().is_some() {
            return;
        }
        let source = load_source.clone();
        spawn(async move {
            let current = || source.current() && retry() == generation && draft.peek().is_none();
            let result = retry_read(current, || async {
                source.revalidate().await?;
                if !current() {
                    return Err(ClientError::StaleContext);
                }
                let result = source.endpoint()?.load_configuration().await;
                source.revalidate().await?;
                result
            })
            .await;
            if current() {
                if let Ok(value) = result {
                    draft.set(Some(Draft::new(value)));
                }
            }
        });
        let source = load_source.clone();
        let page_generation = *bundles_generation.peek();
        spawn(async move {
            let current = || retry() == generation && bundles_generation() == page_generation;
            if let Ok(page) = read_instructions(&source, current, None).await {
                bundles.set(page.items);
                bundles_after.set(page.next_after);
                bundles_loaded.set(true);
            }
        });
    });
    let instructions = use_signal(|| None::<String>);
    // Desktop saves each finished change once; a refused save waits for the
    // next change or a reload instead of retrying in a loop.
    let mut tried = use_signal(|| None::<u64>);
    let auto_source = source.clone();
    use_effect(move || {
        if compact {
            return;
        }
        let Some(edit) = draft
            .read()
            .as_ref()
            .map(|d| d.request().is_some().then_some(d.edit))
        else {
            tried.set(None);
            return;
        };
        if let Some(edit) = edit.filter(|edit| *tried.peek() != Some(*edit)) {
            tried.set(Some(edit));
            let source = auto_source.clone();
            spawn(async move { save(app, draft, error, source, None) });
        }
    });
    if !compact {
        return desktop::page(desktop::Page {
            app,
            chat_id,
            draft,
            error,
            retry,
            source: source.clone(),
            bundles,
            bundles_after,
            bundles_loaded,
            bundles_generation,
            instructions,
        });
    }
    let Some(value) = draft() else {
        return rsx! {};
    };
    let locked = value.pending || value.composing;
    let save_disabled = value.request().is_none();
    let common = value.common.clone();
    let native = value.base.preferences.compaction == CompactionMode::Native;
    let switch_source = source.clone();
    let save_source = source.clone();
    let review_source = source.clone();
    let allowed = source.current();
    rsx! {
        Section { class: "settings-release-section", aria_label: "Context instructions",
            oncompositionstart: move |_| draft.with_mut(|d| if let Some(d) = d { d.composing = true; d.edited(); }),
            oncompositionend: move |_| draft.with_mut(|d| if let Some(d) = d { d.composing = false; d.edited(); }),
            h2 { "Instructions" }
            div { class: "settings-card",
                Button { class: "settings-row-button", onclick: move |_| editing_common.set(true),
                    span { class: "settings-row-icon", crate::features::settings_controls::SettingsMenuIcon { name: "file" } }
                    span { class: "settings-row-copy", strong { "For every agent" } small { if common.trim().is_empty() { "None" } else { "{common.trim().lines().next().unwrap_or_default()}" } } }
                    span { class: "settings-row-chevron", "›" }
                }
            }
            crate::features::settings_controls::SettingsModal {
                title: "Instructions for every agent", open: editing_common(), large: true, compact,
                on_close: move |_| editing_common.set(false),
                footer: rsx! { Button { class: "settings-release-action settings-primary", onclick: move |_| editing_common.set(false), "Done" } },
            div { class: "settings-context-form",
            p { class: "settings-release-help", "Changes apply to new runs." }
            details { class: "settings-release-more", summary { "Learn more" }
                p { class: "settings-release-help", "Project files are read on the first turn, then every set number of turns." }
            }
            if let Some(message) = error() { p { role: "alert", "{message}" } }
            if !allowed { p { role: "status", "These settings are out of date. Discard your edits and reopen to see the latest." } }
            label { "Common instructions", Textarea { class: "kanto-field", value: common,
                oninput: move |e: FormEvent| draft.with_mut(|d| if let Some(d) = d { d.common = e.value(); d.edited(); })
            } }
            h3 { "Installed instructions" }
            p { class: "settings-release-help", "Only the versions you select are used." }
            details { class: "settings-release-more", summary { "Learn more" }
                p { class: "settings-release-help", "Extensions don't add instructions until you select them here." }
            }
            for bundle in bundles().into_iter().filter(|b| b.kind == kanto_contracts::extension_settings::ExtensionKind::Instructions) {
                label { class: "settings-release-switch-row",
                    span { "{bundle.name} · {bundle.version}"
                        if !bundle.enabled || !bundle.instructions_granted { small { "Turn on and allow it in Extensions first" } }
                    }
                    Input { r#type: "checkbox", checked: value.instruction_bundles.contains(&bundle.reference), disabled: locked || !allowed || !bundle.enabled || !bundle.instructions_granted,
                        onchange: { let reference = bundle.reference.clone(); let selected = value.instruction_bundles.contains(&reference); move |_| draft.with_mut(|d| if let Some(d) = d { d.select_instructions(reference.clone(), !selected); }) }
                    }
                }
            }
            for reference in value.instruction_bundles.clone() {
                Div { "Selected {reference.id} · version {reference.revision}"
                    Button { disabled: locked || !allowed, onclick: move |_| draft.with_mut(|d| if let Some(d) = d { d.select_instructions(reference.clone(), false); }), "Remove selection" }
                }
            }
            if bundles_after().is_some() {
                Button { disabled: !allowed, onclick: { let source = source.clone(); move |_| {
                    load_more(source.clone(), bundles, bundles_after, bundles_generation);
                } }, "More installed instructions" }
            }
            label { "Max turns per goal", Input { class: "kanto-field", r#type: "number", min: "1", max: "10000", value: value.goal_turns.clone(), oninput: move |e: FormEvent| draft.with_mut(|d| if let Some(d) = d { d.goal_turns = e.value(); d.edited(); }) } }
            label { "Make room at (% full)", Input { class: "kanto-field", r#type: "number", min: "50", max: "95", value: value.compaction_percent.clone(), oninput: move |e: FormEvent| draft.with_mut(|d| if let Some(d) = d { d.compaction_percent = e.value(); d.edited(); }) } }
            if !value.context_numbers_valid() { p { role: "status", "Use 50–95% for compaction and 1–1000 model turns for enabled tails before saving." } }
            label { class: "settings-release-switch-row", span { "Let the model provider summarize" }
                Input { r#type: "checkbox", checked: native, disabled: locked || !allowed, onchange: move |_| save(app, draft, error, switch_source.clone(), Some(!native)) }
            }
            p { class: "settings-release-help", "Kanto compacts the chat itself when the provider can't do it." }
            details { class: "settings-release-more", summary { "Learn more" }
                p { class: "settings-release-help", "It uses the chat's account and model." }
            }
            budget::ChatBudgetFields { draft, allowed }
            for agent in value.base.agents.iter() {
                TailRow { key: "{agent.id}", id: agent.id.clone(), name: agent.name.clone(), tail: value.tails.get(&agent.id).cloned().flatten(), cadence: value.tail_cadence.get(&agent.id).cloned().unwrap_or_else(|| "10".into()), draft }
            }
            Div { class: "settings-savebar",
                Button { class: "kanto-button", disabled: locked || !value.dirty(), onclick: move |_| draft.with_mut(|d| if let Some(d) = d { d.discard(); }), "Discard changes" }
                Button { class: "kanto-button", disabled: save_disabled || !allowed, onclick: move |_| save(app, draft, error, save_source.clone(), None), if value.pending { if error().is_some() { "Save context" } else { "Saving…" } } else { "Save context" } }
                Button { class: "kanto-button", disabled: !allowed || value.composing, onclick: move |_| {
                    if !review_source.current() { return; }
                    let Some(current) = draft() else { return; };
                    if current.composing { return; }
                    let capture = current.review_capture();
                    let revision = current.base.revision;
                    let source = review_source.clone();
                    review_generation.set(review_generation().checked_add(1).expect("context review generation exhausted"));
                    let review = review_generation();
                    spawn(async move {
                        let result = async { source.revalidate().await?;
                            if review_generation() != review || !draft.peek().as_ref().is_some_and(|d| d.review_current(capture)) { return Err(ClientError::StaleContext); }
                            source.endpoint()?.load_configuration().await }.await;
                        if source.revalidate().await.is_err() || !source.current() || review_generation() != review
                            || !draft.peek().as_ref().is_some_and(|d| d.review_current(capture)) { return; }
                        match result {
                            Ok(saved) if saved.revision >= revision && app.peek().configuration.as_ref().is_none_or(|c| c.revision <= saved.revision) => reviewed.set(Some(Reviewed { saved, capture })),
                            Ok(_) => error.set(Some("Got older settings than expected. Review again; your draft wasn't changed.".into())),
                            Err(_) => error.set(Some("Could not read the current saved context settings.".into())),
                        }
                    });
                }, "Review saved version" }
            }
            if let Some(comparison) = reviewed() {
                p { "Saved version {comparison.saved.revision}. Compare before keeping your draft." }
                Textarea { class: "kanto-field", readonly: true, aria_label: "Saved common instructions", value: comparison.saved.preferences.custom_instructions.clone() }
                p { "Compaction trigger: {comparison.saved.preferences.context.compaction_trigger_percent}%" }
                p { "Goal turn limit: {comparison.saved.preferences.context.goal_turn_limit}" }
                budget::SavedChatBudget { saved: comparison.saved.preferences.chat_budget }
                for agent in comparison.saved.agents.iter() { p { "{agent.name}: {agent.tail:?}" } }
                if !value.review_current(comparison.capture) { p { role: "status", "Something changed since this comparison. Review again." } }
                if value.pending && comparison.saved.revision <= value.base.revision { p { role: "status", "Still checking whether it saved. Your edits were kept." } }
                Button { disabled: !allowed || !value.can_review(&comparison) || app.peek().configuration.as_ref().is_some_and(|c| c.revision > comparison.saved.revision), onclick: { let source = source.clone(); move |_| {
                    let source = source.clone(); let comparison = comparison.clone();
                    spawn(async move {
                        if source.revalidate().await.is_err() || !source.current() || app.peek().configuration.as_ref().is_some_and(|c| c.revision > comparison.saved.revision) { return; }
                        let applied = draft.with_mut(|d| {
                            let Some(d) = d else { return false; };
                            d.review(&comparison)
                        });
                        if applied { adopt_configuration(&mut app.write(), comparison.saved); reviewed.set(None); error.set(None); }
                    });
                } }, "Keep my edits on this version" }
                Button { onclick: move |_| reviewed.set(None), "Close comparison" }
            }
            } }
        }
        crate::features::memory_settings::MemorySettingsPanel { chat_id, compact }
        if value.dirty() || value.pending {
            Div { class: "settings-savebar",
                Button { class: "settings-release-action", disabled: locked, onclick: move |_| draft.with_mut(|d| if let Some(d) = d { d.discard(); }), "Discard changes" }
                Button { class: "settings-release-action settings-primary", disabled: save_disabled || !allowed, onclick: { let source = source.clone(); move |_| save(app, draft, error, source.clone(), None) }, "Save" }
            }
        }
    }
}

#[component]
fn TailRow(
    id: String,
    name: String,
    tail: Option<TailFile>,
    cadence: String,
    mut draft: Signal<Option<Draft>>,
) -> Element {
    let enabled = tail.is_some();
    let current = tail.unwrap_or_default();
    let toggle = id.clone();
    let path = id.clone();
    rsx! { Div { class: "grid gap-2",
        label { class: "settings-release-switch-row", span { "{name} · project tail" }
            Input { r#type: "checkbox", checked: enabled, onchange: move |_| draft.with_mut(|d| if let Some(d) = d { let retained = d.retained_tails.get(&toggle).cloned().unwrap_or_default(); d.tail_cadence.entry(toggle.clone()).or_insert_with(|| retained.every_turns.to_string()); d.tails.insert(toggle.clone(), (!enabled).then_some(retained)); d.edited(); }) }
        }
        if enabled {
            Input { class: "kanto-field", aria_label: "Project relative tail path", value: current.path, oninput: move |e: FormEvent| draft.with_mut(|d| if let Some(d) = d { if let Some(Some(tail)) = d.tails.get_mut(&path) { tail.path = e.value(); d.retained_tails.insert(path.clone(), tail.clone()); d.edited(); } }) }
            Input { class: "kanto-field", aria_label: "Tail cadence in model turns", r#type: "number", min: "1", max: "1000", value: cadence, oninput: move |e: FormEvent| draft.with_mut(|d| if let Some(d) = d { d.tail_cadence.insert(id.clone(), e.value()); d.edited(); }) }
        }
    } }
}
/// Makes an accepted configuration current. The agent list keeps its own tail
/// copies and an agent save resends them, so a tail this panel did not change
/// must follow the new revision instead of being sent back stale.
fn adopt_configuration(app: &mut AppState, saved: Configuration) {
    let previous = app.configuration.take();
    // Preferences that were not edited locally follow the accepted revision, or the
    // saved settings would look like unsaved changes. A newer local edit is kept.
    if previous
        .as_ref()
        .is_some_and(|p| p.preferences == app.preferences)
    {
        app.preferences = saved.preferences.clone();
    }
    for item in app.agents.items.iter_mut() {
        let was = previous
            .as_ref()
            .and_then(|c| c.agents.iter().find(|a| a.id == item.id))
            .map(|a| &a.tail);
        if let (Some(was), Some(now)) = (was, saved.agents.iter().find(|a| a.id == item.id)) {
            if &item.tail == was {
                item.tail = now.tail.clone();
            }
        }
    }
    app.configuration = Some(saved);
}

fn save(
    mut app: Signal<AppState>,
    mut draft: Signal<Option<Draft>>,
    mut error: Signal<Option<String>>,
    source: super::settings_services::RequestOwner,
    native: Option<bool>,
) {
    let Some(current) = draft() else {
        return;
    };
    if current.pending || current.composing || !source.current() {
        return;
    }
    let (mut request, form) = if native.is_some() {
        (current.base.clone(), false)
    } else {
        let Some(request) = current.request() else {
            return;
        };
        (request, true)
    };
    if let Some(native) = native {
        request.preferences.compaction = if native {
            CompactionMode::Native
        } else {
            CompactionMode::Harness
        };
    }
    let expected_budget = request.preferences.chat_budget;
    let Some(capture) = draft.with_mut(|d| d.as_mut().map(Draft::begin_save)) else {
        return;
    };
    spawn(async move {
        if source.revalidate().await.is_err()
            || !source.current()
            || !draft
                .peek()
                .as_ref()
                .is_some_and(|d| d.save_edit_current(capture))
        {
            // Nothing was sent, so the save is no longer pending.
            draft.with_mut(|d| {
                if let Some(d) = d {
                    d.rejected(capture);
                }
            });
            if source.current() {
                error.set(Some("Nothing was saved. Your edits were kept.".into()));
            }
            return;
        }
        let result = match source.endpoint() {
            Ok(endpoint) => endpoint.save_configuration(request).await,
            Err(e) => Err(e),
        };
        // Lost proof after dispatch is UNKNOWN, never a definite rejection.
        if source.revalidate().await.is_err()
            || !source.current()
            || !draft
                .peek()
                .as_ref()
                .is_some_and(|d| d.save_edit_current(capture))
        {
            return;
        }
        match result {
            Ok(saved) => {
                if !capture.matches(&saved, expected_budget)
                    || app
                        .peek()
                        .configuration
                        .as_ref()
                        .is_some_and(|c| c.revision > saved.revision)
                {
                    error.set(Some(
                        "Settings changed elsewhere. Review before saving again.".into(),
                    ));
                    return;
                }
                adopt_configuration(&mut app.write(), saved.clone());
                draft.with_mut(|d| {
                    if let Some(d) = d {
                        d.acknowledge(saved, capture.edit, form);
                    }
                });
                error.set(None);
            }
            Err(failure) => {
                // No whole-text LWW or hidden retry. Unknown save keeps its gate;
                // reopen/review a fresh revision before any new publication.
                let message = match &failure {
                    ClientError::Conflict => "Settings changed elsewhere. Your edits were kept; review before saving again.",
                    ClientError::InvalidRequest => "Some values aren't valid. Fix them and save again.",
                    ClientError::Forbidden | ClientError::Unauthorized => "You don't have permission to change this machine's settings.",
                    _ => "Couldn't confirm the save. Review the saved settings before saving again.",
                };
                if matches!(
                    failure,
                    ClientError::Conflict
                        | ClientError::InvalidRequest
                        | ClientError::Forbidden
                        | ClientError::Unauthorized
                ) {
                    draft.with_mut(|d| {
                        if let Some(d) = d {
                            d.rejected(capture);
                        }
                    });
                }
                error.set(Some(message.into()));
            }
        }
    });
}

async fn read_instructions(
    source: &RequestOwner,
    current: impl Fn() -> bool,
    after: Option<String>,
) -> Result<kanto_contracts::extension_settings::ExtensionPage, ClientError> {
    let current = || source.current() && current();
    let result = retry_read(current, || async {
        source.revalidate().await?;
        if !current() {
            return Err(ClientError::StaleContext);
        }
        let result = source.endpoint()?.list_extensions(after.clone()).await;
        source.revalidate().await?;
        result
    })
    .await;
    if current() {
        result
    } else {
        Err(ClientError::StaleContext)
    }
}

fn load_more(
    source: RequestOwner,
    mut bundles: Signal<Vec<kanto_contracts::extension_settings::ExtensionView>>,
    mut bundles_after: Signal<Option<String>>,
    mut generation: Signal<u64>,
) {
    let Some(after) = bundles_after() else {
        return;
    };
    generation += 1;
    let expected = generation();
    spawn(async move {
        let current = || generation() == expected && bundles_after.peek().as_ref() == Some(&after);
        if let Ok(page) = read_instructions(&source, current, Some(after.clone())).await {
            bundles.with_mut(|items| items.extend(page.items));
            bundles_after.set(page.next_after);
        }
    });
}

//! Settings lists authenticated account catalogs without changing the chat model.
use super::{read_model_settings, ModelSettingsForm};
use crate::{
    features::run_view,
    models::AppState,
    primitives::controls::{Button, Input, Section},
};
use dioxus::prelude::*;
use kanto_contracts::providers::model_settings::{ModelSettingsTarget, ModelSettingsView};

#[component]
pub(crate) fn ModelOverridesPanel(
    app: Signal<AppState>,
    active: bool,
    #[props(default = true)] compact: bool,
) -> Element {
    let mut all_models = use_signal(|| false);
    let mut query = use_signal(String::new);
    let mut target = use_signal(|| None::<ModelSettingsTarget>);
    let mut view = use_signal(|| None::<ModelSettingsView>);
    let mut request = use_signal(crate::features::draft::Edit::default);
    let is_active = use_callback(move |()| active);
    crate::features::back::use_back_handler(move || {
        if active && target.peek().is_some() {
            target.set(None);
            true
        } else {
            false
        }
    });
    let mut open = move |next: ModelSettingsTarget| {
        if !active {
            return;
        }
        let source = run_view::capture(app);
        let ticket = crate::features::draft::Edit::default();
        request.set(ticket.clone());
        target.set(Some(next.clone()));
        view.set(None);
        source.clone().spawn(async move {
            let current = || {
                request.try_peek().is_ok_and(|current| *current == ticket)
                    && target
                        .try_peek()
                        .is_ok_and(|target| target.as_ref() == Some(&next))
                    && is_active.call(())
            };
            if let Some(loaded) = read_model_settings(&source, &next, current).await {
                view.set(Some(loaded));
            }
        });
    };
    let needle = query().to_lowercase();
    let catalogs = app.read().account_catalogs.clone();
    let accounts = app.read().auth.accounts.clone();
    let opened = target().is_some();
    if !compact {
        return rsx! {
            DesktopModels { app, active, all_models, query, target, view,
                on_open: move |next: ModelSettingsTarget| open(next) }
        };
    }
    rsx! {
        Fragment {
            div { class: "settings-card settings-release-section", hidden: opened,
                Button { class: "settings-row-button", disabled: !active, onclick: move |_| all_models.set(true),
                    span { class: "settings-row-icon", crate::features::settings_controls::SettingsMenuIcon { name: "pools" } }
                    span { class: "settings-row-copy", strong { "All models" }
                        small { "Codemode " match app.read().preferences.codemode {
                            kanto_contracts::configuration::Codemode::Off => "off",
                            kanto_contracts::configuration::Codemode::On => "on",
                            kanto_contracts::configuration::Codemode::Only => "only",
                        } }
                    }
                    span { class: "settings-row-chevron", "›" }
                }
            }
            crate::features::settings_controls::SettingsModal { title: "All models", compact, open: active && all_models(), on_close: move |_| all_models.set(false),
                crate::features::codemode::ToolCallingOptions { app }
            }
        }
        div { hidden: opened, inert: opened.then_some(""),
            Input { class: if compact { "kanto-field" } else { "settings-model-search" }, r#type: "search", aria_label: "Search models", placeholder: "Search models", value: query(), oninput: move |e: FormEvent| query.set(e.value()) }
            if catalogs.is_empty() {
                p { class: if compact { "settings-empty" } else { "settings-release-help" }, "No model catalogs loaded. Connect or refresh an account in Providers & accounts." }
            }
            for ((provider_id, account_id), catalog) in catalogs {
                if catalog.models.iter().any(|model| format!("{} {}", model.label, model.id).to_lowercase().contains(&needle)) {
                    Section { key: "{provider_id}/{account_id}", class: "settings-release-section settings-model-group",
                        h2 { "{kanto_contracts::providers::inventory::find_provider(&provider_id).map(|p| p.label).unwrap_or(&provider_id)}"
                            if let Some(account) = accounts.iter().find(|a| a.id == account_id && a.provider_id == provider_id) { " · {account.label}" }
                        }
                        div { class: "settings-card",
                            for model in catalog.models.iter().filter(|model| format!("{} {}", model.label, model.id).to_lowercase().contains(&needle)) {
                                Button { key: "{model.id}", class: "settings-row-button", disabled: !active,
                                    onclick: { let next = ModelSettingsTarget { provider_id: provider_id.clone(), account_id: account_id.clone(), model_id: model.id.clone(), chat_id: None, catalog_revision: catalog.revision }; move |_| open(next.clone()) },
                                    span { class: "settings-row-icon", crate::features::settings_controls::SettingsMenuIcon { name: "code" } }
                                    span { class: "settings-row-copy", strong { "{model.label}" } }
                                    span { class: "settings-row-chevron", "›" }
                                }
                            }
                        }
                    }
                }
            }
        }
        div { hidden: !opened, inert: (!opened || !active).then_some(""),
            div { class: "settings-form-heading",
                Button { class: "settings-release-back", aria_label: "Back to models", onclick: move |_| target.set(None), crate::features::settings_controls::SettingsBackIcon {} }
                h2 { "Model overrides" }
            }
            if opened { if let Some(value) = view() {
                ModelSettingsForm { key: "{value.target.provider_id}/{value.target.account_id}/{value.target.model_id}/{value.revision}", app, active, view: value, on_done: move |_| target.set(None) }
            } }
        }
    }
}

/// The name a provider shows; its id when the inventory doesn't know it.
fn provider_label(provider_id: &str) -> String {
    kanto_contracts::providers::inventory::find_provider(provider_id)
        .map_or_else(|| provider_id.to_owned(), |p| p.label.to_owned())
}

/// Wide layout: one card, "All models" first, then each account's models
/// under its provider; a model opens its overrides in a dialog.
#[component]
fn DesktopModels(
    app: Signal<AppState>,
    active: bool,
    all_models: Signal<bool>,
    query: Signal<String>,
    target: Signal<Option<ModelSettingsTarget>>,
    view: Signal<Option<ModelSettingsView>>,
    on_open: EventHandler<ModelSettingsTarget>,
) -> Element {
    use crate::features::settings::kit::{SkCard, SkRow, SkSection};
    let needle = query().to_lowercase();
    let catalogs = app.read().account_catalogs.clone();
    let accounts = app.read().auth.accounts.clone();
    let codemode = match app.read().preferences.codemode {
        kanto_contracts::configuration::Codemode::Off => "off",
        kanto_contracts::configuration::Codemode::On => "on",
        kanto_contracts::configuration::Codemode::Only => "only",
    };
    let groups: Vec<_> = catalogs
        .iter()
        .filter_map(|((provider_id, account_id), catalog)| {
            let models: Vec<_> = catalog
                .models
                .iter()
                .filter(|m| {
                    format!("{} {}", m.label, m.id)
                        .to_lowercase()
                        .contains(&needle)
                })
                .cloned()
                .collect();
            if models.is_empty() {
                return None;
            }
            // Name the account only when one provider has several.
            let shared = catalogs.keys().filter(|(p, _)| p == provider_id).count() > 1;
            let mut label = provider_label(provider_id);
            if shared {
                let account = accounts
                    .iter()
                    .find(|a| &a.id == account_id && &a.provider_id == provider_id)
                    .map_or(account_id.as_str(), |a| a.label.as_str());
                label = format!("{label} · {account}");
            }
            Some((
                provider_id.clone(),
                account_id.clone(),
                catalog.revision,
                label,
                models,
            ))
        })
        .collect();
    let empty = groups.is_empty();
    let open_title = target()
        .and_then(|t| {
            catalogs
                .get(&(t.provider_id.clone(), t.account_id.clone()))
                .and_then(|c| c.models.iter().find(|m| m.id == t.model_id))
                .map(|m| m.label.clone())
                .or(Some(t.model_id))
        })
        .unwrap_or_default();
    let open_subtitle = target()
        .map(|t| provider_label(&t.provider_id))
        .unwrap_or_default();
    rsx! {
        SkSection { title: "Models",
            actions: rsx! { Input { class: "sk-input mdl-search", r#type: "search", aria_label: "Search models", placeholder: "Search models", value: query(), oninput: move |e: FormEvent| query.set(e.value()) } },
            SkCard {
                SkRow { title: "All models", meta: "Codemode {codemode}", onclick: move |_| if active { all_models.set(true) } }
                for (provider_id, account_id, revision, label, models) in groups {
                    div { key: "{provider_id}/{account_id}", class: "mdl-eyebrow", span { "{label}" } }
                    for model in models {
                        SkRow { key: "{provider_id}/{account_id}/{model.id}", title: model.label.clone(),
                            onclick: {
                                let next = ModelSettingsTarget { provider_id: provider_id.clone(), account_id: account_id.clone(), model_id: model.id.clone(), chat_id: None, catalog_revision: revision };
                                move |_| on_open.call(next.clone())
                            },
                        }
                    }
                }
                if empty { div { class: "sk-empty", "No models" } }
            }
        }
        crate::features::settings_controls::SettingsModal { title: "All models", open: active && all_models(), on_close: move |_| all_models.set(false),
            crate::features::codemode::ToolCallingOptions { app, desktop: true }
        }
        crate::features::settings_controls::SettingsModal { title: open_title, subtitle: open_subtitle, large: true,
            open: active && target().is_some(), on_close: move |_| target.set(None),
            if let Some(value) = view() {
                ModelSettingsForm { key: "{value.target.provider_id}/{value.target.account_id}/{value.target.model_id}/{value.revision}", app, active, settings: true, view: value, on_done: move |_| target.set(None) }
            }
        }
    }
}

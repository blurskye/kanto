//! Bot setup projects saved account capabilities; it never probes a paid model.
use crate::components::shared::dropdown::{Dropdown, DropdownOption};
use crate::features::bots::state::BotDraft;
use crate::features::provider_catalog::state::thinking_options_for_model;
use crate::features::provider_catalog::state::ProviderAccountStatus;
use crate::features::settings_controls::{parse_settings_model_value, settings_model_value};
use crate::models::AppState;
use dioxus::prelude::*;
use kanto_contracts::bots::{EngineConfig, VmImage};
use kanto_contracts::providers::ThinkingVariant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModelStatus {
    MissingAgent,
    MissingModel,
    MissingConnection,
    AmbiguousAccount,
    UnavailableModel,
    UnavailableReasoning,
    Configured,
}

impl ModelStatus {
    pub(crate) fn detail(self) -> &'static str {
        match self {
            Self::MissingAgent => "Choose a main agent. Save new agents first.",
            Self::MissingModel => "Choose a model for this bot. You can save now and finish connecting later.",
            Self::MissingConnection => "Connect an account for this model first.",
            Self::AmbiguousAccount => "Connect an account in Providers & accounts first.",
            Self::UnavailableModel => "The saved model is not in this account's list. Your choice is kept; pick another model.",
            Self::UnavailableReasoning => "This model does not support the saved reasoning level. Pick a supported level.",
            Self::Configured => "",
        }
    }
}

pub(crate) fn model_status(app: &AppState, draft: &BotDraft) -> ModelStatus {
    let agent_available = app.configuration.as_ref().is_some_and(|configuration| {
        configuration
            .agents
            .iter()
            .any(|agent| agent.id == draft.agent_id && agent.is_main_agent)
    });
    if !agent_available {
        return ModelStatus::MissingAgent;
    }
    if draft.provider.trim().is_empty() || draft.model.trim().is_empty() {
        return ModelStatus::MissingModel;
    }
    if !app.auth.accounts.iter().any(|account| {
        account.provider_id == draft.provider
            && account.status == ProviderAccountStatus::Ready
            && account.credential_present
    }) {
        return ModelStatus::MissingConnection;
    }
    let Some(account_id) = app.catalog_account(&draft.provider) else {
        return ModelStatus::AmbiguousAccount;
    };
    if !app.auth.accounts.iter().any(|account| {
        account.id == account_id
            && account.provider_id == draft.provider
            && account.credential_present
            && account.status == ProviderAccountStatus::Ready
    }) {
        return ModelStatus::MissingConnection;
    }
    let Some(model) = app
        .catalog_for(&draft.provider)
        .and_then(|models| models.iter().find(|model| model.id == draft.model))
    else {
        return ModelStatus::UnavailableModel;
    };
    if model
        .capabilities
        .lifecycle_status
        .value()
        .is_some_and(|status| !status.is_selectable())
    {
        return ModelStatus::UnavailableModel;
    }
    if !draft.thinking_variant.is_empty()
        && draft.thinking_variant != ThinkingVariant::Default.label()
        && !thinking_options_for_model(app, &draft.provider, &draft.model)
            .iter()
            .any(|option| option.variant.label() == draft.thinking_variant)
    {
        return ModelStatus::UnavailableReasoning;
    }
    ModelStatus::Configured
}

/// Changing a specialist is not permission to replace an explicitly chosen model.
pub(crate) fn select_agent(app: &mut AppState, id: &str) {
    if app.bots.saving || app.bots.reloading {
        return;
    }
    if app.configuration.as_ref().is_some_and(|configuration| {
        configuration
            .agents
            .iter()
            .any(|agent| agent.id == id && agent.is_main_agent)
    }) {
        app.bots.draft.agent_id = id.to_owned();
    }
}

/// Model changes keep the existing reasoning pin until explicitly changed.
pub(crate) fn select_model(app: &mut AppState, provider: &str, model: &str) {
    if app.bots.saving || app.bots.reloading {
        return;
    }
    if app.catalog_for(provider).is_some_and(|models| {
        models.iter().any(|candidate| {
            candidate.id == model
                && !candidate
                    .capabilities
                    .lifecycle_status
                    .value()
                    .is_some_and(|status| !status.is_selectable())
        })
    }) {
        app.bots.draft.provider = provider.to_owned();
        app.bots.draft.model = model.to_owned();
        app.bots.draft.model_selection = None;
    }
}

pub(crate) fn validation(app: &AppState) -> Option<&'static str> {
    let draft = &app.bots.draft;
    if draft.name.trim().is_empty() {
        return Some("Give this bot a name.");
    }
    if draft.name.trim().chars().count() > 64 {
        return Some("Use a name of 64 characters or fewer.");
    }
    if draft.instructions.len() > 16 * 1024 {
        return Some("Bot instructions must be 16 KiB or smaller.");
    }
    if draft.agent_id.is_empty()
        || (app.bots.editing.is_none() && model_status(app, draft) == ModelStatus::MissingAgent)
    {
        return Some("Choose a saved, enabled main agent for this bot.");
    }
    engine_problem(&draft.engine)
}

/// The engine picker's choices, by `EngineConfig::kind`.
pub(crate) const ENGINE_KINDS: [&str; 5] =
    ["host", "sandbox", "container", "virtual_machine", "remote"];

/// A fresh engine of a kind, with the fields it needs.
pub(crate) fn new_engine(kind: &str) -> EngineConfig {
    match kind {
        "sandbox" => EngineConfig::Sandbox { network: false },
        "container" => EngineConfig::Container {
            image: "debian:stable".into(),
            network: false,
        },
        "virtual_machine" => EngineConfig::VirtualMachine {
            image: VmImage::Debian,
            cpus: 2,
            memory_mb: 4096,
        },
        "remote" => EngineConfig::Remote {
            host: String::new(),
            port: 22,
            user: String::new(),
            key_secret: String::new(),
        },
        _ => EngineConfig::Host,
    }
}

/// What stops an engine from being saved.
pub(crate) fn engine_problem(engine: &EngineConfig) -> Option<&'static str> {
    match engine {
        EngineConfig::Container { image, .. } if image.trim().is_empty() => {
            Some("Choose a container image.")
        }
        EngineConfig::VirtualMachine {
            image,
            cpus,
            memory_mb,
        } => {
            if matches!(image, VmImage::Path(path) if path.trim().is_empty()) {
                Some("Choose a disk image.")
            } else if !(1..=64).contains(cpus) {
                Some("Use 1 to 64 CPUs.")
            } else if *memory_mb < 512 {
                Some("Give it at least 512 MB of memory.")
            } else {
                None
            }
        }
        EngineConfig::Remote {
            host,
            port,
            user,
            key_secret,
        } => {
            if host.trim().is_empty() || user.trim().is_empty() {
                Some("Add the host and user.")
            } else if *port == 0 {
                Some("Use a port from 1 to 65535.")
            } else if key_secret.is_empty() {
                Some("Choose the ssh key secret.")
            } else {
                None
            }
        }
        _ => None,
    }
}

/// The model picker's value and choices: connected models, plus the saved one
/// marked unavailable when it is gone.
pub(crate) fn model_choices(state: &AppState, draft: &BotDraft) -> (String, Vec<DropdownOption>) {
    let value = if draft.model.trim().is_empty() {
        String::new()
    } else {
        settings_model_value(&draft.provider, &draft.model)
    };
    let mut options = state
        .model_catalogs()
        .into_iter()
        .flat_map(|(provider, models)| {
            models
                .into_iter()
                .filter(|model| {
                    !model
                        .capabilities
                        .lifecycle_status
                        .value()
                        .is_some_and(|status| !status.is_selectable())
                })
                .map(move |model| DropdownOption {
                    value: settings_model_value(&provider, &model.id),
                    label: format!(
                        "{} · {}",
                        model.label,
                        kanto_contracts::providers::inventory::find_provider(&provider)
                            .map(|spec| spec.label)
                            .unwrap_or(&provider)
                    ),
                })
        })
        .collect::<Vec<_>>();
    if !draft.model.is_empty() && !options.iter().any(|option| option.value == value) {
        options.insert(
            0,
            DropdownOption {
                value: value.clone(),
                label: format!("{} · {} · Unavailable", draft.model, draft.provider),
            },
        );
    }
    (value, options)
}

/// The draft's pinned reasoning level ("" for the model's default) and the
/// levels this model offers.
pub(crate) fn thinking_choices(
    state: &AppState,
    draft: &BotDraft,
) -> (String, Vec<ThinkingVariant>) {
    let variants = thinking_options_for_model(state, &draft.provider, &draft.model)
        .into_iter()
        .map(|option| option.variant)
        .filter(|variant| *variant != ThinkingVariant::Default)
        .collect::<Vec<_>>();
    let thinking = if draft.thinking_variant == "Default" {
        String::new()
    } else {
        draft.thinking_variant.clone()
    };
    (thinking, variants)
}

/// Pin a reasoning level the model offers, or "" for its default.
pub(crate) fn select_thinking(app: &mut AppState, value: String) {
    if app.bots.saving || app.bots.reloading {
        return;
    }
    let draft = &app.bots.draft;
    let valid = value.is_empty()
        || thinking_options_for_model(app, &draft.provider, &draft.model)
            .iter()
            .any(|option| option.variant.label() == value);
    if valid {
        app.bots.draft.thinking_variant = value;
    }
}

#[component]
pub(crate) fn BotModelSettings(mut app: Signal<AppState>) -> Element {
    use crate::primitives::controls::Div;
    let state = app.read();
    let draft = &state.bots.draft;
    let (value, options) = model_choices(&state, draft);
    let (thinking, variants) = thinking_choices(&state, draft);
    let mut levels = vec![DropdownOption {
        value: String::new(),
        label: "Model default".into(),
    }];
    levels.extend(variants.into_iter().map(|variant| DropdownOption {
        value: variant.label().to_owned(),
        label: variant.label().to_owned(),
    }));
    if !thinking.is_empty() && !levels.iter().any(|level| level.value == thinking) {
        levels.push(DropdownOption {
            value: thinking.clone(),
            label: thinking.clone(),
        });
    }
    rsx! {
        Div { class: "bot-sheet-field", span { "Model" }
            Dropdown { aria_label: "Bot model".to_owned(), value, options, searchable: true,
                on_change: move |value: String| {
                    if let Some((provider, model)) = parse_settings_model_value(&value) {
                        app.with_mut(|state| select_model(state, &provider, &model));
                    }
                }
            }
        }
        Div { class: "bot-sheet-field", span { "Reasoning" }
            Dropdown { aria_label: "Bot reasoning".to_owned(), value: thinking, options: levels,
                on_change: move |value: String| app.with_mut(|state| select_thinking(state, value)),
            }
        }
    }
}

#[cfg(test)]
mod tests;

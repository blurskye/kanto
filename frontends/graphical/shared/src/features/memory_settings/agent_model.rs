//! The memory agent's model: a model from a signed-in account, a saved pool
//! alias, or the chat's own.
use super::*;
use crate::components::shared::dropdown::{Dropdown, DropdownOption};
use crate::features::provider_catalog::pool_picker::PoolAliasPicker;

use kanto_frontend_shared::memory::SAME_AS_CHAT;

#[component]
pub(super) fn AgentModelPicker(
    app: Signal<AppState>,
    draft: Signal<Option<SettingsDraft>>,
    active: bool,
    /// Lays the picker out as settings rows on the wide page.
    #[props(default)]
    row: bool,
) -> Element {
    let Some(value) = draft() else {
        return rsx! {};
    };
    let selection = value.value.agent_model.clone();
    let name = agent_model_name(&value.value, value.agent_model_label.as_deref());
    let alias = matches!(selection, Some(ModelSelection::PoolAlias { .. }));
    // The empty value is the chat's own model. A saved alias is not in the
    // catalog, so its name stands in for its value.
    let picked = match &selection {
        None => String::new(),
        Some(selection @ ModelSelection::Direct { .. }) => direct_value(selection),
        Some(ModelSelection::PoolAlias { .. }) => name.clone(),
    };
    let mut options = vec![DropdownOption {
        value: String::new(),
        label: SAME_AS_CHAT.into(),
    }];
    options.extend(direct_options(&app.read()));
    if !options.iter().any(|option| option.value == picked) {
        options.push(DropdownOption {
            value: picked.clone(),
            label: if alias {
                name
            } else {
                let account = match &selection {
                    Some(ModelSelection::Direct { account_id, .. }) => account_id.as_str(),
                    _ => "",
                };
                format!("{name} · {account} · Unavailable (kept)")
            },
        });
    }
    let picker = rsx! {
        Dropdown { value: picked, options, aria_label: "Agent model".to_owned(), searchable: true,
            on_change: move |chosen: String| {
                if chosen.is_empty() {
                    choose(draft, None, None);
                } else if let Some((selection, label)) = direct_selection(&app.peek(), &chosen) {
                    choose(draft, Some(selection), Some(label));
                }
            } }
    };
    let aliases = rsx! {
        PoolAliasPicker { app, active, selected: selection,
            on_select: move |(selection, label): (ModelSelection, String)| choose(draft, Some(selection), Some(label)) }
    };
    if row {
        use crate::features::settings::kit::SkRow;
        return rsx! {
            SkRow { title: "Agent model", end: rsx! { div { class: "sk-control", inert: (!active).then_some(""), {picker} } } }
            div { class: "sk-row",
                details { class: "sk-memory-pool", summary { "Choose a saved pool alias" } {aliases} }
            }
        };
    }
    rsx! {
        Div { class: "grid gap-2",
            label { class: "grid gap-1 text-sm", "Agent model", {picker} }
            details {
                summary { "Choose a saved pool alias" }
                {aliases}
            }
        }
    }
}

fn choose(
    mut draft: Signal<Option<SettingsDraft>>,
    selection: Option<ModelSelection>,
    label: Option<String>,
) {
    draft.with_mut(|slot| {
        if let Some(d) = slot {
            d.value.agent_model = selection;
            d.agent_model_label = label;
            d.edited();
        }
    });
}

/// The selection for a model picked from the list: the signed-in account that
/// lists it, and the protocol that account's catalog gives the model.
fn direct_selection(app: &AppState, picked: &str) -> Option<(ModelSelection, String)> {
    let selected: ModelSelection = serde_json::from_str(picked).ok()?;
    let ModelSelection::Direct {
        provider_id,
        account_id,
        model_id,
        protocol,
    } = &selected
    else {
        return None;
    };
    if app.catalog_account(provider_id).as_ref() != Some(account_id) {
        return None;
    }
    let model = app
        .catalog_for(provider_id)?
        .iter()
        .find(|model| &model.id == model_id && &model.protocol == protocol)?;
    Some((selected, model.label.clone()))
}

fn direct_value(selection: &ModelSelection) -> String {
    serde_json::to_string(selection).expect("model selection serializes")
}

fn direct_options(app: &AppState) -> Vec<DropdownOption> {
    app.model_catalogs()
        .into_iter()
        .flat_map(|(provider_id, models)| {
            let account_id = app.catalog_account(&provider_id).expect("catalog account");
            let account_label = app
                .auth
                .accounts
                .iter()
                .find(|a| a.id == account_id)
                .map_or(account_id.as_str(), |a| a.label.as_str())
                .to_owned();
            models.into_iter().map(move |model| DropdownOption {
                value: direct_value(&ModelSelection::Direct {
                    provider_id: provider_id.clone(),
                    account_id: account_id.clone(),
                    model_id: model.id,
                    protocol: model.protocol,
                }),
                label: format!("{} · {} · {}", model.label, provider_id, account_label),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::provider_catalog::state::{ProviderAccount, ProviderAccountStatus};
    use kanto_contracts::providers::catalog::{AccountCatalog, CatalogModelView, ModelProtocol};

    fn app_with_model() -> AppState {
        let mut app = AppState::default();
        app.auth.accounts = vec![ProviderAccount {
            id: "account".into(),
            provider_id: "provider".into(),
            label: "Account".into(),
            credential_present: true,
            status: ProviderAccountStatus::Ready,
            detail: None,
            method: String::new(),
            region: String::new(),
        }];
        app.account_catalogs.insert(
            ("provider".into(), "account".into()),
            AccountCatalog {
                provider_id: "provider".into(),
                account_id: "account".into(),
                revision: 1,
                usage: None,
                models: vec![CatalogModelView {
                    id: "model".into(),
                    label: "Fixture model".into(),
                    protocol: ModelProtocol::AnthropicMessages,
                    speed_variants: vec![],
                    supports_forced_tool_choice: false,
                    operations: vec![
                        kanto_contracts::providers::operations::ProviderOperation::Conversation,
                    ],
                    capabilities: Default::default(),
                    selection_notice: None,
                    cached_at: 1,
                }],
            },
        );
        app
    }

    #[test]
    fn a_picked_model_becomes_a_direct_selection_with_its_account_and_protocol() {
        let app = app_with_model();
        let options = direct_options(&app);
        assert_eq!(options.len(), 1);
        let (selection, label) = direct_selection(&app, &options[0].value).unwrap();
        assert_eq!(label, "Fixture model");
        assert_eq!(
            selection,
            ModelSelection::Direct {
                provider_id: "provider".into(),
                account_id: "account".into(),
                model_id: "model".into(),
                protocol: ModelProtocol::AnthropicMessages,
            }
        );
        let unavailable = ModelSelection::Direct {
            provider_id: "provider".into(),
            account_id: "removed-account".into(),
            model_id: "model".into(),
            protocol: ModelProtocol::AnthropicMessages,
        };
        assert_ne!(options[0].value, direct_value(&unavailable));
        assert!(direct_selection(&app, &direct_value(&unavailable)).is_none());
        assert!(options[0].label.contains("Account"));
        let changed_protocol = ModelSelection::Direct {
            provider_id: "provider".into(),
            account_id: "account".into(),
            model_id: "model".into(),
            protocol: ModelProtocol::OpenAiResponses,
        };
        assert!(direct_selection(&app, &direct_value(&changed_protocol)).is_none());
        assert!(direct_selection(&AppState::default(), &options[0].value).is_none());
    }
}

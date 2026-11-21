//! Advanced settings use the same account and protocol as the selected model.

use crate::api::{
    ModelSettingsCapabilities, ModelSettingsLimit, ModelSettingsPage, ModelSettingsSave,
    ModelSettingsTarget, ModelSettingsValues, PhoneModelSelection,
};
use crate::machines::{self, describe};
use kanto_client::{
    connection::ClientError, model_settings::ModelSettingsConnection,
    providers::ProviderCatalogConnection,
};
use kanto_contracts::providers::model_settings as contract;

/// JSON keeps null, an explicit empty override, zero, false and all supported
/// values distinct across the phone bridge.
pub(crate) async fn load_account(
    machine_id: String,
    target_json: String,
) -> Result<String, String> {
    let target =
        serde_json::from_str(&target_json).map_err(|_| describe(ClientError::InvalidRequest))?;
    let connection = machines::connection(&machine_id)?;
    let view = connection
        .load_account_model_settings(target)
        .await
        .map_err(describe)?;
    serde_json::to_string(&view).map_err(|_| describe(ClientError::InvalidResponse))
}

pub(crate) async fn save_account(
    machine_id: String,
    request_json: String,
) -> Result<String, String> {
    let request =
        serde_json::from_str(&request_json).map_err(|_| describe(ClientError::InvalidRequest))?;
    let connection = machines::connection(&machine_id)?;
    let view = connection
        .save_account_model_settings(request)
        .await
        .map_err(describe)?;
    serde_json::to_string(&view).map_err(|_| describe(ClientError::InvalidResponse))
}

pub(crate) async fn load_inheritance(
    machine_id: String,
    target_json: String,
) -> Result<String, String> {
    let target =
        serde_json::from_str(&target_json).map_err(|_| describe(ClientError::InvalidRequest))?;
    let connection = machines::connection(&machine_id)?;
    let view = connection
        .load_model_settings(target)
        .await
        .map_err(describe)?;
    serde_json::to_string(&view).map_err(|_| describe(ClientError::InvalidResponse))
}

pub(crate) async fn load(
    machine_id: String,
    selection: PhoneModelSelection,
    chat_id: Option<i64>,
) -> Result<ModelSettingsPage, String> {
    let connection = machines::connection(&machine_id)?;
    load_for(&connection, selection, chat_id).await
}

async fn load_for(
    connection: &(impl ProviderCatalogConnection + ModelSettingsConnection),
    selection: PhoneModelSelection,
    chat_id: Option<i64>,
) -> Result<ModelSettingsPage, String> {
    let PhoneModelSelection::Direct {
        provider_id,
        account_id,
        model_id,
        protocol,
    } = selection
    else {
        return Err(describe(ClientError::InvalidRequest));
    };
    let catalog = connection
        .list_provider_models(provider_id.clone(), account_id.clone())
        .await
        .map_err(describe)?;
    if !catalog
        .models
        .iter()
        .any(|model| model.id == model_id && model.protocol == protocol.into())
    {
        return Err(describe(ClientError::Conflict));
    }
    let target = contract::ModelSettingsTarget {
        provider_id,
        account_id,
        model_id,
        chat_id,
        catalog_revision: catalog.revision,
    };
    let view = connection
        .load_model_settings(target)
        .await
        .map_err(describe)?;
    Ok(page(view))
}

/// Saves the form. A chat that inherits the model default clears its override
/// instead of saving values.
pub(crate) async fn save(machine_id: String, request: ModelSettingsSave) -> Result<(), String> {
    let connection = machines::connection(&machine_id)?;
    save_for(&connection, request).await
}

async fn save_for(
    connection: &impl ModelSettingsConnection,
    request: ModelSettingsSave,
) -> Result<(), String> {
    let settings = if request.inherit {
        None
    } else {
        let current = connection
            .load_model_settings(contract_target(&request.target))
            .await
            .map_err(describe)?;
        let retained = if request.scope_model_default {
            &current.model_default
        } else {
            current
                .chat_override
                .as_ref()
                .unwrap_or(&current.model_default)
        };
        // Save still uses the form's revision: a stale form cannot overwrite
        // newer values even though these unedited fields were read just now.
        Some(settings_from_text(&request.values, retained)?)
    };
    let scope = if request.scope_model_default {
        contract::SettingsScope::ModelDefault
    } else {
        contract::SettingsScope::Chat
    };
    connection
        .save_model_settings(contract::SaveModelSettings {
            target: contract_target(&request.target),
            expected_revision: request.revision,
            scope,
            settings,
        })
        .await
        .map_err(describe)?;
    Ok(())
}

fn contract_target(target: &ModelSettingsTarget) -> contract::ModelSettingsTarget {
    contract::ModelSettingsTarget {
        provider_id: target.provider_id.clone(),
        account_id: target.account_id.clone(),
        model_id: target.model_id.clone(),
        chat_id: target.chat_id,
        catalog_revision: target.catalog_revision,
    }
}

fn page(view: contract::ModelSettingsView) -> ModelSettingsPage {
    let caps = &view.capabilities;
    ModelSettingsPage {
        target: ModelSettingsTarget {
            provider_id: view.target.provider_id.clone(),
            account_id: view.target.account_id.clone(),
            model_id: view.target.model_id.clone(),
            chat_id: view.target.chat_id,
            catalog_revision: view.target.catalog_revision,
        },
        revision: view.revision,
        has_chat_override: view.chat_override.is_some(),
        model_default: values_from(&view.model_default),
        effective: values_from(&view.effective),
        capabilities: ModelSettingsCapabilities {
            max_output_tokens: caps
                .max_output_tokens
                .map(|value| i64::try_from(value).unwrap_or(i64::MAX)),
            temperature: caps.temperature.as_ref().map(limit),
            top_p: caps.top_p.as_ref().map(limit),
            presence_penalty: caps.presence_penalty.as_ref().map(limit),
            frequency_penalty: caps.frequency_penalty.as_ref().map(limit),
            stop_limit: caps
                .stop_limit
                .map(|value| i64::try_from(value).unwrap_or(i64::MAX)),
            verbosity: caps
                .verbosity
                .iter()
                .map(|level| verbosity_key(*level).to_owned())
                .collect(),
            text: caps.text,
            json: caps.json,
            json_schema: caps.json_schema,
        },
    }
}

fn limit(control: &contract::NumericControl) -> ModelSettingsLimit {
    let min = control.min.as_f64().unwrap_or(0.0);
    ModelSettingsLimit {
        min,
        max: control.max.as_f64().unwrap_or(min),
        default_hint: control.default_hint.as_ref().map(ToString::to_string),
    }
}

fn values_from(settings: &contract::ModelSettings) -> ModelSettingsValues {
    let (format, schema_name, schema) = match &settings.format {
        None => ("default", String::new(), String::new()),
        Some(contract::OutputFormat::Text) => ("text", String::new(), String::new()),
        Some(contract::OutputFormat::Json) => ("json", String::new(), String::new()),
        Some(contract::OutputFormat::JsonSchema { name, schema }) => (
            "schema",
            name.clone(),
            serde_json::to_string_pretty(schema).unwrap_or_default(),
        ),
    };
    ModelSettingsValues {
        max_output_tokens: settings
            .max_output_tokens
            .map(|value| value.to_string())
            .unwrap_or_default(),
        temperature: text_of(settings.temperature.as_ref()),
        top_p: text_of(settings.top_p.as_ref()),
        presence_penalty: text_of(settings.presence_penalty.as_ref()),
        frequency_penalty: text_of(settings.frequency_penalty.as_ref()),
        stops: settings
            .stop
            .as_ref()
            .map(|lines| lines.join("\n"))
            .unwrap_or_default(),
        verbosity: settings
            .verbosity
            .map(|level| verbosity_key(level).to_owned()),
        format: format.to_owned(),
        schema_name,
        schema,
    }
}

fn text_of(value: Option<&serde_json::Number>) -> String {
    value.map(ToString::to_string).unwrap_or_default()
}

/// Turns the form's text into settings. A blank field leaves the setting to the
/// provider; a typed 0 is a value.
fn settings_from_text(
    values: &ModelSettingsValues,
    retained: &contract::ModelSettings,
) -> Result<contract::ModelSettings, String> {
    if values.schema.len() > 16 * 1024 {
        return Err("Schema exceeds 16 KiB.".into());
    }
    let max_output_tokens = match values.max_output_tokens.trim() {
        "" => None,
        text => Some(
            text.parse::<u64>()
                .map_err(|_| "Output limit must be a positive whole number.".to_owned())?,
        ),
    };
    let format = match values.format.as_str() {
        "default" => None,
        "text" => Some(contract::OutputFormat::Text),
        "json" => Some(contract::OutputFormat::Json),
        "schema" => Some(contract::OutputFormat::JsonSchema {
            name: values.schema_name.clone(),
            schema: serde_json::from_str(&values.schema)
                .map_err(|_| "Invalid JSON schema.".to_owned())?,
        }),
        _ => return Err("Unsupported output format.".into()),
    };
    Ok(contract::ModelSettings {
        thinking_enabled: retained.thinking_enabled,
        thinking_budget_tokens: retained.thinking_budget_tokens,
        max_output_tokens,
        temperature: number(&values.temperature)?,
        top_p: number(&values.top_p)?,
        presence_penalty: number(&values.presence_penalty)?,
        frequency_penalty: number(&values.frequency_penalty)?,
        stop: (!values.stops.is_empty())
            .then(|| values.stops.split('\n').map(str::to_owned).collect()),
        verbosity: values
            .verbosity
            .as_deref()
            .map(verbosity_from_key)
            .transpose()?,
        format,
    })
}

fn number(text: &str) -> Result<Option<serde_json::Number>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let value: f64 = text
        .parse()
        .map_err(|_| "Enter a finite number.".to_owned())?;
    serde_json::Number::from_f64(value)
        .map(Some)
        .ok_or_else(|| "Enter a finite number.".to_owned())
}

fn verbosity_key(level: contract::Verbosity) -> &'static str {
    match level {
        contract::Verbosity::Low => "low",
        contract::Verbosity::Medium => "medium",
        contract::Verbosity::High => "high",
    }
}

fn verbosity_from_key(key: &str) -> Result<contract::Verbosity, String> {
    match key {
        "low" => Ok(contract::Verbosity::Low),
        "medium" => Ok(contract::Verbosity::Medium),
        "high" => Ok(contract::Verbosity::High),
        _ => Err("Unsupported verbosity.".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn loads_and_saves_the_selected_accounts_revision_for_the_same_model() {
        use crate::api::PhoneModelProtocol;
        use kanto_client::in_process::{InProcessBody, InProcessConnection};
        use serde_json::json;

        let connection = InProcessConnection::from_dispatch(|path, body, _| {
            let account = body
                .get("account_id")
                .or_else(|| body.pointer("/target/account_id"))
                .or_else(|| body.pointer("/request/target/account_id"))
                .and_then(|id| id.as_str())
                .unwrap();
            let revision = match account {
                "first" => 3,
                "second" => 9,
                _ => panic!("unexpected account"),
            };
            let target = json!({
                "provider_id": "openai", "account_id": account, "model_id": "same",
                "catalog_revision": revision, "chat_id": 7,
            });
            let reply = match path {
                "/api/provider/models" => json!({
                    "provider_id": "openai", "account_id": account, "revision": revision, "models": [{
                        "id": "same", "label": "Same", "protocol": "OpenAiResponses",
                        "operations": [], "supports_forced_tool_choice": false,
                        "capabilities": kanto_contracts::providers::catalog::ModelCapabilities::default(),
                        "cached_at": 0
                    }]
                }),
                _ => {
                    let save = path == "/api/app/model-settings/save";
                    assert_eq!(
                        if save {
                            &body["request"]["target"]
                        } else {
                            &body["target"]
                        },
                        &target
                    );
                    json!({
                        "target": target, "revision": if save { 2 } else { 1 },
                        "capabilities": contract::ModelSettingsCapabilities::default(),
                        "model_default": {}, "effective": {}
                    })
                }
            };
            let bytes = serde_json::to_vec(&reply).unwrap();
            Box::pin(async move { Ok(InProcessBody::from_bytes(bytes)) })
        });
        for (account, revision) in [("first", 3), ("second", 9)] {
            let page = load_for(
                &connection,
                PhoneModelSelection::Direct {
                    provider_id: "openai".into(),
                    account_id: account.into(),
                    model_id: "same".into(),
                    protocol: PhoneModelProtocol::OpenAiResponses,
                },
                Some(7),
            )
            .await
            .unwrap();
            assert_eq!(
                (
                    page.target.account_id.as_str(),
                    page.target.catalog_revision
                ),
                (account, revision)
            );
            save_for(
                &connection,
                ModelSettingsSave {
                    target: page.target,
                    revision: page.revision,
                    scope_model_default: false,
                    inherit: true,
                    values: page.effective,
                },
            )
            .await
            .unwrap();
        }
    }

    fn blank() -> ModelSettingsValues {
        ModelSettingsValues {
            max_output_tokens: String::new(),
            temperature: String::new(),
            top_p: String::new(),
            presence_penalty: String::new(),
            frequency_penalty: String::new(),
            stops: String::new(),
            verbosity: None,
            format: "default".to_owned(),
            schema_name: String::new(),
            schema: String::new(),
        }
    }

    #[test]
    fn pv2c_saved_thinking_survives_other_settings_edits() {
        for (thinking_enabled, thinking_budget_tokens) in
            [(Some(true), Some(2048)), (Some(false), None), (None, None)]
        {
            let retained = contract::ModelSettings {
                thinking_enabled,
                thinking_budget_tokens,
                ..Default::default()
            };
            let mut values = values_from(&retained);
            values.max_output_tokens = "42".into();
            let mut saved = retained.clone();
            saved.max_output_tokens = Some(42);
            assert_eq!(settings_from_text(&values, &retained).unwrap(), saved);
        }
    }

    #[test]
    fn blank_fields_leave_every_setting_to_the_provider() {
        assert_eq!(
            settings_from_text(&blank(), &contract::ModelSettings::default()).unwrap(),
            contract::ModelSettings::default()
        );
    }

    #[test]
    fn typed_zero_is_a_value_and_bad_numbers_are_refused() {
        let mut values = blank();
        values.temperature = "0".to_owned();
        let settings = settings_from_text(&values, &contract::ModelSettings::default()).unwrap();
        assert_eq!(settings.temperature.and_then(|n| n.as_f64()), Some(0.0));
        values.temperature = "NaN".to_owned();
        assert!(settings_from_text(&values, &contract::ModelSettings::default()).is_err());
        values.temperature = String::new();
        values.max_output_tokens = "1.5".to_owned();
        assert!(settings_from_text(&values, &contract::ModelSettings::default()).is_err());
    }
}

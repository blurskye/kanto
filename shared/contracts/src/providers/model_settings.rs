//! Advanced conversation controls. Absence means no explicit provider override.
//! Capabilities are adapter projections of an authenticated model, never UI fixtures.
use serde::{Deserialize, Serialize};
use serde_json::{Number, Value};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_budget_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presence_penalty: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frequency_penalty: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verbosity: Option<Verbosity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<OutputFormat>,
}
impl ModelSettings {
    pub fn with_inheritance(&self, defaults: &Self) -> Self {
        macro_rules! fields {
            ($($field:ident),* $(,)?) => {
                Self { $($field: self.$field.clone().or_else(|| defaults.$field.clone())),* }
            };
        }
        fields!(
            thinking_enabled,
            thinking_budget_tokens,
            max_output_tokens,
            temperature,
            top_p,
            presence_penalty,
            frequency_penalty,
            stop,
            verbosity,
            format,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verbosity {
    Low,
    Medium,
    High,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum OutputFormat {
    Text,
    Json,
    JsonSchema { name: String, schema: Value },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NumericControl {
    pub min: Number,
    pub max: Number,
    /// Authoritative default only. None is unknown, not zero.
    pub default_hint: Option<Number>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSettingsCapabilities {
    #[serde(default)]
    pub thinking_enabled: bool,
    #[serde(default)]
    pub thinking_budget_tokens: Option<NumericControl>,
    pub max_output_tokens: Option<u64>,
    pub temperature: Option<NumericControl>,
    pub top_p: Option<NumericControl>,
    pub presence_penalty: Option<NumericControl>,
    pub frequency_penalty: Option<NumericControl>,
    pub stop_limit: Option<usize>,
    pub verbosity: Vec<Verbosity>,
    pub text: bool,
    pub json: bool,
    pub json_schema: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelSettingsTarget {
    pub provider_id: String,
    pub account_id: String,
    pub model_id: String,
    /// None is the unsent draft: it inherits model defaults, no empty chat created.
    pub chat_id: Option<i64>,
    pub catalog_revision: i64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSettingsView {
    pub target: ModelSettingsTarget,
    pub revision: i64,
    pub capabilities: ModelSettingsCapabilities,
    /// Own saved values only, not inherited values.
    pub model_default: ModelSettings,
    #[serde(default)]
    pub inheritance: ModelSettingsInheritance,
    /// None inherits; Some(empty) explicitly requests provider defaults.
    pub chat_override: Option<ModelSettings>,
    pub effective: ModelSettings,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSettingsInheritance {
    pub account_revision: i64,
    pub account_defaults: ModelSettings,
    /// False means no override. True + empty model_default means an explicit reset.
    pub model_has_override: bool,
    pub effective_model_default: ModelSettings,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountModelSettingsTarget {
    pub provider_id: String,
    pub account_id: String,
    pub catalog_revision: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountModelSettingsView {
    pub target: AccountModelSettingsTarget,
    pub revision: i64,
    pub settings: ModelSettings,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveAccountModelSettings {
    pub target: AccountModelSettingsTarget,
    pub expected_revision: i64,
    /// The account's own document, not effective settings from any model.
    pub settings: ModelSettings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingsScope {
    ModelDefault,
    Chat,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveModelSettings {
    pub target: ModelSettingsTarget,
    pub expected_revision: i64,
    pub scope: SettingsScope,
    /// Null removes the override. Empty is explicit provider defaults.
    pub settings: Option<ModelSettings>,
}

impl ModelSettingsCapabilities {
    pub fn validate(&self, settings: &ModelSettings) -> Result<(), String> {
        if settings.thinking_enabled.is_some() && !self.thinking_enabled {
            return Err("Thinking switch is not supported.".into());
        }
        if let Some(value) = settings.thinking_budget_tokens {
            if settings.thinking_enabled == Some(false)
                || !self.thinking_budget_tokens.as_ref().is_some_and(|c| {
                    c.min
                        .as_u64()
                        .zip(c.max.as_u64())
                        .is_some_and(|(min, max)| value >= min && value <= max)
                })
            {
                return Err("Thinking budget is outside the model limit.".into());
            }
        }
        if let Some(value) = settings.max_output_tokens {
            if !self
                .max_output_tokens
                .is_some_and(|max| value > 0 && value <= max)
            {
                return Err("Output limit is unsupported or outside the model limit.".into());
            }
        }
        for (label, value, control) in [
            ("Temperature", &settings.temperature, &self.temperature),
            ("Top P", &settings.top_p, &self.top_p),
            (
                "Presence penalty",
                &settings.presence_penalty,
                &self.presence_penalty,
            ),
            (
                "Frequency penalty",
                &settings.frequency_penalty,
                &self.frequency_penalty,
            ),
        ] {
            if let Some(value) = value {
                let valid = control.as_ref().is_some_and(|c| {
                    match (value.as_f64(), c.min.as_f64(), c.max.as_f64()) {
                        (Some(v), Some(min), Some(max)) => v.is_finite() && v >= min && v <= max,
                        _ => false,
                    }
                });
                if !valid {
                    return Err(format!("{label} is unsupported or outside its bounds."));
                }
            }
        }
        if settings.temperature.is_some() && settings.top_p.is_some() {
            return Err("Set Temperature or Top P, not both.".into());
        }
        if let Some(stops) = &settings.stop {
            if !self.stop_limit.is_some_and(|limit| stops.len() <= limit)
                || stops
                    .iter()
                    .any(|s| s.is_empty() || s.len() > 256 || s.contains('\0'))
                || stops
                    .iter()
                    .enumerate()
                    .any(|(i, s)| stops[..i].contains(s))
            {
                return Err("Stop sequences are unsupported or invalid (256 bytes each).".into());
            }
        }
        if settings
            .verbosity
            .is_some_and(|v| !self.verbosity.contains(&v))
        {
            return Err("Verbosity is unsupported.".into());
        }
        match &settings.format {
            Some(OutputFormat::Text) if !self.text => {
                return Err("Text format is unsupported.".into())
            }
            Some(OutputFormat::Json) if !self.json => {
                return Err("JSON format is unsupported.".into())
            }
            Some(OutputFormat::JsonSchema { name, schema }) => {
                if !self.json_schema {
                    return Err("JSON schema output is unsupported.".into());
                }
                if name.is_empty()
                    || name.len() > 64
                    || !name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
                    || serde_json::to_vec(schema)
                        .map_err(|_| "Invalid schema.")?
                        .len()
                        > 16 * 1024
                {
                    return Err("Schema name/data exceeds its bounds.".into());
                }
                validate_schema(schema, 0)?;
            }
            _ => {}
        }
        Ok(())
    }
}
// A deliberately bounded strict object-schema subset. References are never fetched.
// Reject unimplemented schema constructs rather than promising arbitrary JSON Schema.
fn validate_schema(value: &Value, depth: usize) -> Result<(), String> {
    let fail = || {
        "Schema must use the supported strict object/primitive subset (no references).".to_owned()
    };
    if depth > 16 {
        return Err(fail());
    }
    let object = value.as_object().ok_or_else(fail)?;
    if object.keys().any(|key| {
        ![
            "type",
            "properties",
            "required",
            "additionalProperties",
            "items",
            "enum",
            "description",
        ]
        .contains(&key.as_str())
    }) {
        return Err(fail());
    }
    let kind = object
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(fail)?;
    if depth == 0 && kind != "object" {
        return Err(fail());
    }
    if (kind != "object"
        && ["properties", "required", "additionalProperties"]
            .iter()
            .any(|k| object.contains_key(*k)))
        || (kind != "array" && object.contains_key("items"))
    {
        return Err(fail());
    }
    match kind {
        "object" => {
            let props = object
                .get("properties")
                .and_then(Value::as_object)
                .ok_or_else(fail)?;
            let required = object
                .get("required")
                .and_then(Value::as_array)
                .ok_or_else(fail)?;
            if props.len() > 128
                || object.get("additionalProperties") != Some(&Value::Bool(false))
                || required.len() != props.len()
                || required.iter().enumerate().any(|(i, k)| {
                    k.as_str().is_none_or(|k| !props.contains_key(k)) || required[..i].contains(k)
                })
            {
                return Err(fail());
            }
            for child in props.values() {
                validate_schema(child, depth + 1)?;
            }
        }
        "array" => validate_schema(object.get("items").ok_or_else(fail)?, depth + 1)?,
        "string" | "number" | "integer" | "boolean" | "null" => {}
        _ => return Err(fail()),
    }
    if object.get("description").is_some_and(|v| !v.is_string())
        || object.get("enum").is_some_and(|v| {
            v.as_array().is_none_or(|a| {
                a.is_empty()
                    || a.len() > 128
                    || a.iter().any(|v| match kind {
                        "string" => !v.is_string(),
                        "number" => !v.is_number(),
                        "integer" => !(v.is_i64() || v.is_u64()),
                        "boolean" => !v.is_boolean(),
                        "null" => !v.is_null(),
                        _ => true,
                    })
            })
        })
    {
        return Err(fail());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thinking_controls_validate_switches_and_token_bounds() {
        let caps = ModelSettingsCapabilities {
            thinking_enabled: true,
            thinking_budget_tokens: Some(NumericControl {
                min: 1024.into(),
                max: 8192.into(),
                default_hint: None,
            }),
            ..Default::default()
        };
        let settings = ModelSettings {
            thinking_budget_tokens: Some(2048),
            ..Default::default()
        };
        assert!(caps.validate(&settings).is_ok());
        assert_eq!(
            serde_json::from_value::<ModelSettings>(serde_json::to_value(&settings).unwrap())
                .unwrap(),
            settings
        );
        for value in [0, 1023, 8193] {
            assert!(caps
                .validate(&ModelSettings {
                    thinking_budget_tokens: Some(value),
                    ..Default::default()
                })
                .is_err());
        }
        assert!(caps
            .validate(&ModelSettings {
                thinking_enabled: Some(false),
                ..settings
            })
            .is_err());
    }

    #[test]
    fn absent_is_not_zero_and_unknown_fields_fail_closed() {
        let caps = ModelSettingsCapabilities::default();
        assert!(caps.validate(&ModelSettings::default()).is_ok());
        assert!(caps
            .validate(&ModelSettings {
                temperature: Some(0.into()),
                ..Default::default()
            })
            .is_err());
        assert!(serde_json::from_str::<ModelSettings>(r#"{"seed":42}"#).is_err());
        assert_eq!(
            serde_json::to_string(&ModelSettings::default()).unwrap(),
            "{}"
        );
    }
    #[test]
    fn bounded_values_and_strict_schema() {
        let caps = ModelSettingsCapabilities {
            max_output_tokens: Some(100),
            json_schema: true,
            temperature: Some(NumericControl {
                min: 0.into(),
                max: 2.into(),
                default_hint: None,
            }),
            ..Default::default()
        };
        assert!(caps
            .validate(&ModelSettings {
                max_output_tokens: Some(101),
                ..Default::default()
            })
            .is_err());
        assert!(caps
            .validate(&ModelSettings {
                temperature: Some(0.into()),
                ..Default::default()
            })
            .is_ok());
        let mut value = ModelSettings {
            format: Some(OutputFormat::JsonSchema {
                name: "answer".into(),
                schema: serde_json::json!({"type":"object","properties":{},"required":[],"additionalProperties":false}),
            }),
            ..Default::default()
        };
        assert!(caps.validate(&value).is_ok());
        value.format = Some(OutputFormat::JsonSchema {
            name: "answer".into(),
            schema: serde_json::json!({"$ref":"https://example.test/schema"}),
        });
        assert!(caps.validate(&value).is_err());
    }
}

//! The advanced settings form's state, as text the way its fields show it. The form
//! edits a `Draft`; `settings` turns it into what a save sends, with the checks and
//! messages the web's form uses.

use kanto_contracts::providers::model_settings::{
    ModelSettings, ModelSettingsCapabilities, ModelSettingsView, NumericControl, OutputFormat,
    Verbosity,
};
use serde_json::Number;

pub(super) const CHECK_FORMAT: &str = "That output format isn't valid.";
const NOT_FINITE: &str = "Enter a finite number.";
const SCHEMA_LIMIT: usize = 16 * 1024;

/// A field that holds text. Each one has an input in the form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    /// Output limit, temperature, top P, presence penalty and frequency penalty, in
    /// that order.
    Number(usize),
    SchemaName,
    Schema,
    Stops,
}

/// The output format. `Default` sends no format.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Format {
    #[default]
    Default,
    Text,
    Json,
    Schema,
}

/// What the form shows and edits. Numbers and stops stay text until a save reads them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    thinking_enabled: Option<bool>,
    thinking_budget_tokens: Option<u64>,
    /// Editing the model's default (true) or this chat's settings (false).
    pub scope_default: bool,
    /// A chat that uses the saved model default has no override of its own.
    pub inherit: bool,
    pub numbers: [String; 5],
    /// Stop sequences, one per line.
    pub stops: String,
    pub verbosity: Option<Verbosity>,
    pub format: Format,
    pub schema_name: String,
    pub schema: String,
}

impl Draft {
    /// The form's starting point. A chat without an id has no settings of its own yet,
    /// so it edits the model default. A saved chat shows its effective settings and
    /// inherits the model default until it is changed.
    pub fn new(view: &ModelSettingsView) -> Self {
        let scope_default = view.target.chat_id.is_none();
        let mut draft = Self {
            scope_default,
            inherit: view.chat_override.is_none(),
            ..Self::default()
        };
        draft.load(if scope_default {
            &view.model_default
        } else {
            &view.effective
        });
        draft
    }

    pub fn text(&self, field: Field) -> &str {
        match field {
            Field::Number(index) => self.numbers[index].as_str(),
            Field::SchemaName => self.schema_name.as_str(),
            Field::Schema => self.schema.as_str(),
            Field::Stops => self.stops.as_str(),
        }
    }

    pub fn set_text(&mut self, field: Field, text: String) {
        match field {
            Field::Number(index) => self.numbers[index] = text,
            Field::SchemaName => self.schema_name = text,
            Field::Schema => self.schema = text,
            Field::Stops => self.stops = text,
        }
    }

    /// Show `value` in the fields. An unset value leaves its field empty.
    pub fn load(&mut self, value: &ModelSettings) {
        self.thinking_enabled = value.thinking_enabled;
        self.thinking_budget_tokens = value.thinking_budget_tokens;
        self.numbers = [
            value
                .max_output_tokens
                .map(|v| v.to_string())
                .unwrap_or_default(),
            value
                .temperature
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_default(),
            value
                .top_p
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_default(),
            value
                .presence_penalty
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_default(),
            value
                .frequency_penalty
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_default(),
        ];
        self.stops = value
            .stop
            .as_ref()
            .map(|lines| lines.join("\n"))
            .unwrap_or_default();
        self.verbosity = value.verbosity;
        self.schema_name.clear();
        self.schema.clear();
        self.format = match &value.format {
            None => Format::Default,
            Some(OutputFormat::Text) => Format::Text,
            Some(OutputFormat::Json) => Format::Json,
            Some(OutputFormat::JsonSchema { name, schema }) => {
                self.schema_name = name.clone();
                self.schema = serde_json::to_string_pretty(schema).unwrap_or_default();
                Format::Schema
            }
        };
    }

    /// The settings a save sends. `Ok(None)` removes this chat's override, which is what
    /// an inheriting chat saves.
    pub fn settings(
        &self,
        caps: &ModelSettingsCapabilities,
    ) -> Result<Option<ModelSettings>, String> {
        if !self.scope_default && self.inherit {
            return Ok(None);
        }
        let number = |index: usize| -> Result<Option<Number>, String> {
            let text = self.numbers[index].trim();
            if text.is_empty() {
                return Ok(None);
            }
            let value: f64 = text.parse().map_err(|_| NOT_FINITE.to_owned())?;
            Number::from_f64(value)
                .map(Some)
                .ok_or_else(|| NOT_FINITE.to_owned())
        };
        let output_limit = self.numbers[0].trim();
        let max_output_tokens = if output_limit.is_empty() {
            None
        } else {
            Some(
                output_limit
                    .parse::<u64>()
                    .map_err(|_| "Output limit must be a positive whole number.".to_owned())?,
            )
        };
        if self.schema.len() > SCHEMA_LIMIT {
            return Err(CHECK_FORMAT.to_owned());
        }
        let format = match self.format {
            Format::Default => None,
            Format::Text => Some(OutputFormat::Text),
            Format::Json => Some(OutputFormat::Json),
            Format::Schema => Some(OutputFormat::JsonSchema {
                name: self.schema_name.clone(),
                schema: serde_json::from_str(&self.schema).map_err(|_| CHECK_FORMAT.to_owned())?,
            }),
        };
        let value = ModelSettings {
            thinking_enabled: self.thinking_enabled,
            thinking_budget_tokens: self.thinking_budget_tokens,
            max_output_tokens,
            temperature: number(1)?,
            top_p: number(2)?,
            presence_penalty: number(3)?,
            frequency_penalty: number(4)?,
            verbosity: self.verbosity,
            format,
            stop: (!self.stops.is_empty())
                .then(|| self.stops.split('\n').map(str::to_owned).collect()),
        };
        caps.validate(&value)?;
        Ok(Some(value))
    }
}

/// The numeric controls the model offers, in form order. The output limit runs from 1
/// to the model's maximum and has no provider default to show.
pub fn number_controls(caps: &ModelSettingsCapabilities) -> [Option<NumericControl>; 5] {
    [
        caps.max_output_tokens.map(|max| NumericControl {
            min: 1.into(),
            max: max.into(),
            default_hint: None,
        }),
        caps.temperature.clone(),
        caps.top_p.clone(),
        caps.presence_penalty.clone(),
        caps.frequency_penalty.clone(),
    ]
}

/// Whether the model offers any setting the form shows.
pub fn offers_settings(caps: &ModelSettingsCapabilities) -> bool {
    number_controls(caps).iter().any(Option::is_some)
        || !caps.verbosity.is_empty()
        || caps.stop_limit.is_some()
        || caps.text
        || caps.json
        || caps.json_schema
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_contracts::providers::model_settings::ModelSettingsTarget;

    fn caps() -> ModelSettingsCapabilities {
        ModelSettingsCapabilities {
            max_output_tokens: Some(100),
            temperature: Some(NumericControl {
                min: 0.into(),
                max: 2.into(),
                default_hint: Some(1.into()),
            }),
            stop_limit: Some(2),
            verbosity: vec![Verbosity::Low],
            text: true,
            json: true,
            json_schema: true,
            ..Default::default()
        }
    }

    fn view(chat_id: Option<i64>) -> ModelSettingsView {
        ModelSettingsView {
            target: ModelSettingsTarget {
                provider_id: "openai".into(),
                account_id: "account".into(),
                model_id: "model".into(),
                chat_id,
                catalog_revision: 1,
            },
            revision: 0,
            capabilities: caps(),
            model_default: ModelSettings {
                max_output_tokens: Some(50),
                ..Default::default()
            },
            inheritance: Default::default(),
            chat_override: None,
            effective: ModelSettings {
                max_output_tokens: Some(70),
                ..Default::default()
            },
        }
    }

    #[test]
    fn pv2c_saved_thinking_survives_other_settings_edits() {
        let caps = ModelSettingsCapabilities {
            max_output_tokens: Some(100),
            thinking_enabled: true,
            thinking_budget_tokens: Some(NumericControl {
                min: 1.into(),
                max: 8192.into(),
                default_hint: None,
            }),
            ..Default::default()
        };
        let mut draft = Draft {
            scope_default: true,
            ..Default::default()
        };
        for (thinking_enabled, thinking_budget_tokens) in
            [(Some(true), Some(2048)), (Some(false), None), (None, None)]
        {
            let mut saved = ModelSettings {
                thinking_enabled,
                thinking_budget_tokens,
                ..Default::default()
            };
            draft.load(&saved);
            draft.numbers[0] = "42".into();
            saved.max_output_tokens = Some(42);
            assert_eq!(draft.settings(&caps).unwrap(), Some(saved));
        }
    }

    #[test]
    fn unset_numbers_send_nothing_and_zero_is_explicit() {
        let mut draft = Draft {
            scope_default: true,
            ..Draft::default()
        };
        assert_eq!(draft.settings(&caps()), Ok(Some(ModelSettings::default())));
        draft.numbers[1] = "0".into();
        let value = draft.settings(&caps()).unwrap().unwrap();
        assert_eq!(
            value.temperature.as_ref().and_then(|n| n.as_f64()),
            Some(0.0)
        );
    }

    #[test]
    fn inheriting_chat_sends_no_override() {
        let draft = Draft {
            scope_default: false,
            inherit: true,
            ..Draft::default()
        };
        assert_eq!(draft.settings(&caps()), Ok(None));
    }

    #[test]
    fn invalid_values_fail_with_the_form_messages() {
        for (index, text, message) in [
            (
                0,
                "101",
                "Output limit is unsupported or outside the model limit.",
            ),
            (0, "1.5", "Output limit must be a positive whole number."),
            (1, "NaN", "Enter a finite number."),
            (1, "3", "Temperature is unsupported or outside its bounds."),
        ] {
            let mut draft = Draft {
                scope_default: true,
                ..Draft::default()
            };
            draft.numbers[index] = text.into();
            assert_eq!(draft.settings(&caps()), Err(message.to_owned()));
        }
    }

    #[test]
    fn stop_lines_and_verbosity_follow_the_model_limits() {
        let mut draft = Draft {
            scope_default: true,
            stops: "a\nb".into(),
            verbosity: Some(Verbosity::Low),
            ..Draft::default()
        };
        let value = draft.settings(&caps()).unwrap().unwrap();
        assert_eq!(value.stop, Some(vec!["a".to_owned(), "b".to_owned()]));
        assert_eq!(value.verbosity, Some(Verbosity::Low));
        draft.stops = "a\nb\nc".into();
        assert!(draft.settings(&caps()).is_err());
        draft.stops = String::new();
        draft.verbosity = Some(Verbosity::High);
        assert_eq!(
            draft.settings(&caps()),
            Err("Verbosity is unsupported.".to_owned())
        );
    }

    #[test]
    fn new_chat_edits_the_model_default_and_saved_chat_inherits_it() {
        let new_chat = Draft::new(&view(None));
        assert!(new_chat.scope_default);
        assert_eq!(new_chat.numbers[0], "50");
        let saved = Draft::new(&view(Some(7)));
        assert!(!saved.scope_default && saved.inherit);
        assert_eq!(saved.numbers[0], "70");
    }

    #[test]
    fn bad_schema_points_back_to_the_output_format() {
        let mut draft = Draft {
            scope_default: true,
            format: Format::Schema,
            ..Draft::default()
        };
        for schema in ["{".to_owned(), "x".repeat(SCHEMA_LIMIT + 1)] {
            draft.schema = schema;
            assert_eq!(
                draft.settings(&caps()),
                Err("That output format isn't valid.".to_owned())
            );
        }
    }

    #[test]
    fn schema_text_round_trips_through_the_form() {
        let schema = serde_json::json!({
            "type": "object",
            "properties": {"answer": {"type": "string"}},
            "required": ["answer"],
            "additionalProperties": false
        });
        let value = ModelSettings {
            format: Some(OutputFormat::JsonSchema {
                name: "answer".into(),
                schema,
            }),
            ..Default::default()
        };
        let mut draft = Draft::default();
        draft.load(&value);
        assert_eq!(draft.format, Format::Schema);
        assert_eq!(draft.schema_name, "answer");
        assert_eq!(draft.settings(&caps()), Ok(Some(value)));
    }
}

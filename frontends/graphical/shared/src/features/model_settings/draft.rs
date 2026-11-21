//! Cancel-safe local form state. Numeric display hints never populate values.
use kanto_contracts::providers::model_settings::*;
use serde_json::Number;

#[derive(Clone, Default, PartialEq)]
pub(super) struct Draft {
    thinking_enabled: Option<bool>,
    thinking_budget_tokens: Option<u64>,
    pub scope_default: bool,
    pub inherit: bool,
    pub numbers: [String; 5],
    pub stops: String,
    pub verbosity: Option<Verbosity>,
    pub format: usize,
    pub schema_name: String,
    pub schema: String,
    pub composing: bool,
    pub pending: bool,
    pub error: Option<String>,
}
impl Draft {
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
            .map(|v| serde_json::to_string(v).expect("stop strings serialize"))
            .unwrap_or_default();
        self.verbosity = value.verbosity;
        self.schema_name.clear();
        self.schema.clear();
        self.format = match &value.format {
            None => 0,
            Some(OutputFormat::Text) => 1,
            Some(OutputFormat::Json) => 2,
            Some(OutputFormat::JsonSchema { name, schema }) => {
                self.schema_name = name.clone();
                self.schema = serde_json::to_string_pretty(schema).unwrap_or_default();
                3
            }
        };
        self.error = None;
    }
    pub fn new(view: &ModelSettingsView) -> Self {
        let mut draft = Self {
            scope_default: view.target.chat_id.is_none(),
            inherit: view.chat_override.is_none(),
            ..Default::default()
        };
        draft.load(if draft.scope_default {
            &view.model_default
        } else {
            &view.effective
        });
        draft
    }
    pub fn settings(
        &self,
        caps: &ModelSettingsCapabilities,
    ) -> Result<Option<ModelSettings>, String> {
        if !self.scope_default && self.inherit {
            return Ok(None);
        }
        let number = |i: usize| -> Result<Option<Number>, String> {
            if self.numbers[i].trim().is_empty() {
                return Ok(None);
            }
            let value: f64 = self.numbers[i]
                .trim()
                .parse()
                .map_err(|_| "Enter a finite number.".to_owned())?;
            Number::from_f64(value)
                .map(Some)
                .ok_or_else(|| "Enter a finite number.".into())
        };
        let max_output_tokens = if self.numbers[0].trim().is_empty() {
            None
        } else {
            Some(
                self.numbers[0]
                    .trim()
                    .parse::<u64>()
                    .map_err(|_| "Output limit must be a positive whole number.".to_owned())?,
            )
        };
        if self.schema.len() > 16 * 1024 {
            return Err("Schema exceeds 16 KiB.".into());
        }
        let format = match self.format {
            0 => None,
            1 => Some(OutputFormat::Text),
            2 => Some(OutputFormat::Json),
            3 => Some(OutputFormat::JsonSchema {
                name: self.schema_name.clone(),
                schema: serde_json::from_str(&self.schema)
                    .map_err(|_| "Invalid JSON schema.".to_owned())?,
            }),
            _ => return Err("Unsupported output format.".into()),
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
            stop: if self.stops.trim().is_empty() {
                None
            } else {
                Some(
                    serde_json::from_str::<Vec<String>>(&self.stops).map_err(|_| {
                        "Enter stop sequences as a JSON array of strings.".to_owned()
                    })?,
                )
            },
        };
        caps.validate(&value)?;
        Ok(Some(value))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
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
    fn stop_sequences_round_trip_exact_bytes_after_an_unrelated_edit() {
        let caps = ModelSettingsCapabilities {
            stop_limit: Some(4),
            max_output_tokens: Some(100),
            ..Default::default()
        };
        for stops in [
            vec!["END\nBLOCK"],
            vec!["\n\n"],
            vec!["END\r\nNEXT", "\n", "quote\"\\"],
        ] {
            let value = ModelSettings {
                stop: Some(stops.into_iter().map(str::to_owned).collect()),
                ..Default::default()
            };
            let mut draft = Draft {
                scope_default: true,
                ..Default::default()
            };
            draft.load(&value);
            draft.numbers[0] = "42".into();
            let saved = draft.settings(&caps).unwrap().unwrap();
            assert_eq!(saved.stop, value.stop);
            assert_eq!(saved.max_output_tokens, Some(42));
        }
    }

    #[test]
    fn hint_is_not_override_zero_is_explicit_and_reset_stays_explicit() {
        let caps = ModelSettingsCapabilities {
            temperature: Some(NumericControl {
                min: 0.into(),
                max: 2.into(),
                default_hint: Some(1.into()),
            }),
            ..Default::default()
        };
        let mut draft = Draft {
            scope_default: true,
            ..Default::default()
        };
        assert_eq!(
            draft.settings(&caps).unwrap(),
            Some(ModelSettings::default())
        );
        draft.numbers[1] = "0".into();
        assert_eq!(
            draft
                .settings(&caps)
                .unwrap()
                .unwrap()
                .temperature
                .unwrap()
                .as_f64(),
            Some(0.0)
        );
        draft.load(&ModelSettings::default());
        assert_eq!(
            draft.settings(&caps).unwrap(),
            Some(ModelSettings::default())
        );
        draft.scope_default = false;
        draft.inherit = true;
        assert_eq!(draft.settings(&caps).unwrap(), None);
    }
    #[test]
    fn invalid_numeric_text_is_not_clamped_by_slider_preview() {
        let caps = ModelSettingsCapabilities {
            max_output_tokens: Some(100),
            ..Default::default()
        };
        let mut draft = Draft {
            scope_default: true,
            ..Default::default()
        };
        for text in ["101", "1.5", "NaN", "0"] {
            draft.numbers[0] = text.into();
            assert!(draft.settings(&caps).is_err());
            assert_eq!(draft.numbers[0], text);
        }
    }
}

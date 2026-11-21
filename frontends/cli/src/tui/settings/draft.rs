//! Local text intent only; descriptor validation remains in the shared contract.
use kanto_contracts::providers::model_settings::*;
use serde_json::Number;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Field {
    Output,
    Temperature,
    TopP,
    Presence,
    Frequency,
    Stop,
    Verbosity,
    Format,
    SchemaName,
    Schema,
}
impl Field {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Output => "Output limit",
            Self::Temperature => "Temperature",
            Self::TopP => "Top P",
            Self::Presence => "Presence penalty",
            Self::Frequency => "Frequency penalty",
            Self::Stop => "Stop sequences",
            Self::Verbosity => "Verbosity",
            Self::Format => "Output format",
            Self::SchemaName => "Schema name",
            Self::Schema => "JSON schema",
        }
    }
    pub(super) fn index(self) -> usize {
        self as usize
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Draft {
    thinking_enabled: Option<bool>,
    thinking_budget_tokens: Option<u64>,
    pub(super) inherit: bool,
    pub(super) values: [String; 10],
}
impl Draft {
    pub(super) fn from_settings(settings: &ModelSettings, inherit: bool) -> Self {
        Self {
            thinking_enabled: settings.thinking_enabled,
            thinking_budget_tokens: settings.thinking_budget_tokens,
            inherit,
            values: [
                settings
                    .max_output_tokens
                    .map(|n| n.to_string())
                    .unwrap_or_default(),
                settings
                    .temperature
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_default(),
                settings
                    .top_p
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_default(),
                settings
                    .presence_penalty
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_default(),
                settings
                    .frequency_penalty
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_default(),
                settings
                    .stop
                    .as_ref()
                    .map(|stops| serde_json::to_string(stops).expect("stop strings serialize"))
                    .unwrap_or_default(),
                settings.verbosity.map(verbosity).unwrap_or_default().into(),
                match &settings.format {
                    None => "",
                    Some(OutputFormat::Text) => "text",
                    Some(OutputFormat::Json) => "json",
                    Some(OutputFormat::JsonSchema { .. }) => "schema",
                }
                .into(),
                match &settings.format {
                    Some(OutputFormat::JsonSchema { name, .. }) => name.clone(),
                    _ => String::new(),
                },
                match &settings.format {
                    Some(OutputFormat::JsonSchema { schema, .. }) => {
                        serde_json::to_string_pretty(schema).unwrap_or_default()
                    }
                    _ => String::new(),
                },
            ],
        }
    }
    pub(super) fn empty() -> Self {
        Self::from_settings(&ModelSettings::default(), false)
    }
    pub(super) fn settings(
        &self,
        caps: &ModelSettingsCapabilities,
    ) -> Result<Option<ModelSettings>, String> {
        if self.inherit {
            return Ok(None);
        }
        let number = |field: Field| -> Result<Option<Number>, String> {
            let raw = self.values[field.index()].trim();
            if raw.is_empty() {
                return Ok(None);
            }
            // Parse JSON numbers without floating-point coercion or clamping.
            serde_json::from_str::<Number>(raw)
                .map(Some)
                .map_err(|_| format!("{}: Use a number in the shown range.", field.label()))
        };
        let output = self.values[Field::Output.index()].trim();
        let max_output_tokens = if output.is_empty() {
            None
        } else {
            Some(
                output
                    .parse::<u64>()
                    .map_err(|_| "Output limit: Use a number in the shown range.")?,
            )
        };
        let verbosity = match self.values[Field::Verbosity.index()].as_str() {
            "" => None,
            "low" => Some(Verbosity::Low),
            "medium" => Some(Verbosity::Medium),
            "high" => Some(Verbosity::High),
            _ => return Err("Verbosity: Choose a supported value.".into()),
        };
        let format = match self.values[Field::Format.index()].as_str() {
            "" => None,
            "text" => Some(OutputFormat::Text),
            "json" => Some(OutputFormat::Json),
            "schema" => {
                let schema = &self.values[Field::Schema.index()];
                Some(OutputFormat::JsonSchema {
                    name: self.values[Field::SchemaName.index()].clone(),
                    schema: serde_json::from_str(schema).map_err(|_| "Check the schema text.")?,
                })
            }
            _ => return Err("Output format: Choose a supported value.".into()),
        };
        let stops = &self.values[Field::Stop.index()];
        let value = ModelSettings {
            thinking_enabled: self.thinking_enabled,
            thinking_budget_tokens: self.thinking_budget_tokens,
            max_output_tokens,
            temperature: number(Field::Temperature)?,
            top_p: number(Field::TopP)?,
            presence_penalty: number(Field::Presence)?,
            frequency_penalty: number(Field::Frequency)?,
            verbosity,
            format,
            stop: if stops.is_empty() {
                None
            } else {
                Some(
                    serde_json::from_str::<Vec<String>>(stops)
                        .map_err(|_| "Check the stop phrases.")?,
                )
            },
        };
        caps.validate(&value).map_err(|error| {
            // Keep contract enforcement, but never show its implementation wording.
            for (field, supported) in [
                (Field::Output, caps.max_output_tokens.is_some()),
                (Field::Temperature, caps.temperature.is_some()),
                (Field::TopP, caps.top_p.is_some()),
                (Field::Presence, caps.presence_penalty.is_some()),
                (Field::Frequency, caps.frequency_penalty.is_some()),
            ] {
                if error.starts_with(field.label()) {
                    let instruction = if supported {
                        "Use a number in the shown range."
                    } else {
                        "Choose a supported value."
                    };
                    return format!("{}: {instruction}", field.label());
                }
            }
            match error.as_str() {
                "Set Temperature or Top P, not both." => error,
                "Verbosity is unsupported." => "Verbosity: Choose a supported value.".into(),
                "Text format is unsupported."
                | "JSON format is unsupported."
                | "JSON schema output is unsupported." => {
                    "Output format: Choose a supported value.".into()
                }
                "Stop sequences are unsupported or invalid (256 bytes each)." => {
                    "Check the stop phrases.".into()
                }
                "Schema name/data exceeds its bounds." => "Shorten the schema name or text.".into(),
                _ => "Choose a supported value.".into(),
            }
        })?;
        Ok(Some(value))
    }
    pub(super) fn reset(&mut self, field: Field) {
        self.inherit = false;
        self.values[field.index()].clear();
        if field == Field::Format {
            self.values[Field::SchemaName.index()].clear();
            self.values[Field::Schema.index()].clear();
        }
    }
}
pub(super) fn verbosity(value: Verbosity) -> &'static str {
    match value {
        Verbosity::Low => "low",
        Verbosity::Medium => "medium",
        Verbosity::High => "high",
    }
}
pub(super) fn fields(caps: &ModelSettingsCapabilities, draft: &Draft) -> Vec<Field> {
    let mut result = Vec::new();
    for (field, supported) in [
        (Field::Output, caps.max_output_tokens.is_some()),
        (Field::Temperature, caps.temperature.is_some()),
        (Field::TopP, caps.top_p.is_some()),
        (Field::Presence, caps.presence_penalty.is_some()),
        (Field::Frequency, caps.frequency_penalty.is_some()),
        (Field::Stop, caps.stop_limit.is_some()),
        (Field::Verbosity, !caps.verbosity.is_empty()),
        (Field::Format, caps.text || caps.json || caps.json_schema),
    ] {
        // Capability removal must not hide an old explicit value from reset.
        if supported || !draft.values[field.index()].is_empty() {
            result.push(field);
        }
    }
    if draft.values[Field::Format.index()] == "schema" {
        result.extend([Field::SchemaName, Field::Schema]);
    }
    result
}
pub(super) fn choices(field: Field, caps: &ModelSettingsCapabilities) -> Option<Vec<&'static str>> {
    let mut values = vec![""];
    match field {
        Field::Verbosity => values.extend(caps.verbosity.iter().copied().map(verbosity)),
        Field::Format => {
            if caps.text {
                values.push("text");
            }
            if caps.json {
                values.push("json");
            }
            if caps.json_schema {
                values.push("schema");
            }
        }
        _ => return None,
    }
    values.dedup();
    Some(values)
}
pub(super) fn detail(field: Field, caps: &ModelSettingsCapabilities) -> String {
    let numeric = match field {
        Field::Temperature => &caps.temperature,
        Field::TopP => &caps.top_p,
        Field::Presence => &caps.presence_penalty,
        Field::Frequency => &caps.frequency_penalty,
        _ => &None,
    };
    if let Some(control) = numeric {
        return format!(
            "{}–{}{}",
            control.min,
            control.max,
            control
                .default_hint
                .as_ref()
                .map_or_else(String::new, |n| format!(" · Default: {n}"))
        );
    }
    match field {
        Field::Output => caps.max_output_tokens.map_or_else(
            || "Not supported; reset the saved value".into(),
            |max| format!("1–{max} tokens"),
        ),
        Field::Stop => caps.stop_limit.map_or_else(
            || "Not supported; reset the saved value".into(),
            |limit| {
                format!(
                    "JSON array of up to {limit} strings · 256 bytes each · use \\n for newlines"
                )
            },
        ),
        Field::Verbosity | Field::Format => choices(field, caps)
            .unwrap()
            .iter()
            .map(|s| if s.is_empty() { "Default" } else { s })
            .collect::<Vec<_>>()
            .join(" / "),
        Field::SchemaName => "Name: ASCII letters, digits, _ or - · at most 64 bytes".into(),
        Field::Schema => "JSON schema · up to 16 KiB · no external references".into(),
        _ => "Not supported; reset the saved value".into(),
    }
}

//! Adapter-supported controls and protocol lowering. An OpenAI-compatible URL
//! alone never establishes sampling support; reply caps use adapter declarations.
use crate::providers::{Model, ModelProtocol};
use kanto_contracts::providers::model_settings::*;
use serde_json::{json, Value};

/// Concrete switches and budgets declared by the route's adapter, not efforts.
#[derive(Clone, Copy)]
pub enum ThinkingToggle {
    Type,
    Zai,
    EnableThinking,
    Template(&'static str),
    TemplateGlm,
    TemplateMode,
    ReasoningEnabled,
    Anthropic,
}
#[derive(Clone, Copy)]
pub enum ThinkingBudget {
    Anthropic,
    OpenRouter,
    Alibaba,
    Nvidia,
}
#[derive(Default)]
pub struct ThinkingControls {
    pub toggle: Option<ThinkingToggle>,
    pub budget: Option<ThinkingBudget>,
    pub min_budget: u64,
    pub max_budget: Option<u64>,
}
impl ThinkingControls {
    pub fn advertised(
        model: &Model,
        toggle: ThinkingToggle,
        budget: Option<ThinkingBudget>,
    ) -> Self {
        if !matches!(
            model.protocol,
            ModelProtocol::OpenAiCompatible | ModelProtocol::AlibabaChatCompletions
        ) || model
            .capabilities
            .reasoning
            .value()
            .is_some_and(|r| !r.supported)
            || model.metadata.get("reasoning").and_then(Value::as_bool) == Some(false)
        {
            return Self::default();
        }
        let options = model
            .metadata
            .get("reasoning_options")
            .or_else(|| model.metadata.pointer("/models_dev/reasoning_options"))
            .and_then(Value::as_array);
        let has = |kind| {
            options.is_some_and(|options| options.iter().any(|option| option["type"] == kind))
        };
        let bounds = options.and_then(|options| {
            options
                .iter()
                .find(|option| option["type"] == "budget_tokens")
        });
        Self {
            toggle: has("toggle").then_some(toggle),
            budget: has("budget_tokens").then_some(budget).flatten(),
            min_budget: bounds.and_then(|v| v["min"].as_u64()).unwrap_or(1).max(1),
            max_budget: bounds.and_then(|v| v["max"].as_u64()),
        }
    }
    fn budget_control(&self) -> Option<NumericControl> {
        self.budget.map(|_| NumericControl {
            min: self.min_budget.into(),
            max: self.max_budget.unwrap_or(u64::MAX).into(),
            default_hint: None,
        })
    }
}
fn thinking_controls(provider: &str, method: &str, model: &Model) -> ThinkingControls {
    crate::providers::adapters::find_adapter(provider, method)
        .map_or_else(Default::default, |adapter| adapter.thinking_controls(model))
}

/// Sampling/format mappings remain catalog-gated. Codex sign-in pins verbosity
/// and has no per-request output-cap declaration.
fn mapped(provider: &str, method: &str) -> bool {
    match provider {
        "openai" => kanto_contracts::providers::inventory::find_provider(provider)
            .and_then(|spec| spec.method(method))
            .is_some_and(|m| m.id == "api_key"),
        "claude" | "opencode-free" | "opencode-zen" | "opencode-go" => true,
        _ => false,
    }
}

/// Fields implemented by the shared direct HTTP protocols, not SDK sessions.
pub(crate) fn protocol_output_field(
    provider: &str,
    protocol: ModelProtocol,
) -> Option<&'static str> {
    match protocol {
        ModelProtocol::OpenAiResponses => Some("max_output_tokens"),
        ModelProtocol::AnthropicMessages | ModelProtocol::AlibabaChatCompletions => {
            Some("max_tokens")
        }
        ModelProtocol::OpenAiCompatible if provider == "openai" => Some("max_completion_tokens"),
        ModelProtocol::OpenAiCompatible => Some("max_tokens"),
        _ => None,
    }
}

pub(crate) fn output_field(provider: &str, method: &str, model: &Model) -> Option<&'static str> {
    crate::providers::adapters::find_adapter(provider, method)?.output_limit_field(model)
}

pub fn capabilities(provider: &str, method: &str, model: &Model) -> ModelSettingsCapabilities {
    let thinking = thinking_controls(provider, method, model);
    let anthropic = model.protocol == ModelProtocol::AnthropicMessages;
    if !matches!(
        model.protocol,
        ModelProtocol::OpenAiCompatible
            | ModelProtocol::OpenAiResponses
            | ModelProtocol::AnthropicMessages
            | ModelProtocol::AlibabaChatCompletions
    ) {
        return ModelSettingsCapabilities::default();
    }
    let supported = |field: &str| {
        mapped(provider, method)
            && model
                .metadata
                .get("supported_parameters")
                .and_then(Value::as_array)
                .is_some_and(|p| p.iter().any(|v| v.as_str() == Some(field)))
    };
    let numeric = |field: &str, min: i64, max: i64| {
        supported(field).then(|| NumericControl {
            min: min.into(),
            max: max.into(),
            default_hint: None,
        })
    };
    let formats = |kind: &str| {
        mapped(provider, method)
            && model
                .metadata
                .get("supported_response_formats")
                .and_then(Value::as_array)
                .is_some_and(|p| p.iter().any(|v| v.as_str() == Some(kind)))
    };
    let responses = model.protocol == ModelProtocol::OpenAiResponses;
    ModelSettingsCapabilities {
        thinking_enabled: thinking.toggle.is_some(),
        thinking_budget_tokens: thinking.budget_control(),
        // This is the settings validation bound, not a discovered model maximum.
        max_output_tokens: output_field(provider, method, model).map(|_| {
            model
                .capabilities
                .max_output_tokens
                .value()
                .copied()
                .unwrap_or(i64::MAX as u64)
                .min(
                    model
                        .capabilities
                        .context_window
                        .value()
                        .copied()
                        .unwrap_or(i64::MAX as u64),
                )
        }),
        temperature: numeric("temperature", 0, if anthropic { 1 } else { 2 }),
        top_p: numeric("top_p", 0, 1),
        presence_penalty: (!anthropic && !responses)
            .then(|| numeric("presence_penalty", -2, 2))
            .flatten(),
        frequency_penalty: (!anthropic && !responses)
            .then(|| numeric("frequency_penalty", -2, 2))
            .flatten(),
        // Kanto deliberately bounds its implemented subset to four sequences.
        stop_limit: (!responses && supported(if anthropic { "stop_sequences" } else { "stop" }))
            .then_some(4),
        verbosity: if responses && supported("text.verbosity") {
            vec![Verbosity::Low, Verbosity::Medium, Verbosity::High]
        } else {
            vec![]
        },
        text: !anthropic && formats("text"),
        json: !anthropic && formats("json_object"),
        json_schema: !anthropic && formats("json_schema"),
    }
}

pub fn validate_selection(
    provider: &str,
    method: &str,
    model: &Model,
    settings: &ModelSettings,
    thinking: Option<crate::providers::ThinkingVariant>,
) -> anyhow::Result<()> {
    capabilities(provider, method, model)
        .validate(settings)
        .map_err(anyhow::Error::msg)?;
    if settings.thinking_enabled.is_some() || settings.thinking_budget_tokens.is_some() {
        anyhow::ensure!(
            thinking.is_none_or(|v| v == crate::providers::ThinkingVariant::Default),
            "Choose a thinking switch or budget, not an effort."
        );
        if model.protocol == ModelProtocol::AnthropicMessages
            && settings.thinking_enabled != Some(false)
        {
            anyhow::ensure!(
                settings.temperature.is_none() && settings.top_p.is_none(),
                "Thinking cannot be combined with sampling overrides."
            );
        }
    }
    let adaptive = model.protocol == ModelProtocol::AnthropicMessages
        && thinking.is_some_and(|v| v != crate::providers::ThinkingVariant::Default)
        && model.capabilities.reasoning.value().is_some_and(|r| {
            matches!(
                r.wire_format.value(),
                Some(
                    crate::providers::ReasoningWireFormat::AnthropicAdaptiveEffort
                        | crate::providers::ReasoningWireFormat::AnthropicManualEffort
                )
            )
        });
    anyhow::ensure!(!adaptive || (settings.temperature.is_none() && settings.top_p.is_none()),
        "Claude adaptive thinking cannot be combined with sampling overrides. Reset Temperature/Top P or choose the model's default effort.");
    Ok(())
}

pub fn apply(
    provider: &str,
    method: &str,
    model: &Model,
    settings: &ModelSettings,
    body: &mut Value,
) -> anyhow::Result<()> {
    validate_selection(provider, method, model, settings, None)?;
    if let Some(value) = settings.max_output_tokens {
        let field = output_field(provider, method, model)
            .ok_or_else(|| anyhow::anyhow!("Output limit mapping is unsupported."))?;
        if field == "maxOutputTokens" {
            body["generationConfig"][field] = value.into();
        } else {
            body[field] = value.into();
        }
    }
    for (key, value) in [
        ("temperature", &settings.temperature),
        ("top_p", &settings.top_p),
        ("presence_penalty", &settings.presence_penalty),
        ("frequency_penalty", &settings.frequency_penalty),
    ] {
        if let Some(value) = value {
            body[key] = Value::Number(value.clone());
        }
    }
    if let Some(stops) = &settings.stop {
        body[if model.protocol == ModelProtocol::AnthropicMessages {
            "stop_sequences"
        } else {
            "stop"
        }] = json!(stops);
    }
    if let Some(verbosity) = settings.verbosity {
        body["text"]["verbosity"] = serde_json::to_value(verbosity)?;
    }
    if let Some(format) = &settings.format {
        let format = match format {
            OutputFormat::Text => json!({"type":"text"}),
            OutputFormat::Json => json!({"type":"json_object"}),
            OutputFormat::JsonSchema { name, schema }
                if model.protocol == ModelProtocol::OpenAiResponses =>
            {
                json!({"type":"json_schema","name":name,"schema":schema,"strict":true})
            }
            OutputFormat::JsonSchema { name, schema } => {
                json!({"type":"json_schema","json_schema":{"name":name,"schema":schema,"strict":true}})
            }
        };
        if model.protocol == ModelProtocol::OpenAiResponses {
            body["text"]["format"] = format;
        } else {
            body["response_format"] = format;
        }
    }
    let controls = thinking_controls(provider, method, model);
    let enabled = settings
        .thinking_enabled
        .or(settings.thinking_budget_tokens.map(|_| true));
    if let Some(enabled) = enabled {
        match controls.toggle {
            Some(ThinkingToggle::Type) => {
                body["thinking"] = json!({"type":if enabled {"enabled"} else {"disabled"}})
            }
            Some(ThinkingToggle::Zai) => {
                body["thinking"] = if enabled {
                    json!({"type":"enabled","clear_thinking":false})
                } else {
                    json!({"type":"disabled"})
                }
            }
            Some(ThinkingToggle::EnableThinking) => body["enable_thinking"] = enabled.into(),
            Some(ThinkingToggle::Template(key)) => {
                body["chat_template_kwargs"][key] = enabled.into()
            }
            Some(ThinkingToggle::TemplateGlm) => {
                body["chat_template_kwargs"] =
                    json!({"enable_thinking":enabled,"clear_thinking":false})
            }
            Some(ThinkingToggle::TemplateMode) => {
                body["chat_template_kwargs"]["thinking_mode"] =
                    json!(if enabled { "enabled" } else { "disabled" })
            }
            Some(ThinkingToggle::ReasoningEnabled) => body["reasoning"]["enabled"] = enabled.into(),
            Some(ThinkingToggle::Anthropic) if !enabled => {
                body["thinking"] = json!({"type":"disabled"})
            }
            _ => {}
        }
    }
    let budget = settings
        .thinking_budget_tokens
        .or_else(|| {
            (settings.thinking_enabled == Some(true)
                && matches!(controls.budget, Some(ThinkingBudget::Anthropic)))
            .then_some(16_000)
        })
        .or_else(|| {
            body.pointer("/thinking/budget_tokens")
                .and_then(Value::as_u64)
        });
    if let Some(budget) = budget {
        match controls.budget {
            Some(ThinkingBudget::Anthropic) => {
                let cap = body["max_tokens"]
                    .as_u64()
                    .ok_or_else(|| anyhow::anyhow!("Thinking needs an output limit."))?;
                let budget = budget.min(cap.saturating_sub(1));
                anyhow::ensure!(
                    budget >= controls.min_budget,
                    "Output limit is too small for thinking."
                );
                body["thinking"] = json!({"type":"enabled","budget_tokens":budget});
            }
            Some(ThinkingBudget::OpenRouter) => body["reasoning"]["max_tokens"] = budget.into(),
            Some(ThinkingBudget::Alibaba) => {
                body["enable_thinking"] = true.into();
                body["thinking_budget"] = budget.into();
            }
            Some(ThinkingBudget::Nvidia) => {
                body["chat_template_kwargs"]["enable_thinking"] = true.into();
                body["reasoning_budget"] = budget.into();
            }
            None => anyhow::bail!("Thinking budget is not supported."),
        }
    }
    Ok(())
}

/// Estimate semantic prompt content, never encoded images or replay secrets.
/// Pi budgets 4,800 characters per image; no image dimensions are available here.
fn prompt_chars(value: &Value) -> u64 {
    match value {
        Value::String(text) => text.len() as u64,
        Value::Array(items) => items.iter().map(prompt_chars).sum(),
        Value::Object(fields) => {
            match value["type"].as_str() {
                Some("image" | "image_url" | "input_image") => return 4_800,
                Some("redacted_thinking" | "compaction") => return 0,
                _ => {}
            }
            if fields.contains_key("inlineData") || fields.contains_key("fileData") {
                return 4_800;
            }
            fields
                .iter()
                .filter(|(key, _)| {
                    !matches!(
                        key.as_str(),
                        "encrypted_content" | "signature" | "thoughtSignature"
                    )
                })
                .map(|(key, value)| key.len() as u64 + prompt_chars(value))
                .sum()
        }
        _ => 0,
    }
}

/// Fit only the wire cap. Retained history and discovered limits stay unchanged.
/// Like Pi's request fitting, this is a planning estimate plus a safety margin,
/// not billed usage.
pub(crate) fn fit_output_limit(
    provider: &str,
    method: &str,
    model: &Model,
    body: &mut Value,
) -> anyhow::Result<()> {
    let Some(field) = output_field(provider, method, model) else {
        return Ok(());
    };
    let value = if field == "maxOutputTokens" {
        &body["generationConfig"][field]
    } else {
        &body[field]
    };
    let Some(mut limit) = value.as_u64() else {
        return Ok(());
    };
    if let Some(context) = model
        .capabilities
        .context_window
        .value()
        .copied()
        .filter(|n| *n > 0)
    {
        // Pi estimates 3.5 characters per token; UTF-8 bytes are more conservative.
        let input = prompt_chars(body).saturating_mul(2).div_ceil(7);
        // Keep the safety reserve from consuming a small model's whole window.
        let reserve = 4_096.min(context / 4);
        let margin = reserve.max(input.saturating_mul(15).div_ceil(100));
        let mut room = context.saturating_sub(input).saturating_sub(margin);
        if room < 32_768 {
            room = 32_768.min(context.saturating_sub(input).saturating_sub(reserve));
        }
        limit = limit.min(room.max(1));
    }
    if let Some(maximum) = model.capabilities.max_output_tokens.value() {
        limit = limit.min(*maximum);
    }
    if model.protocol == ModelProtocol::AnthropicMessages && body["thinking"]["type"] == "enabled" {
        if let Some(budget) = body
            .pointer("/thinking/budget_tokens")
            .and_then(Value::as_u64)
        {
            let budget = budget.min(limit.saturating_sub(1));
            anyhow::ensure!(budget >= 1024, "Output limit is too small for thinking.");
            body["thinking"]["budget_tokens"] = budget.into();
        }
    }
    if field == "maxOutputTokens" {
        body["generationConfig"][field] = limit.into();
    } else {
        body[field] = limit.into();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{CapabilityStatus, ModelCapabilities, ThinkingVariant};
    fn model(protocol: ModelProtocol) -> Model {
        Model {
            id: "discovered-fixture".into(),
            name: "Fixture".into(),
            endpoint: "https://provider.invalid".into(),
            protocol,
            thinking_variants: vec![ThinkingVariant::Default],
            supports_forced_tool_choice: false,
            operations: vec![
                kanto_contracts::providers::operations::ProviderOperation::Conversation,
            ],
            capabilities: ModelCapabilities {
                max_output_tokens: CapabilityStatus::available(100),
                ..Default::default()
            },
            metadata: json!({"supported_parameters":["temperature","top_p","presence_penalty","frequency_penalty","stop","stop_sequences","text.verbosity"],"supported_response_formats":["text","json_object","json_schema"]}),
        }
    }
    #[test]
    fn fitted_anthropic_cap_preserves_the_minimum_thinking_budget() {
        let mut model = model(ModelProtocol::AnthropicMessages);
        for cap in [1024, 1025] {
            model.capabilities.max_output_tokens = CapabilityStatus::available(cap);
            let mut body =
                json!({"max_tokens":4096,"thinking":{"type":"enabled","budget_tokens":4095}});
            let result = fit_output_limit("claude", "api_key", &model, &mut body);
            if cap == 1024 {
                assert_eq!(
                    result.unwrap_err().to_string(),
                    "Output limit is too small for thinking."
                );
            } else {
                result.unwrap();
                assert_eq!(body["max_tokens"], 1025);
                assert_eq!(body["thinking"]["budget_tokens"], 1024);
            }
        }
    }
    #[test]
    fn wire_shapes_and_omission_are_exact() {
        for (provider, method, protocol, cap_key) in [
            (
                "openai",
                "api_key",
                ModelProtocol::OpenAiResponses,
                "max_output_tokens",
            ),
            (
                "openai",
                "api_key",
                ModelProtocol::OpenAiCompatible,
                "max_completion_tokens",
            ),
            (
                "opencode-go",
                "",
                ModelProtocol::OpenAiCompatible,
                "max_tokens",
            ),
            (
                "claude",
                "direct",
                ModelProtocol::AnthropicMessages,
                "max_tokens",
            ),
        ] {
            let model = model(protocol);
            let mut body = json!({});
            apply(
                provider,
                method,
                &model,
                &ModelSettings::default(),
                &mut body,
            )
            .unwrap();
            assert_eq!(body, json!({}));
            apply(
                provider,
                method,
                &model,
                &ModelSettings {
                    max_output_tokens: Some(50),
                    temperature: Some(0.into()),
                    ..Default::default()
                },
                &mut body,
            )
            .unwrap();
            assert_eq!(body[cap_key], 50);
            assert_eq!(body["temperature"], 0);
        }
    }
    #[test]
    fn unsupported_is_rejected_before_mutation() {
        let mut model = model(ModelProtocol::OpenAiResponses);
        model.metadata = json!({});
        let mut body = json!({"untouched":true});
        assert!(apply(
            "openai",
            "api_key",
            &model,
            &ModelSettings {
                temperature: Some(1.into()),
                ..Default::default()
            },
            &mut body
        )
        .is_err());
        assert_eq!(body, json!({"untouched":true}));
        // The Codex sign-in has no verified limit mapping, even with a full catalog.
        let model = self::model(ModelProtocol::OpenAiResponses);
        assert!(apply(
            "openai",
            "codex_signin",
            &model,
            &ModelSettings {
                max_output_tokens: Some(50),
                ..Default::default()
            },
            &mut body
        )
        .is_err());
        assert_eq!(body, json!({"untouched":true}));
        assert!(apply(
            "openai",
            "api_key",
            &model,
            &ModelSettings {
                max_output_tokens: Some(50),
                ..Default::default()
            },
            &mut body
        )
        .is_ok());
    }
    #[test]
    fn real_adapter_preparation_preserves_numeric_overrides() {
        use crate::providers::{ChatMessage, ChatRequest, ChatRole};
        for (provider, protocol, field) in [
            (
                "openai",
                ModelProtocol::OpenAiResponses,
                "max_output_tokens",
            ),
            ("opencode-go", ModelProtocol::OpenAiCompatible, "max_tokens"),
            ("claude", ModelProtocol::AnthropicMessages, "max_tokens"),
        ] {
            let model = model(protocol);
            let request = ChatRequest {
                model_settings: ModelSettings {
                    max_output_tokens: Some(50),
                    temperature: Some(0.into()),
                    ..Default::default()
                },
                provider_id: provider.into(),
                model_id: model.id.clone(),
                account_id: None,
                api_key: String::new(),
                cache_key: None,
                realtime_call: None,
                realtime_text_only: false,
                messages: vec![ChatMessage::text(ChatRole::User, "fixture")],
                thinking_variant: None,
                speed_variant: None,
                tools: vec![],
                tool_choice: Default::default(),
            };
            let prepared = crate::providers::adapters::find_adapter(
                provider,
                if provider == "claude" { "direct" } else { "" },
            )
            .unwrap()
            .prepare_request(&model, &request, true)
            .unwrap();
            assert_eq!(prepared.body[field], 50);
            assert_eq!(prepared.body["temperature"], 0);
        }
    }
    #[test]
    fn direct_adapters_lower_output_caps() {
        use crate::providers::{ChatMessage, ChatRequest, ChatRole};
        for (provider, method, protocol, field) in [
            ("custom", "", ModelProtocol::OpenAiCompatible, "/max_tokens"),
            (
                "deepseek",
                "",
                ModelProtocol::OpenAiCompatible,
                "/max_tokens",
            ),
            (
                "openrouter",
                "",
                ModelProtocol::OpenAiCompatible,
                "/max_tokens",
            ),
            ("groq", "", ModelProtocol::OpenAiCompatible, "/max_tokens"),
            (
                "mistral",
                "",
                ModelProtocol::OpenAiCompatible,
                "/max_tokens",
            ),
            (
                "together",
                "",
                ModelProtocol::OpenAiCompatible,
                "/max_tokens",
            ),
            (
                "xai",
                "",
                ModelProtocol::OpenAiResponses,
                "/max_output_tokens",
            ),
            (
                "google",
                "",
                ModelProtocol::OpenAiCompatible,
                "/generationConfig/maxOutputTokens",
            ),
        ] {
            let mut model = model(protocol);
            model.endpoint = "https://provider.invalid/models/fixture:generateContent".into();
            let request = ChatRequest {
                provider_id: provider.into(),
                model_id: model.id.clone(),
                account_id: None,
                api_key: String::new(),
                cache_key: None,
                realtime_call: None,
                realtime_text_only: false,
                messages: vec![ChatMessage::text(ChatRole::User, "fixture")],
                thinking_variant: None,
                speed_variant: None,
                tools: vec![],
                tool_choice: Default::default(),
                model_settings: ModelSettings {
                    max_output_tokens: Some(50),
                    ..Default::default()
                },
            };
            let adapter = crate::providers::adapters::find_adapter(provider, method).unwrap();
            let prepared = adapter.prepare_request(&model, &request, true).unwrap();
            assert_eq!(prepared.body.pointer(field), Some(&json!(50)), "{provider}");
        }
    }

    #[test]
    fn explicit_output_cap_survives_an_unknown_maximum() {
        let mut model = model(ModelProtocol::OpenAiCompatible);
        model.capabilities.max_output_tokens = CapabilityStatus::Unavailable;
        model.capabilities.context_window = CapabilityStatus::available(100);
        let mut body = json!({});
        let mut settings = ModelSettings {
            max_output_tokens: Some(37),
            ..Default::default()
        };
        apply("custom", "", &model, &settings, &mut body).unwrap();
        assert_eq!(body["max_tokens"], 37);
        assert!(model.capabilities.max_output_tokens.value().is_none());
        for invalid in [0, 101] {
            settings.max_output_tokens = Some(invalid);
            assert!(apply("custom", "", &model, &settings, &mut body).is_err());
        }
    }

    #[test]
    fn adaptive_claude_sampling_is_rejected_before_preparation() {
        let mut model = model(ModelProtocol::AnthropicMessages);
        model.capabilities.reasoning =
            CapabilityStatus::available(crate::providers::ReasoningCapabilities {
                supported: true,
                variants: vec![ThinkingVariant::High],
                wire_format: CapabilityStatus::available(
                    crate::providers::ReasoningWireFormat::AnthropicAdaptiveEffort,
                ),
            });
        let settings = ModelSettings {
            temperature: Some(1.into()),
            ..Default::default()
        };
        assert!(validate_selection(
            "claude",
            "direct",
            &model,
            &settings,
            Some(ThinkingVariant::High)
        )
        .is_err());
        assert!(validate_selection(
            "claude",
            "direct",
            &model,
            &ModelSettings::default(),
            Some(ThinkingVariant::High)
        )
        .is_ok());
    }
    #[test]
    fn responses_text_controls_share_one_object() {
        let mut body = json!({});
        apply(
            "openai",
            "api_key",
            &model(ModelProtocol::OpenAiResponses),
            &ModelSettings {
                verbosity: Some(Verbosity::High),
                format: Some(OutputFormat::Json),
                ..Default::default()
            },
            &mut body,
        )
        .unwrap();
        assert_eq!(
            body["text"],
            json!({"verbosity":"high","format":{"type":"json_object"}})
        );
    }
}

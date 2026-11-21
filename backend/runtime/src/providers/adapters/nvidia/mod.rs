//! NVIDIA adapter.

use super::api_key::ApiKeyProtocolAdapter;

pub static ADAPTER: ApiKeyProtocolAdapter = ApiKeyProtocolAdapter::new(&CONFIG).with_thinking_controls(thinking_controls);
pub use kanto_contracts::providers::inventory::NVIDIA as CONFIG;

/// NIM spells some catalog IDs with underscores and different case. This key
/// is only for supplemental details; selection and inference keep the live ID.
pub(crate) fn model_metadata<'a>(
    models: &'a serde_json::Map<String, serde_json::Value>,
    wire_id: &str,
) -> Option<&'a serde_json::Value> {
    if let Some(exact) = models.get(wire_id) {
        return Some(exact);
    }
    let normalize = |id: &str| id.to_ascii_lowercase().replace('_', ".");
    let key = normalize(wire_id);
    let mut matches = models.iter().filter(|(id, _)| normalize(id) == key);
    let (_, metadata) = matches.next()?;
    matches.next().is_none().then_some(metadata)
}

static ADAPTERS: [&'static dyn super::ProviderAdapter; 1] = [&ADAPTER];
pub(crate) fn adapters() -> &'static [&'static dyn super::ProviderAdapter] {
    &ADAPTERS
}


fn thinking_controls(model: &crate::providers::Model) -> crate::providers::model_settings::ThinkingControls {
    use crate::providers::model_settings::{ThinkingControls, ThinkingToggle, ThinkingBudget};
    let id = model.id.to_ascii_lowercase();
    let toggle = if id.contains("deepseek-v4") || id.contains("kimi-k2.6") || id.contains("kimi-k2-6") || id.contains("kimi-k3") {
        ThinkingToggle::Template("thinking")
    } else if id.contains("minimax-m3") {
        ThinkingToggle::TemplateMode
    } else if id.contains("glm") {
        ThinkingToggle::TemplateGlm
    } else {
        ThinkingToggle::Template("enable_thinking")
    };
    ThinkingControls::advertised(model, toggle, Some(ThinkingBudget::Nvidia))
}

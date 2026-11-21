//! Z.AI adapter.
pub(super) use crate::providers::adapters::*;

pub mod coding_plan;

use super::api_key::ApiKeyProtocolAdapter;

pub static ADAPTER: ApiKeyProtocolAdapter = ApiKeyProtocolAdapter::new(&CONFIG).with_thinking_controls(thinking_controls);
pub use kanto_contracts::providers::inventory::ZAI as CONFIG;

static ADAPTERS: [&'static dyn super::ProviderAdapter; 2] = [&ADAPTER, &coding_plan::ADAPTER];
pub(crate) fn adapters() -> &'static [&'static dyn super::ProviderAdapter] {
    &ADAPTERS
}


fn thinking_controls(model: &crate::providers::Model) -> crate::providers::model_settings::ThinkingControls {
    use crate::providers::model_settings::{ThinkingControls, ThinkingToggle};
    ThinkingControls::advertised(model, ThinkingToggle::Zai, None)
}

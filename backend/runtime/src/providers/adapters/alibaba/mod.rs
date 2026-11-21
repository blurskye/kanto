//! Alibaba Cloud adapter.
pub(super) use crate::providers::adapters::*;

pub mod coding_plan;
pub mod qwen_signin;
pub mod token_plan;

use super::api_key::ApiKeyProtocolAdapter;

pub static ADAPTER: ApiKeyProtocolAdapter = ApiKeyProtocolAdapter::new(&CONFIG).with_thinking_controls(thinking_controls);
pub use kanto_contracts::providers::inventory::ALIBABA as CONFIG;

static ADAPTERS: [&'static dyn super::ProviderAdapter; 4] = [
    &ADAPTER,
    &coding_plan::ADAPTER,
    &qwen_signin::ADAPTER,
    &token_plan::ADAPTER,
];
pub(crate) fn adapters() -> &'static [&'static dyn super::ProviderAdapter] {
    &ADAPTERS
}


fn thinking_controls(model: &crate::providers::Model) -> crate::providers::model_settings::ThinkingControls {
    use crate::providers::model_settings::{ThinkingControls, ThinkingToggle, ThinkingBudget};
    ThinkingControls::advertised(model, ThinkingToggle::EnableThinking, Some(ThinkingBudget::Alibaba))
}

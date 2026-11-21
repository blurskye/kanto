//! DeepSeek adapter.

mod payg;

use super::api_key::{ApiKeyProtocolAdapter, PaygProbe};

pub static ADAPTER: ApiKeyProtocolAdapter = ApiKeyProtocolAdapter::with_payg(
    &CONFIG,
    PaygProbe::bearer("https://api.deepseek.com/user/balance", payg::parse),
).with_thinking_controls(thinking_controls);
pub use kanto_contracts::providers::inventory::DEEPSEEK as CONFIG;

static ADAPTERS: [&'static dyn super::ProviderAdapter; 1] = [&ADAPTER];
pub(crate) fn adapters() -> &'static [&'static dyn super::ProviderAdapter] {
    &ADAPTERS
}


fn thinking_controls(model: &crate::providers::Model) -> crate::providers::model_settings::ThinkingControls {
    use crate::providers::model_settings::{ThinkingControls, ThinkingToggle};
    ThinkingControls::advertised(model, ThinkingToggle::Type, None)
}

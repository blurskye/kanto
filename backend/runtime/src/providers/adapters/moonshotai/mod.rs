//! Moonshot AI adapter with authenticated runtime model discovery.
pub(super) use crate::providers::adapters::*;

pub mod kimi_coding;

pub(crate) mod payg;

use super::{
    api_key::{ApiKeyProtocolAdapter, PaygProbe},
    ProviderAdapter,
};

pub static ADAPTER: ApiKeyProtocolAdapter = ApiKeyProtocolAdapter::with_payg(
    &CONFIG,
    PaygProbe::bearer(
        "https://api.moonshot.ai/v1/users/me/balance",
        payg::parse_usd,
    ),
).with_thinking_controls(thinking_controls);
pub use kanto_contracts::providers::inventory::MOONSHOTAI as CONFIG;

static ADAPTERS: [&'static dyn ProviderAdapter; 2] = [&ADAPTER, &kimi_coding::ADAPTER];
pub(crate) fn adapters() -> &'static [&'static dyn ProviderAdapter] {
    &ADAPTERS
}


fn thinking_controls(model: &crate::providers::Model) -> crate::providers::model_settings::ThinkingControls {
    use crate::providers::model_settings::{ThinkingControls, ThinkingToggle};
    ThinkingControls::advertised(model, ThinkingToggle::Type, None)
}

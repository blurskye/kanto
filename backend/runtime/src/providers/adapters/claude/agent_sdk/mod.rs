//! Official Claude Agent SDK on the account's Kanto sign-in and a pinned private transport.
pub(crate) mod input;
pub mod packaging;
pub(super) mod transport;

use crate::providers::{
    adapter::{ProviderAdapter, ProviderFuture, ProviderRemoteState},
    data::AdapterClient,
    session::{OpenedSession, SessionOpen, SessionProvider},
    Model, ModelProtocol, Provider, ProviderCapability,
};

pub struct Adapter;
pub static ADAPTER: Adapter = Adapter;
impl ProviderAdapter for Adapter {
    fn connection_method(&self) -> &'static str {
        "agent_sdk"
    }

    fn spec(&self) -> &'static Provider {
        &kanto_contracts::providers::inventory::CLAUDE
    }
    fn requires_credential(&self) -> bool {
        true
    }
    fn session_provider(&self) -> Option<&dyn SessionProvider> {
        Some(self)
    }
    fn capabilities(&self) -> &'static [ProviderCapability] {
        &[
            ProviderCapability::ModelCatalog,
            ProviderCapability::ToolCalling,
            ProviderCapability::Reasoning,
            ProviderCapability::Vision,
        ]
    }
    fn model_selection_notice(&self, _model: &Model) -> Option<&'static str> {
        Some("Official Claude Agent SDK with Kanto tools. Uses your Claude sign-in and the installed pinned helper. Individual HTTP inference attempts/output caps and token-reservation pool limits cannot be enforced inside the SDK; finite model-attempt limits are refused. Tool/time limits and session capacity remain enforced. SDK private sessions stay bound to this account, model and captured instructions.")
    }
    fn refresh_remote<'a>(
        &'a self,
        client: &'a AdapterClient,
        credential: &'a str,
        _region: &'a str,
    ) -> ProviderFuture<'a, ProviderRemoteState> {
        Box::pin(async move {
            // The same live model inventory as the CLI, through the account's own sign-in.
            let mut remote = super::claude_code::refresh_sign_in(client, credential).await?;
            for model in &mut remote.models {
                model.protocol = ModelProtocol::ClaudeAgentSdk;
                model.endpoint = "claude-agent-sdk://session".into();
                model.supports_forced_tool_choice = false;
                model.thinking_variants = vec![crate::providers::ThinkingVariant::Default];
                // The SDK's effort/thinking knobs are not direct HTTP controls.
                model.capabilities.reasoning = Default::default();
                model.capabilities.speed = Default::default();
            }
            Ok(remote)
        })
    }
}
impl SessionProvider for Adapter {
    fn protocol(&self) -> ModelProtocol {
        ModelProtocol::ClaudeAgentSdk
    }
    fn runtime_compatibility(&self) -> &'static str {
        "claude-agent-sdk/0.2.168;cli/2.1.301;kanto/1"
    }
    fn open<'a>(&'a self, request: SessionOpen) -> ProviderFuture<'a, OpenedSession> {
        Box::pin(transport::open(request))
    }
}

//! Exposes shared provider metadata and server-only access to runtime provider adapters.
//! `all_providers` and `find_provider` enumerate display contracts, while
//! `all_provider_adapters` and `find_adapter` select implementations on the server.
//! It does not implement provider authentication or inference protocols;
//! `kanto_runtime::providers` owns those implementations.

#[cfg(feature = "server")]
pub mod data;
mod protocols;
#[cfg(feature = "server")]
pub use kanto_runtime::providers::adapter::{
    validate_compaction_scope, AuthenticatedRequest, CompactionResponse, ExportedToolContext,
    ExportedToolResult, HeaderPair, OAuthConnection, OAuthDeviceAuthorization, PreparedRequest,
    ProviderAdapter, ProviderFuture, ProviderRemoteState,
};
#[cfg(feature = "server")]
pub use kanto_runtime::providers::adapters::{all_provider_adapters, find_adapter, openai};
#[cfg(feature = "server")]
pub use kanto_runtime::providers::catalog::validate_provider_models;
#[cfg(feature = "server")]
pub(crate) use protocols::same_responses_item;
#[cfg(feature = "server")]
pub(crate) use protocols::validate_tool_name;
#[cfg(feature = "server")]
pub use protocols::*;

#[cfg(feature = "server")]
pub mod payg;

/// A registered provider spec. This is UI/display/capability data only.

/// Neutral mark for persisted provider IDs no longer present in the registry.

/// A provider-owned tool that Kanto executes independently of the inference model.

#[cfg(feature = "server")]
#[cfg(feature = "server")]
pub mod quota;

pub use kanto_contracts::providers::accounts::OAuthFlow;

/// How a provider authenticates.

/// How an adapter discovers account-specific models and where those models run.
pub use kanto_contracts::providers::catalog::{
    CapabilityStatus, ModelCapabilities, ModelLifecycleStatus, ModelPricing, ModelProtocol,
    ReasoningCapabilities, ReasoningWireFormat, SpeedCapabilities, SpeedWireFormat,
};

pub use kanto_contracts::providers::SpeedVariant;
pub use kanto_contracts::providers::ThinkingVariant;

pub use kanto_contracts::providers::inventory::{all_providers, default_provider, find_provider};
pub use kanto_contracts::providers::metadata::*;
pub use kanto_contracts::providers::operations::*;

pub use kanto_contracts::providers::wire::*;

//! Account-owned authenticated observations: the persisted model catalog,
//! quota/payg snapshot and cache timestamp for one provider account.
//!
//! `provider_account_scopes.observation` stores this JSON, so the serde shape is
//! frozen: field order and attributes must not change.
pub(crate) mod response;
use crate::providers::adapter::ProviderRemoteState;
use crate::providers::catalog::validate_provider_models;
use kanto_contracts::providers::metadata::Model;
use kanto_contracts::providers::usage::ProviderUsage;
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
pub struct Observation {
    #[serde(skip)]
    pub model_revision: i64,
    pub models: Vec<Model>,
    pub usage: ProviderUsage,
    pub cached_at: i64,
    /// Who the account is signed in as, when the adapter can tell (usually an email).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_label: Option<String>,
}

impl Observation {
    pub fn from_remote(
        provider: &str,
        remote: &ProviderRemoteState,
        now: i64,
    ) -> anyhow::Result<Self> {
        let models = remote
            .models
            .iter()
            .filter(|m| m.is_selectable())
            .cloned()
            .collect::<Vec<_>>();
        validate_provider_models(provider, &models)?;
        let value = Self {
            model_revision: 0,
            models,
            usage: ProviderUsage {
                subscription_quota: remote.subscription_quota.clone(),
                payg: remote.payg.clone(),
            },
            cached_at: now,
            account_label: remote
                .account_label
                .clone()
                .filter(|label| !label.trim().is_empty() && label.len() <= 512),
        };
        anyhow::ensure!(
            serde_json::to_vec(&value)?.len() <= 4 * 1024 * 1024,
            "Account catalog exceeds 4 MiB."
        );
        Ok(value)
    }
}

/// Keep native Codex credit quantities separate from monetary balances and reset quotas.
/// Older observations stored the same quantity as a balance; leave persisted JSON untouched.
/// All account view owners can consume this same projection before returning ordinary views.
pub fn reportable_usage(provider: &str, mut usage: ProviderUsage) -> (ProviderUsage, Option<f64>) {
    let mut quantity = None;
    if provider == "openai" {
        if let kanto_contracts::providers::payg::Status::Available(p) = &mut usage.payg {
            quantity = p
                .unpriced_credit_quantity
                .take()
                .or_else(|| {
                    p.balances
                        .iter()
                        .find(|b| b.id == "codex-credits")
                        .map(|b| b.available)
                })
                .filter(|v| v.is_finite() && *v >= 0.0);
            p.balances.retain(|b| b.id != "codex-credits");
            if p.balances.is_empty() && p.spend.is_empty() && p.budgets.is_empty() {
                usage.payg = kanto_contracts::providers::payg::Status::Unavailable;
            }
        }
    }
    (usage, quantity)
}

/// A reporting envelope for legacy adapter observations. The successful publication revision
/// must be supplied AFTER the existing CAS. Account labels are not shared-subject evidence, and
/// rounded usage/countdowns are not confirmed permission/exhaustion. No frozen JSON changes.
pub fn quota_reporting_snapshot(
    provider: &str,
    account: &str,
    publication_revision: u64,
    observation: &Observation,
) -> kanto_contracts::providers::quota::SubjectSnapshot {
    use kanto_contracts::providers::quota::{MeasuredWindow, Status, SubjectSnapshot, WindowKind};
    let windows = match &observation.usage.subscription_quota {
        Status::Available(snapshot) => snapshot
            .windows
            .iter()
            .map(|window| MeasuredWindow {
                unit: if matches!(provider, "openai" | "claude") && window.used_percent.is_some() {
                    "provider_allowance_percent"
                } else {
                    match window.kind {
                        WindowKind::Requests => "requests",
                        WindowKind::Tokens => "provider_tokens",
                        WindowKind::Credits => "provider_credits",
                        WindowKind::ToolCalls => "tool_calls",
                        WindowKind::Other => "unknown_native_unit",
                    }
                }
                .into(),
                semantics: if matches!(provider, "openai" | "claude") {
                    format!("{provider}:ordinary:{}", window.id)
                } else {
                    format!("{provider}:{}", window.id)
                },
                window: window.clone(),
                model_ids: vec![],
                operation: None,
            })
            .collect(),
        Status::Unavailable => vec![],
    };
    SubjectSnapshot {
        provider_id: provider.into(),
        account_id: account.into(),
        verified_subject: None,
        revision: publication_revision,
        observed_at: observation.cached_at,
        fresh_until: observation.cached_at.saturating_add(60),
        source: format!("{provider}:authenticated_account_observation"),
        ordinary_usage_allowed: None,
        windows,
        benefits: None,
        available_reset_count: None,
    }
}

/// Load the observation a principal is allowed to execute against: the actor
/// must still be an enabled administrator, the account must be owned and
/// enabled, and the stored payload must parse within bounds. This is the
/// account-scope gate at the actual inference boundary, so a direct provider
/// call cannot spend a frozen account after the actor was disabled or demoted.
pub use super::scoped::account_observation;

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_contracts::providers::{payg, quota};

    #[test]
    fn persisted_observation_shape_is_frozen() {
        let observation = Observation {
            model_revision: 7,
            models: vec![Model {
                name: "Fixture".into(),
                id: "fixture".into(),
                endpoint: "https://provider.test/v1".into(),
                protocol: kanto_contracts::providers::catalog::ModelProtocol::OpenAiCompatible,
                thinking_variants: vec![],
                supports_forced_tool_choice: false,
                operations: vec![
                    kanto_contracts::providers::operations::ProviderOperation::Conversation,
                ],
                capabilities: Default::default(),
                metadata: serde_json::json!({}),
            }],
            usage: ProviderUsage {
                subscription_quota: quota::Status::Unavailable,
                payg: payg::Status::Unavailable,
            },
            cached_at: 1_700_000_000,
            account_label: None,
        };
        let encoded = serde_json::to_value(&observation).unwrap();
        assert_eq!(
            encoded,
            serde_json::json!({
                "models": [{
                    "name": "Fixture",
                    "id": "fixture",
                    "endpoint": "https://provider.test/v1",
                    "protocol": "OpenAiCompatible",
                    "thinking_variants": [],
                    "supports_forced_tool_choice": false,
                    "operations": ["conversation"],
                    "capabilities": {
                        "context_window": {"status":"unavailable"},
                        "input_modalities": {"status":"unavailable"},
                        "lifecycle_status": {"status":"unavailable"},
                        "max_input_tokens": {"status":"unavailable"},
                        "max_output_tokens": {"status":"unavailable"},
                        "output_modalities": {"status":"unavailable"},
                        "reasoning": {"status":"unavailable"},
                        "speed": {"status":"unavailable"}
                    },
                    "metadata": {}
                }],
                "usage": {"subscription_quota": {"status":"unavailable"}, "payg": {"status":"unavailable"}},
                "cached_at": 1_700_000_000
            }),
            "the persisted observation payload changed"
        );
        // model_revision is a runtime projection, never persisted.
        assert!(!encoded.to_string().contains("model_revision"));
        let decoded: Observation = serde_json::from_value(encoded).unwrap();
        assert_eq!(decoded.model_revision, 0);
        assert_eq!(decoded.cached_at, 1_700_000_000);
    }
}

/// The principal must be an enabled administrator to touch provider accounts.
pub use super::scoped::provider_principal;

/// Accounts of one provider that the principal owns.
pub use super::scoped::owned_accounts;

/// The principal's own enabled account for one provider, or an authorization
/// error. Provider-owned tools execute only against an owned account.
pub use super::scoped::own_account as owned_account;

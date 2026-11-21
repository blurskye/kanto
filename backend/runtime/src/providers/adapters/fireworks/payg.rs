//! Fireworks account-scoped PAYG normalization.
//!
//! The account quota API mixes operational limits (RPM/GPU capacity) with the
//! enforced monthly spend limit. Only `monthly-spend-usd` is monetary PAYG
//! state; all other quota resources are deliberately ignored here.

use serde_json::Value;

use crate::providers::payg::{finite_number, Budget, Snapshot, SpendPeriod};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct AccountRef {
    pub id: String,
    pub label: Option<String>,
}

pub(super) fn parse_single_account(raw: &Value) -> anyhow::Result<AccountRef> {
    let accounts = raw
        .get("accounts")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("Fireworks account response has no accounts array"))?;
    let reported_total = raw.get("totalSize").and_then(Value::as_u64);
    let has_next_page = raw
        .get("nextPageToken")
        .and_then(Value::as_str)
        .is_some_and(|token| !token.is_empty());
    if accounts.len() != 1 || reported_total.is_some_and(|total| total != 1) || has_next_page {
        anyhow::bail!(
            "Fireworks account usage needs exactly one accessible account; received {}",
            reported_total.unwrap_or(accounts.len() as u64)
        )
    }
    let account = &accounts[0];
    let name = account
        .get("name")
        .and_then(Value::as_str)
        .and_then(|name| name.strip_prefix("accounts/"))
        .filter(|id| {
            !id.is_empty()
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        })
        .ok_or_else(|| anyhow::anyhow!("Fireworks account has an invalid resource name"))?;
    let label = ["displayName", "email"]
        .into_iter()
        .find_map(|key| account.get(key).and_then(Value::as_str))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    Ok(AccountRef {
        id: name.to_owned(),
        label,
    })
}

pub(super) fn parse_quotas(raw: &Value) -> anyhow::Result<Snapshot> {
    let quotas = raw
        .get("quotas")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("Fireworks quota response has no quotas array"))?;
    let quota = quotas
        .iter()
        .find(|quota| {
            quota
                .get("name")
                .and_then(Value::as_str)
                .and_then(|name| name.rsplit('/').next())
                == Some("monthly-spend-usd")
        })
        .ok_or_else(|| anyhow::anyhow!("Fireworks response has no monthly spend quota"))?;
    let limit = quota
        .get("value")
        .and_then(finite_number)
        .filter(|value| *value >= 0.0)
        .ok_or_else(|| anyhow::anyhow!("Fireworks monthly spend quota has no valid value"))?;
    let used = quota
        .get("usage")
        .and_then(finite_number)
        .filter(|value| *value >= 0.0)
        .ok_or_else(|| anyhow::anyhow!("Fireworks monthly spend quota has no valid usage"))?;
    Ok(Snapshot {
        balances: Vec::new(),
        spend: Vec::new(),
        budgets: vec![Budget {
            id: "monthly-spend-usd".to_owned(),
            label: "Monthly spend limit".to_owned(),
            currency: "USD".to_owned(),
            limit,
            used,
            remaining: (limit - used).max(0.0),
            period: SpendPeriod::Monthly,
        }],
        ..Snapshot::default()
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn parses_one_account_and_monthly_spend_only() {
        let account = parse_single_account(&json!({
            "accounts": [{
                "name": "accounts/acme-team",
                "displayName": "Acme Team",
                "email": "billing@example.com"
            }],
            "totalSize": 1
        }))
        .unwrap();
        assert_eq!(account.id, "acme-team");
        assert_eq!(account.label.as_deref(), Some("Acme Team"));

        let snapshot = parse_quotas(&json!({
            "quotas": [
                {"name":"accounts/acme-team/quotas/account-rpm", "value":"6000", "usage":12},
                {"name":"accounts/acme-team/quotas/monthly-spend-usd", "value":"200", "maxValue":"500", "usage":72.25},
                {"name":"accounts/acme-team/quotas/h100-us-iowa-1", "value":"8", "usage":2}
            ]
        }))
        .unwrap();
        assert!(snapshot.balances.is_empty());
        assert!(snapshot.spend.is_empty());
        assert_eq!(snapshot.budgets.len(), 1);
        assert_eq!(snapshot.budgets[0].limit, 200.0);
        assert_eq!(snapshot.budgets[0].used, 72.25);
        assert_eq!(snapshot.budgets[0].remaining, 127.75);
    }

    #[test]
    fn rejects_ambiguous_accounts_and_missing_spend_quota() {
        assert!(parse_single_account(&json!({"accounts": []})).is_err());
        assert!(parse_single_account(&json!({
            "accounts": [{"name":"accounts/a"}, {"name":"accounts/b"}],
            "totalSize": 2
        }))
        .is_err());
        assert!(parse_single_account(&json!({
            "accounts": [{"name":"accounts/a"}],
            "totalSize": 2,
            "nextPageToken": "more"
        }))
        .is_err());
        assert!(parse_quotas(&json!({
            "quotas": [{"name":"accounts/a/quotas/account-rpm", "value":"6000", "usage":1}]
        }))
        .is_err());
    }
}

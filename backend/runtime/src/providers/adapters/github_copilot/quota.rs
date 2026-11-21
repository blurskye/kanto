//! GitHub Copilot `/copilot_internal/user` quota normalization.

use crate::providers::quota::{Period, Snapshot, Window, WindowKind};
use serde_json::Value;

pub(crate) fn parse(raw: &Value) -> anyhow::Result<Snapshot> {
    let reset_at = raw
        .get("quota_reset_date_utc")
        .or_else(|| raw.get("quota_reset_date"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let snapshots = raw
        .get("quota_snapshots")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow::anyhow!("Copilot quota response has no quota_snapshots object"))?;
    let windows = snapshots
        .iter()
        .filter_map(|(name, snapshot)| parse_window(name, snapshot, reset_at.clone()))
        .collect::<Vec<_>>();
    if windows.is_empty() {
        anyhow::bail!("Copilot quota response has no usable quota snapshots")
    }
    Ok(Snapshot {
        plan: raw
            .get("copilot_plan")
            .and_then(Value::as_str)
            .map(str::to_owned),
        windows,
        ..Snapshot::default()
    })
}

pub(crate) fn account_label(raw: &Value) -> Option<String> {
    raw.get("login")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|login| !login.is_empty())
        .map(str::to_owned)
}

fn parse_window(name: &str, raw: &Value, reset_at: Option<String>) -> Option<Window> {
    let snapshot = raw.as_object()?;
    if snapshot.get("unlimited").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let limit = snapshot.get("entitlement").and_then(Value::as_f64);
    let remaining = snapshot
        .get("remaining")
        .or_else(|| snapshot.get("quota_remaining"))
        .and_then(Value::as_f64);
    let remaining_percent = snapshot.get("percent_remaining").and_then(Value::as_f64);
    let used = match (limit, remaining) {
        (Some(limit), Some(remaining)) => Some((limit - remaining).max(0.0)),
        _ => None,
    };
    let used_percent = remaining_percent
        .map(|remaining| (100.0 - remaining).clamp(0.0, 100.0))
        .or_else(|| match (used, limit) {
            (Some(used), Some(limit)) if limit > 0.0 => Some((used / limit) * 100.0),
            _ => None,
        });
    if limit.is_none() && remaining.is_none() && used_percent.is_none() {
        return None;
    }
    Some(Window {
        id: name.to_owned(),
        label: name.replace('_', " "),
        kind: WindowKind::Requests,
        period: Period::Unknown,
        used,
        limit,
        remaining,
        used_percent,
        reset_at,
        breakdown: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_copilot_entitlements_and_drops_unknown_fields() {
        let snapshot = parse(&json!({
            "login":"octocat",
            "copilot_plan":"individual",
            "secret":"drop-me",
            "quota_reset_date_utc":"2026-07-01T00:00:00Z",
            "quota_snapshots":{
                "premium_interactions":{
                    "entitlement":300,
                    "remaining":212,
                    "unlimited":false,
                    "internal":"drop-me"
                }
            }
        }))
        .unwrap();
        assert_eq!(
            account_label(&json!({"login":"octocat"})).as_deref(),
            Some("octocat")
        );
        assert_eq!(snapshot.windows[0].used, Some(88.0));
        assert_eq!(snapshot.windows[0].limit, Some(300.0));
        assert_eq!(snapshot.windows[0].remaining, Some(212.0));
    }
}

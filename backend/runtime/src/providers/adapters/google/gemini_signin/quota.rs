//! Gemini Code Assist `retrieveUserQuota` response normalization.

use crate::providers::quota::{Period, Snapshot, Window, WindowKind};
use serde_json::Value;

pub(crate) fn parse(raw: &Value, plan: Option<String>) -> anyhow::Result<Snapshot> {
    let buckets = raw
        .get("buckets")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("Gemini quota response has no buckets array"))?;
    let windows = buckets
        .iter()
        .enumerate()
        .filter_map(|(index, bucket)| parse_bucket(bucket, index))
        .collect::<Vec<_>>();
    if windows.is_empty() {
        anyhow::bail!("Gemini quota response has no usable buckets")
    }
    Ok(Snapshot {
        plan,
        windows,
        ..Snapshot::default()
    })
}

fn parse_bucket(bucket: &Value, index: usize) -> Option<Window> {
    let model = bucket.get("modelId").and_then(Value::as_str);
    let token_type = bucket
        .get("tokenType")
        .and_then(Value::as_str)
        .unwrap_or("quota");
    let remaining_fraction = bucket
        .get("remainingFraction")
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite());
    let remaining = bucket
        .get("remainingAmount")
        .and_then(Value::as_str)
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|value| value.is_finite());
    if remaining_fraction.is_none() && remaining.is_none() {
        return None;
    }
    let kind = match token_type.to_ascii_uppercase().as_str() {
        "REQUEST" | "REQUESTS" => WindowKind::Requests,
        "TOKEN" | "TOKENS" => WindowKind::Tokens,
        "CREDIT" | "CREDITS" => WindowKind::Credits,
        _ => WindowKind::Other,
    };
    Some(Window {
        id: format!("{}-{}", model.unwrap_or("account"), index),
        label: model.unwrap_or(token_type).to_owned(),
        kind,
        period: Period::Unknown,
        used: None,
        limit: None,
        remaining,
        used_percent: remaining_fraction.map(|fraction| (1.0 - fraction) * 100.0),
        reset_at: bucket
            .get("resetTime")
            .and_then(Value::as_str)
            .map(str::to_owned),
        breakdown: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_code_assist_bucket() {
        let snapshot = parse(
            &json!({"buckets":[{"modelId":"gemini-2.5-pro","tokenType":"REQUESTS","remainingFraction":0.75,"resetTime":"2025-10-22T16:01:15Z"}]}),
            Some("standard".to_owned()),
        )
        .unwrap();
        assert_eq!(snapshot.windows[0].kind, WindowKind::Requests);
        assert_eq!(snapshot.windows[0].used_percent, Some(25.0));
        assert_eq!(
            snapshot.windows[0].reset_at.as_deref(),
            Some("2025-10-22T16:01:15Z")
        );
    }
}

//! Only matching backend measurements belong in the composer's context display.
use kanto_contracts::conversations::sessions::ChatContextUsage;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Usage {
    pub used: Option<u64>,
    pub window: Option<u64>,
    pub costs: [Option<f64>; 4],
}

pub(crate) fn project(
    usage: Option<&ChatContextUsage>,
    chat_id: i64,
    provider: &str,
    model: &str,
    model_window: Option<u64>,
) -> Usage {
    let usage =
        usage.filter(|u| u.chat_id == chat_id && u.provider_id == provider && u.model_id == model);
    Usage {
        used: usage.and_then(|u| u.input_tokens.checked_add(u.output_tokens)),
        window: model_window
            .or_else(|| usage.and_then(|u| u.context_window))
            .filter(|w| *w > 0),
        costs: usage
            .map(|u| {
                [
                    u.input_cost,
                    u.cache_read_cost,
                    u.cache_write_cost,
                    u.output_cost,
                ]
            })
            .unwrap_or([None; 4])
            .map(|cost| cost.filter(|value| value.is_finite() && *value >= 0.0)),
    }
}

impl Usage {
    pub fn total_cost(self) -> Option<f64> {
        self.costs.into_iter().try_fold(0.0, |total, cost| {
            let next = total + cost?;
            next.is_finite().then_some(next)
        })
    }
    pub fn percent(self) -> Option<f64> {
        Some(((self.used? as f64 / self.window? as f64) * 100.0).clamp(0.0, 100.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> ChatContextUsage {
        ChatContextUsage {
            chat_id: 7,
            provider_id: "provider".into(),
            model_id: "model".into(),
            input_tokens: 20,
            output_tokens: 30,
            context_window: Some(100),
            input_cost: Some(1.0),
            cache_read_cost: Some(2.0),
            cache_write_cost: Some(3.0),
            output_cost: Some(4.0),
        }
    }
    #[test]
    fn absent_or_other_scope_usage_never_becomes_zero_or_stale_cost() {
        let usage = fixture();
        for (chat, provider, model) in [
            (8, "provider", "model"),
            (7, "other", "model"),
            (7, "provider", "other"),
        ] {
            let projected = project(Some(&usage), chat, provider, model, Some(200));
            assert_eq!(projected.used, None);
            assert_eq!(projected.window, Some(200));
            assert_eq!(projected.total_cost(), None);
            assert_eq!(projected.percent(), None);
        }
        assert_eq!(project(None, 7, "provider", "model", None).costs, [None; 4]);
        let projected = project(Some(&usage), 7, "provider", "model", None);
        assert_eq!(projected.percent(), Some(50.0));
        assert_eq!(projected.total_cost(), Some(10.0));
    }
    #[test]
    fn invalid_counts_windows_and_costs_stay_unknown() {
        let mut usage = fixture();
        usage.input_tokens = u64::MAX;
        usage.context_window = Some(0);
        usage.output_cost = Some(f64::NAN);
        let projected = project(Some(&usage), 7, "provider", "model", None);
        assert_eq!(projected.used, None);
        assert_eq!(projected.window, None);
        assert_eq!(projected.total_cost(), None);
        usage.output_cost = Some(-1.0);
        assert_eq!(
            project(Some(&usage), 7, "provider", "model", None).total_cost(),
            None
        );
    }
}

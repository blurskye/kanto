//! Durable observed Kanto traffic. Uses existing admission/provider settlement owners, never
//! performs inference, metadata refresh or a second execution loop.
use crate::storage::db::{queries::providers::usage_reporting as queries, Database, Transaction};
use kanto_contracts::providers::{quota::SubjectSnapshot, usage::reporting::*};
use std::collections::BTreeMap;

pub mod aggregation;
#[cfg(test)]
mod tests;

/// Backend-only observation: principal is frozen by runtime admission, not public request JSON.
pub struct AttemptObservation {
    pub principal_id: String,
    pub attempt: AttemptView,
}
#[derive(Clone)]
pub struct UsageReporting {
    database: Database,
}
impl UsageReporting {
    pub fn new(database: Database) -> Self {
        Self { database }
    }
    pub async fn record_attempt(&self, observation: &AttemptObservation) -> anyhow::Result<()> {
        let mut tx = self.database.write_transaction().await?;
        Self::record_attempt_in(&mut tx, observation).await?;
        tx.commit().await
    }
    /// Logical routing custody and Pending reporting commit in one writer, so
    /// restart cannot strand an unreported reservation or a phantom request.
    pub(crate) async fn record_attempt_in(
        tx: &mut Transaction<'_>,
        observation: &AttemptObservation,
    ) -> anyhow::Result<()> {
        validate_attempt(&observation.attempt)?;
        anyhow::ensure!(
            observation.attempt.revision == 0 && observation.attempt.outcome == Outcome::Pending,
            "Usage admission must precede dispatch"
        );
        anyhow::ensure!(
            observation.attempt.tokens == Tokens::default() && observation.attempt.costs.is_empty(),
            "Admission has no measured usage"
        );
        if !queries::insert_attempt_in(tx, &observation.principal_id, &observation.attempt).await? {
            let existing = queries::attempt_in(
                tx,
                &observation.principal_id,
                &observation.attempt.attempt_id,
            )
            .await?;
            anyhow::ensure!(
                existing.as_ref() == Some(&observation.attempt),
                "Usage operation identity is unavailable or already changed"
            );
        }
        Ok(())
    }
    pub async fn settle_attempt(
        &self,
        observation: &AttemptObservation,
        expected_revision: u64,
    ) -> anyhow::Result<()> {
        let mut tx = self.database.write_transaction().await?;
        Self::settle_attempt_in(&mut tx, observation, expected_revision).await?;
        tx.commit().await
    }
    /// Existing provider pump shares this transaction with its route custody
    /// settlement. Neither side can publish half a terminal usage fact.
    pub(crate) async fn settle_attempt_in(
        tx: &mut Transaction<'_>,
        observation: &AttemptObservation,
        expected_revision: u64,
    ) -> anyhow::Result<()> {
        let row = &observation.attempt;
        validate_attempt(row)?;
        anyhow::ensure!(
            expected_revision < i64::MAX as u64 && row.revision == expected_revision + 1,
            "Invalid usage revision"
        );
        let existing = queries::attempt_in(tx, &observation.principal_id, &row.attempt_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Usage attempt was not admitted"))?;
        if existing == *row {
            return Ok(());
        }
        let mut original_route = existing.route.clone();
        original_route.observed_tier = row.route.observed_tier.clone();
        anyhow::ensure!(
            existing.logical_id == row.logical_id
                && existing.logical_started_at == row.logical_started_at
                && existing.started_at == row.started_at
                && existing.run_id == row.run_id
                && existing.project_id == row.project_id
                && existing.agent_id == row.agent_id
                && existing.operation == row.operation
                && existing.origin == row.origin
                && original_route == row.route
                && existing.failover_reason == row.failover_reason
                && row.observed_at >= existing.observed_at,
            "Usage correction cannot rewrite provenance"
        );
        // A cancelled attempt stays cancelled even when usage arrives later. Unknown may be reconciled.
        anyhow::ensure!(
            existing.outcome == Outcome::Pending
                || existing.outcome == Outcome::Unknown
                || existing.outcome == row.outcome,
            "Usage correction cannot rewrite settled outcome"
        );
        anyhow::ensure!(
            queries::revise_attempt_in(tx, &observation.principal_id, row, expected_revision)
                .await?,
            "Usage revision changed"
        );
        if let Some(total) = row.tokens.total {
            // An actual adapter total is a correction to ONE commitment, not
            // another charge. Unknown/partial custody stays active; measured
            // usage alone cannot establish completion or authorize replay.
            crate::storage::db::queries::providers::pools::reconcile_reported_tokens_in(
                tx,
                &observation.principal_id,
                &row.attempt_id,
                total,
            )
            .await?;
        }
        Ok(())
    }
    pub async fn requests(
        &self,
        principal: &str,
        query: UsageQuery,
    ) -> anyhow::Result<RequestPage> {
        authorize(&self.database, principal).await?;
        validate_query(&query)?;
        let (rows, next) = queries::requests(&self.database, principal, &query).await?;
        let mut requests: Vec<LogicalRequest> = vec![];
        for row in rows {
            if let Some(last) = requests.last_mut().filter(|r| r.id == row.logical_id) {
                last.attempts.push(row);
            } else {
                requests.push(LogicalRequest {
                    id: row.logical_id.clone(),
                    attempts: vec![row],
                });
            }
        }
        authorize(&self.database, principal).await?;
        Ok(RequestPage {
            requests,
            next,
            observed_at: now(),
        })
    }
    pub async fn report(&self, principal: &str, query: UsageQuery) -> anyhow::Result<UsageReport> {
        authorize(&self.database, principal).await?;
        validate_query(&query)?;
        let mut rows = queries::report_rows(&self.database, principal, &query).await?;
        let truncated = rows.len() > 20000;
        rows.truncate(20000);
        let collection_started_at = queries::collection_start(&self.database, principal).await?;
        for row in &rows {
            validate_attempt(row)?;
        }
        authorize(&self.database, principal).await?;
        let report = aggregation::report(query, &rows, now(), collection_started_at, truncated);
        anyhow::ensure!(
            serde_json::to_vec(&report)?.len() <= 3 * 1024 * 1024,
            "Report exceeds transport bound; narrow filters or granularity"
        );
        Ok(report)
    }
    /// Parent calls AFTER revision-CAS publication of a successful authenticated observation.
    /// Freshness and ordinary permission are adapter facts; never infer permission from time.
    pub async fn record_quota(&self, principal: &str, row: &SubjectSnapshot) -> anyhow::Result<()> {
        authorize(&self.database, principal).await?;
        validate_quota(row)?;
        let key = subject_key(row);
        anyhow::ensure!(
            queries::publish_quota(&self.database, principal, &key, row).await?,
            "Quota publication revision changed"
        );
        Ok(())
    }
    pub async fn quota(
        &self,
        principal: &str,
        account: &str,
    ) -> anyhow::Result<Option<SubjectSnapshot>> {
        authorize(&self.database, principal).await?;
        let result = queries::quota(&self.database, principal, account).await?;
        authorize(&self.database, principal).await?;
        Ok(result)
    }
    pub async fn accounts(&self, principal: &str) -> anyhow::Result<Vec<AccountUsage>> {
        authorize(&self.database, principal).await?;
        let rows = queries::accounts(&self.database, principal).await?;
        let mut latest_resets: BTreeMap<String, ResetOperation> =
            crate::storage::db::queries::providers::reset_operations::latest_per_account(
                &self.database,
                principal,
            )
            .await?
            .into_iter()
            .map(|operation| (operation.account_id.clone(), operation))
            .collect();
        anyhow::ensure!(
            rows.len() <= 500,
            "Account monitoring bound exceeded; narrow provider scope"
        );
        let mut result = vec![];
        for (account_id, provider_id, label, enabled, payload, quota_payload) in rows {
            let observation = payload
                .map(
                    |p| -> anyhow::Result<crate::providers::accounts::observation::Observation> {
                        anyhow::ensure!(
                            p.len() <= 4 * 1024 * 1024,
                            "Invalid account observation size"
                        );
                        Ok(serde_json::from_str::<
                            crate::providers::accounts::observation::Observation,
                        >(&p)?)
                    },
                )
                .transpose()?;
            let mut cached_usage =
                observation.map(|o| kanto_contracts::providers::usage::ProviderUsageView {
                    provider_id: provider_id.clone(),
                    account_id: account_id.clone(),
                    usage: o.usage,
                    cached_at: o.cached_at,
                });
            let unpriced_credit_quantity = cached_usage.as_mut().and_then(|view| {
                let (usage, quantity) = crate::providers::accounts::observation::reportable_usage(
                    &provider_id,
                    view.usage.clone(),
                );
                view.usage = usage;
                quantity
            });
            let plan = cached_usage
                .as_ref()
                .and_then(|u| match &u.usage.subscription_quota {
                    kanto_contracts::providers::quota::Status::Available(s) => s.plan.clone(),
                    _ => None,
                });
            let quota = quota_payload
                .map(|p| -> anyhow::Result<SubjectSnapshot> {
                    anyhow::ensure!(p.len() <= 128 * 1024, "Invalid quota record size");
                    let q: SubjectSnapshot = serde_json::from_str(&p)?;
                    validate_quota(&q)?;
                    Ok(q)
                })
                .transpose()?;
            let latest_reset = latest_resets.remove(&account_id);
            result.push(AccountUsage {
                reset_support: crate::providers::resets::support(&provider_id),
                latest_reset,
                account_id,
                provider_id,
                label,
                enabled,
                plan,
                quota,
                cached_usage,
                unpriced_credit_quantity,
            });
        }
        authorize(&self.database, principal).await?;
        anyhow::ensure!(
            serde_json::to_vec(&result)?.len() <= 3 * 1024 * 1024,
            "Account monitoring exceeds transport bound; narrow account scope"
        );
        Ok(result)
    }
}

pub(crate) async fn authorize(database: &Database, principal: &str) -> anyhow::Result<()> {
    crate::providers::accounts::observation::provider_principal(database, principal).await
}
pub fn validate_query(q: &UsageQuery) -> anyhow::Result<()> {
    anyhow::ensure!(
        q.from >= 0
            && q.until > q.from
            && q.until <= 253_402_300_799
            && q.until - q.from <= 90 * 86400,
        "Usage range must be within 90 days"
    );
    let offset = i64::from(q.utc_offset_minutes) * 60;
    anyhow::ensure!(
        (q.until - 1 + offset).div_euclid(q.granularity.seconds())
            - (q.from + offset).div_euclid(q.granularity.seconds())
            + 1
            <= 744,
        "Too many report buckets"
    );
    anyhow::ensure!(
        (-840..=840).contains(&q.utc_offset_minutes)
            && (1..=100).contains(&q.page_size)
            && q.search.len() <= 256,
        "Invalid reporting bounds"
    );
    for id in [
        &q.provider_id,
        &q.account_id,
        &q.pool_id,
        &q.alias_id,
        &q.model_id,
        &q.project_id,
        &q.agent_id,
        &q.operation,
    ]
    .into_iter()
    .flatten()
    {
        bounded(id)?;
    }
    if let Some(c) = &q.cursor {
        bounded(&c.logical_id)?;
        anyhow::ensure!(
            c.started_at >= q.from && c.started_at < q.until,
            "Invalid page cursor"
        );
    }
    Ok(())
}
pub(crate) fn bounded(value: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        !value.is_empty() && value.len() <= 256 && !value.chars().any(char::is_control),
        "Invalid usage identifier"
    );
    Ok(())
}
pub(crate) fn validate_attempt(row: &AttemptView) -> anyhow::Result<()> {
    for id in [
        &row.logical_id,
        &row.attempt_id,
        &row.route.provider_id,
        &row.route.account_id,
        &row.route.model_id,
        &row.route.protocol,
        &row.operation,
    ] {
        bounded(id)?;
    }
    anyhow::ensure!(
        !row.route.account_label.is_empty() && row.route.account_label.len() <= 4096,
        "Invalid usage label size"
    );
    anyhow::ensure!(
        row.revision <= i64::MAX as u64
            && row.logical_started_at >= 0
            && row.started_at >= row.logical_started_at
            && row.observed_at >= row.started_at
            && row.observed_at <= 253_402_300_799,
        "Invalid usage measurement time"
    );
    if let Some(code) = &row.failover_reason {
        anyhow::ensure!(
            code.len() <= 64
                && code
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b == b'_' || b.is_ascii_digit()),
            "Failover reason must be a safe classification code"
        );
    }
    for value in [
        row.tokens.input,
        row.tokens.output,
        row.tokens.cached_input,
        row.tokens.cache_write,
        row.tokens.reasoning,
        row.tokens.total,
    ]
    .into_iter()
    .flatten()
    {
        anyhow::ensure!(
            value <= 1_000_000_000_000,
            "Usage token measurement exceeds bounds"
        );
    }
    for id in [
        &row.run_id,
        &row.project_id,
        &row.agent_id,
        &row.route.pool_id,
        &row.route.alias_id,
        &row.route.requested_tier,
        &row.route.observed_tier,
    ]
    .into_iter()
    .flatten()
    {
        bounded(id)?;
    }
    anyhow::ensure!(row.tokens.source.len() <= 256, "Invalid token provenance");
    if row.tokens.input.is_some() || row.tokens.output.is_some() || row.tokens.total.is_some() {
        bounded(&row.tokens.source)?;
    }
    anyhow::ensure!(
        row.costs.len() <= 3 && serde_json::to_vec(row)?.len() <= 32768,
        "Usage record exceeds bounds"
    );
    let mut costs = std::collections::BTreeSet::new();
    for c in &row.costs {
        anyhow::ensure!(
            c.millionths <= 1_000_000_000_000
                && c.currency.len() == 3
                && c.currency.bytes().all(|b| b.is_ascii_uppercase())
                && costs.insert((c.currency.clone(), c.basis)),
            "Invalid or duplicate cost denomination"
        );
        bounded(&c.source)?;
        if c.basis != CostBasis::ProviderBilled {
            anyhow::ensure!(
                c.price_version.is_some() && c.priced_at.is_some(),
                "Estimated costs need dated price provenance"
            );
        }
    }
    Ok(())
}
pub(crate) fn validate_quota(row: &SubjectSnapshot) -> anyhow::Result<()> {
    bounded(&row.account_id)?;
    bounded(&row.provider_id)?;
    bounded(&row.source)?;
    if let Some(subject) = &row.verified_subject {
        bounded(subject)?;
    }
    anyhow::ensure!(
        row.revision <= i64::MAX as u64
            && row.observed_at >= 0
            && row.fresh_until >= row.observed_at
            && row.fresh_until - row.observed_at <= 3600
            && row.windows.len() <= 64
            && row.benefits.as_ref().is_none_or(|v| v.len() <= 100),
        "Invalid quota bounds"
    );
    anyhow::ensure!(
        row.fresh_until <= 253_402_300_799
            && row.available_reset_count.is_none_or(|v| v <= 1_000_000)
            && serde_json::to_vec(row)?.len() <= 128 * 1024,
        "Quota envelope exceeds bounds"
    );
    let mut benefit_ids = std::collections::BTreeSet::new();
    if let Some(benefits) = &row.benefits {
        for b in benefits {
            bounded(&b.id)?;
            anyhow::ensure!(
                benefit_ids.insert(&b.id)
                    && b.affected_windows.len() <= 64
                    && b.expires_at
                        .is_none_or(|v| (0..=253_402_300_799).contains(&v)),
                "Invalid reset benefit"
            );
            for id in &b.affected_windows {
                bounded(id)?;
            }
        }
    }
    let mut ids = std::collections::BTreeSet::new();
    for m in &row.windows {
        bounded(&m.window.id)?;
        bounded(&m.unit)?;
        bounded(&m.semantics)?;
        anyhow::ensure!(ids.insert(&m.window.id), "Duplicate quota window");
        for value in [
            m.window.used,
            m.window.limit,
            m.window.remaining,
            m.window.used_percent,
        ]
        .into_iter()
        .flatten()
        {
            anyhow::ensure!(value.is_finite() && value >= 0.0, "Invalid quota measure");
        }
    }
    Ok(())
}
pub(crate) fn subject_key(row: &SubjectSnapshot) -> String {
    match &row.verified_subject {
        Some(s) => format!("subject:{s}"),
        None => format!("account:{}", row.account_id),
    }
}
pub(crate) fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

/// Router consumes a scoped, current fact. Expired/unknown observations do not become capacity.
#[derive(Debug, Clone, PartialEq)]
pub struct QuotaDecision {
    pub subject_key: String,
    pub revision: u64,
    pub confirmed_exhausted: Option<bool>,
    pub observed_at: i64,
    pub fresh_until: i64,
    pub fresh: bool,
    pub comparison_group: Option<String>,
    pub remaining_ppm: Option<u32>,
    pub next_reset_at: Option<i64>,
}

/// Compare only documented ordinary percent windows from the same provider.
/// Window IDs and durations are part of the group, never account identity.
fn quota_ranking(row: &SubjectSnapshot) -> Option<(String, u32, Option<i64>)> {
    use kanto_contracts::providers::quota::Period;
    if !matches!(row.provider_id.as_str(), "openai" | "claude") {
        return None;
    }
    let mut windows = row
        .windows
        .iter()
        .filter(|w| match row.provider_id.as_str() {
            "openai" => matches!(w.window.id.as_str(), "primary" | "secondary"),
            _ => matches!(w.window.id.as_str(), "five_hour" | "seven_day"),
        })
        .collect::<Vec<_>>();
    windows.sort_by_key(|w| &w.window.id);
    if windows.is_empty() {
        return None;
    }
    let mut group = format!("{}:ordinary", row.provider_id);
    let mut remaining = 1_000_000;
    let mut resets = Vec::new();
    for w in windows {
        if w.unit != "provider_allowance_percent"
            || w.semantics != format!("{}:ordinary:{}", row.provider_id, w.window.id)
        {
            return None;
        }
        let seconds = match &w.window.period {
            Period::Rolling { seconds } => *seconds,
            Period::Weekly if row.provider_id == "claude" => 604_800,
            _ => return None,
        };
        if seconds == 0 {
            return None;
        }
        let used = w
            .window
            .used_percent
            .filter(|v| v.is_finite() && (0.0..=100.0).contains(v))?;
        group.push_str(&format!(":{}:{seconds}", w.window.id));
        remaining = remaining.min(((100.0 - used) * 10_000.0).round() as u32);
        resets.push(
            w.window
                .reset_at
                .as_deref()
                .and_then(|v| chrono::DateTime::parse_from_rfc3339(v).ok())
                .map(|v| v.timestamp()),
        );
    }
    // Do not guess a reset for an unreported ordinary window.
    let reset = resets
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .and_then(|values| values.into_iter().min());
    Some((group, remaining, reset))
}
pub async fn quota_decision(
    database: &Database,
    principal: &str,
    provider: &str,
    account: &str,
    now: i64,
) -> anyhow::Result<Option<QuotaDecision>> {
    let selected = crate::providers::accounts::observation::owned_account(
        database, principal, provider, account,
    )
    .await?;
    anyhow::ensure!(selected.enabled, "Account is disabled");
    let mut sample = queries::quota(database, principal, account).await?;
    // Ordinary account discovery already carries authenticated allowance facts.
    // Use those too, without requiring the reset-specific manual check path.
    if sample.as_ref().is_none_or(|q| q.fresh_until <= now) {
        let (revision, observation) = crate::providers::accounts::observation::account_observation(
            database, principal, provider, account,
        )
        .await?;
        if sample
            .as_ref()
            .is_none_or(|q| observation.cached_at > q.observed_at)
        {
            sample = Some(
                crate::providers::accounts::observation::quota_reporting_snapshot(
                    provider,
                    account,
                    u64::try_from(revision)?,
                    &observation,
                ),
            );
        }
    }
    Ok(sample.map(|row| {
        let fresh = row.observed_at <= now && now < row.fresh_until;
        let ranking = fresh.then(|| quota_ranking(&row)).flatten();
        QuotaDecision {
            comparison_group: ranking.as_ref().map(|r| r.0.clone()),
            remaining_ppm: ranking.as_ref().map(|r| r.1),
            next_reset_at: ranking.and_then(|r| r.2),
            subject_key: subject_key(&row),
            revision: row.revision,
            observed_at: row.observed_at,
            fresh_until: row.fresh_until,
            fresh,
            confirmed_exhausted: if fresh {
                row.ordinary_usage_allowed.map(|v| !v)
            } else {
                None
            },
        }
    }))
}

//! Publish verified capacity constraints and record exact rejection cooldowns.

use super::*;

pub(crate) fn target_capacity_key(exact: &ExactRoute) -> anyhow::Result<String> {
    Ok(format!(
        "target:{}",
        uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_URL, &serde_json::to_vec(exact)?)
    ))
}
pub(crate) async fn record_rejection_cooldown(
    database: &Database,
    rejection: &ConfirmedRejection,
    route: &ConcreteRoute,
    now: i64,
) -> anyhow::Result<()> {
    let Some(until) = rejection.cooldown_until else {
        return Ok(());
    };
    if until <= now {
        return Ok(());
    }
    if rejection.route != route.exact() || !rejection.domain.blocks(route) {
        return Err(Failure::Denied.into());
    }
    let mut tx = database.write_transaction().await?;
    record_rejection_cooldown_in(&mut tx, rejection, route, now).await?;
    tx.commit().await
}
pub(crate) async fn record_rejection_cooldown_in(
    tx: &mut Transaction<'_>,
    rejection: &ConfirmedRejection,
    route: &ConcreteRoute,
    now: i64,
) -> anyhow::Result<()> {
    if rejection.route != route.exact() || !rejection.domain.blocks(route) {
        return Err(Failure::Denied.into());
    }
    if let Some(until) = rejection.cooldown_until.filter(|until| *until > now) {
        queries::extend_cooldown(
            tx,
            &rejection.domain.capacity_key()?,
            until.min(now.saturating_add(3600)),
            now,
        )
        .await?;
    }
    Ok(())
}

/// Adapter/usage publication seam, backend-only. Must represent every applicable
/// constraint; stale exhaustion remains blocked until refreshed, never auto-reset.
pub(crate) async fn publish_capacity(
    database: &Database,
    principal: &str,
    provider: &str,
    account: &str,
    mut facts: CapacityFacts,
    verified_subject: Option<&VerifiedQuotaSubject>,
    expected_revision: i64,
) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    authorize(&mut tx, principal).await?;
    if !queries::account_snapshots(&mut tx, principal)
        .await?
        .iter()
        .any(|a| a.account_id == account && a.provider_id == provider)
        || !(1..=256).contains(&facts.max_concurrent)
        || facts.valid_until < facts.observed_at
        || facts.valid_until.saturating_sub(facts.observed_at) > 3600
        || facts.remaining_ppm.is_some_and(|p| p > 1_000_000)
        || facts.remaining_ppm.is_some() != facts.comparison_group.is_some()
        || expected_revision < 0
        || expected_revision == i64::MAX
    {
        return Err(Failure::Denied.into());
    }
    facts.key = match verified_subject {
        Some(subject) => {
            let key = subject.key()?;
            if !queries::bind_subject(&mut tx, account, &key).await? {
                return Err(Failure::Conflict.into());
            }
            key
        }
        None => format!("account:{account}"),
    };
    facts.revision = expected_revision + 1;
    if !queries::publish_capacity(&mut tx, &facts, expected_revision).await? {
        return Err(Failure::Conflict.into());
    }
    tx.commit().await
}

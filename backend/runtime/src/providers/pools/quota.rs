//! Best-effort allowance refresh and verified quota publication before routing.
use super::*;
use futures_util::{stream::FuturesUnordered, StreamExt};

const REFRESH_BUDGET: std::time::Duration = std::time::Duration::from_secs(3);
const REFRESH_INTERVAL: i64 = 180;

async fn within_refresh_budget<T>(
    refresh: impl std::future::Future<Output = T>,
) -> Result<T, tokio::time::error::Elapsed> {
    tokio::time::timeout(REFRESH_BUDGET, refresh).await
}

#[cfg(test)]
#[tokio::test(start_paused = true)]
async fn the_refresh_budget_bounds_a_hanging_refresh_to_three_seconds() {
    let start = tokio::time::Instant::now();
    assert!(within_refresh_budget(std::future::pending::<()>())
        .await
        .is_err());
    assert_eq!(start.elapsed(), std::time::Duration::from_secs(3));
}

/// Continuing chats use passive response observations. Only route selection for
/// a new/unavailable preference needs a bounded best-effort allowance read.
pub(crate) async fn refresh_pool_usage(
    context: &crate::runs::coordinator::RunContext<'_>,
    request: &crate::runs::context::AdmittedRunRequest,
    run: &str,
    selected: &AcceptedSelection,
    required: &CapabilityRequirements,
    continuity: &Continuity,
) {
    if !selected.is_pool() {
        return;
    }
    let refresh = async {
        let preferred = match continuity {
            Continuity::Portable { preferred } | Continuity::Http { preferred } => {
                preferred.as_ref()
            }
            Continuity::Opaque(owner) => Some(owner),
        };
        if let Some(preferred) = preferred {
            let mut tx = context.database.transaction().await?;
            let candidates = routing::candidates(
                &mut tx,
                selected,
                required,
                continuity,
                crate::providers::usage_reporting::now(),
            )
            .await?;
            if candidates
                .iter()
                .any(|c| c.view.reasons.is_empty() && c.route.exact() == *preferred)
            {
                return Ok::<(), anyhow::Error>(());
            }
        }
        let mut accounts = BTreeSet::new();
        let pending = FuturesUnordered::new();
        for route in selected.exact_targets() {
            if matches!(route.provider_id.as_str(), "openai" | "claude")
                && accounts.insert(route.account_id.clone())
            {
                pending.push(async move {
                    if let Err(error) =
                        refresh_usage_if_expired(context, request, run, &route, None).await
                    {
                        tracing::debug!(error = %error, "Allowance refresh unavailable");
                    }
                    if let Err(error) = synchronize_usage_quota(
                        context.database,
                        selected.principal(),
                        &route.provider_id,
                        &route.account_id,
                        crate::providers::usage_reporting::now(),
                    )
                    .await
                    {
                        tracing::debug!(error = %error, "Allowance synchronization unavailable");
                    }
                });
            }
        }
        pending.collect::<Vec<_>>().await;
        Ok(())
    };
    match within_refresh_budget(refresh).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => tracing::debug!(error = %error, "Allowance refresh unavailable"),
        Err(_) => tracing::debug!("Allowance refresh timed out; routing with cached facts"),
    }
}

/// After an opted-in reset, obtain fresh allowance evidence through the new
/// run's ordinary guarded read path. Never spend a reset credit.
pub(crate) async fn refresh_resumed_usage(
    context: &crate::runs::coordinator::RunContext<'_>,
    request: &crate::runs::context::AdmittedRunRequest,
    run: &str,
) -> anyhow::Result<()> {
    let Some(ModelSelection::Direct {
        provider_id,
        account_id,
        model_id,
        protocol,
    }) = request.model_selection.as_ref()
    else {
        return Ok(());
    };
    if !matches!(provider_id.as_str(), "openai" | "claude") {
        return Ok(());
    }
    let Some(reset) =
        crate::storage::db::queries::runs::resume::continued_after_reset(context.database, run)
            .await?
    else {
        return Ok(());
    };
    let route = ExactRoute {
        provider_id: provider_id.clone(),
        account_id: account_id.clone(),
        model_id: model_id.clone(),
        protocol: *protocol,
    };
    let _ = within_refresh_budget(refresh_usage_if_expired(
        context,
        request,
        run,
        &route,
        Some(reset),
    ))
    .await;
    synchronize_usage_quota(
        context.database,
        request.execution_principal().ok_or(Failure::Denied)?,
        provider_id,
        account_id,
        crate::providers::usage_reporting::now(),
    )
    .await
}

/// Reuse the account-bound read-only discovery path only when its facts expire.
/// Provider response observations normally keep this cache warm.
async fn refresh_usage_if_expired(
    context: &crate::runs::coordinator::RunContext<'_>,
    request: &crate::runs::context::AdmittedRunRequest,
    run: &str,
    route: &ExactRoute,
    after_reset: Option<i64>,
) -> anyhow::Result<()> {
    let principal = request.execution_principal().ok_or(Failure::Denied)?;
    let _refresh = context.credentials.try_lock_account(&route.account_id)?;
    let now = crate::providers::usage_reporting::now();
    let reporting =
        crate::providers::usage_reporting::UsageReporting::new(context.database.clone());
    if crate::providers::usage_reporting::quota_decision(
        context.database,
        principal,
        &route.provider_id,
        &route.account_id,
        now,
    )
    .await?
    .is_some_and(|q| match after_reset {
        Some(reset) => q.observed_at >= reset,
        None => q.fresh || now.saturating_sub(q.observed_at) < REFRESH_INTERVAL,
    }) {
        return Ok(());
    }
    let (revision, observation) = crate::providers::accounts::observation::account_observation(
        context.database,
        principal,
        &route.provider_id,
        &route.account_id,
    )
    .await?;
    let mut sample = reporting
        .quota(principal, &route.account_id)
        .await?
        .unwrap_or_else(|| {
            crate::providers::accounts::observation::quota_reporting_snapshot(
                &route.provider_id,
                &route.account_id,
                revision as u64,
                &observation,
            )
        });
    // An attempted read, including one cancelled by the overall timeout, must
    // not cause another provider round trip next turn. Never mark it fresh.
    sample.observed_at = now;
    sample.fresh_until = now;
    sample.source = format!("{}:allowance_refresh_attempt", route.provider_id);
    reporting.record_quota(principal, &sample).await?;
    let adapter = crate::providers::adapters::account_adapter(
        context.database,
        &route.provider_id,
        Some(&route.account_id),
    )
    .await
    .map_err(|_| Failure::Denied)?;
    let guard = crate::runs::execution::dispatch::provider_http_guard_with_receipt(
        context, request, run, None,
    );
    let client = crate::providers::data::AdapterClient::capture_account(
        context.database,
        &context.credentials,
        &context.handles.provider_operations,
        principal,
        adapter,
        &route.account_id,
    )
    .await?
    .with_dispatch_guard(guard.clone())
    .with_token_received(crate::credentials::service::rotation_callback(
        context.database,
        &context.credentials,
        Some(&route.account_id),
    ));
    let credential = crate::credentials::service::credential(
        context.database,
        &context.credentials,
        &route.account_id,
    )
    .await?
    .ok_or(Failure::Denied)?;
    let account =
        crate::storage::db::queries::providers::account_by_id(context.database, &route.account_id)
            .await?
            .ok_or(Failure::Denied)?;
    let remote = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        adapter.refresh_remote(&client, &credential, &account.region),
    )
    .await??;
    if let Some(credential) = &remote.updated_credential {
        crate::credentials::service::rotate_credential(
            context.database,
            &context.credentials,
            &route.account_id,
            credential,
        )
        .await?;
    }
    guard.authorize().await?;
    let observation = crate::providers::accounts::observation::Observation::from_remote(
        &route.provider_id,
        &remote,
        crate::providers::usage_reporting::now(),
    )?;
    let snapshot = crate::providers::accounts::observation::quota_reporting_snapshot(
        &route.provider_id,
        &route.account_id,
        u64::try_from(revision)?,
        &observation,
    );
    reporting.record_quota(principal, &snapshot).await
}

pub(crate) async fn synchronize_usage_quota(
    database: &Database,
    principal: &str,
    provider: &str,
    account: &str,
    now: i64,
) -> anyhow::Result<()> {
    let Some(decision) = crate::providers::usage_reporting::quota_decision(
        database, principal, provider, account, now,
    )
    .await?
    else {
        return Ok(());
    };
    // An elapsed/stale sample is not proof that an exhausted account recovered.
    if !decision.fresh {
        return Ok(());
    }
    let mut tx = database.write_transaction().await?;
    authorize(&mut tx, principal).await?;
    let selected = queries::account_snapshot(&mut tx, principal, account, false)
        .await?
        .filter(|a| a.provider_id == provider)
        .ok_or(Failure::Denied)?;
    if !selected.enabled
        || !selected.valid
        || u64::try_from(selected.revision)? != decision.revision
    {
        return Err(Failure::Conflict.into());
    }
    let key = if let Some(subject) = decision.subject_key.strip_prefix("subject:") {
        if !valid_id(subject) {
            return Err(Failure::Denied.into());
        }
        // The current reporting seam proves identity within the provider. A
        // concrete gateway adapter with globally verified upstream issuer may
        // instead call publish_capacity with that VerifiedQuotaSubject directly.
        let key = VerifiedQuotaSubject {
            issuer: provider.into(),
            identity: subject.into(),
        }
        .key()?;
        if !queries::bind_subject(&mut tx, account, &key).await? {
            // An active unbound request must finish before rebinding. Keep the
            // account's existing limits and let routing consider other members.
            tx.rollback().await?;
            return Ok(());
        }
        key
    } else {
        if decision.subject_key != format!("account:{account}") {
            return Err(Failure::Denied.into());
        }
        format!("account:{account}")
    };
    let previous = queries::capacity_facts(&mut tx, &key).await?;
    // A cached read is not a new observation. Order publications across accounts
    // by their source time, even when the blocked value did not change.
    if previous
        .as_ref()
        .is_some_and(|f| f.observed_at >= decision.observed_at)
    {
        tx.commit().await?;
        return Ok(());
    }
    let revision = previous.as_ref().map_or(0, |f| f.revision);
    let next = revision.checked_add(1).ok_or(Failure::Conflict)?;
    let facts = CapacityFacts {
        key,
        revision: next,
        max_concurrent: previous.as_ref().map_or(1, |f| f.max_concurrent),
        quota_blocked: decision
            .confirmed_exhausted
            .or(previous.as_ref().and_then(|f| f.quota_blocked)),
        comparison_group: decision.comparison_group,
        remaining_ppm: decision.remaining_ppm,
        next_reset_at: decision.next_reset_at,
        cooldown_until: previous.as_ref().and_then(|f| f.cooldown_until),
        observed_at: decision.observed_at,
        valid_until: decision.fresh_until,
    };
    if !queries::publish_capacity(&mut tx, &facts, revision).await? {
        return Err(Failure::Conflict.into());
    }
    tx.commit().await
}

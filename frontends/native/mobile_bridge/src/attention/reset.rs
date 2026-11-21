//! The phone keeps an unconfirmed reset request outside any one open view.

use crate::api::{PhoneResetOperation, PhoneResetState, PhoneResetView};
use crate::machines::{self, describe};
use kanto_client::{connection::ClientError, providers::usage_reporting::UsageReportingConnection};
use kanto_contracts::providers::usage::reporting::{
    AccountUsage, RedeemReset, RefreshResetQuota, ResetOperation, ResetState, ResetSupport,
};
use kanto_frontend_shared::presentation::resets::is_final;
use std::{
    collections::{btree_map::Entry, BTreeMap},
    sync::{LazyLock, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

type Target = (String, String, String);
#[derive(Default)]
struct Pending(BTreeMap<Target, RedeemReset>);

static PENDING: LazyLock<Mutex<Pending>> = LazyLock::new(Mutex::default);

impl Pending {
    // This is the only path that chooses a new operation. An existing entry means
    // we must read that operation, even if the current quota has a new revision.
    fn reserve(&mut self, target: Target, revision: u64) -> Result<RedeemReset, RedeemReset> {
        match self.0.entry(target) {
            Entry::Occupied(entry) => Err(entry.get().clone()),
            Entry::Vacant(entry) => {
                let (_, provider_id, account_id) = entry.key().clone();
                Ok(entry
                    .insert(RedeemReset {
                        provider_id,
                        account_id,
                        operation_id: format!("reset-{}", crate::attachments::operation_id()),
                        expected_quota_revision: revision,
                    })
                    .clone())
            }
        }
    }
}

fn pending(target: &Target) -> Option<RedeemReset> {
    PENDING.lock().unwrap().0.get(target).cloned()
}

fn clear(target: &Target, request: &RedeemReset) {
    let mut entries = PENDING.lock().unwrap();
    if entries.0.get(target) == Some(request) {
        entries.0.remove(target);
    }
}

fn body(operation: ResetOperation) -> PhoneResetOperation {
    PhoneResetOperation {
        operation_id: operation.operation_id,
        quota_revision: operation.quota_revision,
        revision: operation.revision,
        state: match operation.state {
            ResetState::Claimed => PhoneResetState::Claimed,
            ResetState::Dispatching => PhoneResetState::Dispatching,
            ResetState::CheckingOutcome => PhoneResetState::CheckingOutcome,
            ResetState::Confirmed => PhoneResetState::Confirmed,
            ResetState::NotConsumed => PhoneResetState::NotConsumed,
            ResetState::RecoveryVerified => PhoneResetState::RecoveryVerified,
        },
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn redeemable(account: &AccountUsage, now: i64) -> Option<u64> {
    let q = account.quota.as_ref()?;
    (account.enabled
        && matches!(account.reset_support, ResetSupport::Supported { .. })
        && q.observed_at <= now
        && now < q.fresh_until
        && q.ordinary_usage_allowed == Some(false)
        && q.available_reset_count.is_some_and(|count| count > 0)
        && account
            .latest_reset
            .as_ref()
            .is_none_or(|r| is_final(r.state))
        && q.benefits.as_ref().is_some_and(|benefits| {
            benefits.iter().any(|b| {
                b.available
                    && b.expires_at.is_none_or(|end| end > now)
                    && !b.affected_windows.is_empty()
                    && b.affected_windows
                        .iter()
                        .all(|id| q.windows.iter().any(|w| &w.window.id == id))
            })
        }))
    .then_some(q.revision)
}

async fn account(
    connection: &impl UsageReportingConnection,
    target: &Target,
) -> Result<AccountUsage, ClientError> {
    connection
        .usage_accounts()
        .await?
        .into_iter()
        .find(|a| a.provider_id == target.1 && a.account_id == target.2)
        .ok_or(ClientError::Forbidden)
}

fn matches(operation: &ResetOperation, request: &RedeemReset) -> bool {
    operation.operation_id == request.operation_id
        && operation.provider_id == request.provider_id
        && operation.account_id == request.account_id
        && operation.quota_revision == request.expected_quota_revision
}

async fn read_operation(
    connection: &impl UsageReportingConnection,
    request: &RedeemReset,
) -> Result<Option<ResetOperation>, ClientError> {
    let operation = connection
        .inspect_reset(request.operation_id.clone())
        .await?;
    if operation.as_ref().is_some_and(|r| !matches(r, request)) {
        return Err(ClientError::InvalidResponse);
    }
    Ok(operation)
}

async fn view(
    connection: &impl UsageReportingConnection,
    target: &Target,
) -> Result<PhoneResetView, ClientError> {
    let mut account = account(connection, target).await?;
    let mut pending_operation_id = None;
    let mut pending_quota_revision = None;
    if let Some(request) = pending(target) {
        account.latest_reset = read_operation(connection, &request).await?;
        if account
            .latest_reset
            .as_ref()
            .is_some_and(|r| is_final(r.state))
        {
            clear(target, &request);
        } else {
            pending_operation_id = Some(request.operation_id);
            pending_quota_revision = Some(request.expected_quota_revision);
        }
    }
    Ok(PhoneResetView {
        provider_id: target.1.clone(),
        account_id: target.2.clone(),
        redeemable_revision: if pending_operation_id.is_none() {
            redeemable(&account, now())
        } else {
            None
        },
        pending_operation_id,
        pending_quota_revision,
        latest_operation: account.latest_reset.map(body),
    })
}

pub(crate) async fn inspect(target: Target) -> Result<PhoneResetView, String> {
    view(&machines::connection(&target.0)?, &target)
        .await
        .map_err(describe)
}

pub(crate) async fn redeem(
    target: Target,
    expected_revision: u64,
) -> Result<PhoneResetView, String> {
    let connection = machines::connection(&target.0)?;
    if pending(&target).is_some() {
        return view(&connection, &target).await.map_err(describe);
    }
    let account = account(&connection, &target).await.map_err(describe)?;
    if redeemable(&account, now()) != Some(expected_revision) {
        return Err(describe(ClientError::Conflict));
    }
    let reservation = PENDING
        .lock()
        .unwrap()
        .reserve(target.clone(), expected_revision);
    let Ok(request) = reservation else {
        return view(&connection, &target).await.map_err(describe);
    };
    let operation = match connection.redeem_reset(request.clone()).await {
        Ok(operation) => operation,
        Err(error) => {
            // The server's typed 4xx refusals happen before spending the benefit.
            // A lost or malformed acknowledgement doesn't release this account.
            if matches!(
                error,
                ClientError::Refused {
                    status: 400..=499,
                    ..
                } | ClientError::Conflict
            ) || (!matches!(error, ClientError::Refused { .. }) && error.definitely_rejected())
            {
                clear(&target, &request);
            }
            return Err(describe(error));
        }
    };
    if !matches(&operation, &request) {
        return Err(describe(ClientError::InvalidResponse));
    }
    view(&connection, &target).await.map_err(describe)
}

pub(crate) async fn check(
    target: Target,
    operation_id: String,
    quota_revision: u64,
) -> Result<PhoneResetView, String> {
    let connection = machines::connection(&target.0)?;
    let request = RedeemReset {
        operation_id,
        provider_id: target.1.clone(),
        account_id: target.2.clone(),
        expected_quota_revision: quota_revision,
    };
    let retained = pending(&target);
    if retained
        .as_ref()
        .is_some_and(|retained| retained != &request)
    {
        return Err(describe(ClientError::Conflict));
    }
    // Verify the selected operation belongs to this account before recovery.
    if let Some(previous) = read_operation(&connection, &request)
        .await
        .map_err(describe)?
    {
        let operation = connection
            .check_reset(request.operation_id.clone())
            .await
            .map_err(describe)?;
        if !matches(&operation, &request) || operation.revision < previous.revision {
            return Err(describe(ClientError::InvalidResponse));
        }
    } else if retained.is_none() {
        return Err(describe(ClientError::Conflict));
    }
    view(&connection, &target).await.map_err(describe)
}

pub(crate) async fn refresh(target: Target) -> Result<PhoneResetView, String> {
    let connection = machines::connection(&target.0)?;
    connection
        .refresh_reset_quota(RefreshResetQuota {
            provider_id: target.1.clone(),
            account_id: target.2.clone(),
        })
        .await
        .map_err(describe)?;
    view(&connection, &target).await.map_err(describe)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_contracts::providers::quota::SubjectSnapshot;

    #[test]
    fn unknown_benefits_do_not_offer_a_reset() {
        let account = AccountUsage {
            provider_id: "p".into(),
            account_id: "a".into(),
            label: String::new(),
            enabled: true,
            plan: None,
            cached_usage: None,
            unpriced_credit_quantity: None,
            reset_support: ResetSupport::Supported {
                protocol: "reset".into(),
            },
            latest_reset: None,
            quota: Some(SubjectSnapshot {
                provider_id: "p".into(),
                account_id: "a".into(),
                verified_subject: None,
                revision: 7,
                observed_at: 1,
                fresh_until: 10,
                source: String::new(),
                ordinary_usage_allowed: Some(false),
                windows: vec![],
                benefits: None,
                available_reset_count: Some(1),
            }),
        };
        assert_eq!(redeemable(&account, 5), None);
    }

    #[test]
    fn lost_acknowledgement_leaves_the_original_operation_for_inspection() {
        let target = ("machine".into(), "provider".into(), "account".into());
        let mut pending = Pending::default();
        let request = pending.reserve(target.clone(), 7).unwrap();
        assert_eq!(pending.reserve(target, 8), Err(request));
    }
}

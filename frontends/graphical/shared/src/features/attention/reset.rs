//! One account read and one retained reset operation per attention owner, not per row.
use super::Live;
use crate::{
    features::run_view::{self, Source},
    models::AppState,
};
use dioxus::prelude::*;
use kanto_client::{connection::ClientError, providers::usage_reporting::UsageReportingConnection};
use kanto_contracts::{
    attention::{AttentionFeed, AttentionKind},
    providers::usage::reporting::*,
};
use kanto_frontend_shared::presentation::resets::is_final;

#[derive(Clone)]
struct Loaded {
    accounts: Vec<AccountUsage>,
    source: Source,
}
#[derive(Clone)]
struct Attempt {
    request: RedeemReset,
    source: Source,
    busy: bool,
    final_outcome: bool,
}
#[derive(Clone, Copy)]
pub(crate) struct Owner {
    loaded: Resource<Option<Loaded>>,
    attempts: Signal<Vec<Attempt>>,
}

pub(super) fn provide(app: Signal<AppState>, mut refresh: Signal<u64>) -> Owner {
    let mut attempts = use_signal(Vec::<Attempt>::new);
    let key = use_memo(move || {
        let state = app.read();
        (
            state.auth.owner_identity(),
            state.auth.selection_epoch.clone(),
            state.runtime.selection_epoch.clone(),
        )
    });
    let loaded = use_resource(move || {
        let _ = (key(), refresh());
        let source = run_view::capture(app);
        let previous = attempts.peek().clone();
        async move {
            source.revalidate_runtime().await.ok()?;
            let endpoint = source.retained_endpoint().ok()?;
            let mut accounts = endpoint.usage_accounts().await.ok()?;
            // Re-entry only inspects/checks the original operation. An absent receipt
            // after a lost reply is NOT permission to create a new spend.
            for account in &mut accounts {
                let retained = previous.iter().find(|a| {
                    a.source.runtime_current()
                        && !a.busy
                        && !a.final_outcome
                        && same_account(&a.request, account)
                });
                let request = retained.map(|a| a.request.clone()).or_else(|| {
                    account
                        .latest_reset
                        .as_ref()
                        .filter(|r| !is_final(r.state))
                        .map(|r| RedeemReset {
                            provider_id: r.provider_id.clone(),
                            account_id: r.account_id.clone(),
                            operation_id: r.operation_id.clone(),
                            expected_quota_revision: r.quota_revision,
                        })
                });
                if let Some(request) = request {
                    source.revalidate_runtime().await.ok()?;
                    if let Ok(operation) = reconcile(endpoint, &request).await {
                        account.latest_reset = Some(operation.clone());
                        if source.runtime_current() {
                            attempts.with_mut(|rows| {
                                if let Some(row) = rows
                                    .iter_mut()
                                    .find(|a| a.request == request && a.source.runtime_current())
                                {
                                    row.final_outcome = is_final(operation.state);
                                }
                            });
                            if is_final(operation.state) {
                                refresh += 1;
                            }
                        }
                    }
                }
            }
            source
                .runtime_current()
                .then_some(Loaded { accounts, source })
        }
    });
    Owner { loaded, attempts }
}

impl Owner {
    /// None means there is no safe action. Some(true) keeps an in-flight button disabled.
    pub(crate) fn offered(self, live: Live, event_id: &str, now: i64) -> Option<bool> {
        let loaded = self.loaded.read();
        let loaded = loaded.as_ref()?.as_ref()?;
        if !loaded.source.runtime_current() {
            return None;
        }
        let feed = live.feed.read();
        let account = account_for(feed.as_ref()?, event_id, &loaded.accounts)?;
        if let Some(attempt) = self
            .attempts
            .read()
            .iter()
            .rev()
            .find(|a| a.source.runtime_current() && same_account(&a.request, account))
        {
            if attempt.busy {
                return Some(true);
            }
            if !attempt.final_outcome
                || account.quota.as_ref()?.revision == attempt.request.expected_quota_revision
            {
                return None;
            }
        }
        eligible(
            account,
            &feed
                .as_ref()?
                .rows
                .iter()
                .find(|r| r.event_id == event_id)?
                .kind,
            now,
        )
        .then_some(false)
    }

    pub(crate) fn redeem(mut self, mut live: Live, event_id: &str) {
        if self.offered(live, event_id, crate::platform::clock::now_seconds()) != Some(false) {
            return;
        }
        let Some(loaded) = self.loaded.peek().clone().flatten() else {
            return;
        };
        let Some(feed) = live.feed.peek().clone() else {
            return;
        };
        let Some(account) = account_for(&feed, event_id, &loaded.accounts) else {
            return;
        };
        let request = request(account, crate::features::secrets::new_id());
        let source = loaded.source;
        self.attempts.write().push(Attempt {
            request: request.clone(),
            source: source.clone(),
            busy: true,
            final_outcome: false,
        });
        // The attention owner outlives Dashboard; navigating away cannot lose the ID.
        source.clone().spawn(async move {
            let result = async {
                source.revalidate_runtime().await?;
                source
                    .retained_endpoint()?
                    .redeem_reset(request.clone())
                    .await
            }
            .await;
            if self.attempts.try_peek().is_err() {
                return;
            }
            self.attempts.with_mut(|rows| {
                if let Some(row) = rows.iter_mut().find(|a| a.request == request) {
                    row.busy = false;
                    row.final_outcome = result.as_ref().is_ok_and(|r| is_final(r.state));
                }
            });
            if source.runtime_current() && result.is_ok() {
                live.reload();
            }
        });
    }
}

fn same_account(request: &RedeemReset, account: &AccountUsage) -> bool {
    request.provider_id == account.provider_id && request.account_id == account.account_id
}
fn account_for<'a>(
    feed: &AttentionFeed,
    event_id: &str,
    accounts: &'a [AccountUsage],
) -> Option<&'a AccountUsage> {
    let row = feed
        .rows
        .iter()
        .find(|row| row.event_id == event_id && !row.seen)?;
    let id = match &row.kind {
        AttentionKind::QuotaLow { account_id, .. }
        | AttentionKind::ResetExpiring { account_id, .. } => account_id,
        _ => return None,
    };
    let account = accounts.iter().find(|account| &account.account_id == id)?;
    let quota = account.quota.as_ref()?;
    (quota.account_id == account.account_id && quota.provider_id == account.provider_id)
        .then_some(account)
}
fn request(account: &AccountUsage, operation_id: String) -> RedeemReset {
    RedeemReset {
        provider_id: account.provider_id.clone(),
        account_id: account.account_id.clone(),
        operation_id,
        expected_quota_revision: account.quota.as_ref().expect("eligible quota").revision,
    }
}
fn eligible(account: &AccountUsage, kind: &AttentionKind, now: i64) -> bool {
    let Some(quota) = account.quota.as_ref() else {
        return false;
    };
    account.enabled
        && matches!(account.reset_support, ResetSupport::Supported { .. })
        && quota.observed_at <= now
        && now < quota.fresh_until
        && quota.ordinary_usage_allowed == Some(false)
        && quota.available_reset_count.is_some_and(|count| count > 0)
        && account
            .latest_reset
            .as_ref()
            .is_none_or(|r| is_final(r.state) && r.quota_revision != quota.revision)
        && quota.benefits.as_ref().is_some_and(|benefits| {
            benefits.iter().any(|b| {
                b.available
                    && b.expires_at.is_none_or(|at| at > now)
                    && !b.affected_windows.is_empty()
                    && b.affected_windows
                        .iter()
                        .all(|id| quota.windows.iter().any(|w| &w.window.id == id))
                    && match kind {
                        AttentionKind::ResetExpiring {
                            benefit_id,
                            expires_at,
                            ..
                        } => b.id == *benefit_id && b.expires_at == Some(*expires_at),
                        AttentionKind::QuotaLow { .. } => true,
                        _ => false,
                    }
            })
        })
}
async fn reconcile(
    connection: &impl UsageReportingConnection,
    request: &RedeemReset,
) -> Result<ResetOperation, ClientError> {
    let mut operation = connection
        .inspect_reset(request.operation_id.clone())
        .await?
        .ok_or(ClientError::Conflict)?;
    let matches = |r: &ResetOperation| {
        r.provider_id == request.provider_id
            && r.account_id == request.account_id
            && r.operation_id == request.operation_id
            && r.quota_revision == request.expected_quota_revision
    };
    if !matches(&operation) {
        return Err(ClientError::InvalidResponse);
    }
    if !is_final(operation.state) {
        operation = connection.check_reset(request.operation_id.clone()).await?;
    }
    if !matches(&operation) {
        return Err(ClientError::InvalidResponse);
    }
    Ok(operation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_contracts::attention::AttentionRow;

    fn account() -> AccountUsage {
        serde_json::from_value(serde_json::json!({
            "account_id":"exact", "provider_id":"openai", "label":"Same", "enabled":true,
            "plan":null, "cached_usage":null, "unpriced_credit_quantity":null,
            "reset_support":{"status":"supported", "protocol":"test"}, "latest_reset":null,
            "quota":{"provider_id":"openai", "account_id":"exact", "verified_subject":null,
                "revision":7, "observed_at":10, "fresh_until":30, "source":"test",
                "ordinary_usage_allowed":false, "available_reset_count":1,
                "windows":[{"window":{"id":"weekly", "label":"Weekly", "kind":"requests", "period":{"kind":"weekly"}},
                    "unit":"requests", "semantics":"test", "model_ids":[], "operation":null}],
                "benefits":[{"id":"benefit", "expires_at":40, "affected_windows":["weekly"], "available":true}]}
        })).unwrap()
    }
    fn kind() -> AttentionKind {
        AttentionKind::QuotaLow {
            account_id: "exact".into(),
            window: "Weekly".into(),
            used_percent: 100.0,
            resets_at: None,
        }
    }

    #[test]
    fn eligibility_requires_supported_fresh_exhaustion_and_current_benefit() {
        let good = account();
        assert!(eligible(&good, &kind(), 20));
        assert!(!eligible(&good, &kind(), 30));
        let mut row = good.clone();
        row.enabled = false;
        assert!(!eligible(&row, &kind(), 20));
        row = good.clone();
        row.reset_support = ResetSupport::Unavailable {
            reason: "test".into(),
            evidence: None,
        };
        assert!(!eligible(&row, &kind(), 20));
        row = good.clone();
        row.quota.as_mut().unwrap().ordinary_usage_allowed = Some(true);
        assert!(!eligible(&row, &kind(), 20));
        row = good.clone();
        row.quota.as_mut().unwrap().available_reset_count = Some(0);
        assert!(!eligible(&row, &kind(), 20));
        let mut expiry = AttentionKind::ResetExpiring {
            account_id: "exact".into(),
            benefit_id: "old".into(),
            expires_at: 40,
        };
        assert!(!eligible(&good, &expiry, 20));
        if let AttentionKind::ResetExpiring { benefit_id, .. } = &mut expiry {
            *benefit_id = "benefit".into();
        }
        assert!(eligible(&good, &expiry, 20));
        assert!(!eligible(&row, &expiry, 20));
    }

    #[test]
    fn exact_feed_event_not_its_text_or_label_selects_the_request() {
        let mut other = account();
        other.account_id = "other".into();
        let accounts = [other, account()];
        let feed = AttentionFeed {
            count: 1,
            rows: vec![AttentionRow {
                event_id: "quota:misleading:other".into(),
                kind: kind(),
                bot_id: None,
                project_id: None,
                chat_id: None,
                since: 0,
                seen: false,
            }],
        };
        assert!(account_for(&feed, "quota:exact", &accounts).is_none());
        let selected = account_for(&feed, &feed.rows[0].event_id, &accounts).unwrap();
        assert_eq!(
            request(selected, "one-operation".into()),
            RedeemReset {
                provider_id: "openai".into(),
                account_id: "exact".into(),
                operation_id: "one-operation".into(),
                expected_quota_revision: 7,
            }
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[tokio::test]
    async fn unresolved_reentry_checks_the_same_operation_without_another_spend() {
        use kanto_client::in_process::{InProcessBody, InProcessConnection};
        use std::{cell::RefCell, rc::Rc};
        let calls = Rc::new(RefCell::new(Vec::new()));
        let trace = calls.clone();
        let connection = InProcessConnection::from_dispatch(move |path, body, _| {
            assert!(matches!(
                path,
                "/api/provider/reset/inspect" | "/api/provider/reset/check"
            ));
            trace.borrow_mut().push(body["operation_id"].clone());
            Box::pin(async {
                Ok(InProcessBody::from_bytes(
                    serde_json::to_vec(&ResetOperation {
                        provider_id: "openai".into(),
                        account_id: "exact".into(),
                        operation_id: "one".into(),
                        quota_revision: 7,
                        state: ResetState::CheckingOutcome,
                        revision: 1,
                        updated_at: 20,
                    })
                    .unwrap(),
                ))
            })
        });
        let request = request(&account(), "one".into());
        for _ in 0..2 {
            let outcome = reconcile(&connection, &request).await.unwrap();
            assert!(!is_final(outcome.state));
            let mut row = account();
            row.latest_reset = Some(outcome);
            assert!(!eligible(&row, &kind(), 20));
        }
        assert_eq!(*calls.borrow(), vec![serde_json::json!("one"); 4]);
    }
}

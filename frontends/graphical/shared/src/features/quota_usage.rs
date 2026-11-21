//! Feature-owned mounted telemetry. Settings only composes this panel; no selection or effects
//! are transferred to the composer, agents, drafts, terminal or editor buffers.
use crate::{
    features::{
        draft::Edit,
        formatting::{local_datetime, local_input_value, parse_local_datetime},
        run_view,
    },
    models::AppState,
};
use dioxus::prelude::*;
use kanto_client::providers::usage_reporting::UsageReportingConnection;
use kanto_contracts::providers::usage::reporting::*;
use kanto_frontend_shared::presentation::resets::{
    is_final as reset_is_final, label as reset_label,
};

mod charts;
mod dashboard;
mod desktop;
#[cfg(test)]
mod desktop_tests;
mod phone;
#[cfg(test)]
mod tests;
mod views;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Overview,
    Accounts,
    Reports,
    Requests,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Metric {
    Logical,
    Attempts,
    Tokens,
    Errors,
    Latency,
    FirstToken,
}
#[derive(Clone)]
struct Loaded {
    report: UsageReport,
    comparison: Option<UsageReport>,
    provider_reports: Vec<UsageReport>,
    requests: RequestPage,
    accounts: Vec<AccountUsage>,
    source: run_view::Source,
}
#[derive(Clone)]
struct State {
    query: Option<UsageQuery>,
    tab: Tab,
    metric: Metric,
    account: Option<String>,
    loaded: Option<Loaded>,
    pending: bool,
    error: Option<String>,
    generation: Edit,
    refresh: Edit,
    compare: bool,
    cursors: Vec<Option<Cursor>>,
    export: Option<String>,
    /// Unresolved reset for the selected account. Its operation ID is kept until the operation is final.
    reset: Option<RedeemReset>,
    reset_message: Option<String>,
    reset_busy: bool,
}
impl Default for State {
    fn default() -> Self {
        Self {
            query: None,
            tab: Tab::Overview,
            metric: Metric::Logical,
            account: None,
            loaded: None,
            pending: false,
            error: None,
            generation: Edit::default(),
            refresh: Edit::default(),
            compare: false,
            cursors: vec![],
            export: None,
            reset: None,
            reset_message: None,
            reset_busy: false,
        }
    }
}
fn initial_query() -> UsageQuery {
    let until = crate::platform::clock::now_seconds();
    UsageQuery {
        from: until.saturating_sub(7 * 86400),
        until,
        granularity: Granularity::Day,
        utc_offset_minutes: 0,
        provider_id: None,
        account_id: None,
        pool_id: None,
        alias_id: None,
        model_id: None,
        project_id: None,
        agent_id: None,
        operation: None,
        origin: None,
        outcome: None,
        search: String::new(),
        cursor: None,
        page_size: 25,
    }
}
#[component]
pub(crate) fn QuotaUsagePanel(
    app: Signal<AppState>,
    #[props(default = true)] active: bool,
    #[props(default)] compact: bool,
) -> Element {
    // The wide page compares with the period before; the phone page doesn't show it.
    let mut state = use_signal(|| State {
        compare: !compact,
        ..State::default()
    });
    // A memo observes only actual query/auth/revision changes. Loading/error writes cannot loop.
    let dependency = use_memo(move || {
        let s = state.read();
        let a = app.read();
        (
            s.query.clone(),
            s.refresh.clone(),
            s.compare,
            a.auth.binding.clone(),
            a.auth.selection_epoch.clone(),
            a.runtime.selection_epoch.clone(),
            active,
        )
    });
    use_effect(move || {
        let (query, _, _, _, _, _, active) = dependency();
        if !active {
            return;
        }
        if query.is_none() {
            let mut query = initial_query();
            query.from = query.until.saturating_sub(30 * 86400);
            state.write().query = Some(query);
            return;
        }
        load(app, state);
    });
    if !compact {
        return rsx! {
            style { dangerous_inner_html: include_str!("quota_usage/desktop.css") }
            desktop::Usage { app, state, active }
        };
    }
    rsx! {
        style { {include_str!("quota_usage/quota_usage.css")} }
        style { {include_str!("quota_usage/dashboard.css")} }
        phone::PhoneDashboard { app, state, active }
    }
}
fn range_note(report: &UsageReport) -> String {
    let offset = report.query.utc_offset_minutes;
    format!(
        "Showing {} to {} · updated {}",
        local_datetime(report.query.from, offset),
        local_datetime(report.query.until, offset),
        local_datetime(report.observed_at, offset),
    )
}
fn load(app: Signal<AppState>, mut state: Signal<State>) {
    let Some(query) = state.peek().query.clone() else {
        return;
    };
    let compare = state.peek().compare;
    let source = run_view::capture(app);
    let generation = Edit::default();
    state.with_mut(|s| {
        s.generation = generation.clone();
        s.pending = true;
        s.error = None;
        s.export = None;
        if s.loaded
            .as_ref()
            .is_some_and(|d| !d.source.runtime_current())
        {
            s.loaded = None;
        }
    });
    spawn(async move {
        let result = async {
            if !source.runtime_current() {
                return Err(kanto_client::connection::ClientError::StaleContext);
            }
            let endpoint = source.connection.endpoint.as_ref().map_err(Clone::clone)?;
            let (report, requests, accounts) = futures_util::try_join!(
                endpoint.usage_report(query.clone()),
                endpoint.usage_requests(query.clone()),
                endpoint.usage_accounts()
            )?;
            let comparison = if compare && query.from >= query.until - query.from {
                let mut previous = query.clone();
                previous.until = query.from;
                previous.from = query.from - (query.until - query.from);
                previous.cursor = None;
                Some(endpoint.usage_report(previous).await?)
            } else {
                None
            };
            let mut provider_reports = Vec::new();
            if query.provider_id.is_none() {
                for provider in report
                    .breakdowns
                    .iter()
                    .filter(|b| b.kind == BreakdownKind::Provider)
                {
                    if !source.runtime_current() || state.peek().generation != generation {
                        return Err(kanto_client::connection::ClientError::StaleContext);
                    }
                    let mut provider_query = query.clone();
                    provider_query.provider_id = Some(provider.id.clone());
                    provider_reports.push(endpoint.usage_report(provider_query).await?);
                }
            }
            Ok(Loaded {
                provider_reports,
                report,
                requests,
                accounts,
                comparison,
                source: source.clone(),
            })
        }
        .await;
        if !source.runtime_current()
            || state.try_peek().is_err()
            || state.peek().generation != generation
        {
            return;
        }
        state.with_mut(|s| {
            s.pending = false;
            match result {
                Ok(data) => s.loaded = Some(data),
                Err(error) => s.error = Some(error.to_string()),
            }
        });
    });
}
fn update_query(mut state: Signal<State>, action: impl FnOnce(&mut UsageQuery)) {
    state.with_mut(|s| {
        if let Some(q) = s.query.as_mut() {
            action(q);
            q.cursor = None;
            s.cursors.clear();
            s.export = None;
            s.generation = Edit::default();
        }
    });
}
/// Refreshes one account's allowance sample. It reads provider metadata and never consumes a reset.
fn check_allowance(app: Signal<AppState>, mut state: Signal<State>, account: AccountUsage) {
    let source = run_view::capture(app);
    state.with_mut(|s| {
        s.reset_busy = true;
        s.reset_message = None;
    });
    spawn(async move {
        let result = async {
            if !source.runtime_current() {
                return Err(kanto_client::connection::ClientError::StaleContext);
            }
            let endpoint = source.connection.endpoint.as_ref().map_err(Clone::clone)?;
            endpoint
                .refresh_reset_quota(RefreshResetQuota {
                    provider_id: account.provider_id.clone(),
                    account_id: account.account_id.clone(),
                })
                .await
                .map(|_| "Allowance checked.".to_owned())
        }
        .await;
        settle_reset_action(app, state, &source, result);
    });
}
/// Starts one manual reset. The operation ID is created once per click and kept while the outcome is
/// unresolved, so a retry reuses it and the runtime returns the stored operation instead of spending again.
fn use_reset(app: Signal<AppState>, mut state: Signal<State>, account: AccountUsage) {
    let Some(revision) = account.quota.as_ref().map(|q| q.revision) else {
        return;
    };
    let request = state
        .peek()
        .reset
        .clone()
        .filter(|r| {
            r.account_id == account.account_id
                && r.provider_id == account.provider_id
                && r.expected_quota_revision == revision
        })
        .unwrap_or_else(|| RedeemReset {
            provider_id: account.provider_id.clone(),
            account_id: account.account_id.clone(),
            operation_id: crate::features::secrets::new_id(),
            expected_quota_revision: revision,
        });
    let source = run_view::capture(app);
    state.with_mut(|s| {
        s.reset = Some(request.clone());
        s.reset_busy = true;
        s.reset_message = None;
    });
    spawn(async move {
        let result = async {
            if !source.runtime_current() {
                return Err(kanto_client::connection::ClientError::StaleContext);
            }
            let endpoint = source.connection.endpoint.as_ref().map_err(Clone::clone)?;
            endpoint.redeem_reset(request).await
        }
        .await;
        let outcome = match result {
            Ok(operation) => {
                if reset_is_final(operation.state) {
                    state.with_mut(|s| clear_reset_if(s, &operation.operation_id));
                }
                Ok(reset_label(operation.state).to_owned())
            }
            Err(error) => Err(error),
        };
        settle_reset_action(app, state, &source, outcome);
    });
}
/// Settles one unresolved reset with the runtime. Claimed and dispatching operations come back unchanged.
fn check_outcome(app: Signal<AppState>, mut state: Signal<State>, operation_id: String) {
    let source = run_view::capture(app);
    state.with_mut(|s| {
        s.reset_busy = true;
        s.reset_message = None;
    });
    spawn(async move {
        let result = async {
            if !source.runtime_current() {
                return Err(kanto_client::connection::ClientError::StaleContext);
            }
            let endpoint = source.connection.endpoint.as_ref().map_err(Clone::clone)?;
            endpoint.check_reset(operation_id).await
        }
        .await;
        let outcome = match result {
            Ok(operation) => {
                if reset_is_final(operation.state) {
                    state.with_mut(|s| clear_reset_if(s, &operation.operation_id));
                }
                Ok(reset_label(operation.state).to_owned())
            }
            Err(error) => Err(error),
        };
        settle_reset_action(app, state, &source, outcome);
    });
}
/// Applies one reset action's result. A reply from a runtime that is no longer current is dropped,
/// as `load` does, and only clears the busy state.
fn settle_reset_action(
    app: Signal<AppState>,
    mut state: Signal<State>,
    source: &run_view::Source,
    result: Result<String, kanto_client::connection::ClientError>,
) {
    if state.try_peek().is_err() {
        return;
    }
    let current = source.runtime_current();
    state.with_mut(|s| {
        s.reset_busy = false;
        if current {
            s.reset_message = Some(result.unwrap_or_else(|error| error.to_string()));
        }
    });
    if current {
        load(app, state);
    }
}
fn clear_reset_if(state: &mut State, operation_id: &str) {
    if state
        .reset
        .as_ref()
        .is_some_and(|r| r.operation_id == operation_id)
    {
        state.reset = None;
    }
}
/// Offers a reset only when fresh evidence shows exhaustion and an available benefit. The runtime still
/// decides on the request; this only avoids offering one that cannot succeed.
fn reset_ready(account: &AccountUsage, now: i64) -> bool {
    let Some(quota) = account.quota.as_ref() else {
        return false;
    };
    quota.observed_at <= now
        && now < quota.fresh_until
        && quota.ordinary_usage_allowed == Some(false)
        && quota.available_reset_count.is_some_and(|count| count > 0)
        && quota
            .benefits
            .as_ref()
            .is_some_and(|benefits| benefits.iter().any(|b| b.available))
        && account
            .latest_reset
            .as_ref()
            .is_none_or(|r| reset_is_final(r.state))
}

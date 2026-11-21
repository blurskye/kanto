//! The wide Usage page, from the crisp mock: range and view, the total with one row per provider,
//! the chart, totals, a breakdown, a year of activity and recent requests. Everything here reads
//! usage; the only actions are the reset controls the runtime already offers on the Limits view.
use super::{dashboard::View, *};
use crate::components::shared::copy_button::CopyButton;
use crate::components::shared::dropdown::{Dropdown, DropdownOption};
use crate::features::settings::kit::{MenuButton, MenuItem, SkIcon, SkRow, SkSection, SkSeg};
use crate::features::settings_controls::SettingsModal;
use crate::primitives::controls::{Button, Textarea};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use kanto_contracts::providers::quota::MeasuredWindow;
use kanto_frontend_shared::presentation::relative_time::parse_timestamp;
use std::collections::BTreeMap;

const RANGES: [(i64, &str); 4] = [
    (1, "Past 24h"),
    (7, "7 days"),
    (30, "30 days"),
    (90, "90 days"),
];
const VIEWS: [(View, &str); 3] = [
    (View::Cost, "Cost"),
    (View::Tokens, "Tokens"),
    (View::Limits, "Limits"),
];
const ORIGINS: [(Origin, &str, &str); 6] = [
    (Origin::Chat, "chat", "Chat"),
    (Origin::Worker, "worker", "Subagent"),
    (Origin::Schedule, "schedule", "Schedule"),
    (Origin::Tool, "tool", "Tool"),
    (Origin::Compaction, "compaction", "Compaction"),
    (Origin::Other, "other", "Other"),
];
const OUTCOMES: [(Outcome, &str, &str); 6] = [
    (Outcome::Succeeded, "succeeded", "Succeeded"),
    (Outcome::Rejected, "rejected", "Rejected"),
    (Outcome::Failed, "failed", "Failed"),
    (Outcome::Cancelled, "cancelled", "Cancelled"),
    (Outcome::Unknown, "unknown", "Unknown"),
    (Outcome::Pending, "pending", "Pending"),
];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const DAY: i64 = 86_400;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Split {
    Model,
    Account,
    Agent,
    Project,
    Day,
}
const SPLITS: [(Split, &str); 5] = [
    (Split::Model, "Model"),
    (Split::Account, "Account"),
    (Split::Agent, "Agent"),
    (Split::Project, "Project"),
    (Split::Day, "Day"),
];
impl Split {
    fn kind(self) -> Option<BreakdownKind> {
        match self {
            Self::Model => Some(BreakdownKind::Model),
            Self::Account => Some(BreakdownKind::Account),
            Self::Agent => Some(BreakdownKind::Agent),
            Self::Project => Some(BreakdownKind::Project),
            Self::Day => None,
        }
    }
}

/// What one load returned, as plain values the page draws.
#[derive(Clone, PartialEq)]
pub(super) struct Shown {
    pub(super) report: UsageReport,
    pub(super) comparison: Option<UsageReport>,
    pub(super) provider_reports: Vec<UsageReport>,
    pub(super) requests: RequestPage,
    pub(super) accounts: Vec<AccountUsage>,
}

/// Daily totals for the activity calendar, keyed by each day's start.
#[derive(Clone, Default, PartialEq)]
pub(super) struct Year {
    pub(super) days: BTreeMap<i64, Statistics>,
}
impl Year {
    fn active_days(&self) -> usize {
        self.days
            .values()
            .filter(|s| s.physical_attempts > 0)
            .count()
    }
}

/// Filter choices while the dialog is open; Apply copies them into the query.
#[derive(Clone, Default, PartialEq)]
struct Draft {
    account: String,
    model: String,
    project: String,
    agent: String,
    origin: String,
    outcome: String,
}
impl Draft {
    fn from_query(q: &UsageQuery) -> Self {
        Self {
            account: q.account_id.clone().unwrap_or_default(),
            model: q.model_id.clone().unwrap_or_default(),
            project: q.project_id.clone().unwrap_or_default(),
            agent: q.agent_id.clone().unwrap_or_default(),
            origin: q
                .origin
                .and_then(|o| ORIGINS.iter().find(|e| e.0 == o))
                .map(|e| e.1.to_owned())
                .unwrap_or_default(),
            outcome: q
                .outcome
                .and_then(|o| OUTCOMES.iter().find(|e| e.0 == o))
                .map(|e| e.1.to_owned())
                .unwrap_or_default(),
        }
    }
    fn apply(&self, q: &mut UsageQuery) {
        let some = |v: &String| (!v.is_empty()).then(|| v.clone());
        q.account_id = some(&self.account);
        q.model_id = some(&self.model);
        q.project_id = some(&self.project);
        q.agent_id = some(&self.agent);
        q.origin = ORIGINS.iter().find(|e| e.1 == self.origin).map(|e| e.0);
        q.outcome = OUTCOMES.iter().find(|e| e.1 == self.outcome).map(|e| e.0);
    }
}

fn filter_count(q: &UsageQuery) -> usize {
    [
        q.provider_id.is_some(),
        q.account_id.is_some(),
        q.model_id.is_some(),
        q.project_id.is_some(),
        q.agent_id.is_some(),
        q.origin.is_some(),
        q.outcome.is_some(),
    ]
    .into_iter()
    .filter(|on| *on)
    .count()
}

fn set_range(state: Signal<State>, days: i64) {
    let until = crate::platform::clock::now_seconds();
    update_query(state, |q| {
        q.until = until;
        q.from = until - days * DAY;
        q.granularity = if days == 1 {
            Granularity::Hour
        } else {
            Granularity::Day
        };
    });
}

fn set_day(state: Signal<State>, start: i64) {
    update_query(state, |q| {
        q.from = start;
        q.until = start + DAY;
        q.granularity = Granularity::Hour;
    });
}

#[component]
pub(super) fn Usage(app: Signal<AppState>, mut state: Signal<State>, active: bool) -> Element {
    let mut view = use_signal(|| View::Cost);
    let mut range = use_signal(|| 30_i64);
    let mut day = use_signal(|| Option::<i64>::None);
    let mut filtering = use_signal(|| false);
    let mut draft = use_signal(Draft::default);
    let mut listing = use_signal(|| false);
    let mut failed_list = use_signal(|| false);
    let mut opened = use_signal(|| Option::<LogicalRequest>::None);
    let mut export_name = use_signal(String::new);
    let year = use_year(app, state, active);

    let (data, pending, error, query, export, page_index) = {
        let s = state.read();
        let data = s
            .loaded
            .as_ref()
            .filter(|d| d.source.runtime_current())
            .map(|d| Shown {
                report: d.report.clone(),
                comparison: d.comparison.clone(),
                provider_reports: d.provider_reports.clone(),
                requests: d.requests.clone(),
                accounts: d.accounts.clone(),
            });
        (
            data,
            s.pending,
            s.error.clone(),
            s.query.clone(),
            s.export.clone(),
            s.cursors.len(),
        )
    };
    let offset = query.as_ref().map_or(0, |q| q.utc_offset_minutes);
    let filters = query.as_ref().map_or(0, filter_count);
    let projects = project_names(app);
    let year_value = year();
    let empty = data
        .as_ref()
        .is_none_or(|d| d.report.summary.physical_attempts == 0)
        && year_value.as_ref().is_none_or(|y| y.active_days() == 0);
    let stem = match day() {
        Some(start) => date_key(start, offset),
        None => format!("{}d", range()),
    };
    let list_range = match day() {
        Some(start) => day_label(start, offset),
        None if range() == 1 => "last 24 hours".to_owned(),
        None => format!("last {} days", range()),
    };
    let range_index = if day().is_some() {
        None
    } else {
        RANGES.iter().position(|r| r.0 == range())
    };
    let mut pick_range = move |days: i64| {
        day.set(None);
        range.set(days);
        set_range(state, days);
    };
    let close_list = move |_: ()| {
        listing.set(false);
        if failed_list() {
            failed_list.set(false);
            update_query(state, |q| q.outcome = None);
        } else {
            update_query(state, |_| {});
        }
    };
    let filter_options = data
        .as_ref()
        .map(|d| FilterOptions::new(d, &projects))
        .unwrap_or_default();

    rsx! {
        section { class: "sk-page sk-usage", aria_label: "Quota and usage", inert: if active { None } else { Some("") },
            div { class: "sk-usage-bar sk-usage-bar-desktop",
                SkSeg { label: "Time range", labels: RANGES.map(|r| r.1).to_vec(), selected: range_index,
                    on_change: move |index: usize| pick_range(RANGES[index].0) }
                if let Some(start) = day() {
                    span { class: "sk-chip sk-day-chip", "{day_label(start, offset)}"
                        Button { r#type: "button", aria_label: "Back to the range", onclick: move |_| pick_range(range()),
                            SkIcon { name: "x", size: 12 }
                        }
                    }
                }
                span { class: "grow" }
                SkSeg { label: "Show", labels: VIEWS.map(|v| v.1).to_vec(), selected: VIEWS.iter().position(|v| v.0 == view()),
                    on_change: move |index: usize| view.set(VIEWS[index].0) }
                Button { r#type: "button", class: "sk-btn ghost",
                    onclick: move |_| {
                        if let Some(q) = state.read().query.as_ref() { draft.set(Draft::from_query(q)); }
                        filtering.set(true);
                    },
                    if filters > 0 { "Filters · {filters}" } else { "Filters" }
                }
                if view() != View::Limits && !empty {
                    MenuButton { label: "Export", icon: Some("download".to_owned()),
                        items: vec![
                            MenuItem { value: "json".into(), label: "JSON".into(), icon: None },
                            MenuItem { value: "csv".into(), label: "CSV".into(), icon: None },
                        ],
                        on_pick: move |kind: String| {
                            let Some(report) = state.read().loaded.as_ref().map(|d| d.report.clone()) else { return };
                            let text = if kind == "csv" {
                                Some(kanto_client::providers::usage_reporting::export::csv(&report))
                            } else {
                                kanto_client::providers::usage_reporting::export::json(&report).ok()
                            };
                            export_name.set(format!("kanto-usage-{stem}.{kind}"));
                            state.write().export = text;
                        }
                    }
                }
                Button { r#type: "button", class: "sk-btn ghost", aria_label: "Refresh", disabled: pending,
                    onclick: move |_| state.with_mut(|s| { s.refresh = Edit::default(); s.generation = Edit::default(); }),
                    SkIcon { name: "refresh" }
                }
            }
            if let Some(error) = error { p { class: "sk-alert", role: "alert", "Couldn't load usage. {error}" } }
            if data.is_none() && pending { crate::features::settings::kit::SettingsSkeleton {} }
            if let Some(data) = data.clone() {
                if data.report.truncated { p { class: "sk-note", role: "status", "Partial results. Narrow the range or filters to see everything." } }
                if view() == View::Limits {
                    Limits { app, state, accounts: data.accounts.clone() }
                } else if empty {
                    div { class: "sk-card sk-empty", "No usage" }
                } else {
                    Dashboard { data: data.clone(), metric: view(), offset, year: year_value.clone(), day: day(), projects: projects.clone(),
                        on_provider: move |id: String| update_query(state, |q| q.provider_id = if q.provider_id.as_ref() == Some(&id) { None } else { Some(id) }),
                        on_failed: move |_| { failed_list.set(true); listing.set(true); update_query(state, |q| q.outcome = Some(Outcome::Failed)); },
                        on_day: move |start: Option<i64>| match start { Some(start) => { day.set(Some(start)); set_day(state, start); } None => pick_range(range()) },
                        on_open: move |request: LogicalRequest| opened.set(Some(request)),
                        on_see_all: move |_| { update_query(state, |_| {}); listing.set(true); },
                    }
                }
            } else if !pending {
                div { class: "sk-card sk-empty", "No usage" }
            }
        }
        SettingsModal { title: "Filters", open: active && filtering(), on_close: move |_| filtering.set(false),
            footer: rsx! {
                Button { r#type: "button", class: "sk-btn ghost", disabled: draft() == Draft::default(), onclick: move |_| draft.set(Draft::default()), "Clear all" }
                span { class: "grow" }
                Button { r#type: "button", class: "sk-btn", onclick: move |_| filtering.set(false), "Cancel" }
                Button { r#type: "button", class: "sk-btn primary",
                    onclick: move |_| { let chosen = draft(); update_query(state, |q| chosen.apply(q)); filtering.set(false); },
                    "Apply"
                }
            },
            div { class: "sk-form",
                div { class: "sk-field", span { "Account" }
                    Dropdown { value: draft().account, options: choices(&filter_options.accounts, &draft().account), aria_label: "Account".to_owned(),
                        on_change: move |value: String| draft.write().account = value }
                }
                div { class: "sk-field", span { "Model" }
                    Dropdown { value: draft().model, options: choices(&filter_options.models, &draft().model), aria_label: "Model".to_owned(), searchable: true,
                        on_change: move |value: String| draft.write().model = value }
                }
                div { class: "sk-field", span { "Project" }
                    Dropdown { value: draft().project, options: choices(&filter_options.projects, &draft().project), aria_label: "Project".to_owned(),
                        on_change: move |value: String| draft.write().project = value }
                }
                div { class: "sk-field", span { "Agent" }
                    Dropdown { value: draft().agent, options: choices(&filter_options.agents, &draft().agent), aria_label: "Agent".to_owned(),
                        on_change: move |value: String| draft.write().agent = value }
                }
                div { class: "sk-field", span { "Started by" }
                    Dropdown { value: draft().origin, options: fixed_choices(ORIGINS.iter().map(|e| (e.1, e.2))), aria_label: "Started by".to_owned(),
                        on_change: move |value: String| draft.write().origin = value }
                }
                div { class: "sk-field", span { "Result" }
                    Dropdown { value: draft().outcome, options: fixed_choices(OUTCOMES.iter().map(|e| (e.1, e.2))), aria_label: "Result".to_owned(),
                        on_change: move |value: String| draft.write().outcome = value }
                }
            }
        }
        if let Some(data) = data.clone() {
            SettingsModal { title: "Requests", subtitle: "{grouped(data.report.summary.logical_requests)} · {list_range}", large: true,
                open: active && listing(), on_close: close_list,
                footer: rsx! {
                    span { class: "sk-note", "{page_note(page_index, data.requests.requests.len())}" }
                    span { class: "grow" }
                    Button { r#type: "button", class: "sk-btn", disabled: pending || page_index == 0,
                        onclick: move |_| state.with_mut(|s| if let Some(cursor) = s.cursors.pop() { if let Some(q) = s.query.as_mut() { q.cursor = cursor; s.generation = Edit::default(); } }),
                        "Previous"
                    }
                    Button { r#type: "button", class: "sk-btn", disabled: pending || data.requests.next.is_none(),
                        onclick: { let next = data.requests.next.clone(); move |_| state.with_mut(|s| if let Some(q) = s.query.as_mut() { s.cursors.push(q.cursor.clone()); q.cursor = next.clone(); s.generation = Edit::default(); }) },
                        "Next"
                    }
                },
                div { class: "sk-plain-list",
                    for request in data.requests.requests.iter().cloned() {
                        RequestRow { key: "{request.id}", request: request.clone(), offset, on_open: move |request: LogicalRequest| opened.set(Some(request)) }
                    }
                }
            }
        }
        if let Some(request) = opened() {
            SettingsModal { title: "{request_model(&request)}", subtitle: "{request_when(&request, offset)}", open: active, on_close: move |_| opened.set(None),
                RequestDetail { request: request.clone(), projects: projects.clone() }
            }
        }
        if let Some(content) = export {
            SettingsModal { title: "Export report", large: true, open: active, on_close: move |_| state.write().export = None,
                footer: rsx! {
                    span { class: "grow" }
                    CopyButton { content: content.clone(), label: "Copy report", copied_label: "Report copied", show_label: true, class: "sk-btn" }
                    a { class: "sk-btn", href: "{download_url(&content, &export_name())}", download: "{export_name()}", "Download" }
                    Button { r#type: "button", class: "sk-btn primary", onclick: move |_| state.write().export = None, "Done" }
                },
                Textarea { class: "sk-input mono", readonly: true, rows: "14", aria_label: "Report export", value: content.clone() }
            }
        }
    }
}

/// Loads a year of daily totals for the calendar, with the page's filters but its own range.
/// The backend answers at most 90 days per report, so the year comes in five parts.
fn use_year(app: Signal<AppState>, state: Signal<State>, active: bool) -> Signal<Option<Year>> {
    let year = use_signal(|| None::<Year>);
    let generation = use_signal(Edit::default);
    let key = use_memo(move || {
        let s = state.read();
        let a = app.read();
        (
            s.query.as_ref().map(year_query),
            s.refresh.clone(),
            a.auth.binding.clone(),
            a.auth.selection_epoch.clone(),
            a.runtime.selection_epoch.clone(),
        )
    });
    use_effect(use_reactive!(|active| {
        let (query, ..) = key();
        if let (true, Some(query)) = (active, query) {
            load_year(app, year, generation, query);
        }
    }));
    year
}

/// The page's filters with the range, paging and cursor left out, so picking a day or a page
/// does not reload the year.
fn year_query(q: &UsageQuery) -> UsageQuery {
    UsageQuery {
        from: 0,
        until: 0,
        granularity: Granularity::Day,
        cursor: None,
        ..q.clone()
    }
}

pub(super) fn year_parts(start: i64, end: i64) -> Vec<(i64, i64)> {
    let mut parts = Vec::new();
    let mut from = start;
    while from < end {
        let until = (from + 90 * DAY).min(end);
        parts.push((from, until));
        from = until;
    }
    parts
}

fn load_year(
    app: Signal<AppState>,
    mut year: Signal<Option<Year>>,
    mut generation: Signal<Edit>,
    base: UsageQuery,
) {
    let source = run_view::capture(app);
    let token = Edit::default();
    generation.set(token.clone());
    let now = crate::platform::clock::now_seconds();
    let days = calendar_days(now, base.utc_offset_minutes);
    let (Some(first), Some(last)) = (days.first(), days.last()) else {
        return;
    };
    let parts = year_parts(first.start, last.start + DAY);
    spawn(async move {
        let result = async {
            if !source.runtime_current() {
                return Err(kanto_client::connection::ClientError::StaleContext);
            }
            let endpoint = source.connection.endpoint.as_ref().map_err(Clone::clone)?;
            let mut loaded = Year::default();
            for (from, until) in parts {
                if generation.try_peek().map_or(true, |g| *g != token) {
                    return Err(kanto_client::connection::ClientError::StaleContext);
                }
                let mut query = base.clone();
                query.from = from;
                query.until = until;
                let report = endpoint.usage_report(query).await?;
                loaded.days.extend(
                    report
                        .buckets
                        .into_iter()
                        .map(|b| (b.starts_at, b.statistics)),
                );
            }
            Ok(loaded)
        }
        .await;
        if !source.runtime_current() || generation.try_peek().map_or(true, |g| *g != token) {
            return;
        }
        // A failed year leaves the calendar as it was; the page shows its own load error.
        if let Ok(loaded) = result {
            year.set(Some(loaded));
        }
    });
}

fn project_names(app: Signal<AppState>) -> Vec<(String, String)> {
    app.read()
        .projects
        .registered
        .iter()
        .flat_map(|p| {
            let mut ids = vec![(p.id.clone(), p.label.clone())];
            if let Some(record) = p.record_id {
                ids.push((record.to_string(), p.label.clone()));
            }
            ids
        })
        .collect()
}

fn project_name(projects: &[(String, String)], id: &str) -> String {
    projects
        .iter()
        .find(|(known, _)| known == id)
        .map_or_else(|| id.to_owned(), |(_, label)| label.clone())
}

pub(super) fn provider_name(id: &str) -> String {
    kanto_contracts::providers::inventory::find_provider(id)
        .map_or_else(|| id.to_owned(), |p| p.label.to_owned())
}

#[derive(Clone, Default)]
struct FilterOptions {
    accounts: Vec<(String, String)>,
    models: Vec<(String, String)>,
    projects: Vec<(String, String)>,
    agents: Vec<(String, String)>,
}
impl FilterOptions {
    fn new(data: &Shown, projects: &[(String, String)]) -> Self {
        let ids = move |kind: BreakdownKind| {
            data.report
                .breakdowns
                .iter()
                .filter(move |b| b.kind == kind && !b.id.is_empty())
                .map(|b| b.id.clone())
        };
        let mut accounts: Vec<_> = data
            .accounts
            .iter()
            .map(|a| (a.account_id.clone(), a.label.clone()))
            .collect();
        accounts.extend(ids(BreakdownKind::Account).map(|id| (id.clone(), id)));
        let mut project_rows: Vec<_> = projects.to_vec();
        project_rows.extend(ids(BreakdownKind::Project).map(|id| (id.clone(), id)));
        Self {
            accounts,
            models: ids(BreakdownKind::Model)
                .map(|id| (id.clone(), id))
                .collect(),
            projects: project_rows,
            agents: ids(BreakdownKind::Agent)
                .map(|id| (id.clone(), id))
                .collect(),
        }
    }
}

/// "All" first, then each value once, by label. The chosen value stays listed even when the
/// filtered report no longer mentions it.
fn choices(values: &[(String, String)], current: &str) -> Vec<DropdownOption> {
    let mut seen = BTreeMap::new();
    for (value, label) in values {
        seen.entry(value.clone()).or_insert_with(|| label.clone());
    }
    if !current.is_empty() {
        seen.entry(current.to_owned())
            .or_insert_with(|| current.to_owned());
    }
    let mut rows: Vec<_> = seen.into_iter().collect();
    rows.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0)));
    std::iter::once(DropdownOption {
        value: String::new(),
        label: "All".into(),
    })
    .chain(
        rows.into_iter()
            .map(|(value, label)| DropdownOption { value, label }),
    )
    .collect()
}

fn fixed_choices<'a>(values: impl Iterator<Item = (&'a str, &'a str)>) -> Vec<DropdownOption> {
    std::iter::once(DropdownOption {
        value: String::new(),
        label: "All".into(),
    })
    .chain(values.map(|(value, label)| DropdownOption {
        value: value.into(),
        label: label.into(),
    }))
    .collect()
}

fn page_note(page: usize, count: usize) -> String {
    let first = page * 25 + 1;
    if count == 0 {
        "Nothing in this range".into()
    } else {
        format!(
            "{}–{}",
            grouped(first as u64),
            grouped((first + count - 1) as u64)
        )
    }
}

fn download_url(content: &str, name: &str) -> String {
    let kind = if name.ends_with(".csv") {
        "text/csv"
    } else {
        "application/json"
    };
    format!("data:{kind};base64,{}", STANDARD.encode(content.as_bytes()))
}

// ---- Figures -----------------------------------------------------------------------------------

/// The cost line in the page's own currency and basis. Unlike currencies, or estimates and bills,
/// are never added together.
fn cost_millionths(stats: &Statistics, basis: Option<&CostTotal>) -> Option<u64> {
    let basis = basis?;
    stats
        .costs
        .iter()
        .find(|c| c.currency == basis.currency && c.basis == basis.basis)
        .map(|c| c.millionths)
}

/// One figure for the chosen view. A range with no attempts is a real zero; attempts that never
/// reported the figure keep it unknown.
pub(super) fn figure(stats: &Statistics, metric: View, basis: Option<&CostTotal>) -> Option<f64> {
    if stats.physical_attempts == 0 {
        return Some(0.0);
    }
    match metric {
        View::Tokens => stats.total_tokens.value.map(|v| v as f64),
        _ => cost_millionths(stats, basis).map(|m| m as f64 / 1_000_000.0),
    }
}

pub(super) fn grouped(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

pub(super) fn money(value: f64, currency: &str) -> String {
    if currency != "USD" {
        return format!("{value:.2} {currency}");
    }
    if value > 0.0 && value < 0.01 {
        return "<$0.01".into();
    }
    let cents = (value * 100.0).round() as u64;
    format!("${}.{:02}", grouped(cents / 100), cents % 100)
}

pub(super) fn compact(value: f64) -> String {
    if value >= 1e9 {
        format!("{:.1}B", value / 1e9)
    } else if value >= 1e6 {
        format!("{:.1}M", value / 1e6)
    } else if value >= 1e3 {
        format!("{:.1}K", value / 1e3)
    } else {
        grouped(value.max(0.0).round() as u64)
    }
}

fn figure_text(value: Option<f64>, metric: View, currency: &str) -> String {
    match value {
        None => "Not reported".into(),
        Some(v) if metric == View::Tokens => compact(v),
        Some(v) => money(v, currency),
    }
}

fn tokens_text(value: Option<u64>) -> String {
    value.map_or_else(|| "—".into(), |v| compact(v as f64))
}

pub(super) fn share_text(share: Option<f64>) -> String {
    match share {
        None => "—".into(),
        Some(s) if s > 0.0 && s < 0.001 => "<0.1%".into(),
        Some(s) => format!("{:.1}%", s * 100.0),
    }
}

fn share_of(value: Option<f64>, total: Option<f64>) -> Option<f64> {
    match (value, total) {
        (Some(v), Some(t)) if t > 0.0 => Some(v / t),
        (Some(_), Some(_)) => Some(0.0),
        _ => None,
    }
}

pub(super) fn axis_text(value: f64, metric: View, currency: &str) -> String {
    if metric == View::Tokens {
        compact(value)
    } else if currency != "USD" {
        format!("{} {currency}", num(value))
    } else if value >= 1000.0 {
        format!("${}", compact(value))
    } else if value.fract() != 0.0 {
        format!("${value:.2}")
    } else {
        format!("${value:.0}")
    }
}

fn basis_label(basis: CostBasis) -> &'static str {
    match basis {
        CostBasis::ProviderBilled => "Provider bill",
        CostBasis::EstimatedApi => "API estimate",
        CostBasis::SubscriptionApiEquivalent => "API price for a subscription",
    }
}

fn outcome_label(outcome: Outcome) -> &'static str {
    OUTCOMES
        .iter()
        .find(|e| e.0 == outcome)
        .map_or("Unknown", |e| e.2)
}

fn origin_label(origin: Origin) -> &'static str {
    ORIGINS
        .iter()
        .find(|e| e.0 == origin)
        .map_or("Other", |e| e.2)
}

fn series_color(index: usize) -> String {
    format!("var(--series-{})", index.min(3) + 1)
}

/// Round the axis top up to 1, 2, 2.5, 5 or 10 times a power of ten.
pub(super) fn nice_top(value: f64) -> f64 {
    if value <= 0.0 || !value.is_finite() {
        return 1.0;
    }
    let power = 10f64.powf(value.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0]
        .into_iter()
        .find(|step| step * power >= value)
        .unwrap_or(10.0);
    step * power
}

/// A number for SVG: at most two decimals, no trailing zeros.
pub(super) fn num(value: f64) -> String {
    let text = format!("{value:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".into()
    } else {
        text.into()
    }
}

/// A smooth path through the points that never overshoots them (monotone cubic).
pub(super) fn smooth_path(points: &[(f64, f64)]) -> String {
    if points.is_empty() {
        return String::new();
    }
    if points.len() < 3 {
        return format!(
            "M{}",
            points
                .iter()
                .map(|(x, y)| format!("{} {}", num(*x), num(*y)))
                .collect::<Vec<_>>()
                .join("L")
        );
    }
    let slopes: Vec<f64> = points
        .windows(2)
        .map(|w| (w[1].1 - w[0].1) / (w[1].0 - w[0].0))
        .collect();
    let last = points.len() - 1;
    let tangents: Vec<f64> = (0..points.len())
        .map(|i| {
            if i == 0 {
                slopes[0]
            } else if i == last {
                slopes[i - 1]
            } else if slopes[i - 1] * slopes[i] <= 0.0 {
                0.0
            } else {
                2.0 / (1.0 / slopes[i - 1] + 1.0 / slopes[i])
            }
        })
        .collect();
    let mut path = format!("M{} {}", num(points[0].0), num(points[0].1));
    for i in 0..last {
        let ((x0, y0), (x1, y1)) = (points[i], points[i + 1]);
        let third = (x1 - x0) / 3.0;
        path.push_str(&format!(
            "C{} {} {} {} {} {}",
            num(x0 + third),
            num(y0 + tangents[i] * third),
            num(x1 - third),
            num(y1 - tangents[i + 1] * third),
            num(x1),
            num(y1)
        ));
    }
    path
}

// ---- Dates (in the report's UTC offset) --------------------------------------------------------

#[derive(Clone, Copy)]
struct Moment {
    year: i64,
    month: usize,
    day: i64,
    /// Monday is 0.
    weekday: usize,
    hour: i64,
    minute: i64,
}

fn moment(unix: i64, offset: i32) -> Moment {
    let local = unix + i64::from(offset) * 60;
    let days = local.div_euclid(DAY);
    let seconds = local.rem_euclid(DAY);
    // Howard Hinnant's civil-from-days (proleptic Gregorian).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    Moment {
        year: yoe + era * 400 + i64::from(month <= 2),
        month: month as usize,
        day,
        weekday: (days + 3).rem_euclid(7) as usize,
        hour: seconds / 3600,
        minute: seconds % 3600 / 60,
    }
}

pub(super) fn day_start(unix: i64, offset: i32) -> i64 {
    let shift = i64::from(offset) * 60;
    (unix + shift).div_euclid(DAY) * DAY - shift
}

/// "Wed, Nov 12".
pub(super) fn day_label(unix: i64, offset: i32) -> String {
    let m = moment(unix, offset);
    format!("{}, {} {}", WEEKDAYS[m.weekday], MONTHS[m.month - 1], m.day)
}

fn short_date(unix: i64, offset: i32) -> String {
    let m = moment(unix, offset);
    format!("{} {}", MONTHS[m.month - 1], m.day)
}

fn clock(unix: i64, offset: i32) -> String {
    let m = moment(unix, offset);
    format!("{:02}:{:02}", m.hour, m.minute)
}

fn date_key(unix: i64, offset: i32) -> String {
    let m = moment(unix, offset);
    format!("{:04}-{:02}-{:02}", m.year, m.month, m.day)
}

/// Axis label: "NOV 12", or "19:00" by the hour.
fn axis_stamp(unix: i64, hourly: bool, offset: i32) -> String {
    if hourly {
        clock(unix, offset)
    } else {
        short_date(unix, offset).to_uppercase()
    }
}

fn full_stamp(unix: i64, hourly: bool, offset: i32) -> String {
    if hourly {
        format!("{}, {}", short_date(unix, offset), clock(unix, offset))
    } else {
        day_label(unix, offset)
    }
}

/// "19:51" today, "Nov 12 19:51" on other days.
fn when(unix: i64, offset: i32, now: i64) -> String {
    if day_start(unix, offset) == day_start(now, offset) {
        clock(unix, offset)
    } else {
        format!("{} {}", short_date(unix, offset), clock(unix, offset))
    }
}

fn seconds_text(ms: Option<u64>) -> String {
    ms.map_or_else(|| "—".into(), |ms| format!("{:.1}s", ms as f64 / 1000.0))
}

/// "in 3 hours".
pub(super) fn in_time(seconds: i64) -> String {
    let (count, unit) = if seconds < 3600 {
        ((seconds / 60).max(1), "minute")
    } else if seconds < DAY {
        (seconds / 3600, "hour")
    } else {
        (seconds / DAY, "day")
    };
    format!("in {count} {unit}{}", if count == 1 { "" } else { "s" })
}

// ---- Chart -------------------------------------------------------------------------------------

#[derive(Clone, PartialEq)]
pub(super) struct Series {
    pub(super) name: String,
    pub(super) color: String,
    pub(super) values: Vec<Option<f64>>,
}

/// Every bucket start in the range, in the report's offset.
pub(super) fn timeline(query: &UsageQuery) -> Vec<i64> {
    let step = query.granularity.seconds();
    let shift = i64::from(query.utc_offset_minutes) * 60;
    let mut at = (query.from + shift).div_euclid(step) * step - shift;
    let mut times = Vec::new();
    while at < query.until && times.len() < 800 {
        times.push(at);
        at += step;
    }
    times
}

/// One value per time. A bucket with no traffic after collection began is a real zero; before
/// that it stays a gap.
pub(super) fn series_values(
    report: &UsageReport,
    times: &[i64],
    metric: View,
    basis: Option<&CostTotal>,
) -> Vec<Option<f64>> {
    let buckets: BTreeMap<i64, &Statistics> = report
        .buckets
        .iter()
        .map(|b| (b.starts_at, &b.statistics))
        .collect();
    let step = report.query.granularity.seconds();
    times
        .iter()
        .map(|at| match buckets.get(at) {
            Some(stats) => figure(stats, metric, basis),
            None => report
                .collection_started_at
                .filter(|start| at + step > *start)
                .map(|_| 0.0),
        })
        .collect()
}

/// Runs of known values; an unknown value breaks the line.
fn segments(values: &[Option<f64>]) -> Vec<Vec<(usize, f64)>> {
    let mut out = Vec::new();
    let mut run = Vec::new();
    for (index, value) in values.iter().enumerate() {
        match value {
            Some(v) => run.push((index, *v)),
            None if !run.is_empty() => out.push(std::mem::take(&mut run)),
            None => {}
        }
    }
    if !run.is_empty() {
        out.push(run);
    }
    out
}

const HEIGHT: f64 = 240.0;
const LEFT: f64 = 52.0;
const RIGHT: f64 = 8.0;
const TOP: f64 = 10.0;
const BASE: f64 = HEIGHT - 24.0;

#[component]
fn Chart(
    title: String,
    times: Vec<i64>,
    series: Vec<Series>,
    hourly: bool,
    metric: View,
    currency: String,
    offset: i32,
) -> Element {
    let mut width = use_signal(|| 640.0_f64);
    let mut hover = use_signal(|| Option::<usize>::None);
    let w = width().max(LEFT + RIGHT + 1.0);
    let n = times.len();
    let peak = nice_top(
        series
            .iter()
            .flat_map(|s| s.values.iter().flatten())
            .fold(0.0, |a: f64, b| a.max(*b)),
    );
    let x = move |i: usize| {
        LEFT + if n < 2 {
            0.0
        } else {
            i as f64 / (n - 1) as f64 * (w - LEFT - RIGHT)
        }
    };
    let y = move |v: f64| BASE - v / peak * (BASE - TOP);
    let step = if n < 2 {
        w - LEFT - RIGHT
    } else {
        (w - LEFT - RIGHT) / (n - 1) as f64
    };
    let ticks: Vec<usize> = if n > 2 {
        vec![0, (n - 1) / 2, n - 1]
    } else {
        (0..n).collect()
    };
    let tick_count = ticks.len();
    let lines: Vec<(String, String, String)> = series
        .iter()
        .flat_map(|s| {
            segments(&s.values).into_iter().filter_map(move |run| {
                let points: Vec<(f64, f64)> = run.iter().map(|(i, v)| (x(*i), y(*v))).collect();
                let (first, last) = (points.first()?.0, points.last()?.0);
                let path = smooth_path(&points);
                let wash = format!(
                    "{path}L{} {}L{} {}Z",
                    num(last),
                    num(BASE),
                    num(first),
                    num(BASE)
                );
                Some((s.color.clone(), path, wash))
            })
        })
        .collect();
    let hovered = hover().filter(|h| *h < n);
    let mut shown: Vec<(String, String, Option<f64>)> = hovered
        .map(|h| {
            series
                .iter()
                .map(|s| {
                    (
                        s.name.clone(),
                        s.color.clone(),
                        s.values.get(h).copied().flatten(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    shown.sort_by(|a, b| b.2.unwrap_or(-1.0).total_cmp(&a.2.unwrap_or(-1.0)));
    let tip = hovered.map(|h| {
        let at = x(h);
        if at > w / 2.0 {
            format!("top:36px;right:{}px", num((w - at + 12.0).max(0.0)))
        } else {
            format!("top:36px;left:{}px", num(at + 12.0))
        }
    });
    rsx! {
        div { class: "sk-plot",
            onresize: move |event: ResizeEvent| if let Ok(size) = event.data().get_border_box_size() { if size.width > 0.0 { width.set(size.width); } },
            h3 { "{title}" }
            svg { style: "width:100%;height:{HEIGHT}px", view_box: "0 0 {num(w)} {HEIGHT}", role: "img", "aria-label": "{title}", tabindex: "0",
                onmouseleave: move |_| hover.set(None),
                onblur: move |_| hover.set(None),
                onkeydown: move |event: KeyboardEvent| {
                    let delta: i64 = match event.key() { Key::ArrowLeft => -1, Key::ArrowRight => 1, _ => return };
                    event.prevent_default();
                    if n > 0 {
                        let at = hover().unwrap_or(n - 1) as i64 + delta;
                        hover.set(Some(at.clamp(0, n as i64 - 1) as usize));
                    }
                },
                for tick in [peak, peak / 2.0, 0.0] {
                    line { class: "grid", x1: "{LEFT}", x2: "{num(w - RIGHT)}", y1: "{num(y(tick))}", y2: "{num(y(tick))}" }
                    text { x: "{LEFT - 8.0}", y: "{num(y(tick) + 4.0)}", text_anchor: "end", "{axis_text(tick, metric, &currency)}" }
                }
                for (index, tick) in ticks.iter().copied().enumerate() {
                    text { x: "{num(x(tick))}", y: "{HEIGHT - 6.0}",
                        text_anchor: if index == 0 { "start" } else if index + 1 == tick_count { "end" } else { "middle" },
                        "{axis_stamp(times[tick], hourly, offset)}"
                    }
                }
                for (color, _, wash) in lines.iter() { path { class: "wash", style: "--series:{color}", d: "{wash}" } }
                for (color, path, _) in lines.iter() { path { class: "line", style: "--series:{color}", d: "{path}" } }
                if let Some(h) = hovered {
                    line { class: "cross", x1: "{num(x(h))}", x2: "{num(x(h))}", y1: "{TOP}", y2: "{BASE}" }
                    for (name, color, value) in shown.iter() {
                        if let Some(value) = value {
                            circle { key: "{name}", style: "--series:{color}", cx: "{num(x(h))}", cy: "{num(y(*value))}", r: "4" }
                        }
                    }
                }
                for i in 0..n {
                    rect { key: "{i}", class: "hit", x: "{num(x(i) - step / 2.0)}", y: "{TOP}", width: "{num(step.max(1.0))}", height: "{BASE - TOP}",
                        onmouseenter: move |_| hover.set(Some(i)) }
                }
            }
            if let (Some(h), Some(tip)) = (hovered, tip) {
                div { class: "sk-plot-tip", style: "{tip}",
                    strong { "{full_stamp(times[h], hourly, offset)}" }
                    for (name, color, value) in shown.iter() {
                        div { key: "{name}",
                            span { class: "sk-dot", style: "--series:{color}" }
                            span { "{name}" }
                            span { "{figure_text(*value, metric, &currency)}" }
                        }
                    }
                }
            }
            details {
                summary { class: "sk-note", "See the numbers" }
                div { class: "sk-table-wrap", style: "margin-top:8px;max-height:260px;overflow:auto",
                    table { class: "sk-table",
                        thead { tr { th { scope: "col", "When" } for s in series.iter() { th { scope: "col", "{s.name}" } } } }
                        tbody {
                            for (index, time) in times.iter().enumerate() {
                                tr { key: "{time}",
                                    th { scope: "row", "{full_stamp(*time, hourly, offset)}" }
                                    for s in series.iter() { td { "{figure_text(s.values.get(index).copied().flatten(), metric, &currency)}" } }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

// ---- Overview ----------------------------------------------------------------------------------

/// Providers with their totals, largest first. The order picks each provider's colour.
fn provider_rows(
    report: &UsageReport,
    metric: View,
    basis: Option<&CostTotal>,
) -> Vec<(String, Statistics)> {
    let mut rows: Vec<_> = report
        .breakdowns
        .iter()
        .filter(|b| b.kind == BreakdownKind::Provider)
        .map(|b| (b.id.clone(), b.statistics.clone()))
        .collect();
    rows.sort_by(|a, b| {
        let (x, y) = (figure(&a.1, metric, basis), figure(&b.1, metric, basis));
        y.unwrap_or(-1.0)
            .total_cmp(&x.unwrap_or(-1.0))
            .then(a.0.cmp(&b.0))
    });
    rows
}

fn chart_series(
    data: &Shown,
    providers: &[(String, Statistics)],
    times: &[i64],
    metric: View,
    basis: Option<&CostTotal>,
) -> Vec<Series> {
    let mut out: Vec<Series> = providers
        .iter()
        .enumerate()
        .filter_map(|(index, (id, _))| {
            let report = data
                .provider_reports
                .iter()
                .find(|r| r.query.provider_id.as_deref() == Some(id.as_str()))?;
            Some(Series {
                name: provider_name(id),
                color: series_color(index),
                values: series_values(report, times, metric, basis),
            })
        })
        .collect();
    if out.is_empty() {
        out.push(Series {
            name: data
                .report
                .query
                .provider_id
                .as_deref()
                .map_or_else(|| "All".to_owned(), provider_name),
            color: series_color(0),
            values: series_values(&data.report, times, metric, basis),
        });
    }
    out
}

#[derive(Clone, PartialEq, Debug)]
pub(super) struct Rank {
    pub(super) label: String,
    pub(super) value: Option<f64>,
    pub(super) tokens: Option<u64>,
    pub(super) requests: u64,
    pub(super) color: Option<String>,
}

pub(super) fn rank_rows(
    data: &Shown,
    split: Split,
    metric: View,
    basis: Option<&CostTotal>,
    providers: &[(String, Statistics)],
    projects: &[(String, String)],
) -> Vec<Rank> {
    let report = &data.report;
    let Some(kind) = split.kind() else {
        let offset = report.query.utc_offset_minutes;
        let mut days: BTreeMap<i64, Rank> = BTreeMap::new();
        for bucket in &report.buckets {
            let start = day_start(bucket.starts_at, offset);
            let stats = &bucket.statistics;
            let tokens = if stats.physical_attempts == 0 {
                Some(0)
            } else {
                stats.total_tokens.value
            };
            let row = days.entry(start).or_insert_with(|| Rank {
                label: short_date(start, offset),
                value: Some(0.0),
                tokens: Some(0),
                requests: 0,
                color: None,
            });
            row.value = row
                .value
                .zip(figure(stats, metric, basis))
                .map(|(a, b)| a + b);
            row.tokens = row.tokens.zip(tokens).map(|(a, b)| a + b);
            row.requests += stats.logical_requests;
        }
        return days.into_values().rev().collect();
    };
    let mut rows: Vec<Rank> = report
        .breakdowns
        .iter()
        .filter(|b| b.kind == kind)
        .map(|b| {
            let account = data
                .accounts
                .iter()
                .find(|a| split == Split::Account && a.account_id == b.id);
            let label = match split {
                _ if b.id.is_empty() => "None".to_owned(),
                Split::Account => account.map_or_else(|| b.id.clone(), |a| a.label.clone()),
                Split::Project => project_name(projects, &b.id),
                _ => b.id.clone(),
            };
            Rank {
                label,
                value: figure(&b.statistics, metric, basis),
                tokens: b.statistics.total_tokens.value,
                requests: b.statistics.logical_requests,
                color: account
                    .and_then(|a| providers.iter().position(|(id, _)| *id == a.provider_id))
                    .map(series_color),
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        b.value
            .unwrap_or(-1.0)
            .total_cmp(&a.value.unwrap_or(-1.0))
            .then(a.label.cmp(&b.label))
    });
    rows
}

#[component]
pub(super) fn Dashboard(
    data: Shown,
    metric: View,
    offset: i32,
    year: Option<Year>,
    day: Option<i64>,
    projects: Vec<(String, String)>,
    on_provider: EventHandler<String>,
    on_failed: EventHandler<()>,
    on_day: EventHandler<Option<i64>>,
    on_open: EventHandler<LogicalRequest>,
    on_see_all: EventHandler<()>,
) -> Element {
    let mut split = use_signal(|| Split::Model);
    let report = &data.report;
    let stats = &report.summary;
    let basis = stats.costs.first();
    let currency = basis.map_or("USD", |b| b.currency.as_str()).to_owned();
    let hero = figure(stats, metric, basis);
    let before = data
        .comparison
        .as_ref()
        .and_then(|c| figure(&c.summary, metric, basis));
    let change = hero
        .zip(before)
        .filter(|(_, b)| *b > 0.0)
        .map(|(h, b)| ((h - b) / b * 100.0).round() as i64)
        .map(|change| {
            format!(
                " · {}{}%",
                if change >= 0 { '↑' } else { '↓' },
                change.abs()
            )
        })
        .unwrap_or_default();
    let hero_title = (metric == View::Cost)
        .then(|| basis.map(|b| basis_label(b.basis)))
        .flatten();
    let providers = provider_rows(report, metric, basis);
    let provider_total: f64 = providers
        .iter()
        .filter_map(|(_, s)| figure(s, metric, basis))
        .sum();
    let filter = report.query.provider_id.clone();
    let hourly = report.query.granularity == Granularity::Hour;
    let times = timeline(&report.query);
    let series = chart_series(&data, &providers, &times, metric, basis);
    let title = format!(
        "{} {}",
        if hourly { "Hourly" } else { "Daily" },
        if metric == View::Tokens {
            "tokens"
        } else {
            "cost"
        }
    );
    let rows = rank_rows(&data, split(), metric, basis, &providers, &projects);
    let total = figure(stats, metric, basis);
    let shares: Vec<Option<f64>> = rows.iter().map(|r| share_of(r.value, total)).collect();
    let top_share = shares.iter().flatten().fold(0.0001_f64, |a, b| a.max(*b));
    let table: Vec<(Rank, String, String)> = rows
        .iter()
        .zip(shares)
        .take(12)
        .map(|(row, share)| {
            let mut bar = format!("width:{}%", num(share.unwrap_or(0.0) / top_share * 100.0));
            if let Some(color) = &row.color {
                bar.push_str(&format!(";--series:{color}"));
            }
            (row.clone(), share_text(share), bar)
        })
        .collect();
    let failed = stats.failed + stats.rejected;
    let uncached = stats
        .input
        .value
        .zip(stats.cached_input.value)
        .map(|(input, cached)| input.saturating_sub(cached));
    let split_label = SPLITS
        .iter()
        .find(|s| s.0 == split())
        .map_or("Model", |s| s.1);
    let now = crate::platform::clock::now_seconds();
    rsx! {
        div { class: "sk-usage-top",
            div {
                if hero.is_some() {
                    p { class: "sk-hero", title: hero_title, "{figure_text(hero, metric, &currency)}" }
                } else {
                    p { class: "sk-note", if metric == View::Cost { "No cost reported" } else { "No token counts reported" } }
                }
                p { class: "sk-hero-sub",
                    "{grouped(stats.logical_requests)} requests{change}"
                }
                for (index, (id, row)) in providers.iter().enumerate() {
                    Button { key: "{id}", r#type: "button",
                        class: if filter.as_ref().is_some_and(|f| f != id) { "sk-legend-row dim" } else { "sk-legend-row" },
                        aria_pressed: (filter.as_deref() == Some(id.as_str())).to_string(),
                        onclick: { let id = id.clone(); move |_| on_provider.call(id.clone()) },
                        span { class: "sk-dot", style: "--series:{series_color(index)}" }
                        span { "{provider_name(id)}" }
                        b { "{figure_text(figure(row, metric, basis), metric, &currency)}" }
                        small {
                            if let Some(share) = share_of(figure(row, metric, basis), Some(provider_total)) { "{share_text(Some(share))} · " }
                            "{grouped(row.logical_requests)} requests"
                            if metric == View::Cost && row.total_tokens.value.is_some() { " · {tokens_text(row.total_tokens.value)} tokens" }
                        }
                    }
                }
            }
            if series.iter().any(|s| s.values.iter().any(Option::is_some)) {
                Chart { title, times, series, hourly, metric, currency: currency.clone(), offset }
            }
        }
        SkSection { title: "Totals",
            dl { class: "sk-totals",
                if stats.total_tokens.value.is_none() && stats.cached_input.value.is_none() && stats.output.value.is_none() {
                    div { dt { "Tokens" } dd { class: "sk-note", "Not reported" } }
                } else {
                    for (label, value) in [("Tokens", stats.total_tokens.value), ("Cached", stats.cached_input.value), ("Not cached", uncached), ("Output", stats.output.value)] {
                        if let Some(value) = value { div { key: "{label}", dt { "{label}" } dd { "{tokens_text(Some(value))}" } } }
                    }
                }
                div { dt { "Failed" }
                    dd {
                        if failed > 0 {
                            Button { r#type: "button", class: "sk-failed", aria_label: "Show {failed} failed requests", onclick: move |_| on_failed.call(()), "{grouped(failed)}" }
                        } else {
                            "0"
                        }
                    }
                }
            }
        }
        SkSection { title: "Breakdown",
            actions: rsx! {
                SkSeg { label: "Break down by", labels: SPLITS.map(|s| s.1).to_vec(), selected: SPLITS.iter().position(|s| s.0 == split()),
                    on_change: move |index: usize| split.set(SPLITS[index].0) }
            },
            table { class: "sk-rank",
                thead {
                    tr {
                        th { scope: "col", "#" }
                        th { scope: "col", "{split_label}" }
                        th { scope: "col", if metric == View::Tokens { "Tokens" } else { "Cost" } }
                        th { scope: "col", "Share" }
                        th { scope: "col", class: "wide", if metric == View::Tokens { "Requests" } else { "Tokens" } }
                    }
                }
                tbody {
                    if rows.is_empty() {
                        tr { td { colspan: "5", class: "muted", style: "text-align:center", "Nothing in this range" } }
                    }
                    for (index, (row, share, bar)) in table.into_iter().enumerate() {
                        tr { key: "{index}-{row.label}",
                            td { "{index + 1}" }
                            td { span { class: "sk-rank-name", "{row.label}" } }
                            td { "{figure_text(row.value, metric, &currency)}" }
                            td { class: "muted",
                                span { class: "sk-share",
                                    span { class: "sk-share-bar",
                                        i { style: "{bar}" }
                                    }
                                    span { "{share}" }
                                }
                            }
                            td { class: "muted wide",
                                if metric == View::Tokens { "{grouped(row.requests)}" } else { "{tokens_text(row.tokens)}" }
                            }
                        }
                    }
                }
            }
        }
        Activity { year, selected: day, offset, basis: basis.cloned(), on_select: on_day }
        SkSection { title: "Recent requests",
            actions: rsx! {
                if stats.logical_requests > 5 {
                    Button { r#type: "button", class: "sk-btn ghost sk-see-all", onclick: move |_| on_see_all.call(()), "See all {grouped(stats.logical_requests)}" }
                }
            },
            div { class: "sk-card",
                if data.requests.requests.is_empty() { div { class: "sk-empty", "Nothing in this range" } }
                for request in data.requests.requests.iter().take(5).cloned() {
                    RequestRow { key: "{request.id}", request: request.clone(), offset, now, on_open }
                }
            }
        }
    }
}

// ---- Activity calendar -------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct CalendarDay {
    pub(super) start: i64,
    pub(super) week: usize,
    /// Monday is 0.
    pub(super) weekday: usize,
}

/// Weeks run Monday to Sunday; the first column starts 52 weeks before this week's Monday.
pub(super) fn calendar_days(now: i64, offset: i32) -> Vec<CalendarDay> {
    let today = day_start(now, offset);
    let start = today - (moment(today, offset).weekday as i64 + 52 * 7) * DAY;
    let count = ((today - start) / DAY + 1) as usize;
    (0..count)
        .map(|index| CalendarDay {
            start: start + index as i64 * DAY,
            week: index / 7,
            weekday: index % 7,
        })
        .collect()
}

/// Four steps by quartile of the active days, so one busy day doesn't wash out the rest.
pub(super) fn level_steps(tokens: &[u64]) -> [u64; 3] {
    let mut values: Vec<u64> = tokens.iter().copied().filter(|t| *t > 0).collect();
    values.sort_unstable();
    let last = values.len().saturating_sub(1) as f64;
    [0.25, 0.5, 0.75].map(|share| {
        values
            .get((share * last).floor() as usize)
            .copied()
            .unwrap_or(0)
    })
}

pub(super) fn level(value: u64, steps: [u64; 3]) -> u8 {
    match value {
        0 => 0,
        v if v <= steps[0] => 1,
        v if v <= steps[1] => 2,
        v if v <= steps[2] => 3,
        _ => 4,
    }
}

fn day_note(
    start: i64,
    offset: i32,
    stats: Option<&Statistics>,
    basis: Option<&CostTotal>,
) -> String {
    let date = day_label(start, offset);
    let Some(stats) = stats.filter(|s| s.physical_attempts > 0) else {
        return format!("{date} · Nothing");
    };
    let mut text = format!("{date} · {} tokens", tokens_text(stats.total_tokens.value));
    if let (Some(cost), Some(basis)) = (cost_millionths(stats, basis), basis) {
        text.push_str(&format!(
            " · {}",
            money(cost as f64 / 1_000_000.0, &basis.currency)
        ));
    }
    text
}

#[component]
fn Activity(
    year: Option<Year>,
    selected: Option<i64>,
    offset: i32,
    basis: Option<CostTotal>,
    on_select: EventHandler<Option<i64>>,
) -> Element {
    let mut hovered = use_signal(|| Option::<i64>::None);
    let days = calendar_days(crate::platform::clock::now_seconds(), offset);
    let weeks = days.last().map_or(1, |d| d.week + 1);
    let totals = year.as_ref().map(|y| &y.days);
    let tokens: Vec<u64> = totals
        .into_iter()
        .flat_map(|t| t.values())
        .filter_map(|s| s.total_tokens.value)
        .collect();
    let steps = level_steps(&tokens);
    let cells: Vec<(CalendarDay, u8, String)> = days
        .iter()
        .map(|d| {
            let stats = totals.and_then(|t| t.get(&d.start));
            let value = stats.and_then(|s| s.total_tokens.value).unwrap_or(0);
            (
                *d,
                level(value, steps),
                day_note(d.start, offset, stats, basis.as_ref()),
            )
        })
        .collect();
    let months: Vec<(usize, &str)> = days
        .iter()
        .filter(|d| d.weekday == 0 && d.week + 1 < weeks)
        .filter_map(|d| {
            let m = moment(d.start, offset);
            (m.day <= 7).then(|| (d.week, MONTHS[m.month - 1]))
        })
        .collect();
    let focusable = selected
        .filter(|s| days.iter().any(|d| d.start == *s))
        .or(days.last().map(|d| d.start));
    let note = match (hovered(), &year) {
        (Some(start), _) => cells
            .iter()
            .find(|c| c.0.start == start)
            .map_or_else(String::new, |c| c.2.clone()),
        (None, Some(year)) => {
            let days = year.active_days();
            let unit = if days == 1 { "day" } else { "days" };
            format!("Last 12 months · {days} active {unit}")
        }
        (None, None) => "Last 12 months".to_owned(),
    };
    rsx! {
        div { class: "sk-usage-activity",
            SkSection { title: "Activity", note: Some(note),
                div { class: "sk-calendar-scroll",
                    div { class: "sk-cal", style: "--weeks:{weeks}",
                        div { class: "sk-cal-months", "aria-hidden": "true",
                            for (week, label) in months { span { key: "{week}", style: "grid-column:{week + 1} / span 4", "{label}" } }
                        }
                        div { class: "sk-cal-days", "aria-hidden": "true",
                            span { style: "grid-row:1", "Mon" }
                            span { style: "grid-row:3", "Wed" }
                            span { style: "grid-row:5", "Fri" }
                        }
                        div { class: "sk-cal-grid", role: "grid", aria_label: "Tokens per day for the last year",
                            for (cell, step, label) in cells.into_iter() {
                                button { key: "{cell.start}", r#type: "button", role: "gridcell",
                                    class: if selected == Some(cell.start) { "on" } else { "" },
                                    style: "grid-column:{cell.week + 1};grid-row:{cell.weekday + 1}",
                                    "data-level": "{step}",
                                    tabindex: if focusable == Some(cell.start) { "0" } else { "-1" },
                                    aria_label: "{label}",
                                    aria_selected: "{selected == Some(cell.start)}",
                                    onmouseenter: move |_| hovered.set(Some(cell.start)),
                                    onmouseleave: move |_| hovered.set(None),
                                    onfocus: move |_| hovered.set(Some(cell.start)),
                                    onblur: move |_| hovered.set(None),
                                    onclick: move |_| on_select.call(if selected == Some(cell.start) { None } else { Some(cell.start) }),
                                }
                            }
                        }
                    }
                }
                div { class: "sk-cal-key", "aria-hidden": "true",
                    "Less"
                    for step in 0..5 { i { key: "{step}", "data-level": "{step}" } }
                    "More"
                }
            }
        }
    }
}

// ---- Requests ----------------------------------------------------------------------------------

fn request_model(request: &LogicalRequest) -> String {
    request
        .attempts
        .last()
        .map(|a| a.route.model_id.clone())
        .unwrap_or_default()
}

fn request_when(request: &LogicalRequest, offset: i32) -> String {
    request
        .attempts
        .first()
        .map(|a| when(a.started_at, offset, crate::platform::clock::now_seconds()))
        .unwrap_or_default()
}

/// "19:51 · OpenAI Codex · 34.3s · $0.48".
pub(super) fn request_meta(request: &LogicalRequest, offset: i32, now: i64) -> String {
    let (Some(first), Some(last)) = (request.attempts.first(), request.attempts.last()) else {
        return String::new();
    };
    let duration: Option<u64> = request.attempts.iter().map(|a| a.duration_ms).sum();
    let cost: u64 = request
        .attempts
        .iter()
        .flat_map(|a| &a.costs)
        .filter(|c| c.currency == "USD")
        .map(|c| c.millionths)
        .sum();
    let mut parts = vec![
        when(first.started_at, offset, now),
        provider_name(&last.route.provider_id),
        seconds_text(duration),
    ];
    if cost > 0 {
        parts.push(money(cost as f64 / 1_000_000.0, "USD"));
    }
    parts.join(" · ")
}

#[component]
fn RequestRow(
    request: LogicalRequest,
    offset: i32,
    #[props(default = crate::platform::clock::now_seconds())] now: i64,
    on_open: EventHandler<LogicalRequest>,
) -> Element {
    let Some(outcome) = request.attempts.last().map(|a| a.outcome) else {
        return rsx! {};
    };
    let tries = request.attempts.len();
    let meta = request_meta(&request, offset, now);
    let title = request_model(&request);
    rsx! {
        SkRow { title, meta,
            onclick: Some(EventHandler::new(move |_: ()| on_open.call(request.clone()))),
            end: rsx! {
                if tries > 1 { span { class: "sk-chip", "{tries} tries" } }
                if outcome != Outcome::Succeeded {
                    span { class: if matches!(outcome, Outcome::Failed | Outcome::Rejected) { "sk-chip bad" } else { "sk-chip" }, "{outcome_label(outcome)}" }
                }
            }
        }
    }
}

pub(super) fn attempt_facts(
    attempt: &AttemptView,
    projects: &[(String, String)],
) -> Vec<(&'static str, String)> {
    let mut facts = Vec::new();
    if attempt.outcome != Outcome::Succeeded {
        facts.push(("Result", outcome_label(attempt.outcome).to_owned()));
    }
    let provider = provider_name(&attempt.route.provider_id);
    facts.push((
        "Account",
        if attempt.route.account_label.is_empty() {
            provider
        } else {
            format!("{provider} · {}", attempt.route.account_label)
        },
    ));
    if let Some(agent) = &attempt.agent_id {
        facts.push(("Agent", agent.clone()));
    }
    if let Some(project) = &attempt.project_id {
        facts.push(("Project", project_name(projects, project)));
    }
    facts.push(("Started by", origin_label(attempt.origin).to_owned()));
    facts.push((
        "Time",
        format!(
            "{} · first token {}",
            seconds_text(attempt.duration_ms),
            seconds_text(attempt.first_token_ms)
        ),
    ));
    facts.push((
        "Speed",
        attempt
            .generation_ms
            .filter(|ms| *ms > 0)
            .zip(attempt.tokens.output.filter(|t| *t > 0))
            .map_or_else(
                || "—".to_owned(),
                |(ms, out)| format!("{:.1} tokens/s", out as f64 * 1000.0 / ms as f64),
            ),
    ));
    facts.push((
        "Tokens",
        format!(
            "{} in · {} out · {} cached",
            tokens_text(attempt.tokens.input),
            tokens_text(attempt.tokens.output),
            tokens_text(attempt.tokens.cached_input)
        ),
    ));
    for cost in &attempt.costs {
        facts.push((
            "Cost",
            format!(
                "{} · {}",
                money(cost.millionths as f64 / 1_000_000.0, &cost.currency),
                basis_label(cost.basis)
            ),
        ));
    }
    if let Some(reason) = &attempt.failover_reason {
        facts.push(("Moved because", reason.clone()));
    }
    facts
}

#[component]
fn RequestDetail(request: LogicalRequest, projects: Vec<(String, String)>) -> Element {
    let count = request.attempts.len();
    rsx! {
        div { class: "sk-form",
            for (index, attempt) in request.attempts.iter().enumerate() {
                if index > 0 { hr { class: "sk-divider" } }
                if count > 1 { div { class: "sk-section-head", h2 { "Try {index + 1}" } } }
                for (label, value) in attempt_facts(attempt, &projects) {
                    div { class: "sk-inline", span { "{label}" } span { class: "sk-note", "{value}" } }
                }
            }
        }
    }
}

// ---- Limits ------------------------------------------------------------------------------------

/// "34% used" and "68 of 100 requests left · Resets in 3 hours", from what the provider reported.
pub(super) fn meter(window: &MeasuredWindow, now: i64) -> (Option<f64>, String) {
    let w = &window.window;
    let percent = w
        .used_percent
        .filter(|p| p.is_finite())
        .or_else(|| {
            w.used
                .zip(w.limit)
                .filter(|(_, limit)| *limit > 0.0)
                .map(|(used, limit)| used / limit * 100.0)
        })
        .map(|p| p.clamp(0.0, 100.0));
    let amount = |v: f64| {
        if v.fract() == 0.0 && v >= 0.0 {
            grouped(v as u64)
        } else {
            format!("{v:.1}")
        }
    };
    let mut parts = Vec::new();
    if let (Some(left), Some(limit)) = (w.remaining, w.limit) {
        let unit = if window.unit.is_empty() {
            String::new()
        } else {
            format!(" {}", window.unit)
        };
        parts.push(format!("{} of {}{unit} left", amount(left), amount(limit)));
    }
    if let Some(at) = w
        .reset_at
        .as_deref()
        .and_then(parse_timestamp)
        .filter(|at| *at > now)
    {
        parts.push(format!("Resets {}", in_time(at - now)));
    }
    (percent, parts.join(" · "))
}

#[component]
fn Limits(app: Signal<AppState>, state: Signal<State>, accounts: Vec<AccountUsage>) -> Element {
    let (busy, message) = {
        let s = state.read();
        (s.reset_busy, s.reset_message.clone())
    };
    let now = crate::platform::clock::now_seconds();
    rsx! {
        section { aria_label: "Current limits",
            if accounts.is_empty() {
                div { class: "sk-card sk-empty", "No providers" }
            } else {
                div { class: "sk-page", style: "gap:8px",
                    if let Some(message) = message { p { class: "sk-note", role: "status", "{message}" } }
                    for account in accounts {
                        LimitCard { key: "{account.provider_id}/{account.account_id}", app, state, account: account.clone(), now, busy }
                    }
                }
            }
        }
    }
}

#[component]
fn LimitCard(
    app: Signal<AppState>,
    state: Signal<State>,
    account: AccountUsage,
    now: i64,
    busy: bool,
) -> Element {
    let name = provider_name(&account.provider_id);
    let quota = account.quota.clone();
    let resets = quota
        .as_ref()
        .and_then(|q| q.available_reset_count)
        .unwrap_or(0);
    let meta = if resets > 0 {
        format!("{} · {resets} saved resets", account.label)
    } else {
        account.label.clone()
    };
    let blocked = quota
        .as_ref()
        .is_some_and(|q| q.ordinary_usage_allowed == Some(false));
    let stale = quota.as_ref().is_some_and(|q| now >= q.fresh_until);
    let ready = reset_ready(&account, now);
    let check = account
        .latest_reset
        .as_ref()
        .filter(|r| matches!(r.state, ResetState::CheckingOutcome | ResetState::Confirmed))
        .map(|r| r.operation_id.clone());
    let meters: Vec<(String, Option<f64>, String)> = quota
        .iter()
        .flat_map(|q| &q.windows)
        .map(|m| {
            let (percent, note) = meter(m, now);
            (m.window.label.clone(), percent, note)
        })
        .collect();
    rsx! {
        div { class: "sk-card", aria_label: "{name} {account.label} limits",
            SkRow { title: name.clone(), meta,
                end: rsx! {
                    if blocked { span { class: "sk-chip bad", "Blocked" } }
                    if stale { span { class: "sk-chip warn", "Out of date" } }
                    if ready {
                        Button { r#type: "button", class: "sk-btn", disabled: busy,
                            onclick: { let account = account.clone(); move |_| use_reset(app, state, account.clone()) }, "Use a reset" }
                    }
                    if let Some(operation) = check {
                        Button { r#type: "button", class: "sk-btn", disabled: busy,
                            onclick: move |_| check_outcome(app, state, operation.clone()), "Check outcome" }
                    }
                }
            }
            for (label, percent, note) in meters {
                div { class: "sk-meter",
                    div { class: "sk-meter-head",
                        span { "{label}" }
                        if let Some(percent) = percent { span { "{percent:.0}% used" } }
                    }
                    if let Some(percent) = percent {
                        progress { max: "100", value: "{percent:.0}", aria_label: "{label}: {percent:.0} percent used" }
                    }
                    if !note.is_empty() { small { "{note}" } }
                }
            }
        }
    }
}

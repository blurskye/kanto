//! Phone usage overview and filters over the same scoped reports; the wide page is `desktop`.
use super::*;
use crate::primitives::controls::Button;
use kanto_frontend_shared::presentation::usage::money;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum View {
    Cost,
    Tokens,
    Limits,
}
fn compact(value: u64) -> String {
    if value >= 1_000_000 {
        format!("{:.1}M", value as f64 / 1_000_000.0)
    } else if value >= 1_000 {
        format!("{:.1}K", value as f64 / 1_000.0)
    } else {
        value.to_string()
    }
}
fn tokens(value: &Measurement) -> String {
    value.value.map(compact).unwrap_or_else(|| "—".into())
}
// Unlike currencies or estimates and provider bills must never be added together.
fn cost_value(stats: &Statistics, selected: Option<&CostTotal>) -> Option<u64> {
    let selected = selected?;
    stats
        .costs
        .iter()
        .find(|c| c.currency == selected.currency && c.basis == selected.basis)
        .map(|c| c.millionths)
}
fn cost_text(stats: &Statistics) -> String {
    if stats.costs.is_empty() {
        "—".into()
    } else {
        stats
            .costs
            .iter()
            .map(money)
            .collect::<Vec<_>>()
            .join(" · ")
    }
}
fn amount(stats: &Statistics, view: View, selected: Option<&CostTotal>) -> Option<u64> {
    if view == View::Tokens {
        stats.total_tokens.value
    } else {
        cost_value(stats, selected)
    }
}
fn value_text(stats: &Statistics, view: View) -> String {
    if view == View::Tokens {
        tokens(&stats.total_tokens)
    } else {
        cost_text(stats)
    }
}
#[component]
pub(super) fn Overview(
    state: Signal<State>,
    report: UsageReport,
    #[props(default)] provider_reports: Vec<UsageReport>,
    view: View,
) -> Element {
    let stats = &report.summary;
    let basis = stats.costs.first();
    let total = amount(stats, view, basis).unwrap_or(0);
    let mut providers: Vec<_> = report
        .breakdowns
        .iter()
        .filter(|b| b.kind == BreakdownKind::Provider)
        .collect();
    providers.sort_by_key(|b| std::cmp::Reverse(amount(&b.statistics, view, basis).unwrap_or(0)));
    rsx! {
        div { class: "usage-top",
            div {
                p { class: "usage-hero", "{value_text(stats, view)}" }
                p { class: "usage-hero-sub", "{stats.logical_requests} requests" if view == View::Cost && !stats.costs.is_empty() { " · Cost source shown with each total" } }
                if providers.is_empty() { p { class: "settings-release-help", "No usage yet" } }
                for (index, provider) in providers.iter().enumerate() {
                    button { r#type: "button", class: "usage-legend", aria_pressed: report.query.provider_id.as_ref() == Some(&provider.id), onclick: { let id = provider.id.clone(); move |_| update_query(state, |q| q.provider_id = if q.provider_id.as_ref() == Some(&id) { None } else { Some(id.clone()) }) },
                        i { style: format!("background:{}", series_color(index)) }
                        span { "{provider_label(&provider.id)}" }
                        b { "{value_text(&provider.statistics, view)}" }
                        small { "{share(amount(&provider.statistics, view, basis), total)} · {provider.statistics.logical_requests} requests · {tokens(&provider.statistics.total_tokens)} tokens" }
                    }
                }
            }
            DailyChart { report: report.clone(), provider_reports, view }
        }
        section { div { class: "settings-section-head", h2 { "Totals" } }
            dl { class: "usage-totals",
                for (label, value) in [("Processed tokens", tokens(&stats.total_tokens)), ("Cached input", tokens(&stats.cached_input)), ("Uncached input", stats.input.value.zip(stats.cached_input.value).map(|(input, cached)| compact(input.saturating_sub(cached))).unwrap_or_else(|| "—".into())), ("Output", tokens(&stats.output)), ("Cache savings", "—".into()), ("Failed", stats.failed.to_string())] {
                    div { dt { "{label}" } dd { "{value}" } }
                }
            }
        }
    }
}
fn share(value: Option<u64>, total: u64) -> String {
    if total == 0 {
        "—".into()
    } else {
        value
            .map(|v| format!("{:.1}%", v as f64 * 100.0 / total as f64))
            .unwrap_or_else(|| "—".into())
    }
}
fn series_color(index: usize) -> &'static str {
    ["#2f8cff", "#ef5e13", "#12aa82", "#a98bf0"][index % 4]
}
#[component]
fn DailyChart(report: UsageReport, provider_reports: Vec<UsageReport>, view: View) -> Element {
    let basis = report.summary.costs.first();
    let mut series: Vec<_> = provider_reports.iter().collect();
    series.sort_by_key(|r| std::cmp::Reverse(amount(&r.summary, view, basis).unwrap_or(0)));
    if series.is_empty() {
        series.push(&report);
    }
    let max = series
        .iter()
        .flat_map(|r| &r.buckets)
        .filter_map(|b| amount(&b.statistics, view, basis))
        .max()
        .unwrap_or(1)
        .max(1) as f64;
    let paths: Vec<_> = series
        .iter()
        .enumerate()
        .flat_map(|(index, series)| {
            line_paths(series, view, basis, max)
                .into_iter()
                .map(move |path| (index, path))
        })
        .collect();
    let empty = report.buckets.is_empty();
    let title = format!(
        "{} {}",
        if report.query.granularity == Granularity::Hour {
            "Hourly"
        } else {
            "Daily"
        },
        if view == View::Tokens {
            "tokens"
        } else {
            "cost"
        }
    );
    rsx! {
        figure { class: "usage-chart",
            figcaption { "{title}" }
            svg { view_box: "0 0 690 230", preserve_aspect_ratio: "none", role: "img", "aria-label": title.clone(), style: "fill:none;stroke:none",
                for y in [20, 110, 200] { line { x1: "42", x2: "680", y1: "{y}", y2: "{y}", stroke: "var(--kanto-border)" } }
                text { x: "35", y: "24", text_anchor: "end", "{axis_value(max, view, basis)}" }
                text { x: "35", y: "114", text_anchor: "end", "{axis_value(max / 2.0, view, basis)}" }
                text { x: "35", y: "204", text_anchor: "end", "0" }
                for (index, path) in paths { path { d: path, fill: "none", stroke: series_color(index), stroke_width: "1.7" } }
                text { x: "42", y: "222", "{date_label(report.query.from, report.query.utc_offset_minutes)}" }
                text { x: "680", y: "222", text_anchor: "end", "{date_label(report.query.until, report.query.utc_offset_minutes)}" }
            }
            if empty { p { class: "usage-chart-empty", "No data in this range" } }
            details { summary { "See the numbers" }
                table { class: "usage-rank", thead { tr { th { "Time" } th { "{title}" } } }
                    tbody { for b in &report.buckets { tr { th { scope: "row", "{local_datetime(b.starts_at, report.query.utc_offset_minutes)}" } td { "{value_text(&b.statistics, view)}" } } } }
                }
            }
        }
    }
}
fn provider_label(id: &str) -> &str {
    kanto_contracts::providers::inventory::find_provider(id)
        .map(|p| p.label)
        .unwrap_or(id)
}
fn line_paths(
    report: &UsageReport,
    view: View,
    basis: Option<&CostTotal>,
    max: f64,
) -> Vec<String> {
    let duration = (report.query.until - report.query.from).max(1) as f64;
    let mut paths = Vec::new();
    let mut path = String::new();
    for bucket in &report.buckets {
        if let Some(value) = amount(&bucket.statistics, view, basis) {
            let x = 42.0 + (bucket.starts_at - report.query.from) as f64 / duration * 638.0;
            let y = 200.0 - value as f64 / max * 180.0;
            path.push_str(&format!(
                "{} {x:.2} {y:.2} ",
                if path.is_empty() { "M" } else { "L" }
            ));
        } else if !path.is_empty() {
            paths.push(std::mem::take(&mut path));
        }
    }
    if !path.is_empty() {
        paths.push(path);
    }
    paths
}
fn date_label(time: i64, offset: i32) -> String {
    let date = local_datetime(time, offset);
    let month = date
        .get(5..7)
        .and_then(|m| m.parse::<usize>().ok())
        .and_then(|m| {
            [
                "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
            ]
            .get(m.checked_sub(1)?)
            .copied()
        });
    match (month, date.get(8..10).and_then(|d| d.parse::<u32>().ok())) {
        (Some(month), Some(day)) => format!("{month} {day}"),
        _ => date.chars().take(10).collect(),
    }
}
fn axis_value(value: f64, view: View, basis: Option<&CostTotal>) -> String {
    if view == View::Tokens {
        compact(value as u64)
    } else if let Some(cost) = basis {
        if cost.currency == "USD" {
            format!("${:.0}", value / 1_000_000.0)
        } else {
            format!("{:.2} {}", value / 1_000_000.0, cost.currency)
        }
    } else {
        "—".into()
    }
}
#[component]
pub(super) fn Filters(state: Signal<State>) -> Element {
    let query = state.read().query.clone();
    let data = state.read().loaded.clone();
    rsx! { div { class: "settings-form-grid",
        if let Some(query) = query {
            for (kind, label, selected) in [(BreakdownKind::Account, "Account", query.account_id), (BreakdownKind::Model, "Model", query.model_id), (BreakdownKind::Project, "Project", query.project_id), (BreakdownKind::Agent, "Agent", query.agent_id)] {
                label { class: "settings-form-field", span { "{label}" }
                    select { aria_label: label, value: selected.unwrap_or_default(), onchange: { let kind = kind.clone(); move |e: FormEvent| { let value = (!e.value().is_empty()).then(|| e.value()); update_query(state, |q| match kind { BreakdownKind::Account => q.account_id = value, BreakdownKind::Model => q.model_id = value, BreakdownKind::Project => q.project_id = value, BreakdownKind::Agent => q.agent_id = value, _ => {} }); } },
                        option { value: "", "All" }
                        if let Some(data) = &data { for row in data.report.breakdowns.iter().filter(|b| b.kind == kind) { option { value: row.id.clone(), "{row.id}" } } }
                    }
                }
            }
            Button { class: "settings-release-action", onclick: move |_| update_query(state, |q| { q.provider_id = None; q.account_id = None; q.model_id = None; q.project_id = None; q.agent_id = None; q.origin = None; q.outcome = None; q.search.clear(); }), "Clear all" }
        }
    } }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn empty_usage_keeps_the_chart_and_totals() {
        fn scene() -> Element {
            let state = use_signal(State::default);
            let report = UsageReport {
                query: initial_query(),
                summary: Statistics::default(),
                buckets: vec![],
                breakdowns: vec![],
                observed_at: 0,
                collection_started_at: None,
                truncated: false,
                scanned_attempts: 0,
                source: String::new(),
            };
            rsx! { Overview { state, report, view: View::Cost } }
        }
        let mut dom = VirtualDom::new(scene);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        for label in [
            "No usage yet",
            "Daily cost",
            "No data in this range",
            "Totals",
            "Processed tokens",
        ] {
            assert!(html.contains(label), "{label}: {html}");
        }
        assert!(html.contains("<svg") && html.contains("<table"));
        assert!(
            !html.contains("$0"),
            "Unknown cost must not become a measured zero"
        );
    }

    #[test]
    fn chart_labels_are_short_and_unknown_cost_stays_unknown() {
        assert_eq!(date_label(0, 0), "JAN 1");
        assert_eq!(date_label(86400, 0), "JAN 2");
        assert_eq!(axis_value(0.0, View::Cost, None), "—");
        assert_eq!(axis_value(1_000_000.0, View::Tokens, None), "1.0M");
    }

    #[test]
    fn chart_does_not_join_lines_across_missing_measurements() {
        let measured = Statistics {
            total_tokens: Measurement {
                value: Some(10),
                reported: 1,
                attempts: 1,
            },
            ..Default::default()
        };
        let report = UsageReport {
            query: initial_query(),
            summary: measured.clone(),
            buckets: vec![
                Bucket {
                    starts_at: 0,
                    statistics: measured.clone(),
                },
                Bucket {
                    starts_at: 1,
                    statistics: Statistics::default(),
                },
                Bucket {
                    starts_at: 2,
                    statistics: measured,
                },
            ],
            breakdowns: vec![],
            observed_at: 0,
            collection_started_at: None,
            truncated: false,
            scanned_attempts: 0,
            source: String::new(),
        };
        let paths = line_paths(&report, View::Tokens, None, 10.0);
        assert_eq!(paths.len(), 2);
        assert!(paths
            .iter()
            .all(|path| path.starts_with("M ") && !path.contains("L ")));
        assert!(line_paths(&report, View::Cost, None, 1.0).is_empty());
    }

    #[test]
    fn dashboard_keeps_missing_measurements_and_incomparable_costs_separate() {
        let mut stats = Statistics::default();
        assert_eq!(tokens(&stats.total_tokens), "—");
        assert_eq!(cost_text(&stats), "—");
        let cost = CostTotal {
            currency: "USD".into(),
            basis: CostBasis::EstimatedApi,
            millionths: 2_000_000,
            reported: 1,
            attempts: 1,
        };
        stats.costs.push(cost.clone());
        let mut other = cost.clone();
        other.currency = "EUR".into();
        assert_eq!(cost_value(&stats, Some(&other)), None);
        assert_eq!(cost_value(&stats, Some(&cost)), Some(2_000_000));
        assert_eq!(share(None, 100), "—");
        assert_eq!(share(Some(20), 100), "20.0%");
    }
}

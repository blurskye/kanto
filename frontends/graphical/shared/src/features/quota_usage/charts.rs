//! Rust SVG charts with equivalent focusable data tables. No generated samples/JS/eval.
use super::*;
fn label(metric: Metric) -> &'static str {
    match metric {
        Metric::Logical => "Requests",
        Metric::Attempts => "Attempts",
        Metric::Tokens => "Reported tokens",
        Metric::Errors => "Failed and rejected attempts",
        Metric::Latency => "p95 duration (ms)",
        Metric::FirstToken => "p95 first-token time (ms)",
    }
}
fn value(s: &Statistics, metric: Metric) -> Option<f64> {
    match metric {
        Metric::Logical => Some(s.logical_requests as f64),
        Metric::Attempts => Some(s.physical_attempts as f64),
        Metric::Tokens => s.total_tokens.value.map(|v| v as f64),
        Metric::Errors => Some((s.failed + s.rejected) as f64),
        Metric::Latency => s.duration_p95_ms.map(|v| v as f64),
        Metric::FirstToken => s.first_token_p95_ms.map(|v| v as f64),
    }
}
#[component]
pub(super) fn Trend(report: UsageReport, metric: Metric) -> Element {
    let points = report
        .buckets
        .iter()
        .map(|b| (b.starts_at, value(&b.statistics, metric)))
        .collect();
    rsx! { Plot { points, title: label(metric).to_owned(), from: report.query.from, until: report.query.until, offset: report.query.utc_offset_minutes, granularity: report.query.granularity.seconds() }
        if metric == Metric::Tokens { p { class: "quota-note", "Cached input and reasoning are part of the totals, not added twice." } }
    }
}
#[component]
pub(super) fn CostTrends(report: UsageReport) -> Element {
    let currencies: std::collections::BTreeSet<_> = report
        .summary
        .costs
        .iter()
        .map(|c| (c.currency.clone(), c.basis))
        .collect();
    rsx! {
        h3 { "Cost" }
        if currencies.is_empty() { p { "Cost unknown." } }
        for (currency,basis) in currencies {
            Plot {
                title: format!("{} ({:?}) — not combined with other bases",currency,basis),
                points: report.buckets.iter().map(|b| (b.starts_at,b.statistics.costs.iter().find(|c| c.currency==currency && c.basis==basis).map(|c| c.millionths as f64/1_000_000.0))).collect(),
                from: report.query.from, until: report.query.until, offset: report.query.utc_offset_minutes, granularity: report.query.granularity.seconds()
            }
        }
    }
}
#[component]
fn Plot(
    points: Vec<(i64, Option<f64>)>,
    title: String,
    from: i64,
    until: i64,
    offset: i32,
    granularity: i64,
) -> Element {
    let max = points
        .iter()
        .filter_map(|(_, v)| *v)
        .fold(0f64, f64::max)
        .max(1.0);
    let duration = (until - from).max(1) as f64;
    let width = (granularity as f64 / duration * 560.0).clamp(1.0, 44.0);
    rsx! {
        figure { class: "quota-chart",
            figcaption { "{title} · UTC offset {offset} minutes" }
            if points.is_empty() { p { "No data in this range." } }
            else {
                svg { view_box: "0 0 640 220", role: "img", "aria-label": title.clone(),
                    title { "{title}. Equivalent values in the following table." }
                    line { x1: "48", y1: "180", x2: "620", y2: "180", stroke: "currentColor" }
                    line { x1: "48", y1: "20", x2: "48", y2: "180", stroke: "currentColor" }
                    text { x: "0", y: "24", fill: "currentColor", "{max:.2}" }
                    text { x: "8", y: "180", fill: "currentColor", "0" }
                    text { x: "48", y: "210", fill: "currentColor", {local_datetime(from, offset)} }
                    text { x: "620", y: "210", text_anchor: "end", fill: "currentColor", {local_datetime(until, offset)} }
                    for (time,value) in points.iter() {
                        if let Some(value) = value {
                            rect { x: (48.0+((*time-from) as f64/duration*560.0)).max(48.0).to_string(), y: (180.0-value/max*150.0).to_string(),
                                width: width.to_string(), height: (value/max*150.0).max(1.0).to_string(), fill: "currentColor", tabindex: "0",
                                "aria-label": format!("{}: {value:.2}", local_datetime(*time, offset)), title { {format!("{}: {value:.2}", local_datetime(*time, offset))} }
                            }
                        }
                    }
                }
                details { summary { "Values by time (gaps omitted)" }
                    div { class: "quota-table-scroll", table { caption { "{title}" }
                        thead { tr { th { scope: "col", "Bucket time" } th { scope: "col", "Measured value" } } }
                        tbody { for (time,value) in points { tr { th { scope: "row", {local_datetime(time, offset)} } td { tabindex: "0", {value.map(|v|format!("{v:.2}")).unwrap_or_else(||"Unknown".into())} } } } }
                    } }
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_tokens_and_latencies_are_not_chart_zeroes() {
        let statistics = Statistics::default();
        assert_eq!(value(&statistics, Metric::Tokens), None);
        assert_eq!(value(&statistics, Metric::Latency), None);
        assert_eq!(value(&statistics, Metric::Attempts), Some(0.0));
    }
}

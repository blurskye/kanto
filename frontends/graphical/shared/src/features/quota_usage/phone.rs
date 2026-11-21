//! Phone usage layout; report loading and account actions stay in the usage owner.
use super::{
    dashboard::{Filters, Overview, View},
    *,
};
use crate::primitives::controls::Button;

#[component]
pub(super) fn PhoneDashboard(
    app: Signal<AppState>,
    mut state: Signal<State>,
    active: bool,
) -> Element {
    let mut view = use_signal(|| View::Cost);
    let mut filtering = use_signal(|| false);
    let mut accounts = use_signal(|| false);
    let data = state
        .read()
        .loaded
        .clone()
        .filter(|d| d.source.runtime_current());
    let pending = state.read().pending;
    let query = state.read().query.clone();
    let days = query
        .as_ref()
        .map(|q| (q.until - q.from) / 86400)
        .unwrap_or(30);
    rsx! {
        section { class: "phone-usage usage-dashboard", aria_label: "Quota and usage", inert: if active { None } else { Some("") },
            div { class: "phone-usage-period settings-release-choice-group", role: "group", aria_label: "Time range",
                for (range, label) in [(1, "Past 24h"), (7, "7 days"), (30, "30 days"), (90, "90 days")] {
                    Button { class: "settings-release-action", aria_pressed: days == range, onclick: move |_| {
                        let until = crate::platform::clock::now_seconds();
                        update_query(state, |q| { q.until = until; q.from = until - range * 86400; q.granularity = if range == 1 { Granularity::Hour } else { Granularity::Day }; });
                    }, "{label}" }
                }
            }
            div { class: "phone-usage-controls",
                div { class: "settings-release-choice-group", role: "group", aria_label: "Show",
                    for (choice, label) in [(View::Cost, "Cost"), (View::Tokens, "Tokens"), (View::Limits, "Limits")] {
                        Button { class: "settings-release-action", aria_pressed: view() == choice, onclick: move |_| view.set(choice), "{label}" }
                    }
                }
                Button { class: "settings-release-action", onclick: move |_| filtering.set(true), "Filters" }
                Button { class: "usage-refresh", aria_label: "Refresh", disabled: pending, onclick: move |_| state.with_mut(|s| { s.refresh = Edit::default(); s.generation = Edit::default(); }),
                    svg { view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "1.5", "aria-hidden": "true", path { d: "M3 4v6h6M3 10a9 9 0 1 1 1 8" } }
                }
            }
            if let Some(error) = state.read().error.clone() { p { class: "settings-release-error", role: "alert", "{error}" } }
            if pending { p { class: "settings-release-help", role: "status", "Loading usage…" } }
            if let Some(data) = &data {
                if data.report.truncated { p { class: "settings-release-help", role: "status", "Partial results. Narrow the range or filters to see everything." } }
                if query.as_ref() != Some(&data.report.query) { p { class: "settings-release-help", role: "status", "Showing the previous results until the new filters load." } }
                if view() == View::Limits {
                    if data.accounts.is_empty() { div { class: "settings-empty", "No accounts connected" } }
                    else { views::Capacity { accounts: data.accounts.clone() } }
                } else {
                    Overview { state, report: data.report.clone(), provider_reports: data.provider_reports.clone(), view: view() }
                }
                if !data.accounts.is_empty() {
                    Button { class: "settings-release-link", onclick: move |_| accounts.set(true), "Plan & billing" span { "›" } }
                }
                details { class: "usage-report-details", summary { "Recent requests & export" }
                    views::Requests { state, page: data.requests.clone(), pending }
                    views::Reports { state, report: data.report.clone(), comparison: data.comparison.clone() }
                }
                p { class: "settings-release-help", {range_note(&data.report)} }
            } else if !pending { div { class: "settings-empty", "Nothing to show yet. Refresh to load usage." } }
            crate::features::settings_controls::SettingsModal { title: "Filters", compact: true, open: active && filtering(), on_close: move |_| filtering.set(false),
                footer: rsx! { Button { class: "settings-release-action settings-primary", onclick: move |_| filtering.set(false), "Done" } },
                Filters { state }
                details { class: "settings-release-more", summary { "Advanced report options" } views::Toolbar { state, pending } }
            }
            crate::features::settings_controls::SettingsModal { title: "Account usage", compact: true, open: active && accounts(), on_close: move |_| accounts.set(false),
                if let Some(data) = &data { views::Accounts { app, state, accounts: data.accounts.clone() } }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phone_usage_shows_period_and_metric_controls_without_inline_filters() {
        fn scene() -> Element {
            let app = use_signal(AppState::default);
            let state = use_signal(State::default);
            rsx! { PhoneDashboard { app, state, active: true } }
        }
        let mut dom = VirtualDom::new(scene);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        for label in [
            "Past 24h", "7 days", "30 days", "90 days", "Cost", "Tokens", "Limits", "Filters",
            "Refresh",
        ] {
            assert!(html.contains(label), "{label}: {html}");
        }
        assert!(html.contains("Nothing to show yet"));
        assert!(!html.contains("datetime-local"));
        assert!(!html.contains("quota-tabs"));
    }
}

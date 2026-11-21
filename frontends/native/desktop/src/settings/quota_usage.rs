//! Usage dashboard backed by the daemon's reports and provider-native quota readings.
use super::layout::{card, empty, input_box, note, outline_button, run, segment, segments};
use crate::{
    composer::input::TextInput,
    session::Session,
    theme::{px, Theme},
};
use gpui::{
    canvas, div, point, prelude::*, relative, ClickEvent, Context, Div, Entity, PathBuilder,
    Render, Window,
};
use kanto_client::providers::usage_reporting::UsageReportingConnection;
use kanto_contracts::providers::usage::reporting::*;
use kanto_frontend_shared::presentation::usage::money;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq)]
enum View {
    Cost,
    Tokens,
    Limits,
}
#[derive(Clone, Copy, PartialEq)]
enum Split {
    Model,
    Account,
    Agent,
    Project,
    Day,
}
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
    fn label(self) -> &'static str {
        match self {
            Self::Model => "Model",
            Self::Account => "Account",
            Self::Agent => "Agent",
            Self::Project => "Project",
            Self::Day => "Day",
        }
    }
}
pub struct QuotaUsagePage {
    session: Session,
    days: u32,
    query: UsageQuery,
    report: Option<UsageReport>,
    provider_reports: Vec<UsageReport>,
    accounts: Vec<AccountUsage>,
    loading: bool,
    error: Option<String>,
    view: View,
    split: Split,
    numbers_open: bool,
    filters_open: bool,
    filter_menu: Option<Split>,
    search: Entity<TextInput>,
    account: Option<usize>,
}
impl QuotaUsagePage {
    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        Self {
            session,
            days: 30,
            query: query_for(30, now_seconds()),
            report: None,
            provider_reports: Vec::new(),
            accounts: Vec::new(),
            loading: false,
            error: None,
            view: View::Cost,
            split: Split::Model,
            numbers_open: false,
            filters_open: false,
            filter_menu: None,
            search: cx.new(|cx| TextInput::new(cx, "Search requests", false, false)),
            account: None,
        }
    }
    pub fn on_open(&mut self, cx: &mut Context<Self>) {
        self.reload(cx);
    }
    fn reload(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        self.error = None;
        let query = self.query.clone();
        let expected = query.clone();
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                let report = connection
                    .usage_report(query.clone())
                    .await
                    .map_err(|e| e.to_string())?;
                let accounts = connection
                    .usage_accounts()
                    .await
                    .map_err(|e| e.to_string())?;
                let mut provider_reports = Vec::new();
                if query.provider_id.is_none() {
                    for provider in report
                        .breakdowns
                        .iter()
                        .filter(|b| b.kind == BreakdownKind::Provider)
                    {
                        let mut query = query.clone();
                        query.provider_id = Some(provider.id.clone());
                        provider_reports.push(
                            connection
                                .usage_report(query)
                                .await
                                .map_err(|e| e.to_string())?,
                        );
                    }
                }
                Ok((report, accounts, provider_reports))
            },
            move |this, result, cx| {
                if this.query != expected {
                    return;
                }
                this.loading = false;
                match result {
                    Ok((report, accounts, providers)) => {
                        this.report = Some(report);
                        this.accounts = accounts;
                        this.provider_reports = providers;
                    }
                    Err(error) => this.error = Some(format!("Couldn't load usage: {error}")),
                }
                cx.notify();
            },
        );
        cx.notify();
    }
    fn choose(&mut self, days: u32, cx: &mut Context<Self>) {
        self.days = days;
        self.query.until = now_seconds();
        self.query.from = self.query.until.saturating_sub(i64::from(days) * 86400);
        self.query.granularity = if days == 1 {
            Granularity::Hour
        } else {
            Granularity::Day
        };
        self.reload(cx);
    }
    fn close_filters(&mut self, cx: &mut Context<Self>) {
        self.filters_open = false;
        self.filter_menu = None;
        cx.notify();
    }
    fn close_account(&mut self, cx: &mut Context<Self>) {
        self.account = None;
        cx.notify();
    }
    fn filter(&mut self, split: Split, value: Option<String>, cx: &mut Context<Self>) {
        match split {
            Split::Account => self.query.account_id = value,
            Split::Model => self.query.model_id = value,
            Split::Agent => self.query.agent_id = value,
            Split::Project => self.query.project_id = value,
            Split::Day => return,
        }
        self.filter_menu = None;
        self.reload(cx);
    }
    fn filter_value(&self, split: Split) -> Option<&str> {
        match split {
            Split::Account => self.query.account_id.as_deref(),
            Split::Model => self.query.model_id.as_deref(),
            Split::Agent => self.query.agent_id.as_deref(),
            Split::Project => self.query.project_id.as_deref(),
            Split::Day => None,
        }
    }
    fn limits(&self, theme: Theme) -> Div {
        if self.accounts.is_empty() {
            return card(theme).child(empty("No accounts connected", theme));
        }
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child("Current capacity")
            .child(note("Each shared allowance appears once.", theme));
        let mut seen = std::collections::HashSet::new();
        for account in &self.accounts {
            if let Some(snapshot) = &account.quota {
                if let Some(subject) = &snapshot.verified_subject {
                    if !seen.insert((snapshot.provider_id.clone(), subject.clone())) {
                        continue;
                    }
                }
                body = body.child(quota(snapshot, theme));
            }
        }
        if !self.accounts.iter().any(|a| a.quota.is_some()) {
            body = body.child(note(
                "No current readings yet. Open an account to see its last reading.",
                theme,
            ));
        }
        body
    }
    fn breakdown(&self, report: &UsageReport, theme: Theme) -> Div {
        let basis = report.summary.costs.first();
        let total = amount(&report.summary, self.view, basis).unwrap_or(0);
        let mut rows: Vec<_> = if let Some(kind) = self.split.kind() {
            report
                .breakdowns
                .iter()
                .filter(|b| b.kind == kind)
                .map(|b| (b.id.clone(), b.statistics.clone()))
                .collect()
        } else {
            report
                .buckets
                .iter()
                .map(|b| (date_label(b.starts_at), b.statistics.clone()))
                .collect()
        };
        rows.sort_by_key(|(_, stats)| {
            std::cmp::Reverse(amount(stats, self.view, basis).unwrap_or(0))
        });
        let max = rows
            .iter()
            .filter_map(|(_, s)| amount(s, self.view, basis))
            .max()
            .unwrap_or(1)
            .max(1);
        let mut table = div().flex().flex_col().child(
            table_row(
                "#",
                self.split.label(),
                if self.view == View::Cost {
                    "Cost"
                } else {
                    "Tokens"
                },
                "Share",
                if self.view == View::Cost {
                    "Tokens"
                } else {
                    "Requests"
                },
                theme,
            )
            .text_size(px(11.))
            .text_color(theme.muted),
        );
        if rows.is_empty() {
            table = table.child(
                div()
                    .py(px(10.))
                    .border_b_1()
                    .border_color(theme.line)
                    .child(note("Nothing in this range", theme)),
            );
        }
        for (index, (label, stats)) in rows.iter().take(12).enumerate() {
            let ratio = amount(stats, self.view, basis).unwrap_or(0) as f32 / max as f32;
            table = table.child(
                div()
                    .relative()
                    .child(table_row(
                        &(index + 1).to_string(),
                        label,
                        &value_text(stats, self.view),
                        &share(amount(stats, self.view, basis), total),
                        &if self.view == View::Tokens {
                            stats.logical_requests.to_string()
                        } else {
                            tokens(&stats.total_tokens)
                        },
                        theme,
                    ))
                    .child(
                        div()
                            .absolute()
                            .left(px(22.))
                            .bottom(px(8.))
                            .w(relative(ratio * 0.43))
                            .h(px(2.))
                            .bg(theme.accent),
                    ),
            );
        }
        table
    }
}
impl Render for QuotaUsagePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        let mut ranges = segments(theme).h(px(29.));
        for (days, label) in [
            (1, "Past 24h"),
            (7, "7 days"),
            (30, "30 days"),
            (90, "90 days"),
        ] {
            ranges = ranges.child(
                segment(
                    ("usage-range", days as usize),
                    label,
                    self.days == days,
                    theme,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.choose(days, cx))),
            );
        }
        let mut views = segments(theme).h(px(29.));
        for (index, (view, label)) in [
            (View::Cost, "Cost"),
            (View::Tokens, "Tokens"),
            (View::Limits, "Limits"),
        ]
        .into_iter()
        .enumerate()
        {
            views = views.child(
                segment(("usage-view", index), label, self.view == view, theme).on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.view = view;
                        cx.notify();
                    }),
                ),
            );
        }
        let mut page = div().flex().flex_col().mt(px(-2.)).gap(px(28.)).child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(ranges)
                .child(views)
                .child(div().flex_1())
                .child(
                    outline_button("usage-filters", "Filters", theme).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            this.filters_open = true;
                            cx.notify();
                        },
                    )),
                )
                .child(
                    outline_button("usage-refresh", "↶", theme)
                        .border_0()
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            if !this.loading {
                                this.reload(cx);
                            }
                        })),
                ),
        );
        if let Some(error) = &self.error {
            page = page.child(note(error.clone(), theme).text_color(theme.danger));
        }
        if let Some(report) = &self.report {
            if report.truncated {
                page = page.child(note(
                    "Partial results. Narrow the range or filters to see everything.",
                    theme,
                ));
            }
            if self.view == View::Limits {
                page = page.child(self.limits(theme));
            } else {
                let stats = &report.summary;
                let mut hero = div()
                    .w(px(268.))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(px(30.))
                            .line_height(px(37.5))
                            .child(value_text(stats, self.view)),
                    )
                    .child(
                        note(format!("{} requests", stats.logical_requests), theme)
                            .text_size(px(11.)),
                    );
                let mut providers: Vec<_> = report
                    .breakdowns
                    .iter()
                    .filter(|b| b.kind == BreakdownKind::Provider)
                    .collect();
                let basis = stats.costs.first();
                providers.sort_by_key(|b| {
                    std::cmp::Reverse(amount(&b.statistics, self.view, basis).unwrap_or(0))
                });
                if providers.is_empty() {
                    hero = hero.child(note("No usage yet", theme).text_size(px(11.)));
                }
                for (index, provider) in providers.iter().enumerate() {
                    let id = provider.id.clone();
                    hero = hero.child(
                        div()
                            .id(("usage-provider", index))
                            .flex()
                            .flex_col()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.query.provider_id =
                                    if this.query.provider_id.as_ref() == Some(&id) {
                                        None
                                    } else {
                                        Some(id.clone())
                                    };
                                this.reload(cx);
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div().size(px(7.)).rounded_full().bg(series_color(index)),
                                    )
                                    .child(
                                        div().flex_1().child(
                                            kanto_contracts::providers::inventory::find_provider(
                                                &provider.id,
                                            )
                                            .map(|p| p.label)
                                            .unwrap_or(&provider.id)
                                            .to_owned(),
                                        ),
                                    )
                                    .child(value_text(&provider.statistics, self.view)),
                            )
                            .child(
                                note(
                                    format!(
                                        "{} · {} requests · {} tokens",
                                        share(
                                            amount(&provider.statistics, self.view, basis),
                                            amount(stats, self.view, basis).unwrap_or(0)
                                        ),
                                        provider.statistics.logical_requests,
                                        tokens(&provider.statistics.total_tokens)
                                    ),
                                    theme,
                                )
                                .text_size(px(11.)),
                            ),
                    );
                }
                let mut chart = div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(div().text_size(px(12.)).line_height(px(18.)).child(format!(
                        "{} {}",
                        if report.query.granularity == Granularity::Hour {
                            "Hourly"
                        } else {
                            "Daily"
                        },
                        if self.view == View::Tokens {
                            "tokens"
                        } else {
                            "cost"
                        }
                    )))
                    .child(chart(report, &self.provider_reports, self.view, theme))
                    .child(
                        div()
                            .id("usage-numbers")
                            .mt(px(5.))
                            .cursor_pointer()
                            .text_color(theme.muted)
                            .text_size(px(12.))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.numbers_open = !this.numbers_open;
                                cx.notify();
                            }))
                            .child(if self.numbers_open {
                                "▾ See the numbers"
                            } else {
                                "▸ See the numbers"
                            }),
                    );
                if self.numbers_open {
                    for bucket in &report.buckets {
                        chart = chart.child(
                            div()
                                .flex()
                                .justify_between()
                                .child(date_label(bucket.starts_at))
                                .child(value_text(&bucket.statistics, self.view)),
                        );
                    }
                }
                page = page.child(div().flex().gap(px(28.)).child(hero).child(chart));
                let mut totals = div().flex().gap(px(14.));
                for (label, value) in [
                    ("Processed tokens", tokens(&stats.total_tokens)),
                    ("Cached input", tokens(&stats.cached_input)),
                    (
                        "Uncached input",
                        stats
                            .input
                            .value
                            .zip(stats.cached_input.value)
                            .map(|(a, b)| compact(a.saturating_sub(b)))
                            .unwrap_or_else(|| "—".into()),
                    ),
                    ("Output", tokens(&stats.output)),
                    ("Cache savings", "—".into()),
                    ("Failed", stats.failed.to_string()),
                ] {
                    totals = totals.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(note(label, theme).text_size(px(11.)))
                            .child(div().text_size(px(18.)).line_height(px(25.)).child(value)),
                    );
                }
                page = page.child(
                    div()
                        .flex()
                        .flex_col()
                        .mt(px(4.))
                        .gap(px(12.))
                        .child(note("Totals", theme))
                        .child(totals),
                );
                let mut splits = segments(theme);
                for (index, split) in [
                    Split::Model,
                    Split::Account,
                    Split::Agent,
                    Split::Project,
                    Split::Day,
                ]
                .into_iter()
                .enumerate()
                {
                    splits = splits.child(
                        segment(
                            ("usage-split", index),
                            split.label(),
                            self.split == split,
                            theme,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.split = split;
                                cx.notify();
                            },
                        )),
                    );
                }
                page = page.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(note("Breakdown", theme))
                                .child(splits),
                        )
                        .child(self.breakdown(report, theme)),
                );
            }
            if !self.accounts.is_empty() {
                let mut accounts = card(theme);
                for (index, account) in self.accounts.iter().enumerate() {
                    accounts = accounts.child(
                        super::layout::row(theme, index + 1 == self.accounts.len())
                            .id(("usage-account", index))
                            .cursor_pointer()
                            .hover(move |s| s.bg(theme.hover))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.account = Some(index);
                                cx.notify();
                            }))
                            .child(super::layout::row_text(
                                account.label.clone(),
                                account.provider_id.clone(),
                                theme,
                            ))
                            .child("›"),
                    );
                }
                page = page.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .child(note("Plan & billing", theme))
                        .child(accounts),
                );
            }
        }
        if self.filters_open {
            let mut body = div().flex().flex_col().gap(px(12.));
            for (index, split) in [Split::Account, Split::Model, Split::Project, Split::Agent]
                .into_iter()
                .enumerate()
            {
                let mut field = div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(note(split.label(), theme))
                    .child(
                        outline_button(
                            ("usage-filter", index),
                            self.filter_value(split).unwrap_or("All"),
                            theme,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.filter_menu = if this.filter_menu == Some(split) {
                                    None
                                } else {
                                    Some(split)
                                };
                                cx.notify();
                            },
                        )),
                    );
                if self.filter_menu == Some(split) {
                    field = field.child(
                        outline_button(("usage-filter-all", index), "All", theme).on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.filter(split, None, cx)
                            }),
                        ),
                    );
                    if let Some(report) = &self.report {
                        for (position, item) in report
                            .breakdowns
                            .iter()
                            .filter(|b| Some(b.kind.clone()) == split.kind())
                            .enumerate()
                        {
                            let value = item.id.clone();
                            field = field.child(
                                outline_button(("usage-filter-option", position), &value, theme)
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.filter(split, Some(value.clone()), cx)
                                    })),
                            );
                        }
                    }
                }
                body = body.child(field);
            }
            body = body
                .child(note("Search requests", theme))
                .child(input_box(self.search.clone(), theme))
                .child(
                    outline_button("usage-apply-search", "Apply search", theme).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.query.search = this.search.read(cx).text().to_owned();
                            this.reload(cx);
                        }),
                    ),
                )
                .child(
                    outline_button("usage-clear-filters", "Clear all", theme).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.query = query_for(this.days, now_seconds());
                            this.search.update(cx, |input, cx| input.set_text("", cx));
                            this.reload(cx);
                        }),
                    ),
                );
            let footer = outline_button("usage-filters-done", "Done", theme)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close_filters(cx)));
            page = page.child(super::modal::render(
                "Filters",
                body,
                footer,
                theme,
                window,
                cx,
                Self::close_filters,
            ));
        }
        if let Some(account) = self.account.and_then(|i| self.accounts.get(i)) {
            let mut body = div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(account.label.clone())
                .child(note(
                    format!(
                        "{} · Plan {}",
                        account.provider_id,
                        account.plan.as_deref().unwrap_or("Unknown")
                    ),
                    theme,
                ));
            if let Some(snapshot) = &account.quota {
                body = body.child(quota(snapshot, theme));
            } else {
                body = body.child(note("No current readings yet.", theme));
            }
            body = body.child(note(
                match &account.reset_support {
                    ResetSupport::Unavailable { reason, .. } => reason.clone(),
                    ResetSupport::Supported { .. } => "Resets available".into(),
                },
                theme,
            ));
            page = page.child(super::modal::render(
                "Account usage",
                body,
                div(),
                theme,
                window,
                cx,
                Self::close_account,
            ));
        }
        page
    }
}
fn compact(value: u64) -> String {
    if value >= 1_000_000 {
        format!("{:.1}M", value as f64 / 1_000_000.)
    } else if value >= 1000 {
        format!("{:.1}K", value as f64 / 1000.)
    } else {
        value.to_string()
    }
}
fn tokens(m: &Measurement) -> String {
    m.value.map(compact).unwrap_or_else(|| "—".into())
}
fn amount(stats: &Statistics, view: View, selected: Option<&CostTotal>) -> Option<u64> {
    if view == View::Tokens {
        stats.total_tokens.value
    } else {
        let selected = selected?;
        stats
            .costs
            .iter()
            .find(|c| c.currency == selected.currency && c.basis == selected.basis)
            .map(|c| c.millionths)
    }
}
fn value_text(stats: &Statistics, view: View) -> String {
    if view == View::Tokens {
        tokens(&stats.total_tokens)
    } else if stats.costs.is_empty() {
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
fn share(value: Option<u64>, total: u64) -> String {
    if total == 0 {
        "—".into()
    } else {
        value
            .map(|v| format!("{:.1}%", v as f64 * 100. / total as f64))
            .unwrap_or_else(|| "—".into())
    }
}
fn table_row(rank: &str, label: &str, value: &str, share: &str, tokens: &str, theme: Theme) -> Div {
    div()
        .flex()
        .items_center()
        .py(px(7.))
        .border_b_1()
        .border_color(theme.line)
        .text_size(px(12.))
        .child(
            div()
                .w(px(22.))
                .text_color(theme.muted)
                .child(rank.to_owned()),
        )
        .child(div().w(relative(0.45)).child(label.to_owned()))
        .child(div().flex_1().text_right().child(value.to_owned()))
        .child(
            div()
                .flex_1()
                .text_right()
                .text_color(theme.muted)
                .child(share.to_owned()),
        )
        .child(
            div()
                .flex_1()
                .text_right()
                .text_color(theme.muted)
                .child(tokens.to_owned()),
        )
}
fn quota(snapshot: &kanto_contracts::providers::quota::SubjectSnapshot, theme: Theme) -> Div {
    let fresh = now_seconds() < snapshot.fresh_until && now_seconds() >= snapshot.observed_at;
    let mut body = card(theme)
        .p(px(14.))
        .gap(px(8.))
        .child(format!(
            "{} / {}",
            snapshot.provider_id, snapshot.account_id
        ))
        .child(note(
            format!(
                "Usage: {} · {}",
                match snapshot.ordinary_usage_allowed {
                    Some(true) => "Confirmed allowed",
                    Some(false) => "Confirmed blocked",
                    None => "Unknown",
                },
                if fresh { "Fresh" } else { "Old reading" }
            ),
            theme,
        ))
        .child(note(
            format!(
                "Source {} · Shared allowance: {}",
                snapshot.source,
                snapshot.verified_subject.as_deref().unwrap_or("not known")
            ),
            theme,
        ));
    for measured in &snapshot.windows {
        let window = &measured.window;
        let mut meter = div().flex().flex_col().gap(px(6.)).child(format!(
            "{} · {} · {}",
            window.label, measured.unit, measured.semantics
        ));
        if let Some(percent) = window
            .used_percent
            .filter(|p| p.is_finite() && (0.0..=100.0).contains(p))
        {
            meter = meter
                .child(
                    div().h(px(6.)).rounded_full().bg(theme.raised).child(
                        div()
                            .h_full()
                            .w(relative(percent as f32 / 100.))
                            .rounded_full()
                            .bg(theme.accent),
                    ),
                )
                .child(note(format!("{percent:.2}% used"), theme));
        }
        meter = meter.child(note(
            format!(
                "Remaining {} / limit {} · reset {}",
                window
                    .remaining
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "Unknown".into()),
                window
                    .limit
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "Unknown".into()),
                window.reset_at.as_deref().unwrap_or("Unknown")
            ),
            theme,
        ));
        body = body.child(meter);
    }
    body.child(note(
        format!(
            "Resets available: {}",
            snapshot
                .available_reset_count
                .map(|v| v.to_string())
                .unwrap_or_else(|| "Unknown".into())
        ),
        theme,
    ))
}
fn series_color(index: usize) -> gpui::Hsla {
    gpui::rgb([0x2f8cff, 0xef5e13, 0x12aa82, 0xa98bf0][index % 4]).into()
}
fn chart(report: &UsageReport, providers: &[UsageReport], view: View, theme: Theme) -> Div {
    let basis = report.summary.costs.first();
    let reports = if providers.is_empty() {
        vec![report.clone()]
    } else {
        providers.to_vec()
    };
    let max = reports
        .iter()
        .flat_map(|r| &r.buckets)
        .filter_map(|b| amount(&b.statistics, view, basis))
        .max()
        .unwrap_or(1)
        .max(1) as f32;
    let lines: Vec<Vec<Option<(f32, f32)>>> = reports
        .iter()
        .map(|r| {
            r.buckets
                .iter()
                .map(|b| {
                    amount(&b.statistics, view, basis).map(|v| {
                        (
                            (b.starts_at - report.query.from) as f32
                                / (report.query.until - report.query.from).max(1) as f32,
                            v as f32 / max,
                        )
                    })
                })
                .collect()
        })
        .collect();
    let mut plot = div().relative().h(px(216.)).w_full();
    for (index, value) in [max, max / 2., 0.].into_iter().enumerate() {
        let label = if index == 2 {
            "0".into()
        } else if view == View::Tokens {
            compact(value as u64)
        } else if let Some(cost) = basis {
            if cost.currency == "USD" {
                format!("${:.0}", value / 1_000_000.)
            } else {
                format!("{:.2} {}", value / 1_000_000., cost.currency)
            }
        } else {
            "—".into()
        };
        plot = plot.child(
            div()
                .absolute()
                .left(px(0.))
                .right(px(10.))
                .top(px(16. + index as f32 * 84.5))
                .line_height(px(12.))
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .w(px(36.))
                        .text_right()
                        .text_size(px(10.))
                        .text_color(theme.muted)
                        .child(label),
                )
                .child(div().flex_1().h(px(1.)).bg(theme.line)),
        );
    }
    plot = plot.child(
        div()
            .absolute()
            .left(px(42.))
            .right(px(10.))
            .top(px(20.))
            .bottom(px(27.))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        for (index, line) in lines.iter().enumerate() {
                            let mut path = PathBuilder::stroke(px(1.7));
                            let mut started = false;
                            for value in line {
                                if let Some((x, y)) = value {
                                    let p = point(
                                        bounds.left() + bounds.size.width * *x,
                                        bounds.bottom() - bounds.size.height * *y,
                                    );
                                    if started {
                                        path.line_to(p);
                                    } else {
                                        path.move_to(p);
                                        started = true;
                                    }
                                } else {
                                    started = false;
                                }
                            }
                            if let Ok(path) = path.build() {
                                window.paint_path(path, series_color(index));
                            }
                        }
                    },
                )
                .size_full(),
            ),
    );
    if report.buckets.is_empty() {
        plot = plot.child(
            div()
                .absolute()
                .top(relative(0.46))
                .left(relative(0.40))
                .text_size(px(12.))
                .text_color(theme.muted)
                .child("No data in this range"),
        );
    }
    plot.child(
        div()
            .absolute()
            .left(px(42.))
            .right(px(10.))
            .bottom(px(0.))
            .flex()
            .justify_between()
            .text_size(px(10.))
            .text_color(theme.muted)
            .child(date_label(report.query.from))
            .child(date_label(report.query.until)),
    )
}
fn date_label(seconds: i64) -> String {
    // Gregorian civil date from Unix days, independent of the host's locale/time zone.
    let z = seconds.div_euclid(86400) + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    format!(
        "{} {day}",
        ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"]
            [(month - 1) as usize]
    )
}
fn query_for(days: u32, now: i64) -> UsageQuery {
    UsageQuery {
        from: now.saturating_sub(i64::from(days) * 86400),
        until: now,
        granularity: if days == 1 {
            Granularity::Hour
        } else {
            Granularity::Day
        },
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
        page_size: 50,
    }
}
fn now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |e| i64::try_from(e.as_secs()).unwrap_or(i64::MAX))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unknown_is_not_zero_and_cost_bases_are_not_combined() {
        let mut stats = Statistics::default();
        assert_eq!(tokens(&stats.total_tokens), "—");
        assert_eq!(amount(&stats, View::Cost, None), None);
        let billed = CostTotal {
            currency: "USD".into(),
            basis: CostBasis::ProviderBilled,
            millionths: 12,
            reported: 1,
            attempts: 1,
        };
        stats.costs = vec![
            billed.clone(),
            CostTotal {
                basis: CostBasis::EstimatedApi,
                millionths: 24,
                ..billed.clone()
            },
        ];
        assert_eq!(amount(&stats, View::Cost, Some(&billed)), Some(12));
        assert_eq!(date_label(0), "JAN 1");
        assert_eq!(query_for(90, 10000000).from, 2224000);
    }
    #[gpui::test]
    fn empty_dashboard_keeps_chart_totals_and_breakdown(cx: &mut gpui::TestAppContext) {
        let page = cx.add_window(|_, cx| {
            let mut page = QuotaUsagePage::new(crate::settings::tests::session(), cx);
            page.report = Some(UsageReport {
                query: page.query.clone(),
                summary: Statistics::default(),
                buckets: vec![],
                breakdowns: vec![],
                observed_at: 0,
                collection_started_at: None,
                truncated: false,
                scanned_attempts: 0,
                source: String::new(),
            });
            page
        });
        page.update(cx, |page, window, cx| {
            let _ = page.render(window, cx);
            page.view = View::Limits;
            let _ = page.render(window, cx);
        })
        .unwrap();
    }
}

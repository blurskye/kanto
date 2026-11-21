//! Provider-reported context and cost for the current chat and model. The ring and its percent
//! show only once the share is known; with nothing measured the toolbar gets the room back.
use super::{Composer, Menu};
use crate::{
    dropdown::{self, Placement},
    single_line::SingleLine,
    theme::{px, Theme, MENU_RADIUS, TEXT_CAPTION, TEXT_SMALL},
};
use gpui::{
    div, hsla, point, prelude::*, AnyElement, BoxShadow, ClickEvent, Context, Div, FontWeight,
    Hsla, MouseDownEvent, SharedString,
};
use kanto_contracts::{conversations::sessions::ChatContextUsage, inspection::RequestMetrics};

/// Tokens used, the context window, and the share used in percent.
fn counts(usage: &ChatContextUsage) -> (Option<u64>, Option<u64>, Option<f64>) {
    let used = usage.input_tokens.checked_add(usage.output_tokens);
    let capacity = usage.context_window.filter(|value| *value > 0);
    let percent = used
        .zip(capacity)
        .map(|(used, capacity)| (used as f64 / capacity as f64 * 100.).clamp(0., 100.));
    (used, capacity, percent)
}

/// Whole percents, with "<1" for a share that is real but rounds to nothing.
fn format_percent(value: f64) -> String {
    if value > 0. && value < 1. {
        "<1".into()
    } else {
        format!("{}", value.round() as u64)
    }
}

/// Token counts the way the web shows them: 950, 12.3K, 1.2M.
fn format_tokens(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1_000_000.)
    } else if tokens >= 1_000 {
        format!("{:.1}K", tokens as f64 / 1_000.)
    } else {
        tokens.to_string()
    }
}

/// Provider cost; an unreported or invalid figure is "—", never $0.
fn cost(value: Option<f64>) -> String {
    match value.filter(|value| value.is_finite() && *value >= 0.) {
        Some(0.) => "$0.00".into(),
        Some(value) if value < 0.01 => format!("${value:.4}"),
        Some(value) => format!("${value:.2}"),
        None => "—".into(),
    }
}

/// The last reply in plain words for the strip, such as "1.54 s to first token · 170 tok/s ·
/// 95% cached". A figure the provider left out, or reported inconsistently, is left out.
pub fn last_reply_label(metrics: &RequestMetrics) -> String {
    let ttft = metrics
        .ttft_ms
        .filter(|ms| *ms <= metrics.elapsed_ms)
        .map(|ms| ms as f64 / 1000.);
    let timing_consistent = metrics.generation_ms.is_some_and(|generation| {
        generation > 0
            && generation <= metrics.elapsed_ms
            && metrics.ttft_ms.is_none_or(|first| {
                first
                    .checked_add(generation)
                    .is_some_and(|sum| sum <= metrics.elapsed_ms)
            })
    });
    let rate = timing_consistent
        .then(|| metrics.tokens_per_second())
        .flatten();
    let cached = metrics
        .cache_read_tokens
        .zip(metrics.input_tokens)
        .filter(|(cached, input)| *input > 0 && cached <= input)
        .map(|(cached, input)| cached as f64 / input as f64 * 100.);
    [
        ttft.map(|seconds| format!("{seconds:.2} s to first token")),
        rate.map(|rate| format!("{rate:.0} tok/s")),
        cached.map(|share| format!("{share:.0}% cached")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

/// The arc's colour: green, orange from 80 %, red from 95 %.
fn level(percent: f64, theme: Theme) -> Hsla {
    if percent >= 95. {
        theme.danger
    } else if percent >= 80. {
        theme.warning
    } else {
        theme.success
    }
}

/// A row of the tooltip: the name muted at the left, the figure at the right.
fn row(label: &str, value: String, strong: bool, theme: Theme) -> Div {
    let weight = if strong {
        FontWeight::SEMIBOLD
    } else {
        FontWeight::NORMAL
    };
    div()
        .flex()
        .justify_between()
        .gap(px(16.))
        .child(
            div()
                .font_weight(weight)
                .text_color(if strong { theme.text } else { theme.muted })
                .child(label.to_owned()),
        )
        .child(
            div()
                .font_weight(weight)
                .text_color(if strong { theme.text } else { theme.secondary })
                .child(value),
        )
}

/// A group of rows under a hairline.
fn rows(theme: Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .mt(px(10.))
        .pt(px(10.))
        .border_t_1()
        .border_color(theme.line)
}

impl Composer {
    pub(super) fn context_control(
        &self,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let usage = self.state.context_usage.as_ref()?;
        let (used, capacity, percent) = counts(usage);
        let percent = percent?;
        let share = format_percent(percent);
        let open = self.menu == Some(Menu::Usage);
        let ring = div()
            .relative()
            .flex_none()
            .size(px(20.))
            .child(
                gpui::svg()
                    .absolute()
                    .size_full()
                    .path("context/track.svg")
                    .text_color(theme.muted.opacity(0.45)),
            )
            .child(
                gpui::svg()
                    .absolute()
                    .size_full()
                    .path(SharedString::from(format!(
                        "context/{}.svg",
                        percent.round() as u8
                    )))
                    .text_color(level(percent, theme)),
            );
        let button = div()
            .id("context-usage")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(px(24.))
            .ml(px(6.))
            .mr(px(2.))
            .pl(px(2.))
            .pr(px(6.))
            .rounded_full()
            .text_color(theme.secondary)
            .when(open, |button| button.bg(theme.hover))
            .hover(|style| style.bg(theme.hover))
            .child(ring)
            .child(
                div()
                    .font_family(theme.mono)
                    .text_size(px(TEXT_CAPTION))
                    .line_height(px(TEXT_CAPTION))
                    .child(format!("{share}%")),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle(Menu::Usage, cx)));
        let panel = open.then(|| {
            let costs = [
                usage.input_cost,
                usage.cache_read_cost,
                usage.cache_write_cost,
                usage.output_cost,
            ];
            let total = costs.into_iter().try_fold(0., |total, next| {
                let next = next.filter(|value| value.is_finite() && *value >= 0.)?;
                let total: f64 = total + next;
                total.is_finite().then_some(total)
            });
            let mut cost_rows = rows(theme).child(row("Cost", cost(total), true, theme));
            for (label, value) in ["Input", "Cache read", "Cache write", "Output"]
                .into_iter()
                .zip(costs)
            {
                cost_rows = cost_rows.child(row(label, cost(value), false, theme));
            }
            div()
                .w(px(292.))
                .p(px(12.))
                .rounded(px(MENU_RADIUS))
                .border_1()
                .border_color(theme.line_strong)
                .bg(theme.panel)
                .shadow(shadow(theme))
                .flex()
                .flex_col()
                .text_size(px(TEXT_CAPTION))
                .line_height(px(16.))
                .text_color(theme.secondary)
                .occlude()
                .child(
                    div()
                        .text_size(px(TEXT_SMALL))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .child(format!("{share}% context")),
                )
                .child(
                    div()
                        .mt(px(8.))
                        .h(px(4.))
                        .rounded_full()
                        .overflow_hidden()
                        .bg(theme.selected)
                        .child(
                            div()
                                .h_full()
                                .w(gpui::relative(percent as f32 / 100.))
                                .bg(theme.accent),
                        ),
                )
                .child(rows(theme).child(row(
                    "Context",
                    format!(
                        "{} / {}",
                        used.map_or_else(|| "—".into(), format_tokens),
                        capacity.map_or_else(|| "—".into(), format_tokens)
                    ),
                    false,
                    theme,
                )))
                .child(cost_rows)
                .child(
                    div()
                        .mt(px(10.))
                        .pt(px(8.))
                        .border_t_1()
                        .border_color(theme.line)
                        .single_line()
                        .text_size(px(10.))
                        .line_height(px(14.))
                        .text_color(theme.muted)
                        .child(format!("{}/{}", usage.provider_id, usage.model_id)),
                )
                .into_any_element()
        });
        Some(dropdown::floating(
            button,
            panel,
            Placement::Above { end: true },
            px(10.),
            cx.listener(|this, _: &MouseDownEvent, window, cx| this.close_menu(window, cx)),
        ))
    }
}

/// The web's `--shadow`: a hairline ring and a soft drop, lighter on the light theme.
fn shadow(theme: Theme) -> Vec<BoxShadow> {
    let dark = theme.bg.l < 0.5;
    let (ring, drop) = if dark { (0.4, 0.45) } else { (0.06, 0.1) };
    vec![
        BoxShadow {
            color: hsla(0., 0., 0., ring),
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(1.),
        },
        BoxShadow {
            color: hsla(0., 0., 0., drop),
            offset: point(px(0.), px(12.)),
            blur_radius: px(32.),
            spread_radius: px(0.),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unreported_and_invalid_costs_are_not_zero() {
        assert_eq!(cost(None), "—");
        assert_eq!(cost(Some(f64::NAN)), "—");
        assert_eq!(cost(Some(-1.)), "—");
        assert_eq!(cost(Some(0.)), "$0.00");
        assert_eq!(cost(Some(0.0042)), "$0.0042");
        assert_eq!(cost(Some(1.5)), "$1.50");
    }
    #[test]
    fn context_count_overflow_and_zero_capacity_stay_unknown() {
        let mut usage = ChatContextUsage {
            chat_id: 1,
            provider_id: "p".into(),
            model_id: "m".into(),
            input_tokens: 30,
            output_tokens: 20,
            context_window: Some(100),
            input_cost: None,
            cache_read_cost: None,
            cache_write_cost: None,
            output_cost: None,
        };
        assert_eq!(counts(&usage), (Some(50), Some(100), Some(50.)));
        usage.context_window = Some(0);
        assert_eq!(counts(&usage), (Some(50), None, None));
        usage.input_tokens = u64::MAX;
        assert_eq!(counts(&usage), (None, None, None));
    }
    #[test]
    fn context_share_rounds_like_the_mock() {
        assert_eq!(format_percent(0.4), "<1");
        assert_eq!(format_percent(0.), "0");
        assert_eq!(format_percent(42.5), "43");
        assert_eq!(format_percent(100.), "100");
        assert_eq!(format_tokens(950), "950");
        assert_eq!(format_tokens(12_345), "12.3K");
        assert_eq!(format_tokens(1_250_000), "1.2M");
    }
    #[test]
    fn the_last_reply_reads_in_plain_words_and_skips_unknown_figures() {
        let metrics = RequestMetrics {
            ttft_ms: Some(1540),
            elapsed_ms: 2000,
            generation_ms: Some(400),
            input_tokens: Some(200),
            output_tokens: Some(68),
            cache_read_tokens: Some(190),
            ..Default::default()
        };
        assert_eq!(
            last_reply_label(&metrics),
            "1.54 s to first token · 170 tok/s · 95% cached"
        );
        assert_eq!(last_reply_label(&RequestMetrics::default()), "");
        let cached_only = RequestMetrics {
            input_tokens: Some(100),
            cache_read_tokens: Some(40),
            ..Default::default()
        };
        assert_eq!(last_reply_label(&cached_only), "40% cached");
        // Timings that don't add up stay unknown instead of showing a wrong rate.
        let inconsistent = RequestMetrics {
            ttft_ms: Some(3000),
            elapsed_ms: 2000,
            generation_ms: Some(1500),
            output_tokens: Some(10),
            ..Default::default()
        };
        assert_eq!(last_reply_label(&inconsistent), "");
    }
    #[test]
    fn the_arc_turns_orange_then_red_as_the_window_fills() {
        let theme = Theme::dark();
        assert_eq!(level(10., theme), theme.success);
        assert_eq!(level(80., theme), theme.warning);
        assert_eq!(level(95., theme), theme.danger);
    }
}

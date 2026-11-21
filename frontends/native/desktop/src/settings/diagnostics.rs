//! Diagnostics: a redacted report of this computer's runtime, read when the person asks for it.
//! The report can be copied as JSON. Provider checks, logs and file export are not in this app yet.

use super::layout::{note, outline_button, run, section};
use crate::session::Session;
use crate::theme::{px, Theme};
use gpui::{div, prelude::*, ClickEvent, Context, Div, Render, Window};
use kanto_contracts::data_maintenance::DiagnosticsView;

/// The diagnostics page. Nothing is read until the person asks for a report.
pub struct DiagnosticsPage {
    session: Session,
    report: Option<DiagnosticsView>,
    busy: bool,
    error: Option<String>,
    notice: Option<String>,
    details: bool,
}

impl DiagnosticsPage {
    pub fn new(session: Session, _cx: &mut Context<Self>) -> Self {
        Self {
            session,
            report: None,
            busy: false,
            error: None,
            notice: None,
            details: false,
        }
    }

    /// Keep the last check until the person explicitly runs another one.
    pub fn on_open(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }

    /// Reads a fresh report.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        self.notice = None;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                connection
                    .diagnostics_bundle()
                    .await
                    .map_err(|_| "Couldn't load diagnostics.".to_owned())
            },
            |page, result, cx| {
                page.busy = false;
                match result {
                    Ok(report) => page.report = Some(report),
                    Err(error) => page.error = Some(error),
                }
                cx.notify();
            },
        );
    }

    /// Copies the report as pretty JSON. The daemon has already redacted it.
    fn copy(&mut self, cx: &mut Context<Self>) {
        let Some(report) = &self.report else {
            return;
        };
        match serde_json::to_string_pretty(report) {
            Ok(text) => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                self.notice = Some("Copied".to_owned());
            }
            Err(_) => self.error = Some("Couldn't create the diagnostics report.".to_owned()),
        }
        cx.notify();
    }

    fn report_view(&self, report: &DiagnosticsView, cx: &mut Context<Self>, theme: Theme) -> Div {
        let mut checks = div().flex().flex_col().gap(px(10.));
        for check in &report.checks {
            checks = checks.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .text_color(theme.text)
                            .child(format!("{} · {}", check.name, check.state)),
                    )
                    .child(note(check.explanation.clone(), theme)),
            );
        }
        let mut events = div().flex().flex_col().gap(px(6.));
        if report.events.is_empty() {
            events = events.child(note("No events yet.", theme));
        }
        for event in &report.events {
            events = events.child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(12.))
                    .child(div().w(px(140.)).child(note(event.at.to_string(), theme)))
                    .child(
                        div()
                            .w(px(200.))
                            .child(note(event.operation.clone(), theme)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(note(event.outcome.clone(), theme)),
                    ),
            );
        }
        let mut exclusions = div().flex().flex_col().gap(px(4.));
        for item in &report.exclusions {
            exclusions = exclusions.child(note(format!("• {item}"), theme));
        }
        let copy = cx.listener(|this, _: &ClickEvent, _, cx| this.copy(cx));
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(note(
                format!(
                    "Version {} · checked {}",
                    report.runtime_version, report.observed_at
                ),
                theme,
            ))
            .child(checks)
            .child(section(
                "Safe maintenance events",
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(note(
                        "Your last 100 events. Messages, request bodies and URLs are left out.",
                        theme,
                    ))
                    .child(events),
            ))
            .child(exclusions)
            .child(note(report.protected_backup_support.clone(), theme))
            .child(
                div().flex().flex_row().child(
                    outline_button("diagnostics-copy", "Copy redacted diagnostic JSON", theme)
                        .on_click(copy),
                ),
            );
        if let Some(notice) = &self.notice {
            body = body.child(note(notice.clone(), theme));
        }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn opening_diagnostics_waits_for_run_check(cx: &mut gpui::TestAppContext) {
        let page =
            cx.add_window(|_, cx| DiagnosticsPage::new(crate::settings::tests::session(), cx));
        page.update(cx, |page, window, cx| {
            page.on_open(cx);
            assert!(!page.busy);
            assert!(page.report.is_none());
            let _ = page.render(window, cx);
        })
        .unwrap();
    }
}

impl Render for DiagnosticsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        let refresh = cx.listener(|this, _: &ClickEvent, _, cx| this.refresh(cx));
        let details = cx.listener(|this, _: &ClickEvent, _, cx| {
            this.details = !this.details;
            cx.notify();
        });
        let mut page = div().flex().flex_col().gap(px(8.)).child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(note("Diagnostics", theme))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(8.))
                        .child(
                            outline_button("diagnostics-details", "Details", theme)
                                .on_click(details),
                        )
                        .child(
                            outline_button(
                                "diagnostics-refresh",
                                if self.busy {
                                    "Checking…"
                                } else {
                                    "Run check"
                                },
                                theme,
                            )
                            .on_click(refresh),
                        ),
                ),
        );
        if self.busy {
            page = page.child(note("Loading…", theme));
        }
        if let Some(error) = &self.error {
            page = page.child(note(error.clone(), theme));
        }
        if let Some(report) = &self.report {
            let mut checks = div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .p(px(13.))
                .rounded(px(12.))
                .border_1()
                .border_color(theme.line)
                .bg(theme.panel);
            for check in &report.checks {
                checks = checks.child(note(format!("{} · {}", check.name, check.state), theme));
            }
            page = page.child(checks);
            if self.details {
                page = page.child(self.report_view(report, cx, theme));
            }
        } else if !self.busy {
            page = page.child(
                div()
                    .h(px(76.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(theme.line)
                    .bg(theme.panel)
                    .child(note("Run a check to see the server's health", theme)),
            );
        }
        page
    }
}

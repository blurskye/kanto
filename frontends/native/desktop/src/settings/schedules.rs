//! Schedules: prompts the daemon runs on a timetable. The page lists them, pauses and resumes one, runs one
//! now, and retires one after a second click. The workspace also uses the compact list and editor.

mod editor;

use super::layout::{change_failure, note, outline_button, run};
use crate::icons;
use crate::session::Session;
use crate::theme::{px, Theme};
use gpui::{
    div, prelude::*, ClickEvent, Context, Div, Entity, EventEmitter, Render, Subscription, Window,
};
use kanto_client::connection::ClientError;
use kanto_client::schedules::SchedulesConnection;
use kanto_contracts::schedules::{PauseSchedule, RunScheduleNow, ScheduleMutation, ScheduleView};
use std::future::Future;

/// Whether a schedule runs, is paused, or has been removed. The web app uses the same words.
fn state_label(schedule: &ScheduleView) -> &'static str {
    if schedule.retired {
        "Removed"
    } else if schedule.definition.paused {
        "Paused"
    } else {
        "Scheduled"
    }
}

/// The schedules settings page.
pub enum ScheduleEvent {
    Sidebar,
    OpenChat(i64),
}

impl EventEmitter<ScheduleEvent> for SchedulesPage {}

pub struct SchedulesPage {
    session: Session,
    standalone: bool,
    editor: Option<(Entity<editor::ScheduleEditor>, Subscription)>,
    projects: Vec<kanto_contracts::projects::ProjectDirectory>,
    schedules: Vec<ScheduleView>,
    /// A retirement waits for a second click on the same schedule.
    confirming: Option<String>,
    /// A Run now waits for the person to confirm it on this schedule.
    run_confirming: Option<String>,
    /// The run request of a Run now the daemon has not confirmed. A retry sends this same request,
    /// so it cannot start a second run.
    manual: Option<RunScheduleNow>,
    /// What the last Run now said, in the web app's words.
    notice: Option<String>,
    /// A run request is in flight.
    busy: bool,
    loaded: bool,
    failed: bool,
    message: Option<String>,
}

impl SchedulesPage {
    /// Reads the page's daemon data again. The settings window calls this each time the page opens.
    pub fn on_open(&mut self, cx: &mut Context<Self>) {
        self.reload(cx);
    }

    pub fn new(session: Session, _cx: &mut Context<Self>) -> Self {
        Self {
            session,
            standalone: false,
            editor: None,
            projects: Vec::new(),
            schedules: Vec::new(),
            confirming: None,
            run_confirming: None,
            manual: None,
            notice: None,
            busy: false,
            loaded: false,
            failed: false,
            message: None,
        }
    }

    /// The runtime these schedules belong to.
    pub fn runtime_id(&self) -> &str {
        &self.session.runtime_id
    }

    pub fn standalone(session: Session, cx: &mut Context<Self>) -> Self {
        let mut page = Self::new(session, cx);
        page.standalone = true;
        page.reload(cx);
        let connection = page.session.connection.clone();
        run(
            cx,
            async move {
                use kanto_client::projects::ProjectConnection;
                connection.projects().await.map_err(|e| e.to_string())
            },
            |page, result, cx| {
                if let Ok(projects) = result {
                    page.projects = projects;
                }
                cx.notify();
            },
        );
        page
    }

    fn edit(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        let view = index.and_then(|i| self.schedules.get(i).cloned());
        let schedule_id = view.as_ref().map(|view| view.id.clone());
        let session = self.session.clone();
        let editor = cx.new(|cx| editor::ScheduleEditor::new(session, view, cx));
        let subscription = cx.subscribe(
            &editor,
            move |this: &mut Self, _, event: &editor::EditorEvent, cx| {
                match event {
                    editor::EditorEvent::Close => {
                        this.editor = None;
                        this.reload(cx);
                    }
                    editor::EditorEvent::OpenChat(chat_id) => {
                        cx.emit(ScheduleEvent::OpenChat(*chat_id));
                    }
                    editor::EditorEvent::Run => {
                        if let Some(index) = this
                            .schedules
                            .iter()
                            .position(|view| Some(&view.id) == schedule_id.as_ref())
                        {
                            this.run_now(index, cx);
                        }
                    }
                }
                cx.notify();
            },
        );
        self.editor = Some((editor, subscription));
        cx.notify();
    }

    /// Reads every schedule, page by page.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                let mut schedules = Vec::new();
                let mut after = None;
                loop {
                    let page = connection
                        .list_schedules(after.clone())
                        .await
                        .map_err(|error| error.to_string())?;
                    schedules.extend(page.schedules);
                    match page.next_after {
                        Some(next) if after.as_ref() != Some(&next) => after = Some(next),
                        _ => break,
                    }
                }
                Ok::<Vec<ScheduleView>, String>(schedules)
            },
            |page, result, cx| {
                match result {
                    Ok(schedules) => {
                        page.schedules = schedules;
                        page.loaded = true;
                        page.failed = false;
                    }
                    Err(_) => page.failed = true,
                }
                cx.notify();
            },
        );
    }

    /// Runs one change, then reloads. A failure keeps the list and says what failed.
    fn perform<F>(&mut self, cx: &mut Context<Self>, action: &'static str, work: F)
    where
        F: Future<Output = Result<(), ClientError>> + Send + 'static,
    {
        self.message = None;
        self.notice = None;
        self.confirming = None;
        self.run_confirming = None;
        run(
            cx,
            async move { work.await.map_err(change_failure) },
            move |page, result, cx| {
                match result {
                    Ok(()) => page.reload(cx),
                    Err(error) => page.message = Some(format!("Couldn't {action}: {error}")),
                }
                cx.notify();
            },
        );
    }

    /// The mutation target of one schedule, at the revision the page shows.
    fn target(&self, index: usize) -> Option<ScheduleMutation> {
        self.schedules.get(index).map(|schedule| ScheduleMutation {
            id: schedule.id.clone(),
            expected_revision: schedule.revision,
        })
    }

    fn set_paused(&mut self, index: usize, paused: bool, cx: &mut Context<Self>) {
        let Some(target) = self.target(index) else {
            return;
        };
        let connection = self.session.connection.clone();
        self.perform(cx, "change the schedule", async move {
            connection
                .pause_schedule(PauseSchedule { target, paused })
                .await
                .map(|_| ())
        });
    }

    /// The first click on Run now asks for confirmation, with the web app's wording.
    fn ask_run_now(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(schedule) = self.schedules.get(index) else {
            return;
        };
        self.run_confirming = Some(schedule.id.clone());
        self.message = None;
        self.notice = None;
        cx.notify();
    }

    fn cancel_run_now(&mut self, cx: &mut Context<Self>) {
        self.run_confirming = None;
        cx.notify();
    }

    /// Starts a run now. The daemon's operation ID is asked for once and kept with the request, so
    /// a retry after an unclear failure sends the same request and cannot start a second run.
    fn run_now(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(schedule) = self.schedules.get(index) else {
            return;
        };
        let retained = self.manual.clone().filter(|request| {
            request.target.id == schedule.id
                && request.target.expected_revision == schedule.revision
        });
        let target = ScheduleMutation {
            id: schedule.id.clone(),
            expected_revision: schedule.revision,
        };
        self.message = None;
        self.notice = None;
        if let Some(request) = retained {
            self.send_run(request, cx);
            return;
        }
        self.busy = true;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                let operation_id = connection
                    .schedule_operation_id()
                    .await
                    .map_err(change_failure)?;
                Ok::<_, String>(RunScheduleNow {
                    target,
                    operation_id,
                })
            },
            |page, result, cx| match result {
                Ok(request) => {
                    page.manual = Some(request.clone());
                    page.send_run(request, cx);
                }
                Err(error) => {
                    page.busy = false;
                    page.message = Some(format!("Couldn't run the schedule: {error}"));
                    if let Some((editor, _)) = &page.editor {
                        editor.update(cx, |editor, cx| {
                            editor.run_finished(page.message.clone(), false, cx)
                        });
                    }
                    cx.notify();
                }
            },
        );
    }

    /// Sends a run request. A failure keeps it, so trying again sends it unchanged.
    fn send_run(&mut self, request: RunScheduleNow, cx: &mut Context<Self>) {
        self.busy = true;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                connection
                    .run_schedule_now(request)
                    .await
                    .map(|occurrence| occurrence.state)
                    .map_err(change_failure)
            },
            |page, result, cx| {
                page.busy = false;
                match result {
                    Ok(state) => {
                        page.manual = None;
                        page.notice = Some(format!("Run queued ({state:?})."));
                        page.reload(cx);
                    }
                    Err(error) => {
                        page.message = Some(format!(
                            "Couldn't confirm Run now: {error}. Trying again won't start a second run."
                        ));
                    }
                }
                if let Some((editor, _)) = &page.editor {
                    let message = page.message.clone().or_else(|| page.notice.clone());
                    editor.update(cx, |editor, cx| {
                        editor.run_finished(message, page.manual.is_some(), cx)
                    });
                }
                cx.notify();
            },
        );
    }

    /// The first click asks for confirmation; the second retires the schedule.
    fn retire(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(target) = self.target(index) else {
            return;
        };
        if self.confirming.as_deref() != Some(target.id.as_str()) {
            self.confirming = Some(target.id);
            cx.notify();
            return;
        }
        let connection = self.session.connection.clone();
        self.perform(cx, "retire the schedule", async move {
            connection.retire_schedule(target).await.map(|_| ())
        });
    }
}

impl Render for SchedulesPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        if self.standalone {
            return self.scheduled_view(theme, cx).into_any_element();
        }
        let page = div().flex().flex_col();
        if self.failed {
            let retry = cx.listener(|this, _: &ClickEvent, _, cx| this.reload(cx));
            return page
                .child(note("Couldn't load the schedules.", theme))
                .child(outline_button("schedules-retry", "Try again", theme).on_click(retry))
                .into_any_element();
        }
        if !self.loaded {
            return page.child(note("Loading…", theme)).into_any_element();
        }
        let mut page = page
            .child(
                div().flex().justify_end().child(
                    super::layout::primary_button(
                        "settings-new-schedule",
                        "＋ New schedule",
                        theme,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.edit(None, cx))),
                ),
            )
            .when_some(self.editor.as_ref(), |page, (editor, _)| {
                page.child(editor.clone())
            });
        if let Some(message) = &self.message {
            page = page.child(note(message.clone(), theme));
        }
        if let Some(notice) = &self.notice {
            page = page.child(note(notice.clone(), theme));
        }
        let mut list = div().flex().flex_col();
        if self.schedules.is_empty() {
            list = list.child(
                super::layout::card(theme).child(super::layout::empty("Nothing scheduled", theme)),
            );
        }
        for (index, schedule) in self.schedules.iter().enumerate() {
            list = list.child(self.schedule_row(index, schedule, cx, theme));
        }
        page.child(list.mt(px(35.))).into_any_element()
    }
}

/// UTC display without a platform locale dependency.
pub(super) fn format_time(at: i64) -> String {
    let days = at.div_euclid(86_400);
    let seconds = at.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    let year = year + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02} UTC",
        seconds / 3600,
        seconds / 60 % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_dates_are_readable_utc_not_unix_seconds() {
        assert_eq!(format_time(0), "1970-01-01 00:00 UTC");
        assert_eq!(format_time(-1), "1969-12-31 23:59 UTC");
        assert_eq!(format_time(951_827_696), "2000-02-29 12:34 UTC");
    }

    #[test]
    fn daily_schedule_label_keeps_its_saved_timezone() {
        use kanto_contracts::schedules::{AmbiguousTime, GapTime, ScheduleTiming};
        let timing = ScheduleTiming::Daily {
            timezone: "Europe/Berlin".into(),
            hour: 9,
            minute: 5,
            ambiguous: AmbiguousTime::Later,
            gap: GapTime::Skip,
        };
        assert_eq!(timing_label(&timing), "Every day 09:05 Europe/Berlin");
    }
}

fn timing_label(timing: &kanto_contracts::schedules::ScheduleTiming) -> String {
    use kanto_contracts::schedules::ScheduleTiming;
    match timing {
        ScheduleTiming::Daily {
            timezone,
            hour,
            minute,
            ..
        } => format!("Every day {hour:02}:{minute:02} {timezone}"),
        ScheduleTiming::Once { at, .. } => format_time(*at),
        ScheduleTiming::AfterProjectWork { .. } => "After project work".into(),
    }
}

impl SchedulesPage {
    fn scheduled_view(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let mut list = div()
            .rounded(px(12.))
            .border_1()
            .border_color(theme.line)
            .bg(theme.content)
            .overflow_hidden();
        let mut visible: Vec<_> = self
            .schedules
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.retired && s.definition.workflow.is_none())
            .collect();
        visible.sort_by_key(|(_, s)| (s.definition.paused, s.next_at.unwrap_or(i64::MAX)));
        let empty = visible.is_empty();
        for (position, (index, schedule)) in visible.into_iter().enumerate() {
            let paused = schedule.definition.paused;
            let mut meta = timing_label(&schedule.definition.timing);
            if let Some(project) = self
                .projects
                .iter()
                .find(|p| Some(&p.id) == schedule.definition.project_directory_id.as_ref())
            {
                meta.push_str(&format!(" · {}", project.label));
            }
            let mut end = div().flex().items_center().gap(px(10.));
            if !paused {
                if let Some(at) = schedule.next_at {
                    end = end.child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme.secondary)
                            .child(format!("Next {}", format_time(at))),
                    );
                }
            }
            end = end.child(
                div()
                    .id(("scheduled-toggle", index))
                    .w(px(34.))
                    .h(px(20.))
                    .rounded(px(10.))
                    .bg(if paused { theme.muted } else { theme.text })
                    .flex()
                    .items_center()
                    .when(!paused, |d| d.justify_end())
                    .px(px(3.))
                    .cursor_pointer()
                    .child(div().size(px(13.)).rounded(px(7.)).bg(theme.bg))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_paused(index, !paused, cx)
                    })),
            );
            list = list.child(
                div()
                    .px(px(12.))
                    .py(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .when(position > 0, |d| d.border_t_1().border_color(theme.line))
                    .child(
                        div()
                            .id(("scheduled-open", index))
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .cursor_pointer()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(if paused { theme.muted } else { theme.text })
                                    .child(schedule.definition.name.clone()),
                            )
                            .child(div().text_size(px(11.)).text_color(theme.muted).child(meta))
                            .child(
                                div()
                                    .mt(px(2.))
                                    .text_size(px(11.))
                                    .text_color(theme.muted)
                                    .child("New chat each run"),
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.edit(Some(index), cx)
                            })),
                    )
                    .child(end),
            );
        }
        let mut scroll = div()
            .id("scheduled-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center();
        let mut inner = div()
            .w_full()
            .max_w(px(860.))
            .px(px(24.))
            .pt(px(18.))
            .pb(px(40.));
        if let Some(message) = &self.message {
            inner = inner.child(note(message.clone(), theme));
        }
        if self.failed {
            inner = inner.child(note("Couldn't load schedules.", theme)).child(
                outline_button("scheduled-retry", "Try again", theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.reload(cx))),
            );
        } else if !self.loaded {
            inner = inner.child(note("Loading…", theme));
        } else if empty {
            inner = inner.child(
                div()
                    .w_full()
                    .py(px(40.))
                    .text_center()
                    .text_color(theme.muted)
                    .child("Nothing scheduled"),
            );
        } else {
            inner = inner.child(list);
        }
        // This is a block child in the web; GPUI needs an explicit width for
        // text-align:center to centre the empty label across the pane.
        inner = inner.text_size(px(13.)).line_height(px(19.5));
        scroll = scroll.child(inner);
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(47.))
                    .flex_none()
                    .px(px(14.))
                    .pr(px(22.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .border_b_1()
                    .border_color(theme.line)
                    .child(
                        div()
                            .id("scheduled-sidebar")
                            .size(px(29.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icons::icon(icons::PANEL, px(14.4), theme.secondary))
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                cx.emit(ScheduleEvent::Sidebar)
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(13.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Scheduled"),
                    )
                    .child(
                        div()
                            .id("scheduled-new")
                            .h(px(29.))
                            .px(px(11.))
                            .rounded(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(11.7))
                            .child(icons::icon(icons::PLUS, px(13.), theme.bg))
                            .child("New schedule")
                            .bg(theme.text)
                            .text_color(theme.bg)
                            .cursor_pointer()
                            .hover(|style| style.opacity(0.85))
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.edit(None, cx)),
                            ),
                    ),
            )
            .child(scroll)
            .when_some(self.editor.as_ref(), |d, (editor, _)| {
                d.child(editor.clone())
            })
    }

    fn schedule_row(
        &self,
        index: usize,
        schedule: &ScheduleView,
        cx: &mut Context<Self>,
        theme: Theme,
    ) -> Div {
        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .py(px(12.))
            .border_b_1()
            .border_color(theme.line)
            .child(
                div()
                    .text_size(px(14.))
                    .text_color(theme.text)
                    .child(schedule.definition.name.clone()),
            )
            .child(note(state_label(schedule), theme));
        let next = match schedule.next_at {
            Some(at) => format!("Next: UTC Unix seconds {at}"),
            None => "No future occurrence calculated.".to_owned(),
        };
        card = card.child(note(next, theme));
        if let Some(last) = &schedule.last {
            let text = format!(
                "Last: {} · {:?} · {:?}",
                last.due_at, last.state, last.execution_status
            );
            card = card.child(note(text, theme));
        }
        if let Some(reason) = &schedule.support_reason {
            card = card.child(note(reason.clone(), theme));
        }
        if !schedule.retired {
            let paused = schedule.definition.paused;
            let pause_label = if paused { "Resume" } else { "Pause" };
            let pause =
                cx.listener(move |this, _: &ClickEvent, _, cx| this.set_paused(index, !paused, cx));
            let retained = self
                .manual
                .as_ref()
                .is_some_and(|request| request.target.id == schedule.id);
            let run_label = if retained {
                "Check Run now status"
            } else {
                "Run now"
            };
            if self.run_confirming.as_deref() == Some(schedule.id.as_str()) {
                // The web app asks in a dialog with this wording; the row shows the same text.
                let description = format!(
                    "Run {} on the selected machine with {} access, up to {} model attempts, {} tool actions and {} seconds?",
                    schedule.definition.name,
                    schedule.definition.access_scope.as_str(),
                    schedule.definition.limits.model_attempts,
                    schedule.definition.limits.tool_calls,
                    schedule.definition.limits.elapsed_seconds,
                );
                let cancel = cx.listener(|this, _: &ClickEvent, _, cx| this.cancel_run_now(cx));
                let confirm = cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.run_confirming = None;
                    this.run_now(index, cx);
                });
                card = card
                    .child(
                        div()
                            .text_size(px(14.))
                            .text_color(theme.text)
                            .child("Run this saved schedule now?"),
                    )
                    .child(note(description, theme))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(6.))
                            .child(
                                outline_button(("schedule-run-cancel", index), "Cancel", theme)
                                    .on_click(cancel),
                            )
                            .child(
                                outline_button(("schedule-run-confirm", index), "Run now", theme)
                                    .text_color(theme.danger)
                                    .on_click(confirm),
                            ),
                    );
            } else {
                let ask_run =
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.ask_run_now(index, cx));
                let confirming = self.confirming.as_deref() == Some(schedule.id.as_str());
                let retire_label = if confirming {
                    "Confirm retire"
                } else {
                    "Retire"
                };
                let retire = cx.listener(move |this, _: &ClickEvent, _, cx| this.retire(index, cx));
                card = card.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(6.))
                        .child(
                            outline_button(("schedule-pause", index), pause_label, theme)
                                .on_click(pause),
                        )
                        .child(
                            outline_button(("schedule-run", index), run_label, theme)
                                .on_click(ask_run),
                        )
                        .child(
                            outline_button(("schedule-retire", index), retire_label, theme)
                                .on_click(retire),
                        ),
                );
            }
        }
        card
    }
}

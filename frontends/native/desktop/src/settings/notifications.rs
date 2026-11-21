//! Notifications on this device: the kinds that notify and quiet hours.
//! Saved choices stay separate from whether this device can deliver them.
use super::{
    general::with_feedback,
    layout::{card, group, outline_button, page, row, row_text, select, switch, CONTROL_NARROW},
    prefs, Menu, Settings,
};
use crate::theme::Theme;
use gpui::{prelude::*, ClickEvent, Context, Div, SharedString};
use kanto_contracts::device_preferences::{NotificationPreferences, QuietHours};

const ALLOW: &str = "allow-notifications";
const ALLOW_ERROR: &str = "Couldn't turn on notifications. Try again.";
const SOUND: &str = "sound-notifications";

impl Settings {
    pub(super) fn read_notification_capabilities(
        &mut self,
        requested: bool,
        cx: &mut Context<Self>,
    ) {
        if self.notification_request_pending {
            return;
        }
        self.notification_request_pending = true;
        let opened = self.page_opened;
        let request = crate::net::spawn(cx, crate::live::notifications::capabilities());
        cx.spawn(async move |this, cx| {
            let capability = request.await;
            let _ = this.update(cx, |settings, cx| {
                settings.notification_request_pending = false;
                if settings.page_opened != opened {
                    if settings.page == super::Page::Notifications {
                        settings.read_notification_capabilities(false, cx);
                    }
                    return;
                }
                if requested {
                    if let Some(sound) = capability {
                        settings.notification_sound = Some(sound);
                        let mut next = prefs::current();
                        next.notifications_allowed = true;
                        settings.save_preference(ALLOW, ALLOW_ERROR, next, cx);
                    } else {
                        settings.preference_feedback.record(ALLOW, Err(ALLOW_ERROR));
                    }
                } else {
                    settings.notification_sound = capability;
                }
                cx.notify();
            });
        })
        .detach();
    }
}

const SAVE_ERROR: &str = "Couldn't save the notifications. Try again.";

pub fn render(settings: &Settings, theme: Theme, cx: &mut Context<Settings>) -> impl IntoElement {
    let saved = prefs::current();
    let current = saved.notifications;
    let sound_row = saved.notifications_allowed
        && current.completion
        && settings.notification_sound == Some(true);
    let allow_row = !saved.notifications_allowed && settings.notification_sound.is_some();
    let mut kinds = card(theme);
    for (index, label, enabled) in [
        (0, "Run finished", current.completion),
        (1, "A bot needs your OK", current.bot_ask),
        (2, "Agent has a question", current.question),
        (3, "Run failed", current.failure),
        (4, "Quota low", current.quota),
        (5, "Scheduled results", current.schedule),
        (6, "Expiring reset benefits", current.reset_expiry),
    ] {
        kinds = kinds.child(notification_row(
            index,
            label,
            enabled,
            &settings.preference_feedback,
            sound_row,
            theme,
            cx,
        ));
    }
    if sound_row {
        kinds = kinds.child(with_feedback(
            true,
            row(theme, true)
                .child(row_text("Sound when a chat ends", "", theme))
                .child(switch(SOUND, current.sound, theme).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        let mut next = prefs::current();
                        next.notifications.sound = !next.notifications.sound;
                        this.save_preference(SOUND, SAVE_ERROR, next, cx);
                    },
                ))),
            &settings.preference_feedback,
            SOUND,
            theme,
        ));
    }
    let mut quiet = card(theme).child(with_feedback(
        current.quiet_hours.is_none(),
        row(theme, current.quiet_hours.is_none())
            .child(row_text("Mute on a schedule", "", theme))
            .child(
                switch("quiet-hours", current.quiet_hours.is_some(), theme).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        let mut next = prefs::current();
                        next.notifications.quiet_hours = if next.notifications.quiet_hours.is_some()
                        {
                            None
                        } else {
                            Some(QuietHours {
                                start_minute: 1320,
                                end_minute: 420,
                            })
                        };
                        this.save_preference("quiet-hours", SAVE_ERROR, next, cx);
                    },
                )),
            ),
        &settings.preference_feedback,
        "quiet-hours",
        theme,
    ));
    if let Some(hours) = current.quiet_hours {
        quiet = quiet
            .child(time_row(true, hours.start_minute, settings, theme, cx))
            .child(time_row(false, hours.end_minute, settings, theme, cx));
    }
    page()
        .when(allow_row, |page| {
            page.child(
                card(theme).child(with_feedback(
                    true,
                    row(theme, true)
                        .child(row_text("Allow notifications", "", theme))
                        .child(outline_button(ALLOW, "Allow", theme).on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.read_notification_capabilities(true, cx)
                            },
                        ))),
                    &settings.preference_feedback,
                    ALLOW,
                    theme,
                )),
            )
        })
        .child(group("Notify me about", kinds))
        .child(group("Quiet hours", quiet))
}

fn notification_row(
    index: usize,
    label: &'static str,
    enabled: bool,
    feedback: &prefs::Feedback,
    sound_row: bool,
    theme: Theme,
    cx: &mut Context<Settings>,
) -> Div {
    with_feedback(
        index == 6 && !sound_row,
        row(theme, index == 6 && !sound_row)
            .child(row_text(label, "", theme))
            .child(
                switch(("notify-kind", index), enabled, theme).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        let mut next = prefs::current();
                        toggle(&mut next.notifications, index);
                        this.save_preference(label, SAVE_ERROR, next, cx);
                    },
                )),
            ),
        feedback,
        label,
        theme,
    )
}

fn toggle(next: &mut NotificationPreferences, index: usize) {
    let field = match index {
        0 => &mut next.completion,
        1 => &mut next.bot_ask,
        2 => &mut next.question,
        3 => &mut next.failure,
        4 => &mut next.quota,
        5 => &mut next.schedule,
        _ => &mut next.reset_expiry,
    };
    *field = !*field;
}
/// The half-hour steps, plus the saved time when it falls between them.
fn minutes(saved: u16) -> Vec<u16> {
    let mut minutes: Vec<_> = (0..1440u16).step_by(30).collect();
    if !minutes.contains(&saved) {
        minutes.push(saved);
        minutes.sort_unstable();
    }
    minutes
}

fn time_row(
    start: bool,
    minute: u16,
    settings: &Settings,
    theme: Theme,
    cx: &mut Context<Settings>,
) -> Div {
    let minutes = minutes(minute);
    let options: Vec<SharedString> = minutes.iter().map(|m| clock(*m).into()).collect();
    let selected = minutes.iter().position(|m| *m == minute);
    let menu = if start {
        Menu::QuietFrom
    } else {
        Menu::QuietUntil
    };
    let toggle: fn(&mut Settings, bool, &mut Context<Settings>) = if start {
        |this, open, cx| this.toggle_menu(Menu::QuietFrom, open, cx)
    } else {
        |this, open, cx| this.toggle_menu(Menu::QuietUntil, open, cx)
    };
    let action = if start { "quiet-from" } else { "quiet-until" };
    with_feedback(
        !start,
        row(theme, !start)
            .child(row_text(if start { "From" } else { "Until" }, "", theme))
            .child(select(
                action,
                CONTROL_NARROW,
                &options,
                selected,
                settings.menu == Some(menu),
                false,
                theme,
                cx,
                toggle,
                move |this, index, cx| {
                    let Some(minute) = minutes.get(index).copied() else {
                        return;
                    };
                    let mut next = prefs::current();
                    if let Some(hours) = next.notifications.quiet_hours.as_mut() {
                        if start {
                            hours.start_minute = minute;
                        } else {
                            hours.end_minute = minute;
                        }
                        if hours.valid() {
                            this.save_preference(action, SAVE_ERROR, next, cx);
                        } else {
                            this.preference_feedback
                                .record(action, Err("Start and end can't be the same."));
                        }
                    }
                    cx.notify();
                },
            )),
        &settings.preference_feedback,
        action,
        theme,
    )
}

fn clock(minute: u16) -> String {
    format!("{:02}:{:02}", minute / 60, minute % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn categories_change_independently() {
        let mut value = NotificationPreferences {
            bot_ask: false,
            ..Default::default()
        };
        for index in 0..7 {
            toggle(&mut value, index);
        }
        assert!(
            value.completion
                && value.bot_ask
                && value.question
                && value.failure
                && value.quota
                && value.schedule
                && value.reset_expiry
        );
        assert!(!value.sound);
        assert_eq!(value.quiet_hours, None);
        for index in 0..7 {
            toggle(&mut value, index);
        }
        assert_eq!(
            value,
            NotificationPreferences {
                bot_ask: false,
                ..Default::default()
            }
        );
    }
}

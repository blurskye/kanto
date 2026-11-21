//! Device notifications come from committed pages, not from stream EOF or run guesses.
use crate::settings::prefs;
use kanto_client::{
    connection::ClientError, device_notifications::DeviceNotificationConnection,
    native::NativeConnection,
};
use kanto_contracts::{
    device_notifications::NotificationPage,
    device_preferences::{CommittedNotification, NotificationKind, NotificationPreferences},
};
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct Inbox {
    cursor: Option<(String, u64)>,
    recent: VecDeque<String>,
}

impl Inbox {
    fn baseline(&mut self, page: NotificationPage) {
        self.cursor = Some((page.runtime_id, page.next));
        self.recent.clear();
    }

    fn admit(&mut self, event: &CommittedNotification) -> bool {
        if self.recent.contains(&event.event_id) {
            return false;
        }
        self.recent.push_back(event.event_id.clone());
        if self.recent.len() > 1024 {
            self.recent.pop_front();
        }
        true
    }

    pub(super) async fn changed(&mut self, connection: &NativeConnection) {
        if !cfg!(target_os = "linux") {
            return;
        }
        let Some((runtime, mut after)) = self.cursor.clone() else {
            if let Ok(page) = connection.notification_page(None).await {
                self.baseline(page);
            }
            return;
        };
        let mut through = None;
        loop {
            let page = match connection.notification_page(Some(after)).await {
                Ok(page) if page.runtime_id == runtime => page,
                Ok(_) | Err(ClientError::InvalidResponse) => {
                    // A replaced machine or reset cursor does not replay its history.
                    *self = Self::default();
                    if let Ok(page) = connection.notification_page(None).await {
                        self.baseline(page);
                    }
                    return;
                }
                Err(_) => return,
            };
            let through = *through.get_or_insert(page.baseline);
            for event in page
                .events
                .iter()
                .take_while(|event| event.cursor <= through)
            {
                after = event.cursor;
                self.cursor = Some((runtime.clone(), after));
                // Advance before calling the OS. A lost reply may still have displayed it.
                if self.admit(event) && eligible_now(event.kind) {
                    platform::deliver(event.kind).await;
                }
            }
            if !page.more || after >= through {
                return;
            }
        }
    }
}

fn eligible(preferences: NotificationPreferences, kind: NotificationKind, minute: u16) -> bool {
    preferences.enabled(kind)
        && preferences
            .quiet_hours
            .is_none_or(|hours| hours.valid() && !hours.contains(minute))
}

fn eligible_now(kind: NotificationKind) -> bool {
    use chrono::Timelike;
    let now = chrono::Local::now();
    let prefs = prefs::current();
    prefs.notifications_allowed
        && eligible(
            prefs.notifications,
            kind,
            (now.hour() * 60 + now.minute()) as u16,
        )
}

/// The Linux notification service handles permission/delivery; no shell and no service auto-start.
/// None is unsupported or unreachable, Some says whether the service can also play a sound.
pub(crate) async fn capabilities() -> Option<bool> {
    platform::capabilities().await
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use std::{collections::HashMap, future::Future, time::Duration};
    use zbus::{proxy::MethodFlags, zvariant::OwnedValue, Connection, Proxy};

    const SERVICE: &str = "org.freedesktop.Notifications";
    async fn bounded<T>(future: impl Future<Output = zbus::Result<T>>) -> Option<T> {
        tokio::time::timeout(Duration::from_secs(2), future)
            .await
            .ok()?
            .ok()
    }
    async fn proxy() -> Option<Proxy<'static>> {
        let connection = bounded(Connection::session()).await?;
        bounded(Proxy::new_owned(
            connection,
            SERVICE,
            "/org/freedesktop/Notifications",
            SERVICE,
        ))
        .await
    }
    async fn sound(proxy: &Proxy<'_>) -> Option<bool> {
        let capabilities = bounded(proxy.call_with_flags::<_, _, Vec<String>>(
            "GetCapabilities",
            MethodFlags::NoAutoStart.into(),
            &(),
        ))
        .await??;
        Some(capabilities.iter().any(|capability| capability == "sound"))
    }
    pub(super) async fn capabilities() -> Option<bool> {
        sound(&proxy().await?).await
    }

    pub(super) async fn deliver(kind: NotificationKind) {
        let Some(proxy) = proxy().await else {
            return;
        };
        let Some(sound_supported) = sound(&proxy).await else {
            return;
        };
        // Recheck the saved choices and local clock just before committing the native effect.
        if !eligible_now(kind) {
            return;
        }
        let sound = kind == NotificationKind::Completion
            && sound_supported
            && prefs::current().notifications.sound;
        let mut hints = HashMap::<&str, OwnedValue>::new();
        hints.insert("suppress-sound", OwnedValue::from(!sound));
        hints.insert("transient", OwnedValue::from(true));
        if sound {
            if let Ok(name) = OwnedValue::try_from(zbus::zvariant::Value::from("complete")) {
                hints.insert("sound-name", name);
            }
        }
        let args = (
            "Kanto Bot",
            0u32,
            "",
            "Kanto Bot",
            kind.message(),
            Vec::<&str>::new(),
            hints,
            -1i32,
        );
        let _ = bounded(proxy.call_with_flags::<_, _, u32>(
            "Notify",
            MethodFlags::NoAutoStart.into(),
            &args,
        ))
        .await;
    }
}

#[cfg(not(target_os = "linux"))]
mod platform {
    use super::*;
    pub(super) async fn capabilities() -> Option<bool> {
        None
    }
    pub(super) async fn deliver(_: NotificationKind) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_contracts::device_preferences::QuietHours;

    #[test]
    fn duplicate_commit_ids_are_not_dispatched_twice() {
        let mut inbox = Inbox::default();
        let event = CommittedNotification {
            event_id: "done".into(),
            cursor: 1,
            kind: NotificationKind::Completion,
        };
        assert!(inbox.admit(&event));
        assert!(!inbox.admit(&CommittedNotification { cursor: 2, ..event }));
    }

    #[test]
    fn completion_obeys_the_saved_choice_and_overnight_quiet_hours() {
        let prefs = NotificationPreferences {
            completion: true,
            quiet_hours: Some(QuietHours {
                start_minute: 1320,
                end_minute: 420,
            }),
            ..NotificationPreferences::default()
        };
        assert!(!eligible(prefs, NotificationKind::Completion, 300));
        assert!(eligible(prefs, NotificationKind::Completion, 420));
        assert!(!eligible(prefs, NotificationKind::Failure, 420));
    }
}

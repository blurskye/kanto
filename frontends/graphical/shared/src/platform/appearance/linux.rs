//! Read-only XDG Settings portal integration. Notifications invalidate the
//! snapshot; resampling avoids replaying an older queued signal over ReadAll.
//! Never activate a portal, poll settings, or own application preference policy.
use super::*;
use futures_util::{
    future::{select, Either},
    StreamExt,
};
use std::{collections::HashMap, future::Future, time::Duration};
use zbus::{proxy::MethodFlags, zvariant::OwnedValue, Connection, Proxy};

const NAMESPACE: &str = "org.freedesktop.appearance";
const SERVICE: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const INTERFACE: &str = "org.freedesktop.portal.Settings";
const UNAVAILABLE: &str = "Can't read the system theme. Your chosen theme still applies.";
const INCOMPLETE: &str = "Can't read all system appearance settings.";
type Values = HashMap<String, HashMap<String, OwnedValue>>;

async fn bounded<T>(future: impl Future<Output = zbus::Result<T>>) -> Result<T, String> {
    match select(
        Box::pin(future),
        Box::pin(futures_timer::Delay::new(Duration::from_secs(2))),
    )
    .await
    {
        Either::Left((Ok(value), _)) => Ok(value),
        Either::Left((Err(_), _)) | Either::Right(_) => Err(UNAVAILABLE.into()),
    }
}

pub(super) async fn watch(
    system: Signal<SystemAppearance>,
    error: Signal<Option<String>>,
) -> Result<(), String> {
    watch_connection(bounded(Connection::session()).await?, system, error).await
}

async fn watch_connection(
    connection: Connection,
    mut system: Signal<SystemAppearance>,
    mut error: Signal<Option<String>>,
) -> Result<(), String> {
    let proxy = bounded(Proxy::new_owned(connection, SERVICE, PATH, INTERFACE)).await?;
    // Both subscriptions precede the initial snapshot. Keep listening when the
    // service is absent, so its later arrival or replacement needs no polling.
    let (mut owners, mut changes) = bounded(async {
        Ok((
            proxy.receive_owner_changed().await?,
            proxy.receive_signal("SettingChanged").await?,
        ))
    })
    .await?;
    // A Vec encodes the required D-Bus `as`. A Rust fixed-size array encodes
    // a structure `(s)` in the pinned zvariant and is rejected by real portals.
    let namespaces = (vec![NAMESPACE],);
    loop {
        let read = bounded(proxy.call_with_flags::<_, _, Values>(
            "ReadAll",
            MethodFlags::NoAutoStart.into(),
            &namespaces,
        ));
        // Owner change wins over an in-flight read: a departed service's late
        // reply must not publish stale facts into its replacement's window.
        match select(owners.next(), Box::pin(read)).await {
            Either::Left((Some(_), _)) => {
                system.set(SystemAppearance::default());
                error.set(Some(UNAVAILABLE.into()));
                continue;
            }
            Either::Left((None, _)) => break,
            Either::Right((result, _)) => match result {
                Ok(values) => {
                    let next = values.as_ref().map(snapshot).unwrap_or_default();
                    if *system.peek() != next {
                        system.set(next);
                    }
                    error.set(if next.dark.is_none() || next.reduced_motion.is_none() {
                        Some(INCOMPLETE.into())
                    } else {
                        None
                    });
                }
                Err(_) => error.set(Some(UNAVAILABLE.into())),
            },
        }
        loop {
            match select(owners.next(), changes.next()).await {
                Either::Left((Some(_), _)) => {
                    system.set(SystemAppearance::default());
                    error.set(Some(UNAVAILABLE.into()));
                    break;
                }
                Either::Right((Some(message), _)) => {
                    if let Ok((namespace, key, _)) =
                        message.body().deserialize::<(String, String, OwnedValue)>()
                    {
                        if namespace == NAMESPACE
                            && matches!(key.as_str(), "color-scheme" | "reduced-motion")
                        {
                            break;
                        }
                    }
                }
                Either::Left((None, _)) | Either::Right((None, _)) => {
                    system.set(SystemAppearance::default());
                    return Err(UNAVAILABLE.into());
                }
            }
        }
    }
    system.set(SystemAppearance::default());
    Err(UNAVAILABLE.into())
}

fn snapshot(namespaces: &Values) -> SystemAppearance {
    let fact = |key| {
        namespaces
            .get(NAMESPACE)?
            .get(key)
            .and_then(|value| u32::try_from(value).ok())
            .map(|value| value == 1)
    };
    // Portal-defined unknown integer values have the same meaning as zero;
    // absent/mistyped facts remain unknown, rather than being invented as false.
    SystemAppearance {
        dark: fact("color-scheme"),
        reduced_motion: fact("reduced-motion"),
    }
}

#[cfg(test)]
mod tests;

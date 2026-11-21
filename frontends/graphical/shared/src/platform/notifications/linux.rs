//! freedesktop.org Notifications 1.2: fixed destination, no shell or service start.
use super::*;
use futures_util::future::{select, Either};
use std::{collections::HashMap, future::Future, time::Duration};
use zbus::{proxy::MethodFlags, zvariant::OwnedValue, Connection, Proxy};
const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const INTERFACE: &str = "org.freedesktop.Notifications";
async fn bounded<T>(future: impl Future<Output = zbus::Result<T>>) -> Option<T> {
    match select(
        Box::pin(future),
        Box::pin(futures_timer::Delay::new(Duration::from_secs(2))),
    )
    .await
    {
        Either::Left((Ok(v), _)) => Some(v),
        _ => None,
    }
}
async fn proxy() -> Option<Proxy<'static>> {
    let connection = bounded(Connection::session()).await?;
    proxy_connection(connection).await
}
async fn proxy_connection(connection: Connection) -> Option<Proxy<'static>> {
    bounded(Proxy::new_owned(connection, SERVICE, PATH, INTERFACE)).await
}
pub(super) async fn permission() -> Permission {
    let Some(proxy) = proxy().await else {
        return Permission::Unavailable;
    };
    permission_proxy(&proxy).await
}
async fn permission_proxy(proxy: &Proxy<'_>) -> Permission {
    let Some(Some(capabilities)) = bounded(proxy.call_with_flags::<_, _, Vec<String>>(
        "GetCapabilities",
        MethodFlags::NoAutoStart.into(),
        &(),
    ))
    .await
    else {
        return Permission::Unavailable;
    };
    Permission::LinuxService {
        sound: capabilities.iter().any(|v| v == "sound"),
    }
}
pub(super) async fn deliver(
    body: &'static str,
    sound: bool,
    quiet: Option<kanto_contracts::device_preferences::QuietHours>,
    permit: Permit,
) -> Delivery {
    let Some(proxy) = proxy().await else {
        return Delivery::Suppressed;
    };
    deliver_proxy(&proxy, body, sound, quiet, permit).await
}
async fn deliver_proxy(
    proxy: &Proxy<'_>,
    body: &'static str,
    sound: bool,
    quiet: Option<kanto_contracts::device_preferences::QuietHours>,
    permit: Permit,
) -> Delivery {
    if !permit.current() {
        return Delivery::Suppressed;
    }
    // Capabilities can change while the intent is being persisted or a D-Bus
    // connection is established. Absence is not a grant or accepted display.
    let permission = permission_proxy(proxy).await;
    let minute = super::local_minute().await;
    if !permit.current() || !permission.deliverable() || !quiet_hours_allow(quiet, minute) {
        return Delivery::Suppressed;
    }
    let mut hints: HashMap<&str, OwnedValue> = HashMap::new();
    hints.insert(
        "suppress-sound",
        OwnedValue::from(!sound || !permission.sound_supported()),
    );
    hints.insert("transient", OwnedValue::from(true));
    // No actions: clicking this notice cannot approve, answer, infer or redeem.
    let args = (
        "Kanto Bot",
        0u32,
        "",
        "Kanto Bot",
        body,
        Vec::<&str>::new(),
        hints,
        -1i32,
    );
    match bounded(proxy.call_with_flags::<_, _, u32>(
        "Notify",
        MethodFlags::NoAutoStart.into(),
        &args,
    ))
    .await
    {
        Some(Some(id)) if id > 0 => Delivery::Accepted,
        // A lost reply may have displayed; caller persists unknown and never replays.
        _ => Delivery::Unknown,
    }
}
#[cfg(test)]
mod tests;

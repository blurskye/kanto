//! JNI bridge uses NotificationManager; never WebView script or generic command.
use super::*;
use dioxus::mobile::wry::prelude::jni::{
    objects::{JObject, JValue},
    JNIEnv,
};
fn bridge<'a>(
    env: &mut JNIEnv<'a>,
    activity: &JObject<'_>,
) -> Result<JObject<'a>, dioxus::mobile::wry::prelude::jni::errors::Error> {
    env.new_object(
        "dev/dioxus/main/NotificationBridge",
        "(Landroid/app/Activity;)V",
        &[JValue::Object(activity)],
    )
}
pub(super) async fn permission() -> Permission {
    match crate::platform::android::call(|env, activity| {
        let owner = bridge(env, activity)?;
        env.call_method(owner, "permission", "()I", &[])?.i()
    })
    .await
    {
        Ok(0) => Permission::AndroidGranted,
        Ok(1) => Permission::AndroidDenied { requestable: true },
        Ok(2) => Permission::AndroidDenied { requestable: false },
        _ => Permission::Unknown,
    }
}
pub(super) async fn request_permission() -> Result<(), String> {
    crate::platform::android::call(|env, activity| {
        let owner = bridge(env, activity)?;
        env.call_method(owner, "requestPermission", "()V", &[])?;
        Ok(())
    })
    .await
    .map_err(str::to_owned)
}
pub(super) async fn open_settings() -> Result<(), String> {
    crate::platform::android::call(|env, activity| {
        let owner = bridge(env, activity)?;
        env.call_method(owner, "openSettings", "()V", &[])?;
        Ok(())
    })
    .await
    .map_err(str::to_owned)
}
pub(super) async fn local_minute() -> Option<u16> {
    crate::platform::android::call(|env, activity| {
        let owner = bridge(env, activity)?;
        env.call_method(owner, "localMinute", "()I", &[])?.i()
    })
    .await
    .ok()
    .filter(|v| (0..1440).contains(v))
    .map(|v| v as u16)
}
pub(super) async fn deliver(
    body: &'static str,
    sound: bool,
    quiet: Option<kanto_contracts::device_preferences::QuietHours>,
    permit: Permit,
) -> Delivery {
    match crate::platform::android::call(move |env, activity| {
        if !permit.current() {
            return Ok(false);
        }
        let owner = bridge(env, activity)?;
        // This callback may have waited on the Android UI queue. Re-read local
        // time and actual permission here, AFTER that wait, without auto-grant.
        let minute = env.call_method(&owner, "localMinute", "()I", &[])?.i()?;
        let minute = u16::try_from(minute).ok();
        let permission = env.call_method(&owner, "permission", "()I", &[])?.i()?;
        if permission != 0 || !quiet_hours_allow(quiet, minute) || !permit.current() {
            return Ok(false);
        }
        let text = JObject::from(env.new_string(body)?);
        if !permit.current() {
            return Ok(false);
        }
        // Kotlin post rechecks NotificationManager/channel/Activity state.
        env.call_method(
            &owner,
            "post",
            "(Ljava/lang/String;Z)Z",
            &[JValue::Object(&text), JValue::Bool(sound.into())],
        )?
        .z()
    })
    .await
    {
        Ok(true) => Delivery::Accepted,
        Ok(false) => Delivery::Suppressed,
        Err(_) => Delivery::Unknown,
    }
}

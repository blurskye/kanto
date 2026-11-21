use super::*;
use dioxus::prelude::*;
use futures_util::future::{select, Either};
use js_sys::{Promise, Reflect};
use kanto_contracts::device_preferences::QuietHours;
use std::{cell::RefCell, time::Duration};
use wasm_bindgen::{closure::Closure, JsCast, JsValue};
use wasm_bindgen_futures::{spawn_local, JsFuture};
use web_sys::{
    AudioContext, AudioContextState, Event, Notification, NotificationOptions, OscillatorType,
    Window,
};

pub(super) struct FocusListener {
    window: Window,
    callback: Closure<dyn FnMut(Event)>,
}

impl Drop for FocusListener {
    fn drop(&mut self) {
        let _ = self
            .window
            .remove_event_listener_with_callback("focus", self.callback.as_ref().unchecked_ref());
    }
}

pub(super) fn on_focus(mut epoch: Signal<u64>) -> Option<FocusListener> {
    let window = web_sys::window()?;
    let callback = Closure::<dyn FnMut(Event)>::new(move |_| {
        let next = epoch.peek().wrapping_add(1);
        epoch.set(next);
    });
    window
        .add_event_listener_with_callback("focus", callback.as_ref().unchecked_ref())
        .ok()?;
    Some(FocusListener { window, callback })
}

pub(super) fn permission() -> BrowserPermission {
    let supported = web_sys::window().is_some_and(|window| {
        window.is_secure_context()
            && Reflect::get(window.as_ref(), &JsValue::from_str("Notification"))
                .is_ok_and(|value| value.is_function())
    });
    let value = supported
        .then(|| JsValue::from(Notification::permission()))
        .and_then(|value| value.as_string());
    BrowserPermission::from_api(value.as_deref())
}

pub(super) fn request_permission() -> impl std::future::Future<Output = BrowserPermission> {
    let current = permission();
    let promise = (current == BrowserPermission::Default)
        .then(Notification::request_permission)
        .and_then(Result::ok);
    async move {
        let Some(promise) = promise else {
            return current;
        };
        match JsFuture::from(promise).await {
            Ok(value) => BrowserPermission::from_api(value.as_string().as_deref()),
            Err(_) => permission(),
        }
    }
}

pub(super) async fn deliver(
    body: &'static str,
    quiet: Option<kanto_contracts::device_preferences::QuietHours>,
    permit: Permit,
) -> Delivery {
    let minute = local_minute().await;
    if !permit.current()
        || permission() != BrowserPermission::Granted
        || !quiet_hours_allow(quiet, minute)
    {
        return Delivery::Suppressed;
    }

    let options = NotificationOptions::new();
    options.set_body(body);
    options.set_silent(Some(true));
    match Notification::new_with_options("Kanto Bot", &options) {
        Ok(_) => Delivery::Accepted,
        Err(_) => Delivery::Suppressed,
    }
}

thread_local! {
    static CHIME_CONTEXT: RefCell<Option<AudioContext>> = const { RefCell::new(None) };
}

pub(super) fn sound_supported() -> bool {
    web_sys::window().is_some_and(|window| {
        Reflect::get(window.as_ref(), &JsValue::from_str("AudioContext"))
            .is_ok_and(|value| value.is_function())
    })
}

fn chime_context() -> Option<AudioContext> {
    CHIME_CONTEXT.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            *slot = AudioContext::new().ok();
        }
        slot.clone()
    })
}

/// A blocked resume can wait for a later user gesture instead of rejecting.
async fn resume_confirmed(promise: Promise) -> bool {
    matches!(
        select(
            Box::pin(JsFuture::from(promise)),
            Box::pin(futures_timer::Delay::new(Duration::from_millis(500))),
        )
        .await,
        Either::Left((Ok(_), _))
    )
}

/// The existing sound toggle can unlock audio on its user gesture, without playing.
pub(crate) fn prepare_chat_end_sound() {
    let Some(audio) = chime_context().filter(|audio| audio.state() == AudioContextState::Suspended)
    else {
        return;
    };
    if let Ok(promise) = audio.resume() {
        spawn_local(async move {
            let _ = resume_confirmed(promise).await;
        });
    }
}

pub(crate) async fn play_chat_end_sound(
    failed: bool,
    quiet: Option<QuietHours>,
    current: impl Fn() -> bool,
) {
    let Some(audio) = current().then(chime_context).flatten() else {
        return;
    };
    if audio.state() == AudioContextState::Suspended {
        let Ok(promise) = audio.resume() else {
            return;
        };
        if !resume_confirmed(promise).await {
            return;
        }
    }
    if audio.state() == AudioContextState::Running
        && quiet_hours_allow(quiet, local_minute().await)
        && current()
    {
        let _ = schedule_chime(&audio, failed);
    }
}

fn schedule_chime(audio: &AudioContext, failed: bool) -> Result<(), JsValue> {
    let start = audio.current_time();
    for (index, frequency) in [660.0, if failed { 440.0 } else { 880.0 }]
        .into_iter()
        .enumerate()
    {
        let at = start + index as f64 * 0.12;
        let tone = audio.create_oscillator()?;
        let gain = audio.create_gain()?;
        tone.set_type(OscillatorType::Sine);
        tone.frequency().set_value(frequency);
        gain.gain().set_value_at_time(0.0001, at)?;
        gain.gain()
            .exponential_ramp_to_value_at_time(0.15, at + 0.02)?;
        gain.gain()
            .exponential_ramp_to_value_at_time(0.0001, at + 0.18)?;
        tone.connect_with_audio_node(&gain)?
            .connect_with_audio_node(&audio.destination())?;
        tone.start_with_when(at)?;
        tone.stop_with_when(at + 0.2)?;
    }
    Ok(())
}

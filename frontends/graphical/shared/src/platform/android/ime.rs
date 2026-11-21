//! Rust-owned composer IME mode. Native insets move the root pixels; a CSS
//! scroll timeline maps that actual offset into layout without frame IPC.
use dioxus::{
    mobile::wry::{JniHandle, WebViewExtAndroid},
    prelude::*,
};
use std::sync::atomic::{AtomicI64, Ordering};

#[derive(Clone, Copy)]
pub(crate) struct Ime {
    pub active: Signal<bool>,
    allowed: Memo<bool>,
    scale: Memo<f64>,
    token: i64,
    handle: JniHandle,
}

pub(crate) fn provide(allowed: Memo<bool>) -> Ime {
    let appearance = use_context::<crate::features::appearance::Appearance>();
    let ime = use_context_provider(|| {
        static NEXT: AtomicI64 = AtomicI64::new(1);
        let window = consume_context::<dioxus::mobile::DesktopContext>();
        Ime {
            active: Signal::new(false),
            allowed,
            scale: appearance.scale,
            token: NEXT.fetch_add(1, Ordering::Relaxed),
            handle: window.webview.handle(),
        }
    });
    let window = use_context::<super::window::Window>();
    let seen = use_hook(|| {
        std::rc::Rc::new(std::cell::Cell::new(
            window.0.peek().map_or(0, |v| v.ime_end),
        ))
    });
    use_effect(move || {
        let ended = (window.0)().is_some_and(|facts| seen.replace(facts.ime_end) != facts.ime_end);
        if !(ime.allowed)() || ended {
            ime.stop();
        }
    });
    use_drop(move || ime.stop());
    ime
}

impl Ime {
    pub(crate) fn prepare(mut self) {
        if *self.active.peek() || !(self.allowed)() {
            return;
        }
        self.active.set(true);
        let scale = (self.scale)();
        spawn(async move {
            let ready = super::call(move |env, activity| {
                env.call_method(
                    activity,
                    "prepareImeScroll",
                    "(JD)Z",
                    &[self.token.into(), scale.into()],
                )?
                .z()
            })
            .await
            .unwrap_or(false);
            if !ready {
                if let Ok(mut active) = self.active.try_write() {
                    *active = false;
                }
            }
        });
    }
    pub(crate) fn blur(mut self) {
        spawn(async move {
            let stopped = super::call(move |env, activity| {
                env.call_method(
                    activity,
                    "cancelImeScrollIfHidden",
                    "(J)Z",
                    &[self.token.into()],
                )?
                .z()
            })
            .await
            .unwrap_or(false);
            if stopped {
                if let Ok(mut active) = self.active.try_write() {
                    *active = false;
                }
            }
        });
    }
    fn stop(mut self) {
        if let Ok(mut active) = self.active.try_write() {
            if *active {
                *active = false;
            }
        }
        self.handle.exec(move |env, activity, _| {
            let _ = env.call_method(activity, "cancelImeScroll", "(J)V", &[self.token.into()]);
            let _ = env.exception_clear();
        });
    }
}

//! Device clipboard access. No backend request, hidden textarea or script bridge.
pub(crate) mod attachments;

use dioxus::prelude::*;
use std::{cell::RefCell, future::Future, pin::Pin, rc::Rc};

pub(crate) const UNAVAILABLE: &str = "Could not copy. Check clipboard access and try again.";
use super::notifications::Permit;
type Writer = Rc<dyn Fn(String, Permit) -> Pin<Box<dyn Future<Output = Result<(), &'static str>>>>>;
type PreferenceGate = Rc<dyn Fn() -> Result<Permit, &'static str>>;
struct Release(Permit);
impl Drop for Release {
    fn drop(&mut self) {
        self.0.revoke();
    }
}

#[derive(Clone, Default)]
pub(crate) struct Clipboard(
    /// Populated by the webview writers; the browser writes through
    /// `navigator.clipboard` directly and never reads the slot.
    #[cfg_attr(
        not(all(feature = "webview", not(feature = "server"))),
        allow(dead_code)
    )]
    Rc<RefCell<Option<Writer>>>,
    Option<PreferenceGate>,
);

/// Reuse the window's physical writer, with this application's acknowledged
/// preferences. No native editor Copy/Paste handling is changed.
pub(crate) fn provide_preferences(device: crate::features::device_preferences::DeviceExperience) {
    let window = try_consume_context::<Clipboard>().unwrap_or_default();
    use_context_provider(move || {
        Clipboard(
            window.0,
            Some(Rc::new(move || {
                if !device.ready.try_peek().is_ok_and(|ready| *ready) {
                    return Err("Clipboard settings haven't loaded.");
                }
                if !device
                    .value
                    .try_peek()
                    .is_ok_and(|value| value.chat.clipboard_copy)
                {
                    return Err("App copy actions are disabled in Chat & input settings.");
                }
                device
                    .effect_permit()
                    .ok_or("The clipboard is busy. Try again in a moment.")
            })),
        )
    });
}

pub(crate) fn provide() {
    let clipboard = use_context_provider(Clipboard::default);
    #[cfg(all(feature = "webview", not(feature = "server")))]
    {
        let owned = clipboard.clone();
        use_hook(move || {
            let system = RefCell::new(None::<arboard::Clipboard>);
            *clipboard.0.borrow_mut() = Some(Rc::new(move |text, permit| {
                Box::pin(std::future::ready((|| {
                    if !permit.current() {
                        return Err("Clipboard settings changed. Try again.");
                    }
                    let mut slot = system.borrow_mut();
                    if slot.is_none() {
                        *slot = Some(arboard::Clipboard::new().map_err(|_| UNAVAILABLE)?);
                    }
                    slot.as_mut()
                        .ok_or(UNAVAILABLE)?
                        .set_text(text)
                        .map_err(|_| UNAVAILABLE)
                })()))
            }));
        });
        use_drop(move || {
            owned.0.borrow_mut().take();
        });
    }
    #[cfg(all(
        target_os = "android",
        feature = "remote-client",
        not(feature = "server")
    ))]
    {
        let owned = clipboard.clone();
        use_hook(move || {
            *clipboard.0.borrow_mut() = Some(Rc::new(move |text, permit| {
                Box::pin(write_native(text, permit))
            }));
        });
        use_drop(move || {
            owned.0.borrow_mut().take();
        });
    }
    #[cfg(not(any(
        all(feature = "webview", not(feature = "server")),
        all(
            target_os = "android",
            feature = "remote-client",
            not(feature = "server")
        )
    )))]
    let _ = clipboard;
}

#[cfg(all(test, not(target_arch = "wasm32"), not(feature = "server")))]
mod tests {
    use super::*;

    #[test]
    fn current_device_denial_precedes_writer_without_changing_exact_copy_text() {
        use std::task::{Context, Poll, Waker};
        let allowed = Rc::new(std::cell::Cell::new(false));
        let received = Rc::new(RefCell::new(Vec::new()));
        let choice = allowed.clone();
        let sink = received.clone();
        let clipboard = Clipboard(
            Rc::new(RefCell::new(Some(Rc::new(move |text, _permit| {
                sink.borrow_mut().push(text);
                Box::pin(std::future::ready(Ok(())))
            })))),
            Some(Rc::new(move || {
                if choice.get() {
                    Ok(Permit::default())
                } else {
                    Err("App copy actions are disabled in Chat & input settings.")
                }
            })),
        );
        let exact = "Ω\r\n你好\n\n";
        let mut context = Context::from_waker(Waker::noop());
        assert!(matches!(
            clipboard.write(exact.into()).as_mut().poll(&mut context),
            Poll::Ready(Err(_))
        ));
        assert!(received.borrow().is_empty());
        allowed.set(true);
        assert_eq!(
            clipboard.write(exact.into()).as_mut().poll(&mut context),
            Poll::Ready(Ok(()))
        );
        assert_eq!(received.borrow().as_slice(), [exact]);
        allowed.set(false);
        assert!(matches!(
            clipboard.write(exact.into()).as_mut().poll(&mut context),
            Poll::Ready(Err(_))
        ));
        assert_eq!(received.borrow().len(), 1);
    }

    #[test]
    fn queued_native_copy_cannot_outlive_acknowledged_device_custody() {
        use std::task::{Context, Poll, Waker};
        let permit = Permit::default();
        let choice = permit.clone();
        let received = Rc::new(RefCell::new(Vec::<String>::new()));
        let sink = received.clone();
        let (finish, wait) = futures_channel::oneshot::channel::<()>();
        let wait = Rc::new(RefCell::new(Some(wait)));
        let clipboard = Clipboard(
            Rc::new(RefCell::new(Some(Rc::new(move |text, permit| {
                let wait = wait.borrow_mut().take().unwrap();
                let sink = sink.clone();
                Box::pin(async move {
                    wait.await.map_err(|_| UNAVAILABLE)?;
                    if !permit.current() {
                        return Err("Clipboard settings changed. Try again.");
                    }
                    sink.borrow_mut().push(text);
                    Ok(())
                })
            })))),
            Some(Rc::new(move || Ok(choice.clone()))),
        );
        let mut task = clipboard.write("Ω\r\n你好\n\n".into());
        let mut cx = Context::from_waker(Waker::noop());
        assert!(task.as_mut().poll(&mut cx).is_pending());
        permit.revoke();
        finish.send(()).unwrap();
        assert!(matches!(task.as_mut().poll(&mut cx), Poll::Ready(Err(_))));
        assert!(received.borrow().is_empty());
    }
    #[test]
    fn text_is_not_serialized_or_truncated_and_oversized_writes_fail_before_dispatch() {
        use std::task::{Context, Poll, Waker};
        let received = Rc::new(RefCell::new(Vec::new()));
        let sink = received.clone();
        let clipboard = Clipboard(
            Rc::new(RefCell::new(Some(Rc::new(move |text, _permit| {
                sink.borrow_mut().push(text);
                Box::pin(std::future::ready(Ok(())))
            })))),
            None,
        );
        let mut context = Context::from_waker(Waker::noop());
        assert_eq!(
            clipboard
                .write("λ\n\"quotes\"".into())
                .as_mut()
                .poll(&mut context),
            Poll::Ready(Ok(()))
        );
        assert_eq!(received.borrow().as_slice(), ["λ\n\"quotes\""]);
        assert_eq!(
            clipboard
                .write("x".repeat(kanto_contracts::data_maintenance::MAX_BACKUP_BYTES + 1))
                .as_mut()
                .poll(&mut context),
            Poll::Ready(Err("Text exceeds the 8 MiB clipboard limit."))
        );
        assert_eq!(received.borrow().len(), 1);
    }
}

/// Use Android's clipboard service without focusing or modifying an editor.
#[cfg(all(
    target_os = "android",
    feature = "remote-client",
    not(feature = "server")
))]
async fn write_native(text: String, permit: Permit) -> Result<(), &'static str> {
    let copied = super::android::call(move |env, activity| {
        if !permit.current() {
            return Ok(false);
        }
        let service = env.new_string("clipboard")?;
        let manager = env
            .call_method(
                activity,
                "getSystemService",
                "(Ljava/lang/String;)Ljava/lang/Object;",
                &[(&service).into()],
            )?
            .l()?;
        let label = env.new_string("Kanto Bot")?;
        let text = env.new_string(text)?;
        let clip = env
            .call_static_method(
                "android/content/ClipData",
                "newPlainText",
                "(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Landroid/content/ClipData;",
                &[(&label).into(), (&text).into()],
            )?
            .l()?;
        if !permit.current() {
            return Ok(false);
        }
        env.call_method(
            manager,
            "setPrimaryClip",
            "(Landroid/content/ClipData;)V",
            &[(&clip).into()],
        )?;
        Ok(true)
    })
    .await
    .map_err(|_| UNAVAILABLE)?;
    if copied {
        Ok(())
    } else {
        Err("Clipboard settings changed. Try again.")
    }
}

impl Clipboard {
    // Start the browser write during the user action, before awaiting the promise.
    // Native writes use the same window-owned shell as editor cut/copy/paste.
    pub(crate) fn write(
        &self,
        text: String,
    ) -> Pin<Box<dyn Future<Output = Result<(), &'static str>>>> {
        let permit = match &self.1 {
            Some(gate) => match gate() {
                Ok(permit) => permit,
                Err(reason) => return Box::pin(std::future::ready(Err(reason))),
            },
            None => Permit::default(),
        };
        // Construct before returning the future: disposal BEFORE first polling
        // must also release bounded device custody.
        let release = Release(permit.clone());
        // Portable exports use this bridge and must round-trip the full 8 MiB
        // backup bound. Message-copy owners keep their smaller allocation limit.
        if text.len() > kanto_contracts::data_maintenance::MAX_BACKUP_BYTES {
            return Box::pin(std::future::ready(Err(
                "Text exceeds the 8 MiB clipboard limit.",
            )));
        }
        #[cfg(target_arch = "wasm32")]
        {
            let Some(window) = web_sys::window().filter(|window| window.is_secure_context()) else {
                return Box::pin(std::future::ready(Err(UNAVAILABLE)));
            };
            let clipboard = window.navigator().clipboard();
            let value: &wasm_bindgen::JsValue = clipboard.as_ref();
            if value.is_undefined() || value.is_null() {
                return Box::pin(std::future::ready(Err(UNAVAILABLE)));
            }
            let promise = clipboard.write_text(&text);
            Box::pin(async move {
                let _release = release;
                wasm_bindgen_futures::JsFuture::from(promise)
                    .await
                    .map(|_| ())
                    .map_err(|_| UNAVAILABLE)
            })
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let writer = self.0.borrow().clone();
            let task = match writer {
                Some(write) => write(text, permit),
                None => Box::pin(std::future::ready(Err(UNAVAILABLE))),
            };
            Box::pin(async move {
                let _release = release;
                task.await
            })
        }
    }
}

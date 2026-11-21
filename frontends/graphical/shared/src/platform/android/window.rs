//! One window-owned native subscription, coalesced platform facts and counted
//! Back presses. Disposal resolves its sole blocking waiter before releasing JNI.
use dioxus::{mobile::wry::WebViewExtAndroid, prelude::*};
use std::sync::{
    atomic::{AtomicI64, Ordering},
    Arc,
};

#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize)]
pub(crate) struct Facts {
    pub dark: bool,
    pub motion: bool,
    pub back: u64,
    pub ime_end: u64,
    pub width: f64,
    pub height: f64,
}
#[derive(Clone, Copy)]
pub(crate) struct Window(pub Signal<Option<Facts>>);
struct Stop(Option<Box<dyn FnOnce()>>);
impl Drop for Stop {
    fn drop(&mut self) {
        if let Some(stop) = self.0.take() {
            stop();
        }
    }
}

pub(crate) fn provide() {
    let mut window = use_context_provider(|| Window(Signal::new(None)));
    use_future(move || async move {
        let Some(context) = try_consume_context::<dioxus::mobile::DesktopContext>() else {
            return;
        };
        let handle = context.webview.handle();
        static NEXT: AtomicI64 = AtomicI64::new(1);
        let token = NEXT.fetch_add(1, Ordering::Relaxed);
        let (send, receive) = futures_channel::oneshot::channel();
        handle.exec(move |env, activity, _| {
            let result = (|| {
                let source = env
                    .call_method(
                        activity,
                        "startWindowEvents",
                        "(J)Ldev/dioxus/main/WindowEvents;",
                        &[token.into()],
                    )
                    .ok()?
                    .l()
                    .ok()?;
                Some((env.get_java_vm().ok()?, env.new_global_ref(source).ok()?))
            })();
            let _ = env.exception_clear();
            let _ = send.send(result);
        });
        // Register disposal before awaiting the queued start. An old root's
        // cancellation cannot stop a newer root's subscription.
        let _stop = Stop(Some(Box::new(move || {
            handle.exec(move |env, activity, _| {
                let _ = env.call_method(activity, "stopWindowEvents", "(J)V", &[token.into()]);
                let _ = env.exception_clear();
            })
        })));
        let Ok(Some((vm, source))) = receive.await else {
            return;
        };
        let vm = Arc::new(vm);
        loop {
            let vm = vm.clone();
            let source = source.clone();
            let next = blocking::unblock(move || {
                let mut env = vm.attach_current_thread().ok()?;
                let result = (|| {
                    let future = env
                        .call_method(
                            source.as_obj(),
                            "next",
                            "(J)Ljava/util/concurrent/CompletableFuture;",
                            &[token.into()],
                        )
                        .ok()?
                        .l()
                        .ok()?;
                    let value = env
                        .call_method(future, "get", "()Ljava/lang/Object;", &[])
                        .ok()?
                        .l()
                        .ok()?;
                    let text: String = env.get_string(&value.into()).ok()?.into();
                    serde_json::from_str::<Option<Facts>>(&text).ok().flatten()
                })();
                let _ = env.exception_clear();
                result
            })
            .await;
            let Some(next) = next else {
                break;
            };
            if *window.0.peek() != Some(next) {
                window.0.set(Some(next));
            }
        }
    });
}

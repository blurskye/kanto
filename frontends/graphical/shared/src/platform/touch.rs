//! Claimed touch moves use an Activity-owned latest-point mailbox. There is no
//! per-move synchronous WebView request, authored JavaScript or AppState update.
use dioxus::mobile::wry::WebViewExtAndroid;
use dioxus::prelude::*;
use std::sync::atomic::{AtomicI64, Ordering};

struct Stop(Option<Box<dyn FnOnce()>>);
impl Drop for Stop {
    fn drop(&mut self) {
        if let Some(stop) = self.0.take() {
            stop();
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum Update {
    Point((f64, f64)),
    End(End),
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum End {
    Cancel,
}

pub(crate) fn observe(
    tracking: bool,
    epoch: u32,
    id: i32,
    on_move: EventHandler<(u32, i32, f64, f64)>,
    on_cancel: Option<EventHandler<(u32, i32)>>,
) {
    let _reader = use_resource(use_reactive!(|tracking, epoch, id| async move {
        if !tracking {
            return;
        }
        let Some(window) = try_consume_context::<dioxus::mobile::DesktopContext>() else {
            return;
        };
        let handle = window.webview.handle();
        static NEXT: AtomicI64 = AtomicI64::new(1);
        let token = NEXT.fetch_add(1, Ordering::Relaxed);
        let (send, receive) = futures_channel::oneshot::channel();
        handle.exec(move |env, activity, _| {
            let result = (|| {
                if !env
                    .call_method(activity, "startDrawerGesture", "(J)Z", &[token.into()])
                    .ok()?
                    .z()
                    .ok()?
                {
                    return None;
                }
                Some((env.get_java_vm().ok()?, env.new_global_ref(activity).ok()?))
            })();
            let _ = env.exception_clear();
            let _ = send.send(result);
        });
        // Install cancellation before awaiting JNI, including disposal while its
        // start request is queued. The token cannot cancel a newer drag.
        let _stop = Stop(Some(Box::new(move || {
            handle.exec(move |env, activity, _| {
                let _ = env.call_method(activity, "stopDrawerGesture", "(J)V", &[token.into()]);
                let _ = env.exception_clear();
            })
        })));
        let Ok(Some((vm, activity))) = receive.await else {
            return;
        };
        let vm = std::sync::Arc::new(vm);
        loop {
            let vm = vm.clone();
            let activity = activity.clone();
            let point = blocking::unblock(move || {
                let mut env = vm.attach_current_thread().ok()?;
                let result = (|| {
                    let future = env
                        .call_method(
                            activity.as_obj(),
                            "nextDrawerPoint",
                            "(J)Ljava/util/concurrent/CompletableFuture;",
                            &[token.into()],
                        )
                        .ok()?
                        .l()
                        .ok()?;
                    let value = env
                        .call_method(&future, "get", "()Ljava/lang/Object;", &[])
                        .ok()?
                        .l()
                        .ok()?;
                    let text: String = env.get_string(&value.into()).ok()?.into();
                    serde_json::from_str::<Option<Update>>(&text).ok().flatten()
                })();
                let _ = env.exception_clear();
                result
            })
            .await;
            match point {
                Some(Update::Point((x, y))) => on_move.call((epoch, id, x, y)),
                Some(Update::End(End::Cancel)) => {
                    if let Some(on_cancel) = on_cancel {
                        on_cancel.call((epoch, id));
                    }
                    break;
                }
                None => break, // normal UP remains owned by the DOM release handler
            }
        }
    }));
}

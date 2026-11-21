//! Activity calls, never WebView script evaluation. JNI local references stay
//! inside the UI callback; only owned Rust results cross back to the caller.
pub(crate) mod ime;
pub(crate) mod window;

use dioxus::mobile::wry::{
    prelude::jni::{objects::JObject, JNIEnv},
    WebViewExtAndroid,
};

pub(crate) async fn call<T: Send + 'static>(
    command: impl FnOnce(
            &mut JNIEnv<'_>,
            &JObject<'_>,
        ) -> Result<T, dioxus::mobile::wry::prelude::jni::errors::Error>
        + Send
        + 'static,
) -> Result<T, &'static str> {
    let window = dioxus::prelude::try_consume_context::<dioxus::mobile::DesktopContext>()
        .ok_or("Native window is unavailable.")?;
    let (send, receive) = futures_channel::oneshot::channel();
    window.webview.handle().exec(move |env, activity, _| {
        let result = command(env, activity).map_err(|_| "Native operation failed.");
        if result.is_err() {
            let _ = env.exception_clear();
        }
        let _ = send.send(result);
    });
    receive.await.map_err(|_| "Native window closed.")?
}

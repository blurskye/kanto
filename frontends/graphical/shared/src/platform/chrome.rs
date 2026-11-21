//! Android window chrome and root navigation, called directly from Rust via JNI.

/// Paint the Android window and system bars with the resolved palette colour.
pub(crate) fn paint(hex: &str) {
    #[cfg(all(
        target_os = "android",
        feature = "remote-client",
        not(feature = "server")
    ))]
    {
        let hex = hex.to_owned();
        dioxus::prelude::spawn(async move {
            let _ = super::android::call(move |env, activity| {
                let hex = env.new_string(hex)?;
                env.call_method(
                    activity,
                    "paintChrome",
                    "(Ljava/lang/String;)V",
                    &[(&hex).into()],
                )?;
                Ok(())
            })
            .await;
        });
    }
    // Other platforms have no Android system bars. Their canvas is shared CSS.
    #[cfg(not(all(
        target_os = "android",
        feature = "remote-client",
        not(feature = "server")
    )))]
    let _ = hex;
}

/// Leave the foreground when Android Back reaches the application's root.
pub(crate) fn exit_app() {
    #[cfg(all(
        target_os = "android",
        feature = "remote-client",
        not(feature = "server")
    ))]
    dioxus::prelude::spawn(async move {
        let _ = super::android::call(|env, activity| {
            env.call_method(activity, "moveTaskToBack", "(Z)Z", &[true.into()])?;
            Ok(())
        })
        .await;
    });
}

//! QR recognition is Rust-owned. Android supplies bounded raw camera luminance;
//! no image leaves the device, and decoded text still goes through ticket validation.
const MAX_PIXELS: usize = 1920 * 1080;

fn decode(decoder: &mut quircs::Quirc, frame: &[u8]) -> Result<Option<String>, &'static str> {
    let header = frame.get(..8).ok_or("Invalid camera frame.")?;
    let width = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
    let height = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
    let pixels = width
        .checked_mul(height)
        .filter(|&n| n > 0 && n <= MAX_PIXELS)
        .ok_or("Invalid camera dimensions.")?;
    if frame.len() != pixels + 8 {
        return Err("Invalid camera frame length.");
    }
    Ok(decoder
        .identify(width, height, &frame[8..])
        .filter_map(Result::ok)
        .filter_map(|code| code.decode().ok())
        .filter_map(|data| String::from_utf8(data.payload).ok())
        .find(|text| !text.is_empty()))
}

#[cfg(all(
    target_os = "android",
    feature = "remote-client",
    not(feature = "server")
))]
pub(crate) async fn scan() -> Result<Option<String>, &'static str> {
    use dioxus::mobile::wry::WebViewExtAndroid;
    use std::sync::atomic::{AtomicI64, Ordering};
    struct Stop(Option<Box<dyn FnOnce()>>);
    impl Drop for Stop {
        fn drop(&mut self) {
            if let Some(stop) = self.0.take() {
                stop();
            }
        }
    }
    let context = dioxus::prelude::try_consume_context::<dioxus::mobile::DesktopContext>()
        .ok_or("Camera window is unavailable.")?;
    let handle = context.webview.handle();
    static NEXT: AtomicI64 = AtomicI64::new(1);
    let token = NEXT.fetch_add(1, Ordering::Relaxed);
    // Scope disposal closes the camera even if permission/open is still queued.
    let _stop = Stop(Some(Box::new(move || {
        handle.exec(move |env, activity, _| {
            let _ = env.call_method(activity, "closeQrScanner", "(J)V", &[token.into()]);
            let _ = env.exception_clear();
        })
    })));
    let (vm, source) = super::android::call(move |env, activity| {
        let source = env
            .call_method(
                activity,
                "openQrScanner",
                "(J)Ldev/dioxus/main/QrScanner;",
                &[token.into()],
            )?
            .l()?;
        Ok((env.get_java_vm()?, env.new_global_ref(source)?))
    })
    .await?;
    blocking::unblock(move || {
        let mut env = vm
            .attach_current_thread()
            .map_err(|_| "Camera connection failed.")?;
        let result = (|| {
            let mut decoder = quircs::Quirc::default();
            loop {
                // A fresh JNI local frame per image prevents references accumulating
                // while an unreadable QR remains in view for several minutes.
                let frame = env
                    .with_local_frame(
                        8,
                        |env| -> Result<Vec<u8>, dioxus::mobile::wry::prelude::jni::errors::Error> {
                            let future = env
                                .call_method(
                                    source.as_obj(),
                                    "next",
                                    "()Ljava/util/concurrent/CompletableFuture;",
                                    &[],
                                )?
                                .l()?;
                            let bytes = env
                                .call_method(future, "get", "()Ljava/lang/Object;", &[])?
                                .l()?;
                            let bytes =
                                dioxus::mobile::wry::prelude::jni::objects::JByteArray::from(bytes);
                            env.convert_byte_array(bytes)
                        },
                    )
                    .map_err(|_| "Camera unavailable. Check Camera permission and retry.")?;
                if frame.is_empty() {
                    return Ok(None);
                }
                if let Some(text) = decode(&mut decoder, &frame)? {
                    return Ok(Some(text));
                }
            }
        })();
        if result.is_err() {
            let _ = env.exception_clear();
        }
        result
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actual_qr_pixels_decode_without_a_browser_or_network() {
        let text = "kanto:test-only-qr-ticket";
        let code = qrcodegen::QrCode::encode_text(text, qrcodegen::QrCodeEcc::Medium).unwrap();
        let side = ((code.size() + 8) * 5) as u32;
        let mut frame = Vec::from(side.to_le_bytes());
        frame.extend(side.to_le_bytes());
        for y in 0..side as i32 {
            for x in 0..side as i32 {
                frame.push(if code.get_module(x / 5 - 4, y / 5 - 4) {
                    0
                } else {
                    255
                });
            }
        }
        let mut decoder = quircs::Quirc::default();
        assert_eq!(decode(&mut decoder, &frame), Ok(Some(text.to_owned())));
        assert!(decode(&mut decoder, &[]).is_err());
        frame.pop();
        assert!(decode(&mut decoder, &frame).is_err());
        assert!(decode(&mut decoder, &[255; 8]).is_err());
    }
}

//! Deliberate text insertion through the platform editor, preserving native
//! selection and Undo. The ordinary input event remains the draft writer.
use dioxus::prelude::MountedEvent;
use kanto_client::connection::ClientError;

#[derive(Debug)]
pub(crate) enum InsertError {
    Refused(ClientError),
    Unconfirmed,
}
impl From<ClientError> for InsertError {
    fn from(error: ClientError) -> Self {
        Self::Refused(error)
    }
}

/// Android stays off until its receiver can check the exact DOM editor and its
/// expected text in the same operation that inserts. WebView's InputConnection
/// has no conditional insert; EditorInfo.fieldId is optional Android View
/// metadata, not a DOM identity contract. Reading extracted text before
/// commitText (even inside beginBatchEdit) cannot bind the edit to that DOM state.
/// Dioxus 0.7.10's mounted API supplies focus/geometry, not a text transaction.
pub(crate) fn supported() -> bool {
    cfg!(any(
        target_arch = "wasm32",
        all(
            target_os = "linux",
            feature = "webview",
            not(feature = "server")
        )
    ))
}

/// Shown beside the disabled Insert control on platforms without a bound target.
pub(crate) fn support_reason() -> &'static str {
    if cfg!(target_os = "android") {
        "Insert isn't available on Android. Copy the text and paste it instead."
    } else {
        "Insert is not available on this platform yet."
    }
}

/// The caller has focused its retained composer editor and checked its owner.
/// `dom_id` is that editor's stable DOM id. Each native receiver verifies the
/// same element again in the same turn as the insert, so the text cannot land in
/// another field. Do not write the value attribute or replace the buffer to imitate
/// an input event. `Ok` means the editor took the text; the draft's input event
/// confirms it. Only a confirmed refusal permits another insertion attempt.
pub(crate) async fn insert(
    editor: MountedEvent,
    dom_id: String,
    expected: String,
    text: String,
) -> Result<(), InsertError> {
    if text.is_empty() || text.len() > 1024 * 1024 || text.contains('\0') {
        return Err(ClientError::InvalidRequest.into());
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = dom_id;
        return insert_in_browser(&editor, &expected, &text);
    }
    #[cfg(all(target_os = "linux", feature = "webview", not(feature = "server")))]
    {
        let _ = editor;
        return insert_in_webkit(dom_id, expected, text).await;
    }
    #[cfg(not(any(
        target_arch = "wasm32",
        all(target_os = "linux", feature = "webview", not(feature = "server"))
    )))]
    {
        let _ = (editor, dom_id, expected);
        Err(ClientError::Incompatible.into())
    }
}

/// Browser builds insert only into the retained textarea. Its handle and the
/// focused element are compared in this synchronous turn, before execCommand, so
/// a field that took focus after the caller's check cannot receive the text.
#[cfg(target_arch = "wasm32")]
fn insert_in_browser(editor: &MountedEvent, expected: &str, text: &str) -> Result<(), InsertError> {
    use dioxus::web::WebEventExt;
    use wasm_bindgen::JsCast;
    let target = editor.try_as_web_event().ok_or(ClientError::StaleContext)?;
    let document = web_sys::window()
        .and_then(|window| window.document())
        .ok_or(ClientError::Incompatible)?;
    let focused = document.active_element().ok_or(ClientError::StaleContext)?;
    let target_node: &web_sys::Node = &target;
    if !focused.is_same_node(Some(target_node)) {
        return Err(ClientError::StaleContext.into());
    }
    let textarea = target
        .dyn_ref::<web_sys::HtmlTextAreaElement>()
        .ok_or(ClientError::StaleContext)?;
    if textarea.disabled() || textarea.read_only() || textarea.value() != expected {
        return Err(ClientError::InvalidRequest.into());
    }
    let document = document
        .dyn_into::<web_sys::HtmlDocument>()
        .map_err(|_| ClientError::Incompatible)?;
    document
        .exec_command_with_show_ui_and_value("insertText", false, text)
        .map_err(|_| InsertError::Unconfirmed)
        .and_then(|inserted| {
            inserted
                .then_some(())
                .ok_or(ClientError::InvalidRequest.into())
        })
}

/// WebKitGTK inserts only into the textarea the web process finds focused with
/// this exact DOM id, and replies with what happened. The host never focuses
/// anything itself.
#[cfg(all(target_os = "linux", feature = "webview", not(feature = "server")))]
async fn insert_in_webkit(
    dom_id: String,
    expected: String,
    text: String,
) -> Result<(), InsertError> {
    use dioxus_desktop::wry::WebViewExtUnix;
    use kanto_webkit_extension::protocol::{is_valid_request, InsertOutcome, INSERT_TEXT_MESSAGE};
    use webkit2gtk::{glib::ToVariant, UserMessageExt, WebViewExt};
    if !is_valid_request(&dom_id, &expected, &text) {
        return Err(ClientError::InvalidRequest.into());
    }
    let window = dioxus::prelude::try_consume_context::<dioxus_desktop::DesktopContext>()
        .ok_or(ClientError::Incompatible)?;
    let parameters = (dom_id.as_str(), expected.as_str(), text.as_str()).to_variant();
    let message = webkit2gtk::UserMessage::new(INSERT_TEXT_MESSAGE, Some(&parameters));
    let reply = window
        .webview
        .webview()
        .send_message_to_page_future(&message)
        .await
        .map_err(|_| InsertError::Unconfirmed)?;
    let outcome = reply
        .parameters()
        .as_ref()
        .and_then(|value| value.str())
        .and_then(InsertOutcome::from_wire)
        .ok_or(InsertError::Unconfirmed)?;
    match outcome {
        InsertOutcome::Inserted => Ok(()),
        InsertOutcome::NotFocused => Err(ClientError::StaleContext.into()),
        InsertOutcome::Refused => Err(ClientError::InvalidRequest.into()),
        InsertOutcome::Unconfirmed => Err(InsertError::Unconfirmed),
    }
}

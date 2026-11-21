//! Receiver side of the insert request. The identity check and the insertion run
//! in one synchronous call on the web process's main thread, so the element that
//! passes the check is the element that receives the text.

use crate::{
    ffi::{self, GlibString, Object, Variant, G_TYPE_BOOLEAN, G_TYPE_NONE, G_TYPE_STRING},
    protocol::{self, InsertOutcome},
};
use std::ffi::{c_int, c_void, CStr, CString};

/// Reads the request payload `(editor_id, expected_value, text)`.
///
/// # Safety
/// `parameters` must be null or the GVariant of a live user message.
pub(crate) unsafe fn decode_request(parameters: *mut c_void) -> Option<(String, String, String)> {
    if parameters.is_null()
        || ffi::g_variant_is_of_type(parameters, b"(sss)\0".as_ptr().cast()) == 0
    {
        return None;
    }
    let editor_id = tuple_string(parameters, 0)?;
    let expected = tuple_string(parameters, 1)?;
    let text = tuple_string(parameters, 2)?;
    protocol::is_valid_request(&editor_id, &expected, &text).then_some((editor_id, expected, text))
}

/// One string member of the request tuple, copied out of GLib memory.
unsafe fn tuple_string(tuple: *mut c_void, index: usize) -> Option<String> {
    let child = Variant::from_full(ffi::g_variant_get_child_value(tuple, index))?;
    let mut length = 0;
    let text = ffi::g_variant_get_string(child.as_ptr(), &mut length);
    if text.is_null() {
        return None;
    }
    // GVariant strings are UTF-8 with an explicit length.
    let bytes = std::slice::from_raw_parts(text.cast::<u8>(), length);
    std::str::from_utf8(bytes).ok().map(str::to_owned)
}

/// Inserts `text` into the editor `editor_id`, but only while that editor is the
/// focused element. `page` is the WebKitWebPage that received the request.
///
/// # Safety
/// `page` must be the live WebKitWebPage whose `user-message-received` is running.
pub(crate) unsafe fn insert_into_focused_editor(
    page: *mut c_void,
    editor_id: &str,
    expected: &str,
    text: &str,
) -> InsertOutcome {
    let Ok(text) = CString::new(text) else {
        return InsertOutcome::Refused;
    };
    let Some(context) = main_frame_context(page) else {
        return InsertOutcome::Refused;
    };
    insert_if_focused(context.as_ptr(), editor_id, expected, &text)
        .unwrap_or(InsertOutcome::Refused)
}

/// The main-world JavaScript context of the page's main frame. The context is
/// `transfer full`; the returned wrapper releases it.
unsafe fn main_frame_context(page: *mut c_void) -> Option<Object> {
    let frame = ffi::webkit_web_page_get_main_frame(page);
    if frame.is_null() {
        return None;
    }
    let world = ffi::webkit_script_world_get_default();
    Object::from_full(ffi::webkit_frame_get_js_context_for_script_world(
        frame, world,
    ))
}

/// Checks the focused element, then inserts through `document.execCommand`. A
/// JavaScript exception during the check counts as refused, never as a guess.
unsafe fn insert_if_focused(
    context: *mut c_void,
    editor_id: &str,
    expected: &str,
    text: &CStr,
) -> Option<InsertOutcome> {
    let document = Object::from_full(ffi::jsc_context_get_value(context, c"document".as_ptr()))?;
    let active = Object::from_full(ffi::jsc_value_object_get_property(
        document.as_ptr(),
        c"activeElement".as_ptr(),
    ))?;
    check_exception(context)?;
    if ffi::jsc_value_is_null(active.as_ptr()) != 0
        || ffi::jsc_value_is_undefined(active.as_ptr()) != 0
    {
        return Some(InsertOutcome::NotFocused);
    }
    let element = active.as_ptr();
    if string_property(context, element, c"id")? != editor_id {
        return Some(InsertOutcome::NotFocused);
    }
    if string_property(context, element, c"tagName")? != "TEXTAREA" {
        return Some(InsertOutcome::Refused);
    }
    // User input can reach the web process before its input event reaches Rust.
    // Refuse the stale edit rather than insert into that newer draft.
    if string_property(context, element, c"value")? != expected {
        return Some(InsertOutcome::Refused);
    }
    if bool_property(context, element, c"disabled")?
        || bool_property(context, element, c"readOnly")?
    {
        return Some(InsertOutcome::Refused);
    }
    // document.execCommand("insertText", false, text): the page's own edit command,
    // so Undo and the selection are the textarea's.
    let result = Object::from_full(ffi::jsc_value_object_invoke_method(
        document.as_ptr(),
        c"execCommand".as_ptr(),
        G_TYPE_STRING,
        c"insertText".as_ptr(),
        G_TYPE_BOOLEAN,
        0 as c_int,
        G_TYPE_STRING,
        text.as_ptr(),
        G_TYPE_NONE,
    ));
    let Some(result) = result else {
        return Some(InsertOutcome::Unconfirmed);
    };
    if check_exception(context).is_none() {
        return Some(InsertOutcome::Unconfirmed);
    }
    let inserted = ffi::jsc_value_to_boolean(result.as_ptr()) != 0;
    Some(if inserted {
        InsertOutcome::Inserted
    } else {
        InsertOutcome::Refused
    })
}

/// Clears an exception left by the last JSC call and reports it as a failure.
unsafe fn check_exception(context: *mut c_void) -> Option<()> {
    if ffi::jsc_context_get_exception(context).is_null() {
        return Some(());
    }
    ffi::jsc_context_clear_exception(context);
    None
}

unsafe fn string_property(
    context: *mut c_void,
    object: *mut c_void,
    name: &CStr,
) -> Option<String> {
    let value = Object::from_full(ffi::jsc_value_object_get_property(object, name.as_ptr()))?;
    check_exception(context)?;
    let text = GlibString::from_full(ffi::jsc_value_to_string(value.as_ptr()))?;
    text.as_str().map(str::to_owned)
}

unsafe fn bool_property(context: *mut c_void, object: *mut c_void, name: &CStr) -> Option<bool> {
    let value = Object::from_full(ffi::jsc_value_object_get_property(object, name.as_ptr()))?;
    check_exception(context)?;
    Some(ffi::jsc_value_to_boolean(value.as_ptr()) != 0)
}

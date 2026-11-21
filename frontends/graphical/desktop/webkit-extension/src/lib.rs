//! WebKitGTK web process extension for the composer's native text insertion.
//!
//! WebKit loads the built `libkanto_webkit_extension.so` from the directory the
//! desktop shell configures (`dioxus_desktop::Config::with_extensions_path`) and
//! calls `webkit_web_extension_initialize` in each web process. Each page then
//! answers `INSERT_TEXT_MESSAGE` requests from the host. Linux only.
#![cfg(target_os = "linux")]

pub mod protocol;

mod ffi;
mod insert;

use ffi::{Object, Variant};
use protocol::InsertOutcome;
use std::ffi::{c_int, c_void, CStr, CString};
use std::ptr::null_mut;

const FALSE: c_int = 0;
const TRUE: c_int = 1;

/// WebKit's entry point for a web extension. It runs once per web process.
///
/// # Safety
/// WebKitGTK calls this with its live `WebKitWebExtension`.
#[no_mangle]
pub unsafe extern "C" fn webkit_web_extension_initialize(extension: *mut c_void) {
    let on_page: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) = on_page_created;
    connect(extension, c"page-created", on_page as *const c_void);
}

unsafe fn connect(instance: *mut c_void, signal: &CStr, handler: *const c_void) {
    ffi::g_signal_connect_data(
        instance,
        signal.as_ptr(),
        handler,
        null_mut(),
        std::ptr::null(),
        0,
    );
}

/// `WebKitWebExtension::page-created(extension, page, user_data)`.
unsafe extern "C" fn on_page_created(
    _extension: *mut c_void,
    page: *mut c_void,
    _user_data: *mut c_void,
) {
    let on_message: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> c_int =
        on_user_message_received;
    connect(page, c"user-message-received", on_message as *const c_void);
}

/// `WebKitWebPage::user-message-received(page, message, user_data) -> gboolean`.
/// Answers only the insert request. Other messages stay unhandled.
unsafe extern "C" fn on_user_message_received(
    page: *mut c_void,
    message: *mut c_void,
    _user_data: *mut c_void,
) -> c_int {
    if message.is_null() || !is_insert_request(message) {
        return FALSE;
    }
    let outcome = match insert::decode_request(ffi::webkit_user_message_get_parameters(message)) {
        Some((editor_id, expected, text)) => {
            insert::insert_into_focused_editor(page, &editor_id, &expected, &text)
        }
        None => InsertOutcome::Refused,
    };
    send_reply(message, outcome);
    TRUE
}

unsafe fn is_insert_request(message: *mut c_void) -> bool {
    let name = ffi::webkit_user_message_get_name(message);
    !name.is_null() && CStr::from_ptr(name).to_bytes() == protocol::INSERT_TEXT_MESSAGE.as_bytes()
}

/// Always answers, so the host never waits on a request this side dropped.
unsafe fn send_reply(message: *mut c_void, outcome: InsertOutcome) {
    let name = CString::new(protocol::INSERT_TEXT_MESSAGE).unwrap_or_default();
    let word = CString::new(outcome.as_wire()).unwrap_or_default();
    // GLib copies the string. ref_sink turns the floating GVariant into one
    // reference that this function releases after the reply is built.
    let parameters = Variant::from_full(ffi::g_variant_ref_sink(ffi::g_variant_new_string(
        word.as_ptr(),
    )));
    let reply = ffi::webkit_user_message_new(
        name.as_ptr(),
        parameters.as_ref().map_or(null_mut(), Variant::as_ptr),
    );
    let reply = if reply.is_null() {
        None
    } else {
        Object::from_full(ffi::g_object_ref_sink(reply))
    };
    if let Some(reply) = reply {
        ffi::webkit_user_message_send_reply(message, reply.as_ptr());
    }
}

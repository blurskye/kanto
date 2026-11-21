//! The WebKitGTK, JavaScriptCore and GLib functions this extension calls.
//! Each declaration matches WebKit's GLib API sources (`WebKitWebPage`,
//! `WebKitFrame`, `WebKitScriptWorld`, `WebKitUserMessage`, `JSCValue`,
//! `JSCContext`). Comments give the ownership WebKit documents for the return
//! value. Nothing here evaluates JavaScript: the receiver reads properties and
//! invokes one method.

use std::ffi::{c_char, c_int, c_ulong, c_void, CStr};
use std::ptr::NonNull;

/// GLib's `GType`. Fundamental types are `n << 2` (`G_TYPE_MAKE_FUNDAMENTAL`).
pub type GType = usize;
pub const G_TYPE_NONE: GType = 1 << 2;
pub const G_TYPE_BOOLEAN: GType = 5 << 2;
pub const G_TYPE_STRING: GType = 16 << 2;

#[link(name = "gobject-2.0")]
extern "C" {
    pub fn g_signal_connect_data(
        instance: *mut c_void,
        detailed_signal: *const c_char,
        c_handler: *const c_void,
        data: *mut c_void,
        destroy_data: *const c_void,
        connect_flags: c_int,
    ) -> c_ulong;
    pub fn g_object_unref(object: *mut c_void);
    pub fn g_object_ref_sink(object: *mut c_void) -> *mut c_void;
}

#[link(name = "glib-2.0")]
extern "C" {
    pub fn g_free(mem: *mut c_void);
    /// Returns a floating GVariant.
    pub fn g_variant_new_string(string: *const c_char) -> *mut c_void;
    /// Turns a floating GVariant into one owned reference.
    pub fn g_variant_ref_sink(value: *mut c_void) -> *mut c_void;
    pub fn g_variant_unref(value: *mut c_void);
    pub fn g_variant_is_of_type(value: *mut c_void, variant_type: *const c_void) -> c_int;
    /// `transfer full`.
    pub fn g_variant_get_child_value(value: *mut c_void, index: usize) -> *mut c_void;
    /// The string is owned by `value`.
    pub fn g_variant_get_string(value: *mut c_void, length: *mut usize) -> *const c_char;
}

#[link(name = "webkit2gtk-4.1")]
extern "C" {
    /// Still exported by WebKitGTK, marked deprecated upstream. `transfer none`.
    pub fn webkit_web_page_get_main_frame(web_page: *mut c_void) -> *mut c_void;
    /// `transfer full`: the caller releases the JSCContext.
    pub fn webkit_frame_get_js_context_for_script_world(
        frame: *mut c_void,
        world: *mut c_void,
    ) -> *mut c_void;
    /// `transfer none`.
    pub fn webkit_script_world_get_default() -> *mut c_void;
    pub fn webkit_user_message_get_name(message: *mut c_void) -> *const c_char;
    /// GVariant, `transfer none`.
    pub fn webkit_user_message_get_parameters(message: *mut c_void) -> *mut c_void;
    /// A floating GInitiallyUnowned reference. Sink it before keeping an owned
    /// wrapper, because send_reply otherwise consumes the floating reference.
    pub fn webkit_user_message_new(name: *const c_char, parameters: *mut c_void) -> *mut c_void;
    pub fn webkit_user_message_send_reply(message: *mut c_void, reply: *mut c_void);
}

#[link(name = "javascriptcoregtk-4.1")]
extern "C" {
    /// `transfer full`: a global such as `document`.
    pub fn jsc_context_get_value(context: *mut c_void, name: *const c_char) -> *mut c_void;
    /// The unhandled exception, `transfer none`, or null.
    pub fn jsc_context_get_exception(context: *mut c_void) -> *mut c_void;
    pub fn jsc_context_clear_exception(context: *mut c_void);
    /// `transfer full`.
    pub fn jsc_value_object_get_property(value: *mut c_void, name: *const c_char) -> *mut c_void;
    /// Variadic: the first parameter's type, its value, then optional
    /// type/value pairs, closed by `G_TYPE_NONE`. `transfer full`. A thrown
    /// exception is recorded on the context.
    pub fn jsc_value_object_invoke_method(
        value: *mut c_void,
        name: *const c_char,
        first_parameter_type: GType,
        ...
    ) -> *mut c_void;
    pub fn jsc_value_is_null(value: *mut c_void) -> c_int;
    pub fn jsc_value_is_undefined(value: *mut c_void) -> c_int;
    /// `transfer full`: a NUL-terminated string.
    pub fn jsc_value_to_string(value: *mut c_void) -> *mut c_char;
    pub fn jsc_value_to_boolean(value: *mut c_void) -> c_int;
}

/// A GObject reference (JSCContext, JSCValue, WebKitUserMessage), released on drop.
pub struct Object(NonNull<c_void>);

impl Object {
    /// Takes a `transfer full` pointer. Null means WebKit returned nothing.
    ///
    /// # Safety
    /// `ptr` must be null or a GObject reference that the caller owns.
    pub unsafe fn from_full(ptr: *mut c_void) -> Option<Self> {
        NonNull::new(ptr).map(Self)
    }

    pub fn as_ptr(&self) -> *mut c_void {
        self.0.as_ptr()
    }
}

impl Drop for Object {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns one reference and releases it once.
        unsafe { g_object_unref(self.0.as_ptr()) }
    }
}

/// A GVariant reference, released on drop.
pub struct Variant(NonNull<c_void>);

impl Variant {
    /// Takes ownership of one GVariant reference. Null becomes `None`.
    ///
    /// # Safety
    /// `ptr` must be null or a non-floating GVariant reference the caller owns.
    pub unsafe fn from_full(ptr: *mut c_void) -> Option<Self> {
        NonNull::new(ptr).map(Self)
    }

    pub fn as_ptr(&self) -> *mut c_void {
        self.0.as_ptr()
    }
}

impl Drop for Variant {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns one reference and releases it once.
        unsafe { g_variant_unref(self.0.as_ptr()) }
    }
}

/// A `transfer full` C string, released with `g_free`.
pub struct GlibString(NonNull<c_char>);

impl GlibString {
    /// # Safety
    /// `ptr` must be null or a NUL-terminated string the caller owns.
    pub unsafe fn from_full(ptr: *mut c_char) -> Option<Self> {
        NonNull::new(ptr).map(Self)
    }

    /// The text, or `None` when it is not valid UTF-8.
    pub fn as_str(&self) -> Option<&str> {
        // SAFETY: `from_full` took a NUL-terminated string that lives as long as `self`.
        unsafe { CStr::from_ptr(self.0.as_ptr()) }.to_str().ok()
    }
}

impl Drop for GlibString {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns the allocation and frees it once.
        unsafe { g_free(self.0.as_ptr().cast()) }
    }
}

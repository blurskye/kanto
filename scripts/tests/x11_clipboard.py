"""Read the X11 CLIPBOARD selection directly; no xclip/desktop dependency.

The native fixture talks to the X server it owns with ctypes. Host clipboard
commands may be wrappers for a different desktop session. This reads
the real OS selection set by the WebView's Copy control: no application DOM,
script or eval is involved.
"""
import ctypes
import ctypes.util
import glob
import time


def _load_x11():
    candidates = [ctypes.util.find_library('X11')]
    candidates += sorted(glob.glob('/nix/store/*-libx11-*/lib/libX11.so.6'))
    for candidate in candidates:
        if candidate:
            return ctypes.CDLL(candidate)
    raise RuntimeError('libX11 is not available to read the OS clipboard')


def read_utf8_clipboard(timeout=5.0, display_name=None):
    """Return the CLIPBOARD selection as UTF-8 text, or '' when absent."""
    x11 = _load_x11()
    x11.XOpenDisplay.argtypes = [ctypes.c_char_p]
    x11.XOpenDisplay.restype = ctypes.c_void_p
    x11.XInternAtom.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_int]
    x11.XInternAtom.restype = ctypes.c_ulong
    x11.XDefaultRootWindow.argtypes = [ctypes.c_void_p]
    x11.XDefaultRootWindow.restype = ctypes.c_ulong
    x11.XCreateSimpleWindow.argtypes = [ctypes.c_void_p, ctypes.c_ulong] + [ctypes.c_int] * 3 \
        + [ctypes.c_uint, ctypes.c_uint, ctypes.c_ulong, ctypes.c_ulong]
    x11.XCreateSimpleWindow.restype = ctypes.c_ulong
    x11.XGetSelectionOwner.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
    x11.XGetSelectionOwner.restype = ctypes.c_ulong
    x11.XConvertSelection.argtypes = [ctypes.c_void_p] + [ctypes.c_ulong] * 5
    x11.XConvertSelection.restype = ctypes.c_int
    x11.XFlush.argtypes = [ctypes.c_void_p]
    x11.XFlush.restype = ctypes.c_int
    x11.XGetWindowProperty.argtypes = [
        ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_long, ctypes.c_long,
        ctypes.c_int, ctypes.c_ulong,
        ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.c_int),
        ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.c_ulong),
        ctypes.POINTER(ctypes.POINTER(ctypes.c_ubyte)),
    ]
    x11.XGetWindowProperty.restype = ctypes.c_int
    x11.XFree.argtypes = [ctypes.c_void_p]
    x11.XFree.restype = ctypes.c_int
    x11.XCloseDisplay.argtypes = [ctypes.c_void_p]
    x11.XCloseDisplay.restype = ctypes.c_int

    display = x11.XOpenDisplay(display_name.encode() if display_name else None)
    assert display, 'DISPLAY is not reachable for the OS clipboard check'
    try:
        clipboard = x11.XInternAtom(display, b'CLIPBOARD', 0)
        utf8 = x11.XInternAtom(display, b'UTF8_STRING', 0)
        target = x11.XInternAtom(display, b'KANTO_NATIVE_APP_CLIP', 0)
        if x11.XGetSelectionOwner(display, clipboard) == 0:
            return ''
        window = x11.XCreateSimpleWindow(display, x11.XDefaultRootWindow(display),
                                         0, 0, 1, 1, 0, 0, 0)
        assert window, 'could not create the clipboard reader window'
        x11.XConvertSelection(display, clipboard, utf8, target, window, 0)
        x11.XFlush(display)
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            actual_type = ctypes.c_ulong()
            actual_format = ctypes.c_int()
            items = ctypes.c_ulong()
            after = ctypes.c_ulong()
            data = ctypes.POINTER(ctypes.c_ubyte)()
            status = x11.XGetWindowProperty(
                display, window, target, 0, 0x1FFFFF, 0, 0,
                ctypes.byref(actual_type), ctypes.byref(actual_format),
                ctypes.byref(items), ctypes.byref(after), ctypes.byref(data))
            if status == 0 and actual_type.value != 0 and items.value:
                try:
                    raw = bytes(bytearray(data[:items.value])) if data else b''
                finally:
                    if data:
                        x11.XFree(data)
                if actual_format.value == 8:
                    return raw.decode('utf-8', 'replace')
                return ''
            if data:
                x11.XFree(data)
            time.sleep(0.05)
        return ''
    finally:
        x11.XCloseDisplay(display)

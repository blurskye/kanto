# Kanto patches to dioxus-desktop 0.7.10

Vendored from crates.io dioxus-desktop 0.7.10 (upstream checksum
`236deb81f1a04de704fb80cf7838c65607441c76914de2e036709540c540a39d`), with the
changes below. Dependency versions, renderer features, JavaScript and event
behavior are otherwise unchanged.

## Android asset request lifetime fix (`src/assets.rs`)

Phone crash logs on 2026-09-25 identify `AssetHandlerRegistry::remove_handler`
(`RefCell already borrowed`) during video Player cleanup. Request workers borrowed
the map before waiting for the Android VDOM lock; component teardown then needed
a mutable borrow. The map also used Rc across Android request workers.

- Use Arc/Mutex for registry ownership/access.
- Acquire the Android VDOM lock before looking up a callback.
- Copy the callback and release the map guard before invoking application code.
- If a handler disappears between route lookup and dispatch, reply 404 rather
  than abandoning the responder.

`scripts/check-native-media.sh` executes this production registry through a small
callback/responder test boundary, including deterministic blocked-request/removal
and reentrant removal. Physical Android playback/lifecycle checks remain required.

## WebKitGTK web extension directory (`src/config.rs`, `src/webview.rs`)

`Config::with_extensions_path` passes a directory to wry's
`WebViewBuilderExtUnix::with_extensions_path`, which wry already provided and which
applies `webkit_web_context_set_web_extensions_directory` when the window's
WebKit context is created. The Linux composer uses it to load
`kanto-webkit-extension` into the WebKit web process for native text insertion.

- The option exists only where the Unix (WebKitGTK) branch builds the webview;
  Windows, macOS, iOS and Android do not compile it.
- `webview.rs` takes the directory from `Config` and applies it immediately before
  `build_gtk`. Nothing else in the window or context setup changed.
- wry is vendored unchanged.

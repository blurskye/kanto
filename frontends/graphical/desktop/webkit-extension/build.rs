//! Link search paths for the WebKitGTK and JavaScriptCore libraries this extension
//! links against. Build-script link paths belong to the package that emits them, so
//! the desktop package's `scripts/native-build.rs` does not cover this cdylib.
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=PKG_CONFIG_PATH");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux") {
        return;
    }
    for library in [
        "webkit2gtk-4.1",
        "javascriptcoregtk-4.1",
        "glib-2.0",
        "gobject-2.0",
    ] {
        let output = Command::new("pkg-config")
            .args(["--variable=libdir", library])
            .output()
            .expect("Linux native builds require pkg-config on PATH");
        assert!(
            output.status.success(),
            "Linux native builds require {library} development metadata in PKG_CONFIG_PATH"
        );
        let directory =
            String::from_utf8(output.stdout).expect("Native library path must be UTF-8");
        println!("cargo:rustc-link-search=native={}", directory.trim());
    }
}

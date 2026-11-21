//! Native libraries loaded at runtime must remain discoverable in installed builds.
//! In particular, Fontique silently returns no system fonts if Fontconfig cannot load.
use std::{env, process::Command};

fn main() {
    println!("cargo:rerun-if-env-changed=PKG_CONFIG_PATH");
    println!("cargo:rerun-if-env-changed=PKG_CONFIG_LIBDIR");
    println!("cargo:rerun-if-env-changed=PKG_CONFIG_SYSROOT_DIR");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        write_android_launcher_icon();
        return;
    }
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux") {
        return;
    }
    let libraries: &[&str] = if env::var_os("CARGO_FEATURE_WEBVIEW").is_some() {
        &[
            "fontconfig",
            "gtk+-3.0",
            "webkit2gtk-4.1",
            "javascriptcoregtk-4.1",
            "libsoup-3.0",
            "libxdo",
        ]
    } else {
        return;
    };
    for &library in libraries {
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
        let directory = directory.trim();
        assert!(
            std::path::Path::new(directory).is_absolute() && !directory.contains(['\n', '\r', ',']),
            "Invalid {library} library directory"
        );
        println!("cargo:rustc-link-search=native={directory}");
        println!("cargo:rustc-link-arg=-Wl,-rpath,{directory}");
    }
}

/// Android launchers show the adaptive icon (`mipmap-anydpi-v26/ic_launcher.xml`),
/// and the Dioxus CLI template only replaces the legacy raster mipmaps when
/// `[android] icon` is configured. Rewrite the adaptive foreground/background
/// drawables of the generated Gradle project so the Kanto mark is what ships.
/// dx copies the template before cargo runs and invokes Gradle afterwards, so
/// this build step is the last writer.
fn write_android_launcher_icon() {
    // No input file changes between builds; rerun every time so a clean
    // target/dx regeneration is patched as well.
    println!("cargo:rerun-if-changed=android/icon-always-rerun");
    let manifest = std::path::PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let Some(workspace) = workspace_root(&manifest) else {
        return;
    };
    let player = manifest.join("android/VideoPlayer.kt");
    println!("cargo:rerun-if-changed=android/VideoPlayer.kt");
    println!("cargo:rerun-if-changed=android/VideoSource.kt");
    println!("cargo:rerun-if-changed=android/VideoMotion.kt");
    println!("cargo:rerun-if-changed=android/WindowEvents.kt");
    println!("cargo:rerun-if-changed=android/AudioFocusEvents.kt");
    println!("cargo:rerun-if-changed=android/QrScanner.kt");
    println!("cargo:rerun-if-changed=android/NotificationBridge.kt");
    println!("cargo:rerun-if-changed=android/AttachmentClipboard.kt");
    let dx = workspace.join("target").join("dx");
    let Ok(apps) = std::fs::read_dir(&dx) else {
        return;
    };
    for app in apps.flatten() {
        let Ok(profiles) = std::fs::read_dir(app.path()) else {
            continue;
        };
        for profile in profiles.flatten() {
            let res = profile.path().join("android/app/app/src/main/res");
            if !res.is_dir() {
                continue;
            }
            if player.is_file() {
                let kotlin = res
                    .parent()
                    .expect("Android main source")
                    .join("kotlin/dev/dioxus/main");
                std::fs::create_dir_all(&kotlin).expect("Android Kotlin source directory");
                for name in [
                    "VideoPlayer.kt",
                    "VideoSource.kt",
                    "VideoMotion.kt",
                    "WindowEvents.kt",
                    "AudioFocusEvents.kt",
                    "NotificationBridge.kt",
                    "QrScanner.kt",
                    "AttachmentClipboard.kt",
                ] {
                    std::fs::copy(manifest.join("android").join(name), kotlin.join(name))
                        .expect("Native video platform adapter");
                }
            }
            let drawable = res.join("drawable");
            let drawable_v24 = res.join("drawable-v24");
            let _ = std::fs::create_dir_all(&drawable);
            let _ = std::fs::create_dir_all(&drawable_v24);
            let _ = std::fs::write(
                drawable.join("ic_launcher_background.xml"),
                ANDROID_ICON_BACKGROUND,
            );
            let _ = std::fs::write(
                drawable_v24.join("ic_launcher_foreground.xml"),
                ANDROID_ICON_FOREGROUND,
            );
        }
    }
}

/// Locate the Cargo workspace root by walking up from a package manifest.
/// Package nesting is an ownership choice, not a fixed number of directories.
fn workspace_root(manifest: &std::path::Path) -> Option<std::path::PathBuf> {
    let mut directory = manifest.parent()?;
    loop {
        let cargo = directory.join("Cargo.toml");
        if let Ok(contents) = std::fs::read_to_string(&cargo) {
            if contents.lines().any(|line| line.trim() == "[workspace]") {
                return Some(directory.to_path_buf());
            }
        }
        directory = directory.parent()?;
    }
}

const ANDROID_ICON_BACKGROUND: &str = r##"<?xml version="1.0" encoding="utf-8"?>
<vector xmlns:android="http://schemas.android.com/apk/res/android"
    android:width="108dp"
    android:height="108dp"
    android:viewportWidth="108"
    android:viewportHeight="108">
    <path android:fillColor="#181818" android:pathData="M0,0h108v108h-108z" />
</vector>
"##;

const ANDROID_ICON_FOREGROUND: &str = r##"<?xml version="1.0" encoding="utf-8"?>
<vector xmlns:android="http://schemas.android.com/apk/res/android"
    android:width="108dp"
    android:height="108dp"
    android:viewportWidth="108"
    android:viewportHeight="108">
    <group android:translateX="23" android:translateY="23" android:scaleX="0.62" android:scaleY="0.62">
        <path android:fillColor="#FFFFFF" android:pathData="M16 14C16 10 20 8 24 11L43 23V77L24 89C20 92 16 90 16 86Z" />
        <path android:fillColor="#FFFFFF" android:pathData="M46 45 80 15C85 11 89 14 89 19V38C89 42 87 44 84 46L61 59Z" />
        <path android:fillColor="#FFFFFF" android:pathData="M47 56 82 84C87 88 88 92 85 96C82 99 78 97 75 95L45 68C41 64 42 60 47 56Z" />
    </group>
</vector>
"##;

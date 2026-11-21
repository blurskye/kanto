#!/usr/bin/env bash
# Builds the release APK inside the flutter builder shell, from the kanto directory:
#   scripts/builder flutter --artifact frontends/native/mobile/build/app/outputs/flutter-apk/app-release.apk -- bash frontends/native/mobile/tool/build-apk.sh
set -euo pipefail
kanto=$(cd "$(dirname "${BASH_SOURCE[0]}")/../../../.." && pwd)
app="$kanto/frontends/native/mobile"
jni="$app/android/app/src/main/jniLibs"
# Gradle and Android state live in the target directory, as frontends/graphical/mobile/README.md describes.
export GRADLE_USER_HOME="$kanto/target/gradle"
export ANDROID_USER_HOME="$kanto/target/android-user"
mkdir -p "$GRADLE_USER_HOME" "$ANDROID_USER_HOME"

cd "$app"
flutter pub get
# Setting CARGO_MANIFEST_DIR to the bridge crate makes the codegen read its sources
# directly instead of running cargo-expand, which would rebuild every dependency.
CARGO_MANIFEST_DIR="$(cd "$app/../mobile_bridge" && pwd)" flutter_rust_bridge_codegen generate

# The bridge library for the phone (arm64) and the x86_64 emulator, in the
# release profile the Android shells already use.
cd "$kanto"
cargo build --profile android-release -p kanto-mobile-bridge --target aarch64-linux-android
cargo build --profile android-release -p kanto-mobile-bridge --target x86_64-linux-android
for pair in arm64-v8a:aarch64-linux-android x86_64:x86_64-linux-android; do
  abi=${pair%%:*}
  triple=${pair#*:}
  mkdir -p "$jni/$abi"
  cp "$kanto/target/$triple/android-release/libkanto_mobile_bridge.so" "$jni/$abi/"
done

cd "$app"
flutter build apk --release
ls -la build/app/outputs/flutter-apk/app-release.apk

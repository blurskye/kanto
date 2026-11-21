#!/usr/bin/env bash
# Private DX bundle/session; never overwrite a running frontend's assets.
set -euo pipefail
cd "$(dirname "$0")/.."
[[ $# -ge 1 && $# -le 2 ]] || { echo 'Usage: build-isolated-ui.sh browser|linux [--release]' >&2; exit 2; }
mode=debug
args=()
if [[ ${2:-} == --release ]]; then mode=release; args+=(--release);
elif [[ $# == 2 ]]; then echo 'Expected --release.' >&2; exit 2; fi
case "$1" in
  browser) package=kanto-web; platform=web; renderer=web; feature=web; fullstack=true ;;
  linux) package=kanto-desktop; platform=linux; renderer=webview; feature=webview; fullstack=false ;;
  *) echo 'Usage: build-isolated-ui.sh browser|linux [--release]' >&2; exit 2 ;;
esac
# A renderer switch must not ship the old application script bridges.
python3 -B scripts/check-rust-ui.py >&2
dx=${KANTO_DX:-dx}
required=$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml", "rb"))["workspace"]["dependencies"]["dioxus"]["version"].removeprefix("="))')
installed=$("$dx" --version | awk '{print $2}')
[[ "$installed" == "$required" ]] || { echo "Use Dioxus CLI $required (found $installed); set KANTO_DX to its executable." >&2; exit 1; }
cache=$(cargo metadata --locked --offline --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
out=$(mktemp -d /tmp/kanto-client-build.XXXXXX)
mkdir "$out/target"
for directory in debug release desktop-dev server-dev wasm-dev x86_64-unknown-linux-gnu wasm32-unknown-unknown; do
  mkdir -p "$cache/$directory"
  ln -s "$cache/$directory" "$out/target/$directory"
done
export CARGO_TARGET_DIR="$out/target"
features=()
if [[ "$platform" != web ]]; then features=(--features "$feature"); fi
"$dx" build --package "$package" --platform "$platform" --renderer "$renderer" "${args[@]}" \
  --no-default-features "${features[@]}" --frozen --fullstack "$fullstack" \
  --codesign false --session-cache-dir "$out/session" >&2
bundle="$out/target/dx/$package/$mode/$platform"
if [[ "$platform" == linux ]]; then
  # The receiver-bound edit runs inside WebKit's web process, not the UI
  # process. Cargo builds its cdylib separately from DX's executable bundle.
  cargo build --locked -p kanto-webkit-extension "${args[@]}" >&2
  executable=$(find "$bundle" -type f -name kanto-desktop -perm -u+x -print -quit)
  [[ -n "$executable" ]] || { echo 'Desktop executable is missing from the DX bundle.' >&2; exit 1; }
  install -Dm755 "$out/target/$mode/libkanto_webkit_extension.so" \
    "$(dirname "$executable")/webkit-extension/libkanto_webkit_extension.so"
fi
printf '%s\n' "$bundle"

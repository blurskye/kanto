#!/usr/bin/env bash
# Resolve real client features. Dependency isolation is not native runtime proof.
set -euo pipefail
cd "$(dirname "$0")/.."

forbidden='kanto-api|kanto-runtime|kanto-daemon|sqlx(-[a-z0-9-]+)?|rusqlite|libsqlite3-sys|fastembed|ort(-[a-z0-9-]+)?|qdrant-edge|wasmi(-[a-z0-9-]+)?|wasmi_[a-z0-9_]+'
case "${1:-browser}" in
  browser)
    package=kanto-web; target=wasm32-unknown-unknown; feature=web
    forbidden+='|kanto-iroh-transport|iroh(-[a-z0-9-]+)?|noq(-[a-z0-9-]+)?|quinn(-[a-z0-9-]+)?|dioxus-native(-[a-z0-9-]+)?|blitz(-[a-z0-9-]+)?|wgpu(-[a-z0-9-]+)?|vello(-[a-z0-9-]+|_[a-z0-9_]+)?|winit|dioxus-desktop|wry|webkit2gtk(-sys)?|javascriptcore-rs(-sys)?|webview2-com(-sys)?'
    ;;
  terminal)
    package=kanto-cli; target=x86_64-unknown-linux-gnu; feature=
    forbidden+='|kanto-iroh-transport|iroh(-[a-z0-9-]+)?|dioxus-native(-[a-z0-9-]+)?|blitz(-[a-z0-9-]+)?|wgpu(-[a-z0-9-]+)?|winit|dioxus-desktop|wry'
    ;;
  linux)
    package=kanto-desktop; target=x86_64-unknown-linux-gnu; feature=webview
    forbidden+='|dioxus-native(-[a-z0-9-]+)?|blitz(-[a-z0-9-]+)?|wgpu(-[a-z0-9-]+)?|vello(-[a-z0-9-]+|_[a-z0-9_]+)?|winit'
    ;;
  android)
    package=kanto-mobile; target=aarch64-linux-android; feature=webview
    forbidden+='|dioxus-native(-[a-z0-9-]+)?|blitz(-[a-z0-9-]+)?|wgpu(-[a-z0-9-]+)?|winit'
    ;;
  *) printf 'Usage: %s [browser|terminal|linux|android]\n' "$0" >&2; exit 2 ;;
esac

features=()
if [[ -n "$feature" ]]; then features=(--features "$feature"); fi
graph="$(cargo tree --locked --offline -p "$package" --target "$target" \
  --no-default-features "${features[@]}" --edges normal,build --prefix none --format '{p}')"

if rejected="$(printf '%s\n' "$graph" | grep -E "^($forbidden) v")"; then
  printf '%s client dependency graph contains forbidden crates:\n%s\n' "$feature" "$rejected" >&2
  exit 1
fi
# The system WebView is the only native renderer; never accept a Blitz return.
if [[ "$feature" == webview ]]; then
  for renderer in dioxus-desktop wry; do
    if ! grep -qE "^$renderer v" <<<"$graph"; then
      printf '%s client dependency graph is missing required renderer %s.\n' "$package" "$renderer" >&2
      exit 1
    fi
  done
fi
# An empty or unrelated successful Cargo output is not isolation evidence.
if ! grep -qE "^$package v" <<<"$graph"; then
  printf '%s client dependency graph is missing the selected package.\n' "$package" >&2
  exit 1
fi
printf '%s client dependency graph is free of forbidden backend/renderer crates.\n' "$package"

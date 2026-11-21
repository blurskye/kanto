#!/usr/bin/env bash
# Reuse the workspace build/session cache; package immutable deployment artifacts.
set -euo pipefail
[[ $# -le 1 ]] || { echo 'Usage: package-daemon.sh [existing-production-web-bundle-directory]' >&2; exit 2; }
root=$(cd "$(dirname "$0")/.." && pwd)
if [[ $# == 1 ]]; then
  servers=("$(realpath "$1")/server")
  [[ -f "${servers[0]}" ]] || { echo 'Production bundle must contain server and public/.' >&2; exit 1; }
else
  cd "$root"
  cache=$(cargo metadata --locked --offline --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
  export CARGO_TARGET_DIR="$cache"
  echo "Reusing daemon build cache: $cache" >&2
  dx build --package kanto-web --platform web --renderer web --release --profile daemon \
    --frozen --fullstack true --force-sequential --codesign false --session-cache-dir "$cache/daemon-session" >&2
  mapfile -t servers < <(find "$cache/dx/kanto-web/release/web" -maxdepth 1 -type f -name server)
fi
[[ ${#servers[@]} == 1 ]] || { echo 'Expected exactly one built server.' >&2; exit 1; }
mkdir -p "$root/target/daemon-packages"
out=$(mktemp -d "$root/target/daemon-packages/kanto-daemon.XXXXXX")
trap 'status=$?; if (( status != 0 )); then rm -rf -- "$out"; fi' EXIT
cp --reflink=auto "${servers[0]}" "$out/kanto-daemon"
# QuickJS is linked into the daemon itself, so its notice ships with it.
cp "$root/licenses/quickjs.txt" "$out/quickjs-LICENSE.txt"
cp -a "$(dirname "${servers[0]}")/public" "$out/public"
# SDK is a separate opt-in helper installation. Ship its exact installer and
# wheel lock; their presence is never runtime readiness or an installed SDK.
mkdir -p "$out/providers/claude_agent_sdk"
for sdk_file in bridge.py install.py requirements.txt requirements.lock README.md; do
  cp "$root/backend/runtime/src/providers/adapters/claude/agent_sdk/$sdk_file" "$out/providers/claude_agent_sdk/$sdk_file"
done
# The development ORT link directory may be in /tmp. On Nix, retain the real
# immutable runtime closure reference, never that disposable build directory.
patcher=${PATCHELF:-patchelf}
loader=${LDD:-ldd}
ort=$("$loader" "$out/kanto-daemon" | awk '$1 == "libonnxruntime.so.1" && $2 == "=>" {print $3}')
if [[ -n "$ort" && "$ort" == /tmp/* ]]; then
  real_ort=$(readlink -f "$ort")
  [[ "$real_ort" == /nix/store/* ]] || { echo 'Package the non-Nix ORT runtime before installing; refusing a temporary dependency.' >&2; exit 1; }
  "$patcher" --replace-needed libonnxruntime.so.1 "$real_ort" "$out/kanto-daemon"
fi
# No shared libraries are shipped here. Never inherit $ORIGIN/../lib (which
# could be /tmp/lib), relative directories, or mutable build search paths.
rpath=$("$patcher" --print-rpath "$out/kanto-daemon" | python3 -c 'import sys; print(":".join(p for p in sys.stdin.read().strip().split(":") if p.startswith("/nix/store/")))')
"$patcher" --set-rpath "$rpath" "$out/kanto-daemon"
env -u LD_LIBRARY_PATH "$loader" "$out/kanto-daemon" > "$out/runtime-dependencies.txt"
! grep -E '=> /tmp/|not found' "$out/runtime-dependencies.txt" || { echo 'Unresolved or temporary runtime dependency.' >&2; exit 1; }
bash "$root/scripts/package-browser.sh" "$out"
python3 - "$out" <<'PY'
import hashlib,json,pathlib,sys
root=pathlib.Path(sys.argv[1])
def digest(path):
    with path.open('rb') as f: return hashlib.file_digest(f,'sha256').hexdigest()
files={str(path.relative_to(root/'public')):digest(path) for path in sorted((root/'public').rglob('*')) if path.is_file()}
assert any(name.endswith('.wasm') for name in files)
assert any(name.endswith('.css') for name in files)
assert not any(path.is_symlink() for path in (root/'public').rglob('*'))
(root/'bundle.json').write_text(json.dumps({'api_version':2,'server_sha256':digest(root/'kanto-daemon'),'browser_toolchain_sha256':digest(root/'browser/toolchain.json'),'claude_sdk_helper':{str(p.relative_to(root)):digest(p) for p in sorted((root/'providers').rglob('*')) if p.is_file()},'files':files},indent=2)+'\n')
PY
printf '%s\n' "$out"

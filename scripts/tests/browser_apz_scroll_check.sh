#!/usr/bin/env bash
# Exercise scroll guards with the packaged engine, a private Cage and native input.
# Usage: browser_apz_scroll_check.sh PACKAGE INPUT_TOOL OUTPUT
set -euo pipefail
package=$(realpath "$1")
input=$(realpath "$2")
mkdir -p "$3"
out=$(realpath "$3")
repo=$(cd "$(dirname "$0")/../.." && pwd)
browser="$package/browser"
work=$(mktemp -d /tmp/af-apz.XXXXXX)
relay=
cleanup() {
    if [[ -n $relay ]]; then
        kill -TERM "$relay" 2>/dev/null || :
        wait "$relay" || :
    fi
    rm -rf -- "$work"
}
trap cleanup EXIT
mkdir -m 700 "$work/run" "$work/home"

# Use the same relocatable GTK and Fontconfig templates as the daemon.
for item in share/gdk-pixbuf/loaders.cache.in share/fontconfig/fonts.conf.in; do
    file=${item##*/}
    sed -e "s|@ROOT@|$browser|g" -e "s|@RUN@|$work|g" \
        "$browser/$item" > "$work/${file%.in}"
done
{
    echo '#!/usr/bin/env bash'
    printf 'export LD_LIBRARY_PATH=%q\n' "$browser/lib/newer-wins:$browser/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    printf 'export XKB_CONFIG_ROOT=%q\n' "$browser/share/xkb"
    printf 'export FONTCONFIG_FILE=%q\n' "$work/fonts.conf"
    printf 'export GDK_PIXBUF_MODULE_FILE=%q\n' "$work/loaders.cache"
    printf 'export GDK_PIXBUF_MODULEDIR=%q\n' "$browser/lib/gdk-pixbuf"
    printf 'export XDG_DATA_DIRS=%q\n' "$browser/share:/usr/local/share:/usr/share"
    printf 'export GTK_EXE_PREFIX=%q\n' "$browser"
    printf 'export GSETTINGS_SCHEMA_DIR=%q\n' "$browser/share/glib-2.0/schemas"
    echo 'export GSETTINGS_BACKEND=memory MOZ_ENABLE_WAYLAND=1'
    printf 'exec %q "$@"\n' "$browser/engine/agentfox"
} > "$work/engine"
chmod 755 "$work/engine"

export HOME="$work/home" TMPDIR="$work" XDG_RUNTIME_DIR="$work/run"
export AGENTFOX_VIDEO_SOCKET="$work/video.sock" AGENTFOX_SCROLL_GUARD_INPUT="$input"
export XKB_CONFIG_ROOT="$browser/share/xkb"
export WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1
unset DISPLAY WAYLAND_DISPLAY
if [[ -z ${WLR_RENDERER:-} ]]; then
    if compgen -G '/dev/dri/renderD*' >/dev/null; then
        export WLR_RENDERER=gles2
    else
        export WLR_RENDERER=pixman
    fi
fi
python3 -I "$repo/agentfox/tests/stream-relay.py" "$AGENTFOX_VIDEO_SOCKET" "$out/stream.json" \
    > "$out/relay.log" 2>&1 &
relay=$!
for ((attempt = 0; attempt < 50; attempt++)); do
    [[ ! -S $AGENTFOX_VIDEO_SOCKET ]] || break
    kill -0 "$relay"
    sleep 0.1
done
test -S "$AGENTFOX_VIDEO_SOCKET"
timeout 60s "$browser/cage" -- node "$repo/agentfox/engine/tests/view-smoke.mjs" \
    "$work/engine" --headed --scroll-guards 2>&1 | tee "$out/browser.log"
kill -TERM "$relay"
wait "$relay"
relay=
python3 -I - "$out/stream.json" <<'PY'
import json
import sys
from pathlib import Path

report = json.loads(Path(sys.argv[1]).read_text())
if report["frames"] < 5:
    raise SystemExit(f"Expected at least five streamed frames, saw {report['frames']}")
PY

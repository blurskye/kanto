#!/usr/bin/env bash
set -euo pipefail
arch=$1 report=$2
mkdir -p "$report"
report=$(realpath "$report")
pkg="/af/in/pkg-$arch" bins="/af/in/bins-$arch" app="/af/in/app-$arch"
engine="$pkg/browser/engine/agentfox"
mv "$engine" "$engine-traced"
{
    echo '#!/bin/sh'
    echo "export MOZ_LOG_FILE='$report/engine'"
    echo 'export MOZ_LOG=timestamp,AgentFoxVideo:5,AgentFoxApzTiming:5,apz.inputqueue:5'
    echo 'exec "$0-traced" "$@"'
} > "$engine"
chmod 0755 "$engine"
mv "$pkg/bundle.json" /af/in/original-bundle.json
"$pkg/kanto-daemon" --write-package-manifest "$pkg"
cage="$report/cage"
{
    echo '#!/bin/sh'
    echo '[ "$1" = -- ] && shift'
    echo "exec env WLR_RENDERER=pixman LD_LIBRARY_PATH='$pkg/browser/lib' XKB_CONFIG_ROOT='$pkg/browser/share/xkb' \\"
    echo '  '"$pkg/browser/cage"' -- env -u LD_LIBRARY_PATH -u XKB_CONFIG_ROOT WAYLAND_DEBUG=client RUST_LOG=info "$@"'
} > "$cage"
chmod 0755 "$cage"
{
    uname -a
    lscpu
    ls -l /dev/dri || :
} > "$report/runner.txt"
# The app run measures fixture input and never visits public sites.
code=0
python3 -I scripts/tests/browser_latency_check.py "$pkg" "$bins/kanto-browser-latency" "$report/desktop" \
    --label "$arch-desktop-stage-trace" --ffmpeg ffmpeg --app "$app/kanto-desktop-native" \
    --cage "$cage" --injector "$bins/kanto-browser-input" || code=$?
echo "$code" > "$report/status.txt"
exit "$code"
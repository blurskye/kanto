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
    echo 'export MOZ_LOG=timestamp,AgentFoxVideo:5,AgentFoxApzTiming:5'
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
    echo '  '"$pkg/browser/cage"' -- env -u LD_LIBRARY_PATH -u XKB_CONFIG_ROOT KANTO_TRACE_PLATFORM_DRAW=1 RUST_LOG=info "$@"'
} > "$cage"
chmod 0755 "$cage"
{
    uname -a
    lscpu
    ls -l /dev/dri || :
} > "$report/runner.txt"
# Leave all single-input budgets unchanged. Both lanes use the same binary and fixtures.
failed=0
for lane in redraw-current skip-unchanged solid-rectangle; do
    dir="$report/$lane"
    mkdir "$dir"
    launch="$dir/launch-desktop"
    printf '#!/bin/sh\n' > "$launch"
    if [[ $lane == redraw-current ]]; then
        echo 'export GPUI_TEST_SOFTWARE_KEEPALIVE=1' >> "$launch"
    fi
    if [[ $lane != solid-rectangle ]]; then
        echo 'export GPUI_TEST_FULL_QUAD_SHADER=1' >> "$launch"
    fi
    printf 'exec %s "$@"\n' "$app/kanto-desktop-native" >> "$launch"
    chmod 755 "$launch"
    code=0
    python3 -I scripts/tests/browser_latency_check.py "$pkg" "$bins/kanto-browser-latency" "$dir" \
        --label "$arch-$lane" --app "$launch" --cage "$cage" \
        --injector "$bins/kanto-browser-input" --single-inputs || code=$?
    for log in "$report"/engine*m*log; do
        if [[ -f $log ]]; then mv "$log" "$dir/"; fi
    done
    echo "$lane $code" | tee -a "$report/status.txt"
    if (( code != 0 )); then failed=1; fi
done
exit "$failed"

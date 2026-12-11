#!/usr/bin/env bash
set -euo pipefail
arch=$1 report=$2
mkdir -p "$report"
report=$(realpath "$report")
app="/af/in/app-$arch/kanto-desktop-native"
pkg="/af/in/pkg-$arch"
tool=/af/in/kanto-browser-latency
injector=/af/in/kanto-browser-input
cage="$report/cage"
{
    echo '#!/bin/sh'
    echo '[ "$1" = -- ] && shift'
    echo "exec env WLR_RENDERER=pixman LD_LIBRARY_PATH='$pkg/browser/lib' XKB_CONFIG_ROOT='$pkg/browser/share/xkb' \\"
    echo "  '$pkg/browser/cage' -- env -u LD_LIBRARY_PATH -u XKB_CONFIG_ROOT KANTO_TRACE_PLATFORM_DRAW=1 RUST_LOG=info \"\$@\""
} > "$cage"
chmod 0755 "$cage"
{
    uname -a
    lscpu
    ls -l /dev/dri || :
} > "$report/runner.txt"
# Check the package before adding the trace wrapper. The log wrapper for the
# trials follows manifest generation for the original production contents.
python3 -B scripts/package_libraries.py check "$pkg" > "$report/package-audit.txt"
engine="$pkg/browser/engine/agentfox"
mv "$engine" "$engine-traced"
{
    echo '#!/bin/sh'
    echo "export MOZ_LOG_FILE='$report/engine'"
    echo 'export MOZ_LOG=timestamp,AgentFoxVideo:5,AgentFoxApzTiming:5,AgentFoxInputTiming:5'
    echo 'exec "$0-traced" "$@"'
} > "$engine"
chmod 0755 "$engine"
mv "$pkg/bundle.json" "$report/original-bundle.json"
"$pkg/kanto-daemon" --write-package-manifest "$pkg"
failed=0
for lane in default two-raster-threads; do
    dir="$report/$lane"
    mkdir "$dir"
    launcher="$dir/desktop"
    {
        echo '#!/bin/sh'
        if [[ $lane == two-raster-threads ]]; then
            echo 'export LP_NUM_THREADS=2'
        fi
        printf 'exec %s "$@"\n' "$app"
    } > "$launcher"
    chmod 0755 "$launcher"
    canvas_exit=0 presentation_exit=0
    python3 -I scripts/tests/browser_latency_check.py "$pkg" "$tool" "$dir" \
        --label "$arch-$lane" --app "$launcher" --cage "$cage" \
        --injector "$injector" --single-inputs || canvas_exit=$?
    for log in "$report"/engine*.moz_log; do
        if [[ -f $log ]]; then mv "$log" "$dir/"; fi
    done
    python3 -I scripts/linux-ci/check-presentation.py "$dir/report.json" \
        2>&1 | tee "$dir/presentation.txt" || presentation_exit=$?
    printf '%s canvas %s presentation %s\n' "$lane" "$canvas_exit" "$presentation_exit" \
        | tee -a "$report/status.txt"
    if (( canvas_exit != 0 || presentation_exit != 0 )); then failed=1; fi
done
exit "$failed"

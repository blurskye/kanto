#!/usr/bin/env bash
set -euo pipefail
arch=$1
report=$2
ffmpeg=$3
mkdir -p "$report"
{
    uname -a
    lscpu
    ls -l /dev/dri || :
} > "$report/runner.txt" 2>&1
renderer=
if ! compgen -G '/dev/dri/renderD*' > /dev/null; then
    renderer='WLR_RENDERER=pixman '
fi
failed=0
# Both variants run sequentially on this same runner with the same fixture and budgets.
for lane in baseline integrated; do
    input="/af/$lane"
    if [[ $lane == baseline ]]; then
        package="$input/baseline-$arch"
    else
        package="$input/pkg-$arch"
    fi
    bins="$input/bins-$arch"
    app="$input/app-$arch"
    mkdir -p "$report/$lane"
    cage="$report/$lane/cage"
    {
        echo '#!/bin/sh'
        echo '[ "$1" = -- ] && shift'
        echo "exec env ${renderer}LD_LIBRARY_PATH='$package/browser/lib' XKB_CONFIG_ROOT='$package/browser/share/xkb' \\"
        echo "  '$package/browser/cage' -- env -u LD_LIBRARY_PATH -u XKB_CONFIG_ROOT \"\$@\""
    } > "$cage"
    chmod 0755 "$cage"
    for client in viewer desktop; do
        args=()
        if [[ $client == desktop ]]; then
            args=(--app "$app/kanto-desktop-native" --cage "$cage" --injector "$bins/kanto-browser-input")
        fi
        status=0
        python3 -I scripts/tests/browser_latency_check.py "$package" "$bins/kanto-browser-latency" \
            "$report/$lane/$client" --label "$lane-$arch-$client" --ffmpeg "$ffmpeg" "${args[@]}" || status=$?
        echo "$lane $client $status" | tee -a "$report/status.txt"
        if ((status != 0)) && [[ $lane == integrated ]]; then failed=1; fi
    done
done
exit "$failed"

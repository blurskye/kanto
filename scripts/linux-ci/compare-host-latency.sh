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
    # Both control packages predate the VA compatibility selection fix. Give
    # each engine its own bundled VA pair so its packaged FFmpeg can load on
    # Ubuntu 24.04. Leave the daemon and desktop executables byte-identical.
    engine="$package/browser/engine/agentfox"
    codec_lib="$package/browser/lib/newer-wins"
    test -f "$codec_lib/libva.so.2"
    test -f "$codec_lib/libva-drm.so.2"
    mv "$engine" "$engine-control"
    {
        echo '#!/bin/sh'
        printf 'export LD_PRELOAD="%s/libva.so.2:%s/libva-drm.so.2"\n' "$codec_lib" "$codec_lib"
        echo 'exec "$0-control" "$@"'
    } > "$engine"
    chmod 0755 "$engine"
    mv "$package/bundle.json" "$input/bundle-original.json"
    "$package/kanto-daemon" --write-package-manifest "$package"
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

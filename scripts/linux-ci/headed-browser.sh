#!/usr/bin/env bash
# Run the headed ML-off and fingerprint checks against an assembled Linux package.
set -euo pipefail
browser=$(realpath "${1:?packaged browser directory}")
report=$(realpath -m "${2:?report directory}")
mkdir -p "$report"
stage=$(mktemp -d /tmp/kanto-smoke.XXXXXX)
trap 'rm -rf -- "$stage"' EXIT
mkdir "$stage/newer-wins" "$stage/xdg" "$stage/wayland"
chmod 700 "$stage/wayland"
for lib in "$browser/lib/newer-wins/"*; do
  ln -s "$lib" "$stage/newer-wins/"
done
sed "s|@ROOT@|$browser|g" "$browser/share/fontconfig/fonts.conf.in" > "$stage/fonts.conf"
sed "s|@ROOT@|$browser|g" "$browser/share/gdk-pixbuf/loaders.cache.in" > "$stage/loaders.cache"
wrapper="$stage/agentfox"
{
  printf '#!/bin/bash\n'
  while IFS='=' read -r key value; do
    [[ -n $key ]] || continue
    value=${value//@ROOT@/$browser}
    value=${value//@RUN@/$stage}
    printf 'export %s=%q\n' "$key" "$value"
  done < "$browser/share/environment"
  printf 'exec %q "$@"\n' "$browser/engine/agentfox"
} > "$wrapper"
chmod 755 "$wrapper"
export XDG_RUNTIME_DIR="$stage/wayland" WAYLAND_DISPLAY=smoke
export GDK_BACKEND=wayland MOZ_ENABLE_WAYLAND=1
unset MOZ_HEADLESS DISPLAY
# BiDi's foreground tab creation waits for a visibility transition. A headless
# output with no seat cannot activate the browser window; supply a virtual seat.
weston --backend=headless --fake-seat --renderer=pixman --socket="$WAYLAND_DISPLAY" \
  --width=1920 --height=1080 --no-config --idle-time=0 --log="$report/weston.log" &
weston_pid=$!
trap 'kill "$weston_pid" 2>/dev/null || :; wait "$weston_pid" 2>/dev/null || :; rm -rf -- "$stage"' EXIT
for _ in {1..70}; do
  [[ -S $XDG_RUNTIME_DIR/$WAYLAND_DISPLAY ]] && break
  sleep 0.1
done
test -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY"
tests="$(cd "$(dirname "$0")/../.." && pwd)/agentfox/engine/tests"
failed=0
for name in ml-off network-fingerprint; do
  status=0
  unshare -Urn bash -ec 'ip link set lo up; exec "$@"' bash \
    node "$tests/$name-smoke.mjs" "$wrapper" --headed 2>&1 | tee "$report/$name.log" || status=$?
  printf 'SMOKE %s-headed EXIT=%s\n' "$name" "$status" | tee -a "$report/status.txt"
  ((status == 0)) || failed=1
done
exit "$failed"
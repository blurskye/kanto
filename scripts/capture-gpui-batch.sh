#!/usr/bin/env bash
# Run each GPUI recipe in a fresh disposable session on the builder.
set -u
export PYTHONUNBUFFERED=1
cd "$(dirname "${BASH_SOURCE[0]}")/.." || exit 1

if [[ $# -lt 2 || $# -gt 3 || ! -x $1 || ! -x $2 ]]; then
  echo "Usage: $0 APP DAEMON [OUTPUT]" >&2
  exit 2
fi
app=$1
daemon=$2
output=${3:-target/gpui-screens}
failed=0
capture() {
  local recipe=$1 rc=0
  shift
  printf '\n=== gpui-%s-%s ===\n' "$theme" "$recipe"
  # The Python driver bounds individual screen waits. Also bound the whole recipe
  # so startup, cleanup or repeated slow screens cannot block later recipes.
  timeout --kill-after=45s 6m python3 scripts/capture-gpui-screens.py --skip-terminal \
    --no-build --app "$app" --daemon "$daemon" --theme "$theme" \
    --output "$output/$theme/$recipe" "$@" || rc=$?
  printf 'STEP gpui-%s-%s EXIT=%s\n' "$theme" "$recipe" "$rc"
  if (( rc != 0 )); then
    failed=1
  fi
}

capture_both() {
  for theme in dark light; do
    capture "$@"
  done
}

for recipe in worker-rows parity-panels startup-only shell-only pickers-only \
  picker-notices subagent-bar composer-dialogs advanced-alerts editor-terminal-failures \
  quote-selection surface-selection composer-mentions composer-paste composer-recall \
  questions active-run motion-only focus-only sidebar-only transcript activity-only \
  run-notices new-divider; do
  capture_both "$recipe" "--$recipe"
done

# Start each Settings page separately: a failed marker after an action can
# leave a modal open, so only a fresh recipe can safely continue.
for page in general chat appearance notifications; do
  capture_both "preference-failures-$page" --preference-failures --settings "$page"
done
for page in providers models; do
  capture_both "settings-failures-$page" --settings-failures --settings "$page"
done
for page in agents bots general network; do
  capture_both "settings-avatars-$page" --settings-avatars --settings "$page"
done
for page in chat agents bots models media editor-terminal memory network; do
  capture_both "desk2-failures-$page" --desk2-failures --settings "$page"
done
for page in general chat appearance notifications shortcuts providers models agents bots \
  memory media usage tools extensions skills hooks editor-terminal browser machines \
  projects secrets network data; do
  capture_both "settings-$page" --settings "$page"
done
exit "$failed"

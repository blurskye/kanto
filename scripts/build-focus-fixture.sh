#!/usr/bin/env bash
# Test-only real WebView; does not expose a production bootstrap bypass.
set -euo pipefail
cd "$(dirname "$0")/.."
python3 -B scripts/check-rust-ui.py >&2
args=()
for library in fontconfig gtk+-3.0 webkit2gtk-4.1 javascriptcoregtk-4.1 libsoup-3.0; do
  directory=$(pkg-config --variable=libdir "$library")
  [[ "$directory" = /* && "$directory" != *','* && "$directory" != *$'\n'* ]] || exit 1
  args+=(-C "link-arg=-Wl,-rpath,$directory")
done
cargo rustc --locked --offline -p kanto-ui --test rendering_fixture --features webview \
  --message-format json -- "${args[@]}" |
python3 -c '
import json,sys
binary=None
for line in sys.stdin:
    row=json.loads(line)
    if row.get("reason")=="compiler-message":
        print(row["message"].get("rendered", ""), file=sys.stderr, end="")
    if row.get("executable"): binary=row["executable"]
if binary is None: sys.exit("No focus fixture was built")
print(binary)
'

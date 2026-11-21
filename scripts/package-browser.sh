#!/usr/bin/env bash
# Build on the VPS, then reference the immutable closure from the daemon package.
# Nothing is installed or fetched when the daemon opens a browser session.
set -euo pipefail
[[ $# == 1 && -d $1 ]] || { echo 'Usage: package-browser.sh DAEMON-PACKAGE-DIRECTORY' >&2; exit 2; }
root=$(cd "$(dirname "$0")/.." && pwd)
package=$(realpath "$1")
cd "$root"
toolchain=$(nix build --no-link --print-out-paths .#browser-toolchain)
python3 - "$package" "$toolchain" <<'PY'
import json,pathlib,sys
package,root=map(pathlib.Path,sys.argv[1:])
assert root.parent==pathlib.Path('/nix/store') and root.is_dir()
for name in ('python/bin/python3.11','bin/chromium','share/kanto-browser/kanto_browser_helper.py','bin/cage','bin/pulseaudio','bin/parec','bin/wf-recorder','bin/wlr-randr','share/kanto-browser/extension/manifest.json','share/kanto-browser/extension/worker.js'):
    assert (root/name).is_file(), f'Incomplete browser toolchain: {name}'
(package/'browser').mkdir()
(package/'browser/toolchain.json').write_text(json.dumps({'version':1,'root':str(root)})+'\n')
with (package/'runtime-dependencies.txt').open('a') as stream:
    stream.write('\nBrowser toolchain closure: '+str(root)+'\n')
PY

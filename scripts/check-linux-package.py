#!/usr/bin/env python3
"""Owned packaged Linux WebView check; recorded interactions require inspection.

Run in an isolated user/network namespace (loopback only):
  unshare -Urn sh -c 'ip link set lo up; python3 -B scripts/check-linux-package.py APP SERVER FIXTURE'
FIXTURE is a stopped /tmp/kanto-agentfox-files-* or /tmp/kanto-workers-* owned
fixture. No production profile, provider, credentials or listener is used. Append JSON actions to the
printed commands.jsonl: click {x,y}, key/type {text}, capture {name,keep_pointer?}, stop.
clipboard {text} and assert-editor {text} use ONLY this disposable X server's
selection, never the user's desktop clipboard. assert-submitted {text} checks the
owned backend's latest user message. Assertions retain exact evidence.
KANTO_NATIVE_WORKER_MODEL=1 enables the owned loopback model and a freshly
registered project. Map the current non-root user with --map-current-user
--keep-caps (rather than -r) for actual systemd-scoped command checks. No live
provider is contacted; the fixture requires a private loopback-only network.
KANTO_NATIVE_WORKER_BOT=1 additionally creates a saved bot for actual native
bot-thread submission; it never submits a run through a hidden setup API.
"""
import hashlib
import json
import os
from pathlib import Path
import select
import shutil
import signal
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time

app, server, fixture = (Path(p).resolve(strict=True) for p in sys.argv[1:4])
live_workers = os.environ.get('KANTO_NATIVE_WORKER_MODEL') == '1'
assert fixture.parent == Path('/tmp')
result = json.loads((fixture / 'result.json').read_text())
if fixture.name.startswith('kanto-workers-'):
    processes = json.loads((fixture / 'processes.json').read_text())
    assert result['passed'] and result['paidInference'] is False
    assert all(processes.get(key) is True for key in ('daemonStopped', 'browserStopped', 'modelStopped'))
else:
    assert fixture.name.startswith('kanto-agentfox-files-') and result['processes_stopped']
assert (fixture / 'data').resolve(strict=True).is_relative_to(fixture)
assert [name for _, name in socket.if_nameindex()] == ['lo'], 'Use a private network namespace'
with socket.socket() as check:
    check.bind(('127.0.0.1', 8192))  # Never touch an occupied listener.
# Native preference storage rejects world-writable ancestors, including /tmp.
out = Path(tempfile.mkdtemp(prefix='kanto-linux-gallery-',
                          dir=os.environ.get('KANTO_PROBE_RUNTIME_PARENT', str(Path.home())))).resolve()
print(out, flush=True)
shutil.copytree(fixture / 'data', out / 'data')
(out / 'data').chmod(0o700)
shutil.copy2(app, out / 'kanto-desktop')
# Only shipped assets are allowed; never substitute the source stylesheet.
shutil.copytree(app.parent / 'assets', out / 'assets')
shutil.copytree(app.parent / 'webkit-extension', out / 'webkit-extension')
shutil.copy2(server, out / 'kanto-daemon')
shutil.copytree(server.parent / 'public', out / 'public')
def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()
(out / 'bundle.json').write_text(json.dumps({'api_version': 2, 'server_sha256': digest(out / 'kanto-daemon'), 'files': {str(p.relative_to(out / 'public')): digest(p) for p in (out / 'public').rglob('*') if p.is_file()}}))
(out / 'artifacts.json').write_text(json.dumps({
    'app_sha256': digest(out / 'kanto-desktop'), 'server_sha256': digest(out / 'kanto-daemon'),
    'fixture': str(fixture),
    'assets': {str(p.relative_to(out / 'assets')): digest(p) for p in (out / 'assets').rglob('*') if p.is_file()},
}, indent=2))
env = {k: v for k, v in os.environ.items() if k in ('PATH', 'LANG', 'LC_ALL', 'FONTCONFIG_FILE', 'FONTCONFIG_PATH', 'XDG_DATA_DIRS', 'LD_LIBRARY_PATH')}
for key, name in [('HOME', 'home'), ('XDG_CONFIG_HOME', 'config'), ('XDG_CACHE_HOME', 'cache'), ('XDG_DATA_HOME', 'xdg-data'), ('XDG_RUNTIME_DIR', 'run')]:
    (out / name).mkdir(mode=0o700)
    env[key] = str(out / name)
if os.environ.get('KANTO_PROBE_SCALE') == '90':
    (out / 'config/kanto').mkdir(mode=0o700)
    (out / 'config/kanto/appearance.json').write_text(json.dumps({'theme': 'light', 'scale': 90, 'codeSize': 12, 'motion': 'on'}))
env.update(KANTO_DATA_DIR=str(out / 'data'), KANTO_DAEMON_EXE=str(out / 'kanto-daemon'),
           GDK_BACKEND='x11', LIBGL_ALWAYS_SOFTWARE='1', GTK_USE_PORTAL='0',
           GTK_THEME='Adwaita:dark', GIO_USE_VFS='local', NO_AT_BRIDGE='1',
           # Test-only: WebKit otherwise refuses mapped UID 0. Namespace has no egress.
           WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS='1')
# Hide the source tree inside this private mount namespace. The copied package
# must launch away from it, without CARGO_MANIFEST_DIR or source asset fallback.
workspace = Path(__file__).resolve().parents[1]
if live_workers:
    assert os.getuid() != 0, 'Live command checks require mapping the current non-root user'
    for name in ('native-worker-peer.mjs', 'web-workers-scenario.mjs'):
        shutil.copy2(workspace / 'scripts/tests' / name, out / name)
subprocess.run(['mount', '-t', 'tmpfs', '-o', 'size=1m', 'tmpfs', str(workspace)], check=True)
owned = []

def start(args, name, **kwargs):
    with (out / (name + '.log')).open('w') as log:
        p = subprocess.Popen(args, cwd=out, env=env, stdin=subprocess.DEVNULL,
                             stdout=log, stderr=log, start_new_session=True, **kwargs)
    owned.append(p)
    return p

try:
    rd, wr = os.pipe()
    start(['Xvfb', '-displayfd', str(wr), '-screen', '0', '1862x961x24', '-nolisten', 'tcp'], 'display', pass_fds=(wr,))
    os.close(wr)
    assert select.select([rd], [], [], 10)[0], 'Display readiness timeout'
    display = os.read(rd, 64).decode().strip()
    os.close(rd)
    assert display.isdecimal()
    env['DISPLAY'] = ':' + display
    config = out / 'bus.conf'
    config.write_text(f'<busconfig><type>session</type><listen>unix:path={out}/run/bus</listen><policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>')
    start(['dbus-daemon', '--nofork', '--config-file=' + str(config)], 'bus')
    env['DBUS_SESSION_BUS_ADDRESS'] = 'unix:path=' + str(out / 'run/bus')
    daemon = start([str(out / 'kanto-daemon'), '--managed-daemon'], 'daemon')
    for _ in range(200):
        assert daemon.poll() is None, 'Fixture daemon exited'
        try:
            with socket.create_connection(('127.0.0.1', 8192), timeout=.1):
                break
        except OSError:
            time.sleep(.1)
    else:
        raise TimeoutError('Fixture daemon readiness')
    peer = None
    if live_workers:
        peer = start(['node', str(out / 'native-worker-peer.mjs'), str(out), str(fixture),
                      'bot' if os.environ.get('KANTO_NATIVE_WORKER_BOT') == '1' else 'direct'], 'model')
        for _ in range(200):
            assert peer.poll() is None, 'Native model/setup fixture exited; inspect model.log'
            if (out / 'native-model-ready.json').exists():
                break
            time.sleep(.1)
        else:
            raise TimeoutError('Native model/setup fixture readiness')
    client = start([str(out / 'kanto-desktop')], 'app')
    window = None
    for _ in range(200):
        assert client.poll() is None, 'Native client exited'
        result = subprocess.run(['xdotool', 'search', '--onlyvisible', '--pid', str(client.pid)], env=env, capture_output=True, text=True)
        if result.returncode == 0 and result.stdout.split():
            window = result.stdout.split()[0]
            break
        time.sleep(.1)
    assert window, 'Native window readiness'
    def xdo(*args):
        subprocess.run(['xdotool', *map(str, args)], env=env, check=True, timeout=10)
    xdo('windowsize', window, 1862, 961)
    xdo('windowmove', window, 0, 0)
    xdo('windowfocus', window)
    commands = out / 'commands.jsonl'
    commands.write_text(json.dumps({'kind': 'capture', 'name': 'startup'}) + '\n')
    (out / 'session.json').write_text(json.dumps({'window': window, 'pid': client.pid, 'display': display}))
    start(['ffmpeg', '-v', 'error', '-f', 'x11grab', '-framerate', '20', '-video_size', '1862x961', '-i', env['DISPLAY'], '-t', '180', '-c:v', 'libx264', '-threads', '1', '-preset', 'ultrafast', '-pix_fmt', 'yuv420p', '-vf', 'pad=ceil(iw/2)*2:ceil(ih/2)*2', '-y', str(out/'native-flow.mp4')], 'recording')
    print('Ready: ' + str(commands), flush=True)
    position = 0
    deadline = time.monotonic() + 900
    stop = False
    while not stop and time.monotonic() < deadline:
        assert client.poll() is None and daemon.poll() is None
        assert peer is None or peer.poll() is None, 'Native model fixture exited'
        with commands.open() as stream:
            stream.seek(position)
            for line in stream:
                action = json.loads(line)
                kind = action['kind']
                if kind == 'stop':
                    stop = True
                elif kind == 'click':
                    x, y = action['x'], action['y']
                    assert isinstance(x, int) and isinstance(y, int) and 0 <= x < 1862 and 0 <= y < 961
                    xdo('mousemove', '--window', window, x, y, 'click', 1)
                elif kind in ('key', 'type'):
                    text = action['text']
                    assert isinstance(text, str) and 0 < len(text) <= 1024
                    xdo(kind, '--clearmodifiers', text)
                elif kind == 'clipboard':
                    text = action['text']
                    assert isinstance(text, str) and len(text.encode()) <= 65536
                    owner = subprocess.Popen(['xclip', '-quiet', '-selection', 'clipboard', '-in'],
                        env=env, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL,
                        stderr=subprocess.DEVNULL, start_new_session=True)
                    owned.append(owner)
                    owner.stdin.write(text.encode())
                    owner.stdin.close()
                elif kind == 'assert-editor':
                    # The selected editor is native; no DOM inspection or eval.
                    expected = action['text']
                    assert isinstance(expected, str) and len(expected.encode()) <= 65536
                    xdo('key', '--clearmodifiers', 'ctrl+a')
                    xdo('key', '--clearmodifiers', 'ctrl+c')
                    time.sleep(.4)
                    observed = subprocess.check_output(['xclip', '-selection', 'clipboard', '-out'], env=env, timeout=5).decode()
                    with (out / 'editor-checks.jsonl').open('a') as checks:
                        checks.write(json.dumps({'expected': expected, 'observed': observed, 'passed': observed == expected}) + '\n')
                    if observed != expected:
                        subprocess.run(['import', '-window', window, str(out / 'editor-mismatch.png')], env=env, check=True, timeout=10)
                    assert observed == expected, 'Native editor text mismatch; see editor-checks.jsonl'
                    xdo('key', '--clearmodifiers', 'Right')
                elif kind == 'assert-clipboard':
                    expected = action['text']
                    assert isinstance(expected, str) and len(expected.encode()) <= 65536
                    observed = subprocess.check_output(['xclip', '-selection', 'clipboard', '-out'], env=env, timeout=5).decode()
                    with (out / 'clipboard-checks.jsonl').open('a') as checks:
                        checks.write(json.dumps({'expected': expected, 'observed': observed, 'passed': observed == expected}) + '\n')
                    assert observed == expected, 'Native copy mismatch; see clipboard-checks.jsonl'
                elif kind == 'assert-submitted':
                    # Read the disposable backend only: a DOM-only assertion
                    # would miss an undo that failed to update application state.
                    expected = action['text']
                    assert isinstance(expected, str) and len(expected.encode()) <= 65536
                    observed = None
                    for _ in range(40):
                        with sqlite3.connect(f'file:{out}/data/kanto.sqlite3?mode=ro', uri=True) as db:
                            row = db.execute("select content from messages where role='user' order by id desc limit 1").fetchone()
                        observed = row[0] if row else None
                        if observed == expected:
                            break
                        time.sleep(.25)
                    with (out / 'submission-checks.jsonl').open('a') as checks:
                        checks.write(json.dumps({'expected': expected, 'observed': observed, 'passed': observed == expected}) + '\n')
                    assert observed == expected, 'Native submission mismatch; see submission-checks.jsonl'
                elif kind == 'capture':
                    name = action['name']
                    assert name.isascii() and name.replace('-', '').isalnum()
                    keep_pointer = action.get('keep_pointer', False)
                    assert isinstance(keep_pointer, bool)
                    if not keep_pointer:
                        xdo('mousemove', '--window', window, 1, 1)
                    time.sleep(.7)
                    subprocess.run(['import', '-window', window, str(out / (name + '.png'))], env=env, check=True, timeout=10)
                else:
                    raise ValueError('Unknown action')
                time.sleep(.3)
            position = stream.tell()
        time.sleep(.1)
finally:
    for p in reversed(owned):
        if p.poll() is None:
            os.killpg(p.pid, signal.SIGTERM)
            try:
                p.wait(timeout=10)
            except subprocess.TimeoutExpired:
                os.killpg(p.pid, signal.SIGKILL)
                p.wait()
    (out / 'stopped.json').write_text(json.dumps({'owned_processes_stopped': all(p.poll() is not None for p in owned), 'source_tree_hidden': True, 'packaged_assets_only': True}))

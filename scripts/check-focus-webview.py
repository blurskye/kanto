#!/usr/bin/env python3
"""Exercise the cfg(test) Rust WebView fixture on an owned, private X display.

No daemon or provider is started. No application JavaScript or WebDriver eval.
The relocated fixture must run without inherited LD_LIBRARY_PATH.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import select
import shutil
import signal
import socket
import subprocess
import tempfile
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=lambda p: Path(p).resolve())
    parser.add_argument("actions", type=Path)
    parser.add_argument("--trace", action="store_true", help="Test-only focus IDs/generations; never input values")
    parser.add_argument("--baseline", action="store_true", help="Raw Dioxus textarea, without focus primitives")
    parser.add_argument("--uncontrolled", action="store_true", help="Baseline A/B only: no value attribute or programmatic resets")
    args = parser.parse_args()
    if args.uncontrolled and not args.baseline: parser.error("--uncontrolled requires --baseline")
    actions = json.loads(args.actions.read_text())
    assert isinstance(actions, list) and len(actions) <= 96
    allowed = {"focus", "palette", "modal", "nested", "actions", "draft_length"}
    for action in actions:
        assert action["kind"] in {"key", "type", "click", "expect", "capture"}
        if action["kind"] == "expect":
            assert action["state"] and set(action["state"]) <= allowed
        elif action["kind"] in {"key", "type"}:
            assert isinstance(action["text"], str) and 0 < len(action["text"]) <= 1024
        elif action["kind"] == "click":
            assert all(type(action[a]) is int and 0 <= action[a] < n for a,n in [("x",960),("y",720)])
    out = Path(tempfile.mkdtemp(prefix="kanto-focus-webview-"))
    print(out, flush=True)
    binary = out / "fixture"
    shutil.copy2(args.binary, binary)
    (out / "binary.sha256").write_text(hashlib.file_digest(binary.open("rb"), "sha256").hexdigest())
    env = {k:v for k,v in os.environ.items() if not k.startswith(("KANTO_", "DX_", "DIOXUS_"))}
    for key, folder in [("HOME","home"),("XDG_CONFIG_HOME","config"),("XDG_CACHE_HOME","cache"),("XDG_DATA_HOME","data"),("XDG_RUNTIME_DIR","run")]:
        path = out/folder; path.mkdir(mode=0o700); env[key] = str(path)
    for key in ["LD_LIBRARY_PATH", "DBUS_SESSION_BUS_ADDRESS", "WAYLAND_DISPLAY", "WAYLAND_SOCKET"]:
        env.pop(key,None)
    closed = socket.socket(); closed.bind(("127.0.0.1",0))
    proxy = f"http://127.0.0.1:{closed.getsockname()[1]}"
    env.update(GDK_BACKEND="x11", LIBGL_ALWAYS_SOFTWARE="1", GTK_USE_PORTAL="0", GIO_USE_VFS="local",
               KANTO_FOCUS_FIXTURE_STATE=str(out/"state.json"), NO_AT_BRIDGE="1")
    for key in ["HTTP_PROXY","HTTPS_PROXY","ALL_PROXY","http_proxy","https_proxy","all_proxy"]: env[key] = proxy
    # Framework-internal loopback edits only; the test composition has no API calls.
    env["NO_PROXY"] = env["no_proxy"] = "localhost,127.0.0.1,::1"
    if args.trace: env["KANTO_FOCUS_TRACE"] = "1"
    if args.baseline: env["KANTO_FOCUS_BASELINE"] = "1"
    if args.uncontrolled: env["KANTO_FOCUS_UNCONTROLLED"] = "1"
    processes = []
    def start(argv, name, **kwargs):
        log = (out/f"{name}.log").open("w")
        p = subprocess.Popen(argv, cwd=out, env=env, stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True, **kwargs)
        proc = Path("/proc")/str(p.pid)
        stamp = proc.joinpath("stat").read_text().rsplit(")",1)[1].split()[19]
        processes.append((p, stamp, log))
        return p
    def owned(p):
        record = next(row for row in processes if row[0] is p)
        assert p.poll() is None, f"Owned child exited: {p.returncode}"
        proc = Path("/proc")/str(p.pid)
        assert proc.stat().st_uid == os.getuid() and proc.joinpath("cwd").resolve() == out
        assert proc.joinpath("stat").read_text().rsplit(")",1)[1].split()[19] == record[1]
    rd,wr = os.pipe()
    try:
        xvfb = start(["Xvfb", "-displayfd",str(wr),"-screen","0","960x720x24","-nolisten","tcp"],"xvfb",pass_fds=(wr,))
        os.close(wr); wr = None
        assert select.select([rd],[],[],10)[0], "Xvfb readiness timeout"
        display = os.read(rd,64).decode().strip(); assert display.isdecimal()
        env["DISPLAY"] = ":"+display
        config = out/"bus.conf"
        config.write_text(f'<busconfig><type>session</type><listen>unix:tmpdir={out}/run</listen><policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>')
        bus = start(["dbus-daemon","--nofork",f"--config-file={config}",f"--address=unix:path={out}/run/bus"],"bus")
        for _ in range(100):
            owned(bus)
            if (out/"run/bus").exists(): break
            time.sleep(.05)
        else: raise AssertionError("Private bus readiness timeout")
        env["DBUS_SESSION_BUS_ADDRESS"] = f"unix:path={out}/run/bus"
        app = start([str(binary)],"app")
        def xdo(*argv):
            owned(app); owned(xvfb)
            return subprocess.run(["xdotool",*map(str,argv)],env=env,check=True,capture_output=True,text=True,timeout=10).stdout.strip()
        window = None
        for _ in range(120):
            owned(app)
            found = subprocess.run(["xdotool","search","--all","--onlyvisible","--pid",str(app.pid)],env=env,capture_output=True,text=True,timeout=5)
            if found.returncode == 0 and found.stdout.split():
                window = found.stdout.split()[0]; break
            time.sleep(.25)
        assert window and xdo("getwindowpid",window) == str(app.pid), "No owned fixture window"
        xdo("windowfocus","--sync",window)
        (out/"processes.json").write_text(json.dumps([{ "pid":p.pid,"start":stamp,"cwd":str(out)} for p,stamp,_ in processes],indent=2))
        def state():
            owned(app)
            try: return json.loads((out/"state.json").read_text())
            except (FileNotFoundError,json.JSONDecodeError): return None
        def expect(wanted):
            deadline = time.monotonic()+15; current = None
            while time.monotonic()<deadline:
                current = state()
                if current and all(current.get(k)==v for k,v in wanted.items()): return current
                time.sleep(.03)
            raise AssertionError(f"Expected {wanted}; observed {current}")
        expect({"actions":0})
        for index,action in enumerate(actions):
            owned(app); assert xdo("getwindowpid",window)==str(app.pid)
            kind = action["kind"]
            if kind=="expect": expect(action["state"])
            elif kind=="click": xdo("mousemove","--window",window,action["x"],action["y"],"click",1)
            elif kind in {"key","type"}:
                assert xdo("getwindowpid",xdo("getwindowfocus"))==str(app.pid)
                keys = action["text"].split() if kind == "key" else [action["text"]]
                xdo(kind,"--clearmodifiers","--",*keys)
            if kind=="capture":
                subprocess.run(["import","-window",window,str(out/f"step-{index:02d}.png")],env=env,check=True,timeout=15)
            with (out/"steps.jsonl").open("a") as log: log.write(json.dumps({"step":index,"action":action,"state":state()})+"\n")
            time.sleep(.1)
        assert "panicked at" not in (out/"app.log").read_text(errors="replace")
        (out/"summary.json").write_text(json.dumps({"passed":True,"steps":len(actions),"inherited_ld_library_path":False,"daemon_started":False,"paid_inference":False,"baseline":args.baseline,"uncontrolled":args.uncontrolled,"actions_file":str(args.actions.resolve()),"actions_sha256":hashlib.sha256(args.actions.read_bytes()).hexdigest()}))
        print("PASS: owned WebView focus/keyboard fixture",flush=True)
    finally:
        os.close(rd)
        if wr is not None: os.close(wr)
        closed.close()
        for p,_,log in reversed(processes):
            if p.poll() is None:
                owned(p)
                p.terminate()
                try: p.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    owned(p); p.kill(); p.wait(timeout=5)
            log.close()


if __name__ == "__main__": main()

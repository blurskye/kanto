#!/usr/bin/env python3
"""Builder: python3 scripts/tests/browser_parallel_tabs.py PACKAGE

Exercise the packaged browser against a loopback site on Linux, macOS or Windows.
PACKAGE is the unpacked directory containing kanto-daemon[.exe] and browser/.
"""
import argparse
import http.server
import json
import os
import re
import runpy
import subprocess
import sys
import tempfile
import threading
import zlib
from contextlib import ExitStack
from pathlib import Path

_client = runpy.run_path(str(Path(__file__).with_name("browser_embed.py")))
Embed = _client["Embed"]
display_env = _client["display_env"]

PAGES = ("amber", "indigo")
COLORS = {"front": "ffffff", "amber": "ffcc00", "indigo": "330099"}


def screenshot_color(path):
    # The first RGB pixel has no left or upper neighbors for any PNG filter.
    # Only inflate the filter byte plus that pixel, not the full viewport.
    png = path.read_bytes()
    if (not png.startswith(b"\x89PNG\r\n\x1a\n") or png[24] != 8
            or png[25] not in (2, 6) or png[28] != 0):
        raise AssertionError("Expected an 8-bit RGB(A) noninterlaced screenshot")
    offset = 8
    image = zlib.decompressobj()
    pixel = b""
    while offset + 12 <= len(png):
        length = int.from_bytes(png[offset:offset+4], "big")
        if png[offset+4:offset+8] == b"IDAT":
            pixel += image.decompress(png[offset+8:offset+8+length], 4-len(pixel))
            if len(pixel) == 4:
                return pixel[1:].hex()
        offset += 12 + length
    raise AssertionError("Missing screenshot data")


def page(name):
    extra = '<button>Other action</button>' if name == "indigo" else ""
    return f"""<!doctype html><title>{name}</title>
        <style>html {{background: #{COLORS[name]}}}</style>
        <h1 id="ready-{name}">Ready {name}</h1>
        <p>Record {name}</p>
        <label>Name <input id="entry" oninput="document.getElementById('echo').textContent=this.value"></label>
        <label>Color <select id="color">
          <option value="">Choose</option>
          <option value="red">Red</option><option value="blue">Blue</option>
        </select></label>
        <p id="echo"></p>{extra}
        <button id="save-{name}" onclick="save()">Save {name}</button>
        <p id="status">Untouched {name}</p>
        <script>
        function save() {{
          const entry = document.getElementById('entry').value;
          const color = document.getElementById('color').value;
          setTimeout(() => {{
            document.getElementById('status').textContent =
              'Saved {name}:' + entry + ':' + color;
          }}, 100);
        }}
        </script>""".encode()


def fixture(stack, arrived, release):
    class Handler(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            name = self.path.removeprefix("/")
            if name in arrived:
                arrived[name].set()
                # No headers or body until BOTH navigations have started and
                # BOTH embed calls have returned. Never release on a timer.
                release.wait()
            elif name != "front":
                self.send_error(404)
                return
            body = page(name)
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *_):
            pass

    server = stack.enter_context(http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    stack.callback(server.shutdown)
    stack.callback(release.set)
    return f"http://127.0.0.1:{server.server_port}"


def launch(stack, package):
    work = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix="ktabs."))).resolve()
    for directory in ("session", "home", "run", "profile", "downloads", "screenshots"):
        (work / directory).mkdir(mode=0o700)
    clean = {k: v for k, v in os.environ.items() if not k.startswith(("KANTO_", "LD_"))}
    clean["HOME"] = str(work / "home")
    daemon = "kanto-daemon.exe" if sys.platform == "win32" else "kanto-daemon"
    browser = json.loads(subprocess.run(
        [package.resolve() / daemon, "--browser-runtime", work / "session"],
        env=clean, stdout=subprocess.PIPE, check=True, timeout=30,
    ).stdout)
    # Mirror execution/browser/host.rs: a private compositor on Linux and
    # the embedded engine window on Windows/macOS, with a disposable profile.
    command = [browser["agentfox"], "embed"]
    if sys.platform == "linux":
        command = [browser["cage"], "--", *command]
        passed = ("PATH", "NIX_LD", "NIX_LD_LIBRARY_PATH")
        platform = {"LANG": "C.UTF-8", **display_env(work / "run")}
    elif sys.platform == "darwin":
        passed = ("PATH", "TMPDIR", "USER", "LOGNAME", "LANG")
        platform = {"AGENTFOX_EMBEDDED_WINDOW": "1", "MOZ_APP_NO_DOCK": "1"}
    elif sys.platform == "win32":
        passed = ("SYSTEMROOT", "SYSTEMDRIVE", "WINDIR", "TEMP", "TMP", "PATH",
                  "PATHEXT", "COMSPEC", "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE",
                  "PROGRAMDATA", "PROGRAMFILES", "PROGRAMFILES(X86)", "PROGRAMW6432",
                  "COMMONPROGRAMFILES", "APPDATA", "LOCALAPPDATA", "USERPROFILE",
                  "USERNAME", "USERDOMAIN", "OS")
        platform = {"AGENTFOX_EMBEDDED_WINDOW": "1"}
    else:
        raise RuntimeError(f"Unsupported platform: {sys.platform}")
    env = {
        **{k: clean[k] for k in passed if k in clean},
        **browser["environment"], **platform,
        "HOME": clean["HOME"],
        "AGENTFOX_ENGINE_BROWSER": browser["engine"],
        "AGENTFOX_AUDIO_SINK": "1",
    }
    embed = Embed(command, env, sys.stderr)
    stack.callback(embed.close)
    embed.check_version()
    embed.call("start", timeout=90, profile_root=str(work), profile_dir=str(work / "profile"),
               downloads_dir=str(work / "downloads"), screenshots_dir=str(work / "screenshots"))
    return embed, work / "screenshots"


def verify(embed, screenshots, base, arrived, release):
    front_url = f"{base}/front"
    initial = embed.call("navigate", url=front_url, timeout=30)
    front, = [tab["id"] for tab in initial["tabs"] if tab["active"]]
    expected = {tab["id"] for tab in initial["tabs"]}

    def call(op, **args):
        state = embed.call(op, timeout=15, **args)
        if op == "wait_for" and "tab" in args:
            if state.get("ready") is not True:
                raise AssertionError(f"Not ready: {args}: {state}")
            state = embed.call("tabs", timeout=10)
        if op == "new_tab":
            created = state["created_tab"]
            if type(created) is not int or created in expected:
                raise AssertionError(f"Invalid created_tab: {created!r}")
            expected.add(created)
        elif op == "close_tab":
            expected.remove(args["tab"])
        tabs = state["tabs"]
        active = [(t["id"], t["url"]) for t in tabs if t["active"]]
        if active != [(front, front_url)] or {t["id"] for t in tabs} != expected:
            raise AssertionError(f"{op} {args}: unexpected tab state {tabs}")
        return state

    call("wait_for", text="Untouched front")
    before = call("read")["text"]
    try:
        ids = {name: call("new_tab", background=True, url=f"{base}/{name}")["created_tab"]
               for name in PAGES}
        for name, event in arrived.items():
            if not event.wait(15):
                raise AssertionError(f"/{name} did not start while both responses were held")
    finally:
        release.set()

    # Keep both refs alive across the other tab's snapshot and form edits.
    refs = {}
    saved = {}
    for name, tab in ids.items():
        call("wait_for", tab=tab, selector=f"#ready-{name}")
        text = call("read", tab=tab)["text"]
        if f"Untouched {name}" not in text or f"Record {name}" not in text:
            raise AssertionError(f"Wrong document in tab {tab}: {text!r}")
        record = call("read", tab=tab, find="record")["text"]
        if record.strip() != f"Record {name}":
            raise AssertionError(f"Unexpected read filter in tab {tab}: {record!r}")
        snapshot = call("snapshot", tab=tab, interactive=True)["text"]
        if f"Save {name}" not in snapshot or "Name" not in snapshot:
            raise AssertionError(f"Wrong controls in tab {tab}: {snapshot!r}")
        button = call("snapshot", tab=tab, interactive=True, find="save")["text"]
        match = re.fullmatch(rf'(@e\d+) \[button\] "Save {name}"[^\n]*', button.strip())
        if not match:
            raise AssertionError(f"Unexpected filtered snapshot in tab {tab}: {button!r}")
        refs[name] = match[1]

    for name, color in zip(PAGES, ("red", "blue")):
        tab = ids[name]
        call("fill", tab=tab, selector="#entry", text=f"value-{name}")
        call("select", tab=tab, selector="#color", value=color)
        saved[name] = f"Saved {name}:value-{name}:{color}"
    # Send both waits before either action that can satisfy them. A single
    # serial queue would block the first click until a wait had timed out.
    waits = {name: embed.send("wait_for", tab=tab, text=saved[name])
             for name, tab in ids.items()}
    for name, tab in ids.items():
        call("click", tab=tab, selector=refs[name])
    for name, tab in ids.items():
        if embed.receive(waits[name], timeout=10).get("ready") is not True:
            raise AssertionError(f"Tab {tab} did not confirm the save")
        if saved[name] not in call("read", tab=tab)["text"]:
            raise AssertionError(f"Missing form result in tab {tab}: {saved[name]}")

    for name, tab in {**ids, "front": front}.items():
        path = screenshots / f"{name}.png"
        call("screenshot", tab=tab, path=str(path))
        color = screenshot_color(path)
        if color != COLORS[name]:
            raise AssertionError(f"{name}: expected {COLORS[name]}, captured {color}")

    for name, tab in ids.items():
        call("close_tab", tab=tab)
        for op, args in (("read", {}), ("screenshot", {"path": str(screenshots / "stale.png")}),
                         ("fill", {"selector": "#entry", "text": "stale"})):
            try:
                embed.call(op, tab=tab, timeout=10, **args)
            except RuntimeError as error:
                if not re.search(r"tab.*(?:not open|no longer open|closed)", str(error), re.I):
                    raise
            else:
                raise AssertionError(f"{op} accepted closed tab {tab}")
        if call("read")["text"] != before:
            raise AssertionError("Foreground document changed")
        snapshot = call("snapshot", interactive=True)["text"]
        if "Save front" not in snapshot:
            raise AssertionError(f"Unexpected foreground controls: {snapshot!r}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=Path)
    args = parser.parse_args()
    with ExitStack() as stack:
        embed, screenshots = launch(stack, args.package)
        arrived = {name: threading.Event() for name in PAGES}
        release = threading.Event()
        base = fixture(stack, arrived, release)
        verify(embed, screenshots, base, arrived, release)
    print("PASS: overlapping background loads, targeted reads and actions, stale tabs, foreground")


if __name__ == "__main__":
    main()

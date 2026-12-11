#!/usr/bin/env python3
"""Matched AgentFox x264/NVENC benchmark on a Linux T4 notebook.

Run with the checksum of a tar.zst archive (or its ordered parts). The archive
contains pkg-x86_64, app-x86_64, engine-revision, benchmark-media.zip, the
existing kanto-test-harness.tar.gz, and quality/{codec-quality,*.i420.xz}.
The package already contains the engine and FFmpeg under test. Results and logs
are written outside the input archive for export before stopping the notebook.
"""

import argparse
import hashlib
import json
import lzma
import math
import os
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import re
import shlex
import shutil
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import urllib.request
import zipfile


def run(*cmd, **kwargs):
    return subprocess.run(cmd, text=True, check=True, **kwargs)


def cpu_quota():
    path = Path("/sys/fs/cgroup/cpu.max")
    return path.read_text().strip() if path.is_file() else "unavailable"


def install_dependencies():
    if any(shutil.which(binary) is None for binary in
           ("Xorg", "xdotool", "xclip", "ffmpeg", "zstd", "xwininfo")):
        install = ["apt-get", "-qq", "install", "--no-install-recommends", "-y",
                   "xserver-xorg-core", "xdotool", "xclip", "ffmpeg", "zstd", "x11-utils",
                   "fonts-dejavu-core", "fonts-liberation", "fonts-noto-core"]
        try:
            run(*install)
        except subprocess.CalledProcessError:
            run("apt-get", "-qq", "update")
            run(*install)
    run(sys.executable, "-m", "pip", "-q", "install", "python-xlib==0.33", "psutil")


def extract_payload(parts, expected, payload):
    # Attach through a private dataset; write one verified archive to writable storage.
    archive = payload.parent / "benchmark.tar.zst"
    digest = hashlib.sha256()
    with archive.open("wb") as output:
        for part in sorted(parts):
            with part.open("rb") as source:
                for block in iter(lambda: source.read(1024 * 1024), b""):
                    digest.update(block)
                    output.write(block)
    if digest.hexdigest() != expected.lower():
        raise ValueError(f"Input SHA-256 mismatch: {digest.hexdigest()}")
    payload.mkdir()
    run("tar", "--zstd", "-xf", str(archive), "-C", str(payload))
    archive.unlink()


def setup_gpu(payload):
    devices = run("nvidia-smi", "--query-gpu=index,name,driver_version,pci.bus_id",
                  "--format=csv,noheader", capture_output=True).stdout.splitlines()
    gpus = [line.split(", ") for line in devices]
    print("Visible GPUs:", gpus, flush=True)
    index, name, version, bus = next(gpu for gpu in gpus if "Tesla T4" in gpu[1])
    graphics = payload / f"NVIDIA-Linux-x86_64-{version}"
    installer = graphics.parent / f"{graphics.name}.run"
    url = f"https://us.download.nvidia.com/XFree86/Linux-x86_64/{version}/{graphics.name}.run"
    run("curl", "-fSLsS", "--retry", "2", "-o", str(installer), url)
    run("sh", str(installer), "--extract-only", "--target", str(graphics),
        stdout=subprocess.DEVNULL)
    installer.unlink()
    for library in graphics.glob(f"*.so.{version}"):
        dynamic = run("readelf", "-d", str(library), capture_output=True).stdout
        soname = re.search(r"Library soname: \[([^/\]\r\n]+)\]", dynamic)
        if soname and not (graphics / soname[1]).exists():
            (graphics / soname[1]).symlink_to(library.name)
    for stem in ("libGLX_nvidia", "libEGL_nvidia"):
        alias = graphics / f"{stem}.so.0"
        if not alias.exists():
            alias.symlink_to(f"{stem}.so.{version}")

    vendor = payload / "vendor"
    vendor.mkdir()
    for library in graphics.glob("lib*.so*"):
        if library.name.startswith("libnvidia-") or "_nvidia.so" in library.name:
            (vendor / library.name).symlink_to(library.resolve())
    icd = payload / "nvidia_icd.json"
    manifest = json.loads((graphics / "nvidia_icd.json").read_text())
    manifest["ICD"]["library_path"] = str(graphics / "libGLX_nvidia.so.0")
    icd.write_text(json.dumps(manifest))

    modules = payload / "xorg" / "modules"
    (modules / "drivers").mkdir(parents=True)
    (modules / "extensions").mkdir()
    (modules / "drivers/nvidia_drv.so").symlink_to(graphics / "nvidia_drv.so")
    (modules / "extensions/libglxserver_nvidia.so").symlink_to(
        graphics / f"libglxserver_nvidia.so.{version}")
    domain, pci_bus, slot = bus.split(":")
    device, function = slot.split(".")
    bus_number = str(int(pci_bus, 16))
    if int(domain, 16):
        bus_number += f"@{int(domain, 16)}"
    bus_id = f"PCI:{bus_number}:{int(device, 16)}:{int(function, 16)}"
    config = modules.parent / "xorg.conf"
    config.write_text(f"""Section "ServerFlags"
    Option "AutoAddGPU" "false"
EndSection
Section "Device"
    Identifier "NVIDIA T4"
    Driver "nvidia"
    BusID "{bus_id}"
    Option "AllowEmptyInitialConfiguration" "true"
EndSection
Section "Screen"
    Identifier "Kanto test"
    Device "NVIDIA T4"
    DefaultDepth 24
    SubSection "Display"
        Depth 24
        Virtual 4800 1280
    EndSubSection
EndSection
""")
    print(f"Xorg selected GPU {index}: {name}, {version}, {bus_id}", flush=True)
    return graphics, vendor, icd, modules, config


def load_fixtures(payload):
    scripts = payload / "harness"
    scripts.mkdir()
    with tarfile.open(payload / "kanto-test-harness.tar.gz") as archive:
        archive.extractall(scripts, filter="data")
    (scripts / "scripts/tests/__init__.py").touch()
    sys.path[:0] = [str(scripts / "scripts/tests"), str(scripts / "scripts")]
    from browser_latency_check import private_env, start_daemon, stop
    from tests.native_app_fixture import LoopbackReasoningProvider

    return private_env, start_daemon, stop, LoopbackReasoningProvider


def run_trial(payload, gpu, fixtures, results_file, trial, expected_encoder):
    import psutil
    from Xlib import X, display as xdisplay
    from Xlib.ext import xtest

    graphics, vendor, icd, modules, config = gpu
    private_env, start_daemon, stop, LoopbackReasoningProvider = fixtures
    app = payload / "app-x86_64/kanto-desktop-native"
    encoder_override = "x264" if expected_encoder == "libx264" else "auto"
    print("Trial:", trial, expected_encoder, flush=True)
    root = Path(tempfile.mkdtemp(prefix=f"trial-{trial}-", dir=results_file.parent))
    fixture = root / "site"
    fixture.mkdir()
    raw = ("https://raw.githubusercontent.com/blurskye/kanto/"
           "74488344ee9a77b88ace21c283d9bfd2c5a1ccdd/frontends/native/browser-latency/src/long.html")
    with urllib.request.urlopen(raw, timeout=20) as response:
        html = response.read()
        assert hashlib.sha256(html).hexdigest() == "9bf6857c8e2198756160f7b961789247702ac665067612645d5cae5b2cc97ea8"
        page = html.decode()
    page = page.replace("</body>", """<script>
    let animationFrames = 0;
    function countFrame() { animationFrames++; requestAnimationFrame(countFrame); }
    requestAnimationFrame(countFrame);
    setInterval(() => fetch('/report', {method:'POST', body: JSON.stringify(
        {t:'position', y:scrollY, width:innerWidth, height:innerHeight, dpr:devicePixelRatio, animationFrames,
         videoFrames: document.querySelector('video')?.getVideoPlaybackQuality().totalVideoFrames,
         videoDropped: document.querySelector('video')?.getVideoPlaybackQuality().droppedVideoFrames,
         paused: document.querySelector('video')?.paused})}).then(async response => {
           const video = document.querySelector('video');
           if (video && !video.paused && (await response.text()) === 'pause') video.pause();
         }), 500);
    </script></body>""")
    (fixture / "long.html").write_text(page)
    with zipfile.ZipFile(payload / "benchmark-media.zip") as archive:
        (fixture / "loop.webm").write_bytes(archive.read("loop.webm"))

    positions = []
    pause_video = threading.Event()
    class Fixture(SimpleHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_POST(self):
            if self.path != "/report":
                self.send_error(404)
                return
            value = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            if value.get("t") == "position":
                positions.append(value)
            response = b"pause" if pause_video.is_set() else b""
            self.send_response(200)
            self.send_header("Content-Length", str(len(response)))
            self.end_headers()
            self.wfile.write(response)

    http = ThreadingHTTPServer(("127.0.0.1", 0), partial(Fixture, directory=fixture))
    threading.Thread(target=http.serve_forever, daemon=True).start()
    link = f"http://127.0.0.1:{http.server_port}/long.html?sections=180&video=1"
    package = root / "package"
    shutil.copytree(payload / "pkg-x86_64", package, symlinks=True)
    engine = package / "browser/engine"
    shim = root / "nvidia-libs"
    shim.mkdir()
    for name in ("libcuda.so.1", "libnvidia-encode.so.1", "libnvcuvid.so.1"):
        (shim / name).symlink_to(graphics / name)
    egl_vendor = root / "nvidia-egl.json"
    egl_vendor.write_text(json.dumps({"file_format_version":"1.0.0",
                                      "ICD":{"library_path":str(graphics/"libEGL_nvidia.so.0")}}))
    program = engine / "agentfox"
    executable = engine / "agentfox-x11"
    program.rename(executable)
    libraries = shlex.quote(f"{shim}:{vendor}:{package / 'browser/lib'}")
    program.write_text(f"""#!/bin/bash
unset WAYLAND_DISPLAY WAYLAND_SOCKET LIBGL_ALWAYS_SOFTWARE MOZ_HEADLESS
export GDK_BACKEND=x11 DISPLAY=:93 MOZ_ENABLE_WAYLAND=0 MOZ_X11_EGL=1 MOZ_WEBRENDER=1
export __EGL_VENDOR_LIBRARY_FILENAMES={shlex.quote(str(egl_vendor))}
export LD_LIBRARY_PATH={libraries}${{LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}}
export MOZ_LOG=sync,AgentFoxVideo:5,FFmpegVideo:1
export MOZ_LOG_FILE={shlex.quote(str(root / "engine.log"))}
export AGENTFOX_VIDEO_ENCODER={encoder_override}
exec {shlex.quote(str(executable))} "$@"
""")
    program.chmod(0o755)
    # Keep the two matching VA libraries together. Ubuntu's older libva cannot
    # resolve vaMapBuffer2 from the FFmpeg build packaged with this engine.
    va = root / "encoder-va"
    va.mkdir()
    for name in ("libva.so.2", "libva-drm.so.2"):
        (va / name).symlink_to(package / "browser/lib/newer-wins" / name)
    for env_name in ("environment", "fallback/environment"):
        template = package / "browser/share" / env_name
        if template.exists():
            template.write_text(template.read_text().replace("LD_LIBRARY_PATH=", f"LD_LIBRARY_PATH={va}:", 1))
    (package / "bundle.json").rename(root / "original-bundle.json")
    run(str(package / "kanto-daemon"), "--write-package-manifest", str(package))
    state = root / "state"
    state.mkdir()
    trace = state / "client.jsonl"
    procs = []
    provider = None
    def now():
        return time.clock_gettime_ns(time.CLOCK_MONOTONIC) // 1000

    def wait_for(test, seconds):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            value = test()
            if value:
                return value
            time.sleep(0.08)
        raise TimeoutError("Kanto did not reach the expected state")

    def rows():
        if not trace.is_file():
            return []
        result = []
        for line in trace.read_text().splitlines():
            try:
                result.append(json.loads(line))
            except json.JSONDecodeError:
                continue
        return result

    try:
        with (root / "xorg.log").open("w") as log:
            server = subprocess.Popen(["/usr/lib/xorg/Xorg", ":93", "-nolisten", "tcp",
                "-noreset", "-config", str(config), "-modulepath",
                f"{modules},/usr/lib/xorg/modules", "-logfile", str(root / "xorg-detail.log")],
                env=dict(os.environ, LD_LIBRARY_PATH=str(vendor)), stdout=log, stderr=subprocess.STDOUT,
                start_new_session=True)
            procs.append(server)
            wait_for(lambda: Path("/tmp/.X11-unix/X93").exists(), 12)
        daemon_env = private_env(state)
        daemon_env["RUST_LOG"] = "info,kanto_runtime::browser::sessions=debug"
        daemon_env["KANTO_BROWSER_INPUT_TRACE"] = str(state / "input.jsonl")
        daemon_env.pop("DISPLAY", None)
        daemon_env.pop("WAYLAND_DISPLAY", None)
        with (root / "daemon.log").open("w") as log:
            daemon, post = start_daemon(package, state, daemon_env, log)
            procs.append(daemon)
        provider = LoopbackReasoningProvider(name="T4 scroll fixture").start()
        post("/api/provider/accounts/connect", {"request": {
            "operation_id": "t4-fixture", "expected_revision": None, "id": "",
            "provider_id": "custom", "label": "T4 scroll fixture", "credential": provider.credential()}})

        desktop_env = dict(daemon_env, DISPLAY=":93", LD_LIBRARY_PATH=f"{graphics}:{vendor}",
                           VK_DRIVER_FILES=str(icd), VK_LOADER_DEBUG="error,driver",
                           KANTO_DAEMON_EXE=str(package / "kanto-daemon"),
                           KANTO_BROWSER_APP_TRACE=str(trace), RUST_LOG="info")
        desktop_env.pop("LD_PRELOAD", None)
        desktop_env["KANTO_VIDEO_DECODER"] = "hardware"
        desktop_env["XKB_CONFIG_ROOT"] = "/usr/share/X11/xkb"
        settings = state / "config/kanto"
        settings.mkdir(parents=True, exist_ok=True)
        (settings / "desktop-settings.json").write_text('{"setup_seen":true}')
        def xdo(*args):
            return run("xdotool", *map(str, args), env=dict(os.environ, DISPLAY=":93"),
                       capture_output=True, timeout=16).stdout.strip()

        def visible_window(process):
            found = subprocess.run(["xdotool", "search", "--onlyvisible", "--pid", str(process.pid)],
                env=dict(os.environ, DISPLAY=":93"), text=True, capture_output=True)
            matches = found.stdout.splitlines()
            return matches[0] if matches else None

        for attempt in range(3):
            with (root / "app.log").open("a") as log:
                desktop = subprocess.Popen([str(app)], env=desktop_env, stdout=log,
                                           stderr=subprocess.STDOUT, start_new_session=True)
                procs.append(desktop)
            window = wait_for(lambda: visible_window(desktop) or desktop.poll() is not None, 28)
            if isinstance(window, str):
                break
            print("GPUI startup attempt", attempt + 1, "exit", desktop.returncode, flush=True)
            time.sleep(2)
        else:
            raise RuntimeError("GPUI did not open its NVIDIA X11 window")
        xdo("windowmove", window, 0, 0, "windowsize", window, 2560, 960, "windowfocus", window)
        time.sleep(3)
        xdo("key", "--clearmodifiers", "ctrl+space")
        time.sleep(.3)
        xdo("key", "--clearmodifiers", "a")
        time.sleep(.5)
        clipboard = subprocess.Popen(["xclip", "-quiet", "-selection", "clipboard"],
                                     env=dict(os.environ, DISPLAY=":93"), stdin=subprocess.PIPE,
                                     stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                     start_new_session=True)
        procs.append(clipboard)
        clipboard.stdin.write(link.encode())
        clipboard.stdin.close()
        time.sleep(.2)
        xdo("key", "ctrl+v")
        time.sleep(.3)
        xdo("key", "Return")
        try:
            wait_for(lambda: desktop.poll() is not None or positions, 30)
        except TimeoutError:
            print("X11 window:", xdo("getwindowname", window), xdo("getwindowgeometry", window))
            print("Trace rows:", len(rows()))
            raise
        if desktop.poll() is not None:
            raise RuntimeError(f"GPUI exited: {desktop.returncode}")
        def locate_firefox():
            listing = subprocess.run(["xdotool", "search", "--onlyvisible", "--class", "AgentFox"],
                                     env=dict(os.environ, DISPLAY=":93"), text=True, capture_output=True)
            for identifier in listing.stdout.splitlines():
                if identifier != window:
                    return identifier
            return None
        try:
            firefox = wait_for(locate_firefox, 12)
        except TimeoutError:
            print(run("xwininfo", "-display", ":93", "-root", "-tree", capture_output=True).stdout[-3500:], flush=True)
            raise
        xdo("windowmove", firefox, 0, 0, "windowsize", firefox, 1280, 960,
            "windowraise", window, "windowfocus", window)
        print("Firefox/X11 window:", xdo("getwindowgeometry", firefox), flush=True)
        # Cage normally resizes the Wayland window for the viewer. This X11
        # fixture gives AgentFox the same page size before it reveals the stream.
        outer_width, outer_height = 1280, 960
        for attempt in range(6):
            previous = positions[-1]
            wait_for(lambda: positions[-1] is not previous, 5)
            page = positions[-1]
            if (page["width"], page["height"], page["dpr"]) == (1204, 816, 1):
                break
            outer_width += 1204 - page["width"]
            outer_height += 816 - page["height"]
            print("Fitting X11 page:", page["width"], page["height"],
                  "window:", outer_width, outer_height, flush=True)
            xdo("windowsize", firefox, outer_width, outer_height)
            time.sleep(.6)
        else:
            raise RuntimeError(f"Firefox page did not reach the requested size: {positions[-1]}")
        def find_area():
            latest = rows()
            if not any("picture" in item for item in latest):
                return None
            return next((item["area"] for item in reversed(latest) if "area" in item), None)
        try:
            wait_for(find_area, 30)
        except TimeoutError:
            print("GPUI trace summary:", {key: sum(key in row for row in rows()) for key in
                   ("picture", "taken_picture", "received_picture", "draw", "area")}, flush=True)
            print("Trial directory:", root, flush=True)
            raise
        time.sleep(1)
        def cpu():
            totals = {}
            for process in (server, daemon, desktop):
                parent = psutil.Process(process.pid)
                current = [parent, *parent.children(recursive=True)]
                for item in current:
                    try:
                        spent = item.cpu_times()
                        totals[item.pid] = process.pid, item.name(), spent.user + spent.system
                    except (psutil.NoSuchProcess, psutil.AccessDenied):
                        continue
            return totals
        def pct(values, q=.95):
            return round(sorted(values)[math.ceil(q * len(values)) - 1] / 1000, 2) if values else None

        def host():
            times = psutil.cpu_times()
            stat = Path("/sys/fs/cgroup/cpu.stat")
            values = dict(line.split() for line in stat.read_text().splitlines()) if stat.is_file() else {}
            return getattr(times, "steal", 0), times.idle, int(values.get("throttled_usec", 0))

        def measure(label, rate=0, inject=None):
            initial_cpu = cpu()
            initial_host = host()
            first_position = positions[-1]
            with (root / f"{label}-gpu.log").open("w") as log:
                monitor = subprocess.Popen(["nvidia-smi", "--query-gpu=utilization.decoder,utilization.encoder",
                                            "--format=csv,noheader,nounits", "-l", "1"],
                                           stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
                procs.append(monitor)
            injected_at = []
            started = now()
            if inject is None:
                time.sleep(10)
            else:
                for index in range(10 * rate):
                    due = started + index * (1_000_000 / rate)
                    time.sleep(max(0, (due - now()) / 1_000_000))
                    inject()
                    injected_at.append(now())
            if inject is not None:
                time.sleep(max(0, (started + 10_000_000 - now()) / 1_000_000))
            ended = now()
            final_cpu = cpu()
            stop(monitor)
            procs.remove(monitor)
            gpu_util = [tuple(map(int, line.split(","))) for line in
                        (root / f"{label}-gpu.log").read_text().splitlines()
                        if re.fullmatch(r"\s*\d+\s*,\s*\d+\s*", line)]
            final_host = host()
            last_position = positions[-1]
            seconds = (ended-started)/1e6
            stamps = {}
            trace_rows = rows()
            for entry in trace_rows:
                row = entry.get("picture", {})
                if isinstance(row.get("captured"), int) and started <= row["drawn"] < ended:
                    stamps.setdefault(row["captured"], row)
            pictures = sorted(stamps.values(), key=lambda row: row["drawn"])
            gaps = sorted((b["drawn"]-a["drawn"])/1000 for a,b in zip(pictures,pictures[1:]))
            roles = {}
            cpu_roles = {desktop.pid: 0, daemon.pid: 0, server.pid: 0}
            for pid, (parent, name, value) in final_cpu.items():
                if pid in initial_cpu:
                    usage = (value - initial_cpu[pid][2]) * 100 / seconds
                    roles[name] = roles.get(name, 0) + usage
                    cpu_roles[parent] += usage
            result = {"label": label, "seconds": round(seconds, 3),
                      "unique_draws": len(pictures), "draw_hz": round(len(pictures)/seconds,2),
                      "p95_gap_ms": gaps[math.ceil(.95*len(gaps))-1] if gaps else None,
                      "slot_replacements": sum(row.get("skipped") or 0 for row in pictures),
                      "cpu_per_core_percent": {name:round(value,1) for name,value in roles.items()},
                      "capture_to_draw_p95_ms": sorted((row["drawn"]-row["captured"])/1000 for row in pictures)[math.ceil(.95*len(pictures))-1] if pictures else None}
            input_file = state / "input.jsonl"
            input_rows = [json.loads(line) for line in input_file.read_text().splitlines()] if input_file.exists() else []
            wheel_ids = {
                row["input"]["sent"] for row in trace_rows
                if row.get("input", {}).get("kind") == "wheel" and started <= row["input"]["sent"] < ended
            }
            result.update(
                injected_count=len(injected_at), input_sent=len(wheel_ids),
                daemon_device_injected=len({row["trace"] for row in input_rows
                                            if row.get("stage") == "injected" and row.get("trace") in wheel_ids}),
                injected_gap_ms=pct([b - a for a, b in zip(injected_at, injected_at[1:])]),
                pixels=last_position["y"] - first_position["y"],
                cpu_steal_seconds=round(final_host[0] - initial_host[0], 2),
                cpu_idle_seconds=round(final_host[1] - initial_host[1], 2),
                cpu_throttled_usec=final_host[2] - initial_host[2],
                firefox_animation_frames=last_position["animationFrames"] - first_position["animationFrames"],
                firefox_video_frames=last_position.get("videoFrames", 0) - first_position.get("videoFrames", 0),
                firefox_video_drops=last_position.get("videoDropped", 0) - first_position.get("videoDropped", 0),
                capture_to_draw_p95_ms=pct([row["drawn"] - row["captured"] for row in pictures]),
                stages_p95_ms={
                    "capture_encode": pct([row["encoded"] - row["captured"] for row in pictures if row.get("encoded")]),
                    "relay_receive": pct([row["received"] - row["relayed"] for row in pictures if row.get("relayed")]),
                    "receive_decode": pct([row["decoded"] - row["received"] for row in pictures if row.get("decoded")]),
                    "taken_draw": pct([row["drawn"] - row["taken"] for row in pictures if row.get("taken")]),
                },
            )
            assert pictures or label == "static-idle", label
            assert all(row["decode_started"] for row in pictures)
            draw = next(row["draw"] for row in reversed(trace_rows) if "draw" in row)
            assert draw["decoder"] == "vulkan-video", draw
            assert draw["copies"]["path"] == "vulkan-image", draw
            assert draw["copies"]["gpu_passes"] == draw["copies"]["cpu_copies"] == 0, draw
            engine_rows = {}
            captures = {}
            for entry in (root/"engine.log.moz_log").read_text(errors="replace").splitlines() if (root/"engine.log.moz_log").exists() else []:
                timings = re.search(r"encode capture=(\d+) at=(\d+)", entry)
                packet = re.search(r"packet capture=(\d+) at=(\d+) bytes=(\d+)", entry)
                if timings:
                    capture, submitted = map(int, timings.groups())
                    captures[capture] = submitted
                if packet:
                    capture, encoded, size = map(int, packet.groups())
                    if started <= encoded < ended:
                        engine_rows[capture] = (encoded, size)
            encode_ms = [value[0] - captures[capture] for capture, value in engine_rows.items() if capture in captures]
            capture_encode_ms = [value[0] - capture for capture, value in engine_rows.items()]
            assert engine_rows or label == "static-idle", label
            assert len(encode_ms) >= .95 * len(engine_rows), (label, len(encode_ms), len(engine_rows))
            assert {row["encoder"]["name"] for row in trace_rows if "encoder" in row} == {expected_encoder}
            result.update(
                trial=trial, decoder=draw["decoder"], copies=draw["copies"],
                encode_p50_ms=pct(encode_ms, .5),
                encode_p95_ms=pct(encode_ms),
                capture_encode_p50_ms=pct(capture_encode_ms, .5),
                capture_encode_p95_ms=pct(capture_encode_ms),
                encoder_frames=len(engine_rows),
                encoder_mbit_s=round(8*sum(value[1] for value in engine_rows.values())/seconds/1e6, 4),
                encode=list({row["encoder"]["name"] for row in trace_rows if "encoder" in row}),
                graphics_cpu=round(cpu_roles[server.pid], 1),
                gpui_cpu=round(cpu_roles[desktop.pid], 1),
                server_cpu=round(cpu_roles[daemon.pid], 1),
                decode_p50_ms=pct([row["decoded"]-row["decode_started"] for row in pictures], .5),
                decode_p95_ms=pct([row["decoded"]-row["decode_started"] for row in pictures]),
                capture_to_draw_p50_ms=pct([row["drawn"]-row["captured"] for row in pictures], .5),
                max_gap_ms=round(max(gaps), 2) if gaps else None,
                gpu_util_samples=gpu_util,
                log=str(root),
            )
            with results_file.open("a") as report:
                report.write(json.dumps(result) + "\n")
            print(json.dumps(result), flush=True)
            return result
        print("viewport:", positions[-1], "CPU quota:", cpu_quota(), flush=True)
        print("Daemon startup:", (root/"daemon.log").read_text(errors="replace")[-1200:], flush=True)
        measure("playback-no-input")
        before = positions[-1]
        xdo("windowmove", firefox, 0, 0, "windowraise", firefox, "windowfocus", firefox,
            "mousemove", 590, 470)
        connection = xdisplay.Display(":93")
        pointer = connection.screen().root.query_pointer()
        assert pointer.child and pointer.child.id == int(firefox), (pointer.child, firefox)
        print("XTEST pointer:", pointer.root_x, pointer.root_y, pointer.child.id, flush=True)
        def wheel():
            xtest.fake_input(connection, X.ButtonPress, 5)
            xtest.fake_input(connection, X.ButtonRelease, 5)
            connection.flush()
        scroll = measure("scroll", 60, wheel)
        connection.sync()
        connection.close()
        time.sleep(1)
        after = positions[-1]
        assert after["y"] > before["y"] and scroll["injected_count"] == 600, (before, after, scroll)
        assert scroll["daemon_device_injected"] == 0, scroll
        assert scroll["firefox_video_frames"] > 200, scroll
        pause_video.set()
        wait_for(lambda: positions[-1].get("paused"), 5)
        time.sleep(2)
        idle = measure("static-idle")
        assert idle["firefox_video_frames"] == 0 and idle["pixels"] == 0, idle
        full_engine = (root/"engine.log.moz_log").read_text(errors="replace") if (root/"engine.log.moz_log").exists() else ""
        engine_greetings = [line for line in (root/"daemon.log").read_text(errors="replace").splitlines()
                            if "live video encodes on" in line]
        print("Engine greetings:", engine_greetings, flush=True)
        assert any(expected_encoder + " (" in line for line in engine_greetings), engine_greetings
        if expected_encoder == "h264_nvenc":
            assert all("by cuda-gl: 3 GPU passes, 0 CPU copies" in line
                       for line in engine_greetings if "h264_nvenc (" in line), engine_greetings
            assert not any("GL to CUDA transfer failed" in line for line in full_engine.splitlines())
        elif expected_encoder == "libx264":
            assert all("by readback: 2 GPU passes, 1 CPU copies" in line for line in engine_greetings), engine_greetings
        print("Daemon capture summaries:", [line for line in (root / "daemon.log").read_text().splitlines()
                                             if "browser picture stream" in line])
        app_log = (root / "app.log").read_text(errors="replace")
        assert 'Using "Tesla T4"' in app_log or 'Using "NVIDIA Tesla T4"' in app_log, app_log[-1000:]
        print(json.dumps({"gpu": "NVIDIA Tesla T4", "viewer": "Kanto GPUI X11",
            "pixels_scrolled": after["y"] - before["y"],
            "encoders": list({json.dumps(row["encoder"]) for row in rows() if "encoder" in row}),
            "decoders": list({json.dumps(row["draw"]) for row in rows() if "draw" in row}),
            "logs": str(root)}, indent=2))
    except BaseException:
        for name in ("app.log", "daemon.log", "engine.log.moz_log", "xorg.log"):
            log = root/name
            if log.is_file():
                print(name, log.read_text(errors="replace")[-2800:])
        raise
    finally:
        for process in reversed(procs):
            stop(process)
        if provider is not None:
            provider.stop()
        http.shutdown()
        shutil.rmtree(package)



def run_quality(payload, graphics, vendor, output):
    quality = payload / "quality"
    library = payload / "pkg-x86_64/browser/lib"
    env = dict(os.environ, LD_LIBRARY_PATH=f"{graphics}:{vendor}:{library / 'newer-wins'}:{library}")
    scores = []
    for workload in ("playback", "scroll"):
        reference = quality / f"{workload}.i420"
        with lzma.open(reference.with_suffix(".i420.xz")) as source, reference.open("wb") as target:
            shutil.copyfileobj(source, target)
        for encoder in ("libx264", "h264_nvenc"):
            bitstream = quality / f"{workload}-{encoder}.h264"
            run(str(quality / "codec-quality"), encoder, "1", str(reference), str(bitstream),
                "90", env=env, timeout=65)
            row = {"workload": workload, "encoder": encoder,
                   "mbit_s": bitstream.stat().st_size * 8 / 1.5e6}
            for metric, pattern in (("ssim", r"All:([\d.]+)"), ("psnr", r"average:([\d.]+)")):
                args = ["ffmpeg", "-nostdin", "-hide_banner", "-threads", "1", "-i", str(bitstream),
                        "-f", "rawvideo", "-pix_fmt", "yuv420p", "-s", "1204x816", "-r", "60",
                        "-i", str(reference), "-filter_complex_threads", "1", "-filter_complex",
                        f"[0:v]settb=1/60,setpts=N[a];[1:v]settb=1/60,setpts=N[b];[a][b]{metric}",
                        "-an", "-shortest", "-f", "null", "-"]
                row[metric] = float(re.findall(pattern, run(*args, capture_output=True, timeout=65).stderr)[-1])
            scores.append(row)
            print(json.dumps(row), flush=True)
    (output / "quality.json").write_text(json.dumps(scores, indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sha256", required=True, help="SHA-256 of the joined input archive")
    parser.add_argument("--output", type=Path, required=True, help="new directory for logs and results")
    parser.add_argument("parts", type=Path, nargs="+", help="the archive or its numbered parts")
    args = parser.parse_args()
    output = args.output.resolve()
    output.mkdir(parents=True)
    install_dependencies()
    with tempfile.TemporaryDirectory(prefix="kanto-t4-payload-") as temporary:
        payload = Path(temporary) / "payload"
        extract_payload(args.parts, args.sha256, payload)
        print("Engine revision:", (payload / "engine-revision").read_text().strip(), flush=True)
        fixtures = load_fixtures(payload)
        gpu = setup_gpu(payload)
        for trial, encoder in enumerate(("libx264", "h264_nvenc", "h264_nvenc", "libx264"), 1):
            run_trial(payload, gpu, fixtures, output / "timings.jsonl", trial, encoder)
        run_quality(payload, gpu[0], gpu[1], output)
    print("NVENC MATCHED RUNS COMPLETE", flush=True)


if __name__ == "__main__":
    main()

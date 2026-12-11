"""Measure GPUI native and H.264 playback in the current Windows desktop session."""

import argparse
import colorsys
from contextlib import ExitStack
import ctypes
import http.cookiejar
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
import re
from pathlib import Path
import secrets
import statistics
import subprocess
import tempfile
import threading
import time
import urllib.request

from PIL import Image, ImageGrab
import psutil
import pyautogui as gui

from tests import browser_launch_check as launch
from tests.native_app_fixture import LoopbackReasoningProvider

FINAL_Y = 48000
WINDOW_SECONDS = 6
HZ = 60
LOCAL_GREETING = "native local greeting"
LOCAL_DRAW = "drew its first local picture"


def now_us():
    return time.perf_counter_ns() // 1000


def wait(check, description, timeout=30):
    until = time.monotonic() + timeout
    while time.monotonic() < until:
        result = check()
        if result:
            return result
        time.sleep(0.1)
    raise RuntimeError(description)


def trace(path):
    if not path.exists():
        return []
    return [
        json.loads(line)
        for line in path.read_text(encoding="utf-8").splitlines()
        if line.endswith("}")
    ]


def fixture(video, stack):
    position = []
    match_rows = threading.Event()
    page = b"""<!doctype html><meta charset=utf-8><title>Native browser frame rows</title>
<style>html,body{margin:0;background:white}
section{height:64px;box-sizing:border-box;padding:10px 230px;border-bottom:2px solid black}
video{position:fixed;top:100px;left:0;width:200px}</style>
<video autoplay playsinline muted loop src=/loop.webm></video><main></main>
<script>
document.querySelector('main').innerHTML = Array.from({length:2000}, (_, i) =>
  `<section style="background:hsl(${i*29%360} 65% ${54+i%5*6}%)">Row ${i}</section>`).join('');
const mark = () => navigator.sendBeacon('/position', JSON.stringify({
  y:scrollY,width:innerWidth,height:innerHeight,dpr:devicePixelRatio,
  video:document.querySelector('video').currentTime
}));
addEventListener('scroll', mark); setInterval(mark, 200);
fetch('/match-rows').then(r => r.text()).then(y => {
  scrollTo({top:Number(y), behavior:'instant'});
  mark();
});
</script>"""

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path == "/match-rows":
                match_rows.wait(120)
                body, media = str(FINAL_Y).encode(), "text/plain"
            elif self.path == "/loop.webm":
                body, media = video, "video/webm"
            else:
                body, media = page, "text/html"
            self.send_response(200)
            self.send_header("Content-Type", media)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            try:
                self.wfile.write(body)
            except (BrokenPipeError, ConnectionResetError):
                pass

        def do_POST(self):
            report = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            report["at"] = now_us()
            position.append(report)
            self.send_response(204)
            self.end_headers()

        def log_message(self, *_):
            pass

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    stack.callback(server.server_close)
    stack.callback(server.shutdown)
    stack.callback(match_rows.set)
    return f"http://127.0.0.1:{server.server_port}/", position, match_rows


def app_window(pid):
    from ctypes import wintypes

    user = ctypes.windll.user32
    candidates = []

    @ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    def visit(handle, _):
        owner = wintypes.DWORD()
        user.GetWindowThreadProcessId(handle, ctypes.byref(owner))
        if owner.value == pid and user.IsWindowVisible(handle):
            rect = wintypes.RECT()
            origin = wintypes.POINT()
            if user.GetClientRect(handle, ctypes.byref(rect)) and user.ClientToScreen(
                handle, ctypes.byref(origin)
            ) and rect.right > 300 and rect.bottom > 300:
                candidates.append((origin.x, origin.y, rect.right, rect.bottom))
        return True

    user.EnumWindows(visit, 0)
    return max(candidates, key=lambda rect: rect[2] * rect[3], default=None)


def diagnose_window(process, out):
    if (out / "browser.png").is_file():
        return
    try:
        window = app_window(process.pid)
        if window:
            x, y, width, height = window
            ImageGrab.grab(bbox=(x, y, x + width, y + height)).save(out / "window-on-failure.png")
    except Exception as error:
        print(f"Could not save the GPUI window for diagnosis: {error}", flush=True)


def page_rect(window, area):
    x, y, width, height = window
    scale_x = width / area["windowWidth"]
    scale_y = height / area["windowHeight"]
    left = x + round(area["x"] * scale_x)
    top = y + round(area["y"] * scale_y)
    right = left + round(area["width"] * scale_x)
    bottom = top + round(area["height"] * scale_y)
    if not (x <= left < right <= x + width and y <= top < bottom <= y + height):
        raise RuntimeError(f"the GPUI page {area} does not fit its window {window}")
    return left, top, right, bottom


def capture_page(process, area, path):
    window = wait(lambda: app_window(process.pid), "GPUI has no visible window")
    ImageGrab.grab(bbox=page_rect(window, area)).save(path)


def leader(key):
    gui.hotkey("ctrl", "space")
    time.sleep(0.25)
    gui.press(key)
    time.sleep(0.4)


def open_page(url):
    leader("n")
    leader("a")
    gui.hotkey("ctrl", "a")
    gui.write(url, interval=0.02)
    gui.press("enter")


def configure_engine_logging(post, data, out, software):
    profiles = post("/api/browser/profiles", {})["Ok"]
    defaults = next(profile for profile in profiles["profiles"]
                    if profile["id"] == profiles["default_profile"])
    folder = Path(defaults["folder_path"]).resolve()
    if not folder.is_relative_to(data / "browser" / "profiles"):
        raise RuntimeError(f"the test profile is outside its disposable data directory: {folder}")
    folder.mkdir(parents=True, exist_ok=True)
    log_path = json.dumps(str(out / "engine.log"))
    # The daemon deliberately clears its environment before starting the helper.
    # Firefox's own logging prefs apply to the test profile before its first paint.
    prefs = [
        'user_pref("logging.config.clear_on_startup", false);',
        f'user_pref("logging.config.LOG_FILE", {log_path});',
        'user_pref("logging.config.add_timestamp", true);',
        'user_pref("logging.config.sync", true);',
        'user_pref("logging.AgentFoxVideo", 5);',
    ]
    prefs.append(f'user_pref("gfx.webrender.software", {str(software).lower()});')
    prefs.append('user_pref("layers.d3d11.force-warp", false);')
    (folder / "user.js").write_text("\n".join(prefs) + "\n", encoding="utf-8")


def settled_capture_size(app_trace, expected):
    pictures = {}
    for row in trace(app_trace):
        picture = row.get("picture", {})
        if picture.get("captured"):
            pictures.setdefault(picture["captured"], picture)
    if not pictures:
        return None

    latest = next(reversed(pictures.values()))["drawn"]
    recent = [p for p in pictures.values() if p["drawn"] >= latest - 1_250_000]
    if latest - recent[0]["drawn"] < 700_000 or now_us() - latest >= 500_000:
        return None
    if any((p["relayed"] == 0) != (expected == "local") for p in recent):
        return None
    sizes = {(p["width"], p["height"]) for p in recent}
    if len(sizes) == 1:
        return sizes.pop()
    return None


def measure(cpu, app_trace, expected, workload, capture_size):
    before = sum(cpu.cpu_times()[:2])
    start = now_us()
    if workload == "scroll+video":
        for index in range(WINDOW_SECONDS * HZ):
            delay = (start + round(index * 1_000_000 / HZ) - now_us()) / 1_000_000
            if delay > 0:
                time.sleep(delay)
            # One Windows wheel detent has 120 units.
            ctypes.windll.user32.mouse_event(0x0800, 0, 0, -120, 0)
    else:
        time.sleep(WINDOW_SECONDS)
    end = now_us()
    after = sum(cpu.cpu_times()[:2])

    records = trace(app_trace)
    pictures = {}
    for row in records:
        picture = row.get("picture")
        if picture and picture["captured"] and start <= picture["drawn"] < end:
            pictures.setdefault(picture["captured"], picture)
    paths = {"local" if picture["relayed"] == 0 else "h264" for picture in pictures.values()}
    if paths != {expected} or len(pictures) < 10:
        raise RuntimeError(f"{workload}: expected sustained {expected} playback; "
                           f"saw {paths} and {len(pictures)} paints")
    sizes = {(p["width"], p["height"]) for p in pictures.values()}
    if sizes != {capture_size}:
        raise RuntimeError(f"{workload}: capture changed from {capture_size} to {sorted(sizes)}")
    ages = [(p["drawn"] - p["captured"]) / 1000 for p in pictures.values()]
    if min(ages) < 0:
        raise RuntimeError("the capture and paint clocks differ")
    return end, {
        "workload": workload,
        "wheel_events_sent": sum(
            event["kind"] == "wheel" and start <= event["sent"] < end
            for row in records if (event := row.get("input"))
        ),
        "capture_sizes": [capture_size],
        "paints_per_second": len(pictures) * 1_000_000 / (end - start),
        "capture_to_paint_ms_p50": statistics.median(ages),
        "capture_to_paint_ms_p95": statistics.quantiles(ages, n=20, method="inclusive")[18],
        "gpui_cpu_percent_one_core": (after - before) * 100_000_000 / (end - start),
    }


def run_trial(package, app, mode, out, video, software):
    out.mkdir(parents=True)
    with tempfile.TemporaryDirectory(prefix="kzb-") as tmp, ExitStack() as stack:
        work = Path(tmp).resolve()
        url, positions, match_rows = fixture(video, stack)
        stack.callback(lambda: (out / "positions.json").write_text(json.dumps(positions)))
        env = {key: value for key, value in os.environ.items() if not key.startswith("KANTO_")}
        config = work / "config" / "kanto"
        config.mkdir(parents=True)
        (config / "desktop-settings.json").write_text('{"setup_seen":true}')
        env.update(
            HOME=str(work), XDG_CONFIG_HOME=str(config.parent),
            XDG_CACHE_HOME=str(work / "cache"), XDG_STATE_HOME=str(work / "state"),
            KANTO_DATA_DIR=str(work / "data"), KANTO_DAEMON_PORT=str(launch.free_port()),
            KANTO_BROWSER_LOCAL_FRAMES="0" if mode == "h264" else "1",
            KANTO_DAEMON_EXE=str(package / f"kanto-daemon{launch.EXE}"),
            KANTO_BROWSER_APP_TRACE=str(out / "app.jsonl"),
            RUST_LOG="info,kanto_runtime::execution::browser::screen=debug",
        )
        if mode == "refusal":
            env["KANTO_BENCH_REFUSE_NATIVE_FRAMES"] = "1"
        env["KANTO_PUBLIC_ORIGIN"] = f"http://localhost:{env['KANTO_DAEMON_PORT']}"
        log = stack.enter_context((out / "daemon.log").open("w"))
        daemon = launch.spawn_daemon(package, work, env, log)
        stack.callback(launch.stop, daemon)
        opener = urllib.request.build_opener(
            urllib.request.ProxyHandler({}),
            urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()),
        )
        headers = {"Content-Type": "application/json", "Origin": env["KANTO_PUBLIC_ORIGIN"]}

        def post(path, payload):
            request = urllib.request.Request(
                env["KANTO_PUBLIC_ORIGIN"] + path, json.dumps(payload).encode(), headers,
                method="POST",
            )
            with opener.open(request, timeout=30) as response:
                return json.load(response)

        token = Path(env["KANTO_DATA_DIR"]) / "initialization-token"
        launch.wait_ready(daemon, post, 120, token)
        setup = post("/api/provider/setup/complete", {"request": {
            "initialization_token": token.read_text().strip(),
            "username": "latency", "password": secrets.token_urlsafe(24),
        }})
        if "Err" in setup:
            raise RuntimeError(setup)
        binding = post("/api/auth/status", {})["binding"]
        headers.update({
            "x-kanto-runtime": binding["runtime_id"],
            "x-kanto-principal": binding["principal_id"],
            "x-kanto-session": binding["session_id"],
        })
        configure_engine_logging(post, Path(env["KANTO_DATA_DIR"]), out, software)
        provider = LoopbackReasoningProvider(name="Native frame benchmark").start()
        stack.callback(provider.stop)
        account = post("/api/provider/accounts/connect", {"request": {
            "operation_id": "native-frame-benchmark", "expected_revision": None,
            "id": "", "provider_id": "custom", "label": "Native frame benchmark",
            "credential": provider.credential(),
        }})
        if "Err" in account:
            raise RuntimeError(account)

        desktop_log = stack.enter_context((out / "desktop.log").open("w"))
        process = subprocess.Popen([str(app)], env=env, cwd=work,
                                   stdout=desktop_log, stderr=desktop_log,
                                   creationflags=subprocess.CREATE_NEW_PROCESS_GROUP)
        stack.callback(launch.stop, process)
        stack.callback(diagnose_window, process, out)
        x, y, w, h = wait(lambda: app_window(process.pid), "the GPUI window did not start", 60)
        gui.click(x + w // 2, y + min(50, h // 2))
        time.sleep(5)
        open_page(url)
        app_trace = out / "app.jsonl"
        wait(lambda: positions and positions[-1]["video"] > 0,
             "the GPUI browser did not navigate to the playing fixture", 45)
        area = wait(lambda: next((row["area"] for row in reversed(trace(app_trace))
                                  if "area" in row), None), "GPUI did not show the browser panel")
        renderer = wait(lambda: next((row["gpu"] for row in trace(app_trace) if "gpu" in row), None),
                        "GPUI did not report its Direct3D adapter")
        print(f"{mode} GPUI adapter: {renderer}", flush=True)
        adapter = renderer["device_name"]
        if not software and (renderer["is_software_emulated"]
                             or not re.search(r"NVIDIA|AMD|Radeon", adapter, re.I)
                             or re.search(r"Basic Render|WARP", adapter, re.I)):
            raise RuntimeError(f"GPUI did not select the rental's NVIDIA or AMD GPU: {adapter}")

        if mode == "local":
            wait(lambda: "a viewer on this machine draws the browser's pictures itself"
                 in (out / "daemon.log").read_text(errors="replace"),
                 "the daemon did not receive a successful native draw")

        if mode == "refusal":
            wait(lambda: "unsupported native frame greeting"
                 in (out / "desktop.log").read_text(errors="replace"),
                 "the engine did not explicitly refuse the admitted desktop")
        expected = "local" if mode == "local" else "h264"
        capture_size = wait(lambda: settled_capture_size(app_trace, expected),
                            f"the {expected} capture did not settle at one size")
        window = wait(lambda: app_window(process.pid), "GPUI has no visible window")
        left, top, right, bottom = page_rect(window, area)
        gui.moveTo((left + right) // 2, (top + bottom) // 2)
        cpu = psutil.Process(process.pid)
        start_video = positions[-1]["video"]
        idle_end, idle = measure(cpu, app_trace, expected, "idle+video", capture_size)
        idle_page = wait(lambda: positions[-1] if positions[-1]["at"] >= idle_end else None,
                         "no idle video progress sample")
        if idle_page["video"] == start_video or idle["wheel_events_sent"]:
            raise RuntimeError("idle trial did not play video without wheel input")
        end, scroll = measure(cpu, app_trace, expected, "scroll+video", capture_size)

        def settled_position():
            recent = positions[-4:]
            if (len(recent) == 4 and recent[0]["at"] > end
                    and recent[-1]["at"] - recent[0]["at"] >= 450_000
                    and all(p["y"] == recent[-1]["y"] for p in recent)):
                return recent[-1]

        # The GPUI input queue can still send wheel events after the injection loop.
        # Let those finish before jumping to the common position for screenshots.
        scrolled = wait(settled_position, "the wheel load did not settle", 10)
        if scrolled["y"] < 1000:
            raise RuntimeError(f"the timed wheel load did not scroll: {scrolled}")
        match_rows.set()
        matched = wait(lambda: positions[-1] if positions[-1]["y"] == FINAL_Y else None,
                       "the page did not reach the common screenshot position")
        wait(lambda: any(
            picture.get("captured") and picture["captured"] > matched["at"]
            and (picture["relayed"] == 0) == (expected == "local")
            for row in trace(app_trace) if (picture := row.get("picture"))
        ), "the desktop did not paint a live frame after the fixture matched rows")
        area = next(row["area"] for row in reversed(trace(app_trace)) if "area" in row)
        screenshot = out / "browser.png"

        def painted_rows():
            capture_page(process, area, screenshot)
            try:
                matched_rows(screenshot)
            except RuntimeError:
                return False
            return True

        # A newly captured frame can still contain the previous scroll position.
        # The screenshot must show the fixture rows, not just have a fresh timestamp.
        wait(painted_rows, "the GPUI window did not show the common screenshot rows", 12)

        engine = "\n".join(p.read_text(errors="replace") for p in out.glob("engine.log*"))
        desktop = (out / "desktop.log").read_text(errors="replace")
        encoders = list(dict.fromkeys(re.findall(r"AgentFoxVideo: (.+? \(hardware\)|.+? \(software\)), pictures by (.+)", engine)))
        decoders = list(dict.fromkeys(line.split("live video decoder chosen", 1)[-1].strip()
                                      for line in desktop.splitlines()
                                      if "live video decoder chosen" in line))
        dxva = "Media Foundation decodes H.264 on the video hardware" in desktop
        if mode == "local":
            if LOCAL_GREETING not in engine or LOCAL_DRAW not in engine:
                raise RuntimeError("missing native negotiation or renderer confirmation in the engine log")
            used_software = "using the software WebRender native BGRA pool" in engine
            if software != used_software:
                raise RuntimeError("native capture used a different compositor than requested")
            released = set()
            reused = 0
            for operation, viewer, generation, slot in re.findall(
                r"native (release|reuse) viewer=(\d+) binding=(\d+) slot=(\d+)", engine
            ):
                key = (viewer, generation, slot)
                if operation == "release":
                    released.add(key)
                else:
                    if key not in released:
                        raise RuntimeError(f"a native slot was sent again before release: {key}")
                    released.remove(key)
                    reused += 1
            if reused < 3:
                raise RuntimeError(f"only {reused} ordered native release/reuse cycles observed")
        else:
            reused = 0
        result = {
            "mode": mode, "browser_renderer": "software WebRender" if software else "GPU WebRender",
            "area": area, "fixture": positions[-1], "viewport_after_wheel": scrolled,
            "renderer": renderer, "ordered_native_slot_reuses": reused,
            "encoder_log": encoders, "decoder_log": decoders, "dxva_probe_passed": dxva,
            "phases": {"idle+video": idle, "scroll+video": scroll},
        }
        (out / "measurements.json").write_text(json.dumps(result, indent=2))
        return result


def row_edges(path):
    with Image.open(path) as source:
        image = source.convert("RGB")
    width, height = image.size
    columns = (width * 2 // 3, width * 3 // 4, width * 4 // 5)
    # The fixture has full-width two-pixel black rules between brightly colored rows.
    edges = []
    dark_before = False
    for y in range(5, height - 5):
        # A two-pixel source rule can be filtered down to one gray display pixel.
        dark = all(max(image.getpixel((x, y))) < 75 for x in columns)
        if dark and not dark_before:
            edges.append(y)
        dark_before = dark
    colors = []
    for a, b in zip([0, *edges], [*edges, height]):
        if b - a >= 10:
            mid = (a + b) // 2
            colors.append(tuple(
                round(statistics.median(image.getpixel((x, mid))[channel] for x in columns))
                for channel in range(3)
            ))
    return image.size, edges, colors


def matched_rows(path):
    size, edges, colors = row_edges(path)
    if len(edges) < 4:
        raise RuntimeError(f"{path} did not show enough fixture rows: {edges}")
    first_row = FINAL_Y // 64
    for index, color in enumerate(colors, first_row):
        h, lightness = (index * 29 % 360) / 360, (54 + index % 5 * 6) / 100
        expected = colorsys.hls_to_rgb(h, lightness, 0.65)
        if max(abs(actual - reference * 255) for actual, reference in zip(color, expected)) > 35:
            raise RuntimeError(f"{path} does not show fixture row {index}: {color}")
    return size, edges, colors


def compare_rows(local, encoded):
    lsize, lrows, lcolors = matched_rows(local)
    esize, erows, ecolors = matched_rows(encoded)
    if lsize != esize or len(lrows) != len(erows):
        raise RuntimeError(f"non-matching screenshot row coverage: {lsize, lrows} vs {esize, erows}")
    if any(abs(a - b) > 1 for a, b in zip(lrows, erows)):
        raise RuntimeError(f"local rows {lrows} do not match H.264 rows {erows}")
    if len(lcolors) != len(ecolors) or any(
        max(abs(a - b) for a, b in zip(local_color, encoded_color)) > 35
        for local_color, encoded_color in zip(lcolors, ecolors)
    ):
        raise RuntimeError(f"the two screenshots show different rows: {lcolors} vs {ecolors}")


def run_pairs(package, desktop, output, video, software):
    results = []
    for index in range(4):
        order = ("h264", "local") if index % 2 == 0 else ("local", "h264")
        pair = output / str(index + 1)
        records = {
            mode: run_trial(package, desktop, mode, pair / mode, video, software)
            for mode in order
        }
        compare_rows(pair / "local/browser.png", pair / "h264/browser.png")
        local, encoded = records["local"], records["h264"]
        if any(local["fixture"][key] != encoded["fixture"][key]
               for key in ("width", "height", "dpr", "y")):
            raise RuntimeError("the two trials did not have a matched viewport")
        if local["renderer"] != encoded["renderer"]:
            raise RuntimeError("GPUI used different renderers for the two paths")
        if local["phases"]["scroll+video"]["capture_sizes"] != encoded["phases"]["scroll+video"]["capture_sizes"]:
            raise RuntimeError("the two trials did not use the same capture size")
        results.append(records)
        (output / "pairs.json").write_text(json.dumps(results, indent=2), encoding="utf-8")
        print(f"Pair {index + 1}: viewport, row-750 screenshots and native release/reuse passed.",
              flush=True)
    return results


def summarize(output, pairs, refusal, issues):
    table = ["# Kanto Windows GPU playback", "",
             "| Path | Load | Paints/s | p50 (ms) | p95 (ms) | GPUI CPU (% of one core) |",
             "|---|---|---:|---:|---:|---:|"]
    for mode in ("local", "h264", "refusal"):
        trials = [refusal] if mode == "refusal" and refusal else [
            pair[mode] for pair in pairs if mode in pair
        ]
        if not trials:
            continue
        for phase in ("idle+video", "scroll+video"):
            keys = ("paints_per_second", "capture_to_paint_ms_p50", "capture_to_paint_ms_p95",
                    "gpui_cpu_percent_one_core")
            values = [statistics.median(trial["phases"][phase][key] for trial in trials)
                      for key in keys]
            table.append(f"| {mode} | {phase} | " + " | ".join(f"{value:.2f}" for value in values) + " |")
    if pairs:
        local = pairs[0]["local"]
        table += ["", f"Browser compositor: {local['browser_renderer']}",
                  f"GPUI adapter: {local['renderer']['device_name']} ({local['renderer']['driver_info']})",
                  f"Matched row-750 screenshot pairs: {len(pairs)}",
                  "Ordered native slot reuses: "
                  + str(sum(pair["local"]["ordered_native_slot_reuses"] for pair in pairs))]
    if refusal:
        table.append("Explicit refusal: H.264 continued painting and passed its own row-750 screenshot.")
    for mode in ("h264", "refusal"):
        trials = [refusal] if mode == "refusal" and refusal else [
            pair[mode] for pair in pairs if mode in pair
        ]
        if trials:
            encoders = list(dict.fromkeys(f"{name}; {copies}" for trial in trials
                                          for name, copies in trial["encoder_log"]))
            decoders = list(dict.fromkeys(entry for trial in trials for entry in trial["decoder_log"]))
            table += ["", f"{mode} encoder: " + (" / ".join(encoders) or "not observed"),
                      f"{mode} decoder: " + (" / ".join(decoders) or "not observed"),
                      f"{mode} Media Foundation DXVA probe: "
                      + f"{sum(trial['dxva_probe_passed'] for trial in trials)}/{len(trials)} trials"]
    table += ["", "Acceptance: " + ("FAIL" if issues else "PASS")]
    table.extend(f"- {issue}" for issue in issues)
    summary = "\n".join(table) + "\n"
    (output / "summary.md").write_text(summary, encoding="utf-8")
    print(summary, flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=Path)
    parser.add_argument("desktop", type=Path)
    parser.add_argument("video", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--software", action="store_true", help="hosted software WebRender dry-run")
    args = parser.parse_args()
    gui.PAUSE = 0
    gui.FAILSAFE = False
    ctypes.windll.user32.SetProcessDPIAware()
    package, desktop, output = args.package.resolve(), args.desktop.resolve(), args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    video = args.video.read_bytes()
    issues = []
    pairs = []
    refusal = None
    try:
        pairs = run_pairs(package, desktop, output, video, args.software)
    except Exception as error:
        issues.append(f"{type(error).__name__}: {error}")
        if (output / "pairs.json").is_file():
            pairs = json.loads((output / "pairs.json").read_text(encoding="utf-8"))
    try:
        refusal = run_trial(package, desktop, "refusal", output / "refusal", video, args.software)
    except Exception as error:
        issues.append(f"Refusal trial: {type(error).__name__}: {error}")

    if not args.software and any(
        not any("(hardware)" in encoder for encoder, _ in pair["h264"]["encoder_log"])
        for pair in pairs
    ):
        issues.append("At least one GPU H.264 trial did not report a hardware Media Foundation encoder.")
    summarize(output, pairs, refusal, issues)
    return 1 if issues else 0


if __name__ == "__main__":
    raise SystemExit(main())

"""Measure the real GPUI window with the same playing page and wheel load in both modes."""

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
    if launch.WINDOWS:
        return time.perf_counter_ns() // 1000
    return time.clock_gettime_ns(time.CLOCK_MONOTONIC) // 1000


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
    # The desktop may be writing the final record as we read the trace.
    complete_records = path.read_bytes().split(b"\n")[:-1]
    return [json.loads(line) for line in complete_records]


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
    """Visible client rectangle, in the coordinate space used for the mouse."""
    if launch.WINDOWS:
        from ctypes import wintypes

        user = ctypes.windll.user32
        found = []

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
                    found.append((origin.x, origin.y, rect.right, rect.bottom))
            return True

        user.EnumWindows(visit, 0)
        return max(found, key=lambda rect: rect[2] * rect[3], default=None)

    window = mac_window(pid)
    if window:
        return window[0]


def mac_window(pid):
    import Quartz

    windows = Quartz.CGWindowListCopyWindowInfo(
        Quartz.kCGWindowListOptionOnScreenOnly, Quartz.kCGNullWindowID
    )
    for window in windows:
        if window.get("kCGWindowOwnerPID") == pid and window.get("kCGWindowLayer") == 0:
            rect = window["kCGWindowBounds"]
            bounds = tuple(int(rect[key]) for key in ("X", "Y", "Width", "Height"))
            if bounds[2] > 300 and bounds[3] > 300:
                return bounds, window["kCGWindowNumber"]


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
    content_y = y
    if not launch.WINDOWS:
        # Quartz reports the frame including the title bar. The GPUI viewport
        # starts below it, with the same backing scale on both axes.
        scale_y = scale_x
        content_y += height - round(area["windowHeight"] * scale_y)
    left = x + round(area["x"] * scale_x)
    top = content_y + round(area["y"] * scale_y)
    right = left + round(area["width"] * scale_x)
    bottom = top + round(area["height"] * scale_y)
    if not (x <= left < right <= x + width and y <= top < bottom <= y + height):
        raise RuntimeError(f"the GPUI page {area} does not fit its window {(x, y, width, height)}")
    return left, top, right, bottom


def capture_page(process, area, path):
    window = wait(lambda: app_window(process.pid), "GPUI has no visible window")
    bounds = page_rect(window, area)
    if launch.WINDOWS:
        ImageGrab.grab(bbox=bounds).save(path)
        return

    # Read the composited display. An isolated WindowServer capture can show
    # older GPUI state even while the desktop is presenting fresh Metal frames.
    with ImageGrab.grab() as display:
        desktop = gui.size()
        scale_x, scale_y = display.width / desktop.width, display.height / desktop.height

        def pixels(rect):
            left, top, right, bottom = rect
            return (round(left * scale_x), round(top * scale_y),
                    round(right * scale_x), round(bottom * scale_y))

        x, y, width, height = window
        display.crop(pixels((x, y, x + width, y + height))).save(path.with_name("gpui-window.png"))
        display.crop(pixels(bounds)).save(path)


def compare_window_capture(process, area, screenshot):
    """Archive the old capture method alongside the matching display capture."""
    window, window_id = wait(lambda: mac_window(process.pid), "GPUI has no visible window")
    whole = screenshot.with_name("isolated-window.png")
    crop = screenshot.with_name("isolated-browser.png")
    subprocess.run(["/usr/sbin/screencapture", "-x", "-o", f"-l{window_id}", str(whole)],
                   check=True, timeout=8)
    with Image.open(whole) as image:
        x, y, width, height = window
        left, top, right, bottom = page_rect(window, area)
        scale_x, scale_y = image.width / width, image.height / height
        image.crop((round((left - x) * scale_x), round((top - y) * scale_y),
                    round((right - x) * scale_x), round((bottom - y) * scale_y))).save(crop)
    compare_rows(screenshot, crop)


def leader(key):
    gui.hotkey("ctrl", "space")
    time.sleep(0.25)
    gui.press(key)
    time.sleep(0.4)


def open_page(url):
    leader("n")
    navigate(url)


def dismiss_local_network_prompt():
    # The hosted agent sometimes asks to discover LAN peers. Our owned
    # fixture uses loopback, so deny that prompt without granting LAN access.
    folder = Path(__file__).parent
    screen = ImageGrab.grab()
    for title in ("macos-local-network-prompt.png", "macos-local-network-short-title.png"):
        try:
            sentence = gui.locate(str(folder / title), screen, grayscale=True, confidence=0.95)
        except gui.ImageNotFoundException:
            continue
        if sentence is not None:
            break
    else:
        return False
    left = max(0, sentence.left - 48)
    top = sentence.top + 55
    region = screen.crop((left, top, sentence.left + 120, sentence.top + 130))
    try:
        button = gui.locate(str(folder / "macos-deny-local-network.png"), region,
                            grayscale=True, confidence=0.95)
    except gui.ImageNotFoundException:
        return False
    if button is None:
        return False
    x, y = gui.center(button)
    size = gui.size()
    gui.click(round((left + x) * size.width / screen.width),
              round((top + y) * size.height / screen.height))
    print("Dismissed the hosted local-network prompt without granting access.", flush=True)
    return True


def navigate(url):
    leader("a")
    gui.hotkey("ctrl" if launch.WINDOWS else "command", "a")
    gui.write(url, interval=0.02)
    gui.press("enter")


def configure_engine_logging(post, data, out, mode):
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
    if mode != "diagnose-warp":
        prefs.append('user_pref("gfx.webrender.software", true);')
    if mode == "diagnose-warp":
        prefs += [
            'user_pref("gfx.webrender.all", true);',
            'user_pref("layers.d3d11.force-warp", true);',
        ]
    (folder / "user.js").write_text("\n".join(prefs) + "\n", encoding="utf-8")


def wheel_down():
    if launch.WINDOWS:
        # One Windows wheel detent has 120 units. PyAutoGUI passes its
        # argument through as raw dwData, rather than converting detents.
        ctypes.windll.user32.mouse_event(0x0800, 0, 0, -120, 0)
    else:
        gui.scroll(-1)


def fix_macos_viewport(pid, target_height=620):
    # The desktop normally fills the runner display. The usable bounds can
    # change slightly as the shell updates the menu bar or Dock between trials.
    for _ in range(3):
        frame = wait(lambda: app_window(pid), "the GPUI window is not visible")
        x, y, width, height = frame
        if height == target_height:
            return
        gui.moveTo(x + width // 2, y + height - 2)
        gui.dragRel(0, target_height - height, duration=0.5, button="left")
        time.sleep(0.4)
    frame = app_window(pid)
    if not frame or frame[3] != target_height:
        raise RuntimeError(f"could not set the fixed GPUI window height: {frame}")


def verify_native_disconnect(process, out, app_trace, trigger, previous_size):
    engine_log = next(path for path in out.glob("engine.log-main.*.moz_log")
                      if LOCAL_DRAW in path.read_text(errors="replace"))
    pid = int(engine_log.name.split(".")[-2])
    engine = psutil.Process(pid)
    initial_log = engine_log.read_text(errors="replace")
    if LOCAL_GREETING not in initial_log:
        raise RuntimeError("the native viewer did not authenticate before disconnect")
    if "packet capture=" not in initial_log:
        raise RuntimeError("the browser did not encode video before the native handoff")

    def pictures_since(start, native):
        pictures = {}
        for row in trace(app_trace):
            picture = row.get("picture", {})
            if (picture.get("captured", 0) > start
                    and (picture["relayed"] == 0) == native):
                pictures.setdefault(picture["captured"], picture)
        return list(pictures.values())

    # Resize while native so the encoder active before the handoff is no
    # longer configured for the viewport when the viewer disconnects.
    resize_started = now_us()
    fix_macos_viewport(process.pid, 560)

    def resized_native():
        pictures = pictures_since(resize_started, native=True)
        if not pictures:
            return
        last = pictures[-1]
        size = last["width"], last["height"]
        if size == previous_size:
            return
        # The engine can paint several sizes as the window resize propagates.
        # Wait for a continuous second at the final native capture size.
        for picture in reversed(pictures[:-1]):
            if (picture["width"], picture["height"]) != size:
                break
            if last["captured"] - picture["captured"] >= 1_000_000:
                return size

    size = wait(resized_native, "the native viewer did not paint the resized browser")
    retirement = "retired the previous VideoToolbox encoder"
    count_before = engine_log.read_text(errors="replace").count(retirement)
    dropped_at = now_us()
    trigger.touch()
    wait(lambda: "benchmark native viewer disconnected"
         in (out / "desktop.log").read_text(errors="replace"),
         "GPUI did not disconnect its native viewer")

    def restarted():
        if not engine.is_running() or engine.status() == psutil.STATUS_ZOMBIE:
            raise RuntimeError(f"AgentFox process {pid} died after native disconnect")
        frames = pictures_since(dropped_at, native=False)
        if len(frames) >= 60 and frames[-1]["drawn"] - frames[0]["drawn"] >= 3_000_000:
            return frames

    frames = wait(restarted, "the same AgentFox process did not resume H.264 playback")
    log = engine_log.read_text(errors="replace")
    if log.count(retirement) <= count_before:
        raise RuntimeError("disconnect did not exercise replacement of the old encoder")
    if any((p["width"], p["height"]) != size for p in frames):
        raise RuntimeError(f"H.264 did not paint the resized viewport {size}")
    result = {"engine_pid": pid, "capture_size": size, "resumed_h264_paints": len(frames),
              "native_disconnect": True, "video_encoder_replaced": True}
    (out / "disconnect.json").write_text(json.dumps(result, indent=2) + "\n")
    print("Native disconnect regression:", json.dumps(result), flush=True)


def run_trial(package, app, mode, out, video, *, disconnect=False):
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
            KANTO_BROWSER_LOCAL_FRAMES="0" if mode in ("h264", "diagnose-warp") else "1",
            KANTO_DAEMON_EXE=str(package / f"kanto-daemon{launch.EXE}"),
            KANTO_BROWSER_APP_TRACE=str(out / "app.jsonl"),
            RUST_LOG="info,kanto_runtime::execution::browser::screen=debug",
        )
        if mode == "refusal":
            env["KANTO_BENCH_REFUSE_NATIVE_FRAMES"] = "1"
        if disconnect:
            trigger = work / "disconnect-native"
            env["KANTO_BENCH_DISCONNECT_NATIVE_FRAMES"] = str(trigger)
        env["KANTO_PUBLIC_ORIGIN"] = f"http://localhost:{env['KANTO_DAEMON_PORT']}"
        log = stack.enter_context((out / "daemon.log").open("w"))
        daemon = launch.spawn_daemon(package, work, env, log)
        process = None

        def stop_trial():
            # Keep the native viewer connected until the engine has shut down.
            # Otherwise its departure starts an encoder during browser teardown.
            try:
                launch.stop(daemon)
            finally:
                if process is not None:
                    launch.stop(process)

        stack.callback(stop_trial)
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
        configure_engine_logging(post, Path(env["KANTO_DATA_DIR"]), out, mode)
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
        options = ({"creationflags": subprocess.CREATE_NEW_PROCESS_GROUP} if launch.WINDOWS
                   else {"start_new_session": True})
        process = subprocess.Popen([str(app)], env=env, cwd=work,
                                   stdout=desktop_log, stderr=desktop_log, **options)
        stack.callback(diagnose_window, process, out)
        x, y, w, h = wait(lambda: app_window(process.pid), "the GPUI window did not start", 60)
        gui.click(x + w // 2, y + min(50, h // 2))
        time.sleep(5)
        if not launch.WINDOWS:
            fix_macos_viewport(process.pid)
        open_page(url)
        app_trace = out / "app.jsonl"
        def playing():
            if not launch.WINDOWS and dismiss_local_network_prompt():
                if not positions or positions[-1]["video"] <= 0:
                    time.sleep(0.5)
                    navigate(url)
                return False
            return bool(positions and positions[-1]["video"] > 0)

        wait(playing, "the GPUI browser did not navigate to the playing fixture", 45)
        area = wait(lambda: next((row["area"] for row in reversed(trace(app_trace))
                                  if "area" in row), None), "GPUI did not show the browser panel")
        if mode == "local":
            wait(lambda: "a viewer on this machine draws the browser's pictures itself"
                 in (out / "daemon.log").read_text(errors="replace"),
                 "the daemon did not receive a successful native draw")

        if mode == "refusal":
            wait(lambda: "unsupported native frame greeting"
                 in (out / "desktop.log").read_text(errors="replace"),
                 "the engine did not explicitly refuse the admitted desktop")
        expected = "local" if mode == "local" else "h264"
        capture_size = (500, 840) if launch.WINDOWS else (500, 622)

        def settled_capture():
            pictures = {}
            for row in trace(app_trace):
                picture = row.get("picture", {})
                if picture.get("captured"):
                    pictures.setdefault(picture["captured"], picture)
            if not pictures:
                return False
            newest = next(reversed(pictures.values()))["drawn"]
            recent = [p for p in pictures.values() if p["drawn"] >= newest - 900_000]
            return (len(recent) >= 10 and newest - recent[0]["drawn"] >= 700_000
                    and now_us() - newest < 500_000
                    and all((p["width"], p["height"]) == capture_size
                            and (p["relayed"] == 0) == (expected == "local") for p in recent))

        def point_at_browser():
            window = wait(lambda: app_window(process.pid), "GPUI has no visible window")
            area = next(row["area"] for row in reversed(trace(app_trace)) if "area" in row)
            left, top, right, bottom = page_rect(window, area)
            gui.moveTo((left + right) // 2, (top + bottom) // 2)

        wait(settled_capture, f"the {expected} capture never settled at {capture_size}")
        if disconnect:
            # The moving video drives the handoff. Matched screenshots and wheel
            # measurements belong to the paired playback trials.
            return verify_native_disconnect(process, out, app_trace, trigger, capture_size)

        point_at_browser()
        if not launch.WINDOWS:
            def wheel_reaches_page():
                if dismiss_local_network_prompt():
                    point_at_browser()
                if positions and positions[-1]["y"] > 0:
                    return True
                wheel_down()
                return False

            wait(wheel_reaches_page, "the browser did not receive a preflight wheel event", 15)
        wait(settled_capture, f"the {expected} capture changed before measurement")
        cpu = psutil.Process(process.pid)
        before = sum(cpu.cpu_times()[:2])
        start = now_us()
        for index in range(WINDOW_SECONDS * HZ):
            delay = (start + round(index * 1_000_000 / HZ) - now_us()) / 1_000_000
            if delay > 0:
                time.sleep(delay)
            wheel_down()
        end = now_us()
        after = sum(cpu.cpu_times()[:2])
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
        screenshot = out / "browser.png"
        screenshot_error = None

        def painted_rows():
            nonlocal screenshot_error
            area = next(row["area"] for row in reversed(trace(app_trace)) if "area" in row)
            capture_page(process, area, screenshot)
            try:
                matched_rows(screenshot)
            except RuntimeError as error:
                screenshot_error = str(error)
                if not launch.WINDOWS:
                    dismiss_local_network_prompt()
                return None
            return area

        # A newly captured frame can still contain the previous scroll position.
        # Validate the actual rows before comparing the two playback paths.
        try:
            area = wait(painted_rows, "the GPUI window did not show the common screenshot rows", 12)
        except RuntimeError as error:
            if screenshot_error is not None:
                raise RuntimeError(f"{error}: {screenshot_error}") from error
            raise
        if not launch.WINDOWS:
            try:
                compare_window_capture(process, area, screenshot)
            except (OSError, RuntimeError, subprocess.SubprocessError) as error:
                print(f"{out}: isolated-window diagnostic disagreed with the display: {error}", flush=True)

        records = trace(app_trace)
        pictures = {}
        for row in records:
            picture = row.get("picture")
            if picture and picture["captured"] and start <= picture["drawn"] < end:
                pictures.setdefault(picture["captured"], picture)
        paths = {"local" if picture["relayed"] == 0 else "h264" for picture in pictures.values()}
        if paths != {expected} or len(pictures) < 10:
            raise RuntimeError(f"expected sustained {expected} GPUI playback; saw {paths} and {len(pictures)} paints")
        sizes = {(p["width"], p["height"]) for p in pictures.values()}
        if sizes != {capture_size}:
            raise RuntimeError(f"{mode} capture changed from {capture_size} to {sorted(sizes)}")
        ages = [(p["drawn"] - p["captured"]) / 1000 for p in pictures.values()]
        if min(ages) < 0:
            raise RuntimeError("the capture and paint clocks differ")
        reuse_failure = None
        if mode == "local":
            engine = "\n".join(p.read_text(errors="replace") for p in out.glob("engine.log*"))
            if LOCAL_GREETING not in engine or LOCAL_DRAW not in engine:
                raise RuntimeError("missing native negotiation or renderer confirmation in the engine log")
            if "using the software WebRender native BGRA pool" not in engine:
                raise RuntimeError("the native frame did not use the software WebRender pool")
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
                reuse_failure = f"only {reused} ordered native release/reuse cycles observed"
        else:
            reused = 0
        result = {
            "mode": mode, "browser_renderer": ("WARP diagnostic" if mode == "diagnose-warp"
                                 else "software WebRender"),
            "area": area, "fixture": positions[-1],
            "viewport_after_wheel": scrolled,
            "renderer": next((row["gpu"] for row in records if "gpu" in row), None),
            "wheel_events_sent": sum(
                event["kind"] == "wheel" and start <= event["sent"] < end
                for row in records if (event := row.get("input"))
            ),
            "capture_sizes": [capture_size],
            "ordered_native_slot_reuses": reused,
            "paints_per_second": len(pictures) * 1_000_000 / (end - start),
            "capture_to_paint_ms_p50": statistics.median(ages),
            "capture_to_paint_ms_p95": statistics.quantiles(ages, n=20, method="inclusive")[18],
            "gpui_cpu_percent_one_core": (after - before) * 100_000_000 / (end - start),
        }
        if reuse_failure:
            (out / "unpaired-measurements.json").write_text(json.dumps(result, indent=2))
            raise RuntimeError(reuse_failure)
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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=Path)
    parser.add_argument("desktop", type=Path)
    parser.add_argument("video", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--pairs", type=int, default=4)
    parser.add_argument("--h264-preflight", action="store_true")
    parser.add_argument("--disconnect-regression", action="store_true")
    parser.add_argument("--diagnose-warp", action="store_true")
    args = parser.parse_args()
    gui.PAUSE = 0
    gui.FAILSAFE = False  # The cursor on a disposable hosted desktop starts in a corner.
    if launch.WINDOWS:
        ctypes.windll.user32.SetProcessDPIAware()
    if args.h264_preflight:
        mode = "diagnose-warp" if args.diagnose_warp else "h264"
        out = args.output.resolve() / mode
        result = run_trial(args.package.resolve(), args.desktop.resolve(),
                           mode, out, args.video.read_bytes())
        matched_rows(out / "browser.png")
        print(json.dumps(result), flush=True)
        return
    package = args.package.resolve()
    desktop = args.desktop.resolve()
    output = args.output.resolve()
    video = args.video.read_bytes()
    if args.disconnect_regression:
        if launch.WINDOWS:
            parser.error("--disconnect-regression requires macOS")
        for trial in range(1, 4):
            run_trial(package, desktop, "local", output / str(trial), video, disconnect=True)
        return
    try:
        run_pairs(package, desktop, output, video, args.pairs)
    finally:
        refusal = run_trial(package, desktop, "refusal", output / "refusal", video)
        matched_rows(output / "refusal/browser.png")
        print(json.dumps(refusal), flush=True)


def run_pairs(package, desktop, output, video, pairs):
    results = []
    for index in range(pairs):
        order = ("h264", "local") if index % 2 == 0 else ("local", "h264")
        pair = output / str(index + 1)
        records = {
            mode: run_trial(package, desktop, mode, pair / mode, video)
            for mode in order
        }
        compare_rows(pair / "local/browser.png", pair / "h264/browser.png")
        local = records["local"]["fixture"]
        encoded = records["h264"]["fixture"]
        if any(local[key] != encoded[key] for key in ("width", "height", "dpr", "y")):
            raise RuntimeError(f"the two trials did not have a matched viewport: {local}, {encoded}")
        renderer = records["local"]["renderer"]
        if not renderer or not renderer["device_name"]:
            raise RuntimeError("GPUI did not report the renderer for the matched trials")
        if renderer != records["h264"]["renderer"]:
            raise RuntimeError("GPUI used different renderers for the two playback paths")
        results.append(records)
        print(json.dumps(records), flush=True)
    (output / "pairs.json").write_text(json.dumps(results, indent=2))


if __name__ == "__main__":
    main()
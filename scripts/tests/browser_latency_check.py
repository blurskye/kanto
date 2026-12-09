#!/usr/bin/env python3
"""Release check for browser latency as a person meets it.

Starts the packaged daemon on a private data directory with input tracing on, makes the
sound-and-picture sync video, and runs kanto-browser-latency against it: input sent over
the live data channel, through the daemon and the display's pointer and keyboard into the
engine, back as video the tool decodes. The tool writes report.txt and report.json to the
output directory and fails when a budget fails.

With --app, the checks time the desktop app instead: it runs in a private headless cage
on this machine's GPU, signed in to a loopback provider so it opens at a chat, and the tool
puts its input into the app's display and times each answer to when the app drew it.

With --web, the checks time the Kanto web viewer the same way: a Chromium of the check's
own (never a person's browser) in a private headless cage, with Playwright's debugging pipe,
signed in by a small Playwright driver that also passes the viewer's latency trace on to
the tool and probes WebCodecs configuration support. It cannot identify the active decoder.

With --phone-bridge, the tool's own viewer is the client: the same kanto-live pipeline the
phone bridge runs, on this machine, labelled as such.

--decoder hardware or software forces the decoder (KANTO_VIDEO_DECODER) of the desktop app
and of the tool's own viewer, for measuring both on one machine; auto, the default, leaves
each to choose. The web viewer's WebCodecs always chooses for itself.

Each run also reports what the daemon's tree (the engine's parent and content processes,
the input helper), the client and the tool used of the CPU while each load went.

The app's and the viewer's displays are sized with the input tool (--injector), the way the
daemon sizes the browser's.

Usage: browser_latency_check.py DAEMON-PACKAGE TOOL OUTPUT [--ffmpeg FFMPEG | --benchmark-media DIR]
       [--label LABEL] [--no-sites]
       [--app APP --cage CAGE --injector INPUT-TOOL [--app-size WxH]
        [--app-library-path PATH] [--app-area X,Y,W,H,WW,WH]]
       [--web --chromium CHROMIUM --playwright PLAYWRIGHT-DIR --cage CAGE --injector INPUT-TOOL
        [--web-size WxH] [--web-software]]
       [--phone-bridge] [--tool-library-path PATH] [--typing-only] [--decoder auto|hardware|software]

--typing-only runs just the typing check: "é ñ ж 日本 ü" into the fixture's field through
live input and through the agent's type action. It needs no GPU and no --ffmpeg.
--benchmark-media uses the same prebuilt sync.webm and loop.webm across machines.
"""
import argparse
import http.cookiejar
import json
import os
import secrets
import select
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from browser_launch_check import WINDOWS, private_env, spawn_daemon, stop, wait_ready


def resize_display(injector, display_dir, width, height, log):
    """Sets a headless cage's output to WIDTH x HEIGHT at 60 Hz through the input tool, as the
    daemon sizes the browser's display. False when the display kept its size."""
    line = json.dumps({"resize": {"output": "HEADLESS-1", "width": int(width),
                                  "height": int(height), "scale": 1, "refreshHz": 60}})
    try:
        done = subprocess.run([str(injector), str(display_dir)], input=line + "\n", text=True,
                              capture_output=True, timeout=20)
    except subprocess.TimeoutExpired:
        return False
    log.write(done.stderr)
    log.write(done.stdout)
    log.flush()
    answer = done.stdout.splitlines()[:1]
    try:
        return bool(answer and json.loads(answer[0]).get("ok"))
    except json.JSONDecodeError:
        return False


def sync_video(ffmpeg, path):
    """Twelve seconds of black that flashes white with a 1 kHz beep for 0.1 s each second."""
    subprocess.run(
        [ffmpeg, "-hide_banner", "-loglevel", "error", "-y",
         "-f", "lavfi", "-i", "color=c=black:s=640x360:r=30:d=12",
         "-f", "lavfi", "-i", "aevalsrc='if(lt(mod(t,1),0.1),0.6*sin(2*PI*1000*t),0)':s=48000:d=12",
         "-vf", "drawbox=x=0:y=0:w=iw:h=ih:color=white:t=fill:enable='lt(mod(t,1),0.1)'",
         "-c:v", "libvpx", "-b:v", "1M", "-c:a", "libopus", "-shortest", str(path)],
        check=True, timeout=120,
    )


def loop_video(ffmpeg, path, rate=30):
    """Ten seconds of a moving test picture for the long page's video, which loops it."""
    subprocess.run(
        [ffmpeg, "-hide_banner", "-loglevel", "error", "-y",
         "-f", "lavfi", "-i", f"testsrc2=s=640x360:r={rate}:d=10",
         "-c:v", "libvpx", "-b:v", "2M", "-an", str(path)],
        check=True, timeout=120,
    )


def start_daemon(package, state, env, log, password=None):
    daemon = spawn_daemon(package, state, env, log)
    origin = f"http://localhost:{env['KANTO_DAEMON_PORT']}"
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}),
                                         urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
    headers = {"Content-Type": "application/json", "Origin": origin}

    def post(path, data):
        request = urllib.request.Request(origin + path, json.dumps(data).encode(), headers, method="POST")
        with opener.open(request, timeout=10) as response:
            return json.load(response)

    token = Path(env["KANTO_DATA_DIR"]) / "initialization-token"
    try:
        wait_ready(daemon, post, 90, token)
        post("/api/provider/setup/complete", {"request": {
            "initialization_token": token.read_text().strip(),
            "username": "latency", "password": password or secrets.token_urlsafe(24)}})
        binding = post("/api/auth/status", {})["binding"]
    except BaseException:
        stop(daemon)
        raise
    headers.update({"x-kanto-runtime": binding["runtime_id"],
                    "x-kanto-principal": binding["principal_id"],
                    "x-kanto-session": binding["session_id"]})
    return daemon, post


def start_app(args, package, state, env, output):
    """The desktop app in a headless cage of its own, sized so its browser panel is about
    as wide as the fixture page. Returns the cage, its display directory and the trace."""
    run = state / "app-run"
    run.mkdir(mode=0o700)
    (state / "config/kanto").mkdir(mode=0o700, parents=True, exist_ok=True)
    (state / "config/kanto/desktop-settings.json").write_text(json.dumps({"setup_seen": True}))
    trace = state / "app-trace.jsonl"
    app_env = {key: value for key, value in env.items()
               if key not in ("WAYLAND_DISPLAY", "DISPLAY", "DBUS_SESSION_BUS_ADDRESS",
                              "KANTO_BROWSER_INPUT_TRACE")}
    app_env.update({
        "XDG_RUNTIME_DIR": str(run),
        "WLR_BACKENDS": "headless",
        "WLR_LIBINPUT_NO_DEVICES": "1",
        "WLR_RENDERER": "gles2",
        "KANTO_DAEMON_EXE": str(package / "kanto-daemon"),
        "KANTO_BROWSER_APP_TRACE": str(trace),
    })
    if args.decoder != "auto":
        app_env["KANTO_VIDEO_DECODER"] = args.decoder
    if args.app_llvmpipe_threads:
        app_env["LP_NUM_THREADS"] = str(args.app_llvmpipe_threads)
    if args.app_library_path:
        app_env["LD_LIBRARY_PATH"] = args.app_library_path
    log = (output / "app.log").open("w")
    cage = subprocess.Popen([str(args.cage), "--", str(args.app)], env=app_env, stdout=log,
                            stderr=log, start_new_session=True)
    deadline = time.monotonic() + 30
    display = None
    while time.monotonic() < deadline and display is None:
        if cage.poll() is not None:
            raise RuntimeError("the app's cage exited during startup")
        display = next((path.name for path in run.glob("wayland-*")
                        if not path.name.endswith(".lock")), None)
        time.sleep(0.05)
    if display is None:
        stop(cage)
        raise RuntimeError("the app's cage made no display")
    if not resize_display(args.injector, run, *args.app_size.split("x"), log):
        if not args.typing_only:
            stop(cage)
            raise RuntimeError("could not set the app display size and refresh")
        print("The app's display kept its first size.", flush=True)
    # The app connects, lays out its window and opens its first chat.
    time.sleep(10)
    if cage.poll() is not None:
        raise RuntimeError("the app exited during startup")
    return cage, run, trace


# Drives the Kanto web viewer in the check's own Chromium: signs in, writes what WebCodecs
# offers, opens the browser panel, then passes the viewer's latency trace
# (globalThis.__kantoLiveTrace, wall-clock microseconds), where the browser page shows and
# how many keys the page got on to the trace file until the harness signals completion.
WEB_DRIVER = r"""
import {createRequire} from 'node:module';
import {appendFileSync, existsSync, readFileSync, unlinkSync, writeFileSync} from 'node:fs';
import {setTimeout as wait} from 'node:timers/promises';
const [modulePath, executablePath, profile, flagList, origin, user, password, tracePath,
       out, displayReady, ready, done, viewport] = process.argv.slice(2);
const {chromium} = createRequire(import.meta.url)(modulePath);
const log = (...a) => console.error(...a);
const write = entry => appendFileSync(tracePath, JSON.stringify(entry) + '\n');
writeFileSync(tracePath, JSON.stringify({clock: 'wall'}) + '\n');
// The cage starts this driver on its Wayland display. Wait for the harness to size the
// output, then let Playwright launch Chromium with its own debugging pipe.
for (let i = 0; !existsSync(displayReady); i++) {
  if (i === 600) throw new Error('the harness did not size the Chromium display');
  await wait(100);
}
const context = await chromium.launchPersistentContext(profile, {
  executablePath, headless: false, viewport: null, args: JSON.parse(flagList),
});
// Before any of the viewer's own code runs: it notes its inputs and pictures here, and
// every key the page gets is counted, so keys that never reach it show as such.
await context.addInitScript(() => {
  globalThis.__kantoLiveTrace = [];
  globalThis.__kantoKeys = 0;
  addEventListener('keydown', () => { globalThis.__kantoKeys += 1; }, true);
});
const page = context.pages()[0] ?? await context.newPage();
await page.bringToFront();
const shot = name => page.screenshot({path: out + '/web-' + name + '.png'}).catch(e => log('shot', e.message));
// Configuration support is diagnostic, not evidence of the active decoder or canvas path.
const webcodecs = () => page.evaluate(async () => {
  if (typeof VideoDecoder === 'undefined') {
    return {name: 'webcodecs', hardware: null, detail: 'VideoDecoder is missing'};
  }
  const ask = async (codec, hardwareAcceleration) => {
    try {
      const answer = await VideoDecoder.isConfigSupported(
        {codec, codedWidth: 1280, codedHeight: 800, hardwareAcceleration, optimizeForLatency: true});
      return answer.supported === true;
    } catch (e) {
      return null;
    }
  };
  const said = [];
  for (const codec of ['avc1.42E01F', 'avc1.4D401F', 'avc1.64001F']) {
    const hw = await ask(codec, 'prefer-hardware');
    const sw = await ask(codec, 'prefer-software');
    said.push(codec + ' prefer-hardware ' + hw + ', prefer-software ' + sw);
  }
  return {name: 'webcodecs', hardware: null, detail: 'isConfigSupported: ' + said.join('; ')};
});
// The browser panel, opened as a person opens it from the keyboard: the leader
// (Ctrl+Space), then A, the address bar of the chat's browser tab (a new one when there is
// none). Signing in leaves the focus on the page's body, where no app shortcut listens, so
// the focus goes into the app first.
const surface = page.locator('[aria-label="Browser page"]').first();
const address = page.locator('input.kanto-browser-url').first();
const navigation = tracePath.replace(/\.jsonl$/, '.navigate');
const openBrowser = async () => {
  for (let attempt = 0; attempt < 3; attempt++) {
    if (await surface.isVisible()) return true;
    await page.locator('#kanto-focus-root').focus().catch(e => log('focus', e.message));
    await page.keyboard.press('Control+Space');
    await page.waitForTimeout(250);
    await page.keyboard.press('a');
    await surface.waitFor({state: 'visible', timeout: 20000}).catch(() => {});
  }
  return surface.isVisible();
};
try {
  await page.goto(origin, {waitUntil: 'networkidle', timeout: 90000});
  await page.getByLabel('Username', {exact: true}).fill(user, {timeout: 60000});
  await page.getByLabel('Password', {exact: true}).fill(password);
  await page.getByRole('button', {name: 'Sign in', exact: true}).click();
  await page.getByRole('button', {name: 'Settings', exact: true}).waitFor({timeout: 60000});
  await page.waitForTimeout(1500);
  await shot('signed-in');
  write({decoder: await webcodecs()});
  if (!await openBrowser()) {
    throw new Error('the web viewer did not open its browser panel (Ctrl+Space, then A, three times): ' +
                    'no "Browser page" area after 60 s');
  }
  if (viewport) {
    const [w, h] = viewport.split('x').map(Number);
    await page.addStyleTag({content: `
      .kanto-chat-workbench {
        --workspace-pane-width: ${w + 16}px !important; transition: none !important;
      }
      .kanto-browser-surface {
        width: ${w}px !important; height: ${h}px !important; flex: none !important;
      }`});
    try {
      await page.waitForFunction(([width, height]) => {
        const element = document.querySelector('[aria-label="Browser page"]');
        if (!element) return false;
        const box = element.getBoundingClientRect();
        if (Math.abs(box.width - width) >= 1 || Math.abs(box.height - height) >= 1 ||
            box.left < 0 || box.top < 0 || box.right > innerWidth + 1 || box.bottom > innerHeight + 1) {
          return false;
        }
        // Toolbar overlays and controls don't determine whether the frame fits.
        // Check the window and actual clipping bounds here; the paced preflight
        // separately verifies the reported viewport and real Wayland wheel input.
        for (let parent = element.parentElement; parent; parent = parent.parentElement) {
          const style = getComputedStyle(parent);
          const outer = parent.getBoundingClientRect();
          if (style.overflowX !== 'visible' && (box.left < outer.left - 1 || box.right > outer.right + 1)) return false;
          if (style.overflowY !== 'visible' && (box.top < outer.top - 1 || box.bottom > outer.bottom + 1)) return false;
        }
        return true;
      }, [w, h], {timeout: 10000});
    } catch (error) {
      const bounds = await surface.evaluate(element => {
        const parents = [];
        for (let parent = element.parentElement; parent; parent = parent.parentElement) {
          const style = getComputedStyle(parent);
          if (style.overflowX !== 'visible' || style.overflowY !== 'visible') {
            parents.push([parent.className, parent.getBoundingClientRect().toJSON()]);
          }
        }
        return {window: [innerWidth, innerHeight], surface: element.getBoundingClientRect().toJSON(), parents};
      }, undefined, {timeout: 1000});
      throw new Error(`the requested benchmark viewport did not fit: ${JSON.stringify(bounds)}`, {cause: error});
    }
  }
  await shot('browser-open');
  writeFileSync(ready, 'ready\n');
} catch (e) {
  log('driver failed:', e.message);
  await shot('failed');
  await context.close();
  throw e;
}
let placed = '';
let keys = -1;
while (!existsSync(done)) {
  try {
    let url;
    try {
      url = readFileSync(navigation, 'utf8');
      unlinkSync(navigation);
    } catch (error) {
      if (error.code !== 'ENOENT') throw error;
    }
    if (url) {
      // Open each fixture through the viewer's own address bar. Navigation is setup;
      // the measured wheel, touchpad, pointer and key workloads still go via Wayland.
      await address.fill(url, {timeout: 10000});
      await address.press('Enter', {timeout: 10000});
    }
    const got = await page.evaluate(() => {
      const trace = globalThis.__kantoLiveTrace;
      const entries = Array.isArray(trace) ? trace.splice(0) : [];
      const keys = globalThis.__kantoKeys ?? 0;
      const panel = document.querySelector('[aria-label="Browser page"]');
      const area = panel?.querySelector('canvas.kanto-browser-video:not(.kanto-browser-video-waiting)') ?? panel;
      const box = area?.getBoundingClientRect();
      return {
        entries,
        keys,
        box: box && {x: box.x, y: box.y, width: box.width, height: box.height},
        view: {width: innerWidth, height: innerHeight, outerWidth, outerHeight, dpr: devicePixelRatio},
      };
    });
    for (const entry of got.entries) write(entry);
    if (got.keys !== keys) {
      keys = got.keys;
      write({keys});
    }
    if (got.box && got.box.width > 0 && got.box.height > 0) {
      // Device pixels of the window; the page sits under any browser bars there are.
      const v = got.view;
      const left = v.outerWidth - v.width, top = v.outerHeight - v.height;
      const area = {
        x: Math.round((got.box.x + left) * v.dpr), y: Math.round((got.box.y + top) * v.dpr),
        width: Math.round(got.box.width * v.dpr), height: Math.round(got.box.height * v.dpr),
        windowWidth: Math.round(v.outerWidth * v.dpr), windowHeight: Math.round(v.outerHeight * v.dpr),
      };
      if (JSON.stringify(area) !== placed) {
        placed = JSON.stringify(area);
        write({area});
      }
    }
  } catch (e) {
    log('poll', e.message);
  }
  await wait(100);
}
await shot('after');
await context.close();
"""


def start_web(args, state, env, output, origin, password):
    """Runs a signed-in Chromium controlled by a Playwright driver in a private cage."""
    run = state / "web-run"
    run.mkdir(mode=0o700)
    width, height = args.web_size.split("x")
    profile = state / "chromium-profile"
    # No password bubble over the page after signing in.
    (profile / "Default").mkdir(parents=True)
    (profile / "Default/Preferences").write_text(json.dumps({
        "credentials_enable_service": False, "profile": {"password_manager_enabled": False}}))
    web_env = {key: value for key, value in env.items()
               if key not in ("WAYLAND_DISPLAY", "DISPLAY", "DBUS_SESSION_BUS_ADDRESS",
                              "KANTO_BROWSER_INPUT_TRACE")}
    web_env.update({
        "XDG_RUNTIME_DIR": str(run),
        "WLR_BACKENDS": "headless",
        "WLR_LIBINPUT_NO_DEVICES": "1",
        "WLR_RENDERER": "pixman" if args.web_software else "gles2",
        "DEBUG": "pw:browser",
    })
    flags = [
        "--ozone-platform=wayland", "--no-first-run",
        "--no-default-browser-check", "--disable-extensions", "--password-store=basic",
        "--disable-background-networking", "--disable-component-update", "--kiosk",
    ]
    if args.web_software:
        flags.extend(("--disable-gpu", "--disable-accelerated-video-decode"))
    else:
        # Decode on the video hardware where Chromium can (VA-API on Linux).
        flags += ["--ignore-gpu-blocklist",
                  "--enable-features=AcceleratedVideoDecodeLinuxGL,"
                  "AcceleratedVideoDecodeLinuxZeroCopyGL,VaapiIgnoreDriverChecks"]
    script = state / "web-driver.mjs"
    script.write_text(WEB_DRIVER)
    trace = state / "web-trace.jsonl"
    display_ready, ready, done = (state / name for name in ("web-display-ready", "web-ready", "web-done"))
    log_path = output / "web-driver.log"
    with log_path.open("w") as log:
        cage = subprocess.Popen(
            ["dbus-run-session", "--", str(args.cage), "--", "node", str(script), str(args.playwright.resolve()),
             str(args.chromium.resolve()), str(profile), json.dumps(flags), origin, "latency",
             password, str(trace), str(output), str(display_ready), str(ready), str(done),
             args.web_viewport or ""],
            env=web_env, stdout=log, stderr=log, start_new_session=True)
        seat = None
        try:
            wait_for_web(cage, lambda: any(p.suffix != ".lock" for p in run.glob("wayland-*")),
                         30, f"Chromium's cage made no display; see {log_path}")
            if not resize_display(args.injector, run, width, height, log):
                if not args.typing_only:
                    raise RuntimeError("could not set the Chromium display size and refresh")
                print("Chromium's display kept its first size.", flush=True)
            # Chromium on the hosted compositor must see a virtual input device at
            # startup. Keep it connected until the measured input tool has finished.
            seat = subprocess.Popen(
                [str(args.injector), str(run)], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                stderr=log, text=True, start_new_session=True)
            seat.stdin.write('{"release":true}\n')
            seat.stdin.flush()
            if not select.select([seat.stdout], [], [], 5)[0]:
                raise RuntimeError("the Chromium seat did not answer")
            answer = seat.stdout.readline()
            if not answer or not json.loads(answer).get("ok"):
                raise RuntimeError("the Chromium seat did not start")
            display_ready.touch()
            wait_for_web(cage, ready.is_file, 180, f"the web viewer is not ready; see {log_path}")
        except BaseException:
            if seat is not None:
                stop(seat)
            stop(cage)
            raise
    return cage, run, trace, done, seat


def wait_for_web(cage, ready, seconds, error):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline and cage.poll() is None:
        if ready():
            return
        time.sleep(0.1)
    raise RuntimeError(error)


def finish_driver(cage, done):
    """Lets the driver take its last picture and close the browser."""
    try:
        done.touch()
        cage.wait(timeout=30)
    except (OSError, subprocess.TimeoutExpired):
        pass


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("package", type=Path)
    parser.add_argument("tool", type=Path)
    parser.add_argument("output", type=Path)
    media = parser.add_mutually_exclusive_group()
    media.add_argument("--ffmpeg")
    media.add_argument("--benchmark-media", type=Path)
    parser.add_argument("--label", default="builder")
    parser.add_argument("--no-sites", action="store_true")
    parser.add_argument("--app", type=Path)
    parser.add_argument("--cage", type=Path)
    parser.add_argument("--injector", type=Path)
    parser.add_argument("--app-size", default="2700x960")
    parser.add_argument("--app-library-path")
    parser.add_argument("--app-llvmpipe-threads", type=int, choices=range(1, 17))
    parser.add_argument("--app-area")
    parser.add_argument("--web", action="store_true")
    parser.add_argument("--chromium", type=Path)
    parser.add_argument("--playwright", type=Path)
    parser.add_argument("--web-size", default="2700x960")
    parser.add_argument("--web-viewport", help="set the web browser panel's CSS size (WIDTHxHEIGHT)")
    parser.add_argument("--web-software", action="store_true")
    parser.add_argument("--phone-bridge", action="store_true")
    parser.add_argument("--tool-library-path")
    selection = parser.add_mutually_exclusive_group()
    selection.add_argument("--typing-only", action="store_true")
    selection.add_argument("--scroll-preflight", action="store_true")
    selection.add_argument("--playback-only", action="store_true")
    parser.add_argument("--decoder", choices=("auto", "hardware", "software"), default="auto")
    args = parser.parse_args()
    if args.web and args.decoder != "auto":
        parser.error("--decoder applies to native decoders; for the web software case use --web-software")
    if sum(map(bool, (args.app, args.web, args.phone_bridge))) > 1:
        parser.error("--app, --web and --phone-bridge are different clients; pick one")
    if args.app and not (args.cage and args.injector):
        parser.error("--app needs --cage and --injector")
    if args.web and not (args.chromium and args.playwright and args.cage and args.injector):
        parser.error("--web needs --chromium, --playwright, --cage and --injector")
    if args.web_viewport:
        dimensions = args.web_viewport.split("x")
        if not args.web or len(dimensions) != 2 or any(not side.isdecimal() or int(side) < 1
                                                      for side in dimensions):
            parser.error("--web-viewport needs --web and a positive WIDTHxHEIGHT")
    if (args.app or args.web) and sys.platform != "linux":
        parser.error("the desktop and web display injection requires Linux")
    package, tool, output = args.package.resolve(), args.tool.resolve(), args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    # Short: the daemon's sockets live under it.
    state = Path(tempfile.mkdtemp(prefix="kl-", dir=None if WINDOWS else "/tmp"))
    if WINDOWS:
        state = state.resolve()
    try:
        trace = state / "input-trace.jsonl"
        env = private_env(state)
        env["KANTO_BROWSER_INPUT_TRACE"] = str(trace)
        origin = f"http://localhost:{env['KANTO_DAEMON_PORT']}"
        if args.web:
            # The web viewer signs in at the daemon's own origin.
            env["KANTO_PUBLIC_ORIGIN"] = origin
        client = "app" if args.app else "web" if args.web else (
            "phone-bridge" if args.phone_bridge else "viewer")
        command = [str(tool), "--out", str(output), "--trace", str(trace), "--label", args.label,
                   "--client", client, "--decoder", args.decoder]
        if args.typing_only:
            command += ["--only", "typing"]
        elif args.scroll_preflight:
            command += ["--only", "scroll-preflight"]
        elif args.playback_only:
            command += ["--only", "playback"]
        if args.benchmark_media and not args.typing_only:
            for name, flag in (("sync.webm", "--sync-video"), ("loop.webm", "--loop-video")):
                sample = (args.benchmark_media / name).resolve()
                if not sample.is_file():
                    raise RuntimeError(f"Missing benchmark media: {sample}")
                command += [flag, str(sample)]
        if args.ffmpeg and not args.typing_only:
            video = state / "sync.webm"
            try:
                sync_video(args.ffmpeg, video)
                command += ["--sync-video", str(video)]
            except (subprocess.CalledProcessError, subprocess.TimeoutExpired) as error:
                print(f"The sync video could not be made: {error}", flush=True)
            # The long page's video, playing while the page scrolls.
            looping = state / "loop.webm"
            try:
                loop_video(args.ffmpeg, looping)
                command += ["--loop-video", str(looping)]
            except (subprocess.CalledProcessError, subprocess.TimeoutExpired) as error:
                raise RuntimeError(f"the loop video could not be made: {error}") from error
        if args.no_sites:
            command.append("--no-sites")
        owned = []
        app_trace = None
        web_done = None
        password = secrets.token_urlsafe(24)
        try:
            with (output / "daemon.log").open("w") as log:
                daemon, post = start_daemon(package, state, env, log, password)
                owned.append(daemon)
                # The engine, its content processes and the input helper are the daemon's
                # children, so its tree covers them.
                command += ["--cpu", f"daemon={daemon.pid}"]
                if args.app or args.web:
                    # A signed-in account: without one the app opens its setup, not a chat.
                    sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
                    from tests.native_app_fixture import LoopbackReasoningProvider
                    provider = LoopbackReasoningProvider(name="Latency fixture").start()
                    owned.append(provider)
                    post("/api/provider/accounts/connect", {"request": {
                        "operation_id": "latency-provider", "expected_revision": None, "id": "",
                        "provider_id": "custom", "label": "Latency fixture",
                        "credential": provider.credential()}})
                if args.app:
                    cage, display, app_trace = start_app(args, package, state, env, output)
                    owned.append(cage)
                    command += ["--app-display", str(display), "--app-trace", str(app_trace),
                                "--injector", str(args.injector.resolve()),
                                "--cpu", f"app={cage.pid}"]
                    if args.app_area:
                        command += ["--app-area", args.app_area]
                if args.web:
                    cage, display, app_trace, web_done, seat = start_web(
                        args, state, env, output, origin, password)
                    owned.extend([cage, seat])
                    command += ["--app-display", str(display), "--app-trace", str(app_trace),
                                "--injector", str(args.injector.resolve()),
                                "--cpu", f"web={cage.pid}"]
                # The tool decodes too (its pipeline is the phone bridge's), so it may need
                # the video libraries the daemon does not.
                tool_env = dict(env)
                if args.tool_library_path:
                    name = "PATH" if WINDOWS else (
                        "DYLD_LIBRARY_PATH" if sys.platform == "darwin" else "LD_LIBRARY_PATH")
                    tool_env[name] = os.pathsep.join(filter(None, [args.tool_library_path,
                                                                    tool_env.get(name)]))
                try:
                    result = subprocess.run(command, env=tool_env, timeout=40 * 60)
                    code = result.returncode
                except subprocess.TimeoutExpired:
                    print("The latency check ran out of time.", flush=True)
                    code = 2
                if web_done is not None:
                    finish_driver(cage, web_done)
        finally:
            for process in reversed(owned):
                if isinstance(process, subprocess.Popen):
                    stop(process)
                else:
                    process.stop()
        if trace.is_file():
            shutil.copyfile(trace, output / "input-trace.jsonl")
        if app_trace is not None and app_trace.is_file():
            shutil.copyfile(app_trace, output / ("web-trace.jsonl" if args.web else "app-trace.jsonl"))
        return code
    finally:
        shutil.rmtree(state, ignore_errors=True)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except RuntimeError as error:
        print(f"The latency check could not run: {error}", flush=True)
        sys.exit(2)

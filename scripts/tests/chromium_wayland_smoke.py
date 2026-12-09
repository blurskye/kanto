#!/usr/bin/env python3
"""Check Chromium startup in the same disposable Wayland display as the scroll benchmark."""

import json
import os
from pathlib import Path
import select
import subprocess
import sys
import tempfile

from browser_latency_check import resize_display, wait_for_web
from browser_launch_check import stop


DRIVER = r"""
import {createRequire} from 'node:module';
import {existsSync, writeFileSync} from 'node:fs';
import {setTimeout as delay} from 'node:timers/promises';

const [modulePath, executablePath, profile, output, displayReady, inputReady, flags] = process.argv.slice(2);
const {chromium} = createRequire(import.meta.url)(modulePath);
while (!existsSync(displayReady)) await delay(50);
const context = await chromium.launchPersistentContext(profile, {
  executablePath, headless: false, viewport: null, timeout: 12000, args: JSON.parse(flags),
});
try {
  const page = context.pages()[0] ?? await context.newPage();
  await page.goto('data:text/html,<canvas width="320" height="240"></canvas>', {timeout: 8000});
  const measured = await page.evaluate(async () => {
    const surface = document.querySelector('canvas').getContext('2d');
    const frames = [];
    for (let frame = 0; frame < 8; frame++) {
      frames.push(await new Promise(resolve => requestAnimationFrame(resolve)));
      surface.fillStyle = frame % 2 ? 'orange' : 'purple';
      surface.fillRect(0, 0, 320, 240);
    }
    return {width: innerWidth, height: innerHeight, dpr: devicePixelRatio,
            callbacks: frames.length, elapsed_ms: frames.at(-1) - frames[0]};
  });
  await page.screenshot({path: output + '/canvas.png', timeout: 5000});
  console.log(JSON.stringify({painted: true, ...measured}));
  await page.evaluate(() => {
    window.receivedWheel = [];
    window.addEventListener('wheel', event => {
      window.receivedWheel.push({y: event.deltaY, mode: event.deltaMode});
    }, {passive: true});
  });
  writeFileSync(inputReady, 'ready\n');
  await page.waitForFunction(() => window.receivedWheel.length >= 2, undefined, {timeout: 6000});
  const wheel = await page.evaluate(() => window.receivedWheel);
  console.log(JSON.stringify({wheel}));
} finally {
  await context.close();
}
"""


def trial(package, injector, chromium, playwright, output):
    browser = package / "browser"
    folder = output / "private-bus"
    folder.mkdir()
    with tempfile.TemporaryDirectory(prefix="kw-", dir="/tmp") as scratch:
        state = Path(scratch)
        runtime = state / "run"
        runtime.mkdir(mode=0o700)
        script = state / "driver.mjs"
        script.write_text(DRIVER)
        display_ready = state / "display-ready"
        input_ready = state / "input-ready"
        env = {key: value for key, value in os.environ.items()
               if key not in ("DISPLAY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS")}
        env.update({
            "XDG_RUNTIME_DIR": str(runtime),
            "WLR_BACKENDS": "headless",
            "WLR_LIBINPUT_NO_DEVICES": "1",
            "WLR_RENDERER": "pixman",
            "DEBUG": "pw:browser",
        })
        env.pop("LD_LIBRARY_PATH", None)
        flags = ["--ozone-platform=wayland", "--password-store=basic", "--kiosk", "--disable-gpu"]
        # The host D-Bus daemon must use the host libraries. Only Cage uses the package's.
        command = ["dbus-run-session", "--", "env", f"LD_LIBRARY_PATH={browser / 'lib'}",
                   f"XKB_CONFIG_ROOT={browser / 'share/xkb'}", str(browser / "cage"),
                   "--", "env", "-u", "LD_LIBRARY_PATH",
                   "-u", "XKB_CONFIG_ROOT", "node", str(script), str(playwright),
                   str(chromium), str(state / "profile"), str(folder), str(display_ready),
                   str(input_ready), json.dumps(flags)]
        with (folder / "startup.log").open("w") as log:
            cage = subprocess.Popen(command, env=env, stdout=log, stderr=log, start_new_session=True)
            device = None
            try:
                wait_for_web(cage, lambda: any(p.suffix != ".lock" for p in runtime.glob("wayland-*")),
                             15, "the compositor did not start")
                if not resize_display(injector, runtime, 2700, 960, log):
                    raise RuntimeError("could not set the benchmark display size")
                device = subprocess.Popen(
                    [str(injector), str(runtime)], stdin=subprocess.PIPE,
                    stdout=subprocess.PIPE, stderr=log, text=True, start_new_session=True)
                # Leave the virtual keyboard and pointer on the seat while Chromium
                # connects. The resize helper's temporary devices are already gone.
                area = {"x": 0, "y": 0, "width": 2700, "height": 960,
                        "windowWidth": 2700, "windowHeight": 960}
                send_input(device, {"area": area})
                display_ready.touch()
                wait_for_web(cage, input_ready.is_file, 25, "Chromium did not paint the canvas")
                wheel = {"kind": "wheel", "y": 0.5, "dx": 0}
                send_input(device, {"event": dict(wheel, x=0.4, dy=57, notch=True)})
                send_input(device, {"event": dict(wheel, x=0.6, dy=24, notch=False)})
                code = cage.wait(timeout=30)
            except (RuntimeError, subprocess.TimeoutExpired) as error:
                print(error, file=log)
                code = 2
            finally:
                if device is not None:
                    stop(device)
                stop(cage)
        data = (folder / "startup.log").read_text(errors="replace").splitlines()
        picture = next((line for line in data if line.startswith('{"painted":true,')), None)
        wheel = next((line for line in data if line.startswith('{"wheel":')), None)
        result = f"{picture or 'No canvas picture'}; {wheel or 'Wayland wheel input unverified'}; exit {code}."
        return result, bool(picture and wheel and code == 0)


def send_input(device, request):
    try:
        device.stdin.write(json.dumps(request) + "\n")
        device.stdin.flush()
    except OSError as error:
        raise RuntimeError("The virtual Wayland input device exited") from error
    if not select.select([device.stdout], [], [], 5)[0]:
        raise RuntimeError("The virtual Wayland input device did not answer")
    answer = device.stdout.readline()
    if not answer or not json.loads(answer).get("ok"):
        raise RuntimeError(f"The virtual Wayland input device did not accept the request: {answer.strip()}")


def main():
    package, injector, chromium, playwright, output = [Path(arg).resolve() for arg in sys.argv[1:]]
    output.mkdir(parents=True, exist_ok=True)
    result, passed = trial(package, injector, chromium, playwright, output)
    print(f"::notice title=Chromium private-bus::{result}")
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())

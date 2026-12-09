#!/usr/bin/env python3
"""Check Chromium startup in the same disposable Wayland display as the scroll benchmark."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from browser_latency_check import resize_display, wait_for_web
from browser_launch_check import stop


DRIVER = r"""
import {createRequire} from 'node:module';
import {existsSync} from 'node:fs';
import {setTimeout as delay} from 'node:timers/promises';

const [modulePath, executablePath, profile, output, displayReady, flags] = process.argv.slice(2);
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
      frames.push(await new Promise(requestAnimationFrame));
      surface.fillStyle = frame % 2 ? 'orange' : 'purple';
      surface.fillRect(0, 0, 320, 240);
    }
    return {width: innerWidth, height: innerHeight, dpr: devicePixelRatio,
            callbacks: frames.length, elapsed_ms: frames.at(-1) - frames[0]};
  });
  await page.screenshot({path: output + '/canvas.png', timeout: 5000});
  console.log(JSON.stringify({painted: true, ...measured}));
} finally {
  await context.close();
}
"""


def trial(package, injector, chromium, playwright, output, name, display_flags, private_bus):
    browser = package / "browser"
    folder = output / name
    folder.mkdir()
    with tempfile.TemporaryDirectory(prefix="kw-", dir="/tmp") as scratch:
        state = Path(scratch)
        runtime = state / "run"
        runtime.mkdir(mode=0o700)
        script = state / "driver.mjs"
        script.write_text(DRIVER)
        display_ready = state / "display-ready"
        env = {key: value for key, value in os.environ.items()
               if key not in ("DISPLAY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS")}
        env.update({
            "XDG_RUNTIME_DIR": str(runtime),
            "WLR_BACKENDS": "headless",
            "WLR_LIBINPUT_NO_DEVICES": "1",
            "WLR_RENDERER": "pixman",
            "LD_LIBRARY_PATH": str(browser / "lib"),
            "XKB_CONFIG_ROOT": str(browser / "share/xkb"),
            "DEBUG": "pw:browser",
        })
        flags = ["--ozone-platform=wayland", "--password-store=basic", *display_flags]
        prefix = ["dbus-run-session", "--"] if private_bus else []
        command = [*prefix, str(browser / "cage"), "--", "env", "-u", "LD_LIBRARY_PATH",
                   "-u", "XKB_CONFIG_ROOT", "node", str(script), str(playwright),
                   str(chromium), str(state / "profile"), str(folder), str(display_ready),
                   json.dumps(flags)]
        with (folder / "startup.log").open("w") as log:
            cage = subprocess.Popen(command, env=env, stdout=log, stderr=log, start_new_session=True)
            try:
                wait_for_web(cage, lambda: any(p.suffix != ".lock" for p in runtime.glob("wayland-*")),
                             15, "the compositor did not start")
                if not resize_display(injector, runtime, 2700, 960, log):
                    raise RuntimeError("could not set the benchmark display size")
                display_ready.touch()
                code = cage.wait(timeout=30)
            except (RuntimeError, subprocess.TimeoutExpired) as error:
                print(error, file=log)
                code = 2
            finally:
                stop(cage)
        data = (folder / "startup.log").read_text(errors="replace").splitlines()
        for line in data:
            if line.startswith('{"painted":true,'):
                return line
        return f"No canvas picture; exit {code}."


def main():
    package, injector, chromium, playwright, output = [Path(arg).resolve() for arg in sys.argv[1:]]
    output.mkdir(parents=True, exist_ok=True)
    cases = (
        ("control", ["--kiosk", "--disable-gpu"], False),
        ("windowed", ["--start-maximized", "--disable-gpu"], False),
        ("software-angle", ["--kiosk", "--use-gl=angle", "--use-angle=swiftshader"], False),
        ("private-bus", ["--kiosk", "--disable-gpu"], True),
    )
    for name, flags, private_bus in cases:
        result = trial(package, injector, chromium, playwright, output, name, flags, private_bus)
        print(f"::notice title=Chromium {name}::{result}")


if __name__ == "__main__":
    main()

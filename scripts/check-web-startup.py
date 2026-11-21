#!/usr/bin/env python3
"""Exercise a freshly built web server with private state and an owned headless browser.

Use --agentfox for an owned Firefox session. The explicitly selected historical
Playwright driver remains for old evidence reproduction. No live providers.
Companion scripts are test automation, not shipped application behavior.
"""
import argparse
import json
import os
from pathlib import Path
import re
import signal
import socket
import subprocess
import tempfile
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path, nargs="?")
    parser.add_argument("--serve-target", type=Path, help="Run dx serve using an explicitly owned Cargo target directory")
    parser.add_argument("--agentfox", action="store_true")
    parser.add_argument("--goals", action="store_true", help="Also exercise real goal commands with AgentFox")
    parser.add_argument("--managed", action="store_true", help="Run a packaged production managed daemon")
    parser.add_argument("--port", type=int, help="Explicit owned managed port (otherwise ephemeral)")
    parser.add_argument("--browser", type=Path)
    parser.add_argument("--playwright", type=Path)
    args = parser.parse_args()
    if args.managed and (not args.server or not args.agentfox):
        parser.error("--managed requires a packaged server and --agentfox")
    if args.port is not None and (not args.managed or not 1 <= args.port <= 65535):
        parser.error("--port requires --managed and a valid nonzero port")
    if args.goals and not args.agentfox:
        parser.error("--goals requires --agentfox")
    if bool(args.server) == bool(args.serve_target):
        parser.error("Supply a built server or --serve-target, not both")
    server = args.server.resolve(strict=True) if args.server else None
    if args.agentfox and (args.browser or args.playwright):
        parser.error("Choose AgentFox or the historical driver, not both")
    if not args.agentfox and not (args.browser and args.playwright):
        parser.error("Use --agentfox, or explicitly supply both historical driver paths")
    browser = args.browser.resolve(strict=True) if args.browser else None
    playwright = args.playwright.resolve(strict=True) if args.playwright else None
    out = Path(tempfile.mkdtemp(prefix="kanto-web-startup-"))
    print(f"Web startup artifacts: {out}", flush=True)
    env = {key: value for key, value in os.environ.items() if key in (
        "PATH", "LANG", "LC_ALL", "TZ", "LD_LIBRARY_PATH", "FONTCONFIG_FILE",
        "FONTCONFIG_PATH", "SSL_CERT_FILE", "NIX_SSL_CERT_FILE")}
    if args.serve_target:
        for key in ("CARGO_HOME", "RUSTUP_HOME", "PKG_CONFIG_PATH", "LIBRARY_PATH", "ORT_LIB_PATH", "ORT_PREFER_DYNAMIC_LINK"):
            if key in os.environ:
                env[key] = os.environ[key]
        env["CARGO_TARGET_DIR"] = str(args.serve_target.resolve(strict=True))
    for key, directory in (("HOME", "home"), ("XDG_CONFIG_HOME", "config"),
                           ("XDG_DATA_HOME", "data"), ("XDG_CACHE_HOME", "cache"),
                           ("XDG_RUNTIME_DIR", "runtime")):
        path = out / directory
        path.mkdir(mode=0o700)
        env[key] = str(path)
    env.update({"KANTO_DATA_DIR": str(out / "data"),
                "IP": "127.0.0.1", "PORT": "0",
                "DBUS_SESSION_BUS_ADDRESS": f"unix:path={out}/runtime/no-session-bus"})
    if args.managed:
        with socket.socket() as ipv4, socket.socket(socket.AF_INET6) as ipv6:
            ipv4.bind(("127.0.0.1", args.port or 0))
            managed_port = ipv4.getsockname()[1]
            ipv6.bind(("::1", managed_port))
        env["KANTO_DAEMON_PORT"] = str(managed_port)
        env["KANTO_TEST_MANAGED"] = "1"
    if args.goals:
        env["KANTO_TEST_GOALS"] = "1"
    # Neither the server nor browser uses the user's proxy/profile configuration.
    for key in list(env):
        if key.lower().endswith("_proxy"):
            env.pop(key)
    if server:
        env["DIOXUS_PUBLIC_PATH"] = str(server.parent / "public")
        command = [str(server), "--managed-daemon"] if args.managed else [str(server)]
        cwd = out
        public_origin = None
    else:
        with socket.socket() as reserve:
            reserve.bind(("127.0.0.1", 0))
            port = reserve.getsockname()[1]
        public_origin = f"http://127.0.0.1:{port}"
        # Exercise dx's normal automatic origin selection, without a test-only
        # KANTO_PUBLIC_ORIGIN override masking the public/private port mismatch.
        command = ["dx", "serve", "--package", "kanto-web", "--frozen", "--addr", "127.0.0.1", "--port", str(port),
                   "--open", "false", "--interactive", "false", "--watch", "false", "--session-cache-dir", str(out / "dx-session")]
        cwd = Path(__file__).resolve().parents[1]
    log_path = out / "server.log"
    with log_path.open("w") as log:
        process = subprocess.Popen(command, cwd=cwd, env=env, stdout=log, stderr=log, start_new_session=True)
        try:
            origin = None
            for _ in range(9000 if args.serve_target else 900):
                if process.poll() is not None:
                    raise RuntimeError(f"Server exited: {process.returncode}; inspect {log_path}")
                match = re.search(r"Kanto Bot runtime listening at (http://(?:127\.0\.0\.1|localhost):[0-9]+)", log_path.read_text())
                if match:
                    origin = public_origin or match[1]
                    break
                if args.serve_target and "Build failed:" in log_path.read_text():
                    raise RuntimeError(f"Owned dx build failed; inspect {log_path}")
                time.sleep(0.1)
            if origin is None:
                raise RuntimeError("Owned server did not become ready within its startup bound")
            (out / "origin.txt").write_text(origin + "\n")
            driver = (["python3", str(Path(__file__).resolve().parent / "tests" / "web-startup-agentfox.py"), origin, str(out)]
                      if args.agentfox else ["node", str(Path(__file__).resolve().parent / "tests" / "web-startup.mjs"), str(playwright), str(browser), origin, str(out)])
            with subprocess.Popen(driver, env=env, cwd=out) as automation:
                try:
                    result = automation.wait(timeout=600 if args.goals else 300)
                    if result != 0:
                        raise RuntimeError(f"Browser acceptance failed: {result}; inspect {out}")
                finally:
                    if automation.poll() is None:
                        # Both browser drivers handle termination and close their owned session.
                        automation.terminate()
                        try:
                            automation.wait(timeout=30)
                        except subprocess.TimeoutExpired:
                            automation.kill()
                            automation.wait()
        finally:
            if process.poll() is None:
                process.send_signal(signal.SIGINT if args.serve_target else signal.SIGTERM)
                try:
                    process.wait(timeout=20)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
            (out / "cleanup.json").write_text(json.dumps({"owned_server_pid": process.pid,
                                                          "exit_code": process.returncode}))


if __name__ == "__main__":
    main()

#!/usr/bin/env python3.11
"""Install the exact official SDK wheels into a separate, protected helper.

Run on the build/installation host, never during daemon startup. No account,
claude.ai login, project settings or system-wide Claude runtime is consulted.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import uuid
import venv

SDK_VERSION = "0.2.168"
CLI_VERSION = "2.1.301"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--data-dir", required=True, type=Path)
    parser.add_argument("--wheelhouse", type=Path,
                        help="Use an existing offline wheelhouse instead of PyPI")
    parser.add_argument("--replace", action="store_true",
                        help="Replace the helper, retaining the previous directory; stop SDK runs first")
    args = parser.parse_args()
    if sys.version_info[:2] != (3, 11) or sys.platform != "linux":
        parser.error("This helper package requires CPython 3.11 on Linux; install python3.11 and its venv support")
    if not args.data_dir.is_absolute():
        parser.error("--data-dir must be an explicit absolute runtime data directory")
    source = Path(__file__).resolve().parent
    destination = args.data_dir / "providers" / "claude-agent-sdk" / SDK_VERSION
    if destination.exists() and not args.replace:
        parser.error("Helper exists. Stop active SDK runs and pass --replace to retain/replace it explicitly")
    destination.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    staging = Path(tempfile.mkdtemp(prefix=".install-", dir=destination.parent))
    environment = {"PATH": "/usr/bin:/bin", "HOME": str(staging),
                   "PYTHONNOUSERSITE": "1", "PYTHONDONTWRITEBYTECODE": "1",
                   "PIP_CONFIG_FILE": os.devnull, "PIP_DISABLE_PIP_VERSION_CHECK": "1"}
    try:
        try:
            venv.EnvBuilder(with_pip=True).create(staging / "venv")
        except Exception:
            raise RuntimeError("CPython 3.11 venv/ensurepip is unavailable; install the host's python3.11-venv package") from None
        python = staging / "venv" / "bin" / "python"
        command = [str(python), "-m", "pip", "--isolated", "install", "--no-compile",
                   "--require-hashes", "--only-binary=:all:", "-r", str(source / "requirements.lock")]
        if args.wheelhouse:
            command += ["--no-index", "--find-links", str(args.wheelhouse.resolve())]
        else:
            command += ["--index-url", "https://pypi.org/simple"]
        subprocess.run(command, check=True, env=environment)
        shutil.copyfile(source / "bridge.py", staging / "bridge.py")
        probe = subprocess.run([str(python), str(staging / "bridge.py"), "--probe"],
                               check=True, env=environment, capture_output=True, timeout=20)
        ready = json.loads(probe.stdout)
        if ready != {"type": "ready", "protocol": 1, "sdk_version": SDK_VERSION, "cli_version": CLI_VERSION}:
            raise RuntimeError("Installed helper did not validate the exact official SDK and bundled runtime")
        if destination.exists():
            destination.rename(destination.with_name(destination.name + ".previous-" + uuid.uuid4().hex))
        staging.rename(destination)
        print("Installed and offline-probed official Claude SDK " + SDK_VERSION + " / bundled CLI " + CLI_VERSION)
        print("Helper: " + str(destination))
        print("No provider credentials were read and no inference request was sent.")
    finally:
        if staging.exists():
            shutil.rmtree(staging)


if __name__ == "__main__":
    main()

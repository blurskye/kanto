#!/usr/bin/env python3
"""Stage a fresh Linux user installation; never stop listeners or migrate profiles.

Usage: install-user-daemon.py /absolute/verified/package
Then: systemctl --user enable --now kanto.service
"""
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import sys


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def main():
    if len(sys.argv) != 2:
        raise SystemExit(__doc__)
    package = Path(sys.argv[1]).resolve(strict=True)
    home = Path.home().resolve(strict=True)
    if home.is_relative_to("/tmp"):
        raise SystemExit("Use the real user's HOME, not a preview home.")
    manifest = json.loads((package / "bundle.json").read_text())
    executable = package / "kanto-daemon"
    assert not executable.is_symlink() and digest(executable) == manifest["server_sha256"]
    assert manifest["api_version"] == 2
    for name, expected in manifest["files"].items():
        asset = package / "public" / name
        assert asset.resolve().is_relative_to(package / "public") and not asset.is_symlink()
        assert digest(asset) == expected, f"Package asset mismatch: {name}"
    for name, expected in manifest.get("claude_sdk_helper", {}).items():
        helper = package / name
        assert helper.resolve().is_relative_to(package / "providers") and not helper.is_symlink()
        assert digest(helper) == expected, f"Provider helper mismatch: {name}"
    browser = package / 'browser'
    if 'browser_toolchain_sha256' in manifest:
        descriptor = browser / 'toolchain.json'
        assert not browser.is_symlink() and descriptor.is_file() and not descriptor.is_symlink()
        assert digest(descriptor) == manifest['browser_toolchain_sha256'], 'Browser toolchain mismatch'
        toolchain = json.loads(descriptor.read_text())
        assert set(toolchain) == {'version', 'root'} and toolchain['version'] == 1
        assert Path(toolchain['root']).parent == Path('/nix/store') and Path(toolchain['root']).is_dir()
    else:
        assert not browser.exists(), 'Browser toolchain has no declared checksum'
    # One data root, the rule kanto_platform::paths::default_data_dir uses:
    # $XDG_DATA_HOME when it is absolute, else ~/.local/share, then /kanto.
    xdg = os.environ.get("XDG_DATA_HOME", "")
    share = Path(xdg) if os.path.isabs(xdg) else home / ".local/share"
    config = Path(os.environ.get("XDG_CONFIG_HOME", home / ".config"))
    data = share / "kanto"
    app = share / "kanto-app"
    unit = config / "systemd/user/kanto.service"
    launcher = home / ".local/bin/kanto-open"
    desktop = share / "applications/kanto.desktop"
    for path in (data, app, unit, launcher, desktop):
        assert path.is_absolute() and not path.exists() and not path.is_symlink(), f"Refusing to replace {path}"
        for parent in path.parents:
            if parent.exists():
                info = parent.lstat()
                assert not stat.S_ISLNK(info.st_mode) and info.st_uid in (0, os.getuid())
                assert not info.st_mode & 0o022, f"Untrusted installation ancestor: {parent}"
    # Unit/desktop quoting deliberately supports ordinary home paths only.
    for path in (data, app, unit, launcher, desktop, home):
        assert re.fullmatch(r"/[A-Za-z0-9_./-]+", str(path)), "Unsupported installation path characters"
    os.umask(0o077)
    data.mkdir(parents=True, mode=0o700)
    release = app / "releases" / manifest["server_sha256"][:16]
    release.parent.mkdir(parents=True, mode=0o700)
    shutil.copytree(package, release, symlinks=False)
    assert digest(release / "kanto-daemon") == manifest["server_sha256"]
    dependencies = (release / "runtime-dependencies.txt").read_text()
    roots = sorted(set(re.findall(r"/nix/store/[a-z0-9]{32}-[^/\s)]+", dependencies)))
    if roots:
        gcroots = app / "gcroots"
        gcroots.mkdir(mode=0o700)
        for root in roots:
            assert Path(root).exists()
            subprocess.run(["nix-store", "--add-root", str(gcroots / Path(root).name), "--indirect", "--realise", root], check=True, stdout=subprocess.DEVNULL)
    unit.parent.mkdir(parents=True, exist_ok=True)
    unit.write_text(f"""[Unit]
Description=Kanto local AI runtime

[Service]
Type=simple
ExecStart={release}/kanto-daemon --managed-daemon
WorkingDirectory={home}
Environment=KANTO_DATA_DIR={data}
Environment=KANTO_PUBLIC_ORIGIN=http://localhost:8192
Environment=KANTO_DAEMON_PORT=8192
UnsetEnvironment=LD_LIBRARY_PATH LD_PRELOAD DATABASE_URL
UMask=0077
Restart=on-failure
RestartSec=5
TimeoutStopSec=45

[Install]
WantedBy=default.target
""")
    launcher.parent.mkdir(parents=True, exist_ok=True)
    systemctl = shutil.which("systemctl")
    xdg_open = shutil.which("xdg-open")
    shell = shutil.which("sh")
    curl = shutil.which("curl")
    assert systemctl and xdg_open and shell and curl
    launcher.write_text(f"""#!{shell}
set -e
{systemctl} --user start kanto.service
attempt=0
until {curl} --noproxy '*' --unix-socket {data}/daemon.sock -fsS -X POST http://localhost:8192/api/daemon/ready >/dev/null 2>&1; do
    attempt=$((attempt + 1))
    if [ "$attempt" -ge 120 ]; then echo 'Kanto did not become ready; inspect journalctl --user -u kanto.service' >&2; exit 1; fi
    {systemctl} --user is-active --quiet kanto.service || exit 1
    sleep 0.25
done
exec {xdg_open} http://localhost:8192
""")
    launcher.chmod(0o700)
    desktop.parent.mkdir(parents=True, exist_ok=True)
    desktop.write_text(f"""[Desktop Entry]
Type=Application
Name=Kanto Bot
Comment=Local AI conversations and coding tools
Exec={launcher}
Icon=utilities-terminal
Terminal=false
Categories=Development;
""")
    (app / "installation.json").write_text(json.dumps({"package": str(release), "data": str(data), "origin": "http://localhost:8192", "server_sha256": manifest["server_sha256"]}, indent=2))
    subprocess.run([systemctl, "--user", "daemon-reload"], check=True)
    print(json.dumps({"package": str(release), "data": str(data), "unit": str(unit), "launcher": str(launcher), "started": False}, indent=2))


if __name__ == "__main__":
    main()

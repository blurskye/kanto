"""Install Firefox policy in the packaged engine, before the daemon inventories it."""
import json
from pathlib import Path
import sys


# Firefox 152's DisableAccounts locks identity.fxaccounts.enabled (including Sync).
# DisableTelemetry locks health and usage uploads, data submission and archiving.
# The Preferences policy only accepts specific prefixes; use it for browser features.
POLICIES = {
    "DisableAccounts": True,
    "DisableTelemetry": True,
    "DisableFirefoxStudies": True,
    "Preferences": {
        name: {"Value": False, "Status": "locked"}
        for name in (
            "browser.crashReports.unsubmittedCheck.autoSubmit2",
            "browser.newtabpage.activity-stream.telemetry",
            "browser.newtabpage.activity-stream.telemetry.ut.events",
            "browser.newtabpage.activity-stream.telemetry.privatePing.enabled",
            "browser.search.serpEventTelemetryCategorization.enabled",
        )
    },
}


def install(browser, platform):
    resources = "AgentFox.app/Contents/Resources" if platform == "darwin" else "engine"
    directory = browser / resources / "distribution"
    policy = directory / "policies.json"
    inventory = browser / "runtime-dependencies.txt"
    # A copied archive must not redirect writes to its source or outside the package.
    for path in (policy, inventory):
        if path.resolve() != path.absolute():
            raise SystemExit(f"Unexpected link in browser package: {path}")
    directory.mkdir(exist_ok=True)
    policy.write_text(json.dumps({"policies": POLICIES}, indent=2) + "\n", encoding="utf-8")

    # Only Linux has a per-file browser inventory. Replace any cached policy row.
    if platform == "linux":
        relative = policy.relative_to(browser).as_posix()
        rows = inventory.read_text(encoding="utf-8").splitlines()
        rows = [row for row in rows if not row.startswith(relative + "\t")]
        rows.append(f"{relative}\tagentfox\t-\tApache-2.0\thttps://github.com/blurskye/kanto")
        inventory.write_text("\n".join(rows) + "\n", encoding="utf-8")


if __name__ == "__main__":
    install(Path(sys.argv[1]).resolve(), sys.platform)

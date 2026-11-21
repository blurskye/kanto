#!/usr/bin/env python3
"""Source-only admission compatibility guard; NOT runtime/build acceptance."""
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[1]
VERSION = 2
ROUTES = {
    "START_RUN": ("/api/v2/agent/run/start", "backend/api/src/agent_runtime.rs", "start_agent_run", "frontends/client/src/runs.rs"),
    "SUBMIT_TASK": ("/api/v2/tasks/submit", "backend/api/src/tasks.rs", "submit_task", "frontends/client/src/tasks/mod.rs"),
}
LEGACY = ("/api/agent/run/start", "/api/tasks/submit")


def check_sources(root=ROOT):
    failures = []
    contracts = (root / "shared/contracts/src/daemon.rs").read_text()
    version = re.search(r"pub const API_VERSION: u32 = (\d+);", contracts)
    if not version or int(version[1]) != VERSION:
        failures.append("managed API_VERSION must be exactly 2")
    for name, (path, api, function, client) in ROUTES.items():
        constant = f'pub const {name}: &str = "{path}";'
        if contracts.count(constant) != 1:
            failures.append(f"missing exact admission constant {name}")
        source = (root / api).read_text()
        routes = re.findall(r'#\[post\("([^\"]+)"[^\]]*\)\]\s*pub async fn (\w+)\(', source)
        if [route for route, handler in routes if handler == function] != [path]:
            failures.append(f"{api}: generated {function} must register only {path}")
        client_source = (root / client).read_text()
        if not re.search(rf"\.json\(\s*kanto_contracts::daemon::admission::{name}\s*,", client_source):
            failures.append(f"{client}: admission must use shared {name}")
        if any(f'"{legacy}"' in client_source for legacy in LEGACY):
            failures.append(f"{client}: legacy mutation URL/fallback present")
        if "ClientError::Rejected(404) => ClientError::Incompatible" not in client_source:
            failures.append(f"{client}: missing versioned route must report incompatibility")
    for source in (root / "backend/api/src").rglob("*.rs"):
        text = source.read_text()
        for legacy in LEGACY:
            if re.search(rf'#\[post\(\s*"{re.escape(legacy)}"', text):
                failures.append(f"{source.relative_to(root)}: legacy admission execution registration")
    intent = (root / "shared/contracts/src/runs.rs").read_text().split("pub struct AgentChatIntent {", 1)[1].split("\n}", 1)[0]
    field = "pub access_scope: access::AccessScope,"
    if field not in intent:
        failures.append("public admission must require typed nonoptional access_scope")
    else:
        attributes = intent.split(field, 1)[0].rsplit("pub bot_id:", 1)[1]
        if re.search(r"#\[serde\([^\]]*\bdefault", attributes):
            failures.append("public access_scope cannot have a wire default")
    local = (root / "frontends/client/src/local.rs").read_text()
    if "ready.api_version == API_VERSION" not in local:
        failures.append("private local attach must check exact API version")
    rpc = (root / "backend/api/src/application_rpc.rs").read_text()
    if 'Some("/api/agent/run/start" | "/api/tasks/submit")' not in rpc or "return ApplicationResponse::error(404);" not in rpc:
        failures.append("device RPC must explicitly refuse retired admission paths")
    for script, pattern in (
        ("scripts/package-daemon.sh", r"'api_version':\s*(\d+)"),
        ("scripts/check-linux-package.py", r"'api_version':\s*(\d+)"),
        ("scripts/install-user-daemon.py", r'manifest\["api_version"\] == (\d+)'),
    ):
        match = re.search(pattern, (root / script).read_text())
        if not match or int(match[1]) != VERSION:
            failures.append(f"{script}: package API version must match contracts")
    for cli in ("frontends/cli/src/app.rs", "frontends/cli/src/tui.rs"):
        if f'"{LEGACY[0]}"' in (root / cli).read_text():
            failures.append(f"{cli}: live loopback admission fixture still targets legacy path")
    return failures


def main():
    failures = check_sources()
    if failures:
        print("\n".join(failures), file=sys.stderr)
        return 1
    print("access admission source boundary holds (behavioral tests still required)")
    return 0


if __name__ == "__main__":
    sys.exit(main())

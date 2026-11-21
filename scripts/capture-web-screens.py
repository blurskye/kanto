#!/usr/bin/env python3
"""Capture the real web app on the builder, with private data and an offline provider.

Run from the worktree root: python3 scripts/capture-web-screens.py
One screen: python3 scripts/capture-web-screens.py --only p10-tool-subagents
Names: python3 scripts/capture-web-screens.py --list
Failures are listed in target/web-screens/failures.txt; other screens continue.
--only replaces only the requested PNGs, retaining other captures.
Outputs target/web-screens/{desktop,phone}/NAME.png. Packages the production
web server and uses its pinned Chromium/Playwright toolchain, not a live daemon.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import tempfile
import time


# PNG stems are the public selection names. Each entry is an independent recipe,
# not a checkpoint in a long regression scenario.
SCREENS = []


def screen(name, view, layout="desktop", **options):
    SCREENS.append(dict(name=name, view=view, layout=layout, **options))


for name, options in (
    ("d01-empty-chat", {}), ("d01-empty-chat-light", dict(light=True)),
    ("d01-empty-chat-light-resized", dict(light=True, resized=True)),
    ("d01-empty-chat-dark-resized", dict(resized=True)),
    ("d01-empty-chat-cleared-default", dict(background="plain")),
    ("d01-empty-chat-custom", dict(background="custom")),
    ("d01-empty-chat-cleared-custom", dict(background="plain")),
):
    screen(name, "empty", **options)
for name, phase in (
    ("19-mention-menu", "files"), ("20-mention-lines", "lines"),
    ("21-mention-agent", "agent"), ("22-chips-in-draft", "chips"),
    ("23-mention-shortcuts", "shortcuts"),
):
    screen(name, "mention", phase=phase)
for name, phase in (
    ("23-paste-chip", "paste"), ("24-paste-peek", "peek"),
    ("25-backspace-chip", "backspace"), ("26-recall-up", "recall"),
):
    screen(name, "paste", phase=phase)
for suffix, scroll in (("", 1), ("-middle", 0.5)):
    screen(f"24-paste-peek-short{suffix}", "paste", phase="peek", short=True, scroll=scroll)
    screen(f"20-mention-lines-short{suffix}", "mention", phase="short", short=True, scroll=scroll)
screen("29-sent-with-chips", "sent-chips")
screen("p-sent-with-chips", "sent-chips", "phone")
for name, phase in (
    ("27-quote-button", "quote"),
    ("28-quote-chip-note", "quote-note"),
    ("30-terminal-add-to-chat", "terminal"),
    ("31-terminal-chip-in-composer", "terminal-chip"),
    ("32-editor-add-to-chat-below", "editor"),
    ("33-editor-chip-in-composer", "editor-chip"),
    ("34-sent-editor-terminal-chips", "sent"),
):
    screen(name, "selection", phase=phase)
screen("s05-add-to-chat", "settings", section="shortcuts", title="Shortcuts", action="add-to-chat")
screen("d-320-skills-global", "settings", section="skills", title="Skills", globalSkill=True)
screen("p-320-skills-global", "settings", "phone", section="skills", title="Skills", globalSkill=True)
screen("access-menu", "access")
screen("d02-chat-tools", "chat")
for layout, prefix in (("desktop", "d"), ("phone", "p")):
    screen(f"{prefix}-314-spawned-agent", "chat", layout, spawnedAgent=True)
    screen(f"{prefix}-314-dashboard-agent", "dashboard", layout, agentQuestion=True)
screen("d-314-subagents", "subagents")
for name, options in (
    ("d-322-bar-working", {}),
    ("d-322-bar-mixed", dict(mixed=True)),
    ("d-322-bar-open", dict(openSwitcher=True, switches=True)),
    ("d-322-bar-open-light", dict(openSwitcher=True, light=True)),
    ("d-322-bar-1024", dict(width=1024, queueMessage=True)),
):
    screen(name, "subagent-bar", **options)
screen("p-323-bar-working", "subagent-bar", "phone")
screen("p-323-bar-open", "subagent-bar", "phone", openSwitcher=True, tapSwitch=True)
for name, step in (
    ("d02-question-1", "first"), ("d02-question-2", "second"),
    ("d02-question-other", "other"), ("d02-transcript-answered", "answered"),
    ("d02-question-header", "header"), ("d02-question-dismissed", "dismissed"),
):
    screen(name, "question", question=step)
for name, step in (
    ("p02-question-1", "first"), ("p02-question-other", "other"),
    ("p02-question-answered", "answered"), ("p02-question-stopped", "stopped"),
    ("p02-question-compact", "compact"), ("p02-question-dismissed", "dismissed"),
):
    screen(name, "question", "phone", question=step)
screen("d02-activity-open", "chat", activity="open")
screen("d02-activity-light", "chat", activity="open", light=True)
screen("d02-activity-live", "chat", activity="live")
screen("p02-activity-open", "chat", "phone", activity="open")
screen("p02-activity-light", "chat", "phone", activity="open", light=True)
screen("p02-activity-live", "chat", "phone", activity="live")
for prefix, layout in (("d", "desktop"), ("p", "phone")):
    screen(f"{prefix}02-run-failed", "chat", layout, notice="failed")
    screen(f"{prefix}02-run-retry", "chat", layout, notice="retry", light=prefix == "p")
    screen(f"{prefix}02-run-limit-menu", "chat", layout, notice="limit", light=prefix == "p")
    if layout == "phone":
        screen("p02-run-retry-dark", "chat", layout, notice="retry")
        screen("p02-run-limit-menu-dark", "chat", layout, notice="limit")
screen("d05-model-picker", "model-picker")
screen("d06-dropdown", "project-picker")
screen("d10-panel-empty", "surface")
screen("d09-panel-open", "browser")
for name, title, options in (
    ("d11-sidebar-bots", "Bots", {}), ("d12-sidebar-projects", "Projects", {}),
    ("d13-sidebar-project-open", "Projects", dict(open=True)),
    ("d14-sidebar-chats", "Chats", {}), ("d15-sidebar-hover-gaze", "Bots", dict(hover=True)),
):
    screen(name, "sidebar", title=title, **options)
screen("d14b-chat-rename-failure", "sidebar", title="Chats", renameFailure=True)
for view, light in (
    ("bots", False), ("chats", False), ("paused", False), ("marked", False),
    ("edit", False), ("bots", True), ("chats", True),
):
    screen(f"p-321-bot-{view}" + ("-light" if light else ""), "bot-page", "phone", step=view, light=light)
screen("p-316-chat-statuses", "sidebar", "phone", title="Chats", rowStatus=True, phoneStatus=True)
screen("p-316-bot-statuses", "sidebar", "phone", title="Bots", rowStatus=True, phoneStatus=True)
screen("d-315-chat-statuses", "sidebar", title="Chats", rowStatus=True)
screen("d-315-chat-statuses-light", "sidebar", title="Chats", rowStatus=True, light=True)
screen("d-315-bot-statuses", "sidebar", title="Bots", rowStatus=True)
screen("d-315-chat-statuses-1024", "sidebar", title="Chats", width=1024, rowStatus=True)
screen("d-315-tab-statuses", "sidebar", title="Chats", rowStatus=True, tabStatus=True)
screen("d16-dashboard", "dashboard", completedTimeline=True, background="plain")
screen("d16b-dashboard-empty", "dashboard", emptyTimeline=True, background="plain")
screen("d16f-dashboard-stop-failure", "dashboard", stopFailure=True, background="plain")
screen("d16f-dashboard-completed", "dashboard", completedTimeline=True)
screen("d16c-dashboard-yesterday", "dashboard", yesterday=True)
for name, section, title in (
    ("s01-general", "general", "General"), ("s02-chat", "chat", "Chat"),
    ("s03-appearance", "appearance", "Appearance"), ("s04-notifications", "notifications", "Notifications"),
    ("s05-shortcuts", "shortcuts", "Shortcuts"), ("s06-providers", "providers", "Providers"),
    ("s07-models", "models", "Models"), ("s08-agents", "agents", "Agents"),
    ("s09-bots", "bots", "Bots"), ("s10-memory", "memory", "Context & memory"),
    ("s11-media", "media", "Media & voice"), ("s12-usage", "usage", "Usage"),
    ("s13-tools", "tools", "Tools & permissions"), ("s14-extensions", "extensions", "Extensions & MCP"),
    ("s14b-skills", "skills", "Skills"), ("s15-hooks", "hooks", "Hooks"),
    ("s16-editor-terminal", "editor-terminal", "Editor & terminal"), ("s17-browser", "browser", "Browser"),
    ("s18-machines", "machines", "Machines"), ("s19-projects", "projects", "Projects"),
    ("s20-secrets", "secrets", "Secrets"), ("s21-network", "network", "Network"),
    ("s22-data", "data", "Data & updates"),
):
    screen(name, "settings", section=section, title=title)
for light in (False, True):
    screen(f"s03-background-{'light' if light else 'dark'}", "settings",
           section="appearance", title="Appearance", light=light, action="background")
    screen(f"s03-background-fuji-{'light' if light else 'dark'}", "settings",
           section="appearance", title="Appearance", light=light, action="background", picture="Red Fuji")
screen("p15-background", "settings", "phone", section="appearance", title="Appearance", action="background")
screen("s05-shortcut-save", "settings", section="shortcuts", title="Shortcuts", action="shortcut-save")
screen("s22-data-import", "settings", section="data", title="Data & updates", action="open-import")
screen("s22-data-imported", "settings", section="data", title="Data & updates", action="import")
screen("s08-agent-save", "detail", section="agents", title="Sisyphus", action="agent-save")
screen("p08-agent-save", "settings", "phone", section="agents", title="Agents", action="agent-save")
screen("s06b-provider-save-refused", "detail", section="providers", title="Custom Provider", action="provider-save")
screen("p06-provider-refresh-refused", "settings", "phone", section="providers", title="Providers & accounts", action="provider-refresh")
screen("d05-advanced-model-settings", "advanced-model-settings")
screen("d05-advanced-model-settings-refused", "advanced-model-settings", phase="refused")
screen("s22-data-too-large", "settings", section="data", title="Data & updates", action="too-large")
for name, section, title in (
    ("s08b-agent-detail", "agents", "Sisyphus"),
    ("s06b-provider-detail", "providers", "Local account"),
    ("s07b-pool-detail", "models", "Local models"),
    ("s09b-bot-detail", "bots", "Helper"),
    ("s19b-project-detail", "projects", "Chat screens"),
):
    screen(name, "detail", section=section, title=title)
screen("s09b-bot-detail-light", "detail", section="bots", title="Helper", light=True)
screen("s06c-add-connection", "add-provider", section="providers", title="Providers")
screen("s06d-add-connection-method", "add-provider", section="providers", title="Providers", method=True)
screen("p01-chat", "chat", "phone")
screen("p18-bot-new", "new-bot", "phone")
screen("p18-bot-new-light", "new-bot", "phone", light=True)
screen("p01-empty-chat", "empty", "phone")
screen("03-unread-new-divider-folded", "new-divider")
screen("09-back-new-divider-worked-for", "new-divider", reopen=True)
screen("30-1024-unread-folded", "new-divider", resized=True)
screen("p-new-divider", "new-divider", "phone")
for name, phase in (("44-phone-quote-pill", "quote"), ("45-phone-quote-chip-note", "quote-note"),
                    ("46-phone-quote-in-draft", "quote-draft")):
    screen(name, "selection", "phone", phase=phase)
for name, title in (("p03-nav-bots", "Bots"), ("p04-nav-projects", "Projects"), ("p05-nav-chats", "Chats")):
    screen(name, "sidebar", "phone", title=title)
screen("p11-new-tab", "surface", "phone")
for name, view, options in (
    ("p06-tools-sheet", "tools", {}), ("p06b-tool-menu", "more", {}),
    ("p06b-tool-menu-light", "more", dict(light=True)),
    ("p07-tool-browser", "browser", {}), ("p07-tool-browser-light", "browser", dict(light=True)),
    ("p07-tool-browser-recent", "browser", dict(recent=True)),
    ("p07-tool-browser-recent-light", "browser", dict(recent=True, light=True)),
    ("p08-tool-terminal", "terminal", {}),
    ("p09-tool-editor", "editor", {}),
    ("p10-tool-subagents", "subagents", {}), ("p10-tool-subagents-existing-empty", "subagents", dict(empty=True)),
    ("p12-dashboard", "dashboard", {}),
    ("p13-dashboard-sheet", "dashboard", dict(runSheet=True)),
    ("p14-dashboard-timeline-pinch", "dashboard", dict(pinch=True)),
    ("p16-chat-codemode-script", "chat", dict(codemodeScript=True)),
    ("p17-bot-open", "bot", {}),
    ("p19-bot-menu", "bot", dict(menu=True)),
    ("p-access-menu", "access", {}),
    ("p-model-picker", "model-picker", {}),
    ("p15-settings-appearance", "settings", dict(section="appearance", title="Appearance")),
):
    screen(name, view, "phone", **options)
for name, layout in (("d16-reset-eligible", "desktop"), ("p12-dashboard-reset-eligible", "phone")):
    for light in (False, True):
        screen(f"{name}-{'light' if light else 'dark'}", "dashboard", layout, reset=True, light=light)

for layout, prefix in (("desktop", "d"), ("phone", "p")):
    for theme in ("dark", "light"):
        for phase in ("failed", "pending", "refused", "accepted"):
            screen(f"{prefix}-uf-retry-{phase}-{theme}", "retry-turn", layout, light=theme == "light", phase=phase)

for layout, prefix in (("desktop", "d"), ("phone", "p")):
    for theme in ("dark", "light"):
        for phase in ("row", "edit", "refused", "saved", "menu"):
            screen(f"{prefix}-uf-leader-{phase}-{theme}", "leader-key", layout,
                   light=theme == "light", phase=phase, action="leader-save-refused" if phase == "refused" else None)

for layout, prefix in (("desktop", "d"), ("phone", "p")):
    for theme in ("dark", "light"):
        for phase in ("roster", "add-dialog", "add-pending", "add-refused", "added", "default-dialog",
                      "default-pending", "default-refused", "default", "agent-picker", "agent-pending", "agent-refused", "agent"):
            screen(f"{prefix}-uf-browser-{phase}-{theme}", "browser-profiles", layout, light=theme == "light", phase=phase)


def select_screens(names):
    if names is None:
        return SCREENS
    by_name = {item["name"]: item for item in SCREENS}
    return [by_name[name] for name in dict.fromkeys(names)]


def stop_capture(process, browser_pid_file):
    try:
        if process.poll() is None:
            # Let the driver's signal handler close Playwright and Chromium.
            process.terminate()
        try:
            process.wait(timeout=15)
        except subprocess.TimeoutExpired:
            os.killpg(process.pid, signal.SIGKILL)
            process.wait()
    finally:
        # Chromium is a separate group, not part of Node's session. The driver
        # removes this private PID file only after its browser has closed.
        if browser_pid_file.exists():
            browser_pid = int(browser_pid_file.read_text())
            try:
                os.killpg(browser_pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            browser_pid_file.unlink()


def groups_for(screens):
    """Give state-changing scenes their own daemon and bound shared batches."""
    shared = []
    isolated = []
    mutating = {
        "mention", "paste", "sent-chips", "selection", "new-divider", "question",
        "new-bot", "bot", "bot-page", "advanced-model-settings", "browser", "tools",
        "more", "terminal", "retry-turn", "leader-key", "browser-profiles", "subagent-bar",
    }
    seeded_sections = {"tools", "extensions", "skills", "hooks"}
    for item in screens:
        if (item["view"] in mutating or item.get("activity") == "live"
                or item.get("section") in seeded_sections
                or item.get("background") == "custom"
                or any(item.get(key) for key in (
                    "action", "emptyTimeline", "agentQuestion", "stopFailure",
                    "codemodeScript", "notice", "rowStatus", "renameFailure",
                ))):
            isolated.append([item])
        else:
            shared.append(item)
    return [shared[i:i + 32] for i in range(0, len(shared), 32)] + isolated


def run_group(group, root, output, server, driver, toolchain):
    with tempfile.TemporaryDirectory(prefix="kanto-web-capture-") as directory:
        state = Path(directory)
        # Same isolation as check-web-startup.py: no credentials, proxy, profile,
        # inherited data directory, session bus or fixed listening port.
        env = {key: value for key, value in os.environ.items() if key in (
            "PATH", "LANG", "LC_ALL", "TZ", "LD_LIBRARY_PATH", "FONTCONFIG_FILE",
            "FONTCONFIG_PATH", "SSL_CERT_FILE", "NIX_SSL_CERT_FILE")}
        for key, name in (("HOME", "home"), ("XDG_CONFIG_HOME", "config"),
                          ("XDG_DATA_HOME", "data"), ("XDG_CACHE_HOME", "cache"),
                          ("XDG_RUNTIME_DIR", "runtime")):
            path = state / name
            path.mkdir(mode=0o700)
            env[key] = str(path)
        env.update(KANTO_DATA_DIR=str(state / "data"), IP="127.0.0.1", PORT="0",
                   DIOXUS_PUBLIC_PATH=str(server.parent / "public"),
                   DBUS_SESSION_BUS_ADDRESS=f"unix:path={state}/runtime/no-session-bus")
        log_path = state / "server.log"
        with log_path.open("w") as log:
            process = subprocess.Popen([str(server), "--standalone"], cwd=state, env=env,
                                       stdout=log, stderr=log, start_new_session=True)
            try:
                origin = None
                for _ in range(900):
                    if process.poll() is not None:
                        raise RuntimeError(f"Owned server exited: {process.returncode}")
                    match = re.search(r"Kanto Bot runtime listening at (http://(?:127\.0\.0\.1|localhost):[0-9]+)",
                                      log_path.read_text())
                    if match:
                        origin = match[1]
                        if int(origin.rsplit(":", 1)[1]) in (8192, 9333):
                            raise RuntimeError("Owned server selected a forbidden port")
                        break
                    time.sleep(0.1)
                if origin is None:
                    raise RuntimeError("Owned server did not become ready")
                automation = subprocess.Popen(
                    [str(driver / "node"), str(root / "scripts/fixtures/capture-web-screens.mjs"),
                     str(driver / "package"), str(toolchain / "bin/chromium"),
                     origin, str(state), str(output), json.dumps(group)], cwd=state, env=env, start_new_session=True)
                try:
                    result = automation.wait(timeout=120 + 90 * len(group))
                finally:
                    stop_capture(automation, state / "capture-browser.pid")
            except BaseException:
                print(log_path.read_text(errors="replace")[-6000:], flush=True)
                raise
            finally:
                # Stop only our own process group, including any owned helpers.
                try:
                    os.killpg(process.pid, signal.SIGTERM)
                except ProcessLookupError:
                    pass
                try:
                    process.wait(timeout=20)
                except subprocess.TimeoutExpired:
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait()
        report = state / "failures.txt"
        if not report.is_file():
            raise RuntimeError(f"Capture driver exited without a report ({result})")
        return result, report.read_text()


def capture_group(group, root, output, server, driver, toolchain):
    try:
        return run_group(group, root, output, server, driver, toolchain)
    except Exception as error:
        report = []
        for item in group:
            (output / item["layout"] / f"{item['name']}.png").unlink(missing_ok=True)
            report.append(f"{item['name']}: Couldn't complete the capture group. Try again. ({error})\n")
        print("".join(report), end="", flush=True)
        return 1, "".join(report)


def selected_screens(only, both_themes, layout):
    requested = [item for item in select_screens(only) if layout is None or item["layout"] == layout]
    if both_themes:
        scenes = {item["name"]: item for item in requested}
        for item in requested:
            name = item["name"]
            light = item.get("light", False)
            if light:
                other = re.sub(r"-light(?=-|$)", "-dark", name, count=1)
                other = other if other != name else name + "-dark"
                if re.sub(r"-light(?=-|$)", "", name, count=1) in scenes:
                    continue
            else:
                base = re.sub(r"-dark(?=-|$)", "", name, count=1)
                if base != name and scenes.get(base, {}).get("light", False):
                    continue
                other = re.sub(r"-dark(?=-|$)", "-light", name, count=1)
                other = other if other != name else name + "-light"
            scenes.setdefault(other, dict(item, name=other, light=not light))
        requested = list(scenes.values())
    return requested


def write_report(path, reports):
    pending = path.with_suffix(".tmp")
    pending.write_text("".join(reports))
    pending.replace(path)


def interrupted(group):
    return "".join(f'{item["name"]}: Couldn\'t finish the capture. Try again.\n' for item in group)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--only", nargs="+", choices=[item["name"] for item in SCREENS], metavar="NAME")
    parser.add_argument("--both-themes", action="store_true",
                        help="Capture each requested scene in dark and light")
    parser.add_argument("--layout", choices=("desktop", "phone"), help="Run one layout as an independent shard")
    parser.add_argument("--jobs", type=int, choices=range(1, 5), default=3,
                        help="Number of independent capture groups to run at once (default: 3)")
    parser.add_argument("--list", action="store_true", help="Print PNG stems without building or starting anything")
    args = parser.parse_args()
    requested = selected_screens(args.only, args.both_themes, args.layout)
    if not requested:
        parser.error("No screens match the requested layout.")
    if args.list:
        print("\n".join(item["name"] for item in requested))
        return 0
    root = Path(__file__).resolve().parents[1]
    output = root / "target/web-screens"
    output.mkdir(parents=True, exist_ok=True)
    # Do not erase unrelated captures during a one-screen check.
    for layout in ("desktop", "phone"):
        (output / layout).mkdir(exist_ok=True)
    for item in requested:
        (output / item["layout"] / f"{item['name']}.png").unlink(missing_ok=True)
    failures = output / (f"failures-{args.layout}.txt" if args.layout else "failures.txt")
    groups = groups_for(requested)
    # If the outer deadline interrupts this shard, every unfinished group
    # already has explicit failed outcomes. Replace only settled group entries.
    reports = [interrupted(group) for group in groups]
    write_report(failures, reports)
    try:
        package = subprocess.run(["bash", "scripts/package-daemon.sh"], cwd=root,
                                 check=True, stdout=subprocess.PIPE, text=True)
        server = Path(package.stdout.strip()) / "kanto-daemon"
        toolchain = Path(json.loads((server.parent / "browser/toolchain.json").read_text())["root"])
        driver = toolchain / "python/lib/python3.11/site-packages/playwright/driver"
        subprocess.run([str(driver / "node"), str(root / "scripts/fixtures/capture-web-screens.test.mjs")],
                       cwd=root, check=True)
    except Exception as error:
        message = f"capture setup: {error}"
        write_report(failures, (f"{item['name']}: {message}\n" for item in requested))
        print(message, flush=True)
        return 1

    result = 0
    with ThreadPoolExecutor(max_workers=args.jobs) as pool:
        jobs = {pool.submit(capture_group, group, root, output, server, driver, toolchain):
                index for index, group in enumerate(groups)}
        for job in as_completed(jobs):
            status, report = job.result()
            result |= status
            reports[jobs[job]] = report
            write_report(failures, reports)
    captured = sum((output / item["layout"] / f"{item['name']}.png").is_file() for item in requested)
    print(f"Web captures: {captured} passed, {len(requested) - captured} failed.", flush=True)
    return 1 if result or captured != len(requested) else 0


if __name__ == "__main__":
    raise SystemExit(main())

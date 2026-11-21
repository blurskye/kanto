#!/usr/bin/env python3
"""Build and capture the real GPUI app on the Linux builder, using disposable state.

From the worktree root:
  builder submit kanto --env linux --wait --artifact target/gpui-screens -- \
    python3 scripts/capture-gpui-screens.py

To run the bounded recipe matrix in both themes with prebuilt binaries:
  bash scripts/capture-gpui-batch.sh APP DAEMON [OUTPUT]

Quote QA: run --quote-selection --no-build with --theme dark and --theme light,
using separate output directories for the two themes.

Only PNGs go in the artifact directory. Captures that need a provider use an owned loopback peer.
A crashing Settings page is reported and skipped so other pages can be captured.
"""
import argparse
import base64
import csv
import io
import http.cookiejar
import json
import os
from pathlib import Path
import secrets
import select
import shutil
import signal
import socket
import subprocess
import tempfile
import time
import urllib.error
import urllib.request


# Titles are the real Settings navigation labels, not application test hooks.
SETTINGS = [
    ("general", "General"),
    ("chat", "Chat"),
    ("appearance", "Appearance"),
    ("notifications", "Notifications"),
    ("shortcuts", "Shortcuts"),
    ("providers", "Providers"),
    ("models", "Models"),
    ("agents", "Agents"),
    ("bots", "Bots"),
    ("memory", "Context & memory"),
    ("media", "Media & voice"),
    ("usage", "Usage"),
    ("tools", "Tools & permissions"),
    ("extensions", "Extensions & MCP"),
    ("skills", "Skills"),
    ("hooks", "Hooks"),
    ("editor-terminal", "Editor & terminal"),
    ("browser", "Browser"),
    ("machines", "Machines"),
    ("projects", "Projects"),
    ("secrets", "Secrets"),
    ("network", "Network"),
    ("data", "Data & updates"),
]
# The window is 1440x900. The sidebar rail is 320px wide under a 40px title row; the content
# panel sits 8px in from the right and bottom edges. Settings keeps its own 280px navigation, and
# its page panel fills the rest of the width.
MAIN = "1112x852+320+40"
RAIL = 320
SETTINGS_RAIL = 280
SETTINGS_PAGE = "1160x858+280+42"
SETTINGS_HEADER = "1160x60+280+0"
PALETTE_SEARCH = "460x24+449+223"
COMPOSER_PROJECT = "235x29+507+498"
USER_PROMPT = "140x48+1124+65"
# The right panel takes 54% of the width beside the rail, inside the content panel's hairline.
SIDE_LEFT = 826
SIDE_HEADER = "605x47+826+41"
SIDE_BODY = "605x803+826+88"



# --transcript: recorded tool calls, a thought and a script, written straight into the
# disposable database in the shapes the backend stores. Capture fixtures only.
SETTLED = "Process tree settled. Project writes, if any, remain applied."
# Exact showcase text from mock-crisp/src/lib/{showcase,data}.ts.
PIPELINE = ('from dataclasses import dataclass\n'
 '\n'
 '@dataclass\n'
 'class ResearchConfig:\n'
 '    window: int = 30\n'
 '    min_samples: int = 12\n'
 '\n'
 'def summarize(observations, config):\n'
 '    samples = observations[-config.window:]\n'
 '    return sum(samples) / len(samples)\n')
GUARDED = ('from dataclasses import dataclass\n'
 'from statistics import fmean\n'
 '\n'
 '@dataclass\n'
 'class ResearchConfig:\n'
 '    window: int = 30\n'
 '    min_samples: int = 12\n'
 '\n'
 'def summarize(observations, config):\n'
 '    samples = observations[-config.window:]\n'
 '    if len(samples) < config.min_samples:\n'
 '        return None\n'
 '    return fmean(samples)\n')
TESTS = ('from research.pipeline import ResearchConfig, summarize\n'
 '\n'
 'def test_small_samples_are_not_promoted():\n'
 '    config = ResearchConfig(min_samples=12)\n'
 '    assert summarize([1, 2, 3], config) is None\n'
 '\n'
 'def test_complete_window_has_a_mean():\n'
 '    config = ResearchConfig(min_samples=3)\n'
 '    assert summarize([2, 4, 6], config) == 4\n')
NOTES_BEFORE = '# Research notes\n\nReview each result independently.\n'
NOTES = ('# Research notes\n'
 '\n'
 'Review each result independently.\n'
 '\n'
 '## Sample integrity\n'
 '\n'
 'Do not promote windows with insufficient observations.\n'
 'Keep the original evidence and the validation result together.\n')
RULE = ('# Sample windows\n'
 '\n'
 'A window needs at least 12 observations before it is summarized.\n'
 'Set the threshold with `ResearchConfig.min_samples`.\n')
SCRIPT = ('const callers = await shell.execute("rg -nF \'summarize(\' research tests");\n'
 'const config = await file.read("research/config.py").catch(() => null);\n'
 'const rule = await file.read("docs/sample-windows.md");\n'
 'const history = await shell.execute("git log --oneline -3 -- research/pipeline.py");\n'
 'return {\n'
 '  callers: callers.stdout.trim().split("\\n"),\n'
 '  config: config ? "found" : "missing",\n'
 '  rule: rule.split("\\n")[2],\n'
 '  history: history.stdout.trim().split("\\n"),\n'
 '};')
SCRIPT_OUTPUT = ('{\n'
 '  "callers": [\n'
 '    "research/pipeline.py:8:def summarize(observations, config):",\n'
 '    "tests/test_pipeline.py:1:from research.pipeline import ResearchConfig, summarize"\n'
 '  ],\n'
 '  "config": "missing",\n'
 '  "rule": "A window needs at least 12 observations before it is summarized.",\n'
 '  "history": [\n'
 '    "4f2c1a9 Summaries use a configurable sample window",\n'
 '    "9b7e0d3 Keep citations with every claim",\n'
 '    "1c5a6f2 Read each source once"\n'
 '  ]\n'
 '}')
USER = ('Windows with too few observations are being summarized as if they were final. Add a '
 'minimum-sample guard to the pipeline, cover it with a test and note the rule. Have one agent '
 'check the sources and another verify the result. Keep the change small.')
THOUGHT = ('A window with too few observations should never come back looking final. `min_samples` is '
 'already in the config, but `summarize` never reads it, so the smallest change is a guard there, '
 'a test for each path and a note that records the rule. I\'ll have Atlas check the sources in the '
 'background while I make the change, and Sol verify it once it is in.')
ANSWER = ('The guard is in and tested; nothing is committed. Review it in **Git**, where the three changes '
 'are waiting in the working tree.\n'
 '\n'
 '- `summarize()` returns `None` for a window with fewer than `min_samples` observations, so an '
 'incomplete window can no longer pass as a final result.\n'
 '- `tests/test_pipeline.py` covers both paths: a short window and a complete one.\n'
 '- `research/NOTES.md` records the rule and why the evidence stays with the result.\n'
 '\n'
 'Sol has finished: both regression checks pass. Atlas and the `pytest` run are still running in '
 'the background; I\'ll report back when they finish.')
SEARCH_OUTPUT = ('3 illustrative source results\n'
 '1. Research methodology — sample design\n'
 '2. Validation notes — independent controls\n'
 '3. Project guide — preserving evidence')
SOURCES = [{'title': 'Research methodology — sample design',
  'url': 'https://example.org/research/methodology/sample-design',
  'excerpt': 'Report a window only once it holds the minimum number of observations; anything '
             'smaller is provisional.'},
 {'title': 'Validation notes — independent controls',
  'url': 'https://example.org/research/validation/independent-controls',
  'excerpt': 'Each result is reviewed on its own, with the evidence that produced it attached.'},
 {'title': 'Project guide — preserving evidence',
  'url': 'https://example.org/research/guide/preserving-evidence',
  'excerpt': 'Keep the observations and the validation outcome together, so a number can always be '
             'traced.'}]

def presentation(kind, title, target, **extra):
    shown = {"version": 1, "kind": kind, "title": title, "target": target, "arguments": {},
             "before": None, "after": None, "preview_omitted": None, "duration_ms": None}
    shown.update(extra)
    return json.dumps(shown)


def read_page(text):
    lines = text.splitlines()
    rows = "".join(f"{number}: {line}\n" for number, line in enumerate(lines, 1))
    return f"Read file, lines 1-{len(lines)}. EOF.\n{rows}"


def command(stdout, exit_code=0):
    outcome = {"scope": "kanto-command-1", "status": "exited", "exit_code": exit_code,
               "signal": None, "stdout_bytes": len(stdout.encode()), "stderr_bytes": 0,
               "output_lossy": False, "output_truncated": False, "cleanup_confirmed": True}
    return f"{json.dumps(outcome)}\n{SETTLED}\nstdout:\n{stdout}\nstderr:\n", outcome


def seed_transcript(database, tools_chat, script_chat):
    import sqlite3
    rows = []

    def say(chat, role, content, payload=None):
        rows.append((chat, role, content, None, None, None, None,
                     json.dumps(payload) if payload else None, None))

    def call(chat, call_id, name, title, target, content, shown, ok=True):
        rows.append((chat, "tool", content, name, title, target, int(ok),
                     json.dumps({"tool_call_id": call_id}), shown))

    say(tools_chat, "user", USER)
    say(tools_chat, "thinking", THOUGHT)
    say(tools_chat, "assistant", "", {"tool_calls": [{"id": f"call_{n}"} for n in range(1, 11)]})
    call(tools_chat, "call_1", "subagent_start", "Start agent", "Atlas",
         json.dumps({"run_id": "fixture-atlas"}),
         presentation("delegate", "Start agent", "Atlas", duration_ms=22000, arguments={
             "agent_id": "Atlas", "task": "Compare the source evidence", "background": True}))
    call(tools_chat, "call_2", "web_search", "Search", "sample size validation methodology",
         SEARCH_OUTPUT, presentation("search", "Search", "sample size validation methodology",
         duration_ms=1300, sources={"more": False, "links": SOURCES}))
    call(tools_chat, "call_3", "file_read", "Read", "research/pipeline.py", read_page(PIPELINE),
         presentation("read", "Read", "research/pipeline.py", duration_ms=200))
    nested = [
        ("shell.execute", "command_run", "Run", "rg -nF 'summarize(' research tests",
         "research/pipeline.py:8:def summarize(observations, config):\n"
         "tests/test_pipeline.py:1:from research.pipeline import ResearchConfig, summarize", True, 80),
        ("file.read", "file_read", "Read", "research/config.py", "No such file: research/config.py", False, 10),
        ("file.read", "file_read", "Read", "docs/sample-windows.md", RULE, True, 20),
        ("shell.execute", "command_run", "Run", "git log --oneline -3 -- research/pipeline.py",
         "4f2c1a9 Summaries use a configurable sample window\n9b7e0d3 Keep citations with every claim\n"
         "1c5a6f2 Read each source once", True, 110),
    ]
    for number, (method, name, title, target, content, ok, took) in enumerate(nested, 1):
        kind = "command" if name == "command_run" else "read"
        details = {}
        if kind == "command":
            content, outcome = command(content)
            details = {"project_details": {"type": "command", **outcome}}
        elif ok:
            content = read_page(content)
        call(tools_chat, f"call_4:js:{number}", name, title, target, content,
             presentation(kind, title, target, duration_ms=took, parent_call_id="call_4",
                          script_method=method, **details), ok=ok)
    call(tools_chat, "call_4", "exec", "Run code", SCRIPT.splitlines()[0],
         json.dumps({"version": 1, "code": SCRIPT, "model": {"text": SCRIPT_OUTPUT}, "calls": []}),
         presentation("command", "Run code", SCRIPT.splitlines()[0], duration_ms=600,
                      arguments={"code": SCRIPT}))
    for number, title, path, before, after, took in [
        (5, "Edited", "research/pipeline.py", PIPELINE, GUARDED, 300),
        (6, "Wrote", "tests/test_pipeline.py", "", TESTS, 200),
        (7, "Edited", "research/NOTES.md", NOTES_BEFORE, NOTES, 200),
    ]:
        call(tools_chat, f"call_{number}", "file_write" if number == 6 else "file_patch", title,
             path, "", presentation("write" if number == 6 else "edit", title, path,
             duration_ms=took, project_details={"type": "file_edits", "omitted_files": 0,
                 "files": [{"path": path, "before": before, "after": after}]}))
    text, outcome = command(".. [100%]\n2 passed in 1.60s")
    call(tools_chat, "call_8", "command_run", "Run", "pytest tests/test_pipeline.py", text,
         presentation("command", "Run", "pytest tests/test_pipeline.py", duration_ms=1600,
                      project_details={"type": "command", **outcome}))
    call(tools_chat, "call_9", "subagent_start", "Start agent", "Sol", "",
         presentation("delegate", "Start agent", "Sol", duration_ms=6000, arguments={
             "agent_id": "Sol", "task": "Verify the proposed change", "background": False}))
    text, outcome = command(
        "============================= test session starts ==============================\n"
        "platform linux -- Python 3.12.4, pytest-8.3.2, pluggy-1.5.0\n"
        "rootdir: ~/projects/research-lab\ncollected 14 items\n\n"
        "tests/test_pipeline.py ..                                                [ 14%]\n"
        "tests/test_windows.py ....                                                [ 43%]\n"
        "tests/test_provenance.py ......                                          [ 86%]\n"
        "tests/test_report.py ..                                                  [100%]\n\n"
        "============================== 14 passed in 5.62s ==============================\n")
    call(tools_chat, "call_10", "command_run", "Shell", "pytest", text,
         presentation("command", "Shell", "pytest", duration_ms=6200,
                      arguments={"background": True}, project_details={"type": "command", **outcome}))
    say(tools_chat, "assistant", ANSWER)
    say(tools_chat, "assistant", "Background work has finished: Atlas has returned its findings; "
        "`pytest` finished with exit code 0.")

    say(script_chat, "user", "Find the callers of summarize and the sample-window rule.")
    say(script_chat, "thinking", "One script can read both files and search the callers at once.")
    say(script_chat, "assistant", "", {"tool_calls": [{"id": "call_9"}]})
    for number, (method, name, title, target, content, ok, took) in enumerate(nested, 1):
        kind = "command" if name == "command_run" else "read"
        call(script_chat, f"call_9:js:{number}", name, title, target,
             content,
             presentation(kind, title, target, duration_ms=took, parent_call_id="call_9",
                          script_method=method), ok=ok)
    call(script_chat, "call_9", "exec", "Run code", SCRIPT.splitlines()[0],
         json.dumps({"version": 1, "code": SCRIPT, "model": {"text": SCRIPT_OUTPUT}, "calls": []}),
         presentation("command", "Run code", SCRIPT.splitlines()[0], duration_ms=600,
                      arguments={"code": SCRIPT}))
    say(script_chat, "assistant", "Two callers use it; `research/config.py` does not exist yet.")
    with sqlite3.connect(database, timeout=30) as db:
        db.executemany(
            "insert into messages (chat_id, role, content, tool_name, tool_title, tool_target, "
            "tool_success, provider_payload_json, tool_presentation_json) "
            "values (?, ?, ?, ?, ?, ?, ?, ?, ?)", rows)


def seed_activity(database, chat):
    import sqlite3

    path = "mock/src/desktop/transcript.css"
    check = "bun run test tests/transcript.test.ts"
    output, outcome = command("One check did not pass.", exit_code=1)
    with sqlite3.connect(database, timeout=30) as db:
        def say(role, text):
            return db.execute("insert into messages (chat_id, role, content) values (?, ?, ?)",
                              (chat, role, text)).lastrowid

        def tool(index, name, kind, title, target, text, duration_ms, ok=True, **extra):
            db.execute(
                "insert into messages (chat_id, role, content, tool_name, tool_title, tool_target, "
                "tool_success, provider_payload_json, tool_presentation_json) "
                "values (?, 'tool', ?, ?, ?, ?, ?, ?, ?)",
                (chat, text, name, title, target, int(ok),
                 json.dumps({"tool_call_id": f"activity_{index}"}),
                 presentation(kind, title, target, duration_ms=duration_ms, **extra)))

        say("user", "Keep the chat calm. Details should be there when I need them.")
        seen = say("assistant", "A stable conversation, tabs that do not steal its space, and focused "
                   "dialogs for the details. Returning from Search should restore exactly where you left off."
                   "\n\nMost of the run time goes to the fetch step, which retries slow hosts one at a time. "
                   "Running those retries alongside the rest cuts a full pass from about nine minutes "
                   "to under four without changing the output.")
        say("user", "Tighten the spacing in the reading column.")
        tool(1, "file_read", "read", "Read", path, read_page(".messages { margin: auto; }"), 4000)
        tool(2, "command_run", "command", "Run", check, output, 28000, ok=False,
             project_details={"type": "command", **outcome})
        tool(3, "file_patch", "edit", "Edited", path, "", 4000)
        say("assistant", "The column now keeps 20px between answers and 24px after your messages.")
    return seen


SCREEN_TIMEOUT = 30
SCROLL_TIMEOUT = 90


class CaptureInterrupted(Exception):
    pass


def interrupt_capture(_signum, _frame):
    raise CaptureInterrupted()


def run(*command, env=None, deadline=None):
    timeout = 30 if deadline is None else min(30, deadline - time.monotonic())
    if timeout <= 0:
        raise subprocess.TimeoutExpired(command, 0)
    return subprocess.run(command, env=env, check=True, capture_output=True,
                          text=True, timeout=timeout).stdout.strip()


def marker_matches(text, marker, exact=False):
    # OCR may insert spaces in small labels, but must find the surface's own words. Inter's
    # capital I is a plain bar, which OCR reads as "|" or "l", and its single-storey a (cv11)
    # often reads as "o", so each of those groups counts as one letter.
    normalize = lambda value: "".join(
        c for c in value.casefold().translate(str.maketrans("|io", "lla")) if c.isalnum())
    if exact:
        return normalize(marker) == normalize(text) or any(
            normalize(marker) == normalize(" ".join(text.split()[prefix:]))
            for prefix in range(1, min(3, len(text.split())))
        )
    return normalize(marker) in normalize(text)


def stop(process):
    try:
        os.killpg(process.pid, signal.SIGTERM)
    except ProcessLookupError:
        return
    try:
        process.wait(timeout=15)
    except subprocess.TimeoutExpired:
        os.killpg(process.pid, signal.SIGKILL)
        process.wait(timeout=5)


def capture(args, state):
    env = {key: value for key, value in os.environ.items()
           if not key.startswith(("KANTO_", "DIOXUS_", "DX_"))
           and not key.lower().endswith("_proxy")}
    for key in ("DISPLAY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS"):
        env.pop(key, None)
    for key, directory in (("HOME", "home"), ("XDG_CONFIG_HOME", "config"),
                           ("XDG_DATA_HOME", "data"), ("XDG_CACHE_HOME", "cache"),
                           ("XDG_STATE_HOME", "state"), ("XDG_RUNTIME_DIR", "run")):
        path = state / directory
        path.mkdir(mode=0o700)
        env[key] = str(path)
    # The app draws with the Inter and JetBrains Mono faces built into it. A private config keeps
    # the builder's font cache out of the capture; fallbacks come from the system fonts.
    system = env.get("FONTCONFIG_FILE", "/etc/fonts/fonts.conf")
    (state / "fonts.conf").write_text(
        f'<?xml version="1.0"?><fontconfig><include ignore_missing="yes">{system}</include>'
        f'<cachedir>{state / "cache/fontconfig"}</cachedir>'
        '</fontconfig>')
    env["FONTCONFIG_FILE"] = str(state / "fonts.conf")
    # Avoid a pool of OCR threads for each image on the shared builder.
    env["OMP_THREAD_LIMIT"] = "1"
    config = state / "config/kanto"
    config.mkdir(mode=0o700)
    preferences = {"theme": args.theme}
    if args.activity_only:
        preferences["tool_calls"] = "minimal"
        preferences["thinking"] = "compressed"
    (config / "desktop-settings.json").write_text(json.dumps(preferences))
    with socket.socket() as ipv4, socket.socket(socket.AF_INET6) as ipv6:
        ipv4.bind(("127.0.0.1", 0))
        port = ipv4.getsockname()[1]
        ipv6.bind(("::1", port))
    origin = f"http://localhost:{port}"
    env.update({"KANTO_DATA_DIR": str(state / "data"),
                "KANTO_DAEMON_PORT": str(port),
                "KANTO_DAEMON_EXE": str(args.daemon),
                "LIBGL_ALWAYS_SOFTWARE": "1", "GDK_BACKEND": "x11",
                "GTK_USE_PORTAL": "0", "GIO_USE_VFS": "local",
                "VK_DRIVER_FILES": str(args.vulkan_icd),
                "VK_ICD_FILENAMES": str(args.vulkan_icd)})
    # A private bus without service activation cannot start the user's keyring/portals.
    bus = state / "bus.conf"
    bus.write_text(
        f'<busconfig><type>session</type><listen>unix:tmpdir={state}/run</listen>'
        '<policy context="default"><allow send_destination="*"/>'
        '<allow receive_sender="*"/><allow own="*"/></policy></busconfig>')
    processes = []
    provider = None
    if args.picker_notices:
        # A directory at the destination makes the real atomic save fail.
        (config / "desktop-favorite-models.json").mkdir()
    try:
        with (state / "daemon.log").open("w") as log:
            daemon = subprocess.Popen([str(args.daemon), "--managed-daemon"],
                                      cwd=state, env=env, stdout=log, stderr=log,
                                      start_new_session=True)
        processes.append(daemon)
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}),
                    urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))

        headers = {"Content-Type": "application/json", "Origin": origin}

        def post(path, data, method="POST"):
            request = urllib.request.Request(origin + path, json.dumps(data).encode(), headers, method=method)
            with opener.open(request, timeout=10) as response:
                return json.load(response)

        token = state / "data/initialization-token"
        deadline = time.monotonic() + 90
        while time.monotonic() < deadline:
            if daemon.poll() is not None:
                raise RuntimeError("Daemon exited during startup")
            if token.is_file():
                try:
                    post("/api/provider/setup/status", {})
                    break
                except (urllib.error.URLError, TimeoutError):
                    pass
            time.sleep(.2)
        else:
            raise RuntimeError("Daemon did not become ready")
        post("/api/provider/setup/complete", {"request": {
            "initialization_token": token.read_text().strip(),
            "username": "capture", "password": secrets.token_urlsafe(24)}})
        binding = post("/api/auth/status", {})["binding"]
        headers.update({"x-kanto-runtime": binding["runtime_id"],
                        "x-kanto-principal": binding["principal_id"],
                        "x-kanto-session": binding["session_id"]})
        project = state / "Screenshot project"
        project.mkdir(mode=0o700)
        (project / "README.md").write_text("# Screenshot project\n\nDisposable GPUI capture workspace.\n")
        if args.transcript:
            tools_chat = post("/api/app/chat/create", {"title": "Sample-size guard review"})
            script_chat = post("/api/app/chat/create", {"title": "Script review"})
            seed_transcript(state / "data/kanto.sqlite3", tools_chat, script_chat)
        if args.new_divider:
            import sqlite3
            divider_title = "Tighten the window guard and rerun the checks"
            divider_chat = post("/api/app/chat/create", {"title": divider_title})
            with sqlite3.connect(state / "data/kanto.sqlite3", timeout=30) as db:
                seen = db.execute(
                    "insert into messages (chat_id, role, content) values (?, 'user', ?)",
                    (divider_chat, divider_title),
                ).lastrowid
                db.execute(
                    "insert into messages (chat_id, role, content) values (?, 'assistant', ?)",
                    (divider_chat, ANSWER),
                )
                last = db.execute(
                    "insert into messages (chat_id, role, content) values (?, 'assistant', ?)",
                    (divider_chat, "Background work has finished: Atlas has returned its findings; "
                     "`pytest` finished with exit code 0."),
                ).lastrowid
            post(f"/api/chats/{divider_chat}/seen", {"through": seen}, method="PUT")
        chat = post("/api/app/chat/create", {
            "title": "Review the research pipeline" if args.questions else "Screenshot chat"})
        post("/api/projects/open", {"target": {"Create": {
            "title": "Screenshot project", "path": str(project)}}, "chat_id": chat})
        if args.surface_selection:
            (project / "pipeline.py").write_text(
                "def summarize(observations):\n"
                "    window = observations[-30:]\n"
                "    return sum(window)\n"
            )
        if args.quote_selection or args.surface_selection:
            import sqlite3
            with sqlite3.connect(state / "data/kanto.sqlite3", timeout=30) as db:
                db.executemany("insert into messages (chat_id, role, content) values (?, ?, ?)", [
                    (chat, "user", "Review the research pipeline."),
                    (chat, "assistant", "I found one edge case worth tightening: incomplete windows.\n\nThe checks are complete."),
                ])
        if args.composer_mentions:
            import sqlite3
            for path in ("research/pipeline.py", "src/research/pipeline.py",
                         "tests/test_pipeline.py", "data/samples/river.csv"):
                file = project / path
                file.parent.mkdir(parents=True, exist_ok=True)
                file.touch()
            config_view = post("/api/app/configuration/load", {})
            main_agent = next(agent for agent in config_view["agents"] if agent["is_main_agent"])
            config_view["agents"].append(dict(main_agent, id="vega", name="Vega",
                                              is_main_agent=False, is_subagent=True))
            post("/api/app/configuration/save", {"configuration": config_view})
            with sqlite3.connect(state / "data/kanto.sqlite3", timeout=30) as db:
                db.executemany("insert into messages (chat_id, role, content) values (?, ?, ?)", [
                    (chat, "user", "Review the research pipeline. Have another agent check the data assumptions "
                     "and one verify the tests. Keep the changes small."),
                    (chat, "assistant", "The checks are complete."),
                ])
        if args.composer_recall:
            import sqlite3
            with sqlite3.connect(state / "data/kanto.sqlite3", timeout=30) as db:
                db.executemany("insert into messages (chat_id, role, content) values (?, ?, ?)", [
                    (chat, "user", "Check the first draft."),
                    (chat, "user", "Review the research pipeline. Have another agent check the data assumptions "
                     "and one verify the tests. Keep the changes small."),
                    (chat, "assistant", "The checks are complete."),
                ])
        if args.composer_paste:
            import sqlite3
            with sqlite3.connect(state / "data/kanto.sqlite3", timeout=30) as db:
                db.executemany("insert into messages (chat_id, role, content) values (?, ?, ?)", [
                    (chat, "user", "Look at [`research/pipeline.py`#L12-20] and ask **`@Vega`** to check it."),
                    (chat, "assistant", "The checks are complete."),
                    (chat, "user", "> **Quote** — Is this still true?\n"
                     "> I found one edge case worth tightening: incomplete windows\n\nExplain this part."),
                    (chat, "assistant", "I'll review it."),
                    (chat, "user", "> **Pasted**\n> ```\n> Tests passed\n> No warnings\n> ```\n\nCheck these results."),
                ])
        if args.activity_only:
            activity_chat = post("/api/app/chat/create", {"title": "Refine the reading experience"})
            seen = seed_activity(state / "data/kanto.sqlite3", activity_chat)
            post(f"/api/chats/{activity_chat}/seen", {"through": seen}, method="PUT")
            live_chat = post("/api/app/chat/create", {"title": "Tighten the window guard"})
        if args.run_notices:
            for title in ("Compare the source material", "Check the docs links", "Draft the release notes"):
                post("/api/app/chat/create", {"title": title})
        worker_rows = args.parity_panels or args.worker_rows or args.subagent_bar
        run_fixture = (args.active_run or args.activity_only or args.run_notices
                       or args.picker_notices or worker_rows or args.composer_dialogs
                       or args.questions or args.surface_selection or args.quote_selection)
        model_label = "Research model"
        if run_fixture or args.settings_failures or args.settings_avatars:
            from tests.native_app_fixture import LoopbackReasoningProvider, MODEL_ID
            from tests.thinking_fixture import sse_data, sse_event

            started_held_workers = False

            def worker_response(body):
                nonlocal started_held_workers
                tools = [tool["function"]["name"] for tool in body.get("tools", [])]
                if len(provider.requests) == 1:
                    # Wait for the first child via the real tool before starting the held workers.
                    tasks = [("check_fast", "Check the first note", False)]
                elif not started_held_workers and any(
                    message.get("tool_call_id") == "check_fast"
                    for message in body["messages"] if message["role"] == "tool"
                ):
                    started_held_workers = True
                    tasks = [("check_running", "Check the second note", True),
                             ("check_stopped", "Check the third note", True)]
                else:
                    return [sse_event({"content": "Review complete."}),
                            sse_event({}, "stop"), sse_data("[DONE]")], started_held_workers
                if "subagent_start" not in tools:
                    raise RuntimeError(f"Subagent tool missing; offered {tools!r}")
                calls = [{"index": i, "id": call_id, "type": "function", "function": {
                    "name": "subagent_start",
                    "arguments": json.dumps({"agent_id": worker["id"], "task": task, "background": background})
                }} for i, (call_id, task, background) in enumerate(tasks)]
                chunks = [sse_event({"tool_calls": [call]}) for call in calls]
                return chunks + [sse_event({}, "tool_calls"), sse_data("[DONE]")], False

            def question_response(body):
                turn = len(provider.requests)
                if turn == 1:
                    questions = [
                        {"question": "Two windows are just under the minimum. What should happen to them?",
                         "options": [{"label": label} for label in
                                     ("Mark them provisional", "Drop them", "Keep them as final")]},
                        {"question": "Where should the rule be noted?",
                         "options": [{"label": "research/NOTES.md"}, {"label": "README.md"}]},
                    ]
                elif turn == 2:
                    questions = [{"question": "Which sample should the regression check use?",
                                  "options": [{"label": "The 2025 holdout"}, {"label": "A fresh 2026 split"}]}]
                elif turn == 3:
                    questions = [{"question": "Which notes should I review?",
                                  "options": [{"label": "Research notes"}, {"label": "Project notes"}]}]
                else:
                    return [sse_event({"content": "Review complete."}),
                            sse_event({}, "stop"), sse_data("[DONE]")], False
                assert any(tool["function"]["name"] == "ask_user" for tool in body.get("tools", []))
                call = {"index": 0, "id": f"question_{turn}", "type": "function",
                        "function": {"name": "ask_user", "arguments": json.dumps({"questions": questions})}}
                return [sse_event({"tool_calls": [call]}), sse_event({}, "tool_calls"), sse_data("[DONE]")], False

            def selection_response(_):
                return [sse_event({"content": "I'll check the selected lines."}),
                        sse_event({}, "stop"), sse_data("[DONE]")], False

            def stop_response(_):
                return [sse_event({"reasoning_content": "I’ll check the assumptions first."}),
                        sse_event({"content": "The checks are complete."}),
                        sse_event({}, "stop"), sse_data("[DONE]")], True

            response = (worker_response if worker_rows else question_response if args.questions
                        else stop_response if args.active_run
                        else selection_response if args.surface_selection or args.quote_selection else None)
            provider = LoopbackReasoningProvider(
                response=response, name=model_label, model_id=MODEL_ID, hold=run_fixture and response is None).start()
            retry_account = post("/api/provider/accounts/connect", {"request": {
                "operation_id": "capture-provider", "expected_revision": None, "id": "",
                "provider_id": "custom", "label": "Personal" if args.settings_failures else "Owned fixture",
                "credential": provider.credential()}})
        if args.settings_failures:
            env["KANTO_CAPTURE_SETTINGS_FAILURES"] = "1"
            if "models" in (args.settings or ()):
                post("/api/provider/pools/save", {"request": {
                    "pool_id": None, "expected_revision": 0,
                    "draft": {"slug": "personal-pool", "label": "Personal pool", "description": "",
                              "paused": False, "members": [], "aliases": [], "strategy": "quota_aware",
                              "max_alternates": 2, "queue_deadline_seconds": 60,
                              "limits": {"concurrent_operations": 1, "physical_attempts": None,
                                         "reserved_tokens": None}}}})
        if run_fixture:
            configuration = post("/api/app/configuration/load", {})
            agents = post("/api/app/agents", {})
            agent = next(agent for agent in agents if agent["is_main_agent"])
            if args.questions:
                configuration["preferences"]["codemode"] = "off"
            if worker_rows:
                worker = dict(agent, id="note-reviewer", name="Reviewer", is_main_agent=False,
                              is_subagent=True, provider="custom", model=MODEL_ID,
                              default_thinking_variant="Default", model_selection=None, tail=None,
                              tools=None)
                configuration["agents"].append(worker)
                configuration["preferences"].update(codemode="off", subagents_enabled=True)
            configuration["default_runtime"] = {
                "agent_id": agent["id"], "provider_id": "custom", "model_id": MODEL_ID,
                "thinking_variant": "Default"}
            post("/api/app/configuration/save", {"configuration": configuration})
            def start_run(chat_id, prompt):
                post("/api/v2/agent/run/start", {"request": {
                    "chat_id": chat_id, "prompt": prompt, "access_scope": "read_only",
                    "agent_id": agent["id"], "preferred_provider_id": "custom",
                    "preferred_model_id": MODEL_ID}})
            if args.active_run or args.questions:
                start_run(chat, "Review the research pipeline" if args.questions else "Wait for Stop")
        if args.settings_avatars:
            # The private desktop registry has one paired, offline peer alongside the local machine.
            env["KANTO_CLIENT_DIR"] = str(state / "data")
            profiles = state / "data/client-profiles.json"
            profiles.write_text(json.dumps([{
                "profile": {"id": "research", "label": "Research VPS", "endpoint_id": "",
                            "endpoint_fingerprint": "", "device_id": "", "user_id": "", "role": "owner"},
                "endpoint_ticket": "",
            }]))
            profiles.chmod(0o600)
            configuration = post("/api/app/configuration/load", {})
            configuration["machine_name"] = "desync"
            agent = next(agent for agent in configuration["agents"] if agent["name"] == "Sisyphus")
            agent_id = agent["id"]
            agent["is_subagent"] = True
            post("/api/app/configuration/save", {"configuration": configuration})
            post("/api/bots/create", {"draft": {"name": "Kanto", "agent_id": agent_id,
                                              "avatar_seed": "kanto",
                                              "instructions": "Be clear, helpful, and precise."}})
        if args.desk2_failures and "bots" in args.settings:
            post("/api/bots/create", {"draft": {"name": "Reviewer", "agent_id": "default"}})
        if args.desk2_failures:
            env["KANTO_CAPTURE_SETTINGS_FAILURES"] = "1"
        if args.desk2_failures and "network" in args.settings:
            network_rejection = state / "network-rejection"
            env["KANTO_CAPTURE_NETWORK_REJECTION"] = str(network_rejection)
            network = post("/api/settings/network/load", {})
            network["configuration"]["proxies"].append({
                "id": "office", "label": "Office proxy", "url": "http://127.0.0.1:3128",
                "username": None, "password": None, "bypass_hosts": [],
            })
            post("/api/settings/network/save", {"request": {
                "expected_revision": network["revision"], "configuration": network["configuration"],
            }})
        if args.sidebar_only:
            # One bot and a chat outside any project, so the Bots view and Recent chats show rows.
            post("/api/bots/create", {"draft": {"name": "Reviewer", "agent_id": "default"}})
            post("/api/app/chat/create", {"title": "Loose chat"})
        with (state / "xvfb.log").open("w") as log:
            # The Nix xvfb-run wrapper supplies Xvfb even when it is not on PATH.
            # Parallel builder sandboxes can have separate lock files but share
            # X11 abstract sockets. Avoid their common :99 display.
            xvfb = subprocess.Popen(["xvfb-run", f"--server-num={secrets.randbelow(40000) + 10000}",
                      f"--server-args=-screen 0 1440x{1240 if args.preference_failures else 900}x24 -nolisten tcp -noreset",
                      "sh", "-c", 'printf "%s\\n" "$DISPLAY"; exec sleep infinity'],
                      env=env, stdout=subprocess.PIPE, stderr=log, start_new_session=True)
        processes.append(xvfb)
        if not select.select([xvfb.stdout], [], [], 15)[0]:
            raise RuntimeError("Xvfb did not initialize")
        display = xvfb.stdout.readline().decode().strip()
        if not display.startswith(":") or not display[1:].isdecimal():
            raise RuntimeError("Xvfb did not return a display number")
        env["DISPLAY"] = display
        def start_app():
            with (state / "app.log").open("w") as log:
                app = subprocess.Popen(["dbus-run-session", f"--config-file={bus}",
                                        "--", str(args.app)], cwd=state, env=env,
                                        stdout=log, stderr=log, start_new_session=True)
            processes.append(app)
            deadline = time.monotonic() + 60
            while time.monotonic() < deadline:
                if app.poll() is not None:
                    raise RuntimeError("GPUI app exited during startup")
                windows = subprocess.run(["xdotool", "search", "--onlyvisible", "--name", "^Kanto$"],
                                         env=env, capture_output=True, text=True, timeout=5)
                if windows.returncode == 0:
                    for candidate in windows.stdout.splitlines():
                        # A closing window from the previous app may have no pid yet/anymore.
                        try:
                            pid = run("xdotool", "getwindowpid", candidate, env=env)
                            owned = os.getpgid(int(pid)) == app.pid
                        except (ProcessLookupError, ValueError,
                                subprocess.CalledProcessError):
                            owned = False
                        if owned:
                            window = candidate
                            break
                    else:
                        time.sleep(.2)
                        continue
                    break
                time.sleep(.2)
            else:
                raise RuntimeError("No visible Kanto window")
            run("xdotool", "windowsize", "--sync", window, "1440", "900", env=env)
            run("xdotool", "windowmove", window, "0", "0", env=env)
            run("xdotool", "windowfocus", "--sync", window, env=env)
            time.sleep(4)
            return app, window

        # A bad read in disposable storage exercises the real startup path, not a UI override.
        startup_obstacle = state / "data/native-session.json"
        if args.startup_only:
            startup_obstacle.mkdir()
        app, window = start_app()

        def key(text):
            run("xdotool", "windowfocus", "--sync", window, env=env)
            run("xdotool", "key", "--clearmodifiers", text, env=env)
            time.sleep(.3)

        def type_text(value):
            run("xdotool", "type", "--clearmodifiers", value, env=env)

        def runtime_pickers():
            key("ctrl+shift+l")
            key("ctrl+shift+m")
            if args.picker_notices:
                wait_marker(model_label, MAIN)
            shot("04-model-picker.png", "Search models")
            categories = run(str(args.tesseract), str(state / "marker.png"), "stdout",
                             "-l", "eng", "--psm", "11", env=env)
            if args.picker_notices:
                click_marker("Search models")
                key("ctrl+d")
                wait_marker("Try again", MAIN)
            key("Escape")
            key("ctrl+shift+a")
            shot("04-agent-picker.png", "Search Agent")
            key("Escape")
            if marker_matches(categories, "Effort"):
                key("ctrl+shift+t")
                shot("04-effort-picker.png", "Search Effort")
                key("Escape")

        def click(x, y):
            run("xdotool", "windowfocus", "--sync", window, env=env)
            run("xdotool", "mousemove", "--window", window, str(x), str(y),
                "click", "1", env=env)
            time.sleep(.3)

        def toggle_side_panel():
            # The chat's top-right panel button is available regardless of keyboard focus.
            click(1408, 63)

        def choose_surface(name):
            wait_marker("Open a surface", SIDE_BODY)
            left, top, right, bottom = locate(name, SIDE_BODY, scroll=False)
            click((left + right) // 2, (top + bottom) // 2)
            wait_marker(name, SIDE_HEADER)

        daemon_stopped = False

        def wait_marker(marker, region, scroll=False, navigation=False, psm=11, exact=False,
                        deadline=None):
            # Three downward wheel clicks move only 180px. OCR between batches can take
            # several seconds, so finding a later card needs the same budget as scrolling up.
            if deadline is None:
                deadline = time.monotonic() + (SCROLL_TIMEOUT if scroll else SCREEN_TIMEOUT)

            def inspect(*command):
                return run(*command, env=env, deadline=deadline)

            screenshot = state / "current.png"
            cropped = state / "marker.png"
            text = ""
            try:
                while time.monotonic() < deadline:
                    if app.poll() is not None or (daemon.poll() is not None and not daemon_stopped):
                        raise RuntimeError("App or daemon exited during capture")
                    log = (state / "app.log").read_text(errors="replace")
                    if "panicked at" in log or "Panic while rendering" in log:
                        raise RuntimeError("GPUI panicked")
                    inspect("xdotool", "mousemove", "1438", "898")
                    inspect("import", "-window", window, str(screenshot))
                    # Dark text on a light ground reads best: grey, inverted, then enlarged.
                    polarity = [] if args.theme == "light" else ["-negate"]
                    inspect("convert", str(screenshot), "-crop", region, "+repage",
                        "-colorspace", "Gray", *polarity, "-resize", "300%", str(cropped))
                    text = inspect(str(args.tesseract), str(cropped), "stdout", "-l", "eng",
                               "--psm", str(psm))
                    markers = (marker,) if isinstance(marker, str) else marker
                    if all(any(marker_matches(line, label, exact=True) for line in text.splitlines())
                           if exact else marker_matches(text, label) for label in markers):
                        return screenshot
                    if scroll:
                        inspect("xdotool", "mousemove", "--window", window, "120" if navigation else "870", "400",
                            "click", "--repeat", "10" if scroll == "up" else "3",
                            "4" if scroll == "up" else "5")
                    time.sleep(min(.25, max(0, deadline - time.monotonic())))
            except subprocess.TimeoutExpired:
                pass
            # Keep the last frame, so a missed marker can be looked at.
            if screenshot.exists():
                shutil.copyfile(screenshot, args.output / "unmatched.png")
            raise RuntimeError(f"Screen marker {marker!r} not visible in {region}: {text!r}")

        def shot(name, marker, region=MAIN, psm=11):
            print(f"Capturing {name}", flush=True)
            # One budget includes animation settling and checking the actual saved image.
            ready_by = time.monotonic() + SCREEN_TIMEOUT
            wait_marker(marker, region, psm=psm, deadline=ready_by)
            time.sleep(args.settle_seconds)
            screenshot = wait_marker(marker, region, psm=psm,
                                     deadline=ready_by + args.settle_seconds)
            shutil.copyfile(screenshot, args.output / name)
            print(f"{name}: {marker}", flush=True)

        def locate(marker, region, navigation=False, rail=RAIL, scroll=True, psm=11, exact=False):
            """The left, top, right and bottom of the lowest visible line reading `marker`."""
            deadline = time.monotonic() + (SCROLL_TIMEOUT if scroll else SCREEN_TIMEOUT)
            wait_marker(marker, region, scroll=scroll, navigation=navigation, psm=psm,
                        exact=exact, deadline=deadline)
            # Read word boxes from the very crop whose marker matched: grey, inverted and enlarged
            # 3x from the region's corner. Map them back to window pixels.
            size, x, y = region.split("+")
            x, y = int(x), int(y)
            tsv = run(str(args.tesseract), str(state / "marker.png"), "stdout", "-l", "eng",
                      "--psm", str(psm), "tsv", env=env, deadline=deadline)
            lines = {}
            for word in csv.DictReader(io.StringIO(tsv), delimiter="\t", quoting=csv.QUOTE_NONE):
                if not word.get("text", "").strip():
                    continue
                for key, offset in (("left", x), ("top", y)):
                    word[key] = offset + int(word[key]) // 3
                for key in ("width", "height"):
                    word[key] = int(word[key]) // 3
                if (word["left"] < rail) == navigation:
                    line = tuple(word[key] for key in ("block_num", "par_num", "line_num"))
                    lines.setdefault(line, []).append(word)
            matches = [words for words in lines.values()
                       if marker_matches(" ".join(w["text"] for w in words), marker, exact=exact)]
            if not matches:
                raise RuntimeError(f"Cannot locate visible link: {marker}")
            # Secondary links follow the parent's content; don't click a section heading.
            words = max(matches, key=lambda words: words[0]["top"])
            first, last = words[0], words[-1]
            return (first["left"], first["top"], last["left"] + last["width"],
                    first["top"] + first["height"])

        def click_marker(marker, navigation=False, rail=RAIL):
            if navigation:
                if rail == SETTINGS_RAIL:
                    # Don't match the outgoing sidebar's Chats while Settings is opening.
                    wait_marker("Back to app", f"{SETTINGS_RAIL}x42+0+0")
                region = f"{rail}x{900 - 42}+0+42" if rail == SETTINGS_RAIL else f"{RAIL}x860+0+40"
            else:
                region = SETTINGS_PAGE if rail == SETTINGS_RAIL else MAIN
            left, top, right, bottom = locate(marker, region, navigation, rail,
                                             exact=navigation and rail == SETTINGS_RAIL)
            click((left + right) // 2, (top + bottom) // 2)

        if args.startup_only:
            # Capture the actual starting state, not whichever frame window discovery returned.
            shot("startup-quiet.png", "Starting Kanto", "1440x900+0+0")
            shot("startup-retry.png", "Can't reach Kanto on this computer.", "1440x900+0+0")
            startup_obstacle.rmdir()
            click_marker("Try again")
            shot("startup-recovered.png", "Screenshot chat", "1440x900+0+0")
            # Repeat with a short-lived bad read: startup recovers without a click.
            stop(app)
            saved = startup_obstacle.read_bytes()
            startup_obstacle.unlink()
            startup_obstacle.mkdir()
            app, window = start_app()
            startup_obstacle.rmdir()
            startup_obstacle.write_bytes(saved)
            startup_obstacle.chmod(0o600)
            shot("startup-auto-recovered.png", "Screenshot chat", "1440x900+0+0")
            print("STARTUP CAPTURE PASS: quiet wait, Try again, automatic recovery", flush=True)
            return

        if args.run_notices:
            click(259, 187)  # Chats
            def send_in_chat(title, prompt, fault):
                click_marker(title, navigation=True)
                wait_marker(title, "1112x40+320+0")
                provider.fault = fault
                click_marker("Message")
                type_text(prompt)
                key("Return")

            send_in_chat("Compare the source", "Pull the 2024 figures again and compare.",
                         lambda: (400, "bad_request", None))
            shot("05-failed-turn-row.png", "finish")
            shot("failed-turn-try-again.png", "Try again")
            def set_retry_account(account, enabled):
                return post("/api/provider/accounts/update", {"request": {
                    "operation_id": f"capture-retry-{enabled}", "expected_revision": account["revision"],
                    **{name: account[name] for name in ("id", "provider_id", "label", "method", "region")},
                    "enabled": enabled,
                }})
            retry_account = set_retry_account(retry_account, False)
            # The button is on the same line as the failure; click just its words.
            _, y, right, bottom = locate("Try again", MAIN, False, RAIL)
            click(right - 16, (y + bottom) // 2)
            shot("failed-turn-retry-rejected.png", "Couldn't retry. Try again.")
            set_retry_account(retry_account, True)
            provider.fault = None
            provider.response = selection_response
            _, y, right, bottom = locate("finish", MAIN, False, RAIL)
            click(right - 16, (y + bottom) // 2)
            shot("failed-turn-retry-accepted.png", "I'll check the selected lines.")


            send_in_chat("Check the docs links", "Check the docs links under a rate limit",
                         lambda: (429, "rate_limit_exceeded", 12))
            shot("10-retry-line-1.png", "retrying in")
            provider.fault = lambda: (429, "rate_limit_exceeded", 0)
            shot("13-retries-failed-row.png", "finish")

            send_in_chat("Draft the release notes", "Draft the release notes until the usage limit",
                         lambda: (429, "insufficient_quota", 180))
            shot("14-usage-limit-row.png", "Resume at reset")
            shot("sidebar-tabs-several-states.png", "Usage limit reached")
            click_marker("Resume at reset")
            shot("15-usage-limit-resume-on.png", "Use another account")
            # OCR groups the buttons and notice into one line in the light theme.
            click(1090, 149)
            shot("16-use-another-account-empty.png", "No other account")
            run("xdotool", "key", "Escape", env=env)

            # A separate owned peer will accept the continuation and hold it open.
            alternate = LoopbackReasoningProvider(hold=True).start()
            try:
                post("/api/provider/accounts/connect", {"request": {
                    "operation_id": "capture-alternate", "expected_revision": None, "id": "",
                    "provider_id": "custom", "label": "Personal", "credential": alternate.credential()}})
                click(1090, 149)
                shot("16-use-another-account-menu.png", "Personal")
                click_marker("Personal")
                shot("18-resumed-on-other-account.png", "Resumed on Custom Provider · Personal")
            finally:
                alternate.stop()
            return

        if args.activity_only:
            click(259, 187)  # Chats, not the Projects view's "Recent chats" heading.
            click_marker("Refine the reading experience", navigation=True)
            shot("activity-folded.png", "Worked for")
            click_marker("Worked for")
            shot("activity-open.png", "Edited mock/src/desktop/transcript.css")
            start_run(live_chat, "Tighten the window guard and rerun the checks")
            click_marker("Tighten the window guard", navigation=True)
            shot("activity-live.png", "Thinking")
            shot("sidebar-tabs-working.png", "Thinking")
            return

        if args.new_divider:
            click(259, 187)  # Keep the status column and its time visible.
            shot("sidebar-chat-unread.png", "Tighten the window guard", "320x680+0+210")
            click_marker("Tighten the window guard", navigation=True)
            shot("new-divider.png", "New")
            summary = next(chat for chat in post("/api/app/chats", {}) if chat["id"] == divider_chat)
            assert summary["seen_through"] == last

            click_marker("Screenshot chat", navigation=True)
            shot("sidebar-tabs-seen.png", "Screenshot chat", "1112x40+320+0")
            with sqlite3.connect(state / "data/kanto.sqlite3", timeout=30) as db:
                for reply in ["The new results are ready.", *([ANSWER] * 21)]:
                    last = db.execute(
                        "insert into messages (chat_id, role, content) values (?, 'assistant', ?)",
                        (divider_chat, reply),
                    ).lastrowid
            click_marker("Tighten the window guard", navigation=True)
            # Read only the top of the transcript; keep the full frame for comparison.
            transcript_top = "800x95+480+65"
            wait_marker("The new results are ready.", transcript_top)
            shot("new-divider-reopened.png", "New", transcript_top)
            summary = next(chat for chat in post("/api/app/chats", {}) if chat["id"] == divider_chat)
            assert summary["seen_through"] == last
            print("NEW DIVIDER CAPTURE PASS: divider visible and chat marked seen on open and return",
                  flush=True)
            return

        if args.transcript:
            def views(tools, thinking, codemode):
                (config / "desktop-settings.json").write_text(json.dumps({
                    "theme": args.theme, "tool_calls": tools, "thinking": thinking,
                    "codemode_calls": codemode}))
            def transcript_start():
                # Wait for the opening request, not a guessed number of rows or wheel events.
                wait_marker(USER, MAIN, scroll="up")
                # Once the complete request is visible, clamp the small remaining offset to zero.
                run("xdotool", "mousemove", "--window", window, "870", "400",
                    "click", "--repeat", "10", "4", env=env)

            # Each view from a fresh start, then the shortcuts on the open chat.
            click_marker("Chats", navigation=True)
            click_marker("Sample-size guard review", navigation=True)
            click_marker("Worked for")
            shot("t-tools-minimal.png", "Spawned agent")
            key("ctrl+t")
            transcript_start()
            shot("t-thinking-compressed.png", "Thought")
            key("ctrl+t")
            key("ctrl+o")
            click_marker("Worked for")
            shot("t-tools-compressed.png", "Thought")
            key("ctrl+o")
            run("xdotool", "mousemove", "--window", window, "870", "400",
                "click", "--repeat", "80", "5", env=env)
            shot("t-tools-full.png", "Background work has finished")
            # The turn's start: the agent's tag, the search's links and the file panel.
            transcript_start()
            shot("t-tools-full-top.png", "Raw output")
            shot("transcript-latest.png", "Latest")
            wait_marker("Edited research/pipeline.py", MAIN, scroll="down")
            run("xdotool", "mousemove", "--window", window, "870", "400",
                "click", "--repeat", "8", "5", env=env)
            shot("t-tools-edit.png", "Copy exact source")
            stop(app)
            views("minimal", "full", "script")
            app, window = start_app()
            click_marker("Chats", navigation=True)
            click_marker("Script review", navigation=True)
            click_marker("Worked for")
            shot("t-codemode-script.png", "Ran a script")
            click_marker("Ran a script")
            shot("t-codemode-script-open.png", "OUTPUT")
            key("ctrl+comma")
            click_marker("Chat", navigation=True, rail=SETTINGS_RAIL)
            shot("settings-chat.png", "Codemode calls", SETTINGS_PAGE)
            return
        if not args.settings:
            if args.questions:
                click_marker("Review the research pipeline", navigation=True)
                shot("question-1.png", ("Mark them provisional", "Waiting for your answer"))
                shot("agent-face-question.png", "asks", "756x230+496+600")
                key("1")
                shot("question-2.png", "Where should the rule be noted?")
                key("3")
                shot("question-other.png", "Your answer")
                run("xdotool", "type", "--clearmodifiers", "docs/results.md", env=env)
                key("Return")
                shot("question-answered.png", ("Answered", "Which sample should the regression check use?"))
                click_marker("Dismiss")
                shot("question-dismissed.png", ("Dismissed", "Which notes should I review?", "Research notes"))
                # Stop is in the existing bottom-right composer toolbar.
                click(1230, 814)
                shot("question-stopped.png", "Not answered, the run stopped")
                return
            # Open the seeded chat; no message/model execution is needed.
            click_marker("Screenshot chat", navigation=True)
            # The empty chat has no heading; the composer's placeholder shows it is drawn.
            if args.active_run:
                wait_marker("Thinking", MAIN)
                shot("chat-active.png", "Wait for Stop", USER_PROMPT, psm=7)
                key("ctrl+shift+p")
                shot("02-palette.png", "Stop generating", "560x480+440+210")
                assert post("/api/agent/run/active", {"chat_id": chat}) is not None
                key("Escape")
                assert post("/api/agent/run/active", {"chat_id": chat}) is not None
                key("ctrl+shift+p")
                run("xdotool", "type", "--clearmodifiers", "Stop", env=env)
                shot("02-palette-filtered.png", "Stop generating")
                key("Return")
                time.sleep(args.settle_seconds)
                assert post("/api/agent/run/active", {"chat_id": chat}) is None
                print("Stop palette: dismissal kept the run active; command cancelled it", flush=True)
                # A user-started goal save fails at the existing action notice,
                # while background reads remain quiet. Only owned state is stopped.
                stop(daemon)
                daemon_stopped = True
                click_marker("Message...")
                run("xdotool", "type", "--clearmodifiers", "/goal Keep this", env=env)
                key("Return")
                shot("chat-goal-failure.png", "Couldn't save the goal. Try again.")
                key("ctrl+a")
                key("BackSpace")
                shot("chat-notice-cleared.png", "Wait for Stop", USER_PROMPT, psm=7)
                return
            if args.quote_selection:
                quote = "I found one edge case worth tightening: incomplete windows"
                click_marker("Message...")
                key("ctrl+shift+e")
                # Save the first frame: the notice can close while the standard shot settles.
                shutil.copyfile(wait_marker("Select some text first", "760x84+498+664"),
                                args.output / "27-quote-no-selection.png")
                def select_answer():
                    left, top, right, bottom = locate(quote, MAIN)
                    y = (top + bottom) // 2
                    run("xdotool", "mousemove", "--window", window, str(left), str(y),
                        "mousedown", "1", "sleep", ".2", "mousemove", "--window", window,
                        str(right), str(y), "sleep", ".2", "mouseup", "1", env=env)
                select_answer()
                shot("27-quote-button.png", ("Quote", "Ctrl+Shift+E"), "770x360+490+45")
                click_marker("Quote")
                peek = "760x160+497+580"
                note = "175x21+512+709"
                shot("28-quote-chip-empty-note.png", ("Remove", "Add a note"), peek)
                run("xdotool", "type", "--clearmodifiers", "Is this still true?", env=env)
                shot("28-quote-chip-note.png", "Is this still true", note, psm=7)
                key("Return")
                run("xdotool", "type", "--clearmodifiers", "Explain this part.", env=env)
                key("Return")
                shot("29-sent-with-chips.png", ("Quote", "Is this still true", "Explain this part"))
                select_answer()
                key("ctrl+shift+e")
                wait_marker("Remove", peek)
                run("xdotool", "type", "--clearmodifiers", "Check this again.", env=env)
                shot("28-quote-shortcut.png", "Check this again", note, psm=7)
                key("Escape")
                key("ctrl+comma")
                click_marker("Shortcuts", navigation=True, rail=SETTINGS_RAIL)
                wait_marker("Add to chat", SETTINGS_PAGE, scroll=True)
                shot("settings-add-to-chat.png", "Add to chat", SETTINGS_PAGE)
                return
            if args.surface_selection:
                def click_side(marker):
                    left, top, right, bottom = locate(marker, SIDE_BODY)
                    click((left + right) // 2, (top + bottom) // 2)

                chat_region = "505x850+320+41"
                composer_region = "505x185+320+705"
                key("ctrl+space")
                key("p")
                wait_marker("Open a surface", SIDE_BODY)
                terminal_error = None
                if not args.skip_terminal:
                    click(1128, 491)
                    wait_marker("Terminal", SIDE_HEADER)
                    try:
                        # Drive the supervised shell, not a prefilled terminal view.
                        user_bus = Path(f"/run/user/{os.getuid()}/bus")
                        if not user_bus.is_socket():
                            raise RuntimeError(f"Terminal cannot access the systemd user bus at {user_bus}")
                        time.sleep(4)
                        click(1100, 300)
                        subprocess.run(["xclip", "-selection", "clipboard", "-i"],
                                       input="printf '%s\\n' 'Sample output' 'Window ready' 'Checks passed'",
                                       text=True, env=env, check=True, timeout=30,
                                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                        key("ctrl+shift+v")
                        key("Return")
                        # The last match is printed output rather than the command echo.
                        x, top, _, _ = locate("Sample output", SIDE_BODY)
                        _, end_top, right, end_bottom = locate("Checks passed", SIDE_BODY)
                        run("xdotool", "mousemove", "--window", window, str(x), str(top + 5),
                            "mousedown", "1", "sleep", ".2", "mousemove", "--window", window,
                            str(right + 3), str((end_top + end_bottom) // 2),
                            "sleep", ".2", "mouseup", "1", env=env)
                        shot("30-terminal-add-to-chat.png", "Add to chat", SIDE_BODY)
                        click_side("Add to chat")
                        shot("31-terminal-chip-in-composer.png", ("Terminal", "3 lines"), composer_region)
                    except (RuntimeError, OSError) as error:
                        terminal_error = error
                        run("import", "-window", window, str(args.output / "terminal-before-editor.png"), env=env)
                        print(f"Terminal selection capture: {error}", flush=True)
                    click(SIDE_LEFT + 173, 64)
                    wait_marker("Open a surface", SIDE_BODY)
                click(1128, 527)
                wait_marker("Editor", SIDE_HEADER)
                click_side("pipeline.py")
                left, top, _, bottom = locate("def summarize", SIDE_BODY)
                click(left + 8, (top + bottom) // 2)
                key("Home")
                key("shift+Down")
                key("shift+Down")
                shot("32-editor-add-to-chat.png", "Add to chat", SIDE_BODY)
                if args.theme == "dark":
                    click_side("Add to chat")
                else:
                    key("ctrl+shift+e")
                shot("33-editor-chip-in-composer.png", ("pipeline.py", "L1–2"), composer_region)
                run("xdotool", "type", "--clearmodifiers", "Why is this check here?", env=env)
                key("Return")
                sent_markers = ("pipeline.py", "L1–2", "Why is this check here")
                if terminal_error is None and not args.skip_terminal:
                    shot("34-sent-editor-terminal-chips.png", sent_markers + ("Terminal",), chat_region)
                else:
                    shot("34-sent-editor-only.png", sent_markers, chat_region)
                # A browser page we own: select the document text using its keyboard.
                from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
                from threading import Thread
                class QuotePage(BaseHTTPRequestHandler):
                    def do_GET(self):
                        body = b"<!doctype html><title>Browser selection fixture</title><p>Browser selection fixture</p>"
                        self.send_response(200)
                        self.send_header("Content-Type", "text/html; charset=utf-8")
                        self.send_header("Content-Length", str(len(body)))
                        self.end_headers()
                        self.wfile.write(body)

                with ThreadingHTTPServer(("127.0.0.1", 0), QuotePage) as page:
                    Thread(target=page.serve_forever, daemon=True).start()
                    try:
                        click(SIDE_LEFT + 173, 64)
                        wait_marker("Open a surface", SIDE_BODY)
                        click(1128, 455)
                        wait_marker("Search or enter address", SIDE_HEADER)
                        type_text(f"http://127.0.0.1:{page.server_port}/")
                        key("Return")
                        left, top, right, bottom = locate("Browser selection fixture", SIDE_BODY)
                        click((left + right) // 2, (top + bottom) // 2)
                        key("ctrl+a")
                        shot("browser-add-to-chat.png", "Add to chat", SIDE_BODY)
                        click_side("Add to chat")
                        shot("browser-quote-in-composer.png", "Browser selection fixture", composer_region)
                    finally:
                        page.shutdown()
                if terminal_error is not None:
                    raise terminal_error
                return
            if args.composer_mentions:
                wait_marker("The checks are complete", MAIN)
                click_marker("Message...")
                def type_text(text):
                    run("xdotool", "type", "--clearmodifiers", "--delay", "70", text, env=env)
                type_text("Look at @pipe")
                shot("19-mention-menu.png", "test_pipeline.py")
                type_text("#12-20")
                shot("20-mention-lines.png", "L12")
                key("Down")
                key("Up")
                key("Return")
                wait_marker("pipeline.py", "740x38+505+747")
                type_text("and ask @ve")
                shot("21-mention-agent.png", ("Vega", "river.csv"))
                key("Tab")
                type_text("to check it.")
                shot("22-chips-in-draft.png", ("Vega", "to check it"))
                key("ctrl+a")
                type_text("@ve")
                wait_marker("Subagent", MAIN)
                click_marker("Vega")
                wait_marker("Vega", "740x38+505+747")
                key("BackSpace")
                # The caret overlaps the placeholder in OCR. Check the empty field visually.
                shot("mentions-backspace-after.png", "Workspace write")
                run("xdotool", "windowsize", "--sync", window, "1440", "600", env=env)
                type_text("Look at @pipe")
                shot("19-mention-menu-short.png", ("pipeline.py", "test_pipeline.py"), "1112x552+320+40")
                key("ctrl+a")
                key("BackSpace")
                run("xdotool", "windowsize", "--sync", window, "1440", "900", env=env)
                key("ctrl+comma")
                click_marker("Shortcuts", navigation=True, rail=SETTINGS_RAIL)
                wait_marker(("After a chip", "Backspace"), SETTINGS_PAGE, scroll=True)
                shot("mentions-shortcuts.png", ("Mention a file or agent", "Backspace"), SETTINGS_PAGE)
                return
            if args.composer_paste:
                field = "740x176+508+611"

                def click_in(label, region):
                    left, top, right, bottom = locate(label, region)
                    click((left + right) // 2, (top + bottom) // 2)

                # Isolate the pill from the rest of the draft's OCR line.
                pill = "300x38+937+749"
                shot("29-sent-with-chips.png", ("Is this still true", "Explain this part", "Pasted", "2 lines"))
                click_marker("Message...")
                key("Up")
                key("Up")
                shot("26-recall-up.png", ("Explain this part", "edge case"), field)
                key("Up")
                shot("26-recall-mentions.png", ("pipeline.py", "Vega"), field)
                key("End")
                contents = "\n".join(
                    f"tests/test_pipeline.py::test_window_{i} PASSED [ {i * 100 // 42:2}%]"
                    for i in range(42)
                )
                def paste():
                    subprocess.run(["xclip", "-selection", "clipboard", "-i"], input=contents,
                                   text=True, env=env, check=True, timeout=30,
                                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                    key("ctrl+v")
                paste()
                shot("23-paste-chip.png", "42 lines", field)
                click_in("42 lines", pill)
                shot("24-paste-peek.png", ("Expand", "Remove", "PASSED"))
                click_in("Expand", "63x68+1118+499")
                shot("24-paste-expanded.png", ("test_window", "PASSED"), field)
                key("ctrl+a")
                key("BackSpace")
                key("Up")
                key("Up")
                key("Up")
                key("End")
                paste()
                click_in("42 lines", pill)
                click_in("Remove", "65x68+1181+499")
                shot("25-remove-chip.png", ("pipeline.py", "Vega"), field)
                paste()
                click_in("42 lines", pill)
                run("xdotool", "windowsize", "--sync", window, "1440", "600", env=env)
                shot("24-paste-peek-short.png", ("Expand", "Remove", "PASSED"), "1112x552+320+40")
                return
            if not args.composer_recall:
                shot("01-chat.png", "Message...")
            if args.pickers_only or args.picker_notices:
                runtime_pickers()
                if args.picker_notices:
                    # The isolated empty chat is centered at 1440×900 in both themes.
                    click(560, 512)
                    shot("06-project-menu.png", "Let the agent pick")
                if args.picker_notices and args.theme == "dark":
                    stop(daemon)
                    daemon_stopped = True
                    click_marker("Let the agent pick")
                    shot("06-project-choice-failure.png", "current project is unchanged")
                return
            if args.composer_recall:
                wait_marker("The checks are complete", MAIN)
                field = "720x47+512+744"
                click(549, 768)
                key("Up")
                shot("composer-recall-up.png", "Have another agent check the data assumptions", field, psm=6)
                return
            if args.composer_dialogs:
                click(522, 474)
                click_marker("Saved files")
                shot("composer-saved.png", ("Saved", "Project files"), "470x110+470+390", psm=6)
                key("Escape")
                form = "680x760+380+70"

                def open_advanced():
                    click(1193, 474)
                    click_marker("Advanced model settings")
                    wait_marker(("Advanced model settings", "Apply to"), form)

                open_advanced()
                shot("composer-advanced.png", ("Advanced model settings", "Apply to"), form)
                if args.advanced_alerts:
                    for case, marker in (("output-format", "That output format isn't valid"),
                                         ("model-changed", "The model changed. Your edits weren't saved")):
                        stop(app)
                        env["KANTO_CAPTURE_DESKTOP_FAILURE"] = case
                        app, window = start_app()
                        click_marker("Screenshot chat", navigation=True)
                        open_advanced()
                        if case == "output-format":
                            click(956, 602)
                        shot(f"composer-advanced-{case}.png", marker, form, psm=6)
                    stop(app)
                    env.pop("KANTO_CAPTURE_DESKTOP_FAILURE")
                    app, window = start_app()
                    click_marker("Screenshot chat", navigation=True)
                    open_advanced()
                # Leave the already-loaded form in place, but stop the disposable
                # daemon before pressing Save so this write cannot be confirmed.
                stop(daemon)
                daemon_stopped = True
                click(956, 602)
                shot("composer-advanced-save.png", "confirm the save", form, psm=6)
                return
            browser_capture_error = None
            if worker_rows and not args.subagent_bar:
                toggle_side_panel()
                wait_marker("Open a surface", SIDE_BODY)
            if args.parity_panels:
                if not args.skip_terminal:
                    choose_surface("Terminal")
                    time.sleep(4)
                    shot("panel-terminal.png", "Terminal", SIDE_HEADER)
                    click(SIDE_LEFT + 173, 64)
                choose_surface("Browser")
                shot("panel-browser.png", "Google", SIDE_BODY)
                # Submit an incomplete address; the disposable browser cannot open it.
                click(1030, 108)
                run("xdotool", "type", "--clearmodifiers", "https://", env=env)
                key("Return")
                try:
                    shot("panel-browser-failure.png", "Try again", SIDE_BODY)
                    run("xdotool", "windowsize", "--sync", window, "1060", "900", env=env)
                    try:
                        shot("panel-browser-failure-narrow.png", "Try again", "405x803+647+88")
                    finally:
                        run("xdotool", "windowsize", "--sync", window, "1440", "900", env=env)
                except RuntimeError as error:
                    browser_capture_error = error
                # Wait for GPUI to lay out the restored window; X11 can acknowledge the
                # resize before the Browser close control moves back to its wide position.
                wait_marker("Browser", "195x47+826+41")
                click(SIDE_LEFT + 173, 64)
                shot("panel-browser-closed.png", "Open a surface", SIDE_BODY)

            if worker_rows:
                from tests.native_app_fixture import wait_for

                # The worker roster polls independently of the transcript. Send from the
                # open chat so the native composer attaches to this turn's run events.
                click_marker("Message...")
                type_text("Review three notes")
                key("Return")

                def child(assignment, status):
                    return next((row for row in post("/api/agent/workers", {"chat_id": chat})["workers"]
                                 if row["assignment"] == assignment and row["status"] == status), None)

                third = wait_for(lambda: child("Check the third note", "running"), 25)
                finished = wait_for(lambda: child("Check the first note", "completed"), 15)
                if not third or not finished:
                    rows = post("/api/agent/workers", {"chat_id": chat})["workers"]
                    import sqlite3
                    with sqlite3.connect(state / "data/kanto.sqlite3") as db:
                        results = db.execute(
                            "select substr(content, 1, 500) from messages where chat_id=? and role='tool'",
                            (chat,)).fetchall()
                    raise RuntimeError(f"Workers did not reach the capture states: {rows!r}; tool results: {results!r}")
                if args.subagent_bar:
                    bar_region = "756x150+496+688"
                    shot("subagent-bar-3-one-done.png", ("3 subagents", "1 done"), bar_region)
                    click_marker("3 subagents")
                    shot("subagent-bar-open.png", ("Main chat", "Check the first note", "Done"),
                         "756x380+496+420")
                    key("Escape")
                    click_marker("Message...")
                    key("ctrl+x")
                    shot("subagent-bar-armed.png", ("next", "main"), bar_region)
                    key("Down")
                    shot("subagent-bar-talking.png", ("Talking to Reviewer", "Main chat"), bar_region)
                    key("ctrl+x")
                    key("Up")
                    wait_marker("3 subagents", bar_region)
                    run("xdotool", "windowsize", "--sync", window, "1024", "768", env=env)
                    shot("subagent-bar-1024.png", "3 subagents", "700x180+320+528")
                    return
                post("/api/agent/run/cancel", {"run_id": third["run_id"]})
                stopped = wait_for(lambda: child("Check the third note", "cancelled"), 20)
                rows = post("/api/agent/workers", {"chat_id": chat})["workers"]
                if not stopped or not child("Check the second note", "running"):
                    raise RuntimeError(f"Worker states did not settle after stopping the third: {rows!r}")
                choose_surface("Subagents")
                shot("panel-subagents.png", ("Running", "Done", "Stopped"), SIDE_BODY)
                shot("agent-faces-workers.png", ("Reviewer", "Check the first note"), SIDE_BODY)
                shot("agent-faces-spawned.png", "Check the second note", "505x670+320+40")
                click(252, 875)
                shot("agent-faces-dashboard.png", "Reviewer", MAIN)
                if browser_capture_error:
                    raise browser_capture_error
                return
            if not (args.sidebar_only or args.focus_only or args.editor_terminal_failures):
                # The composer's project and access menus; a press beside a menu closes it.
                left, top, right, bottom = locate("Screenshot project", COMPOSER_PROJECT, scroll=False, psm=7)
                click((left + right) // 2, (top + bottom) // 2)
                shot("06-project-menu.png", "Let the agent pick")
                click(700, 200)
                click_marker("Workspace write")
                shot("07-access-menu.png", "Changes nothing")
                click(700, 200)
            if args.sidebar_only:
                sidebar = f"{RAIL}x860+0+40"
                shot("sidebar-projects.png", "Recent chats", sidebar)
                click_marker("Screenshot project", navigation=True)
                shot("sidebar-project-open.png", "Projects / Screenshot project", "320x40+0+214")
                # The back button: "← Projects" at the heading's start.
                click(50, 235)
                shot("sidebar-projects-again.png", "Recent chats", sidebar)
                def click_sidebar_tab(label):
                    # Each crop contains just one tab, never the list or Dashboard.
                    x = {"Bots": 11, "Projects": 112, "Chats": 212}[label]
                    left, top, right, bottom = locate(label, f"98x38+{x}+168", navigation=True)
                    click((left + right) // 2, (top + bottom) // 2)

                click_sidebar_tab("Bots")
                shot("sidebar-bots.png", "Reviewer", sidebar)
                key("Left")
                shot("sidebar-tab-bots-focused.png", "Reviewer", sidebar)
                key("Right")
                shot("sidebar-tab-projects-focused.png", "Recent chats", sidebar)
                key("End")
                key("Right")
                shot("sidebar-tab-chats-focused.png", "Loose chat", sidebar)
                key("Home")
                key("space")
                key("Return")
                shot("sidebar-tab-home-focused.png", "Reviewer", sidebar)
                # The pointer right of the bot's name: its face turns to look at it.
                left, top, right, bottom = locate("Reviewer", sidebar, navigation=True)
                run("xdotool", "mousemove", "--window", window, str(right + 80),
                    str((top + bottom) // 2), env=env)
                time.sleep(1)
                run("import", "-window", window, str(args.output / "sidebar-bots-hover.png"), env=env)
                print("sidebar-bots-hover.png: pointer on the Reviewer row", flush=True)
                click_sidebar_tab("Chats")
                shot("sidebar-chats.png", "Loose chat", sidebar)
                page_request = {"request": {"group": "All", "query": "", "after": None, "limit": 100}}
                before = post("/api/conversations/page", page_request)["chats"]
                moved = before[1]
                click_marker(moved["title"], navigation=True)
                key("alt+Up")
                shot("sidebar-chats-key-up.png", moved["title"], sidebar)
                after = post("/api/conversations/page", page_request)["chats"]
                assert [row["id"] for row in after] == [before[1]["id"], before[0]["id"]]
                # No click: Down must still reach the moved row after the listing reload.
                key("alt+Down")
                shot("sidebar-chats-key-down.png", moved["title"], sidebar)
                restored = post("/api/conversations/page", page_request)["chats"]
                assert restored == before
                key("alt+Up")
                time.sleep(args.settle_seconds)
                assert post("/api/conversations/page", page_request)["chats"] == after
                stop(app)
                app, window = start_app()
                click_sidebar_tab("Chats")
                shot("sidebar-chats-reopened.png", "Loose chat", sidebar)
                assert post("/api/conversations/page", page_request)["chats"] == after
                print("Sidebar Alt+Up/Down: order persisted, focus retained, reopen passed", flush=True)
                # The machine row opens its menu above it.
                click(150, 874)
                shot("sidebar-machine-menu.png", "Add machine", "320x220+0+640")
                click(700, 200)
                click(256, 874)
                shot("sidebar-dashboard.png", "Dashboard", "1112x90+320+40")
                # Lose only this capture's disposable daemon. Background reads must leave the
                # loaded lists and machine name in place, without adding failure/status rows.
                stop(daemon)
                daemon_stopped = True
                time.sleep(args.settle_seconds)
                click(150, 874)
                shot("sidebar-machine-menu-missed-read.png", "Add machine", "320x220+0+640")
                click(700, 200)
                for name, marker in (("Bots", "Reviewer"),
                                     ("Projects", "Recent chats"),
                                     ("Chats", "Loose chat")):
                    click_sidebar_tab(name)
                    shot(f"sidebar-{name.lower()}-missed-read.png", marker, sidebar)
                return
            if args.motion_only:
                # Exercise shell controls only; do not open any right-panel surface.
                run("xdotool", "mousemove", "--window", window, "516", "502", "mousedown", "1", env=env)
                time.sleep(.2)
                run("import", "-window", window, str(args.output / "motion-pressed-add.png"), env=env)
                run("xdotool", "mouseup", "1", env=env)
                click(700, 200)
                click_marker("Bots", navigation=True)
                shot("motion-bots.png", "No bots yet", "320x600+0+160")
                click_marker("Chats", navigation=True)
                shot("motion-chats.png", "Screenshot chat", "320x600+0+160")
                key("ctrl+shift+p")
                shot("02-palette.png", "commands", PALETTE_SEARCH, psm=7)
                run("xdotool", "type", "--clearmodifiers", "Search", env=env)
                shot("motion-palette-filtered.png", "Search chats")
                key("Escape")
                key("ctrl+f")
                shot("motion-search.png", "Screenshot chat")
                key("Escape")
                # Close/reopen the actual chat tab, keeping the existing draft owner.
                # The tab's close button sits just after its title, at the tab's right end.
                _, top, right, bottom = locate("Screenshot chat", "1112x40+320+0")
                click(right + 14, (top + bottom) // 2)
                click_marker("Screenshot chat", navigation=True)
                shot("motion-tab-reopened.png", "Screenshot chat", "1112x89+320+0")
                click(516, 502)
                shot("motion-add-menu.png", "Upload files")
                return
            if not args.focus_only and not args.editor_terminal_failures:
                key("ctrl+shift+p")
                shot("02-palette.png", "commands", PALETTE_SEARCH, psm=7)
                key("Escape")
                key("ctrl+space")
                shot("03-ctrl-space.png", "General", "1440x230+0+670")
                key("Escape")
                runtime_pickers()
                click(700, 200)
                click(700, 200)
            key("ctrl+space")
            key("p")
            shot("05-panel-empty.png", "Open a surface", SIDE_BODY)
            # Start each surface from the empty picker, so coordinates stay constant.
            for name, y in (("browser", 455), ("terminal", 491),
                            ("editor", 527), ("subagents", 563)):
                if args.skip_terminal and name == "terminal":
                    continue
                if args.focus_only and name != "terminal":
                    continue
                if args.editor_terminal_failures and name not in ("editor", "terminal"):
                    continue
                wait_marker("Open a surface", SIDE_BODY)
                click(1128, y)
                wait_marker(name, SIDE_HEADER)
                if name == "terminal":
                    # Let supervised startup finish before sending input, and retain its
                    # visible failure too when the capture host cannot start a shell.
                    time.sleep(4)
                    shot("panel-terminal.png", name, SIDE_HEADER)
                    if args.editor_terminal_failures:
                        wait_marker("Restart", SIDE_BODY)
                        moved = state / "moved-project"
                        project.rename(moved)
                        try:
                            click_marker("Restart")
                            shot("panel-terminal-restart-failure.png", "start the terminal", SIDE_BODY)
                        finally:
                            moved.rename(project)
                    if args.check_terminal:
                        terminal_error = None
                        try:
                            # The supervised shell uses this address regardless of the capture bus.
                            user_bus = Path(f"/run/user/{os.getuid()}/bus")
                            try:
                                bus_available = user_bus.is_socket()
                            except PermissionError:
                                bus_available = False
                            if not bus_available:
                                raise RuntimeError(f"Terminal cannot access the systemd user bus at {user_bus}")
                            # Exercise the real focused GPUI input -> daemon PTY -> painted output.
                            click(1100, 300)
                            run("xdotool", "type", "--clearmodifiers", "--delay", "80", "pwd", env=env)
                            key("Return")
                            shot("panel-terminal-running.png", str(project), SIDE_BODY)
                        except RuntimeError as error:
                            terminal_error = error
                        if args.focus_only:
                            if not terminal_error:
                                run("xdotool", "type", "--clearmodifiers", "exit", env=env)
                                key("Return")
                            wait_marker("Restart", SIDE_BODY)
                            click(1100, 300)
                            key("a")
                            shot("panel-terminal-input-refused.png", "send to the terminal", SIDE_BODY)
                            # Removing the disposable project makes this start fail definitively.
                            # Keep the daemon running so this isn't an ambiguous network failure.
                            project.rename(state / "moved-project")
                            click_marker("Restart")
                            shot("panel-terminal-restart-failure.png", "Couldn't start the terminal. Try again.", SIDE_BODY)
                            if terminal_error:
                                raise terminal_error
                            return
                        if terminal_error:
                            raise terminal_error
                        print("Terminal boundary: pwd rendered the project directory", flush=True)
                if name != "terminal":
                    shot(f"panel-{name}.png", name, SIDE_HEADER)
                if name == "editor":
                    # Remove the file after Explorer lists it, then exercise retry and a save conflict.
                    readme = project / "README.md"
                    text = readme.read_text()
                    left, top, right, bottom = locate("README.md", SIDE_BODY)
                    file_x, file_y = (left + right) // 2, (top + bottom) // 2
                    readme.unlink()
                    click(file_x, file_y)
                    shot("panel-editor-open-failure.png", "open the file", SIDE_BODY)
                    readme.write_text(text)
                    click(file_x, file_y)
                    shot("panel-editor-open.png", "capture workspace", SIDE_BODY)
                    click(SIDE_LEFT + 80, 165)
                    run("xdotool", "type", "--clearmodifiers", "Draft", env=env)
                    readme.write_text("Changed on disk\n")
                    key("ctrl+s")
                    shot("panel-editor-save-conflict.png", ("save the file", "Draft"), SIDE_BODY)
                    assert readme.read_text() == "Changed on disk\n"
                    readme.write_text(text)
                if args.editor_terminal_failures and name == "editor":
                    return
                if name == "browser":
                    # The active fill wins on pointer hover/press; keyboard focus uses hover fill.
                    left, top, right, bottom = locate("Browser", SIDE_HEADER)
                    run("xdotool", "mousemove", "--window", window,
                        str((left + right) // 2), str((top + bottom) // 2), env=env)
                    time.sleep(.3)
                    run("import", "-window", window, str(args.output / "panel-tab-active-hover.png"), env=env)
                    run("xdotool", "mousedown", "1", env=env)
                    time.sleep(.3)
                    run("import", "-window", window, str(args.output / "panel-tab-active-pressed.png"), env=env)
                    run("xdotool", "mouseup", "1", env=env)
                    # The separator takes focus; Tab traverses root and then the tab.
                    click(SIDE_LEFT - 1, 300)
                    key("Tab")
                    key("Tab")
                    run("xdotool", "mousemove", "1438", "898", env=env)
                    time.sleep(.3)
                    run("import", "-window", window, str(args.output / "panel-tab-keyboard-focus.png"), env=env)
                # The single 180px tool tab has its close button at this position.
                click(SIDE_LEFT + 173, 64)
                wait_marker("Open a surface", SIDE_BODY)
            key("ctrl+space")
            key("p")
            if args.focus_only:
                return
            # Dashboard sits beside the machine row in the sidebar's footer.
            click(256, 874)
            shot("09-dashboard.png", "Dashboard", "1112x90+320+40")
            click_marker("Scheduled", navigation=True)
            shot("10-scheduled.png", "New schedule", "1112x90+320+40")
            if args.shell_only:
                return
        if args.desk2_failures and "chat" in args.settings:
            obstacle = config / "desktop-settings.json.tmp"
            obstacle.mkdir()
            try:
                key("ctrl+o")
                shot("chat-tool-view-save-rejected.png", "Couldn't save the Tool calls setting. Try again.",
                     "375x70+1065+830")
            finally:
                obstacle.rmdir()
        key("ctrl+comma")
        skipped = []
        captured_page = False
        for slug, title in SETTINGS:
            if args.settings and slug not in args.settings:
                continue
            try:
                if args.settings and captured_page:
                    # Start each focused page without another page's focus or scroll state.
                    stop(app)
                    app, window = start_app()
                    key("ctrl+comma")
                captured_page = True
                click_marker(title, navigation=True, rail=SETTINGS_RAIL)
                # Check the page's own title row, never the rail's same-named link.
                if (args.preference_failures or args.desk2_failures) and slug == "appearance":
                    run("xdotool", "windowsize", "--sync", window, "1440", "1240", env=env)
                if args.settings_failures and slug == "providers":
                    wait_marker("Personal", SETTINGS_PAGE)
                if args.settings_avatars and slug != "general":
                    # The local label only appears when the machine tabs do. OCR can miss
                    # the deliberately dimmed label of the offline machine.
                    wait_marker("desync", "276x32+964+14", psm=7)
                shot(f"settings-{slug}.png", title, SETTINGS_HEADER)
                if args.settings_avatars:
                    if slug == "general":
                        left, top, right, bottom = locate("This computer", SETTINGS_PAGE, scroll=False)
                        click((left + right) // 2, (top + bottom) // 2)
                        shot("settings-general-startup-machine.png", "Research VPS", SETTINGS_PAGE)
                    if slug == "agents":
                        click_marker("Sisyphus", rail=SETTINGS_RAIL)
                        left, top, _, bottom = locate(
                            "Primary coding agent", SETTINGS_PAGE, scroll=False)
                        click(left + 10, (top + bottom) // 2)
                        key("ctrl+a")
                        description = "Reviews code after a change"
                        run("xdotool", "type", "--clearmodifiers", description, env=env)
                        click(1207, 867)  # Save in the detail footer.
                        shot("settings-agents-editor.png", description, SETTINGS_PAGE)
                        configuration = post("/api/app/configuration/load", {})
                        agent = next(agent for agent in configuration["agents"] if agent["id"] == agent_id)
                        assert agent["description"] == description, agent["description"]
                        print("Agent description saved and read back", flush=True)
                    if slug == "bots":
                        click_marker("Kanto", rail=SETTINGS_RAIL)
                        shot("settings-bot-detail.png", "Instructions", SETTINGS_PAGE)
                        secrets_area = "768x680+472+104"
                        wait_marker("No saved secrets yet", secrets_area, scroll=True)
                        shot("settings-bot-detail-secrets.png", "No saved secrets yet", secrets_area)
                    continue
                if args.settings and slug == "providers":
                    dialog = "478x655+481+120"

                    def pick_in_dialog(label, region=dialog, psm=11):
                        left, top, right, bottom = locate(label, region, scroll=False, psm=psm)
                        click((left + right) // 2, (top + bottom) // 2)

                    def choose_claude(capture_picker=False):
                        click_marker("Add provider", rail=SETTINGS_RAIL)
                        if capture_picker:
                            shot("settings-providers-add-provider.png", "Claude", "140x24+492+301", psm=7)
                        pick_in_dialog("Claude", "140x24+492+301", psm=7)
                        click(910, 677)  # Add in the provider picker footer.

                    choose_claude(capture_picker=True)
                    wait_marker("Connect with", dialog)
                    shot("settings-providers-add-method.png", "Name", "92x26+494+512", psm=7)
                    pick_in_dialog("API key", "85x180+495+400")
                    shot("settings-providers-key.png", "Name", "125x100+495+450")
                    if args.settings_failures or args.desk2_failures:
                        # The labels are above their fields. Enter a key only in the disposable build.
                        _, top, _, bottom = locate("Name", "135x105+495+450", scroll=False)
                        click(555, (top + bottom) // 2 + 24)
                        type_text("Personal")
                        _, top, _, bottom = locate("API key", "120x100+495+500", scroll=False)
                        click(555, (top + bottom) // 2 + 24)
                        type_text("capture-key")
                        click(907, 635)  # Connect in the API-key footer.
                        shot("settings-providers-key-rejected.png", "Couldn't connect. Try again.", dialog)
                    click(1200, 650)

                if args.settings_failures and slug == "providers":
                    _, top, _, bottom = locate("Personal", SETTINGS_PAGE)
                    click(1212, (top + bottom) // 2 + 7)
                    shot("settings-providers-switch-rejected.png", "Couldn't save the account. Try again.",
                         SETTINGS_PAGE)
                    click_marker("Personal", rail=SETTINGS_RAIL)
                    wait_marker("Account", "100x38+490+333", psm=7)
                    # Crop out the adjacent Pause and Remove actions.
                    left, top, right, bottom = locate("Refresh", "61x44+499+453",
                                                      scroll=False, psm=7)
                    click((left + right) // 2, (top + bottom) // 2)
                    shot("settings-providers-detail-rejected.png", "Couldn't refresh the account. Try again.",
                         "350x25+490+488", psm=7)
                    # Click the backdrop, not a control that can move when the error appears.
                    click(1200, 650)

                    choose_claude()
                    wait_marker("Connect with", dialog)
                    click(911, 606)  # Sign in in the connect-method footer.
                    _, top, _, bottom = locate("Paste the address here", SETTINGS_PAGE, scroll=False)
                    click(555, (top + bottom) // 2)
                    address = "https://example.com/sign-in"
                    type_text(address)
                    shot("settings-providers-sign-in-link.png", "Sign-in link", SETTINGS_PAGE)
                    left, top, right, bottom = locate("Finish", SETTINGS_PAGE, scroll=False)
                    click(right - 5, (top + bottom) // 2)
                    shot("settings-providers-sign-in-ended.png", "Couldn't sign in to the account. Try again.",
                         SETTINGS_PAGE)
                    pick_in_dialog("Close", SETTINGS_PAGE)

                if args.settings_failures and slug == "models":
                    click(1080, 123)  # Agent selector
                    click_marker("Sisyphus", rail=SETTINGS_RAIL)
                    shot("settings-models-default-rejected.png", "Couldn't save the default models. Try again.",
                         SETTINGS_PAGE)

                    click_marker("Personal pool", rail=SETTINGS_RAIL)
                    _, _, _, bottom = locate("Slug", SETTINGS_PAGE)
                    click(600, bottom + 15)
                    key("ctrl+a")
                    type_text("bad slug")  # Nonempty, but rejected by the pool API.
                    wait_marker("bad slug", SETTINGS_PAGE)
                    left, top, right, bottom = locate("Save", "768x49+472+843", scroll=False)
                    click((left + right) // 2, (top + bottom) // 2)
                    shot("settings-models-pool-rejected.png", "Couldn't save the pool. Try again.",
                         "768x49+472+843")
                    left, top, right, bottom = locate("Close", "768x49+472+843", scroll=False)
                    click((left + right) // 2, (top + bottom) // 2)

                if args.desk2_failures and slug == "agents":
                    click_marker("Add agent", rail=SETTINGS_RAIL)
                    shot("settings-agents-add-rejected.png", "Couldn't add the agent. Try again.", SETTINGS_PAGE)
                    click_marker("Sisyphus", rail=SETTINGS_RAIL)
                    shot("settings-agents-editor.png", "Primary coding agent", SETTINGS_PAGE)
                    click(618, 306)
                    key("End")
                    type_text(" draft")
                    click(1206, 867)
                    shot("settings-agents-save-rejected.png", "Couldn't save the agent. Try again.", SETTINGS_PAGE)
                    click(1055, 867)
                    shot("settings-agents-duplicate-rejected.png", "Couldn't duplicate the agent. Try again.", SETTINGS_PAGE)
                    continue
                if args.settings and slug == "memory":
                    click_marker("Saved memories", rail=SETTINGS_RAIL)
                    shot("settings-memory-saved.png", "Saved memories", "480x700+480+100")
                    if args.desk2_failures:
                        left, top, right, bottom = locate("Export", "480x700+480+100", scroll=False)
                        click((left + right) // 2, (top + bottom) // 2)
                        shot("settings-memory-export-rejected.png", "Couldn't export the memories. Try again.",
                             "480x700+480+100")
                    click(1200, 650)
                if args.desk2_failures and slug == "memory":
                    wait_marker("Tokens per lookup", SETTINGS_PAGE)
                    _, top, _, bottom = locate("Memory", SETTINGS_PAGE, scroll=False)
                    click(1211, (top + bottom) // 2)
                    shot("settings-memory-mode-rejected.png", "Couldn't save memory. Try again.", SETTINGS_PAGE)
                    _, top, _, bottom = locate("Tokens per lookup", SETTINGS_PAGE, scroll=False)
                    click(1150, (top + bottom) // 2)
                    key("ctrl+a")
                    type_text("4096")
                    key("Return")
                    shot("settings-memory-budget-rejected.png", "Couldn't save tokens per lookup. Try again.", SETTINGS_PAGE)
                    continue
                if args.desk2_failures and slug == "media":
                    _, top, _, bottom = locate("Read replies aloud", SETTINGS_PAGE, scroll=False)
                    click(1212, (top + bottom) // 2)
                    wait_marker("Unsaved changes", "160x45+472+520")
                    click(1208, 543)  # Save in the media footer.
                    shot("settings-media-save-rejected.png", "Couldn't save the media settings. Try again.", SETTINGS_PAGE)
                    continue
                if args.desk2_failures and slug == "editor-terminal":
                    dialog = "478x655+481+120"
                    click_marker("Shell", rail=SETTINGS_RAIL)
                    _, top, _, bottom = locate("Program", dialog, scroll=False)
                    click(686, (top + bottom) // 2)
                    type_text("bash")
                    left, top, right, bottom = locate("Save", dialog, scroll=False)
                    click((left + right) // 2, (top + bottom) // 2)
                    shot("settings-editor-save-rejected.png", "Couldn't save the editor settings. Try again.", dialog)
                    click(1200, 650)
                    click_marker("Add language", rail=SETTINGS_RAIL)
                    shot("settings-editor-language.png", "Language server", dialog)
                    # A host-installed server is needed for the real Trust action.
                    server = next((name for name, binary in (
                        ("rust-analyzer", "rust-analyzer"), ("gopls", "gopls"),
                        ("pyright", "pyright-langserver"),
                    ) if shutil.which(binary)), None)
                    if server:
                        click(780, 355)  # Language server field.
                        type_text(server)
                        left, top, right, bottom = locate("Trust and register", dialog, scroll=False)
                        click((left + right) // 2, (top + bottom) // 2)
                        shot("settings-editor-trust-rejected.png", "Couldn't set up the language server. Try again.", dialog)
                    else:
                        print("COULD NOT CAPTURE editor trust: no known language server installed", flush=True)
                    continue
                if args.desk2_failures and slug == "network":
                    dialog = "465x660+488+120"
                    save_rejected = "Couldn't save the network settings. Try again."

                    def click_network(label, region):
                        left, top, right, bottom = locate(label, region, scroll=False)
                        click((left + right) // 2, (top + bottom) // 2)

                    def saved_elsewhere(label):
                        latest = post("/api/settings/network/load", {})
                        latest["configuration"]["proxies"][0]["label"] = label
                        post("/api/settings/network/save", {"request": {
                            "expected_revision": latest["revision"],
                            "configuration": latest["configuration"],
                        }})

                    def route_direct():
                        click_network("System default", SETTINGS_PAGE)
                        click_network("Direct", "260x110+967+110")

                    def edit_proxy():
                        left, top, _, _ = locate("Name", dialog, scroll=False)
                        click(left + 94, top + 32)
                        key("End")
                        type_text(" draft")

                    click_marker("Office proxy", rail=SETTINGS_RAIL)
                    shot("settings-network-proxy.png", "Password", dialog)
                    click_network("None", dialog)
                    shot("settings-network-proxy-password.png", "None", dialog)
                    key("Escape")

                    network_rejection.write_text("save")
                    edit_proxy()
                    click_network("Save", dialog)
                    shot("settings-network-proxy-save-rejected.png", save_rejected, dialog)
                    network_rejection.unlink()
                    edit_proxy()
                    saved_elsewhere("Shared proxy")
                    click_network("Save", dialog)
                    shot("settings-network-proxy-save-conflict.png", save_rejected, dialog)
                    click_network("Cancel", dialog)
                    wait_marker("Shared proxy", SETTINGS_PAGE)

                    route_direct()
                    network_rejection.write_text("save")
                    click_network("Save", SETTINGS_PAGE)
                    shot("settings-network-save-rejected.png", save_rejected, SETTINGS_PAGE)
                    network_rejection.unlink()
                    click_network("Direct", "270x44+962+73")
                    click_network("System default", "270x110+962+110")
                    route_direct()
                    saved_elsewhere("Team proxy")
                    click_network("Save", SETTINGS_PAGE)
                    shot("settings-network-save-conflict.png", save_rejected, SETTINGS_PAGE)

                    stop(app)
                    network_rejection.write_text("load")
                    app, window = start_app()
                    key("ctrl+comma")
                    click_marker(title, navigation=True, rail=SETTINGS_RAIL)
                    shot("settings-network-read-rejected.png", title, SETTINGS_HEADER)
                    network_rejection.unlink()
                    continue
                if args.desk2_failures and slug == "models":
                    click_marker("All models", rail=SETTINGS_RAIL)
                    click(869, 464)
                    shot("settings-models-code-mode-rejected.png", "Couldn't save the codemode setting. Try again.", SETTINGS_PAGE)
                    continue
                if args.desk2_failures and slug == "appearance":
                    run("xdotool", "mousemove", "--window", window, "860", "810", env=env)
                    time.sleep(args.settle_seconds)
                    run("import", "-window", window,
                        str(args.output / "settings-appearance-picker-hover.png"), env=env)
                    continue
                if args.desk2_failures and slug == "bots":
                    click_marker("Reviewer", rail=SETTINGS_RAIL)
                    click(660, 153)
                    key("End")
                    type_text(" draft")
                    click(1206, 866)
                    shot("settings-bot-save-rejected.png", "Couldn't save the bot. Try again.", SETTINGS_PAGE)
                    click_marker("Remove bot", rail=SETTINGS_RAIL)
                    click(910, 500)
                    shot("settings-bot-remove-rejected.png", "Couldn't remove the bot. Try again.", SETTINGS_PAGE)
                    continue
                if args.preference_failures and slug in ("general", "notifications", "chat"):
                    # Block the real atomic write in this capture's disposable home.
                    obstacle = config / "desktop-settings.json.tmp"
                    obstacle.mkdir()
                    try:
                        label = {"general": "Confirm before delete",
                                 "notifications": "Run finished", "chat": "Copy buttons"}[slug]
                        _, top, _, bottom = locate(label, SETTINGS_PAGE)
                        click(1212, (top + bottom) // 2)
                        message = {
                            "general": "Couldn't save the general settings. Try again.",
                            "notifications": "Couldn't save the notifications. Try again.",
                            "chat": "Couldn't save the chat settings. Try again.",
                        }[slug]
                        shot(f"settings-{slug}-write-rejected.png", message, SETTINGS_PAGE)
                    finally:
                        obstacle.rmdir()
                if args.preference_failures and slug == "appearance":
                    tall_page = "1152x1178+280+54"
                    # The tall view shows the full drop area without scrolling.
                    x, y = 860, 850
                    run("xdotool", "mousemove", "--window", window, str(x), str(y), env=env)
                    time.sleep(.3)
                    run("import", "-window", window,
                        str(args.output / "settings-appearance-picker-hover.png"), env=env)
                    bad_image = state / "not-an-image.png"
                    bad_image.write_text("This is not an image.")
                    click(x, y)
                    try:
                        run("xdotool", "search", "--onlyvisible", "--name", "Choose image or GIF",
                            env=env)
                    except subprocess.CalledProcessError:
                        pass  # Some headless desktops reject the file prompt itself.
                    else:
                        run("xdotool", "key", "ctrl+l", env=env)
                        run("xdotool", "type", str(bad_image), env=env)
                        run("xdotool", "key", "Return", env=env)
                    shot("settings-appearance-open-rejected.png",
                         "Couldn't open the image. Choose it again.", tall_page)

                    # Use a local picture; no server state is involved in a background write.
                    picture = state / "background.png"
                    run("convert", "-size", "900x200", "gradient:#2c617d-#d08b65", str(picture),
                        env=env)
                    (config / "desktop-background.json").write_text(json.dumps({
                        "image": base64.b64encode(picture.read_bytes()).decode(), "opacity": 30,
                    }))
                    stop(app)
                    app, window = start_app()
                    key("ctrl+comma")
                    click_marker(title, navigation=True, rail=SETTINGS_RAIL)
                    run("xdotool", "windowsize", "--sync", window, "1440", "1240", env=env)
                    wait_marker("Remove", tall_page)
                    shot("settings-appearance-with-image.png", "Opacity", tall_page)
                    obstacle = config / "desktop-background.json.tmp"
                    obstacle.mkdir()
                    try:
                        left, top, right, bottom = locate("75%", "245x100+1000+1020")
                        click((left + right) // 2, (top + bottom) // 2)
                        shot("settings-appearance-opacity-rejected.png",
                             "Couldn't change the background opacity. Try again.", tall_page)
                    finally:
                        obstacle.rmdir()
                if args.preference_failures and slug == "agents":
                    click_marker("Sisyphus", rail=SETTINGS_RAIL)
                    shot("settings-agents-editor.png", "Duplicate", "462x500+489+200")
                if args.preference_failures and slug == "models":
                    click_marker("All models", rail=SETTINGS_RAIL)
                    shot("settings-models-code-mode.png", "All models", "200x32+490+308", psm=7)
                if slug == "bots":
                    click_marker("New bot", rail=SETTINGS_RAIL)
                    shot("settings-bot-new.png", "Instructions", SETTINGS_PAGE)
                    run("xdotool", "mousemove", "--window", window, "870", "400",
                        "click", "--repeat", "4", "5", env=env)
                    shot("settings-bot-new-2.png", "No saved secrets yet", SETTINGS_PAGE)
                    click_marker("Add project", rail=SETTINGS_RAIL)
                    key("Down")
                    shot("settings-bot-project-menu.png", "Add project", SETTINGS_PAGE)
                    key("Return")
                    shot("settings-bot-project-granted.png", "Works in its own copy", SETTINGS_PAGE)
                    click_marker("All projects", rail=SETTINGS_RAIL)
                    shot("settings-bot-project-all.png", "Use copies", SETTINGS_PAGE)
                    click_marker("Chosen projects", rail=SETTINGS_RAIL)
                    shot("settings-bot-project-chosen.png", "Works in its own copy", SETTINGS_PAGE)
                    run("xdotool", "mousemove", "--window", window, "870", "400",
                        "click", "--repeat", "20", "4", env=env)
                    # Capture the two keyboard-only focus states on real engine controls.
                    _, top, _, bottom = locate("Engine", SETTINGS_PAGE, rail=SETTINGS_RAIL)
                    click(1100, (top + bottom) // 2)
                    click_marker("Container", rail=SETTINGS_RAIL)
                    click_marker("debian:stable", rail=SETTINGS_RAIL)
                    key("Tab")
                    shot("settings-bot-network-focus.png", "Network", SETTINGS_PAGE)
                    _, top, _, bottom = locate("Engine", SETTINGS_PAGE, rail=SETTINGS_RAIL)
                    click(1100, (top + bottom) // 2)
                    click_marker("Virtual machine", rail=SETTINGS_RAIL)
                    _, top, _, bottom = locate("CPUs", SETTINGS_PAGE, rail=SETTINGS_RAIL)
                    click(1160, (top + bottom) // 2)
                    for _ in range(3):
                        key("shift+Tab")
                    shot("settings-bot-disk-focus.png", "Disk image", SETTINGS_PAGE)
                if slug == "shortcuts":
                    dialog = "480x400+480+250"
                    click_marker("Add keybinding", rail=SETTINGS_RAIL)
                    shot("settings-shortcuts-add.png", "Select a command", dialog)
                    left, top, right, bottom = locate("Select a command", dialog,
                                                       rail=SETTINGS_RAIL)
                    click((left + right) // 2, (top + bottom) // 2)
                    shot("settings-shortcuts-commands.png", "Search command",
                         "480x460+480+400")
                    run("xdotool", "type", "--clearmodifiers", "--delay", "80",
                        "model", env=env)
                    shot("settings-shortcuts-commands-filtered.png", "model", "420x28+516+449")
                    key("Return")
                    shot("settings-shortcuts-command-picked.png", "Choose model", dialog)
                    key("Escape")
                    click_marker("Close", rail=SETTINGS_RAIL)
                    # The 11px badge is one line; sparse-page OCR misses it in the full dialog.
                    shot("settings-shortcuts-built-in.png", "Built-in", "90x28+534+460", psm=7)
                    key("Escape")
                    click_marker("Leader key", rail=SETTINGS_RAIL)
                    shot("settings-shortcuts-leader-editor.png", "Press keys to replace")
                    key("ctrl+alt+F12")
                    obstacle = config / "desktop-shortcuts.json.tmp"
                    obstacle.mkdir()
                    try:
                        click_marker("Save", rail=SETTINGS_RAIL)
                        shot("settings-shortcuts-leader-rejected.png", "Couldn't save the shortcut. Try again.")
                    finally:
                        obstacle.rmdir()
                    click_marker("Save", rail=SETTINGS_RAIL)
                    shot("settings-shortcuts-leader-saved.png", "F12", SETTINGS_PAGE)
                    key("Escape")
                    wait_marker("Screenshot chat", "1440x900+0+0")
                    key("ctrl+alt+F12")
                    shot("settings-shortcuts-leader-menu.png", "Previous tab", "700x260+370+630")
                    key("Escape")
                if slug == "browser":
                    def browser_profile_click(marker):
                        click_marker(marker, rail=SETTINGS_RAIL)

                    shot("settings-browser-profiles.png", ("Profiles", "Agent profile"), SETTINGS_PAGE)
                    browser_profile_click("Add profile")
                    shot("settings-browser-add-profile.png", "Name", SETTINGS_PAGE)
                    type_text("Workbench")
                    roster = post("/api/browser/profiles", {})["Ok"]
                    post("/api/browser/profiles/change", {"request": {
                        "expected_revision": roster["revision"],
                        "change": {"action": "create", "name": "Travel"},
                    }})
                    browser_profile_click("Save")
                    shot("settings-browser-add-rejected.png", "Couldn't add the profile. Try again.", SETTINGS_PAGE)
                    wait_marker("Travel", SETTINGS_PAGE)
                    browser_profile_click("Save")
                    shot("settings-browser-profile-added.png", "Workbench", SETTINGS_PAGE)
                    browser_profile_click("Workbench")
                    shot("settings-browser-edit-profile.png", "Make default", SETTINGS_PAGE)
                    key("ctrl+a")
                    type_text("Studio")
                    browser_profile_click("Save")
                    shot("settings-browser-profile-renamed.png", "Studio", SETTINGS_PAGE)
                    browser_profile_click("Studio")
                    browser_profile_click("Make default")
                    deadline = time.monotonic() + 10
                    while time.monotonic() < deadline:
                        roster = post("/api/browser/profiles", {})["Ok"]
                        studio = next(entry for entry in roster["profiles"] if entry["name"] == "Studio")
                        if roster["default_profile"] == studio["id"]:
                            break
                        time.sleep(.15)
                    time.sleep(.25)
                    key("Escape")
                    shot("settings-browser-default-profile.png", ("Studio", "Default"), SETTINGS_PAGE)
                    browser_profile_click("Sandbox")
                    shot("settings-browser-agent-picker.png", ("Sandbox", "Studio", "Travel"), SETTINGS_PAGE)
                    # The option appears lower than the profile list.
                    browser_profile_click("Studio")
                    shot("settings-browser-agent-profile.png", ("Agent profile", "Studio"), SETTINGS_PAGE)
                    # Grant control remains separate. Target Studio's row, not a different profile.
                    _, top, _, bottom = locate("Studio", "420x240+440+80")
                    left, y, right, edge = locate("Full", f"360x{bottom-top+20}+775+{top-10}")
                    click((left + right) // 2, (y + edge) // 2)
                    shot("settings-browser-agent-access.png", "Full", SETTINGS_PAGE)
                    _, top, _, bottom = locate("Studio", "420x240+440+80")
                    click(555, (top + bottom) // 2)
                    browser_profile_click("Delete")
                    shot("settings-browser-delete-profile.png", "Delete Studio", SETTINGS_PAGE)
                    browser_profile_click("Delete")
                    shot("settings-browser-profile-deleted.png", ("Travel", "Sandbox"), SETTINGS_PAGE)


            except (RuntimeError, subprocess.CalledProcessError):
                if app.poll() is None or slug == "shortcuts":
                    raise
                skipped.append(slug)
                print(f"COULD NOT CAPTURE settings-{slug}: app crashed\n"
                      + (state / "app.log").read_text(errors="replace")[-1500:], flush=True)
                stop(app)
                app, window = start_app()
                key("ctrl+comma")
        print(f"Captured {len(list(args.output.glob('*.png')))} PNGs in {args.output}", flush=True)
        if skipped:
            print("Missing Settings captures: " + ", ".join(skipped), flush=True)
    except CaptureInterrupted:
        raise
    except Exception:
        for name in ("daemon.log", "xvfb.log", "app.log"):
            path = state / name
            if path.exists():
                print(f"--- {name} ---\n{path.read_text(errors='replace')[-6000:]}", flush=True)
        raise
    finally:
        if provider is not None:
            provider.stop()
        for process in reversed(processes):
            stop(process)
        if 'xvfb' in locals() and xvfb.stdout is not None:
            xvfb.stdout.close()


def main():
    root = Path(__file__).resolve().parents[1]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=root / "target/gpui-screens")
    parser.add_argument("--no-build", action="store_true", help="Reuse this workspace's built app and daemon package")
    parser.add_argument("--settings", nargs="+", choices=[slug for slug, _ in SETTINGS],
                        help="Limit Settings captures to these pages and their secondary links")
    parser.add_argument("--preference-failures", action="store_true",
                        help="Capture rejected writes in disposable desktop settings")
    parser.add_argument("--settings-failures", action="store_true",
                        help="Take screenshots of rejected changes in Providers and Models")
    parser.add_argument("--settings-avatars", action="store_true",
                        help="Capture machine tabs and saved agent and bot avatars")
    parser.add_argument("--desk2-failures", action="store_true",
                        help="Capture local rejection feedback in the selected Settings pages")
    parser.add_argument("--startup-only", action="store_true", help="Capture quiet startup and recovery with a disposable read failure")
    parser.add_argument("--shell-only", action="store_true", help="Capture desktop shell surfaces without Settings")
    parser.add_argument("--pickers-only", action="store_true", help="Capture agent, model and effort shortcuts")
    parser.add_argument("--picker-notices", action="store_true",
                        help="Capture model and project picker notices with disposable state")
    parser.add_argument("--parity-panels", action="store_true",
                        help="Capture the Terminal, Browser and live Subagents panels")
    parser.add_argument("--subagent-bar", action="store_true",
                        help="Capture the open switcher and composer switching with live workers")
    parser.add_argument("--worker-rows", action="store_true",
                        help="Capture Running, Done and Stopped workers together")
    parser.add_argument("--composer-dialogs", action="store_true",
                        help="Capture Saved files and Advanced model settings")
    parser.add_argument("--advanced-alerts", action="store_true",
                        help="Capture the three Advanced model settings alerts")
    parser.add_argument("--editor-terminal-failures", action="store_true",
                        help="Capture editor and terminal action failures")
    parser.add_argument("--quote-selection", action="store_true",
                        help="Capture the answer selection, quote chip and shortcut")
    parser.add_argument("--surface-selection", action="store_true",
                        help="Capture selections from the terminal and editor before and after sending")
    parser.add_argument("--composer-mentions", action="store_true",
                        help="Capture file and agent mentions in the composer")
    parser.add_argument("--composer-paste", action="store_true",
                        help="Capture the paste chip, peek actions, recall and sent pills")
    parser.add_argument("--composer-recall", action="store_true",
                        help="Capture older prompts recalled in the composer")
    parser.add_argument("--questions", action="store_true",
                        help="Capture answer-by-number, Other, and Dismiss with the owned loopback provider")
    parser.add_argument("--active-run", action="store_true",
                        help="Capture and use Stop with the owned loopback provider")
    parser.add_argument("--motion-only", action="store_true",
                        help="Exercise shell press, sidebar tabs, chat tabs and palette without opening panels")
    parser.add_argument("--sidebar-only", action="store_true",
                        help="Capture the sidebar's views, the opened project and the machine menu")
    parser.add_argument("--focus-only", action="store_true",
                        help="Capture chat, empty panel and Terminal only")
    parser.add_argument("--skip-terminal", action="store_true",
                        help="Skip terminal shots on hosts without a systemd user bus")
    parser.add_argument("--check-terminal", action="store_true",
                        help="Fail unless typing pwd renders the disposable project directory")
    parser.add_argument("--app", type=Path, default=root / "target/debug/kanto-desktop-native")
    parser.add_argument("--daemon", type=Path, help="Use an existing production kanto-daemon package")
    parser.add_argument("--vulkan-icd", type=Path,
                        default=os.environ.get("KANTO_CAPTURE_VULKAN_ICD"))
    parser.add_argument("--transcript", action="store_true",
                        help="Capture recorded tool calls, thinking and a script in each view")
    parser.add_argument("--activity-only", action="store_true",
                        help="Capture folded, open and live run activity")
    parser.add_argument("--run-notices", action="store_true",
                        help="Capture retry and usage limits with the owned loopback provider")
    parser.add_argument("--new-divider", action="store_true",
                        help="Capture a chat opened with unseen messages")
    parser.add_argument("--theme", choices=("dark", "light"), default="dark")
    parser.add_argument("--settle-seconds", type=float, default=2)
    parser.add_argument("--tesseract", type=Path, default=shutil.which("tesseract"),
                        help="OCR executable for visible screen readiness markers")
    args = parser.parse_args()
    if args.settings_avatars and (not args.settings or set(args.settings) - {"agents", "bots", "general", "network"}):
        parser.error("--settings-avatars requires --settings with agents, bots, general, or network")
    if args.desk2_failures and not args.settings:
        parser.error("--desk2-failures requires --settings")
    if args.skip_terminal and args.check_terminal:
        parser.error("--skip-terminal cannot be combined with --check-terminal")
    if args.advanced_alerts:
        args.composer_dialogs = True
    if not args.vulkan_icd or not args.vulkan_icd.is_file():
        parser.error("Set --vulkan-icd or use the Linux devShell's lavapipe ICD")
    if not 1 <= args.settle_seconds <= 30:
        parser.error("--settle-seconds must be between 1 and 30")
    if args.tesseract is None:
        # Keep the normal capture command self-contained without changing devShells.
        tools = run("nix", "build", "--impure", "--no-link", "--print-out-paths", "--expr",
                    'let flake = builtins.getFlake (toString ./.); '
                    'pkgs = import flake.inputs.nixpkgs { system = "x86_64-linux"; }; '
                    'in pkgs.tesseract')
        args.tesseract = Path(tools) / "bin/tesseract"
    args.tesseract = Path(args.tesseract).resolve(strict=True)
    if not args.no_build:
        build_env = os.environ.copy()
        if args.settings_failures or args.desk2_failures:
            build_env["KANTO_BUILD_SETTINGS_FAILURE_CAPTURE"] = "1"
        if args.advanced_alerts:
            build_env["KANTO_BUILD_DESKTOP_FAILURE_CAPTURE"] = "1"
        subprocess.run(["cargo", "build", "--locked", "-p", "kanto-desktop-native"],
                       cwd=root, env=build_env, check=True, timeout=2400)
        if args.daemon is None:
            package = subprocess.run(["bash", "scripts/package-daemon.sh"], cwd=root,
                                     check=True, stdout=subprocess.PIPE, text=True, timeout=1800)
            directory = Path(package.stdout.strip())
            link = root / "target/gpui-daemon"
            if link.is_symlink():
                link.unlink()
            link.symlink_to(directory, target_is_directory=True)
    args.app = args.app.resolve(strict=True)
    args.daemon = (args.daemon or root / "target/gpui-daemon/kanto-daemon").resolve(strict=True)
    args.output = args.output.resolve()
    args.output.mkdir(parents=True, exist_ok=True)
    names = {"unmatched.png", "01-chat.png", "02-palette.png", "06-project-menu.png",
             "06-project-choice-failure.png",
             "07-access-menu.png", "03-ctrl-space.png", "04-model-picker.png",
             "04-agent-picker.png", "04-effort-picker.png",
             "05-panel-empty.png", "09-dashboard.png", "10-scheduled.png"}
    names.update(f"panel-{name}.png" for name in ("browser", "browser-failure", "browser-failure-narrow",
                                                   "browser-closed",
                                                   "terminal", "terminal-running", "terminal-restart-failure",
                                                   "terminal-input-refused",
                                                   "editor", "editor-open-failure", "editor-open",
                                                   "editor-save-conflict", "subagents"))
    names.update(f"t-{name}.png" for name in ("tools-minimal", "tools-compressed", "tools-full", "tools-full-top", "tools-edit",
                                              "thinking-compressed", "codemode-script",
                                              "codemode-script-open"))
    names.update(("settings-chat.png", "settings-agents-editor.png", "settings-models-code-mode.png",
                  "settings-appearance-picker-hover.png", "settings-appearance-open-rejected.png",
                  "settings-appearance-with-image.png", "settings-appearance-opacity-rejected.png"))
    names.update(f"settings-{slug}-write-rejected.png" for slug in ("general", "chat", "notifications"))
    names.update(f"settings-{name}-rejected.png" for name in (
        "agents-add", "agents-save", "agents-duplicate", "models-code-mode",
        "bot-save", "bot-remove"))
    names.update(("settings-media-save-rejected.png", "settings-editor-save-rejected.png",
                  "settings-editor-language.png", "settings-editor-trust-rejected.png",
                  "settings-memory-mode-rejected.png", "settings-memory-budget-rejected.png",
                  "settings-memory-saved.png", "settings-memory-export-rejected.png"))
    names.update(f"settings-network-{name}.png" for name in (
        "proxy", "proxy-password", "proxy-save-rejected",
        "proxy-save-conflict", "save-rejected", "save-conflict", "read-rejected"))
    names.update(("settings-bot-detail.png", "settings-bot-detail-secrets.png",
                  "settings-general-startup-machine.png"))
    names.add("chat-tool-view-save-rejected.png")
    names.update(("activity-folded.png", "activity-open.png", "activity-live.png",
                  "sidebar-tabs-working.png", "sidebar-chat-unread.png", "sidebar-tabs-seen.png",
                  "sidebar-tabs-several-states.png"))
    names.update(("05-failed-turn-row.png", "10-retry-line-1.png", "13-retries-failed-row.png",
                  "14-usage-limit-row.png", "15-usage-limit-resume-on.png",
                  "16-use-another-account-empty.png", "16-use-another-account-menu.png",
                  "18-resumed-on-other-account.png"))
    names.update(("transcript-latest.png", "new-divider.png", "new-divider-reopened.png"))
    names.update(("composer-saved.png", "composer-advanced.png", "composer-advanced-save.png"))
    names.update(("composer-advanced-output-format.png", "composer-advanced-model-changed.png"))
    names.add("composer-recall-up.png")
    names.update(("23-paste-chip.png", "24-paste-peek.png", "24-paste-expanded.png",
                  "25-remove-chip.png", "26-recall-up.png", "26-recall-mentions.png",
                  "29-sent-with-chips.png", "24-paste-peek-short.png"))
    names.update(("19-mention-menu.png", "20-mention-lines.png", "21-mention-agent.png",
                  "22-chips-in-draft.png", "mentions-backspace-after.png", "mentions-shortcuts.png",
                  "19-mention-menu-short.png"))
    names.update(("27-quote-button.png", "27-quote-no-selection.png", "28-quote-chip-note.png",
                  "28-quote-chip-empty-note.png", "28-quote-shortcut.png",
                  "settings-add-to-chat.png"))
    names.update(("30-terminal-add-to-chat.png", "31-terminal-chip-in-composer.png",
                  "32-editor-add-to-chat.png", "33-editor-chip-in-composer.png",
                  "34-sent-editor-terminal-chips.png", "34-sent-editor-only.png",
                  "terminal-before-editor.png"))
    names.update(("agent-face-question.png", "agent-faces-workers.png",
                  "agent-faces-spawned.png", "agent-faces-dashboard.png"))
    names.update(("subagent-bar-3-one-done.png", "subagent-bar-open.png",
                  "subagent-bar-armed.png", "subagent-bar-talking.png", "subagent-bar-1024.png"))
    names.add("transcript-latest.png")
    names.update(("settings-bot-project-menu.png", "settings-bot-new-2.png", "settings-bot-project-granted.png", "settings-bot-project-all.png", "settings-bot-project-chosen.png", "settings-bot-new.png", "settings-bot-network-focus.png", "settings-bot-disk-focus.png"))
    names.update(f"settings-{slug}.png" for slug, _ in SETTINGS)
    names.update(f"settings-providers-{name}.png" for name in
                 ("add-provider", "add-method", "switch-rejected", "detail-rejected", "key", "key-rejected", "sign-in-link", "sign-in-ended"))
    names.update(f"settings-models-{name}.png" for name in ("default-rejected", "pool-rejected"))
    names.update(f"settings-browser-{name}.png" for name in (
        "profiles", "add-profile", "add-rejected", "profile-added", "edit-profile", "profile-renamed",
        "default-profile", "agent-picker", "agent-profile", "agent-access", "delete-profile", "profile-deleted"))
    names.update(("browser-add-to-chat.png", "browser-quote-in-composer.png"))
    names.update(f"failed-turn-{name}.png" for name in ("try-again", "retry-rejected", "retry-accepted"))
    names.update(f"settings-shortcuts-leader-{name}.png" for name in ("editor", "rejected", "saved", "menu"))
    names.update(f"settings-shortcuts-{name}.png" for name in
                 ("add", "commands", "commands-filtered", "command-picked", "built-in"))
    for name in names:
        (args.output / name).unlink(missing_ok=True)
    # Keep socket paths short and private, independently of the builder workspace path.
    signal.signal(signal.SIGTERM, interrupt_capture)
    with tempfile.TemporaryDirectory(prefix="kanto-gpui-") as directory:
        try:
            capture(args, Path(directory))
        except CaptureInterrupted:
            raise SystemExit("Couldn't finish the capture recipe. Try again.") from None


if __name__ == "__main__":
    main()

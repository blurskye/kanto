#!/usr/bin/env python3
"""Verify that GPUI and Chromium draw the same page and receive the same scroll input."""

import json
from math import isclose
from pathlib import Path
import sys


def read_run(folder):
    report = json.loads((folder / "report.json").read_text())
    trace = (folder / "input-trace.jsonl").read_text().splitlines()
    events = []
    for line in trace:
        row = json.loads(line)
        event = row.get("received") or {}
        if event.get("kind") == "wheel":
            events.append((row["at"], event))
    loads = {load["name"]: load for load in report["loads"] if "60 Hz input" in load["name"]}
    return report, loads, events


def input_totals(load, events):
    start, stop = load["input_window_us"]
    # The last device messages may still be in flight when the input sender stops.
    # The next workload starts after at least 800 ms of settling.
    received = [event for at, event in events if start <= at < stop + 500_000]
    return len(received), sum(event["dx"] for event in received), sum(event["dy"] for event in received), {
        event["notch"] for event in received
    }


def check(app_folder, web_folder):
    app, app_loads, app_events = read_run(app_folder)
    web, web_loads, web_events = read_run(web_folder)
    if app["client"] != "app" or web["client"] != "web":
        raise ValueError("Expected a GPUI and a Chromium report")
    if len(app_loads) != 4 or app_loads.keys() != web_loads.keys():
        raise ValueError("Both clients must report the four paired scroll workloads")

    passed = True
    for name, native in app_loads.items():
        browser = web_loads[name]
        view = native["fixture_viewport"]
        frames = native["stream_frame_sizes"]
        geometry_ok = bool(view and frames and view == browser["fixture_viewport"]
                           and frames == browser["stream_frame_sizes"])
        measured = bool(native["pictures_per_second"] and browser["pictures_per_second"]
                        and native["shown"] and browser["shown"])
        sent_ok = (native["sent"] == browser["sent"]
                   and all(isclose(load["input_hz"] or 0, 60, abs_tol=1)
                           for load in (native, browser)))
        app_input = input_totals(native, app_events)
        web_input = input_totals(browser, web_events)
        # Chromium may merge successive touchpad deltas. Compare movement rather than the
        # number of delivered browser events, and require that the wheel mode matches.
        input_ok = (bool(app_input[0] and web_input[0]) and app_input[3] == web_input[3]
                    and isclose(app_input[1], web_input[1], abs_tol=0.1)
                    and isclose(app_input[2], web_input[2], abs_tol=0.1))
        matched = geometry_ok and measured and sent_ok and input_ok
        passed &= matched
        detail = (f"{'Matched' if matched else 'Not matched'}: {name}; "
                  f"GPUI viewport {view}, frames {frames}, input Hz {native['input_hz']}; "
                  f"web viewport {browser['fixture_viewport']}, frames {browser['stream_frame_sizes']}, "
                  f"input Hz {browser['input_hz']}; "
                  f"received (events, dx, dy, notches) GPUI {app_input}, web {web_input}; "
                  f"draws/s GPUI {native['pictures_per_second']}, web {browser['pictures_per_second']}")
        print("::notice title=Hosted UI matched-workload check::" + detail.replace("%", "%25"))
    return passed


if __name__ == "__main__":
    try:
        sys.exit(0 if check(*map(Path, sys.argv[1:])) else 1)
    except (OSError, ValueError, KeyError, TypeError) as error:
        sys.exit(f"No paired viewport/input measurement: {error}")

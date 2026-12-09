#!/usr/bin/env python3
"""Compare streaming stages for the same no-input Firefox playback workload."""

import json
import math
import statistics
import sys
from pathlib import Path


def load(path):
    return json.loads(path.read_text(encoding="utf-8"))


def lines(path):
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]


def milliseconds(values):
    values = sorted(value / 1000 for value in values if value >= 0)
    if not values:
        return "—"
    p95 = values[math.ceil(len(values) * 0.95) - 1]
    return f"{statistics.median(values):.1f}/{p95:.1f}"


def gaps(stamps):
    stamps = sorted(set(stamps))
    return [right - left for left, right in zip(stamps, stamps[1:])]


def stage(pictures, start, end):
    return milliseconds(
        row[end] - row[start] for row in pictures
        if isinstance(row.get(start), int) and isinstance(row.get(end), int)
    )


def report(path):
    if not (path / "report.json").is_file():
        log = path / "harness.log"
        detail = log.read_text(errors="replace").splitlines()[-1] if log.is_file() else "no harness output"
        raise ValueError(f"playback did not start: {detail}")
    outcome = load(path / "report.json")
    if outcome.get("failures"):
        raise ValueError(f"playback checks failed: {outcome['failures']}")
    window = load(path / "playback-window.json")
    if not (outcome.get("encoder") or {}).get("hardware") is False:
        raise ValueError("Firefox software encoding was not verified")
    start, stop = window["from"], window["to"]
    seconds = (stop - start) / 1e6
    observed = [
        row for row in lines(path / "pictures.jsonl")
        if isinstance(row["captured"], int) and start <= row["captured"] < stop
    ]
    trace_name = "app-trace.jsonl" if outcome["client"] == "app" else "web-trace.jsonl"
    trace = lines(path / trace_name)
    clock = window["wall_offset"] if any(row.get("clock") == "wall" for row in trace) else 0
    draws = {}
    for entry in trace:
        row = entry.get("picture", {})
        captured = row.get("captured")
        if not isinstance(captured, int) or not start <= captured < stop:
            continue
        aligned = dict(row)
        for field in ("received", "decoded", "taken", "drawn"):
            if isinstance(aligned.get(field), int):
                aligned[field] -= clock
        if isinstance(aligned.get("drawn"), int):
            draws.setdefault(captured, aligned)
    pictures = list(draws.values())
    sizes = set(tuple(row["size"]) for row in observed)
    if not observed or not pictures or not sizes or not window["scroll_y"]:
        raise ValueError("missing captured/drawn pictures or scroll position")
    if max(window["scroll_y"]) - min(window["scroll_y"]) > 0.1:
        raise ValueError("the page moved during the no-input sample")
    if any(start <= row["input"]["sent"] - clock < stop
           for row in trace if isinstance(row.get("input", {}).get("sent"), int)):
        raise ValueError("viewer received input during the playback sample")

    viewport = (window["width"], window["height"], window["dpr"], tuple(sorted(sizes)))
    encoder = outcome["encoder"]["name"]
    skips = sum(row.get("skipped") or 0 for row in pictures)
    summary = [
        f"viewport/frames {viewport}; encoder {encoder}; decoder {(outcome.get('decoder') or {}).get('name')}",
        f"stream parts {window['received'] / seconds:.1f}/s; observer captures {len(observed) / seconds:.1f}/s; "
        f"client draws {len(pictures) / seconds:.1f}/s; gaps/lost parts {window['gap_events']}/{window['gap_missed']}; "
        f"client skipped {skips}",
        f"p50/p95 ms: capture gaps {milliseconds(gaps(row['captured'] for row in observed))}; "
        f"encode {stage(observed, 'captured', 'encoded')}; relay {stage(observed, 'encoded', 'relayed')}; "
        f"transport {stage(pictures, 'relayed', 'received')}; decode {stage(pictures, 'received', 'decoded')}; "
        f"decoded to taken {stage(pictures, 'decoded', 'taken')}; taken to draw {stage(pictures, 'taken', 'drawn')}; "
        f"capture to draw {stage(pictures, 'captured', 'drawn')}; "
        f"draw gaps {milliseconds(gaps(row['drawn'] for row in pictures))}",
    ]
    for role in window["cpu"]["roles"]:
        if role["role"] in ("app", "web", "web-renderer", "web-gpu", "engine", "engine-content", "tool"):
            threads = ", ".join(f"{thread['name']} {thread['percent']:.1f}" for thread in role["threads"][:5])
            summary.append(f"{role['role']} CPU {role['percent']:.1f}%: {threads}")
    return viewport, encoder, summary


def main():
    root = Path(sys.argv[1])
    keys = set()
    errors = []
    for label in sys.argv[2:]:
        try:
            viewport, encoder, summary = report(root / label)
        except (KeyError, OSError, TypeError, ValueError) as error:
            errors.append(f"{label}: {error}")
            continue
        keys.add((viewport, encoder))
        detail = "\n".join(summary).replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")
        print(f"::notice title={label} live playback::{detail}")
    if len(keys) > 1:
        errors.append("Cannot compare: playback viewport, frame size, DPR or encode path differed")
    for error in errors:
        print(f"::error::{error}")
    return bool(errors)


if __name__ == "__main__":
    sys.exit(main())

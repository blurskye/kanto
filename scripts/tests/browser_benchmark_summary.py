#!/usr/bin/env python3
"""Summarize the hosted benchmark without treating decoded frames as UI draws."""

import json
import sys
from pathlib import Path


def number(value):
    return "—" if value is None else f"{value:.1f}"


def main():
    root, summary = map(Path, sys.argv[1:])
    lines = ["GitHub-hosted benchmark. Renderer and codec details are in the artifacts.", ""]
    complete = True
    for mode in ("auto", "software"):
        path = root / mode / "report.json"
        if not path.is_file():
            lines.append(f"- **{mode}:** no benchmark report.")
            complete = False
            continue
        data = json.loads(path.read_text())
        loads = [load for load in data.get("loads", []) if "60 Hz input" in load["name"]]
        decoder = data.get("decoder") or {}
        encoder = data.get("encoder") or {}
        failures = data.get("failures", [])
        lines += [
            f"#### {mode}: {data['client']}",
            f"Encoder: {encoder.get('name', 'unknown')}; decoder: {decoder.get('name', 'unknown')}.",
            f"Failed checks or budgets: {len(failures)} (see the report).",
            "",
            "| Workload | Input Hz | Input-to-picture p50 / p95 (ms) | Picture rate (Hz) | Frame gap p95 / max (ms) |",
            "|---|---:|---:|---:|---:|",
        ]
        for load in loads:
            gap = load.get("frame_interval_ms") or {}
            lines.append(
                f"| {load['name']} | {number(load.get('input_hz'))} | "
                f"{number(load.get('p50_ms'))} / {number(load.get('p95_ms'))} | "
                f"{number(load.get('pictures_per_second'))} | "
                f"{number(gap.get('p95'))} / {number(gap.get('max'))} |"
            )
        if len(loads) != 4 or any(not load.get("shown") for load in loads):
            complete = False
            lines.append("\nMissing measurements in the four wheel/touchpad workloads.")
        lines.append("")
    with summary.open("a", encoding="utf-8") as out:
        out.write("\n".join(lines) + "\n")
    return 0 if complete else 1


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
"""Summarize the hosted benchmark without treating decoded frames as UI draws."""

import json
import sys
from pathlib import Path


def number(value):
    return "—" if value is None else f"{value:.1f}"


def main():
    root, summary = map(Path, sys.argv[1:3])
    modes = sys.argv[3:] or ("auto", "software")
    lines = ["GitHub-hosted benchmark. Renderer and codec details are in the artifacts.", ""]
    complete = True
    workloads = {}
    for mode in modes:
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
            "| Workload | Viewport (CSS px) | Input Hz | Input-to-picture p50 / p95 (ms) | Picture rate (Hz) | Frame gap p95 / max (ms) | Skipped |",
            "|---|---:|---:|---:|---:|---:|---:|",
        ]
        for load in loads:
            gap = load.get("frame_interval_ms") or {}
            viewport = load.get("fixture_viewport") or {}
            if viewport and load.get("stream_frame_sizes") and load.get("input_hz"):
                match_key = (viewport["width_css"], viewport["height_css"], viewport["dpr"],
                             tuple(map(tuple, load["stream_frame_sizes"])), load["sent"])
                workloads.setdefault(load["name"], set()).add(match_key)
            else:
                complete = False
            size = (f"{viewport['width_css']:g}×{viewport['height_css']:g} @{viewport['dpr']:g}"
                    if viewport else "—")
            lines.append(
                f"| {load['name']} | {size} | {number(load.get('input_hz'))} | "
                f"{number(load.get('p50_ms'))} / {number(load.get('p95_ms'))} | "
                f"{number(load.get('pictures_per_second'))} | "
                f"{number(gap.get('p95'))} / {number(gap.get('max'))} | "
                f"{load['skipped'] if load.get('skipped') is not None else '—'} |"
            )
        if len(loads) != 4 or any(not load.get("shown") or not load.get("pictures_per_second")
                                  for load in loads):
            complete = False
            lines.append("\nMissing measurements in the four wheel/touchpad workloads.")
        lines.append("")
    for workload, configurations in workloads.items():
        if len(configurations) > 1:
            complete = False
            lines.append(f"- **{workload}:** viewport, stream size, or input count differs between runs; "
                         "raw timing is not a matched comparison.")
    with summary.open("a", encoding="utf-8") as out:
        out.write("\n".join(lines) + "\n")
    return 0 if complete else 1


if __name__ == "__main__":
    sys.exit(main())

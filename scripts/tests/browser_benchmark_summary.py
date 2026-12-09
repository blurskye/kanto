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
    viewports = {}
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
        copies = (data.get("copies") or {}).get("viewer") or {}
        lines += [
            f"#### {mode}: {data['client']}",
            f"Encoder: {encoder.get('name', 'unknown')}; decoder: {decoder.get('name', 'unknown')}.",
            f"Viewer picture path: {copies.get('path', 'unknown')}; CPU copies: {copies.get('cpu_copies', 'unknown')}.",
            f"Failed checks or budgets: {len(failures)} (see the report).",
            "",
            "| Workload | Viewport (CSS px) | Input Hz | Input-to-draw p50 / p95 (ms) | Stop lag (ms) | Draw / stream rate (Hz) | Draw gap p95 / max (ms) | Skipped | App CPU (% of one core) |",
            "|---|---:|---:|---:|---:|---:|---:|---:|---:|",
        ]
        for load in loads:
            gap = load.get("frame_interval_ms") or {}
            viewport = load.get("fixture_viewport") or {}
            if viewport:
                size_key = (viewport["width_css"], viewport["height_css"], viewport["dpr"])
                viewports.setdefault(load["name"], set()).add(size_key)
            else:
                complete = False
            size = (f"{viewport['width_css']:g}×{viewport['height_css']:g} @{viewport['dpr']:g}"
                    if viewport else "—")
            roles = (load.get("cpu") or {}).get("roles", [])
            app_cpu = next((role["percent"] for role in roles if role["role"] == "app"), None)
            lines.append(
                f"| {load['name']} | {size} | {number(load.get('input_hz'))} | "
                f"{number(load.get('p50_ms'))} / {number(load.get('p95_ms'))} | "
                f"{number(load.get('stop_lag_ms'))} | "
                f"{number(load.get('pictures_per_second'))} / {number(load.get('stream_pictures_per_second'))} | "
                f"{number(gap.get('p95'))} / {number(gap.get('max'))} | "
                f"{load['skipped'] if load.get('skipped') is not None else '—'} | "
                f"{number(app_cpu)} |"
            )
        if len(loads) != 4 or any(not load.get("shown") or not load.get("pictures_per_second")
                                  for load in loads):
            complete = False
            lines.append("\nMissing measurements in the four wheel/touchpad workloads.")
        lines.append("")
    for workload, sizes in viewports.items():
        if len(sizes) > 1:
            lines.append(f"- **{workload}:** viewport differs between runs; raw timing is not a matched comparison.")
            complete = False
    with summary.open("a", encoding="utf-8") as out:
        out.write("\n".join(lines) + "\n")
    return 0 if complete else 1


if __name__ == "__main__":
    sys.exit(main())

"""Apply the fixture's unchanged input budgets to actual Wayland presentation."""
import json
import math
import sys
from pathlib import Path

BUDGETS = {
    "fixture key -> letter": (30, 50),
    "fixture click -> :active": (30, 50),
    "fixture move -> :hover": (30, 50),
    "fixture wheel notch -> first moved picture": (50, 80),
    "fixture touchpad pan -> first moved picture": (50, 80),
    "fixture page takes the wheel: notch -> first moved picture": (50, 80),
}


def check(report):
    rows = {row["name"]: row for row in report["latencies"]}
    failed = False
    for name, (limit50, limit95) in BUDGETS.items():
        row = rows[name]
        presented = [
            sample
            for sample in row["sample_timestamps_us"]
            if sample["presented"] is not None
            and sample["drawn"] is not None
            and sample["presented"] >= sample["drawn"] >= sample["input"]
        ]
        duration = sorted((sample["presented"] - sample["input"]) / 1000 for sample in presented)
        exact = sum(sample["matching_capture"] == sample["gpui_capture"] for sample in presented)
        count = len(duration)
        if count:
            p50 = duration[math.ceil(0.5 * count) - 1]
            p95 = duration[math.ceil(0.95 * count) - 1]
            passed = count == row["sent"] and p50 <= limit50 and p95 <= limit95
            numbers = f"{p50:.2f}/{p95:.2f} ms"
        else:
            passed = False
            numbers = "no valid timestamps"
        print(f"{name}: {numbers}, {count}/{row['sent']} presented ({exact} exact); "
              f"budget {limit50}/{limit95} ms: {'pass' if passed else 'FAIL'}")
        failed = failed or not passed
    return int(failed)


if __name__ == "__main__":
    raise SystemExit(check(json.loads(Path(sys.argv[1]).read_text())))

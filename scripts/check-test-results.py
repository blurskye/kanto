#!/usr/bin/env python3
"""Require executed Rust tests in a successful Cargo log (not native acceptance)."""
from __future__ import annotations

import pathlib
import re
import sys

RESULT = re.compile(r"test result: (ok|FAILED)\. (\d+) passed; (\d+) failed;")


def check(text: str) -> int:
    results = RESULT.findall(text)
    if not results or any(status != "ok" or int(failed) for status, _, failed in results):
        raise ValueError("Missing or unsuccessful Rust test results.")
    passed = sum(int(count) for _, count, _ in results)
    if passed == 0:
        raise ValueError("No tests executed successfully; check the test filter and fixture features.")
    return passed


def main() -> int:
    if len(sys.argv) != 2:
        print("Usage: check-test-results.py CARGO_LOG", file=sys.stderr)
        return 2
    try:
        passed = check(pathlib.Path(sys.argv[1]).read_text())
    except (OSError, ValueError) as error:
        print(f"FAIL {error}", file=sys.stderr)
        return 1
    print(f"Verified {passed} executed Rust tests in this command's log.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

"""Compare the RustCapX CLI to independent calculations from the project's CSV fixtures.

Only Python's standard library and the built CLI are required. No tracing or hardware calls.
"""
import argparse
from bisect import bisect_right
import csv
from fractions import Fraction
import itertools
import json
import math
import os
from pathlib import Path
import statistics
import subprocess

ROOT = Path(__file__).resolve().parents[2]
FIXTURES = ROOT / "fixtures" / "synthetic" / "recordings"
CLOCKS = {"present": "MsBetweenPresents", "display": "MsBetweenDisplayChange"}
TARGETS = (60, 120, 165, 240, 360)


def r8(values, probability):
    """Hyndman and Fan's type 8, with one-based order statistics."""
    data = sorted(values)
    h = (len(data) + 1 / 3) * probability + 1 / 3
    if h <= 1:
        return data[0]
    if h >= len(data):
        return data[-1]
    i = math.floor(h)
    return data[i-1] + (data[i] - data[i-1]) * (h - i)


def slowest(values, share):
    """The slowest share of the values by rank, at least one. Durations that tie with P99 do not all count."""
    count = math.floor((len(values) + Fraction(1, 3)) * share + Fraction(1, 3))
    return sorted(values)[-max(count, 1):]


def intervals(rows, column):
    ms = []
    for row in rows:
        try:
            d = float(row[column])
        except (TypeError, ValueError):
            d = None
        if d is not None and 1e-6 <= d <= 86_400_000:
            ms.append(d)
        elif column == CLOCKS["present"]:
            ms.append(None)
    return ms


def expected(ms):
    fps = [1000 / d for d in ms]
    p99, p999 = r8(ms, .99), r8(ms, .999)
    return {
        "valid": len(ms),
        "avg_fps": 1000 / statistics.fmean(ms), "mean_ms": statistics.fmean(ms),
        "min_ms": min(ms), "max_ms": max(ms),
        "p1_fps": r8(fps, .01), "p01_fps": r8(fps, .001),
        "p99_ms": p99, "p999_ms": p999,
        "stddev_ms": statistics.stdev(ms) if len(ms) > 1 else 0,
        "low1_fps": 1000 / statistics.fmean(slowest(ms, Fraction(1, 100))),
        "low01_fps": 1000 / statistics.fmean(slowest(ms, Fraction(1, 1000))),
    }


def pacing(series, target):
    # The instrument can round either endpoint to a microsecond. Only classify
    # a miss outside that uncertainty. Keep the original elapsed durations.
    ms = [d for d in series if d is not None]
    period = 1000 / target
    def ns(duration):
        return math.floor(duration * 1_000_000 + 0.5)

    def late(duration):
        return duration is not None and ns(duration) - ns(period) > 1000

    streaks = [list(group) for is_late, group in itertools.groupby(series, late) if is_late]
    misses = list(filter(late, ms))
    late_ms = math.fsum(misses)
    steps = [abs(ns(b) - ns(a)) / 1e6 for a, b in itertools.pairwise(series)
             if a is not None and b is not None]
    bins = [0] * 5
    for step in steps:
        bins[bisect_right((2, 4, 8, 12), step)] += 1
    return {
        "valid": len(ms),
        "tolerance_ms": .001,
        "over.frames": len(misses),
        "over.ms": late_ms,
        "over.time_pct": late_ms / math.fsum(ms) * 100,
        "over.frames_pct": len(misses) / len(ms) * 100,
        "over_by_ten_pct.frames": sum(ns(d) - ns(period * 1.1) > 1000 for d in ms),
        "excess_ms": math.fsum(d - period for d in misses),
        "mean_absolute_error_ms": statistics.fmean(abs(d - period) for d in ms),
        "longest_over_frames": max(map(len, streaks), default=0),
        "longest_over_ms": max(map(math.fsum, streaks), default=0),
        "mean_step_ms": statistics.fmean(steps) if steps else None,
        "p99_step_ms": r8(steps, .99) if steps else None,
        "max_step_ms": max(steps, default=None),
        "step_counts": bins,
    }


def check_numbers(source, found, reference):
    for key, value in reference.items():
        actual = found
        for part in key.split("."):
            actual = actual[part]
        equal = (math.isclose(actual, value, abs_tol=1e-10, rel_tol=1e-11)
                 if isinstance(value, float) else actual == value)
        if not equal:
            raise AssertionError(f"{source} {key} {actual!r} vs expected {value!r}")
    return len(reference)


def verify(cli, fixtures=FIXTURES):
    files, frames, checks = 0, 0, 0
    for path in sorted(fixtures.glob("*.csv")):
        text = path.read_bytes().decode("cp1252")
        rows = list(csv.DictReader(line for line in text.splitlines() if not line.startswith("//")))
        if len({(r["Application"], r["ProcessID"], r["SwapChainAddress"]) for r in rows}) != 1:
            raise ValueError(f"{path.name} needs a separate oracle per stream")
        files += 1
        frames += len(rows)
        for timing, column in CLOCKS.items():
            series = intervals(rows, column)
            durations = [d for d in series if d is not None]
            metrics = expected(durations)
            metrics["missing"] = len(rows) - len(durations)
            for target in TARGETS:
                result = subprocess.run([cli, "analyze", path, "--timing", timing,
                                         "--pacing", str(target), "--json"],
                                        capture_output=True, check=True, timeout=30)
                report = json.loads(result.stdout)
                if "TimeInSeconds" not in rows[0]:
                    warnings = " ".join(report["warnings"]).lower()
                    if "no time column" not in warnings or "sum" not in warnings:
                        raise ValueError(f"{path.name} lost the warning about reconstructed timestamps")
                run, = report["runs"]
                source = f"{path.name} {timing} at {target}"
                # Check basic statistics once. Rechecking the same values at
                # five rates would inflate the number of independent checks.
                if target == TARGETS[0]:
                    checks += check_numbers(source, run["metrics"], metrics)
                checks += check_numbers(source, run["pacing"], pacing(series, target))
        print(f"{path.name} {len(rows)} rows OK")
    if not files:
        raise ValueError("No fixtures found")
    print(f"{files} files, {frames} frames, {checks} checks passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, default=ROOT / "target" / "debug" / ("rustcapx-cli.exe" if os.name == "nt" else "rustcapx-cli"))
    parser.add_argument("--fixtures", type=Path, default=FIXTURES,
                        help="Read CSVs in this directory instead of the bundled synthetic examples")
    args = parser.parse_args()
    verify(args.cli.resolve(), args.fixtures.resolve())

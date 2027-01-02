"""Generate and verify a pair of equal-FPS captures. Uses only Python and rustcapx-cli.

Run with --keep for a new folder under target/ that can be opened in RustCapX.
There are no clocks, delays, traces, external programs other than rustcapx-cli, or device
queries in the test. The data describes synthetic frames, never a real game.
"""
import argparse
import csv
import json
import math
import os
from pathlib import Path
import subprocess
import tempfile
from fractions import Fraction

ROOT = Path(__file__).resolve().parents[2]
TARGET = ROOT / "target"


def require(ok, message):
    if not ok:
        raise ValueError(message)


def write_trace(path, name, pair):
    with path.open("x", newline="", encoding="utf-8") as out:
        rows = csv.writer(out)
        rows.writerow(["Application", "ProcessID", "SwapChainAddress", "Runtime",
                       "TimeInSeconds", "MsBetweenPresents", "MsBetweenDisplayChange"])
        ms = 0
        for i in range(2000):
            interval = pair[i % 2]
            ms += interval
            rows.writerow([name, 7, "0x1", "Synthetic", f"{ms / 1000:.3f}", interval, interval])


def verify(cli, directory):
    def run(*args, success=True):
        r = subprocess.run([cli, *args], cwd=directory, capture_output=True, timeout=30)
        require(r.returncode == (0 if success else 1),
                f"{args} returned {r.returncode} {r.stderr.decode(errors='replace')}")
        return r.stdout

    def read(*args):
        return json.loads(run(*args, "--json"))

    sources = [("steady", [10, 10], 100, 0, 0), ("alternating", [6, 14], 1000/14, 8, 1000)]
    inputs = []
    for label, intervals, p1, change, misses in sources:
        path = directory / (label + ".csv")
        write_trace(path, "Synthetic-" + label + ".exe", intervals)
        before = path.read_bytes()
        output = label + ".json"
        inputs.append(output)
        run("import", path.name, "-o", output)
        run("import", output, "--archive", "-o", label + ".rustcapx.json")
        for file in [path.name, output, label + ".rustcapx.json"]:
            result, = read("analyze", file, "--pacing", "100")["runs"]
            stats, pacing = result["metrics"], result["pacing"]
            require(result["synthetic"] is True, f"Lost synthetic marker in {file}")
            require(stats["valid"] == 2000 and stats["avg_fps"] == 100, f"{file} average")
            require(math.isclose(stats["p1_fps"], p1), f"{file} first percentile")
            require(stats["stutter_count"] == 0, f"{file} stutter flag")
            require(pacing["mean_step_ms"] == change, f"{file} change")
            require(pacing["over"]["frames"] == misses, f"{file} late frames")
            require(pacing["excess_ms"] == 4 * misses, f"{file} excess")
        require(path.read_bytes() == before, "A source changed")
        print(f"{label}: 100 FPS, P1 {p1:.3f} FPS, mean change {change} ms, {misses} late frames")

    comparison = read("compare", *inputs, "--pacing", "100")["rows"]
    require(all(r["synthetic"] for r in comparison), "Comparison lost a synthetic marker")
    require(comparison[1]["change_pct"]["avg_fps"] == 0, "Average changed")
    require(comparison[1]["change_pct"]["p1_fps"] < -28, "P1 did not fall")
    require([r["pacing"]["mean_step_ms"] for r in comparison] == [0, 8], "Step mismatch")
    require([r["pacing"]["over"]["frames"] for r in comparison] == [0, 1000], "Late count mismatch")
    combined = "pacing-demo.json"
    run("merge", *inputs, "-o", combined)
    original = (directory / combined).read_bytes()
    run("merge", *inputs, "-o", combined, success=False)
    require((directory / combined).read_bytes() == original, "Output was overwritten")
    group = read("analyze", combined, "--pacing", "100")
    require([r["pacing"]["mean_step_ms"] for r in group["runs"]] == [0, 8], "Unexpected seam")
    for kind in ["html", "csv", "json"]:
        name = f"summary.{kind}"
        run("export", combined, "--format", kind, "-o", name)
        require(b"Synthetic-" not in (directory / name).read_bytes(), "Summary leaked labels")
        require(b"synthetic" in (directory / name).read_bytes().lower(), "Missing simulation marker")
    with (directory / "summary.csv").open(encoding="utf-8-sig", newline="") as out:
        require([r["Synthetic"] for r in csv.DictReader(out)] == ["true", "true"],
                "Summary lost synthetic marker")
    require(all(r["synthetic"] for r in json.loads((directory / "summary.json").read_bytes())["runs"]),
            "JSON lost synthetic marker")
    run("export", combined, "--format", "html", "--include-labels", "-o", "labelled.html")
    require(b"Synthetic-" in (directory / "labelled.html").read_bytes(), "Missing requested labels")
    print("CSV, compatible JSON, archive, comparison, merge, no-overwrite and summary checks passed")

    # The oracle uses exact rational nanoseconds, independent of the Rust clock.
    # No stall or catch-up occurs here. Periods should remain on the original grid.
    cap = "limiter.rustcapx.json"
    trial = read("pace", "--fps", "60000/1001", "--work-ms", "5,8", "--frames", "6000",
                 "--samples", "--output", cap)
    require(trial["mode"] == "simulation", "Timer probe used in a simulation")
    summary = trial["summary"]
    frames = trial["frames"]
    require(summary["samples"] == len(frames) == 6000, "Missing limiter samples")
    require(summary["skipped_slots"] == 0, "Dropped a deadline during light work")
    require(summary["short_intervals"] == 0 and summary["spacing_tolerance_ms"] == 0.001,
            "Counted fractional grid rounding as a shortened interval")
    require(summary["min_interval_ms"] == min(row["interval_ms"] for row in frames),
            "Shortest interval does not match raw samples")
    period = Fraction(1_000_000_000 * 1001, 60000)
    elapsed_ns = 0
    max_error_ns = 0
    for number, frame in enumerate(frames, 1):
        elapsed_ns += round(frame["interval_ms"] * 1_000_000)
        max_error_ns = max(max_error_ns, abs(elapsed_ns - number * period))
        require(frame["work_ms"] == (5 if number % 2 else 8), "Source pattern changed")
        require(abs(frame["wait_ms"] + frame["work_ms"] - frame["interval_ms"]) < 2e-6,
                "Work and sleep do not add up")
    require(max_error_ns <= 2, f"Clock drift exceeds two nanoseconds: {float(max_error_ns)}")
    require(math.isclose(summary["effective_fps"], 60000/1001, abs_tol=1e-7),
            "Fractional limiter rate mismatch")
    require(summary["policy"] == "cadence", "Default schedule changed")
    for policy, intervals in [("strict", [10, 25, 10, 10]), ("cadence", [10, 25, 5, 10]),
                              ("balanced", [10, 25, 10, 10])]:
        saved = policy + ".rustcapx.json"
        late = read("pace", "--fps", "100", "--work-ms", "4,25,4,4", "--samples",
                    "--policy", policy, "--output", saved)
        require(late["summary"]["policy"] == policy, f"Wrong policy for {policy}")
        require(late["summary"]["skipped_slots"] == 1, f"Missing skip in {policy}")
        require(late["summary"]["min_interval_ms"] == min(intervals)
                and late["summary"]["short_intervals"] == sum(t < 10 for t in intervals),
                f"Wrong minimum or catch-up count for {policy}")
        require([s["interval_ms"] for s in late["frames"]] == intervals,
                f"Unexpected release after a stall in {policy}")
        restored = read("analyze", saved)["runs"]
        require(math.isclose(restored[1]["metrics"]["avg_fps"], 4000 / sum(intervals)),
                f"Paced archive lost {policy} timing")
    strict = read("pace", "--fps", "60000/1001", "--work-ms", "5,8,33.4",
                  "--policy", "strict", "--frames", "300", "--samples")
    for row in strict["frames"]:
        ns = round(row["interval_ms"] * 1_000_000)
        require(ns == max(round(row["work_ms"] * 1_000_000), math.ceil(period)),
                "Strict fractional deadline rounded down")
    print("Cadence, balanced and strict stall recovery, archive timing and fractional minimum spacing passed")
    # Most releases at a limit last as long as P99. The 1% low still has to be the mean of the
    # slowest 60 of 6,000 frames, 30 of which are stalls.
    stalls = "stalls.rustcapx.json"
    late = read("pace", "--fps", "100", "--work-ms", ",".join(["4"] * 199 + ["25"]), "--frames", "6000",
                "--samples", "--output", stalls)
    slowest = sorted(frame["interval_ms"] for frame in late["frames"])[-60:]
    limited = read("analyze", stalls)["runs"][1]["metrics"]
    require(math.isclose(limited["low1_fps"], 60_000 / math.fsum(slowest)),
            "The 1% low counts more than the slowest frames")
    print(f"30 stalls at a limit of 100 FPS: average {limited['avg_fps']:.1f} FPS, 1% low {limited['low1_fps']:.1f} FPS")
    original = (directory / cap).read_bytes()
    run("pace", "--fps", "60", "--work-ms", "2", "--output", cap, success=False)
    require((directory / cap).read_bytes() == original, "Limiter replaced existing data")
    runs = read("analyze", cap)["runs"]
    require(len(runs) == 2 and all(r["metrics"]["valid"] == 6000 for r in runs),
            "Lost work or paced rows on reopening")
    require(math.isclose(runs[0]["metrics"]["avg_fps"], 1000/6.5) and
            math.isclose(runs[1]["metrics"]["avg_fps"], 60000/1001, abs_tol=1e-7),
            "Archived rates differ")
    measured = read("pace", "--fps", "50", "--capture", combined, "--column", "present",
                    "--run", "2", "--start", "2", "--frames", "2", "--samples")
    require([f["work_ms"] for f in measured["frames"]] == [14, 6], "Wrong workload selection")
    require([f["interval_ms"] for f in measured["frames"]] == [20, 20], "Missed 50 FPS target")
    run("pace", "--fps", "50", "--capture", combined, "--column", "gpu", success=False)
    print(f"6,000 simulated releases at 60000/1001 FPS, max phase error {float(max_error_ns):.3f} ns")
    print("Limiter archive, source selection, missing observations and no-overwrite checks passed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, default=TARGET / "debug" /
                        ("rustcapx-cli.exe" if os.name == "nt" else "rustcapx-cli"))
    parser.add_argument("--keep", action="store_true", help="Keep synthetic examples under target/")
    args = parser.parse_args()
    cli = args.cli.resolve(strict=True)
    TARGET.mkdir(exist_ok=True)
    if args.keep:
        folder = Path(tempfile.mkdtemp(prefix="pacing-demo-", dir=TARGET))
        verify(cli, folder)
        print(folder / "pacing-demo.json")
    else:
        with tempfile.TemporaryDirectory(prefix="pacing-check-", dir=TARGET) as folder:
            verify(cli, Path(folder))


if __name__ == "__main__":
    main()

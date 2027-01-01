"""Offline tests of qualify_windows.py with made-up recordings. None of them describes a game.

The scenarios run against a stand-in that answers like rustcapx-cli and, if rustcapx-cli is built, against the real
program too. Nothing is recorded, and no hardware, driver or other program is used.

  python -B rust/tools/test_qualify_windows.py              the stand-in and the debug build
  python -B rust/tools/test_qualify_windows.py --cli FILE   the stand-in and this rustcapx-cli
  python -B rust/tools/test_qualify_windows.py --example    write a synthetic pair to try the tool
"""
import argparse
from contextlib import redirect_stderr, redirect_stdout
import io
from itertools import pairwise
import json
import os
from pathlib import Path
import random
import re
import statistics
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest import mock

sys.dont_write_bytecode = True
import qualify_windows as qualify

SOURCES = qualify.ROOT / "rust" / "src"
FRAMEVIEW = qualify.ROOT / "fixtures" / "synthetic" / "recordings" / "SyntheticFrameView2x.csv"
# The performance counter 2.5 hours after the start of Windows, in ms.
EPOCH = 9_000_000.0
PID, CHAIN = 4711, "0x1F2E6D5C4B0"
# What PresentMon 2.6.1 prints with the options of a capture and without PC latency.
COLUMNS = (
    "Application,ProcessID,SwapChainAddress,PresentRuntime,SyncInterval,PresentFlags,"
    "VidPnSourceId,LayerIndex,AllowsTearing,PresentMode,FrameType,TimeInMs,"
    "MsBetweenSimulationStart,MsBetweenPresents,MsBetweenDisplayChange,MsInPresentAPI,"
    "MsRenderPresentLatency,MsUntilDisplayed,CPUStartQPCTimeInMs,MsBetweenAppStart,MsCPUBusy,"
    "MsCPUWait,MsGPULatency,MsGPUTime,MsGPUBusy,MsGPUWait,MsAnimationError,AnimationTime,"
    "MsFlipDelay,MsInstrumentedLatency,PresentId").split(",")


# ------------------------------------------------------------------------------------------------
# Made-up recordings. Every text that must not leak begins with the word private.
# ------------------------------------------------------------------------------------------------

def cadence(count, base=10.0, spread=1.5, seed=7):
    """Times of Present calls on the counter, with the uneven steps of a game."""
    steps = random.Random(seed)
    starts = [EPOCH]
    while len(starts) < count:
        starts.append(round(starts[-1] + base + steps.uniform(-spread, spread), 4))
    return starts


def intervals(starts, first=None):
    return [first, *(round(after - before, 4) for before, after in pairwise(starts))]


def recording(frames, details):
    """The archive format of rustcapx-cli."""
    return {
        "title": "private-title", "comment": "private-comment", "cpu": "private-cpu", "gpu": "",
        "created": "2026-12-30T04:00:00Z",
        "runs": [{
            "id": {"application": "private-game.exe", "pid": PID, "swap_chain": CHAIN},
            "runtime": "DXGI", "frames": frames, "sensors": [], "extras": {},
        }],
        "metadata": {"capture": details}, "warnings": [],
    }


def rows(data):
    return data["runs"][0]["frames"]


def native(starts):
    """What 'rustcapx-cli capture --native' keeps: when Present was called, how long that took, and nothing
    about the screen."""
    begin = starts[0] - 5
    frames = [{"time_s": round((start - begin) / 1000, 7), "present_ms": ms, "qpc_ms": start,
               "in_present_ms": 0.15, "sync_interval": 0}
              for start, ms in zip(starts, intervals(starts))]
    seconds = frames[-1]["time_s"]
    return recording(frames, {
        "source": "RustCapX (DXGI events)", "pid": PID, "duration_s": seconds,
        "covered_s": seconds, "end": "complete", "qpc_start": int(begin * 10_000),
        "qpc_frequency": 10_000_000, "events_lost": 0, "buffers_lost": 0, "loss_notices": 0,
        "results": "recorded", "results_unreadable": 0, "returns_without_start": 0,
        "swap_chains": 1,
    })


def as_d3d9(data, mixed=False):
    """Keep the same PID, address and timestamps across APIs to expose false matches."""
    details = data["metadata"]["capture"]
    run = data["runs"][0]
    if details["source"] != "PresentMon":
        source = "DXGI and D3D9" if mixed else "D3D9"
        details.update(source=f"RustCapX ({source} events)",
                       return_tracking={"DXGI": False, "D3D9": True})
        if mixed:
            details["swap_chains"] = 2
            legacy = json.loads(json.dumps(run))
            run["extras"]["presents_without_result"] = len(run["frames"])
            for frame in run["frames"]:
                frame["in_present_ms"] = None
            data["runs"].append(legacy)
            run = legacy
            run["id"]["swap_chain"] = "D3D9:" + CHAIN
    run["runtime"] = "D3D9"
    return data


def presentmon(starts, late=(0.0002, 0.002)):
    """The same calls as a PresentMon session sees them: stamped a moment later, and every row
    placed at the start of the CPU work, 4 ms before its call."""
    delay = random.Random(11)
    calls = [round(start + delay.uniform(*late), 4) for start in starts]
    origin = round(calls[0] - 4, 4)
    frames = []
    for call, ms in zip(calls, intervals(calls, 10.0)):
        begin = round(call - 4, 4)
        frames.append({
            "time_s": round((begin - origin) / 1000, 7), "present_ms": ms, "in_present_ms": 0.2,
            "display_ms": ms, "until_displayed_ms": 12.0, "cpu_busy_ms": 4.0, "gpu_busy_ms": 6.0,
            "qpc_ms": begin, "frame_type": "Application",
            "present_mode": "Hardware: Independent Flip",
        })
    seconds = frames[-1]["time_s"]
    return recording(frames, {
        "source": "PresentMon", "executable": "private-presentmon.exe", "pid": PID,
        "pc_latency": False, "duration_s": seconds, "covered_s": seconds, "end": "complete",
        "presentmon_exit_code": 0, "rows_outside": 3, "rows_foreign": 0, "rows_unreadable": 0,
        "events_lost": 0, "buffers_lost": 0,
    })


def labelled_generation(starts):
    """Frame generation that PresentMon labels: a second call 5 ms after each one. Its row shares
    the CPU start of the frame and has a busy time of 0, which stands for none."""
    calls = sorted([*starts, *(round(start + 5, 4) for start in starts)])
    data = presentmon(starts)
    pairs = []
    for frame in rows(data):
        pairs += [
            {**frame, "present_ms": round(frame["present_ms"] - 5, 4)},
            {**frame, "present_ms": 5.0, "cpu_busy_ms": 0.0, "gpu_busy_ms": 0.0,
             "frame_type": "Intel XeSS-FG"},
        ]
    data["runs"][0]["frames"] = pairs
    return native(calls), data


def unlabelled_generation(starts):
    """Frame generation that nobody labels: two calls 0.15 ms apart, both called Application."""
    calls = sorted([*starts, *(round(start + 0.15, 4) for start in starts)])
    data = presentmon(calls)
    for frame in rows(data)[1::2]:
        # The CPU work of the second call begins after the first one.
        frame["qpc_ms"] = round(frame["qpc_ms"] + 3.9, 4)
        frame["time_s"] = round(frame["time_s"] + 0.0039, 7)
        frame["cpu_busy_ms"] = 0.1
    return native(calls), data


def columns_of_presentmon(data, **fields):
    """Makes a recording look as if it had been imported from a table with these columns."""
    data["metadata"] = {"csv": {"layout": "PresentMon", "left_out": [], "fields": {
        "present_ms": "MsBetweenPresents", "time_s": "CPUStartQPCTimeInMs",
        "qpc_ms": "CPUStartQPCTimeInMs", **fields}}}
    return data


def table_of(data):
    """The rows as PresentMon prints them, with its zeros in front of an address."""
    lines = [",".join(COLUMNS)]
    for run in data["runs"]:
        name = run["id"]
        for frame in run["frames"]:
            cells = {
                "Application": name["application"], "ProcessID": str(name["pid"]),
                "SwapChainAddress": f"0x{int(name['swap_chain'], 16):016X}",
                "PresentRuntime": run["runtime"], "PresentMode": frame["present_mode"],
                "FrameType": frame["frame_type"],
            }
            for column, field in (("MsBetweenPresents", "present_ms"),
                                  ("MsBetweenDisplayChange", "display_ms"),
                                  ("MsInPresentAPI", "in_present_ms"),
                                  ("MsUntilDisplayed", "until_displayed_ms"),
                                  ("CPUStartQPCTimeInMs", "qpc_ms"),
                                  ("MsCPUBusy", "cpu_busy_ms"), ("MsGPUBusy", "gpu_busy_ms")):
                cells[column] = f"{frame[field]:.4f}"
            lines.append(",".join(cells.get(column, "NA") for column in COLUMNS))
    return "\n".join(lines) + "\n"


def leaves(value):
    """All values of a JSON document without their names."""
    if isinstance(value, dict):
        value = list(value.values())
    if not isinstance(value, list):
        return [value]
    return [leaf for entry in value for leaf in leaves(entry)]


# ------------------------------------------------------------------------------------------------
# The stand-in
# ------------------------------------------------------------------------------------------------

def measure(values):
    """The figures of rustcapx-cli for some intervals, None without a valid one."""
    valid = [ms for ms in values if qualify.is_interval(ms)]
    if not valid:
        return None

    def low(part):
        limit = qualify.r8(valid, 1 - part)
        return 1000 / statistics.fmean([ms for ms in valid if ms >= limit])

    rates = [1000 / ms for ms in valid]
    mean = statistics.fmean(valid)
    return {
        "valid": len(valid), "missing": len(values) - len(valid), "mean_ms": mean,
        "avg_fps": 1000 / mean, "p1_fps": qualify.r8(rates, 0.01),
        "p01_fps": qualify.r8(rates, 0.001), "low1_fps": low(0.01), "low01_fps": low(0.001),
        "p99_ms": qualify.r8(valid, 0.99), "p999_ms": qualify.r8(valid, 0.999),
        "min_ms": min(valid), "max_ms": max(valid),
        "stddev_ms": statistics.stdev(valid) if len(valid) > 1 else 0.0,
        "stutter_ms": 0.0, "stutter_count": 0, "stutter_pct": 0.0,
    }


def bursts(values):
    """Presents per burst as rustcapx-cli hints at them: a burst goes on below a tenth of the P90."""
    valid = [ms for ms in values if qualify.is_interval(ms)]
    if len(valid) < 8:
        return None
    limit = qualify.r8(valid, 0.9) / 10
    mean = len(valid) / sum(ms > limit for ms in valid)
    return mean if mean >= 1.5 else None


class StandIn:
    """Answers like rustcapx-cli, but only for archives. The rules can be tested with it without a build."""

    def __init__(self, program, work):
        self.sessions = {}

    def version(self):
        return "rustcapx-cli 0.0.0"

    def archive(self, role, source):
        self.sessions[role] = json.loads(source.read_text("utf-8"))
        return self.sessions[role]

    def analyze(self, role, number, timing, span=None):
        run = self.sessions[role]["runs"][number - 1]
        low, high = span or (float("-inf"), float("inf"))
        frames = [frame for frame in run["frames"] if low <= frame["time_s"] <= high]
        kinds = [qualify.origin(frame.get("frame_type")) for frame in run["frames"]]
        if timing == "application" and "generated" in kinds:
            own = [frame["time_s"] for frame in frames
                   if qualify.origin(frame.get("frame_type")) == "application"]
            values = [None, *(round((b - a) * 1e9) / 1e6 for a, b in pairwise(own))]
        else:
            timing = "display" if timing == "display" else "present"
            values = [frame.get(f"{timing}_ms") for frame in frames]
        result = {"run": number, "frames": len(frames), "timing": timing,
                  "metrics": measure(values)}
        burst = bursts([frame.get("present_ms") for frame in frames])
        if burst:
            result["presentation_pattern"] = {
                "generated_labels": kinds.count("generated"), "peak_reported_multiplier": None,
                "estimated_presents_per_burst": burst}
        if span is None:
            result["sensors"] = []
            for track in run["sensors"]:
                known = [sample["value"] is not None for sample in track["samples"]]
                if any(known):
                    result["sensors"].append({
                        "key": track["key"], "name": track["name"], "kind": track["kind"],
                        "valid": sum(known), "missing": len(known) - sum(known),
                        "coverage": sum(known) / len(known), "longest_gap_s": 0.0})
        return result


# ------------------------------------------------------------------------------------------------
# Scenarios
# ------------------------------------------------------------------------------------------------

class Scenarios:
    """What a user can hand to the tool. The classes below run all of it with one rustcapx-cli each."""

    connect = None
    # Match the checkout's Cargo target directory in isolated verification builds.
    cli = Path(os.environ.get("CARGO_TARGET_DIR", qualify.TARGET)).resolve() / "debug" / (
        "rustcapx-cli.exe" if os.name == "nt" else "rustcapx-cli")

    def setUp(self):
        target = qualify.TARGET
        target.mkdir(exist_ok=True)
        folder = tempfile.TemporaryDirectory(prefix="windows-evidence-test-", dir=target)
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        # The tool puts its copies here too, so that a forgotten one is found.
        patch = mock.patch.object(qualify, "TARGET", self.folder)
        patch.start()
        self.addCleanup(patch.stop)

    def write(self, name, data):
        path = self.folder / name
        path.write_text(data if isinstance(data, str) else json.dumps(data), encoding="utf-8")
        return path

    def call(self, *arguments, code=0):
        out, err = io.StringIO(), io.StringIO()
        with redirect_stdout(out), redirect_stderr(err):
            status = qualify.main([*map(str, arguments), "--cli", str(self.cli)],
                                  connect=self.connect)
        self.assertEqual(status, code, err.getvalue() or out.getvalue())
        return out.getvalue(), err.getvalue()

    def inputs(self, **files):
        """The options for some recordings: archives, the text of a table or a path."""
        arguments = []
        for role, data in files.items():
            if isinstance(data, (dict, str)):
                suffix = "csv" if isinstance(data, str) else "json"
                data = self.write(f"private-{role}.{suffix}", data)
            if data is not None:
                arguments += [f"--{role}", data]
        return arguments

    def report(self, first=None, second=None, *options, code=0):
        """The report about a native and a PresentMon recording, for programs and for people."""
        output = self.folder / "report.json"
        output.unlink(missing_ok=True)
        arguments = self.inputs(native=first, presentmon=second)
        text, _ = self.call(*arguments, *options, "--output", output, code=code)
        return json.loads(output.read_bytes()), text

    def refused(self, first=None, second=None, *options):
        """Why there is no report. The reason never has a name from the files."""
        text, error = self.call(*self.inputs(native=first, presentmon=second), *options, code=1)
        self.assertEqual(text, "")
        self.assertNotIn("private", error)
        return error

    def assert_check(self, report, status, part):
        found = [check["status"] for check in report["checks"] if part in check["text"]]
        self.assertEqual(found, [status], f"{part}: {report['checks']}")

    # Two recordings of the same calls

    def test_the_same_calls_are_paired_and_agree(self):
        starts = cadence(1200)
        report, text = self.report(native(starts), presentmon(starts), "--origin", "recorded")
        comparison, facts = report["comparison"], report["comparison"]["pairing"]
        self.assertEqual((comparison["kind"], comparison["basis"]), ("paired", "common_window"))
        self.assertEqual(set(comparison["identity"].values()), {"same"})
        counts = ("native_presents", "presentmon_rows", "matched", "presentmon_rows_without_start")
        self.assertEqual([facts[name] for name in counts], [1200, 1200, 1200, 0])
        # PresentMon stamps the CPU start 4 ms earlier, which must not be taken for the call.
        for name in ("start_offset_ms", "interval_difference_ms"):
            self.assertLess(facts[name]["max_abs"], 0.0025, name)
        self.assertGreater(facts["start_offset_ms"]["median"], 0)
        found = facts["time_in_present_difference_ms"]
        self.assertEqual((found["count"], found["median"]), (1200, 0.05))
        self.assertFalse(facts["identical_starts"])

        conclusion = report["conclusion"]
        self.assertEqual((conclusion["present_timing"], conclusion["unmet"]), ("agrees", []))
        self.assertTrue(conclusion["paired_evidence"])
        figures = {row["metric"]: row for row in comparison["present_figures"]}
        # The first native row has no interval, because nobody saw the call before it.
        self.assertEqual([figures["valid"][role] for role in qualify.ROLES], [1199, 1200])
        self.assertEqual(figures["valid"]["difference"], 1)
        self.assertLess(abs(figures["p99_ms"]["difference"]), 0.1)
        self.assertTrue(figures["p999_ms"]["enough_intervals"])

        # Not even the best result claims more than these files show.
        self.assertIs(report["claims_hardware_run"], False)
        self.assertIn(qualify.SCOPE, " ".join(text.split()))
        self.assertIn("Paired recordings. Present timing: agrees.", text)
        self.assertIn("PRESENTMON - NATIVE", text)

    def test_d3d9_native_label_clock_counts_and_warnings(self):
        starts = cadence(300)
        first = as_d3d9(native(starts))
        second = as_d3d9(presentmon(starts))
        result, text = self.report(first, second, "--origin", "recorded")
        data = result["captures"]["native"]
        self.assertEqual(data["source"]["recorder"], "native_d3d9")
        self.assertEqual(data["time"]["counter_marks"], "present_start")
        self.assertEqual(data["losses"]["intervals"], 0)
        self.assertEqual(data["calls"]["results"], "recorded")
        self.assertTrue(result["conclusion"]["paired_evidence"])
        self.assertIn("NATIVE D3D9", text)
        self.assertNotIn("DXGI", text)
        self.assertIn("--presentmon got", self.refused(None, first))
        first["runs"][0]["extras"].update(failed_presents=2, not_visible_presents=3)
        first["warnings"] = ["D3D9 refused Present calls with an error (2)",
                             "According to D3D9, frames were not visible (3 of 300)"]
        result, _ = self.report(first, second, "--origin", "recorded")
        self.assertEqual(result["captures"]["native"]["notes"],
                         {"calls_refused": 1, "calls_invisible": 1})
        self.assert_check(result, "attention", "D3D9 refused 2 calls")
        self.assert_check(result, "attention", "D3D9 called 3 frames invisible")
        self.assertFalse(result["conclusion"]["paired_evidence"])

    def test_mixed_native_stream_identity_and_per_runtime_returns(self):
        starts = cadence(300)
        first = as_d3d9(native(starts), mixed=True)
        second = as_d3d9(presentmon(starts))
        result, text = self.report(first, second, "--origin", "recorded")
        data = result["captures"]["native"]
        self.assertEqual(data["source"]["recorder"], "native_dxgi_d3d9")
        self.assertEqual(data["run"], {"number": 2, "of": 2, "chosen_by": "same_stream"})
        self.assertEqual(data["calls"]["results"], "recorded")
        self.assertEqual(result["comparison"]["kind"], "paired")
        self.assert_check(result, "attention", "Mixed DXGI and D3D9")
        self.assertIn("NATIVE D3D9", text)
        result, _ = self.report(first, presentmon(starts), "--origin", "recorded")
        data = result["captures"]["native"]
        self.assertEqual(data["run"]["number"], 1)
        self.assertEqual(data["calls"]["results"], "unavailable")
        self.assertIsNone(data["calls"]["invisible"])
        self.assertIn("usable_native_returns", result["conclusion"]["unmet"])
        # Without a per-runtime map, a session-wide success proves nothing here.
        first["metadata"]["capture"].pop("return_tracking")
        result, _ = self.report(first, second, "--origin", "recorded")
        self.assertIsNone(result["captures"]["native"]["calls"]["results"])
        self.assertFalse(result["conclusion"]["paired_evidence"])

    def test_d3d9_unknown_or_unanswered_results_never_borrow_a_session_success(self):
        first = as_d3d9(native(cadence(300)))
        details = first["metadata"]["capture"]
        run = first["runs"][0]
        for bad in (None, {}, {"D3D9": "true"}, {"DXGI": True}):
            details["return_tracking"] = bad
            self.assertIsNone(qualify.calls(first, run, "native_d3d9")["results"])
        details["return_tracking"] = {"D3D9": True}
        for frame in run["frames"]:
            frame["in_present_ms"] = None
        result = qualify.calls(first, run, "native_d3d9")
        self.assertEqual(result["results"], "missing")
        self.assertEqual(result["without_result"], 300)
        self.assertIsNone(result["invisible"])
        for omitted in ("calls_left_out", "calls_forgotten", "results_unreadable"):
            details[omitted] = 1
            self.assertEqual(qualify.losses(first, run, "native_d3d9")["status"], "reported")
            details.pop(omitted)

    def test_identical_address_and_timestamps_do_not_pair_across_runtimes(self):
        starts = cadence(300)
        first = native(starts)
        second = as_d3d9(presentmon(starts))
        result, _ = self.report(first, second, "--origin", "recorded")
        self.assertEqual(result["comparison"]["identity"]["runtime"], "different")
        self.assertEqual(result["comparison"]["kind"], "independent")
        self.assertIsNone(result["comparison"]["pairing"])
        self.assertFalse(result["conclusion"]["paired_evidence"])
        first["runs"][0]["runtime"] = "D3D9"
        self.assertIn("incompatible runtime", self.refused(first, second))
        for label in ("", "Other", "private-unknown"):
            second["runs"][0]["runtime"] = label
            result, _ = self.report(native(starts), second, "--origin", "recorded")
            self.assertFalse(result["conclusion"]["paired_evidence"])

    def test_only_the_common_window_is_compared(self):
        starts = cadence(2000)
        report, _ = self.report(native(starts[:1500]), presentmon(starts[500:]))
        comparison, facts = report["comparison"], report["comparison"]["pairing"]
        self.assertEqual([facts[name] for name in ("native_presents", "presentmon_rows",
                                                   "matched")], [1000, 1000, 1000])
        self.assertAlmostEqual(facts["overlap_s"], (starts[1499] - starts[500]) / 1000, places=4)
        # The same calls lie elsewhere on the axis of each file.
        self.assertGreater(facts["ranges_s"]["native"][0], 4)
        self.assertEqual(facts["ranges_s"]["presentmon"][0], 0)
        figures = {row["metric"]: row for row in comparison["present_figures"]}
        self.assertEqual([figures["valid"][role] for role in qualify.ROLES], [1000, 1000])
        for capture in report["captures"].values():
            self.assertEqual(capture["rows"]["total"], 1500)
        self.assertEqual(report["conclusion"]["present_timing"], "agrees")

    def test_calls_missing_on_one_side_are_no_agreement(self):
        starts = cadence(1200)
        data = presentmon(starts)
        del rows(data)[10::20]
        report, _ = self.report(native(starts), data, "--origin", "recorded")
        facts = report["comparison"]["pairing"]
        self.assertEqual((facts["matched"], facts["presentmon_share"]), (1140, 1))
        self.assertEqual(facts["native_share"], 0.95)
        self.assertEqual(report["conclusion"]["present_timing"], "differs")
        self.assertIn("agreeing_present_timing", report["conclusion"]["unmet"])
        self.assert_check(report, "attention", "Native Presents have no partner")
        self.assert_check(report, "attention", "The intervals do not add up")

    def test_other_intervals_of_the_same_calls_are_no_agreement(self):
        starts = cadence(1200)
        data = presentmon(starts)
        for frame in rows(data)[::20]:
            frame["present_ms"] += 0.5
        report, _ = self.report(native(starts), data)
        self.assertEqual(report["comparison"]["pairing"]["native_share"], 1)
        self.assertEqual(report["conclusion"]["present_timing"], "differs")
        self.assert_check(report, "attention", "differ by more than 0.1 ms")

    def test_calls_without_a_result_are_not_taken_for_successful_ones(self):
        starts = cadence(300)
        data = native(starts)
        data["metadata"]["capture"].pop("results")
        data["metadata"]["capture"].pop("returns_without_start")
        for frame in rows(data):
            frame["in_present_ms"] = None
        report, _ = self.report(data, presentmon(starts))
        self.assertEqual(report["captures"]["native"]["calls"], {
            "results": None, "refused_while_busy": None, "refused_with_error": None,
            "invisible": None, "without_result": None})
        self.assertIsNone(report["captures"]["native"]["losses"]["returns_without_start"])
        self.assertIsNone(report["comparison"]["pairing"]["time_in_present_difference_ms"])
        self.assertEqual(report["conclusion"]["present_timing"], "agrees")
        self.assert_check(report, "unknown", "calls that DXGI refused may count as frames")

    def test_refused_and_invisible_calls_are_counted(self):
        starts = cadence(300)
        data = native(starts)
        data["runs"][0]["extras"].update(still_drawing_presents=12, failed_presents=3,
                                         not_visible_presents=1500)
        report, text = self.report(data, presentmon(starts))
        self.assertEqual(report["captures"]["native"]["calls"], {
            "results": "recorded", "refused_while_busy": 12, "refused_with_error": 3,
            "invisible": 1500, "without_result": 0})
        self.assertIsNone(report["captures"]["presentmon"]["calls"])
        self.assert_check(report, "attention", "DXGI refused 3 calls")
        self.assert_check(report, "attention", "DXGI called 1,500 frames invisible")
        self.assertIn("Calls refused while busy", text)

    def test_a_short_window_gives_no_result(self):
        starts = cadence(60)
        report, text = self.report(native(starts), presentmon(starts), "--origin", "recorded")
        self.assertEqual(report["comparison"]["kind"], "paired")
        self.assertEqual(report["conclusion"]["present_timing"], "too_short")
        self.assertFalse(report["conclusion"]["paired_evidence"])
        enough = {row["metric"]: row["enough_intervals"]
                  for row in report["comparison"]["present_figures"]}
        self.assertEqual((enough["avg_fps"], enough["p99_ms"], enough["p999_ms"]),
                         (True, False, False))
        self.assertIn("p99 ms *", text)

    def test_equal_stamps_look_like_one_recording(self):
        starts = cadence(300)
        report, _ = self.report(native(starts), presentmon(starts, late=(0, 0)),
                                "--origin", "recorded")
        self.assertEqual(report["conclusion"]["present_timing"], "agrees")
        self.assertEqual(report["conclusion"]["unmet"], ["separate_trace_sessions"])
        self.assert_check(report, "attention", "one recording in two forms")

    # Two recordings that cannot confirm each other

    def test_equal_figures_of_separate_recordings_prove_nothing(self):
        starts = cadence(1200)
        report, text = self.report(native(starts), presentmon([at + 60_000 for at in starts]),
                                   "--origin", "recorded", "--same-scene")
        comparison = report["comparison"]
        self.assertEqual((comparison["kind"], comparison["reason"]), ("independent", "no_overlap"))
        self.assertAlmostEqual(comparison["counter_gap_s"], 48, delta=1)
        self.assertIsNone(comparison["pairing"])
        figures = {row["metric"]: row for row in comparison["present_figures"]}
        self.assertAlmostEqual(figures["avg_fps"]["native"], figures["avg_fps"]["presentmon"],
                               places=1)
        self.assertEqual({row["difference"] for row in figures.values()}, {None})
        self.assertEqual(report["conclusion"]["present_timing"], "not_assessed")
        self.assertEqual(report["conclusion"]["unmet"],
                         ["paired_recordings", "agreeing_present_timing"])
        self.assert_check(report, "unknown", "You declared the same scene")
        self.assertIn("NOT COMPARED", text)
        self.assertNotIn("PRESENTMON - NATIVE", text)

    def test_separate_recordings_say_what_differs(self):
        starts = cadence(1200)
        report, _ = self.report(native(starts), presentmon([at + 60_000 for at in starts[:700]]))
        self.assert_check(report, "attention", "Nobody declared")
        self.assert_check(report, "attention", "differ in length by more than 10%")
        self.assert_check(report, "attention", "Say with --origin")

    def test_another_process_at_the_same_time_is_not_paired(self):
        starts = cadence(400)
        for field, value in (("pid", 99), ("pid", 0), ("swap_chain", "0xC"), ("swap_chain", "")):
            other = presentmon(starts)
            other["runs"][0]["id"][field] = value
            with self.subTest(field=field, value=value):
                comparison = self.report(native(starts), other)[0]["comparison"]
                self.assertEqual((comparison["kind"], comparison["reason"]),
                                 ("independent", "overlap_without_same_stream"))
                name = "process" if field == "pid" else field
                state = "different" if value in (99, "0xC") else "unknown"
                self.assertEqual(comparison["identity"][name], state)
                self.assertIsNone(comparison["pairing"])

    def test_another_application_is_not_even_shown_beside(self):
        starts = cadence(400)
        other = presentmon([at + 60_000 for at in starts])
        other["runs"][0]["id"]["application"] = "private-other.exe"
        report, text = self.report(native(starts), other, "--same-scene")
        self.assertEqual(report["comparison"]["kind"], "mismatched")
        self.assertEqual(report["comparison"]["present_figures"], [])
        self.assert_check(report, "conflict", "different applications")
        self.assertNotIn("PRESENT TIMING", text)

    def test_calls_that_do_not_line_up_are_not_explained_away(self):
        starts = cadence(400)
        report, _ = self.report(native(starts), presentmon([at + 3 for at in starts]))
        comparison = report["comparison"]
        self.assertEqual((comparison["kind"], comparison["pairing"]["matched"]), ("unresolved", 0))
        self.assertIsNone(comparison["pairing"]["start_offset_ms"])
        self.assertEqual({row["difference"] for row in comparison["present_figures"]}, {None})
        self.assertEqual(report["conclusion"]["present_timing"], "not_assessed")
        self.assert_check(report, "conflict", "do not line up")

    def test_a_clock_that_does_not_say_what_it_marks_is_not_used(self):
        starts = cadence(400)
        rebased = columns_of_presentmon(presentmon(starts))
        origin = rows(rebased)[0]["qpc_ms"]
        for frame in rows(rebased):
            frame["qpc_ms"] = round(frame["qpc_ms"] - origin, 4)
        silent = presentmon(starts)
        for frame in rows(silent):
            frame["qpc_ms"] = None
        reexported = columns_of_presentmon(presentmon(starts), time_s="TimeInSeconds",
                                           qpc_ms="QPCTimeInMs")
        for data, marks, status in ((rebased, "rebased", "by_columns"),
                                    (silent, "absent", "confirmed"),
                                    (reexported, "unknown", "declared")):
            with self.subTest(marks=marks):
                report, _ = self.report(native(starts), data)
                capture = report["captures"]["presentmon"]
                self.assertEqual(capture["time"]["counter_marks"], marks)
                self.assertEqual(capture["time"]["rows_with_present_start"], 0)
                self.assertEqual(capture["source"]["status"], status)
                comparison = report["comparison"]
                self.assertEqual((comparison["kind"], comparison["reason"]),
                                 ("independent", "no_common_counter"))

    # Frame generation

    def test_labelled_frame_generation_is_compared_as_far_as_it_can_be(self):
        first, second = labelled_generation(cadence(300, base=20.0))
        report, _ = self.report(first, second, "--origin", "recorded")
        facts = report["comparison"]["pairing"]
        # The last generated call comes after the last one that PresentMon can place.
        counts = ("native_presents", "presentmon_rows", "matched", "presentmon_rows_without_start")
        self.assertEqual([facts[name] for name in counts], [599, 300, 300, 299])
        self.assertLess(facts["interval_difference_ms"]["max_abs"], 0.0025)
        self.assertEqual(report["conclusion"]["present_timing"], "partly_observable")
        self.assertFalse(report["conclusion"]["paired_evidence"])
        self.assert_check(report, "attention", "300 rows are labelled as generated")
        self.assert_check(report, "attention", "299 PresentMon rows do not tell")

        origin = report["captures"]["presentmon"]["origin"]
        self.assertEqual((origin["labels"]["application"], origin["labels"]["generated"]),
                         (300, 300))
        self.assertEqual(origin["application_timing"], "separated")
        self.assertAlmostEqual(origin["presents_per_application_frame"], 2, places=1)
        own = report["captures"]["presentmon"]["metrics"]["application"]
        self.assertAlmostEqual(own["mean_ms"], 20, delta=0.2)
        # The native recording has the same calls and cannot say which ones are generated.
        origin = report["captures"]["native"]["origin"]
        self.assertEqual(origin["application_timing"], "not_observable")
        self.assertEqual(origin["labels"]["unlabelled"], 600)
        self.assertIsNone(origin["presents_per_application_frame"])

    def test_unlabelled_frame_generation_stays_a_hint(self):
        first, second = unlabelled_generation(cadence(300, base=20.0))
        report, _ = self.report(first, second)
        facts = report["comparison"]["pairing"]
        # Calls 0.15 ms apart are nearer to each other than the limit and still find their own.
        self.assertEqual((facts["native_presents"], facts["matched"]), (600, 600))
        self.assertLess(facts["start_offset_ms"]["max_abs"], 0.0025)
        self.assertEqual(report["conclusion"]["present_timing"], "agrees")
        for role, capture in report["captures"].items():
            origin = capture["origin"]
            self.assertAlmostEqual(origin["presents_per_burst"], 2, places=1, msg=role)
            self.assertEqual(origin["labels"]["generated"], 0)
            self.assertIsNone(capture["metrics"]["application"], "Present timing is no substitute")
        self.assertEqual(origin["application_timing"], "not_separated")
        self.assert_check(report, "unknown", "No row is labelled as generated")

    # What a single file can show

    def test_one_recording_shows_what_it_can_and_cannot_tell(self):
        starts = cadence(400)
        report, text = self.report(native(starts))
        self.assertIsNone(report["captures"]["presentmon"])
        capture = report["captures"]["native"]
        states = {name: found["status"] for name, found in capture["channels"].items()}
        told = [states.pop(name) for name in ("present_interval", "time_in_present", "cpu_busy")]
        self.assertEqual(told, ["measured", "measured", "absent"])
        self.assertEqual(set(states.values()), {"not_observable"})
        self.assertIsNone(capture["metrics"]["display"])
        self.assertEqual((report["comparison"]["kind"], report["comparison"]["identity"]),
                         ("single", None))
        self.assertEqual(report["conclusion"]["present_timing"], "not_assessed")
        self.assertIn("One recording.", text)

        report, _ = self.report(None, presentmon(starts), "--origin", "synthetic")
        capture = report["captures"]["presentmon"]
        self.assertEqual(capture["channels"]["display_interval"],
                         {"status": "measured", "rows": 400})
        self.assertEqual(capture["channels"]["pc_latency"], {"status": "absent", "rows": 0})
        self.assertEqual(capture["metrics"]["display"]["valid"], 400)
        self.assert_check(report, "attention", "Synthetic input")

    def test_derived_intervals_and_losses_are_not_direct_paired_evidence(self):
        self.assertEqual(qualify.origin("AMD_AFMF"), "generated")
        self.assertTrue(qualify.derived_intervals(
            {"csv": {"fields": {"present_ms": "CPUStartTime + CPUBusy"}}}))
        self.assertFalse(qualify.derived_intervals(
            {"csv": {"fields": {"present_ms": "MsBetweenPresents"}}}))
        starts = cadence(1200)
        first, second = native(starts), presentmon(starts)
        second["metadata"]["capture"]["derived_intervals"] = True
        first["metadata"]["capture"]["events_lost"] = 1
        report, _ = self.report(first, second, "--origin", "recorded")
        self.assertEqual(report["captures"]["presentmon"]["channels"]["present_interval"]["status"],
                         "derived")
        self.assert_check(report, "attention", "were derived from CPU timing")
        self.assertIn("direct_present_intervals", report["conclusion"]["unmet"])
        self.assertIn("no_reported_loss", report["conclusion"]["unmet"])
        self.assertFalse(report["conclusion"]["paired_evidence"])

    def test_a_missing_value_is_not_a_zero(self):
        starts = cadence(1200)
        first, second = native(starts), presentmon(starts)
        first["metadata"]["capture"].update(events_lost=7, loss_notices=1, end="process exited")
        first["runs"][0]["extras"]["intervals_lost"] = 1
        rows(first)[600]["present_ms"] = None
        second["metadata"]["capture"].update(events_lost=None, buffers_lost=None)
        for frame in rows(second)[:300]:
            frame["display_ms"] = None
        report, text = self.report(first, second)
        self.assertEqual(report["captures"]["native"]["losses"], {
            "status": "reported", "events": 7, "buffers": 0, "notices": 1, "intervals": 1,
            "returns_without_start": 0, "unreadable_rows": None})
        self.assertEqual(report["captures"]["presentmon"]["losses"], {
            "status": "unknown", "events": None, "buffers": None, "notices": None,
            "intervals": None, "returns_without_start": None, "unreadable_rows": 0})
        self.assertEqual(report["captures"]["native"]["rows"]["missing_intervals"], 2)
        self.assertEqual(report["captures"]["presentmon"]["channels"]["display_interval"],
                         {"status": "partial", "rows": 900})
        self.assert_check(report, "attention", "were lost. Missing rows are not dropped frames")
        self.assert_check(report, "unknown", "does not say whether trace events were lost")
        self.assert_check(report, "attention", "ended early: process exited")
        self.assertIn("unknown, unknown", text)

    def test_a_recording_with_less_than_asked_for_is_noticed(self):
        starts = cadence(400)
        data = native(starts)
        data["metadata"]["capture"].update(duration_s=60.0, covered_s=60.0, end="private reason")
        report, text = self.report(data)
        self.assert_check(report, "attention", "of 60.0 recorded seconds")
        # A reason from a later rustcapx-cli is noticed as well, and not quoted.
        self.assertEqual(report["captures"]["native"]["time"]["end"], "another reason")
        self.assert_check(report, "attention", "ended early: another reason")
        self.assertNotIn("private", text)

    def test_sensors_are_listed_without_their_names(self):
        def track(name, kind, values):
            samples = [{"time_s": 1 + index / 2, "value": value}
                       for index, value in enumerate(values)]
            return {"key": f"private-{name}", "name": name, "kind": kind, "unit": "",
                    "samples": samples}

        starts = cadence(1200)
        first, second = native(starts), presentmon(starts)
        first["warnings"] = ["Sensor sampling returned no readings."]
        second["runs"][0]["sensors"] = [
            track("GPU Core", "Load", [97.0, None, 98.0, 99.0]),
            track("GPU Power", "Power", [410.0, 420.0, 415.0, 418.0]),
            track("CPU Total", "Load", [None, None]),
            track("private-sensor", "Power", [1.0, 2.0]),
        ]
        report, _ = self.report(first, second)
        found = report["captures"]["presentmon"]["sensors"]
        self.assertEqual((found["status"], found["others"]), ("recorded", 1))
        load = found["known"]["gpu_load"]
        self.assertEqual((load["readings"], load["missing"]), (3, 1))
        self.assertTrue(0 < load["coverage"] <= 1)
        self.assertEqual(found["known"]["gpu_power"]["readings"], 4)
        self.assertIsNone(found["known"]["cpu_load"], "a track without a reading is no reading")
        self.assertEqual(report["captures"]["native"]["sensors"]["status"], "no_readings")
        self.assertEqual(report["captures"]["native"]["notes"], {"sensors_failed": 1})
        self.assertNotIn("private", json.dumps(report))
        # Only the place of a reading is reported, not what it was.
        self.assertNotIn(410.0, leaves(report))

    def test_an_incomplete_sensor_source_is_visible_even_when_another_worked(self):
        starts = cadence(1200)
        first = native(starts)
        first["runs"][0]["sensors"] = [{
            "key": "/cpu/0/load/0", "name": "CPU Total", "kind": "Load", "unit": "%",
            "samples": [{"time_s": 1, "value": 2.5}],
        }]
        first["warnings"] = [
            "GPU readings are missing for 3 s. Private detail.",
            "Other readings stopped early. Private detail.",
            "Temperature, power and clocks of the NVIDIA card are missing.",
            "The recording is too long to keep all sensor readings.",
            "HWiNFO was not read after 4.0 s of this recording. Private detail.",
            "Some readings of HWiNFO were copied without its lock.",
            "3 readings of HWiNFO were left out, because their unit is not known.",
            "This recording is too long to keep all readings of HWiNFO.",
            "Logical processor loads are missing for 5 s. Private detail.",
            "Logical processor loads stopped early. Private detail.",
            "12 of 128 logical processors never had a valid load.",
            "Only the first 128 of 192 logical processors were recorded.",
            "The recording is too long to keep the loads of all logical processors.",
            "Logical processors are only numbered, without their cores and threads. Private detail.",
        ]
        report, _ = self.report(first, presentmon(starts))
        capture = report["captures"]["native"]
        self.assertEqual(capture["sensors"]["status"], "recorded")
        self.assertEqual(capture["notes"], {"sensors_failed": 6, "nvidia_missing": 1,
                                            "sensor_truncation": 3, "hwinfo_unlocked": 1,
                                            "cpu_topology_unknown": 1, "cpu_limit": 1,
                                            "unknown_units": 1})
        lines = [item["text"] for item in qualify.review(report) if item["status"] == "attention"]
        for fragment in ("sensor source failed", "NVIDIA source", "storage limit",
                         "lacked a lock", "units were unknown", "processor list", "thread mapping"):
            self.assertTrue(any(fragment in line for line in lines), lines)
        self.assertNotIn("Private detail", json.dumps(report))

    # Which run, and whose

    def test_the_stream_that_both_have_is_chosen(self):
        starts = cadence(400)
        data = native(starts)
        other = native(cadence(500, seed=3))["runs"][0]
        other["id"]["swap_chain"] = "0xC"
        other["sensors"] = [{"key": "k", "name": "GPU Core", "kind": "Load", "unit": "%",
                             "samples": [{"time_s": 1.0, "value": 50.0}]}]
        data["runs"].insert(0, other)
        report, _ = self.report(data, presentmon(starts))
        self.assertEqual(report["captures"]["native"]["run"],
                         {"number": 2, "of": 2, "chosen_by": "same_stream"})
        self.assertEqual(report["comparison"]["kind"], "paired")
        self.assertEqual(report["captures"]["native"]["sensors"]["status"], "another_run")

        report, _ = self.report(data, presentmon(starts), "--native-run", 1)
        self.assertEqual(report["captures"]["native"]["run"]["chosen_by"], "option")
        self.assertEqual(report["comparison"]["identity"]["swap_chain"], "different")
        self.assertEqual(report["comparison"]["kind"], "independent")

        report, _ = self.report(data)
        self.assertEqual(report["captures"]["native"]["run"],
                         {"number": 1, "of": 2, "chosen_by": "most_rows"})
        self.assert_check(report, "attention", "has the most rows")
        self.assertIn("ends with run 2", self.refused(data, None, "--native-run", 3))

    def test_files_that_are_not_what_their_option_says_are_refused(self):
        starts = cadence(200)
        first, second = native(starts), presentmon(starts)
        self.assertIn("--native got", self.refused(second, first))
        self.assertIn("--native got", self.refused(columns_of_presentmon(presentmon(starts))))
        self.assertIn("--presentmon got", self.refused(None, first))
        # Without a recorder, values that no Present call can tell give a file away.
        second["metadata"] = {}
        self.assertIn("--native got", self.refused(second))
        self.assertIn("cannot confirm itself", self.refused(first, first))

    def test_an_edited_copy_is_no_evidence(self):
        starts = cadence(400)
        data = native(starts)
        data["metadata"] = {}
        data["runs"][0]["extras"]["edits"] = [{"kind": "cut"}]
        report, _ = self.report(data, presentmon(starts), "--origin", "recorded")
        source = report["captures"]["native"]["source"]
        self.assertEqual((source["recorder"], source["status"], source["edited"]),
                         ("unknown", "declared", True))
        self.assertEqual(report["comparison"]["kind"], "independent")
        self.assertLessEqual({"known_recorders", "original_files"},
                             set(report["conclusion"]["unmet"]))
        self.assert_check(report, "attention", "edited copy")

    def test_synthetic_or_undeclared_files_never_count_as_evidence(self):
        starts = cadence(300)
        first, second = native(starts), presentmon(starts)
        option = "--require-paired-evidence"
        self.report(first, second, "--origin", "recorded", option, code=0)
        for origin in ((), ("--origin", "synthetic")):
            report, _ = self.report(first, second, *origin, option, code=3)
            self.assertEqual(report["conclusion"]["present_timing"], "agrees")
            self.assertEqual(report["conclusion"]["unmet"], ["declared_as_recorded"])
        # A mark in the file outweighs what the user says.
        first["runs"][0]["runtime"] = second["runs"][0]["runtime"] = "Synthetic"
        report, _ = self.report(first, second, "--origin", "recorded", option, code=3)
        self.assertEqual(report["conclusion"]["unmet"], ["no_synthetic_run"])

    # Privacy, bounds and files

    def test_names_stay_out_unless_asked_for(self):
        starts = cadence(400)
        pair = native(starts), presentmon(starts)
        for data in pair:
            data["title"] = "private\x1b[31m\u202etitle"
            data["gpu"] = "private NVIDIA GeForce RTX 4090"
            data["warnings"] = ["private-game.exe said something new",
                                "The recording ends after 1.0 of 2.0 s: private."]
        report, text = self.report(*pair)
        for form in (json.dumps(report), text):
            self.assertNotIn("private", form.lower())
            self.assertNotIn(CHAIN[2:].lower(), form.lower())
        self.assertNotIn(PID, leaves(report))
        # An absolute time of the counter would tell since when Windows runs.
        numbers = [leaf for leaf in leaves(report) if isinstance(leaf, (int, float))]
        self.assertLess(max(numbers), EPOCH / 2)
        capture = report["captures"]["native"]
        self.assertEqual(capture["notes"], {"ended_early": 1, "other": 1})
        # The label is there, and it is still no proof.
        self.assertEqual(capture["source"]["gpu_label"], "rtx_4090")
        self.assertIs(report["claims_hardware_run"], False)

        report, text = self.report(*pair, "--include-labels")
        labels = report["captures"]["native"]["labels"]
        self.assertEqual((labels["application"], labels["process_id"], labels["file"]),
                         ("private-game.exe", PID, "private-native.json"))
        self.assertEqual(labels["title"], "private [31m title")
        self.assertEqual(len(labels["notes"]), 2)
        self.assertIn("private-game.exe", text)
        self.assertNotIn("\x1b", text)
        for form in (json.dumps(report), text):
            self.assertNotIn("private-comment", form)

    def test_input_is_bounded(self):
        data = native(cadence(200))
        with mock.patch.object(qualify, "MAX_INPUT_BYTES", 1000):
            self.assertIn("is larger than", self.refused(data))
        with mock.patch.object(qualify, "MAX_ROWS", 199):
            self.assertIn("has 200 rows", self.refused(data))

    def test_a_report_can_be_repeated_and_replaces_nothing(self):
        starts = cadence(150)
        paths = self.inputs(native=native(starts), presentmon=presentmon(starts))
        before = [path.read_bytes() for path in paths[1::2]]
        first, second = self.folder / "first.json", self.folder / "second.json"
        printed, _ = self.call(*paths, "--json", "--output", first)
        self.call(*paths, "--output", second)
        self.assertEqual(first.read_bytes(), second.read_bytes())
        self.assertEqual(printed, first.read_text("ascii"))
        with self.assertRaises(SystemExit) as stop:
            self.call(*paths, "--output", first)
        self.assertEqual(stop.exception.code, 2)
        self.assertEqual(first.read_bytes(), second.read_bytes())
        self.assertEqual([path.read_bytes() for path in paths[1::2]], before)
        # The copies of the recordings are gone, also after a failure.
        with mock.patch.object(qualify, "MAX_ROWS", 1):
            self.call(*paths, code=1)
        left = {path.name for path in self.folder.iterdir()}
        self.assertEqual(left, {"private-native.json", "private-presentmon.json", "first.json",
                                "second.json"})

    def test_a_wrong_command_line_reads_nothing(self):
        path = self.write("private.json", native(cadence(20)))
        other = self.write("private.txt", "text")
        for arguments in (
                [], ["--native", self.folder / "missing.json"], ["--native", self.folder],
                ["--native", other], ["--native", path, "--native-run", 0],
                ["--native", path, "--presentmon-run", 1], ["--native", path, "--origin", "other"],
                ["--native", path, "--output", self.folder / "missing" / "report.json"],
                ["--nat", path]):
            with self.subTest(arguments=arguments), self.assertRaises(SystemExit) as stop:
                self.call(*arguments)
            self.assertEqual(stop.exception.code, 2)


class WithStandIn(Scenarios, unittest.TestCase):
    connect = StandIn


class WithRustCapXCli(Scenarios, unittest.TestCase):
    """The same scenarios with the real program, and the files that only it can read."""

    connect = qualify.RustCapXCli

    @classmethod
    def setUpClass(cls):
        if not cls.cli.is_file():
            raise unittest.SkipTest("rustcapx-cli is not built, so only the stand-in was tested")

    def rustcapx_cli(self, *arguments):
        subprocess.run([self.cli, *arguments], cwd=self.folder, check=True, capture_output=True,
                       stdin=subprocess.DEVNULL, timeout=60)

    def test_the_table_of_presentmon_pairs_with_a_native_recording(self):
        starts = cadence(1200)
        report, _ = self.report(native(starts), table_of(presentmon(starts)),
                                "--origin", "recorded")
        capture = report["captures"]["presentmon"]
        self.assertEqual((capture["source"]["recorder"], capture["source"]["status"]),
                         ("presentmon_table", "by_columns"))
        self.assertEqual(capture["time"]["counter_marks"], "cpu_start")
        self.assertEqual(capture["losses"]["status"], "unknown")
        self.assertEqual(report["comparison"]["pairing"]["matched"], 1200)
        self.assertTrue(report["conclusion"]["paired_evidence"])

    def test_a_capture_is_read_as_rustcapx_cli_saves_it(self):
        starts = cadence(400)
        saved = []
        for name, data in (("native", native(starts)), ("presentmon", presentmon(starts))):
            self.write(f"{name}-archive.json", data)
            self.rustcapx_cli("import", f"{name}-archive.json", "--output", f"{name}-saved.json")
            saved.append(self.folder / f"{name}-saved.json")
        report, _ = self.report(*saved, "--origin", "recorded")
        for capture in report["captures"].values():
            self.assertEqual(capture["source"]["status"], "confirmed")
            self.assertEqual(capture["losses"]["status"], "none_reported")
        self.assertTrue(report["conclusion"]["paired_evidence"])

    def test_one_recording_in_two_forms_is_not_a_pair(self):
        starts = cadence(400)
        path = self.write("private-native.json", native(starts))
        self.rustcapx_cli("export", path.name, "--format", "frames", "--output", "frames.csv")
        report, _ = self.report(path, self.folder / "frames.csv", "--origin", "recorded")
        source = report["captures"]["presentmon"]["source"]
        self.assertEqual((source["recorder"], source["status"]), ("unknown", "declared"))
        comparison = report["comparison"]
        self.assertEqual((comparison["kind"], comparison["reason"]),
                         ("independent", "no_common_counter"))
        self.assertFalse(report["conclusion"]["paired_evidence"])

    def test_a_table_with_several_processes(self):
        starts = cadence(400)
        data = presentmon(starts)
        other = presentmon(cadence(800, base=8.0, seed=3))["runs"][0]
        other["id"] = {"application": "private-other.exe", "pid": 99, "swap_chain": "0xC"}
        data["runs"].append(other)
        report, _ = self.report(native(starts), table_of(data))
        self.assertEqual(report["captures"]["presentmon"]["run"],
                         {"number": 2, "of": 2, "chosen_by": "same_stream"})
        self.assertEqual(report["captures"]["presentmon"]["notes"], {"several_streams": 1})
        self.assertEqual(report["comparison"]["kind"], "paired")

    def test_a_table_without_times_has_only_the_sum_of_its_intervals(self):
        text = table_of(presentmon(cadence(100)))
        for column in ("CPUStartQPCTimeInMs", "TimeInMs"):
            text = text.replace(column, "Other" + column, 1)
        report, _ = self.report(None, text)
        capture = report["captures"]["presentmon"]
        self.assertEqual((capture["time"]["rows_placed_by"], capture["time"]["counter_marks"]),
                         ("sum_of_intervals", "absent"))
        self.assertEqual(capture["source"]["status"], "declared")
        self.assertIn("no_time_column", capture["notes"])

    def test_damaged_tables_are_refused_without_quoting_them(self):
        good = table_of(presentmon(cadence(50)))
        for damaged in ("", "private words", good.replace("4.0000", "private", 1),
                        good + good):
            with self.subTest(start=damaged[:20]):
                error = self.refused(None, damaged)
                self.assertIn("cannot read the PresentMon recording", error)

    def test_synthetic_bursts_are_described_and_prove_nothing_else(self):
        report, text = self.report(None, FRAMEVIEW, "--origin", "synthetic")
        capture = report["captures"]["presentmon"]
        self.assertEqual((capture["rows"]["total"], capture["rows"]["valid_intervals"]),
                         (1536, 1536))
        self.assertEqual(capture["metrics"]["display"]["valid"], 1536)
        self.assertAlmostEqual(capture["metrics"]["display"]["p99_ms"], 7.5, places=6)
        self.assertAlmostEqual(capture["metrics"]["present"]["p99_ms"], 12.782606667, places=6)
        self.assertEqual(capture["origin"]["reported_multiplier"], 2)
        self.assertEqual(capture["origin"]["labels"]["unlabelled"], 1536)
        self.assertIsNone(capture["metrics"]["application"])
        self.assertEqual(capture["source"]["gpu_label"], "another_gpu")
        self.assertEqual(capture["time"]["counter_marks"], "absent")
        self.assertEqual(capture["sensors"]["status"], "recorded")
        for kind in ("gpu_load", "gpu_power", "gpu_temperature", "cpu_load"):
            self.assertGreater(capture["sensors"]["known"][kind]["readings"], 0, kind)
        self.assertFalse(report["conclusion"]["paired_evidence"])
        for form in (json.dumps(report), text):
            self.assertNotIn("burst2.exe", form.lower())

    def test_rustcapx_cli_only_reads(self):
        started, run = [], subprocess.run

        def watch(command, **options):
            started.append([str(part) for part in command])
            return run(command, **options)

        starts = cadence(150)
        with mock.patch.object(subprocess, "run", watch):
            self.report(native(starts), presentmon(starts))
        self.assertEqual({command[1] for command in started}, {"--version", "import", "analyze"})
        self.assertEqual({command[0] for command in started}, {str(self.cli.resolve())})


# ------------------------------------------------------------------------------------------------
# Parts
# ------------------------------------------------------------------------------------------------

class Rules(unittest.TestCase):
    def side(self, role, starts):
        """As much of a recording as the pairing needs."""
        times = [EPOCH + start for start in starts]
        return SimpleNamespace(
            role=role, starts=[(at, row) for row, at in enumerate(times)], counter_ms=times,
            time_s=[start / 1000 for start in starts],
            values={field: [1.0] * len(starts) for field in qualify.COMPARED.values()})

    def pair(self, first, second):
        return qualify.pair(self.side("native", first), self.side("presentmon", second))

    def test_a_call_has_one_partner(self):
        # One of two calls close together is missing on the other side.
        facts, _, _ = self.pair([0, 10, 10.1, 20], [0.01, 10.01, 20.01])
        self.assertEqual((facts["matched"], facts["native_presents"]), (3, 4))
        self.assertLess(facts["start_offset_ms"]["max_abs"], 0.011)
        # PresentMon can write several rows for one call.
        facts, _, _ = self.pair([0, 10, 20], [0, 10, 10, 20])
        self.assertEqual((facts["matched"], facts["presentmon_rows"]), (3, 4))
        # The limit itself still counts.
        facts, _, _ = self.pair([0, 10, 20], [0.25, 10.25, 20.25])
        self.assertEqual(facts["matched"], 3)
        facts, _, _ = self.pair([0, 10, 20], [0.26, 10.26, 20.26])
        self.assertEqual(facts["matched"], 0)

    def test_recordings_without_a_common_stretch(self):
        self.assertEqual(self.pair([0, 10], [3000, 3010]), (None, "no_overlap", 2.99))
        self.assertEqual(self.pair([3000, 3010], [0, 10]), (None, "no_overlap", 2.99))
        # The other one lies inside a pause.
        self.assertEqual(self.pair([0, 10, 9000, 9010], [4000, 4010]), (None, "no_overlap", 0))
        self.assertEqual(self.pair([], [1, 2])[1], "no_common_counter")

    def test_the_limits_belong_to_the_agreement(self):
        def verdict(**changes):
            facts = {"native_presents": 1000, "matched": 1000, "native_share": 1.0,
                     "presentmon_share": 1.0, "presentmon_rows_without_start": 0,
                     "interval_difference_ms": {"count": 100, "p99_abs": 0.1}, **changes}
            return qualify.judge("paired", facts)

        self.assertEqual(verdict(), "agrees")
        self.assertEqual(verdict(native_share=0.99, presentmon_share=0.99), "agrees")
        self.assertEqual(verdict(interval_difference_ms={"count": 99, "p99_abs": 0}), "too_short")
        self.assertEqual(verdict(interval_difference_ms=None), "too_short")
        self.assertEqual(verdict(interval_difference_ms={"count": 100, "p99_abs": 0.101}),
                         "differs")
        self.assertEqual(verdict(presentmon_share=0.98), "differs")
        fewer = {"matched": 500, "native_share": 0.5}
        self.assertEqual(verdict(**fewer), "differs")
        self.assertEqual(verdict(**fewer, presentmon_rows_without_start=489), "differs")
        self.assertEqual(verdict(**fewer, presentmon_rows_without_start=490), "partly_observable")
        for kind in ("single", "independent", "unresolved", "mismatched"):
            self.assertEqual(qualify.judge(kind, None), "not_assessed")

    def test_a_call_is_never_guessed(self):
        frames = [{"cpu_busy_ms": busy} for busy in (4.0, 0.0, None, 3.0, 2.0)]
        counter = [EPOCH + 10, EPOCH + 10, EPOCH + 20, None, EPOCH]
        self.assertEqual(qualify.present_starts(frames, counter, "cpu_start"),
                         [(EPOCH + 2, 4), (EPOCH + 14, 0)])
        self.assertEqual(qualify.present_starts(frames, counter, "present_start"),
                         [(EPOCH, 4), (EPOCH + 10, 0), (EPOCH + 10, 1), (EPOCH + 20, 2)])
        # The first row of a swap chain can have a counter of 0.
        self.assertEqual(qualify.present_starts(frames[:1], [0.0], "cpu_start"), [])
        for marks in ("unknown", "rebased", "absent"):
            self.assertEqual(qualify.present_starts(frames, counter, marks), [])

    def test_recorders_are_known_by_what_the_file_says(self):
        def found(metadata):
            return qualify.recorder({"metadata": metadata})

        def table(**fields):
            return found({"csv": {"layout": "PresentMon", "fields": fields}})

        for brand in ("RustCapX", "RustCap"):
            for runtime, kind in (("DXGI", "native_dxgi"), ("D3D9", "native_d3d9"),
                                  ("DXGI and D3D9", "native_dxgi_d3d9")):
                label = f"{brand} ({runtime} events)"
                self.assertEqual(found({"capture": {"source": label}}),
                                 (kind, "present_start", "present_start"))
        self.assertEqual(found({"capture": {"source": "CapFrameX (DXGI events)"}}),
                         ("native_dxgi", "present_start", "present_start"))
        for label in ("CapFrameX (D3D9 events)", "RustCapX (D3D9 events) extra", "D3D9"):
            self.assertEqual(found({"capture": {"source": label}})[0], "unknown")
        self.assertEqual(found({"capture": {"source": "PresentMon"}}),
                         ("presentmon_console", "cpu_start", "cpu_start"))
        self.assertEqual(table(time_s="CPUStartQPCTime", qpc_ms="CPUStartQPCTime"),
                         ("presentmon_table", "cpu_start", "cpu_start"))
        # PresentMon 1 stamps the call itself.
        self.assertEqual(table(time_s="TimeInSeconds", qpc_ms="QPCTime"),
                         ("presentmon_table", "recorded_time", "present_start"))
        self.assertEqual(table(time_s="TimeInSeconds"), ("unknown", "recorded_time", "unknown"))
        self.assertEqual(table(), ("unknown", "sum_of_intervals", "unknown"))
        for metadata in ({}, None, {"capture": "text"}, {"capture": {"source": ["PresentMon"]}}):
            self.assertEqual(found(metadata), ("unknown", "recorded_time", "unknown"))

    def test_figures(self):
        # R: quantile(1:10, 0.25, type = 8) is 2.916667.
        self.assertAlmostEqual(qualify.r8(range(1, 11), 0.25), 35 / 12)
        self.assertAlmostEqual(qualify.r8([10.0] * 99 + [20.0], 0.99), 49.9 / 3)
        self.assertEqual((qualify.r8([5.0], 0.99), qualify.r8([1.0, 2.0], 1)), (5, 2))
        for value in (True, None, "1", float("nan"), float("inf"), [1]):
            self.assertIsNone(qualify.finite(value), value)
        for value in (True, None, -1, 1.0):
            self.assertIsNone(qualify.whole(value), value)
        self.assertEqual((qualify.finite(2), qualify.whole(0)), (2, 0))

    def test_a_share_is_never_rounded_to_all_or_nothing(self):
        for part, total, text in (
                (2999, 3000, "2,999 of 3,000 (>99.9%)"), (5, 5, "5 of 5 (100.0%)"),
                (1, 10_000, "1 of 10,000 (<0.1%)"), (0, 5, "0 of 5 (0.0%)")):
            self.assertEqual(qualify.share(part, total), text)

    def test_labels_of_a_card(self):
        for name, label in (("", "absent"), ("NVIDIA GeForce RTX 4090", "rtx_4090"),
                            ("GeForce RTX4090", "rtx_4090"), ("GeForce RTX 5090", "another_gpu"),
                            ("GeForce RTX 4090 D", "another_gpu"),
                            ("GeForce RTX 4090 Laptop GPU", "rtx_4090_laptop")):
            self.assertEqual(qualify.gpu_label({"gpu": name}), label, name)


class Program(unittest.TestCase):
    """The only code that starts a program. Here it starts none."""

    def rustcapx_cli(self, *answers, work=Path("work")):
        """A rustcapx-cli that only exists on paper, and the list of its calls."""
        calls, replies = [], iter(answers)

        def run(command, **options):
            calls.append((command, options))
            answer = next(replies)
            if isinstance(answer, Exception):
                raise answer
            code, output = answer
            return subprocess.CompletedProcess(command, code, output, b"private message")

        patch = mock.patch.object(subprocess, "run", run)
        patch.start()
        self.addCleanup(patch.stop)
        return qualify.RustCapXCli(Path(__file__), work), calls

    def test_another_program_is_not_used(self):
        rustcapx_cli, _ = self.rustcapx_cli((0, b"rustcapx-cli 0.2.0\r\n"))
        self.assertEqual(rustcapx_cli.version(), "rustcapx-cli 0.2.0")
        for answer in ((0, b"Python 3.11.4\n"), (0, b""), (1, b"rustcapx-cli 0.2.0"), OSError(),
                       subprocess.TimeoutExpired("rustcapx-cli", 1)):
            rustcapx_cli, _ = self.rustcapx_cli(answer)
            with self.subTest(answer=answer), self.assertRaises(qualify.EvidenceError):
                rustcapx_cli.version()
        with self.assertRaisesRegex(qualify.EvidenceError, "Build rustcapx-cli first"):
            qualify.RustCapXCli(Path("does not exist.exe"), Path("work"))

    def test_the_commands(self):
        rustcapx_cli, calls = self.rustcapx_cli((0, b'{"runs": [{}]}'), (0, b'{"runs": [{}]}'))
        self.assertEqual(rustcapx_cli.analyze("native", 2, "present"), {})
        rustcapx_cli.analyze("presentmon", 1, "display", [0.5, 61.25])
        self.assertEqual([command[1:] for command, _ in calls], [
            ["analyze", "native.rustcapx.json", "--run", "2", "--timing", "present", "--sensors",
             "--json"],
            ["analyze", "presentmon.rustcapx.json", "--run", "1", "--timing", "display", "--range",
             "0.5..61.25", "--json"]])
        for _, options in calls:
            self.assertEqual((options["timeout"], options["stdin"]),
                             (qualify.TIMEOUT_S, subprocess.DEVNULL))
            self.assertNotIn("shell", options)

    def test_unusable_answers_are_no_results(self):
        for output in (b"", b"{", b"[1]", b'{"runs": NaN}', b'{"runs": []}', b'{"runs": [1]}',
                       b"\xff\xfe", b"[" * 100_000):
            rustcapx_cli, _ = self.rustcapx_cli((0, output))
            with self.subTest(output=output[:20]), self.assertRaises(qualify.EvidenceError) as stop:
                rustcapx_cli.analyze("native", 1, "present")
            self.assertNotIn("private", str(stop.exception))
        rustcapx_cli, _ = self.rustcapx_cli((1, b'{"runs": [{}]}'))
        with self.assertRaisesRegex(qualify.EvidenceError, "cannot analyze"):
            rustcapx_cli.analyze("native", 1, "present")

    def test_a_large_archive_is_not_read(self):
        qualify.TARGET.mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(prefix="windows-evidence-test-",
                                         dir=qualify.TARGET) as folder:
            work = Path(folder)
            (work / "native.rustcapx.json").write_bytes(b'{"runs": []}')
            rustcapx_cli, calls = self.rustcapx_cli((0, b""), (0, b""), (1, b""), work=work)
            self.assertEqual(rustcapx_cli.archive("native", work / "native.csv"), {"runs": []})
            self.assertEqual(calls[0][0][1:], ["import", work / "native.csv", "--archive",
                                               "--output", work / "native.rustcapx.json"])
            with mock.patch.object(qualify, "MAX_ARCHIVE_BYTES", 5):
                with self.assertRaisesRegex(qualify.EvidenceError, "too long for this tool"):
                    rustcapx_cli.archive("native", work / "native.csv")
            with self.assertRaisesRegex(qualify.EvidenceError, "cannot read"):
                rustcapx_cli.archive("native", work / "native.csv")


class Sources(unittest.TestCase):
    """The tool knows some words of rustcapx-cli by heart. If one of them changes, this says which."""

    @classmethod
    def setUpClass(cls):
        paths = sorted(SOURCES.rglob("*.rs"))
        cls.text = "\n".join(path.read_text("utf-8") for path in paths)

    def test_recorders_and_their_counts(self):
        timeline = (SOURCES / "native_capture" / "timeline.rs").read_text("utf-8")
        self.assertIn('"source": "PresentMon"', self.text)
        self.assertIn('"source": format!("RustCapX ({source} events)")', timeline)
        self.assertIn('"return_tracking"', timeline)
        for api in ("DXGI", "D3D9", "DXGI and D3D9"):
            self.assertIn(f'=> ("{api}",', timeline)
            self.assertIn(f"RustCapX ({api} events)", qualify.NATIVE_SOURCES)
        for name in ("duration_s", "covered_s", "end", "events_lost", "buffers_lost",
                     "loss_notices", "rows_unreadable", "intervals_lost", "results", "recorded",
                     "returns_without_start", *qualify.CALLS.values(), *qualify.ENDS):
            self.assertTrue(f'"{name}"' in self.text, f"Missing recorder field {name!r}")

    def test_import_notes(self):
        for kind, part in qualify.NOTES:
            self.assertTrue(part in self.text, f"Missing producer text for {kind}: {part!r}")

    def test_unmatched_native_returns_are_a_hint_until_they_affect_the_comparison(self):
        first = native(cadence(400))
        report = first["metadata"]["capture"]
        for n, status in ((1, "none_reported"), (4, "none_reported"), (5, "reported")):
            report["returns_without_start"] = n
            losses = qualify.losses(first, first["runs"][0], "native_dxgi")
            self.assertEqual(losses["status"], status)
            self.assertEqual(losses["returns_without_start"], n)
        self.assertEqual(qualify.kinds_of_notes({"warnings": [
            "System sensors unavailable. Failed", "HWiNFO had no readings for this recording.",
            "Sensor sampling returned no readings."]}), {"sensors_failed": 3})

    def test_frame_labels(self):
        model = (SOURCES / "model.rs").read_text("utf-8")
        block = model[model.index("} else if ["):]
        labels = re.findall(r'"([^"]+)"', block[:block.index("]")])
        self.assertEqual({label.lower() for label in labels}, qualify.GENERATED)

    def test_the_sensor_report_never_combines_two_cards_or_prints_their_ids(self):
        def track(key, name, kind):
            return dict(key=key, name=name, kind=kind, valid=12, missing=2,
                        coverage=0.8, longest_gap_s=2)

        tracks = [
            track("/gpu-hwinfo/i0/load/core", "GPU Core (HWiNFO)", "Load"),
            track("/gpu-hwinfo/i0/temperature/core", "GPU Core (HWiNFO)", "Temperature"),
            track("/gpu-hwinfo/1/power/power", "GPU1 TBP (HWiNFO)", "Power"),
            track("/cpu-logical/5/load/0", "CPU Core #6", "Load"),
        ]
        def summarize():
            result = qualify.sensors({}, {}, {"sensors": tracks}, {})
            self.assertNotIn("private", json.dumps(result))
            self.assertEqual(result["logical_processors"], 1)
            self.assertIsNone(result["known"]["gpu_temperature"])
            return result

        shared = summarize()
        self.assertEqual(shared["gpu_feed"], "hwinfo")
        self.assertEqual(shared["known"]["gpu_power"]["readings"], 12)
        tracks.append(track("/gpu-nvidia/private-id/load/0", "GPU Core", "Load"))
        driver = summarize()
        self.assertEqual((driver["gpu_feed"], driver["gpu_feeds"]), ("nvidia", 3))
        self.assertIsNone(driver["known"]["gpu_power"])
        self.assertEqual(driver["known"]["gpu_load"]["readings"], 12)

    def test_fields_and_sensors(self):
        model = (SOURCES / "model.rs").read_text("utf-8")
        for field in ("time_s", "qpc_ms", *qualify.CHANNELS.values()):
            self.assertIn(f"pub {field}:", model)
        # The mark of a synthetic run stands in place of its graphics API.
        self.assertIn('self.runtime.trim().eq_ignore_ascii_case("Synthetic")', model)
        # The collector lists its readings in a table.
        table = (SOURCES / "telemetry.rs").read_text("utf-8").lower()
        for name, kind in qualify.SENSORS:
            self.assertIn(f"| {name} | {kind} |", table)


def write_example():
    """A pair to try the tool with. The files themselves say that they are synthetic."""
    starts = cadence(3000)
    qualify.TARGET.mkdir(exist_ok=True)
    folder = Path(tempfile.mkdtemp(prefix="windows-evidence-example-", dir=qualify.TARGET))
    for name, data in (("native", native(starts)), ("presentmon", presentmon(starts[300:]))):
        data.update(title="Synthetic example", comment="", cpu="")
        run = data["runs"][0]
        run["id"]["application"], run["runtime"] = "Synthetic.exe", "Synthetic"
        data["metadata"]["capture"].pop("executable", None)
        (folder / f"{name}.json").write_text(json.dumps(data), encoding="utf-8")
    print("python -B rust/tools/qualify_windows.py --origin synthetic "
          f'--native "{folder / "native.json"}" --presentmon "{folder / "presentmon.json"}"')


def main():
    parser = argparse.ArgumentParser(description=__doc__, add_help=False,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--cli", type=Path)
    parser.add_argument("--example", action="store_true")
    options, others = parser.parse_known_args()
    if options.example:
        write_example()
        return
    if options.cli:
        if not options.cli.is_file():
            parser.error("--cli names no file")
        WithRustCapXCli.cli = options.cli.resolve()
    unittest.main(argv=[sys.argv[0], *others])


if __name__ == "__main__":
    main()

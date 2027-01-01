"""Synthetic, offline HUD comparisons. Only the Python stand-in reads these archives."""
from contextlib import redirect_stderr, redirect_stdout
from copy import deepcopy
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.dont_write_bytecode = True
import compare_hud as hud
from test_qualify_windows import StandIn, as_d3d9, native, presentmon


DECLARED = ("--origin", "recorded", "--same-scene", "--mode", "borderless")


def capture(state, slot=0, fps=60, console=False):
    # Two seconds of made-up data on a common clock, with a second between runs.
    ticks = [9_000_000 + slot * 3000 + round(i * 1000 / fps, 4) for i in range(2 * fps + 1)]
    data = presentmon(ticks, late=(0, 0)) if console else native(ticks)
    data["metadata"]["capture"].update(duration_s=2, covered_s=2)
    data["metadata"]["rustcapx_desktop"] = {"hud_requested": state, "obs_requested": False}
    return data


class HudComparison(unittest.TestCase):
    def setUp(self):
        hud.q.TARGET.mkdir(exist_ok=True)
        folder = tempfile.TemporaryDirectory(prefix="hud-test-", dir=hud.q.TARGET)
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        target = patch.object(hud.q, "TARGET", self.root)
        target.start()
        self.addCleanup(target.stop)
        self.next_slot = 0

    def write(self, name, data):
        path = self.root / f"private-{name}.json"
        path.write_text(json.dumps(data), encoding="utf-8")
        return str(path)

    def pair(self, off=60, on=55, reverse=False, before=False):
        slot = self.next_slot
        self.next_slot += 2
        return ("--before" if before else "--pair",
                self.write(slot, capture("off", slot + int(reverse), off)),
                self.write(slot + 1, capture("on", slot + int(not reverse), on)))

    def call(self, *args, code=0):
        out, err = io.StringIO(), io.StringIO()
        with redirect_stdout(out), redirect_stderr(err):
            status = hud.main([*map(str, args)], connect=StandIn)
        self.assertEqual(status, code, err.getvalue() or out.getvalue()[:300])
        self.assertFalse(list(self.root.glob("hud-comparison-*")))
        return err.getvalue() if code == 1 else out.getvalue()

    def test_after_minus_before_keeps_baseline_and_pair_changes_separate(self):
        args = [*DECLARED, "--require-evidence",
                *self.pair(90, 81, before=True), *self.pair(80, 72, reverse=True, before=True),
                *self.pair(110, 99, before=True),
                *self.pair(100, 95), *self.pair(110, 110, reverse=True), *self.pair(120, 114)]
        text = self.call(*args, "--json")
        self.assertNotIn("private-", text)
        self.assertNotIn("9000000", text)
        report = json.loads(text)
        self.assertFalse(report["claims_hardware_run"])
        self.assertEqual(report["limits"], [])
        group = report["groups"]["after"]
        self.assertEqual([pair["first"] for pair in group["pairs"]], ["off", "on", "off"])
        self.assertTrue(all(pair["gap_s"] == 1 and not pair["intervening_runs"] for pair in group["pairs"]))
        order = group["summary"]["by_first"]
        self.assertEqual(order["off"]["count"], 2)
        self.assertEqual(order["on"]["count"], 1)
        self.assertAlmostEqual(order["off"]["fps_change_pct"]["median"], -5)
        self.assertEqual(order["on"]["fps_change_pct"]["median"], 0)
        self.assertAlmostEqual(group["summary"]["delta"]["avg_fps"]["median"], -5)
        self.assertAlmostEqual(group["summary"]["delta"]["avg_fps"]["min"], -6)
        self.assertAlmostEqual(group["summary"]["delta"]["avg_fps"]["max"], 0)
        self.assertAlmostEqual(group["summary"]["fps_change_pct"]["median"], -5)
        self.assertAlmostEqual(group["pairs"][0]["delta"]["mean_ms"], 1000 / 95 - 10)
        change = report["after_minus_before"]
        self.assertAlmostEqual(change["off"]["avg_fps"], 20)
        self.assertAlmostEqual(change["on"]["avg_fps"], 29)
        self.assertAlmostEqual(change["delta"]["avg_fps"], 4)
        self.assertAlmostEqual(change["fps_change_percentage_points"], 5)
        text = self.call(*args)
        self.assertIn("Repeated comparison", text)
        self.assertIn("off first (n=2)", text)
        self.assertIn("+5.000 percentage points", text)

    def test_unverified_input_reports_limits_and_never_overwrites(self):
        old = capture("off")
        del old["metadata"]["rustcapx_desktop"]
        args = ["--pair", self.write("old", old), self.write("now", capture("on", 1))]
        output = self.root / "report.json"
        text = self.call(*args, "--require-evidence", "--output", output, code=3)
        self.assertIn("Descriptive only", text)
        self.assertIn("argument order", text)
        self.assertIn("fewer than 3", text)
        data = output.read_text("ascii")
        report = json.loads(data)
        self.assertIsNone(report["after_minus_before"])
        self.assertIsNone(report["fps_loss_budget"])
        self.assertEqual(report["groups"]["after"]["summary"]["by_first"]["on"],
                         {"count": 0, "fps_change_pct": None})
        off = report["groups"]["after"]["pairs"][0]["off"]
        self.assertIsNone(off["hud_requested"])
        self.assertIsNone(off["obs_requested"])
        self.assertEqual(self.call(*args, "--json"), data)
        self.assertIn("new file", self.call(*args, "--output", output, code=1))
        self.assertEqual(output.read_text("ascii"), data)

    def test_previous_desktop_requests_are_checked(self):
        first = capture("off")
        meta = first["metadata"]
        meta["capture"]["source"] = "RustCap (DXGI events)"
        meta["rustcap_desktop"] = meta.pop("rustcapx_desktop")
        second = self.write(1, capture("on", 1))
        args = ["--pair", self.write(0, first), second, "--json"]
        report = json.loads(self.call(*args))
        off = report["groups"]["after"]["pairs"][0]["off"]
        self.assertEqual(off["hud_requested"], "off")
        self.assertIs(off["obs_requested"], False)
        meta["rustcap_desktop"]["hud_requested"] = "on"
        self.write(0, first)
        self.assertIn("Expected a HUD off", self.call(*args, code=1))
        meta["rustcapx_desktop"] = {"hud_requested": "off", "obs_requested": False}
        self.write(0, first)
        self.assertIn("Ambiguous desktop", self.call(*args, code=1))

    def test_multiple_runs_require_explicit_selection(self):
        saved = capture("on", 1)
        saved["runs"].insert(0, deepcopy(saved["runs"][0]))
        saved["runs"][0]["frames"] = saved["runs"][0]["frames"][:101]
        args = ["--pair", self.write(0, capture("off"))]
        path = self.write(1, saved)
        for suffix, reason in [("", "Multiple streams"), ("#1", "duration"), ("#0", "No such"),
                               ("#3", "No such"), ("#abc", "JSON recording")]:
            with self.subTest(suffix=suffix):
                self.assertIn(reason, self.call(*args, path + suffix, code=1))
        report = json.loads(self.call(*args, path + "#2", "--json"))
        self.assertEqual(report["groups"]["after"]["pairs"][0]["on"]["run"]["number"], 2)

    def test_same_or_overlapping_files_even_with_changed_metadata(self):
        off = self.write(0, capture("off"))
        self.assertIn("same recording", self.call("--pair", off, off, code=1))
        on = self.write(1, capture("on"))
        self.assertIn("Overlapping", self.call("--pair", off, on, code=1))

    def test_gate_requires_declarations_and_balanced_order_even_with_repetitions(self):
        pairs = [*self.pair(), *self.pair(), *self.pair()]
        text = self.call(*DECLARED, *pairs, "--require-evidence", code=3)
        self.assertIn("Order may bias", text)
        pairs.extend(self.pair(reverse=True))
        text = self.call(*DECLARED, *pairs, "--require-evidence", code=3)
        self.assertIn("unbalanced order (3 off first, 1 on first)", text)
        pairs.extend(self.pair(reverse=True))
        text = self.call(*pairs, "--origin", "synthetic", "--require-evidence", code=3)
        self.assertIn("origin synthetic", text)
        self.assertNotIn("Order may bias", text)
        self.assertIn("Repeated comparison", self.call(*DECLARED, *pairs, "--require-evidence"))

    def test_pairs_must_be_neighbors_across_both_builds_even_if_listed_out_of_order(self):
        # An entire after pair sits between the two halves of before pair 2.
        outer = ("--before", self.write("left", capture("off")), self.write("right", capture("on", 3)))
        inner = ("--pair", self.write("early", capture("off", 2)), self.write("late", capture("on", 1)))
        self.next_slot = 4
        args = [*DECLARED, *self.pair(reverse=True, before=True), *outer, *self.pair(before=True),
                *self.pair(), *self.pair(), *inner]
        report = json.loads(self.call(*args, "--json", "--require-evidence", code=3))
        self.assertEqual(report["limits"], ["before pair 2 has other recordings between off and on."])
        pair = report["groups"]["before"]["pairs"][1]
        self.assertEqual((pair["gap_s"], pair["intervening_runs"]), (7, 2))
        self.assertEqual(report["groups"]["after"]["pairs"][2]["first"], "on")
        self.assertIn("Descriptive only", self.call(*args))

    def test_csv_plan_resolves_relative_streams_and_gives_identical_report(self):
        before = self.pair(before=True)
        saved = capture("on", 2)
        saved["runs"].insert(0, deepcopy(saved["runs"][0]))
        after = ("--pair", self.write("off, 1", capture("off", 3)), self.write("on", saved) + "#2")
        plan = self.root / "private-plan.csv"
        plan.write_text('stage,off,on\nafter,"private-off, 1.json",private-on.json#2\n'
                        '\nbefore,private-0.json,private-1.json\n', encoding="utf-8-sig")
        text = self.call("--pairs-file", plan, "--json")
        self.assertEqual(text, self.call(*before, *after, "--json"))
        self.assertNotIn("private", text)

    def test_invalid_csv_plan_never_skips_rows_or_discloses_paths(self):
        plan = self.root / "private-plan.csv"
        for data, reason in [(b"", "header"), (b"stage,on,off\n", "header"),
                             (b"stage,off,on\nbefore,a,b", "after pair"),
                             (b"stage,off,on\nafter,private,\n", "line 2"),
                             (b"stage,off,on\nafter,a,b\nother,private,b", "line 3"),
                             (b"stage,off,on\nafter,a,b,private", "line 2"),
                             (b'stage,off,on\nafter,a,"private', "UTF-8 CSV"),
                             (b"\xff", "UTF-8 CSV")]:
            with self.subTest(data=data):
                plan.write_bytes(data)
                error = self.call("--pairs-file", plan, code=1)
                self.assertIn(reason, error)
                self.assertNotIn("private", error)
        plan.write_text("stage,off,on\nafter,private-missing.json,on.json\n", encoding="utf-8")
        error = self.call("--pairs-file", plan, code=1)
        self.assertIn("after pair 1 off", error)
        self.assertNotIn("private", error)

    def test_zero_budget_on_a_balanced_plan_uses_unrounded_changes(self):
        plan = self.root / "pairs.csv"
        rows = ["stage,off,on"]
        for n in range(4):
            _, off, on = self.pair(100, 100, reverse=n % 2 == 1)
            rows.append(f"after,{Path(off).name},{Path(on).name}")
        plan.write_text("\n".join(rows), encoding="utf-8")
        args = [*DECLARED, "--pairs-file", plan, "--max-fps-loss-pct", "0", "--json"]
        self.assertEqual(json.loads(self.call(*args))["fps_loss_budget"]["status"], "within")
        # Extend each interval by one counter tick. The pair table rounds the change to -0.00%.
        slower = capture("on", 6, 100)
        for i, frame in enumerate(slower["runs"][0]["frames"]):
            if i:
                frame["present_ms"] += 0.0001
                frame["qpc_ms"] += i * 0.0001
                frame["time_s"] += i * 0.0000001
        self.write(7, slower)
        report = json.loads(self.call(*args, code=3))
        self.assertEqual(report["fps_loss_budget"]["after_pairs_over_limit"], [4])
        self.assertEqual(report["fps_loss_budget"]["status"], "exceeded")

    def test_inconsistent_average_fps_cannot_drive_the_budget(self):
        analyze = StandIn.analyze

        def inconsistent(*args):
            result = analyze(*args)
            if result["timing"] == "present":
                result["metrics"]["avg_fps"] = 0
            return result

        with patch.object(StandIn, "analyze", inconsistent):
            error = self.call(*self.pair(), "--max-fps-loss-pct", "5", code=1)
        self.assertIn("Average Present FPS disagrees", error)

    def test_budget_checks_every_after_pair_and_requires_evidence(self):
        before = [*self.pair(100, 60, before=True), *self.pair(100, 70, reverse=True, before=True),
                  *self.pair(100, 80, before=True)]
        after = [*self.pair(100, 100), *self.pair(100, 90, reverse=True), *self.pair(100, 105)]
        args = [*before, *after, "--max-fps-loss-pct"]
        output = self.root / "budget.json"
        text = self.call(*DECLARED, *args, 5, "--output", output, code=3)
        self.assertIn("After pairs over the limit | 2", text)
        report = json.loads(output.read_text("ascii"))
        self.assertEqual(report["groups"]["after"]["summary"]["fps_change_pct"]["median"], 0)
        self.assertEqual(report["fps_loss_budget"], {"max_fps_loss_pct": 5, "status": "exceeded",
                                                    "after_pairs_over_limit": [2]})
        report = json.loads(self.call(*DECLARED, *args, 10, "--json"))
        self.assertEqual(report["fps_loss_budget"]["status"], "within")
        self.assertFalse(report["claims_hardware_run"])
        report = json.loads(self.call(*args, 10, "--json", code=3))
        self.assertEqual(report["fps_loss_budget"]["status"], "insufficient_evidence")
        self.assertEqual(report["fps_loss_budget"]["after_pairs_over_limit"], [])

    def test_invalid_options(self):
        for args in [["--pairs-file", "p", "--pair", "a", "b"], ["--pairs-file", "p", "--before", "a", "b"],
                     *(["--pair", "a", "b", "--max-fps-loss-pct", value]
                       for value in ("nan", "inf", "-1", "101"))]:
            with self.subTest(args=args), redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as error:
                hud.parse(args)
            self.assertEqual(error.exception.code, 2)

    def test_d3d9_off_on_uses_one_runtime_and_reported_returns(self):
        args = [*DECLARED, "--require-evidence"]
        for i in range(3):
            off = as_d3d9(capture("off", 2 * i + i % 2))
            on = as_d3d9(capture("on", 2 * i + 1 - i % 2))
            args += ["--pair", self.write(2 * i, off), self.write(2 * i + 1, on)]
        self.assertIn("Native | D3D9", self.call(*args))
        report = json.loads(self.call(*args, "--json"))
        self.assertFalse(report["limits"])
        self.assertEqual(report["groups"]["after"]["pairs"][0]["off"]["source"]["recorder"],
                         "native_d3d9")
        on["metadata"]["capture"]["return_tracking"]["D3D9"] = False
        self.write(5, on)
        self.assertIn("D3D9 results missing", self.call(*args, code=3))
        self.write(5, capture("on", 5))
        self.assertIn("Different runtimes", self.call(*args, code=1))

    def test_mixed_streams_need_selection_and_never_silently_pass(self):
        off = self.write(0, as_d3d9(capture("off"), mixed=True))
        on = self.write(1, as_d3d9(capture("on", 1), mixed=True))
        self.assertIn("Multiple streams", self.call("--pair", off, on, code=1))
        self.assertIn("Different runtimes", self.call("--pair", off + "#1", on + "#2", code=1))
        for stream, status in (("#1", "unavailable"), ("#2", "recorded")):
            report = json.loads(self.call("--pair", off + stream, on + stream, "--json"))
            self.assertTrue(any("Mixed DXGI and D3D9" in item for item in report["limits"]))
            pair = report["groups"]["after"]["pairs"][0]
            self.assertEqual(pair["off"]["calls"]["results"], status)

    def test_native_unanswered_calls_and_inconsistent_intervals(self):
        args = ["--pair", self.write(0, capture("off"))]
        data = capture("on", 1)
        run = data["runs"][0]
        run["extras"]["presents_without_result"] = 2
        self.assertIn("Refused calls", self.call(*args, self.write(1, data)))
        # The total duration is unchanged, but the two individual intervals are wrong.
        run["frames"][2]["present_ms"] += 3
        run["frames"][3]["present_ms"] -= 3
        self.assertIn("native counter", self.call(*args, self.write(1, data), code=1))

    def test_provenance_and_coverage(self):
        off = self.write(0, capture("off"))
        cases = [
            ("HUD changed", lambda d, c, r, h: h.update(hud_requested="changed")),
            ("HUD on", lambda d, c, r, h: h.update(hud_requested="off")),
            ("OBS request", lambda d, c, r, h: h.update(obs_requested=0)),
            ("OBS requests", lambda d, c, r, h: h.update(obs_requested=True)),
            ("recorder", lambda d, c, r, h: c.update(source="PresentMon")),
            ("recorder", lambda d, c, r, h: d["metadata"].pop("capture")),
            ("Reconstructed", lambda d, c, r, h: c.update(derived_intervals=True)),
            ("Synthetic", lambda d, c, r, h: r.update(runtime="Synthetic")),
            ("incompatible runtime", lambda d, c, r, h: r.update(runtime="D3D9")),
            ("incompatible runtime", lambda d, c, r, h: r.update(runtime="private-unknown")),
            ("identity", lambda d, c, r, h: r["id"].update(swap_chain="D3D9:0x1234")),
            ("edits", lambda d, c, r, h: r["extras"].update(edits=["cut"])),
            ("merges", lambda d, c, r, h: d["metadata"].update(sources=[{}])),
            ("identity", lambda d, c, r, h: r["id"].update(pid=0)),
            ("applications", lambda d, c, r, h: r["id"].update(application="private-different.exe")),
            ("sensor tracks", lambda d, c, r, h: r.update(sensors=[{"key": "private", "samples": []}])),
            ("finish normally", lambda d, c, r, h: c.update(end="stopped")),
            ("duration", lambda d, c, r, h: c.update(covered_s=1)),
            ("duration", lambda d, c, r, h: r.update(frames=r["frames"][:101])),
            ("requested durations", lambda d, c, r, h: c.update(duration_s=2.1)),
            ("losses", lambda d, c, r, h: c.update(events_lost=1)),
            ("losses", lambda d, c, r, h: c.update(buffers_lost=1)),
            ("losses", lambda d, c, r, h: r["extras"].update(intervals_lost=1)),
            ("invisible", lambda d, c, r, h: r["extras"].update(not_visible_presents=10)),
            ("counter", lambda d, c, r, h: r["frames"][1].update(qpc_ms=None)),
            ("counter", lambda d, c, r, h: r["frames"][2].update(qpc_ms=r["frames"][1]["qpc_ms"])),
            ("capture start", lambda d, c, r, h: c.update(qpc_start=1)),
            ("time order", lambda d, c, r, h: r["frames"][2].update(time_s=0)),
            ("Missing", lambda d, c, r, h: r["frames"][5].update(present_ms=None)),
            ("span", lambda d, c, r, h: r["frames"][5].update(present_ms=200)),
        ]
        for reason, change in cases:
            with self.subTest(reason=reason):
                data = capture("on", 1)
                meta = data["metadata"]
                change(data, meta["capture"], data["runs"][0], meta["rustcapx_desktop"])
                error = self.call("--pair", off, self.write(1, data), code=1)
                self.assertIn(reason, error)
                self.assertIn("pair 1 on", error)
                self.assertNotIn("private", error)
        self.assertIn("100 valid", self.call("--pair", off, self.write(1, capture("on", 1, 49)), code=1))

    def test_presentmon_loss_messages_and_unknown_counters(self):
        args = ["--source", "presentmon", "--pair", self.write(0, capture("off", console=True))]
        data = capture("on", 1, console=True)
        data["metadata"]["capture"].update(events_lost=None, buffers_lost=None)
        text = self.call(*args, self.write(1, data))
        self.assertIn("loss counters unavailable", text)
        data["warnings"] = ["PresentMon: warning: 12 ETW events were lost."]
        self.assertIn("losses", self.call(*args, self.write(1, data), code=1))
        data["warnings"] = []
        data["metadata"]["capture"]["pc_latency"] = True
        self.assertIn("latency settings", self.call(*args, self.write(1, data), code=1))


if __name__ == "__main__":
    unittest.main()

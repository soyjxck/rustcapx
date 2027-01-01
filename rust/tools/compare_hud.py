"""Compare saved RustCapX recordings of the same scene with the HUD off and on.

Repeat --pair OFF ON for each repetition. Add --before OFF ON pairs to measure how
the on-minus-off difference changed between two builds. Alternatively, supply a
--pairs-file CSV with columns stage,off,on. Append #N to a file name to choose a
stream, counting from 1. See rust/WINDOWS_VALIDATION.md.

Offline only. Uses the same import and analysis commands as qualify_windows.py.
"""
import argparse
import csv
import json
import math
import os
from pathlib import Path
import re
from statistics import median
import sys
import tempfile

import qualify_windows as q
from qualify_windows import EvidenceError, require


METRICS = ("avg_fps", "low1_fps", "mean_ms", "p99_ms")
MIN_PAIRS = 3
MIN_INTERVALS = 100
SCOPE = ("Separate runs, Present intervals only. Off/on refer to requested states. The files cannot prove "
         "HUD visibility, matching scenes, hardware, displayed FPS, latency or causation.")


def parse(arguments):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    inputs = parser.add_mutually_exclusive_group(required=True)
    inputs.add_argument("--pair", action="append", nargs=2, metavar=("OFF", "ON"),
                        help="two saved JSON recordings, repeat for each matched scene")
    inputs.add_argument("--pairs-file", type=Path, metavar="CSV",
                        help="read all pairs from a stage,off,on CSV with paths relative to the CSV")
    parser.add_argument("--before", action="append", nargs=2, metavar=("OFF", "ON"),
                        help="optional matching pairs from an earlier build")
    parser.add_argument("--source", choices=q.ROLES, default="native",
                        help="one collector for the whole comparison [default: native]")
    parser.add_argument("--origin", choices=("recorded", "synthetic"),
                        help="your statement about the origin of all inputs")
    parser.add_argument("--same-scene", action="store_true",
                        help="you kept the scene and other settings fixed")
    parser.add_argument("--mode", choices=("windowed", "borderless", "exclusive"),
                        help="the display mode you used throughout")
    parser.add_argument("--require-evidence", action="store_true",
                        help="exit with 3 for an unverified or insufficiently repeated comparison")
    parser.add_argument("--max-fps-loss-pct", type=float, metavar="PCT",
                        help="require evidence and limit each after pair's average Present FPS loss (0-100 percent)")
    parser.add_argument("--json", action="store_true", help="print JSON instead of text")
    parser.add_argument("--output", type=Path, metavar="FILE", help="save JSON to a new file")
    parser.add_argument("--cli", type=Path, metavar="FILE",
                        default=q.TARGET / "debug" / ("rustcapx-cli.exe" if os.name == "nt" else "rustcapx-cli"),
                        help="rustcapx-cli program [default: debug build]")
    options = parser.parse_args(arguments)
    if options.pairs_file and options.before:
        parser.error("put before pairs in --pairs-file or use --before with --pair")
    if options.max_fps_loss_pct is not None and not 0 <= options.max_fps_loss_pct <= 100:
        parser.error("--max-fps-loss-pct must be between 0 and 100")
    return options


def read_pairs(path):
    """Keep pair numbers in file order within each build. Never echo cell contents."""
    groups = {"before": [], "after": []}
    try:
        with path.open(encoding="utf-8-sig", newline="") as source:
            rows = csv.reader(source, strict=True)
            require(next(rows, None) == ["stage", "off", "on"],
                    "Expected a CSV header of stage,off,on")
            for row in rows:
                if not row:
                    continue
                require(len(row) == 3 and row[0] in groups and all(cell.strip() for cell in row[1:]),
                        f"CSV line {rows.line_num} needs before or after and two recording names")
                groups[row[0]].append(tuple(str(path.parent / name) for name in row[1:]))
    except (OSError, UnicodeError, csv.Error):
        raise EvidenceError("Cannot read --pairs-file as UTF-8 CSV") from None
    require(groups["after"], "Expected at least one after pair in --pairs-file")
    return groups["before"], groups["after"]


def recording_path(name):
    match = re.fullmatch(r"(.+\.json)(?:#([0-9]{1,9}))?", name, re.IGNORECASE)
    require(match and Path(match[1]).is_file(),
            "Expected an existing JSON recording, optionally followed by #N")
    return Path(match[1]), int(match[2]) if match[2] else None


def select(session, number):
    runs = session.get("runs")
    require(isinstance(runs, list) and runs
            and all(isinstance(q.table(run).get("frames"), list) for run in runs),
            "Expected a RustCapX recording with frames")
    require(number is not None or len(runs) == 1,
            "Multiple streams. Append #N to the file name to select the game stream")
    require(number is None or 1 <= number <= len(runs), "No such stream in the recording")
    return number or 1


def check_coverage(record, session):
    facts = record.facts
    time, rows, losses = facts["time"], facts["rows"], facts["losses"]
    duration, span = time["requested_s"], time["first_to_last_s"]
    require(time["end"] == "complete", "Recording did not finish normally")
    require(duration and duration > 0 and time["covered_s"] is not None
            and all(0.90 <= value / duration <= 1.10 for value in (span, time["covered_s"])),
            "Recording or selected stream does not cover the requested duration within 10%")
    require(losses["status"] != "reported" and not any(
        re.search(r"^PresentMon: warning: [1-9]\d* .*\b(lost|overflowed)\b", warning)
        for warning in session.get("warnings", [])),
        "Trace losses or unreadable rows reported")
    require(not rows["out_of_order"] and rows["valid_intervals"] >= MIN_INTERVALS,
            f"Need at least {MIN_INTERVALS} valid Present intervals in time order")
    require(all(q.is_interval(ms) for ms in record.values["present_ms"][1:]),
            "Missing or invalid Present intervals after the first row")
    require(abs(time["intervals_s"] - span) <= 0.02 * span,
            "Present intervals differ from the stream span by more than 2%")
    counter = record.counter_ms
    require(None not in counter and counter[0] >= q.BOOT_MS
            and all(a <= b for a, b in zip(counter, counter[1:]))
            and all(abs((tick - counter[0]) - (at - record.time_s[0]) * 1000) <= 1
                    for tick, at in zip(counter, record.time_s)),
            "Missing or inconsistent performance counter times")
    if calls := facts["calls"]:
        # Both native APIs stamp Present itself. PresentMon stamps CPU work.
        details = session["metadata"]["capture"]
        start, frequency = (q.whole(details.get(key)) for key in ("qpc_start", "qpc_frequency"))
        require(start and frequency and abs(counter[0] - start * 1000 / frequency
                                            - record.time_s[0] * 1000) <= 1,
                "Inconsistent native capture start")
        require(all(math.isclose(b - a, ms, abs_tol=0.001)
                    for a, b, ms in zip(counter, counter[1:], record.values["present_ms"][1:])),
                "Present intervals disagree with native counter times")
        api = facts["source"]["runtime"]
        require(not calls["invisible"], f"{api} reported invisible frames")
        require(not calls["refused_with_error"], f"{api} reported failed Present calls")
    return counter[0], counter[-1]


class Comparison:
    """Hold only summaries and private matching keys between recordings."""

    def __init__(self, options, connect):
        self.options = options
        self.connect = connect
        self.keys = {}
        self.windows = {}
        self.limits = []

    def match(self, what, value):
        require(self.keys.setdefault(what, value) == value, f"Different {what} across recordings")

    def inspect(self, name, state, work):
        path, requested = recording_path(name)
        role = self.options.source
        copy = work / "input.json"
        info = q.take(role, path, copy)
        require(info["sha256"] not in self.windows, "The same recording was supplied twice")
        cli = self.connect(self.options.cli, work)
        session = cli.archive(role, copy)
        number = select(session, requested)
        run = session["runs"][number - 1]
        metadata = q.table(session.get("metadata"))
        details = q.table(metadata.get("capture"))
        recorder = q.recorder(session)[0]
        expected = q.NATIVE_RUNTIMES if role == "native" else ("presentmon_console",)
        require(recorder in expected, "Wrong or unknown recorder. Check --source")
        if recorder == "native_dxgi_d3d9":
            self.limits.append("Mixed DXGI and D3D9 capture. Only the selected stream is compared. "
                               "Other streams may include the same frames.")
        require(not q.derived_intervals(metadata), "Reconstructed Present intervals")
        require("sources" not in metadata and "edits" not in q.table(run.get("extras")),
                "Use original recordings, without edits or merges")
        desktop_keys = [key for key in ("rustcapx_desktop", "rustcap_desktop") if key in metadata]
        require(len(desktop_keys) <= 1, "Ambiguous desktop requests")
        desktop = q.table(metadata[desktop_keys[0]]) if desktop_keys else {}
        hud, obs = desktop.get("hud_requested"), desktop.get("obs_requested")
        if desktop_keys:
            require(hud != "changed", "HUD changed during recording")
            require(hud == state, f"Expected a HUD {state} request")
            require(isinstance(obs, bool), "Invalid or missing OBS request")
            self.match("OBS requests", obs)
        else:
            self.limits.append("HUD and OBS requests absent in at least one input. "
                               "Off/on for that input comes only from argument order.")

        record = q.Recording(role, cli, session, number, "option" if requested else "only_run")
        facts = record.facts
        require(not facts["source"]["marked_synthetic"], "Synthetic run")
        api = facts["source"]["runtime"]
        if role == "presentmon":
            require(api in ("DXGI", "D3D9", "Other"), "Unknown or incompatible runtime")
        require(record.application and None not in record.stream
                and record.stream[0] == q.whole(details.get("pid")), "Missing or inconsistent game identity")
        first, last = check_coverage(record, session)
        present = facts["metrics"]["present"]
        require(math.isclose(present["avg_fps"], 1000 / present["mean_ms"], rel_tol=1e-9),
                "Average Present FPS disagrees with the mean interval")
        require(all(last < start or first > end for start, end in self.windows.values()),
                "Overlapping counter times. Use distinct runs from the same Windows boot")
        self.windows[info["sha256"]] = (first, last)
        self.match("applications", record.application)
        self.match("runtimes", record.runtime)
        self.match("requested durations", facts["time"]["requested_s"])
        tracks = {track["key"] for part in session["runs"] for track in part.get("sensors", [])}
        self.match("sensor tracks", tracks)
        for label in ("cpu", "gpu"):
            if session.get(label):
                self.match(f"{label.upper()} labels", session[label].strip().casefold())
        if role == "presentmon":
            self.match("PresentMon programs", details.get("executable"))
            self.match("PC latency settings", details.get("pc_latency"))
        if facts["losses"]["status"] == "unknown":
            self.limits.append("Trace loss counters unavailable.")
        if calls := facts["calls"]:
            if not q.reliable_returns(facts):
                self.limits.append(f"{api} results missing for over 1% of calls or unknown. "
                                   "Refused calls could count as frames.")
            elif calls["invisible"] is None or calls["refused_with_error"] is None:
                self.limits.append(f"{api} failed or invisible Present counts unknown.")
        if "sensors_failed" in facts["notes"] or "sensor_truncation" in facts["notes"]:
            self.limits.append("Incomplete sensor data. Check that telemetry was the same throughout.")
        if facts["origin"]["labels"]["generated"] or facts["origin"]["presents_per_burst"]:
            self.limits.append("Generated frames or Present bursts. Inspect display timing separately.")
        return {
            "input": info, "hud_requested": hud, "obs_requested": obs,
            **{key: facts[key] for key in ("run", "source", "time", "rows", "losses", "calls", "origin", "notes")},
            "metrics": {key: present[key] for key in METRICS},
        }

    def group(self, stage, files):
        if len(files) < MIN_PAIRS:
            self.limits.append(f"{stage} has fewer than {MIN_PAIRS} pairs.")
        pairs = []
        for index, names in enumerate(files, 1):
            pair = {}
            for state, name in zip(("off", "on"), names):
                try:
                    with tempfile.TemporaryDirectory(prefix="hud-comparison-", dir=q.TARGET) as folder:
                        pair[state] = self.inspect(name, state, Path(folder))
                except EvidenceError as error:
                    raise EvidenceError(f"{stage} pair {index} {state}: {error}") from None
            off, on = (pair[key]["metrics"] for key in ("off", "on"))
            pair["delta"] = {key: on[key] - off[key] for key in METRICS}
            pair["fps_change_pct"] = 100 * pair["delta"]["avg_fps"] / off["avg_fps"]
            pairs.append(pair)
        summary = {state: {key: describe([pair[state]["metrics"][key] for pair in pairs])
                           for key in METRICS} for state in ("off", "on")}
        summary["delta"] = {key: describe([pair["delta"][key] for pair in pairs]) for key in METRICS}
        summary["fps_change_pct"] = describe([pair["fps_change_pct"] for pair in pairs])
        return {"pairs": pairs, "summary": summary}

    def check_order(self, groups):
        # A recording from either build can break up a pair. Use counter order,
        # keeping report rows and pair numbers in the order the user supplied.
        rank = {key: i for i, key in enumerate(sorted(self.windows, key=self.windows.get))}
        for stage, group in groups.items():
            changes = {"off": [], "on": []}
            for index, pair in enumerate(group["pairs"], 1):
                off, on = (pair[state]["input"]["sha256"] for state in ("off", "on"))
                first, second = sorted((off, on), key=rank.get)
                pair["first"] = "off" if first == off else "on"
                changes[pair["first"]].append(pair["fps_change_pct"])
                pair["gap_s"] = round((self.windows[second][0] - self.windows[first][1]) / 1000, 6)
                pair["intervening_runs"] = rank[second] - rank[first] - 1
                if pair["intervening_runs"]:
                    self.limits.append(f"{stage} pair {index} has other recordings between off and on.")
            group["summary"]["by_first"] = {
                state: {"count": len(values), "fps_change_pct": describe(values) if values else None}
                for state, values in changes.items()
            }
            off_count, on_count = len(changes["off"]), len(changes["on"])
            if len(group["pairs"]) > 1 and min(off_count, on_count) == 0:
                self.limits.append(f"{stage} always ran the same condition first. Order may bias the result.")
            elif abs(off_count - on_count) > 1:
                self.limits.append(f"{stage} has unbalanced order ({off_count} off first, {on_count} on first). "
                                   "Order may bias the result.")

    def report(self):
        options = self.options
        earlier, current = options.before, options.pair
        if options.pairs_file:
            earlier, current = read_pairs(options.pairs_file)
        if options.origin != "recorded" or not options.same_scene or not options.mode:
            self.limits.append("Recorded origin, matched scene and mode have not all been declared.")
        with tempfile.TemporaryDirectory(prefix="hud-comparison-", dir=q.TARGET) as folder:
            version = self.connect(options.cli, Path(folder)).version()
        groups = {}
        if earlier:
            groups["before"] = self.group("before", earlier)
        groups["after"] = self.group("after", current)
        self.check_order(groups)
        change = None
        if earlier:
            before, after = (groups[stage]["summary"] for stage in ("before", "after"))
            change = {state: {key: after[state][key]["median"] - before[state][key]["median"]
                              for key in METRICS} for state in ("off", "on", "delta")}
            change["fps_change_percentage_points"] = (after["fps_change_pct"]["median"]
                                                      - before["fps_change_pct"]["median"])
        budget = None
        if options.max_fps_loss_pct is not None:
            exceeded = [index for index, pair in enumerate(groups["after"]["pairs"], 1)
                        if pair["fps_change_pct"] < -options.max_fps_loss_pct]
            status = "exceeded" if exceeded else "within"
            budget = {"max_fps_loss_pct": options.max_fps_loss_pct, "after_pairs_over_limit": exceeded,
                      "status": "insufficient_evidence" if self.limits else status}
        return {
            "format": "rustcapx-hud-comparison", "version": 1, "rustcapx-cli": version,
            "scope": SCOPE, "claims_hardware_run": False,
            "declared": {"origin": options.origin, "same_scene": options.same_scene, "mode": options.mode},
            "groups": groups, "after_minus_before": change,
            "fps_loss_budget": budget,
            "limits": list(dict.fromkeys(self.limits)),
        }


def describe(values):
    return {"median": median(values), "min": min(values), "max": max(values)}


def render(report):
    def show_stat(stat):
        return f"{stat['median']:.3f} [{stat['min']:.3f}, {stat['max']:.3f}]"

    result = "Descriptive only" if report["limits"] else "Repeated comparison"
    declared = report["declared"]
    lines = [f"{result} | mode {declared['mode'] or 'unknown'} | origin {declared['origin'] or 'unknown'}",
             SCOPE]
    source = report["groups"]["after"]["pairs"][0]["off"]["source"]
    collector = "Native" if source["recorder"] in q.NATIVE_RUNTIMES else "PresentMon"
    lines.append(f"{collector} | {source['runtime']}")
    lines += [f"- {reason}" for reason in report["limits"]]
    for stage, group in report["groups"].items():
        label = stage.upper() if report["after_minus_before"] else "PAIRS"
        lines += ["", f"{label:<12}  Present FPS         change     gap (s)    span (s)      valid intervals",
                  "pair   first    off -> on         on vs off             off / on      off / on"]
        for i, pair in enumerate(group["pairs"], 1):
            a, b = pair["off"], pair["on"]
            lines.append(f"{i:>4}   {pair['first']:<4} {a['metrics']['avg_fps']:7.2f} -> "
                         f"{b['metrics']['avg_fps']:7.2f}    {pair['fps_change_pct']:+7.2f}% "
                         f"{pair['gap_s']:9.2f}   "
                         f"{a['time']['first_to_last_s']:.2f} / {b['time']['first_to_last_s']:.2f}"
                         f"   {a['rows']['valid_intervals']} / {b['rows']['valid_intervals']}")
        summary = group["summary"]
        lines += ["", "Median [min, max] across pairs",
                  f"{'metric':<12}{'off':<30}{'on':<30}on minus off"]
        for key in METRICS:
            lines.append(f"{key:<12}" + "".join(f"{show_stat(summary[state][key]):<30}"
                                                 for state in ("off", "on", "delta")).rstrip())
        lines.append(f"Present FPS change (%)   {show_stat(summary['fps_change_pct'])}")
        for first, subset in summary["by_first"].items():
            stat = subset["fps_change_pct"]
            lines.append(f"  {first:>3} first (n={subset['count']})      {show_stat(stat) if stat else '-'}")
    if change := report["after_minus_before"]:
        lines += ["", "AFTER minus BEFORE   Change in medians",
                  f"{'metric':<12}{'off':>12}{'on':>12}{'on minus off':>18}"]
        for key in METRICS:
            lines.append(f"{key:<12}{change['off'][key]:+12.3f}{change['on'][key]:+12.3f}"
                         f"{change['delta'][key]:+18.3f}")
        lines.append(f"Present FPS change shifted {change['fps_change_percentage_points']:+.3f} percentage points")
    if budget := report["fps_loss_budget"]:
        status = budget["status"].replace("_", " ")
        lines += ["", f"Observed after pairs | Present FPS loss limit {budget['max_fps_loss_pct']}% | {status}"]
        if budget["after_pairs_over_limit"]:
            lines.append("After pairs over the limit | " + ", ".join(map(str, budget["after_pairs_over_limit"])))
    return "\n".join(lines) + "\n"


def main(arguments=None, connect=q.RustCapXCli):
    options = parse(arguments)
    try:
        q.TARGET.mkdir(exist_ok=True)
        report = Comparison(options, connect).report()
        data = json.dumps(report, indent=2, allow_nan=False) + "\n"
        if options.output:
            q.save(options.output, data.encode("ascii"))
        q.show(data if options.json else render(report))
    except EvidenceError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    except OSError:
        print("error: Cannot prepare local recording copies", file=sys.stderr)
        return 1
    if budget := report["fps_loss_budget"]:
        return 0 if budget["status"] == "within" else 3
    return 3 if options.require_evidence and report["limits"] else 0


if __name__ == "__main__":
    sys.exit(main())

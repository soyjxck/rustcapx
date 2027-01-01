"""Show side by side what a native and a PresentMon recording can prove. Offline only.

Reads one or two finished recordings through rustcapx-cli and never makes one. The only commands it runs
are 'rustcapx-cli import' and 'rustcapx-cli analyze', on private copies under target/ that it deletes at the end.

Two recordings are paired only if their rows show the same Present calls on one performance
counter. All others are independent. Their figures stand side by side without a difference,
because they describe two moments and even equal values say nothing about the collectors.

Reports leave out names, IDs, dates and paths unless --include-labels asks for them. The guide is
rust/WINDOWS_VALIDATION.md. Needs Python 3.10 or later and a built rustcapx-cli, nothing else.
"""
import argparse
from bisect import bisect_left
from collections import Counter
import hashlib
import json
import math
import os
from pathlib import Path
import re
import statistics
import subprocess
import sys
import tempfile
import textwrap

ROOT = Path(__file__).resolve().parents[2]
TARGET = ROOT / "target"
ROLES = {"native": "native", "presentmon": "PresentMon"}
TIMINGS = ("present", "display", "application")
SCOPE = ("Offline analysis of finished recordings. This tool started no trace, game, driver or "
         "sensor, and its report does not show that an RTX 4090 was tested.")

# Bounds. Two minutes with 1,000 rows per second stay within all of them.
MIB = 1 << 20
MAX_INPUT_BYTES = 256 * MIB
MAX_ARCHIVE_BYTES = 128 * MIB
MAX_RESULT_BYTES = 8 * MIB
MAX_ROWS = 300_000
TIMEOUT_S = 180

# Conventions of this tool, not of Windows or PresentMon. Every report repeats them.
RULES = {
    # Starts further apart are never the same call. Two trace sessions stamp a call separately,
    # usually within microseconds.
    "match_ms": 0.25,
    # The P99 of the differences between the intervals of the same calls may reach this.
    "agree_ms": 0.1,
    # This part of the calls on either side needs a partner for an agreement.
    "agree_share": 0.99,
    # With fewer partners, overlapping recordings do not show the same calls at all.
    "aligned_share": 0.5,
    "min_compared_intervals": 100,
}

METRICS = ("valid", "missing", "avg_fps", "p1_fps", "low1_fps", "p01_fps", "low01_fps",
           "mean_ms", "p99_ms", "p999_ms", "max_ms", "stddev_ms", "stutter_pct")
# With fewer intervals, a figure about the slowest frames rests on a single one.
MIN_INTERVALS = {"p1_fps": 100, "low1_fps": 100, "p99_ms": 100,
                 "p01_fps": 1000, "low01_fps": 1000, "p999_ms": 1000}

# What a row can tell, by the field of the Rust model.
CHANNELS = {
    "present_interval": "present_ms",
    "time_in_present": "in_present_ms",
    "display_interval": "display_ms",
    "time_to_display": "until_displayed_ms",
    "frame_origin": "frame_type",
    "drop_status": "dropped",
    "cpu_busy": "cpu_busy_ms",
    "gpu_busy": "gpu_busy_ms",
    "pc_latency": "latency_ms",
    "animation_error": "animation_ms",
    "present_mode": "present_mode",
}
# What the start and the return of a Present call can never tell. They can tell the other three.
NOT_NATIVE = [name for name in CHANNELS
              if name not in ("present_interval", "time_in_present", "cpu_busy")]
# What is compared for the same calls, by the field of the Rust model.
COMPARED = {"interval_difference_ms": "present_ms",
            "time_in_present_difference_ms": "in_present_ms"}

# The labels of FrameKind in rust/src/model.rs.
GENERATED = {"generated", "frame generated", "amd afmf", "amd_afmf", "amd fsr-fg", "amd fsr fg",
             "intel xess-fg", "intel xess fg", "nvidia dlss-fg", "nvidia dlss fg",
             "fsr-fg", "xess-fg", "dlss-fg"}
ORIGINS = ("application", "generated", "repeated", "unknown", "unlabelled")

# Name and kind of the readings that rustcapx-cli takes itself, as in rust/src/telemetry.rs. All other tracks
# are only counted. The two of Windows stand in for those of NVML if no card answers that.
SENSORS = {
    ("gpu core", "load"): "gpu_load",
    ("gpu power", "power"): "gpu_power",
    ("gpu core", "temperature"): "gpu_temperature",
    ("gpu core", "clock"): "gpu_core_clock",
    ("gpu memory", "clock"): "gpu_memory_clock",
    ("gpu memory used", "data"): "gpu_memory_used",
    ("gpu memory total", "data"): "gpu_memory_total",
    ("gpu fan target", "control"): "gpu_fan_target",
    ("gpu 3d engine", "load"): "windows_gpu_3d_load",
    ("gpu dedicated memory used", "data"): "windows_gpu_memory_used",
    ("cpu total", "load"): "cpu_load",
    ("ram used", "data"): "ram_used",
    ("ram total", "data"): "ram_total",
    ("ram usage", "load"): "ram_load",
}

# How the calls of a native run ended, by the counts in its extras.
CALLS = {
    "refused_while_busy": "still_drawing_presents",
    "refused_with_error": "failed_presents",
    "invisible": "not_visible_presents",
    "without_result": "presents_without_result",
}

# Import notes can quote names and paths. The report only has their kinds.
NOTES = (
    ("event_loss", "Windows lost"),
    ("event_loss_unknown", "Windows did not say whether"),
    ("ended_early", "The recording ends after"),
    ("several_streams", "each a run of its own"),
    ("late_start", "did not confirm in time that its"),
    ("no_call_results", "refused count as frames here"),
    ("mixed_runtimes", "DXGI and D3D9 calls are timed separately"),
    ("some_call_results_missing", "It is unknown how some Present calls ended"),
    ("calls_refused", "refused Present calls with an error"),
    ("calls_invisible", "frames were not visible"),
    ("calls_without_start", "Present calls ended that nobody saw begin"),
    ("last_rows_missing", "last frames may be missing"),
    ("rows_sorted", "The frames were sorted"),
    ("rows_unreadable", "that could not be read"),
    ("sensor_clock_approximate", "No common performance clock for sensor data"),
    ("sensors_failed", "System sensors unavailable"),
    ("sensors_failed", "System sensors returned no readings"),
    ("sensors_failed", "HWiNFO unavailable"),
    ("sensors_failed", "Logical CPU loads unavailable"),
    ("sensors_failed", "Logical processor loads are missing"),
    ("sensors_failed", "Logical processor loads stopped early"),
    ("sensors_failed", "logical processors never had a valid load"),
    ("cpu_limit", "logical processors were recorded"),
    ("sensor_truncation", "too long to keep the loads of all logical processors"),
    ("cpu_topology_unknown", "Logical processors are only numbered"),
    ("sensors_failed", "HWiNFO had no readings"),
    ("sensors_failed", "HWiNFO was not read after"),
    ("hwinfo_unlocked", "readings of HWiNFO were copied without its lock"),
    ("unknown_units", "readings of HWiNFO were left out"),
    ("sensor_truncation", "too long to keep all readings of HWiNFO"),
    ("sensors_failed", "readings are missing"),
    ("sensors_failed", "readings stopped early"),
    ("nvidia_missing", "Temperature, power and clocks of the NVIDIA card are missing"),
    ("sensor_truncation", "too long to keep all sensor readings"),
    ("sensors_outside", "No sensor readings overlapped"),
    ("uneven_time", "Time and present intervals do not agree"),
    ("no_time_column", "has no time column"),
    ("few_frames", "too low for percentiles"),
)

ENDS = ("complete", "stopped", "frame limit", "trace session ended", "process exited",
        "process stopped presenting", "first frame too late", "PresentMon exited",
        "output unusable")
RUNTIMES = {None: "unknown", "dxgi": "DXGI", "d3d9": "D3D9", "other": "Other",
            "synthetic": "Synthetic"}
NATIVE_SOURCES = {
    "RustCapX (DXGI events)": "native_dxgi",
    "CapFrameX (DXGI events)": "native_dxgi",
    "RustCap (DXGI events)": "native_dxgi",
    "RustCap (D3D9 events)": "native_d3d9",
    "RustCap (DXGI and D3D9 events)": "native_dxgi_d3d9",
    "RustCapX (D3D9 events)": "native_d3d9",
    "RustCapX (DXGI and D3D9 events)": "native_dxgi_d3d9",
}
NATIVE_RUNTIMES = {"native_dxgi": ("DXGI",), "native_d3d9": ("D3D9",),
                   "native_dxgi_d3d9": ("DXGI", "D3D9")}
SOURCE_STATUS = {**dict.fromkeys(NATIVE_RUNTIMES, "confirmed"), "presentmon_console": "confirmed",
                 "presentmon_table": "by_columns", "unknown": "declared"}

CPU_START_COLUMNS = {"cpustartqpctimeinms", "cpustartqpctime"}
PRESENTMON_CLOCKS = CPU_START_COLUMNS | {"cpustarttimeinms", "cpustarttime", "timeinms", "qpctime"}
# No game presents within a second of the start of Windows, so this is no performance counter.
BOOT_MS = 1000.0


class EvidenceError(Exception):
    """Why there is no report. The text never has a path or a label of a recording."""


def require(condition, message):
    if not condition:
        raise EvidenceError(message)


# ------------------------------------------------------------------------------------------------
# Input
# ------------------------------------------------------------------------------------------------

class RustCapXCli:
    """The two commands this tool runs. Neither records, measures a timer or reads hardware."""

    def __init__(self, program, work):
        require(program.is_file(), "Build rustcapx-cli first or pass --cli FILE")
        self.program, self.work = program.resolve(), work

    def call(self, *arguments):
        """The output of rustcapx-cli, or None if it failed."""
        try:
            done = subprocess.run([self.program, *arguments], cwd=self.work, capture_output=True,
                                  stdin=subprocess.DEVNULL, timeout=TIMEOUT_S)
        except subprocess.TimeoutExpired:
            raise EvidenceError(f"rustcapx-cli did not finish within {TIMEOUT_S} s") from None
        except OSError:
            raise EvidenceError("rustcapx-cli could not be started") from None
        return done.stdout if done.returncode == 0 else None

    def version(self):
        text = (self.call("--version") or b"").decode("ascii", "replace").strip()
        require(re.fullmatch(r"rustcapx-cli \d+\.\d+\.\d+\S*", text), "--cli does not name the rustcapx-cli program")
        return text

    def archive(self, role, source):
        """The complete recording as rustcapx-cli reads it, with the details of its capture."""
        target = self.work / f"{role}.rustcapx.json"
        require(self.call("import", source, "--archive", "--output", target) is not None,
                f"rustcapx-cli cannot read the {ROLES[role]} recording. 'rustcapx-cli analyze FILE' says why")
        require(target.stat().st_size <= MAX_ARCHIVE_BYTES,
                f"The {ROLES[role]} recording is too long for this tool. Two minutes are enough")
        return decode(role, target.read_bytes())

    def analyze(self, role, run, timing, span=None):
        """The results of a run, either all of it with its sensors or only a part."""
        part = ["--range", f"{span[0]!r}..{span[1]!r}"] if span else ["--sensors"]
        result = self.call("analyze", f"{role}.rustcapx.json", "--run", str(run),
                           "--timing", timing, *part, "--json")
        require(result is not None and len(result) <= MAX_RESULT_BYTES,
                f"rustcapx-cli cannot analyze the {ROLES[role]} recording")
        runs = decode(role, result).get("runs")
        require(isinstance(runs, list) and len(runs) == 1 and isinstance(runs[0], dict),
                f"rustcapx-cli returned unknown results for the {ROLES[role]} recording")
        return runs[0]


def decode(role, data):
    def refuse(name):
        raise ValueError(name)

    try:
        value = json.loads(data, parse_constant=refuse)
    except (ValueError, RecursionError):
        value = None
    require(isinstance(value, dict), f"rustcapx-cli returned no usable data for the {ROLES[role]} recording")
    return value


def take(role, path, copy):
    """Copies an input while hashing it, so that the report is about exactly these bytes."""
    digest, size = hashlib.sha256(), 0
    try:
        with path.open("rb") as source, copy.open("xb") as target:
            while block := source.read(MIB):
                size += len(block)
                require(size <= MAX_INPUT_BYTES,
                        f"The {ROLES[role]} recording is larger than {MAX_INPUT_BYTES // MIB} MiB")
                digest.update(block)
                target.write(block)
    except OSError:
        raise EvidenceError(f"The {ROLES[role]} recording could not be copied") from None
    return {"sha256": digest.hexdigest(), "bytes": size, "format": path.suffix[1:].lower()}


def finite(value):
    """A finite number, or None for anything else. A JSON boolean is no number."""
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    return float(value) if math.isfinite(value) else None


def whole(value):
    """A count, or None if the recording does not tell it. That is never the same as 0."""
    known = isinstance(value, int) and not isinstance(value, bool) and value >= 0
    return value if known else None


def table(value):
    return value if isinstance(value, dict) else {}


def is_interval(ms):
    """The rule of rustcapx-cli: one nanosecond to one day."""
    return ms is not None and 1e-6 <= ms <= 86_400_000


def r8(values, probability):
    """Hyndman and Fan's type 8, as in the percentiles of rustcapx-cli."""
    data = sorted(values)
    rank = (len(data) + 1 / 3) * probability + 1 / 3
    if rank <= 1:
        return data[0]
    if rank >= len(data):
        return data[-1]
    below = math.floor(rank)
    return data[below - 1] + (data[below] - data[below - 1]) * (rank - below)


# ------------------------------------------------------------------------------------------------
# One recording
# ------------------------------------------------------------------------------------------------

def recorder(session):
    """Who recorded a file, what places its rows in time and what its performance counter marks."""
    metadata = table(session.get("metadata"))
    source = table(metadata.get("capture")).get("source")
    if isinstance(source, str) and source in NATIVE_SOURCES:
        return NATIVE_SOURCES[source], "present_start", "present_start"
    if source == "PresentMon":
        return "presentmon_console", "cpu_start", "cpu_start"

    csv = table(metadata.get("csv"))
    fields = table(csv.get("fields"))
    clock, counter = (str(fields.get(name) or "").lower() for name in ("time_s", "qpc_ms"))
    found = "presentmon_table" if {clock, counter} & PRESENTMON_CLOCKS else "unknown"
    if clock.startswith("cpustart"):
        base = "cpu_start"
    else:
        base = "sum_of_intervals" if csv and not clock else "recorded_time"
    if counter in CPU_START_COLUMNS:
        return found, base, "cpu_start"
    # PresentMon 1 stamps the Present call. A raw export of rustcapx-cli has the column QPCTimeInMs, which
    # does not say whose counter it was, so it stays unknown.
    return found, base, "present_start" if counter == "qpctime" else "unknown"


def present_starts(frames, counter_ms, marks):
    """The counter time of every Present call that the rows tell, with its row, in order of time.

    A native row is stamped at the call. PresentMon 2 stamps the start of the CPU work, which ends
    with the call: CPU start + MsCPUBusy. Without a busy time, as for a frame that the application
    did not present, it writes 0. The call of such a row is unknown and must not be guessed.
    """
    if marks not in ("present_start", "cpu_start"):
        return []
    starts = []
    for row, (frame, at) in enumerate(zip(frames, counter_ms)):
        busy = finite(frame.get("cpu_busy_ms")) or 0.0 if marks == "cpu_start" else 0.0
        if at is None or at < BOOT_MS or (marks == "cpu_start" and busy <= 0):
            continue
        starts.append((at + busy, row))
    return sorted(starts)


def origin(label):
    """Who made a frame, as far as its label tells. The rules are those of FrameKind."""
    label = str(label or "").strip().lower()
    if label in ("application", "repeated"):
        return label
    if label in GENERATED:
        return "generated"
    return "unlabelled" if label in ("", "na", "notset", "unspecified") else "unknown"


def derived_intervals(metadata):
    """Recognize reconstructed Present spacing in both live records and imported tables."""
    if table(metadata.get("capture")).get("derived_intervals") is True:
        return True
    fields = table(table(metadata.get("csv")).get("fields"))
    column = str(fields.get("present_ms") or "").lower()
    return "+" in column and "cpubusy" in column


def observed(role, frames, derived=False):
    """How many rows have each value, and what it means if none has."""
    def is_known(channel, frame):
        value = frame.get(CHANNELS[channel])
        if channel == "frame_origin":
            return origin(value) != "unlabelled"
        if channel in ("cpu_busy", "gpu_busy"):
            # PresentMon writes 0 for a busy time it does not have.
            return (finite(value) or 0) > 0
        return value is not None

    channels = {}
    for channel in CHANNELS:
        rows = sum(is_known(channel, frame) for frame in frames)
        if rows:
            # The first row of a stream has no interval.
            status = "measured" if rows >= len(frames) - 1 else "partial"
            if channel == "present_interval" and derived:
                status = "derived"
        else:
            status = "not_observable" if role == "native" and channel in NOT_NATIVE else "absent"
        channels[channel] = {"status": status, "rows": rows}
    return channels


def check_role(role, found, channels):
    """Refuses a file that cannot be what its option says. Swapped files would look convincing."""
    if role == "presentmon":
        require(found not in NATIVE_RUNTIMES, "--presentmon got a native recording")
    elif found not in NATIVE_RUNTIMES:
        foreign = any(channels[name]["rows"] for name in NOT_NATIVE)
        require(found == "unknown" and not foreign,
                "--native got a file with a PresentMon clock or with values that Present calls "
                "cannot tell")


def losses(session, run, found):
    """What was lost while recording. None stands for a count the file does not have."""
    details = table(table(session.get("metadata")).get("capture"))
    # rustcapx-cli writes this count of a native run only if it is not 0.
    default = 0 if found in NATIVE_RUNTIMES else None
    counts = {
        "events": whole(details.get("events_lost")),
        "buffers": whole(details.get("buffers_lost")),
        "notices": whole(details.get("loss_notices")),
        "intervals": whole(table(run.get("extras")).get("intervals_lost", default)),
        "returns_without_start": whole(details.get("returns_without_start")),
        "unreadable_rows": whole(details.get("rows_unreadable")),
    }
    if found in NATIVE_RUNTIMES:
        # Session-wide omissions cannot be assigned safely to the other API.
        for key in ("results_unreadable", "calls_forgotten", "calls_left_out"):
            if count := whole(details.get(key)):
                counts[key] = count
    total = sum(len(part.get("frames", [])) for part in session.get("runs", []))
    # A single return can belong to a call in progress as the trace began.
    # Keep the count, but apply the same threshold as the desktop series.
    too_many = (counts["returns_without_start"] or 0) > max(1, total // 100)
    if too_many or any(v for k, v in counts.items() if k != "returns_without_start"):
        status = "reported"
    elif counts["events"] == counts["buffers"] == 0:
        status = "none_reported"
    else:
        status = "unknown"
    return {"status": status, **counts}


def calls(session, run, found):
    """How the Present calls ended. Only the native collector tells, and only if Windows did."""
    if found not in NATIVE_RUNTIMES:
        return None
    details = table(table(session.get("metadata")).get("capture"))
    results = details.get("results")
    if results not in ("recorded", "missing", "unavailable"):
        results = None
    # A session-wide success can belong entirely to the other runtime. Old
    # DXGI archives only have results, and remain unambiguous without the map.
    if "return_tracking" in details or found == "native_dxgi_d3d9":
        tracked = table(details.get("return_tracking")).get(RUNTIMES.get(runtime_of(run)))
        if tracked is False:
            results = "unavailable"
        elif tracked is not True:
            results = None
    extras = table(run.get("extras"))
    frames = run["frames"]
    # Do not borrow another stream's successful returns. Every native row
    # with a matching return has a measured (possibly zero) time in Present.
    unanswered = whole(extras.get("presents_without_result", 0))
    if results == "recorded" and unanswered is not None:
        missing = sum(finite(frame.get("in_present_ms")) is None for frame in frames)
        unanswered = max(unanswered, missing)
        if unanswered >= len(frames):
            results = "missing"
    elif "presents_without_result" not in extras:
        unanswered = None
    # A count of 0 is left out of the extras. Without results it would be a guess.
    default = 0 if results == "recorded" else None
    counts = {name: whole(extras.get(field, default)) for name, field in CALLS.items()}
    return {"results": results, **counts, "without_result": unanswered}


def reliable_returns(capture):
    """Apply the same tolerance to unanswered calls as the desktop series."""
    calls = capture["calls"]
    return (calls["results"] == "recorded" and calls["without_result"] is not None
            and calls["without_result"] <= capture["rows"]["total"] // 100)


def kinds_of_notes(session):
    kinds = Counter()
    for note in session.get("warnings") or []:
        # Earlier previews used these wordings.
        note = str(note).replace("Windows did not report how some Present calls ended",
                                 "It is unknown how some Present calls ended")
        note = note.replace("Sensor sampling", "System sensors unavailable")
        kinds[next((kind for kind, part in NOTES if part in note), "other")] += 1
    return dict(sorted(kinds.items()))


def gpu_feed(key, label):
    """Choose categories from a fixed list. Keep actual device IDs local to the comparison."""
    match = re.match(r"^/gpu-(nvidia|hwinfo|windows)/([^/]{1,128})/", key)
    if match:
        source, device = match.groups()
        if source == "hwinfo" and device.startswith("i"):
            source = "hwinfo_integrated"
        return source, device
    return "other", label.split(maxsplit=1)[0]


def sensors(session, run, analysis, notes):
    """Which readings there are and how much of the run they cover. Their values stay out."""
    tracks = [table(track) for track in analysis.get("sensors") or []]
    found, feeds, logical = {}, {}, 0
    for track in tracks:
        name = str(track.get("name") or "").strip().lower()
        kind = str(track.get("kind") or "").strip().lower()
        key = str(track.get("key") or "").strip().lower()
        if kind == "load" and re.fullmatch(r"/cpu-logical/[0-9]+/load/0", key):
            logical += 1
            continue
        label = re.sub(r"^gpu[0-9]+ ", "gpu ", name.removesuffix(" (hwinfo)"))
        if key.startswith("/gpu-hwinfo/") and label == "gpu tbp":
            label = "gpu power"
        group = SENSORS.get((label, kind))
        if group is None:
            continue
        target = found
        if label.startswith("gpu "):
            target = feeds.setdefault(gpu_feed(key, name), {})
        target.setdefault(group, {
            "readings": whole(track.get("valid")),
            "missing": whole(track.get("missing")),
            "coverage": finite(track.get("coverage")),
            "longest_gap_s": finite(track.get("longest_gap_s")),
        })
    # A GPU without a temperature counter must not borrow one from another
    # device. Windows, NVML and HWiNFO do not share their adapter numbering.
    provider = None
    if feeds:
        priority = {"hwinfo_integrated": 1, "windows": 2, "hwinfo": 3, "nvidia": 4}

        def rank(feed):
            readings = feeds[feed]
            activity = readings.get("gpu_load") or readings.get("windows_gpu_3d_load") or {}
            return (priority.get(feed[0], 0),
                    activity.get("coverage") or 0, len(readings))
        selected = max(feeds, key=rank)
        provider = selected[0]
        found.update(feeds[selected])
    if tracks:
        status = "recorded"
    elif run.get("sensors") or "sensors_failed" in notes:
        status = "no_readings"
    elif any(other.get("sensors") for other in session["runs"]):
        # The requested stream may overlap a more complete stream.
        status = "another_run"
    else:
        status = "absent"
    return {"status": status, "known": {kind: found.get(kind) for kind in SENSORS.values()},
            "gpu_feed": provider, "gpu_feeds": len(feeds), "logical_processors": logical,
            "others": len(tracks) - len(found) - logical}


def gpu_label(session):
    """A label is text in a file. It never proves which card rendered the frames."""
    name = str(session.get("gpu") or "").strip().lower()
    if not name:
        return "absent"
    # The RTX 4090 D is a smaller chip, and so is the one for laptops.
    if not re.search(r"rtx\s*4090\b(?!\s*d\b)", name):
        return "another_gpu"
    return "rtx_4090_laptop" if "laptop" in name else "rtx_4090"


def figures(role, analysis, timing):
    """The results of rustcapx-cli, or None if the run has no such intervals.

    Where labels do not separate the frames of the application, rustcapx-cli falls back to Present timing
    and says so. Those are no application figures.
    """
    found = analysis.get("metrics")
    if found is None or analysis.get("timing") != timing:
        return None
    require(all(finite(table(found).get(name)) is not None for name in METRICS),
            f"rustcapx-cli returned unknown figures for the {ROLES[role]} recording")
    return {name: found[name] for name in METRICS}


def cross_check(role, intervals, metrics):
    """This tool and rustcapx-cli both read the archive and have to see the same intervals in it."""
    if metrics is None or not intervals:
        same = metrics is None and not intervals
    else:
        same = (metrics["valid"] == len(intervals)
                and math.isclose(metrics["mean_ms"], statistics.fmean(intervals), rel_tol=1e-9)
                and math.isclose(metrics["p99_ms"], r8(intervals, 0.99), rel_tol=1e-9))
    require(same, f"rustcapx-cli and its archive disagree about the {ROLES[role]} recording")


def runtime_of(run):
    return str(run.get("runtime") or "").strip().lower() or None


def stream(run):
    """PID, address and runtime. A single address can belong to both APIs."""
    name = table(run.get("id"))
    runtime = runtime_of(run)
    address = str(name.get("swap_chain") or "").strip()
    # RustCapX qualifies a D3D9 address only if it collided with a DXGI one.
    if runtime == "d3d9":
        address = address.removeprefix("D3D9:")
    valid = re.fullmatch(r"(?:0[xX])?[a-fA-F0-9]{1,16}", address)
    chain = int(address, 16) if valid else 0
    return whole(name.get("pid")) or None, chain or None, runtime if runtime in RUNTIMES else None


def application(run):
    name = str(table(run.get("id")).get("application") or "").strip().lower()
    # The collectors write the last two if Windows does not tell the name.
    return None if not name or re.fullmatch(r"<\w+>|process \d+", name) else name


class Recording:
    """One run of one file. `facts` goes into the report, the lists only feed the comparison."""

    def __init__(self, role, rustcapx_cli, session, number, chosen_by):
        run = session["runs"][number - 1]
        frames, extras = run["frames"], table(run.get("extras"))
        metadata = table(session.get("metadata"))
        details = table(metadata.get("capture"))
        require(0 < len(frames) <= MAX_ROWS,
                f"The {ROLES[role]} run has {len(frames)} rows. This tool takes 1 to {MAX_ROWS}")

        self.role, self.number = role, number
        self.stream, self.application = stream(run), application(run)
        self.runtime = runtime_of(run)
        self.time_s = [finite(frame.get("time_s")) for frame in frames]
        self.counter_ms = [finite(frame.get("qpc_ms")) for frame in frames]
        self.values = {field: [finite(frame.get(field)) for frame in frames]
                       for field in COMPARED.values()}
        require(None not in self.time_s, f"The {ROLES[role]} run has rows without a time")

        found, base, marks = recorder(session)
        counters = sorted(value for value in self.counter_ms if value is not None)
        if not counters:
            marks = "absent"
        elif len(counters) > 1 and counters[1] < BOOT_MS:
            # The original CapFrameX moves this clock to the start of a recording.
            marks = "rebased"
        self.starts = present_starts(frames, self.counter_ms, marks)

        channels = observed(role, frames, derived_intervals(metadata))
        check_role(role, found, channels)
        if found in NATIVE_RUNTIMES:
            require(all(runtime_of(part) == "synthetic"
                        or RUNTIMES.get(runtime_of(part)) in NATIVE_RUNTIMES[found]
                        for part in session["runs"]),
                    "Unknown or incompatible runtime for this native recorder")
        analyses = {timing: rustcapx_cli.analyze(role, number, timing) for timing in TIMINGS}
        metrics = {timing: figures(role, analyses[timing], timing) for timing in TIMINGS}
        intervals = [ms for ms in self.values["present_ms"] if is_interval(ms)]
        cross_check(role, intervals, metrics["present"])

        notes = kinds_of_notes(session)
        labels = Counter(origin(frame.get("frame_type")) for frame in frames)
        pattern = table(analyses["present"].get("presentation_pattern"))
        if role == "native":
            separation = "not_observable"
        elif analyses["application"].get("timing") == "application":
            separation = "separated"
        else:
            separation = "not_separated"
        present, own = metrics["present"], metrics["application"]
        end = details.get("end")
        if end not in ENDS:
            # A new reason must not pass for none, and its text is not known to be harmless.
            end = "another reason" if end else None
        self.facts = {
            "source": {
                "recorder": found,
                "status": SOURCE_STATUS[found],
                "edited": bool(extras.get("edits") or metadata.get("sources")),
                "marked_synthetic": any(runtime_of(part) == "synthetic" for part in session["runs"]),
                "runtime": RUNTIMES.get(self.runtime, "another"),
                "gpu_label": gpu_label(session),
            },
            "run": {"number": number, "of": len(session["runs"]), "chosen_by": chosen_by},
            "time": {
                "rows_placed_by": base,
                "counter_marks": marks,
                "rows_with_present_start": len(self.starts),
                "first_to_last_s": round(max(self.time_s) - min(self.time_s), 6),
                "intervals_s": round(math.fsum(intervals) / 1000, 6),
                "requested_s": finite(details.get("duration_s")),
                "covered_s": finite(details.get("covered_s")),
                "end": end,
            },
            "rows": {
                "total": len(frames),
                "valid_intervals": len(intervals),
                "missing_intervals": len(frames) - len(intervals),
                "out_of_order": sum(b < a for a, b in zip(self.time_s, self.time_s[1:])),
                "longest_interval_ms": max(intervals, default=None),
            },
            "losses": losses(session, run, found),
            "calls": calls(session, run, found),
            "channels": channels,
            "origin": {
                "labels": {kind: labels[kind] for kind in ORIGINS},
                "application_timing": separation,
                "presents_per_application_frame": (
                    round(own["mean_ms"] / present["mean_ms"], 3) if own and present else None),
                "presents_per_burst": finite(pattern.get("estimated_presents_per_burst")),
                "reported_multiplier": finite(pattern.get("peak_reported_multiplier")),
            },
            "sensors": sensors(session, run, analyses["present"], notes),
            "metrics": metrics,
            "notes": notes,
        }


def choose_runs(sessions, wanted):
    """The number of the run to use from each recording, and why that one.

    Every swap chain is a run of its own. Without an option, the stream that both recordings have
    comes first and then the run with the most rows.
    """
    picks = {}
    for role, session in sessions.items():
        sizes = [len(run["frames"]) for run in session["runs"]]
        if wanted[role]:
            require(wanted[role] <= len(sizes),
                    f"--{role}-run is {wanted[role]}, but the file ends with run {len(sizes)}")
            picks[role] = (wanted[role], "option")
        else:
            reason = "only_run" if len(sizes) == 1 else "most_rows"
            picks[role] = (sizes.index(max(sizes)) + 1, reason)

    def streams(role):
        """The streams a file knows, each with its longest run, the longest one first."""
        runs = sessions[role]["runs"]
        numbers = [wanted[role]] if wanted[role] else sorted(
            range(1, len(runs) + 1), key=lambda number: -len(runs[number - 1]["frames"]))
        found = {}
        for number in numbers:
            found.setdefault(stream(runs[number - 1]), number)
        return {key: number for key, number in found.items() if None not in key}

    if len(sessions) == 2:
        known = {role: streams(role) for role in ROLES}
        shared = next((key for key in known["native"] if key in known["presentmon"]), None)
        for role in ROLES:
            if shared and picks[role][1] == "most_rows":
                picks[role] = (known[role][shared], "same_stream")
    return picks


# ------------------------------------------------------------------------------------------------
# Two recordings
# ------------------------------------------------------------------------------------------------

def identity(native, presentmon):
    def compare(first, second):
        if first is None or second is None:
            return "unknown"
        return "same" if first == second else "different"

    return {
        "application": compare(native.application, presentmon.application),
        "process": compare(native.stream[0], presentmon.stream[0]),
        "swap_chain": compare(native.stream[1], presentmon.stream[1]),
        "runtime": compare(native.stream[2], presentmon.stream[2]),
    }


def nearest(time, others):
    """The place of the closest of some ascending times."""
    after = bisect_left(others, time)
    if after == 0:
        return 0
    if after == len(others) or time - others[after - 1] <= others[after] - time:
        return after - 1
    return after


def spread(values):
    """The size of some differences, to the nanosecond. The counter has no finer steps."""
    if not values:
        return None
    sizes = [abs(value) for value in values]
    # Adding 0 turns a negative zero into a positive one.
    return {"count": len(values), "median": round(r8(values, 0.5), 6) + 0.0,
            "p99_abs": round(r8(sizes, 0.99), 6), "max_abs": round(max(sizes), 6)}


def pair(native, presentmon):
    """Matches the calls that both recordings have: (facts, why there are none, seconds apart).

    Partners are the nearest to each other, so a call counts once and a burst of generated frames
    is not matched crosswise. All differences are PresentMon minus native.
    """
    both = (native, presentmon)
    if not native.starts or not presentmon.starts:
        return None, "no_common_counter", None
    begin = max(found.starts[0][0] for found in both)
    end = min(found.starts[-1][0] for found in both)
    limit = RULES["match_ms"]
    left, right = ([entry for entry in found.starts if begin - limit <= entry[0] <= end + limit]
                   for found in both)
    if end <= begin or not left or not right:
        return None, "no_overlap", round(max(begin - end, 0) / 1000, 6)

    left_ms, right_ms = ([start for start, _ in side] for side in (left, right))
    back = [nearest(start, left_ms) for start in right_ms]
    offsets, changes = [], {name: [] for name in COMPARED}
    for i, start in enumerate(left_ms):
        j = nearest(start, right_ms)
        if back[j] != i or abs(right_ms[j] - start) > limit:
            continue
        offsets.append(right_ms[j] - start)
        for name, field in COMPARED.items():
            ours = native.values[field][left[i][1]]
            theirs = presentmon.values[field][right[j][1]]
            if is_interval(ours) and is_interval(theirs):
                changes[name].append(theirs - ours)

    # Rows in the common window that do not tell when Present was called.
    told = {row for _, row in presentmon.starts}
    silent = sum(1 for row, at in enumerate(presentmon.counter_ms)
                 if at is not None and begin - limit <= at <= end + limit and row not in told)
    # The same window on the axis of each file, so that 'rustcapx-cli analyze --range' repeats the figures.
    ranges = {}
    for found, side in zip(both, (left, right)):
        times = [found.time_s[row] for _, row in side]
        ranges[found.role] = [min(times), max(times)]
    starts = spread(offsets)
    return {
        "overlap_s": round((end - begin) / 1000, 6),
        "ranges_s": ranges,
        "native_presents": len(left),
        "presentmon_rows": len(right),
        "presentmon_rows_without_start": silent,
        "matched": len(offsets),
        "native_share": len(offsets) / len(left),
        "presentmon_share": len(offsets) / len(right),
        "start_offset_ms": starts,
        **{name: spread(values) for name, values in changes.items()},
        # Two sessions hardly ever stamp every call in the same tick of 0.0001 ms.
        "identical_starts": (len(offsets) >= RULES["min_compared_intervals"]
                             and starts["max_abs"] < 5e-5),
    }, None, None


def relate(same, facts, reason):
    """Paired is what the rows prove. Similar figures or times alone never count."""
    if same["application"] == "different":
        return "mismatched", "different_applications"
    if facts is None:
        return "independent", reason
    if not same["process"] == same["swap_chain"] == same["runtime"] == "same":
        return "independent", "overlap_without_same_stream"
    fewer = min(facts["native_presents"], facts["presentmon_rows"])
    if facts["matched"] < RULES["aligned_share"] * fewer:
        return "unresolved", "starts_do_not_line_up"
    return "paired", "same_presents"


def judge(kind, facts):
    """Whether the Present timing of paired recordings agrees within RULES."""
    if kind != "paired":
        return "not_assessed"
    changes = facts["interval_difference_ms"]
    if changes is None or changes["count"] < RULES["min_compared_intervals"]:
        return "too_short"
    if changes["p99_abs"] > RULES["agree_ms"] or facts["presentmon_share"] < RULES["agree_share"]:
        return "differs"
    if facts["native_share"] >= RULES["agree_share"]:
        return "agrees"
    # The missing partners may be among the rows that do not tell their call.
    possible = facts["matched"] + facts["presentmon_rows_without_start"]
    explained = possible >= RULES["agree_share"] * facts["native_presents"]
    return "partly_observable" if explained else "differs"


def present_figures(metrics, paired):
    """Both Present results. Only figures over the same calls have a difference."""
    counts = [found["valid"] for found in metrics.values() if found]
    rows = []
    for name in METRICS:
        native, presentmon = (
            metrics[role][name] if metrics.get(role) else None for role in ROLES)
        both = paired and native is not None and presentmon is not None
        rows.append({
            "metric": name, "native": native, "presentmon": presentmon,
            "difference": presentmon - native if both else None,
            "enough_intervals": bool(counts) and min(counts) >= MIN_INTERVALS.get(name, 1),
        })
    return rows


def compare(recordings, rustcapx_cli):
    """What the recordings say about each other. One alone has nothing to be compared with."""
    result = {"kind": "single", "reason": None, "identity": None, "counter_gap_s": None,
              "pairing": None, "basis": "whole_recordings"}
    metrics = {role: found.facts["metrics"]["present"] for role, found in recordings.items()}
    if len(recordings) == 2:
        native, presentmon = (recordings[role] for role in ROLES)
        same = identity(native, presentmon)
        facts, reason, gap_s = pair(native, presentmon)
        kind, reason = relate(same, facts, reason)
        result.update(kind=kind, reason=reason, identity=same, counter_gap_s=gap_s)
        if kind in ("paired", "unresolved"):
            result["pairing"] = facts
        if kind == "paired" and all(0 <= a < b for a, b in facts["ranges_s"].values()):
            result["basis"] = "common_window"
            for role, found in recordings.items():
                part = rustcapx_cli.analyze(role, found.number, "present", facts["ranges_s"][role])
                metrics[role] = figures(role, part, "present")
    # Figures of different programs would only invite a comparison.
    result["present_figures"] = [] if result["kind"] == "mismatched" else present_figures(
        metrics, result["basis"] == "common_window")
    return result


# ------------------------------------------------------------------------------------------------
# Report
# ------------------------------------------------------------------------------------------------

REASONS = {
    "same_presents": (
        "ok", "Same process, swap chain, runtime and Present calls on one performance counter."),
    "starts_do_not_line_up": (
        "conflict", "Process, swap chain and time overlap, but the Present calls do not line up."),
    "different_applications": (
        "conflict", "The recordings are of different applications."),
    "no_overlap": (
        "unknown", "The recordings have no common stretch on the performance counter."),
    "no_common_counter": (
        "unknown", "At least one file does not tell when Present was called on the performance "
                   "counter, so no call can be matched."),
    "overlap_without_same_stream": (
        "unknown", "The counters overlap, but process, swap chain or runtime differ or are unknown. That "
                   "can be another stream, or Windows was restarted in between."),
}
HEADLINES = {
    "paired": "Paired recordings",
    "independent": "Independent recordings",
    "unresolved": "Overlapping recordings that do not line up",
    "mismatched": "Recordings of different applications",
    "single": "One recording",
}
CONCLUSIONS = {
    "agrees": "Both collectors saw the same Present calls in the common window, and their "
              "intervals agree within the limits of this tool. That holds for these files only.",
    "differs": "Both files show the same stream, but calls are missing on one side or the "
               "intervals differ by more than the limits of this tool.",
    "partly_observable": "The calls that can be compared agree. PresentMon rows without a Present "
                         "start, such as generated frames, stay unchecked.",
    "too_short": "Both files show the same stream, but too few intervals can be compared.",
    "independent": "These are two separate recordings. Neither equal nor different figures say "
                   "whether the two collectors agree.",
    "unresolved": "Something about the clocks or the stream is not as expected. Nothing can be "
                  "compared until that is explained.",
    "mismatched": "They are described one by one and not compared.",
    "single": "It shows what one collector observed and cannot confirm the other one.",
}


def share(part, total):
    """A part that is not everything or nothing never reads as if it were."""
    percent = 100 * part / total
    if part and percent < 0.05:
        text = "<0.1"
    elif part < total and percent >= 99.95:
        text = ">99.9"
    else:
        text = f"{percent:.1f}"
    return f"{part:,} of {total:,} ({text}%)"


def findings_of_capture(role, capture):
    """(whether it holds, status, text) for what a reader has to know about one recording."""
    source, run, time = (capture[name] for name in ("source", "run", "time"))
    labels, total = capture["origin"]["labels"], capture["rows"]["total"]
    valid, lost = capture["rows"]["valid_intervals"], capture["losses"]["status"]
    span, covered, end = (time[name] for name in ("first_to_last_s", "covered_s", "end"))
    readings = capture["sensors"]["status"]
    notes = capture["notes"]
    findings = [
        (source["status"] == "confirmed", "ok", "The file names this recorder."),
        (source["status"] == "by_columns", "ok", "The table has the time columns of PresentMon."),
        (source["status"] == "declared", "unknown",
         "Nothing in the file says which program recorded it."),
        (source["edited"], "attention",
         "This is an edited copy without its recorder and loss counts. Use the original."),
        (source["marked_synthetic"], "attention", "A run is marked as synthetic."),
        (capture["channels"]["present_interval"]["status"] == "derived", "attention",
         "Present intervals were derived from CPU timing. Use measured intervals for paired evidence."),
        (run["chosen_by"] == "most_rows", "attention",
         f"Run {run['number']} of {run['of']} was chosen because it has the most rows. Check that "
         f"it is the game, or choose one with --{role}-run."),
        (lost == "none_reported", "ok", "No lost trace events were reported."),
        (lost == "unknown", "unknown", "The file does not say whether trace events were lost."),
        (lost == "reported", "attention",
         "Trace events, buffers or rows were lost. Missing rows are not dropped frames."),
        (end not in (None, "complete", "stopped"), "attention",
         f"The recording ended early: {end}."),
        (covered is not None and span < 0.9 * covered, "attention",
         f"The rows span only {number(span, 1)} of {number(covered, 1)} recorded seconds."),
        (abs(time["intervals_s"] - span) > 0.02 * span, "attention",
         "The intervals do not add up to the time from the first to the last row."),
        (capture["rows"]["out_of_order"] > 0, "attention", "Rows are not in the order of time."),
        (valid < 1000, "attention",
         f"Only {valid:,} valid intervals. P0.1, the 0.1% low and P99.9 need 1,000."),
        (time["rows_with_present_start"] == 0, "unknown",
         "No row tells when Present was called on the performance counter."),
        (capture["origin"]["presents_per_burst"] is not None, "attention",
         "Presents come in bursts, as with frame generation. That is a hint and no label."),
        (readings == "absent", "unknown", "The file has no sensor readings."),
        (readings == "no_readings", "attention", "Sensors were asked for and gave no readings."),
        (readings == "recorded" and "sensors_failed" in notes, "attention",
         "At least one sensor source failed or missed part of the recording."),
        ("nvidia_missing" in notes, "attention",
         "The NVIDIA source could not supply temperature, power and clock readings."),
        ("sensor_truncation" in notes, "attention",
         "Some sensor history was discarded because the recording reached a storage limit."),
        ("cpu_limit" in notes, "attention",
         "Only part of the processor list was recorded."),
        ("cpu_topology_unknown" in notes, "attention",
         "Logical processors have numbers but the core and thread mapping is unknown."),
        ("hwinfo_unlocked" in notes, "attention",
         "HWiNFO sharing lacked a lock. Some readings may belong to an earlier poll."),
        ("unknown_units" in notes, "attention",
         "Some HWiNFO readings were left out because their units were unknown."),
        (readings == "another_run", "attention",
         "The sensor readings belong to another run of this file."),
    ]
    if role == "native":
        ended = capture["calls"] or {}
        api = source["runtime"] if source["runtime"] in ("DXGI", "D3D9") else "the runtime"
        findings += [
            (source["recorder"] == "native_dxgi_d3d9", "attention",
             f"Mixed DXGI and D3D9 capture. Only the selected {api} stream is assessed. "
             "Adding both frame counts can double-count a frame."),
            (ended.get("results") != "recorded", "unknown",
             f"The file does not tell how the Present calls ended, so calls that {api} refused may "
             "count as frames."),
            (ended.get("results") == "recorded" and not reliable_returns(capture), "attention",
             f"{api} return counts are unknown or over 1% of calls have no return."),
            (bool(capture["losses"]["returns_without_start"]), "attention",
             "Some Present returns had no matching start. A call can straddle a trace boundary."),
            (bool(ended.get("refused_with_error")), "attention",
             f"{api} refused {counted(ended.get('refused_with_error'))} calls with an error. They "
             "are no frames."),
            (bool(ended.get("invisible")), "attention",
             f"{api} called {counted(ended.get('invisible'))} frames invisible, as when a "
             "window is covered or minimized."),
        ]
    else:
        display = capture["channels"]["display_interval"]["rows"]
        findings += [
            (labels["generated"] > 0, "attention",
             f"{labels['generated']:,} rows are labelled as generated. Present timing counts "
             "them."),
            (labels["application"] > 0 and labels["generated"] == 0, "unknown",
             "No row is labelled as generated. PresentMon also writes Application for frame "
             "generation it does not recognize."),
            (labels["application"] == labels["generated"] == 0, "unknown",
             "No label tells who made a frame."),
            (display == 0, "unknown", "No display intervals, so the displayed cadence is unknown."),
            (0 < display < total - 1, "attention",
             f"Only {share(display, total)} rows have a display interval."),
        ]
    return findings


def findings_of_pair(report):
    comparison, declared = report["comparison"], report["declared"]
    kind, facts = comparison["kind"], comparison["pairing"]
    findings = [
        (declared["origin"] is None, "attention",
         "Say with --origin whether the files are recorded or synthetic."),
        (declared["origin"] == "synthetic", "attention",
         "Synthetic input tests this tool. It says nothing about a collector or a GPU."),
    ]
    if kind == "single":
        return findings
    spans = [capture["time"]["first_to_last_s"] for capture in report["captures"].values()]
    findings += [
        (True, *REASONS[comparison["reason"]]),
        (kind == "independent" and declared["same_scene"], "unknown",
         "You declared the same scene and settings. No file can confirm that."),
        (kind == "independent" and not declared["same_scene"], "attention",
         "Nobody declared that both recordings show the same scene and settings."),
        (kind == "independent" and max(spans) > 1.1 * min(spans), "attention",
         "The recordings differ in length by more than 10%, which moves P1, P99 and the lows."),
    ]
    if kind == "paired":
        changes = facts["interval_difference_ms"]
        findings += [
            (facts["native_share"] < RULES["agree_share"], "attention",
             "Native Presents have no partner among the PresentMon rows."),
            (facts["presentmon_share"] < RULES["agree_share"], "attention",
             "PresentMon rows have no partner among the native Presents."),
            (facts["presentmon_rows_without_start"] > 0, "attention",
             f"{facts['presentmon_rows_without_start']:,} PresentMon rows do not tell when Present "
             "was called, as for generated frames. They cannot be matched."),
            (changes is not None and changes["p99_abs"] > RULES["agree_ms"], "attention",
             f"The intervals of the same calls differ by more than {RULES['agree_ms']} ms at P99."),
            (facts["identical_starts"], "attention",
             "All starts are equal to the tick. Two trace sessions stamp each call separately, so "
             "this looks like synthetic data or one recording in two forms."),
        ]
    return findings


def review(report):
    """Everything a reader has to know, from the report alone, so both of its forms agree."""
    areas = [(ROLES[role], findings_of_capture(role, capture))
             for role, capture in report["captures"].items() if capture]
    areas.append(("comparison", findings_of_pair(report)))
    return [{"status": status, "area": area, "text": text}
            for area, findings in areas for holds, status, text in findings if holds]


def conclude(report):
    """Paired evidence needs more than equal figures. Whatever is missing for it is listed."""
    comparison = report["comparison"]
    kind, facts = comparison["kind"], comparison["pairing"]
    sources = [capture["source"] for capture in report["captures"].values() if capture]
    timing = judge(kind, facts)
    conditions = {
        "paired_recordings": kind == "paired",
        "agreeing_present_timing": timing == "agrees",
        "known_recorders": all(source["status"] != "declared" for source in sources),
        "original_files": not any(source["edited"] for source in sources),
        "declared_as_recorded": report["declared"]["origin"] == "recorded",
        "no_synthetic_run": not any(source["marked_synthetic"] for source in sources),
        "separate_trace_sessions": not (facts and facts["identical_starts"]),
        "direct_present_intervals": all(
            c["channels"]["present_interval"]["status"] != "derived"
            for c in report["captures"].values() if c),
        "no_reported_loss": all(c["losses"]["status"] != "reported"
                                for c in report["captures"].values() if c),
    }
    native = report["captures"]["native"]
    if native and native["calls"]:
        conditions["usable_native_returns"] = reliable_returns(native)
        conditions["normal_native_capture"] = (
            native["time"]["end"] in ("complete", "stopped")
            and native["calls"]["refused_with_error"] == native["calls"]["invisible"] == 0)
    unmet = [name for name, met in conditions.items() if not met]
    return {"present_timing": timing, "paired_evidence": not unmet, "unmet": unmet,
            "text": CONCLUSIONS[timing if kind == "paired" else kind]}


def plain(value):
    """One line of printable text. A record can come from anybody."""
    text = "".join(char if char.isprintable() else " " for char in str(value or ""))
    return text[:200]


def labels_of(path, session, run):
    """The names in a recording, only on request. Its comment stays out even then."""
    name = table(run.get("id"))
    return {
        "file": plain(path.name),
        "title": plain(session.get("title")),
        "created": plain(session.get("created")),
        "cpu": plain(session.get("cpu")),
        "gpu": plain(session.get("gpu")),
        "application": plain(name.get("application")),
        "process_id": whole(name.get("pid")),
        "swap_chain": plain(name.get("swap_chain")),
        "runtime": plain(run.get("runtime")),
        "notes": [plain(note) for note in (session.get("warnings") or [])[:20]],
    }


def examine(options, rustcapx_cli, work):
    paths = {role: getattr(options, role) for role in ROLES if getattr(options, role)}
    version = rustcapx_cli.version()
    copies = {role: work / f"{role}{path.suffix.lower()}" for role, path in paths.items()}
    inputs = {role: take(role, path, copies[role]) for role, path in paths.items()}
    require(len({entry["sha256"] for entry in inputs.values()}) == len(inputs),
            "Both options name the same recording, which cannot confirm itself")
    sessions = {role: rustcapx_cli.archive(role, copy) for role, copy in copies.items()}
    for role, session in sessions.items():
        runs = session.get("runs")
        require(isinstance(runs, list) and runs
                and all(isinstance(table(run).get("frames"), list) for run in runs),
                f"rustcapx-cli returned an unknown archive for the {ROLES[role]} recording")
    picks = choose_runs(sessions, {role: getattr(options, f"{role}_run") for role in ROLES})
    recordings = {role: Recording(role, rustcapx_cli, session, *picks[role])
                  for role, session in sessions.items()}

    captures = dict.fromkeys(ROLES)
    for role, recording in recordings.items():
        captures[role] = {"input": inputs[role], **recording.facts}
        if options.include_labels:
            session = sessions[role]
            run = session["runs"][recording.number - 1]
            captures[role]["labels"] = labels_of(paths[role], session, run)
    report = {
        "format": "rustcapx-windows-evidence",
        "version": 1,
        "rustcapx-cli": version,
        "scope": SCOPE,
        "claims_hardware_run": False,
        "rules": RULES,
        "declared": {"origin": options.origin, "same_scene": options.same_scene},
        "captures": captures,
        "comparison": compare(recordings, rustcapx_cli),
    }
    report["conclusion"] = conclude(report)
    report["checks"] = review(report)
    return report


# ------------------------------------------------------------------------------------------------
# Output
# ------------------------------------------------------------------------------------------------

def words(code):
    return "-" if code is None else str(code).replace("_", " ")


def number(value, digits=3):
    if value is None:
        return "-"
    return f"{value:,}" if isinstance(value, int) else f"{value:,.{digits}f}"


def counted(value):
    return "unknown" if value is None else f"{value:,}"


def yes(value):
    return "yes" if value else "no"


def render(report):
    """The report for a person. It shows what the data has and decides nothing itself."""
    captures = list(report["captures"].values())
    native = report["captures"]["native"]
    api = native["source"]["runtime"] if native else None
    native_title = f"NATIVE {api}" if api in ("DXGI", "D3D9") else "NATIVE"
    comparison, conclusion = report["comparison"], report["conclusion"]
    paired = comparison["basis"] == "common_window"
    lines = []

    def text(value, start="  "):
        lines.extend(textwrap.wrap(value, 96, initial_indent=start,
                                   subsequent_indent=" " * len(start),
                                   break_long_words=False, break_on_hyphens=False))

    def row(label, *cells):
        line = f"  {label:<28}" + "".join(f"{cell:<28}" for cell in cells)
        lines.append(line.rstrip())

    def heading(title, *columns):
        line = f"{title:<30}" + "".join(f"{column:<28}" for column in columns)
        lines.extend(["", line.rstrip()])

    def section(title, rows):
        heading(title, native_title, "PRESENTMON")
        for label, cell in rows:
            row(label, *(cell(capture) if capture else "-" for capture in captures))

    def reading(kind):
        def cell(capture):
            found = capture["sensors"]["known"][kind]
            if found is None:
                return "-"
            coverage = found["coverage"]
            part = "" if coverage is None else f", {100 * coverage:.0f}% of the time"
            return f"{counted(found['readings'])} readings{part}"
        return cell

    def figure(timing, name):
        def cell(capture):
            found = capture["metrics"][timing]
            return number(found[name]) if found else "-"
        return cell

    text("RustCapX Windows evidence report", "")
    text(report["scope"], "")
    heading("RESULT")
    timing, declared = words(conclusion["present_timing"]), report["declared"]
    text(f"{HEADLINES[comparison['kind']]}. Present timing: {timing}.")
    text(conclusion["text"])
    if conclusion["paired_evidence"]:
        text("Every condition for paired evidence about these two files is met.")
    else:
        text("No paired evidence. Still open: "
             + ", ".join(words(name) for name in conclusion["unmet"]) + ".")
    text(f"Your statements: origin {declared['origin'] or 'not given'}, "
         f"same scene {'yes' if declared['same_scene'] else 'not given'}.")

    section("SOURCE AND CLOCK", [
        ("Recorder in the file", lambda c: words(c["source"]["recorder"])),
        ("Evidence for it", lambda c: words(c["source"]["status"])),
        ("Edited copy", lambda c: yes(c["source"]["edited"])),
        ("Marked as synthetic", lambda c: yes(c["source"]["marked_synthetic"])),
        ("Graphics API", lambda c: c["source"]["runtime"]),
        ("GPU label, no proof", lambda c: words(c["source"]["gpu_label"])),
        ("Run", lambda c: f"{c['run']['number']} of {c['run']['of']}, "
                          f"{words(c['run']['chosen_by'])}"),
        ("Rows are placed by", lambda c: words(c["time"]["rows_placed_by"])),
        ("Counter marks", lambda c: words(c["time"]["counter_marks"])),
        ("Rows with a Present start",
         lambda c: share(c["time"]["rows_with_present_start"], c["rows"]["total"])),
    ])
    section("DURATION AND COVERAGE", [
        ("Requested s", lambda c: number(c["time"]["requested_s"])),
        ("Recorded s", lambda c: number(c["time"]["covered_s"])),
        ("First to last row s", lambda c: number(c["time"]["first_to_last_s"])),
        ("Sum of intervals s", lambda c: number(c["time"]["intervals_s"])),
        ("End", lambda c: words(c["time"]["end"])),
        ("Rows", lambda c: number(c["rows"]["total"])),
        ("Rows without an interval", lambda c: number(c["rows"]["missing_intervals"])),
        ("Longest interval ms", lambda c: number(c["rows"]["longest_interval_ms"])),
        ("Trace losses", lambda c: words(c["losses"]["status"])),
        ("Lost events, buffers", lambda c: f"{counted(c['losses']['events'])}, "
                                           f"{counted(c['losses']['buffers'])}"),
        ("Intervals across a loss", lambda c: counted(c["losses"]["intervals"])),
        ("Unreadable rows", lambda c: counted(c["losses"]["unreadable_rows"])),
        ("Results of the calls", lambda c: words(c["calls"] and c["calls"]["results"])),
        *((f"Calls {words(name)}",
           lambda c, name=name: counted(c["calls"][name]) if c["calls"] else "-")
          for name in CALLS),
    ])
    section("WHAT THE ROWS TELL", [
        (words(name).capitalize(),
         lambda c, name=name: words(c["channels"][name]["status"]) + (
             f", {c['channels'][name]['rows']:,} rows" if c["channels"][name]["rows"] else ""))
        for name in CHANNELS])
    section("FRAME ORIGIN", [
        *((f"Labelled {kind}" if kind != "unlabelled" else "Without a label",
           lambda c, kind=kind: number(c["origin"]["labels"][kind])) for kind in ORIGINS),
        ("Application timing", lambda c: words(c["origin"]["application_timing"])),
        ("Presents per app frame",
         lambda c: number(c["origin"]["presents_per_application_frame"], 2)),
        ("Presents per burst, a hint", lambda c: number(c["origin"]["presents_per_burst"], 2)),
        ("Reported multiplier", lambda c: number(c["origin"]["reported_multiplier"], 1)),
    ])

    if comparison["identity"]:
        heading("PAIRING")
        for name, state in comparison["identity"].items():
            row(words(name).capitalize(), state)
        if comparison["counter_gap_s"]:
            row("Apart on the counter s", number(comparison["counter_gap_s"]))
        facts = comparison["pairing"]
        if facts is None:
            row("Matched Presents", "not compared")
        else:
            row("Common window s", number(facts["overlap_s"]))
            for role, (first, last) in facts["ranges_s"].items():
                row(f"Its range, {ROLES[role]}", f"{first!r}..{last!r}")
            row("Native Presents matched", share(facts["matched"], facts["native_presents"]))
            row("PresentMon rows matched", share(facts["matched"], facts["presentmon_rows"]))
            row("Rows without a start", number(facts["presentmon_rows_without_start"]))
            heading("PRESENTMON - NATIVE, MS", "MEDIAN", "P99 OF THE SIZE", "LARGEST SIZE")
            for label, name in (("Start of the same call", "start_offset_ms"),
                                ("Its interval", "interval_difference_ms"),
                                ("Its time in Present", "time_in_present_difference_ms")):
                found = facts[name]
                row(label, *(number(found and found[size], 4)
                             for size in ("median", "p99_abs", "max_abs")))

    if comparison["present_figures"]:
        basis = "same window" if paired else "whole recordings"
        heading("PRESENT TIMING", native_title, "PRESENTMON",
                "PRESENTMON - NATIVE" if paired else "NOT COMPARED")
        for entry in comparison["present_figures"]:
            mark = "" if entry["enough_intervals"] else " *"
            row(words(entry["metric"]) + mark, number(entry["native"]),
                number(entry["presentmon"]), number(entry["difference"]) if paired else "")
        text(f"Over the {basis}. * marks a figure from too few intervals.")
    section("OTHER TIMING", [
        (f"{timing} {words(name)}", figure(timing, name))
        for timing in ("display", "application")
        for name in ("valid", "avg_fps", "p1_fps", "p99_ms")])
    section("SENSORS", [
        ("Status", lambda c: words(c["sensors"]["status"])),
        ("GPU feed", lambda c: words(c["sensors"]["gpu_feed"] or "-")),
        ("GPU feeds in run", lambda c: c["sensors"]["gpu_feeds"]),
        ("Logical CPU tracks", lambda c: c["sensors"]["logical_processors"]),
        *((words(kind), reading(kind)) for kind in SENSORS.values()),
        ("Other tracks", lambda c: number(c["sensors"]["others"])),
    ])
    if any(capture and "labels" in capture for capture in captures):
        section("LABELS, PRIVATE", [
            (words(name), lambda c, name=name: str(c["labels"][name] or "-"))
            for name in ("file", "title", "created", "cpu", "gpu", "application", "process_id",
                         "swap_chain", "runtime")])
        for role, capture in report["captures"].items():
            for note in capture["labels"]["notes"] if capture else []:
                text(f"{ROLES[role]} note: {note}")

    heading("CHECKS")
    for status in ("conflict", "attention", "unknown", "ok"):
        for check in report["checks"]:
            if check["status"] == status:
                text(f"{check['area']}: {check['text']}", f"  {status:<11}")
    return "\n".join(lines) + "\n"


def show(text):
    """Names can have letters that a console lacks. They must not end a finished analysis."""
    encoding = getattr(sys.stdout, "encoding", None) or "utf-8"
    sys.stdout.write(text.encode(encoding, "backslashreplace").decode(encoding))


def save(path, data):
    try:
        with path.open("xb") as file:
            file.write(data)
    except OSError:
        raise EvidenceError("The report could not be saved as a new file") from None


def run_number(text):
    value = int(text)
    if value < 1:
        raise ValueError(text)
    return value


def parse(arguments):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--native", type=Path, metavar="FILE",
                        help="recording made with 'rustcapx-cli capture --native'")
    parser.add_argument("--presentmon", type=Path, metavar="FILE",
                        help="recording made with 'rustcapx-cli capture --presentmon', or PresentMon's CSV")
    for role in ROLES:
        parser.add_argument(f"--{role}-run", type=run_number, metavar="N",
                            help="run of that file, counted from 1 [default: the stream both have]")
    parser.add_argument("--origin", choices=("recorded", "synthetic"),
                        help="where the files come from, as your own statement")
    parser.add_argument("--same-scene", action="store_true",
                        help="your statement that separate recordings show the same scene")
    parser.add_argument("--json", action="store_true", help="print JSON instead of text")
    parser.add_argument("--output", type=Path, metavar="FILE",
                        help="also save the JSON report as a new file")
    parser.add_argument("--include-labels", action="store_true",
                        help="add names, IDs, dates and import notes to the report")
    parser.add_argument("--require-paired-evidence", action="store_true",
                        help="exit with 3 unless every condition for paired evidence is met")
    parser.add_argument("--cli", type=Path, metavar="FILE",
                        default=TARGET / "debug" / ("rustcapx-cli.exe" if os.name == "nt" else "rustcapx-cli"),
                        help="rustcapx-cli program [default: the debug build of this checkout]")
    options = parser.parse_args(arguments)

    if not options.native and not options.presentmon:
        parser.error("name a recording with --native, --presentmon or both")
    for role in ROLES:
        path = getattr(options, role)
        if path is None and getattr(options, f"{role}_run"):
            parser.error(f"--{role}-run needs --{role}")
        if path and (path.suffix.lower() not in (".json", ".csv") or not path.is_file()):
            parser.error(f"--{role} needs an existing .json or .csv file")
    if options.output and (os.path.lexists(options.output)
                           or not options.output.absolute().parent.is_dir()):
        parser.error("--output needs the name of a new file in an existing folder")
    return options


def main(arguments=None, connect=RustCapXCli):
    """0 for a report, 1 for none, 2 for a wrong command line, 3 for an unmet requirement."""
    options = parse(arguments)
    try:
        TARGET.mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(prefix="windows-evidence-", dir=TARGET) as folder:
            report = examine(options, connect(options.cli, Path(folder)), Path(folder))
        data = json.dumps(report, indent=2, allow_nan=False) + "\n"
        show(data if options.json else render(report))
        if options.output:
            save(options.output, data.encode("ascii"))
    except EvidenceError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    unmet = options.require_paired_evidence and not report["conclusion"]["paired_evidence"]
    return 3 if unmet else 0


if __name__ == "__main__":
    sys.exit(main())

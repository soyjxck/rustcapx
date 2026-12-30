"""Rebuild the synthetic importer examples using only Python's standard library.

Run with --check to compare the checked-in CSVs without writing. All clocks,
identifiers, sensor readings and metadata are invented here. No capture is read.
"""
import argparse
import csv
import io
from pathlib import Path


OUTPUT = Path(__file__).resolve().parents[2] / "fixtures" / "synthetic" / "recordings"
# Run::is_synthetic checks the runtime, even when the file has been renamed.
RUNTIME = "Synthetic"
BASE = ["Application", "ProcessID", "SwapChainAddress", "Runtime", "Dropped",
        "TimeInSeconds", "MsBetweenPresents", "MsBetweenDisplayChange"]
DETAILS = {
    "Motherboard": "Test Board A", "OS": "Test OS", "Processor": "Test CPU A",
    "System RAM": "16 GB 3200 MT/s", "Base Driver Version": "101",
    "Driver Package": "test-driver", "GPU #": "1", "GPU": "Test GPU A",
    "GPU Core Clock (MHz)": "1500", "GPU Memory Clock (MHz)": "6000",
    "GPU Memory (MB)": "8192", "Comment": "Synthetic run",
}


def encode(header, rows, details=None, padded=False):
    text = io.StringIO()
    writer = csv.writer(text, lineterminator="\n")
    for name, value in (details or {}).items():
        writer.writerow([f"//{name}={value}"] + ([""] * (len(header) - 1) if padded else []))
    writer.writerow(header)
    writer.writerows(rows)
    return text.getvalue().encode("ascii")


def ms(us):
    return f"{us / 1000:.3f}"


def presentmon():
    # Three isolated hitches and intervals either side of common pacing limits.
    hitches = {80: 65_000, 319: 74_000, 790: 85_000}
    edges = [8333, 8334, 8335, 16666, 16667, 16668]
    rows = []
    time = 2_500_000
    for i in range(1024):
        present = hitches.get(i, 11000 + (i * 197) % 3500)
        if i < len(edges):
            present = edges[i]
        # A timestamp and an interval need not round in the same direction.
        if i:
            time += present + int(i % 100 == 0)
        display = present + (750 if i % 2 else -750)
        rows.append(["Pace.exe", 1001, "0xA1", RUNTIME, 0, f"{time / 1e6:.6f}",
                     ms(present), ms(display), "0.125", "4.500", "12.750" if i % 2 else "12"])
    header = BASE + ["MsInPresentAPI", "MsUntilRenderComplete", "MsUntilDisplayed"]
    yield "PresentMon", encode(header, rows)
    # An unrecognised clock forces reconstruction from present intervals.
    header[5] = "UnknownClock"
    yield "PresentMonNoTime", encode(header, rows)
    yield "Short", encode(BASE, [row[:len(BASE)] for row in rows[:5]]).rstrip(b"\n")


def legacy(ocat):
    # OCAT puts hardware fields at the end of just the first row. The other
    # layout places the same fields in a comment block above the header.
    header = BASE + ["SyncInterval", "PresentFlags", "AllowsTearing", "PresentMode",
                     "WasBatched", "DwmNotified", "MsInPresentAPI", "MsUntilRenderComplete",
                     "MsUntilDisplayed"]
    rows = []
    time = 125_000
    display = 0
    for i in range(128 if ocat else 200):
        present = 9500 + (i * 131) % 1000 if ocat else 3800 + (i * 73) % 400
        if i:
            time += present
        dropped = not ocat and i % 2 == 0
        display += present
        app = ["Grid.exe", 1002, "0xA2"] if ocat else ["Tiles.exe", 1003, "0xA3"]
        rows.append(app + [RUNTIME, int(dropped), f"{time / 1e6:.6f}", ms(present),
                           "0" if dropped else ms(display), 0, 0, 0, "Composed: Copy with GPU GDI",
                           0, 0, "0.250", "3.125", "0" if dropped else "12.500"])
        if not dropped:
            display = 0
    if ocat:
        details = {**DETAILS, "GPU Memory Clock (MHz)": "-"}
        rows[0].extend(details.values())
        return encode(header + list(details), rows)
    return encode(header, rows, {
        "GameName": "Test Tiles", "ProcessName": "Tile Renderer", "CreationDate": "2001-02-03",
        "CreationTime": "04:05:06", **DETAILS,
    })


def frameview(name, count, stream, hardware, sensors, readings, intervals, details=None):
    header = BASE + ["MsRenderPresentLatency", "MsUntilDisplayed", "MsPCLatency", "CPU", "GPU",
                     "Resolution", "Frame Gen Multiplier"] + sensors
    rows = []
    time = 500_000
    until_displayed = 8000
    for i in range(count):
        present, display, latency, multiplier = intervals(i)
        if i:
            time += present
        until_displayed += display - present
        row = [name + ".exe", 1000 + stream, f"0xA{stream}", RUNTIME, int(not display),
               f"{time / 1e6:.6f}", ms(present), ms(display), "4.250",
               ms(until_displayed) if display else "0", latency, *hardware, "2560x1440", multiplier]
        row.extend(readings(i))
        assert len(row) == len(header)
        rows.append(row)
    return encode(header, rows, details, padded=True)


def generated(factor):
    # Each group ends in one long present interval. The display spaces the
    # frames evenly. No individual frame is labelled as generated.
    def intervals(i):
        group, offset = divmod(i, factor)
        display = (5500 if factor == 2 else 2500) + (group * 137) % 1001
        if factor == 2 and group < 8:
            display += 2000  # outside the HUD's last 1,500 frames
        present = 200 if offset < factor - 1 else factor * display - (factor - 1) * 200
        return present, display, ms(22000 + (i * 97) % 5000), factor

    cores = 24 if factor == 2 else 16
    sensors = ["GPU0Clk (MHz)", "GPU0MemClk (MHz)", "GPU0Util (%)", "GPU0Temp (C)",
               "GPUOnlyPwr (W) (API)", "NV-Total-USBcPwr (W) (API)", "NVPwr (W) (API)",
               "CPUClk (MHz)", "CPUUtil (%)", "CPU Package Temp (C)", "CPU Package Power (W)",
               "GPU1Util (%)", "PCAT Power Total (W)", "AMDPwr (W) (API)", "Battery Percentage"]
    sensors += [f"CPU Core Util % [{core}]" for core in range(cores)]

    def readings(i):
        poll = i // 24
        step = poll % 5 - 2
        return [2100 + step * 10, 7000, 90 + step, 65 + step, 150 + step, 178 + step, 180 + step,
                4000, 35 + step, 55, 75 + step, "NA", 185 + step if factor == 6 else "NA",
                "NA", "NA"] + [10 + (core * 7 + poll) % 50 for core in range(cores)]

    return frameview(f"Burst{factor}", 1536 if factor == 2 else 180, factor + 2,
                     (f"Test CPU {cores}", f"Test GPU {factor}"), sensors, readings, intervals)


def dual():
    # An unreported multiplier, two adapters, one unassigned power channel,
    # and a missed display update every four frames. One stall reaches the display.
    def intervals(i):
        period = 24000 if i == 99 else 6000
        present = 200 if i % 2 == 0 else period + 5800
        display = 0 if i % 4 == 0 else period + (6000 if i % 4 == 1 else 0)
        return present, display, "NA", 0

    return frameview("Dual", 192, 5, ("Test CPU B", "Test GPU B"),
                     ["GPU0Util (%)", "GPU1Util (%)", "AMDPwr (W) (API)"],
                     lambda i: [i // 24, 100 - i // 24, 120 + i // 24], intervals)


def battery():
    return frameview("Mobile", 144, 6, ("Test Mobile CPU", "Test Mobile GPU"),
                     ["Battery Percentage", "Battery Drain Rate (W)", "Current Battery Capacity (Wh)",
                      "Total Battery Capacity (Wh)", "GPU0Util (%)", "CPUUtil %"],
                     lambda i: [80, "NA" if i < 3 else "-12.375", 40, 50, 70 + i // 24, 20],
                     lambda i: (6000, 6000, "NA", 1),
                     {"GameName": "Test Mobile", "Comment": "Battery mode", "Motherboard": "",
                      "CreationDate": "2002-03-04", "CreationTime": "05:06:07"})


def recordings():
    yield from presentmon()
    yield "Header", legacy(False)
    yield "OCAT", legacy(True)
    yield "FrameView2x", generated(2)
    yield "FrameView6x", generated(6)
    yield "FrameViewDual", dual()
    yield "FrameViewBattery", battery()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="verify without writing")
    args = parser.parse_args()
    if not args.check:
        OUTPUT.mkdir(parents=True, exist_ok=True)
    for label, data in recordings():
        path = OUTPUT / f"Synthetic{label}.csv"
        if args.check:
            if not path.is_file() or path.read_bytes() != data:
                raise SystemExit(f"Missing or stale fixture: {path}")
        else:
            path.write_bytes(data)

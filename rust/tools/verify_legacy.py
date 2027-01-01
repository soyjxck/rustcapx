"""Exercise the public CapFrameX record readers against the Rust writer, entirely offline.

Run after cargo build. The probe compiles the public data model and isolated CSV reader methods.
It never builds or runs the old Windows application, providers or installer.
"""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile


ROOT = Path(__file__).resolve().parents[2]
FIXTURES = ROOT / "fixtures" / "synthetic" / "recordings"
PROBE = r"""
using System;
using System.IO;
using System.Linq;
using System.Globalization;
using System.Text;
using CapFrameX.Data.Session.Classes;
using Newtonsoft.Json;

static class Probe
{
    /*CSV_METHODS*/

    static void CheckFrames(string file, int expectedRows, string expectedDrops)
    {
        var lines = File.ReadAllLines(file);
        Require(lines.Length == expectedRows + 1, "Unexpected CSV row count");
        var headers = lines[0].Split(',');
        var values = new string[headers.Length];
        var needed = Enumerable.Repeat(true, headers.Length).ToArray();
        int indexAppMissed = Array.IndexOf(headers, "Dropped");
        int indexFrameTimes = Array.IndexOf(headers, "MsBetweenPresents");
        Require(indexAppMissed >= 0 && indexFrameTimes >= 0, "Missing CSV columns");
        var captureData = new SessionCaptureData(expectedRows);
        for (int lineIndex = 0; lineIndex < expectedRows; lineIndex++)
        {
            ParseCsvFields(lines[lineIndex + 1], values, needed);
            /*CSV_INTERVAL_AND_DROP*/
        }
        string actual = string.Concat(captureData.Dropped.Select(value => value ? '1' : '0'));
        Require(actual == expectedDrops, $"Incorrect drop flags in legacy reader: {actual}");
        Require(captureData.MsBetweenPresents.Any(v => v > 0), "Missing legacy CSV timings");
        Console.WriteLine($"{expectedRows} raw CSV rows, drop flags {actual} read by RecordManager methods");
    }

    static void Require(bool condition, string message)
    {
        if (!condition)
            throw new InvalidDataException(message);
    }

    static Session Example()
    {
        var s = new Session();
        s.Info.AppVersion = new Version("1.9.3.3");
        s.Info.Id = Guid.Parse("6177acb8-312e-4481-9399-83ca858c4424");
        s.Info.GameName = "Portable – sample";
        s.Info.ProcessName = "probe.exe";
        s.Info.CreationDate = new DateTime(2026, 3, 5, 12, 34, 56, DateTimeKind.Utc);
        s.Info.Comment = "Local only";
        s.Info.Processor = "CPU example";
        s.Info.GPU = "GPU example";
        var data = new SessionCaptureData(5)
        {
            TimeInSeconds = new double[] { 0, .010, .010, .030, .040 },
            MsBetweenPresents = new double[] { 10, 10, 0, 20, 10 },
            MsBetweenDisplayChange = new double[] { 10, 10, 0, 20, 10 },
            PcLatency = new double[] { 18, 21, double.NaN, 16, 19 },
            GpuActive = new double[] { 6, 7, double.NaN, 9, 8 },
            FrameType = new[] { "Application", "Application", "Repeated", "Application", "Application" },
            Dropped = new[] { false, false, true, false, false },
            LayerIndex = new int[] { 0, 1, -1, 2, 1 }
        };
        var sensors = new SessionSensorData2();
        var power = new SessionSensorEntry("GPU Power", "Power") { StableIdentifier = "gpu0/power" };
        sensors["gpu0-power"] = power;
        foreach (double t in new double[] { 0, .020, .040 })
        {
            sensors.MeasureTime.Values.AddLast(t);
            sensors.BetweenMeasureTime.Values.AddLast(.020);
        }
        foreach (double w in new double[] { 200, double.NaN, 240 })
            power.Values.AddLast(w);
        s.Runs.Add(new SessionRun { PresentMonRuntime = "DXGI", CaptureData = data, SensorData2 = sensors });
        return s;
    }

    public static void Main(string[] args)
    {
        if (args[0] == "csv")
        {
            CheckFrames(args[1], int.Parse(args[2]), args[3]);
            return;
        }
        if (args[0] == "create")
        {
            File.WriteAllText(args[1], JsonConvert.SerializeObject(Example()));
            return;
        }
        var session = JsonConvert.DeserializeObject<Session>(File.ReadAllText(args[1]));
        Require(session?.Info != null && session.Runs?.Count > 0, "No record or runs");
        int rows = 0;
        foreach (var run in session.Runs)
        {
            var data = (SessionCaptureData)run.CaptureData;
            var entries = data.LineWise().ToArray();
            Require(entries.Length == data.TimeInSeconds.Length, "Misaligned frame arrays");
            rows += entries.Length;
            if (run.SensorData2 is SessionSensorData2 sensors && sensors.Count > 2)
            {
                int count = sensors.MeasureTime.Values.Count;
                Require(count > 0 && sensors.BetweenMeasureTime.Values.Count == count, "Missing sample clock");
                foreach (var sensor in sensors.Values)
                    Require(sensor.Values.Count == count, "Misaligned sensor values");
            }
        }
        if (args[0] == "stream")
        {
            Require(session.Runs.Count == 1 && rows == int.Parse(args[2]), "Legacy streams were pooled");
            Require(session.Info.ProcessName == args[3], "Wrong legacy process");
        }
        if (args[0] == "fragments")
        {
            Require(session.Runs.Count == int.Parse(args[2]), "Wrong number of primary fragments");
            Require(rows == int.Parse(args[3]), "Lost or pooled primary frames");
            foreach (var run in session.Runs)
            {
                var present = run.CaptureData.MsBetweenPresents.Where(ms => ms > 0).ToArray();
                Require(present.Length > 0 && present.All(ms => Math.Abs(ms - 10) < 0.000001),
                        "A secondary clock was presented as a primary fragment");
            }
        }
        if (args[0] == "roundtrip")
        {
            var run = session.Runs.Single();
            var data = run.CaptureData;
            Require(session.Info.GameName == "Portable – sample" && session.Info.Comment == "Local only", "Lost labels");
            Require(session.Info.GPU == "GPU example" && session.Info.Processor == "CPU example", "Hardware labels changed");
            Require(data.TimeInSeconds.SequenceEqual(Example().Runs[0].CaptureData.TimeInSeconds), "Changed timestamps");
            Require(rows == 5 && data.Dropped[2] && data.FrameType[2] == "Repeated", "Missing repeated present");
            Require(data.MsBetweenPresents[3] == 20 && data.LayerIndex[3] == 2, "Incorrect frame data");
            Require(data.PcLatency[1] == 21 && data.GpuActive[4] == 8, "Optional channels missing");
            var power = run.SensorData2.Values.Single(v => v.Name == "GPU Power");
            Require(power.Values.Count == 3 && power.Values.First.Value == 200 &&
                    double.IsNaN(power.Values.ElementAt(1)) && power.Values.Last.Value == 240, "Lost sensor gap");
        }
        Require(rows > 0, "Empty result");
        Console.WriteLine($"{session.Runs.Count} runs, {rows} rows read by LineWise");
    }
}
"""


def probe_source(capframex):
    # Use the actual upstream decode logic without linking RecordManager's UI,
    # hardware and service dependencies. Fail visibly if the C# structure changes.
    manager = (capframex / "source/CapFrameX.Data/RecordManager.cs").read_text("utf-8-sig")

    def method(name):
        matches = re.findall(r"^        private (?:static )?\w+ " + name
                             + r"\([^\n]+\)\n        \{\n.*?^        \}$", manager, re.M | re.S)
        if len(matches) != 1:
            raise ValueError(f"Review original CSV reader method {name}")
        return matches[0]

    methods = "\n".join([method("ParseCsvFields"), method("TryReadCsvField"),
                         method("GetStringFromArray").replace("private string ", "private static string ", 1)])
    start = manager.index("if (indexFrameTimes > -1)", manager.index("ParseCsvFields(line, values,"))
    block = manager[start:manager.index("if (indexDisplayTimes > -1)", start)]
    if "captureData.Dropped[lineIndex]" not in block or len(block) > 2000:
        raise ValueError("Review original interval and drop handling")
    return PROBE.replace("/*CSV_METHODS*/", methods).replace("/*CSV_INTERVAL_AND_DROP*/", block)


def select_sdk(dotnet, env, directory):
    listing = subprocess.check_output([dotnet, "--list-sdks"], text=True, cwd=directory, env=env)
    candidates = re.findall(r"^((10|11)\.\d+\.\d+(?:-\S+)?) \[(.+?)\]", listing, re.M)
    for version, major, location in reversed(candidates):
        sdk = Path(location) / version
        refs = sdk.parent.parent / "packs" / "Microsoft.NETCore.App.Ref"
        packs = sorted(refs.glob(f"{major}.0.*/ref/net{major}.0"))
        if packs and (sdk / "Newtonsoft.Json.dll").is_file():
            return sdk, packs[-1], major
    raise SystemExit("Install a .NET 10 or 11 SDK with its reference pack for the optional interop test.")


def verify(tmp, cli, capframex):
    model = capframex / "source" / "CapFrameX.Data.Session"
    env = dict(os.environ, DOTNET_PROCESSOR_COUNT="1", DOTNET_NOLOGO="1",
               DOTNET_CLI_TELEMETRY_OPTOUT="1", DOTNET_CLI_HOME=str(tmp),
               TMP=str(tmp), TEMP=str(tmp), TMPDIR=str(tmp))
    dotnet = shutil.which("dotnet")
    if not dotnet:
        raise SystemExit("The optional interop test requires dotnet on PATH.")
    sdk, refs, major = select_sdk(dotnet, env, tmp)
    print(f"Compiling the legacy data model with SDK {sdk.name}", flush=True)
    (tmp / "Probe.cs").write_text(probe_source(capframex), encoding="utf-8-sig")
    shutil.copyfile(sdk / "Newtonsoft.Json.dll", tmp / "Newtonsoft.Json.dll")
    response = [f'/reference:"{p}"' for p in sorted(refs.glob("*.dll"))]
    for subdir in ("Classes", "Contracts", "Converters"):
        response.extend(f'"{p}"' for p in sorted((model / subdir).glob("*.cs")))
    (tmp / "model.rsp").write_text("\n".join(response), encoding="utf-8-sig")
    runtime = {"runtimeOptions": {"tfm": f"net{major}.0", "framework": {
        "name": "Microsoft.NETCore.App", "version": f"{major}.0.0"}}}
    (tmp / "Probe.runtimeconfig.json").write_text(json.dumps(runtime), encoding="utf-8")

    def run(*cmd):
        subprocess.run(cmd, cwd=tmp, env=env, check=True)

    run(dotnet, sdk / "Roslyn" / "bincore" / "csc.dll", "/nologo", "/parallel-",
        "/noconfig", "/nostdlib+", "/target:exe", "/out:Probe.dll",
        "/r:Newtonsoft.Json.dll", "@model.rsp", "Probe.cs")
    run(dotnet, "Probe.dll", "create", "example.json")
    run(dotnet, "Probe.dll", "roundtrip", "example.json")
    if cli is None:
        return
    run(cli, "import", "example.json", "--output", "roundtrip.json")
    run(dotnet, "Probe.dll", "roundtrip", "roundtrip.json")
    run(cli, "export", "example.json", "--format", "frames", "-o", "known.csv")
    run(dotnet, "Probe.dll", "csv", "known.csv", "5", "00100")
    # Concurrent streams belong on independent clocks. The original reader sees
    # the main stream only, while the Rust reader must also recover the other one.
    rows = ["Application,ProcessID,SwapChainAddress,Runtime,TimeInSeconds,MsBetweenPresents"]
    for i in range(1, 21):
        rows.append(f"Game.exe,7,0x1,DXGI,{i / 100:.2f},10")
        if i % 2 == 0:
            rows.append(f"Second.exe,8,0x2,DXGI,{i / 100:.2f},20")
    (tmp / "dual.csv").write_text("\n".join(rows) + "\n", encoding="utf-8")
    run(cli, "import", "dual.csv", "-o", "dual.json")
    run(dotnet, "Probe.dll", "stream", "dual.json", "20", "Game.exe")
    run(cli, "export", "dual.json", "--run", "1", "--format", "frames", "-o", "unknown.csv")
    run(dotnet, "Probe.dll", "csv", "unknown.csv", "20", "0" * 20)
    run(cli, "import", "dual.json", "--run", "2", "-o", "second.json")
    run(dotnet, "Probe.dll", "stream", "second.json", "10", "Second.exe")
    if "Game.exe" in (tmp / "second.json").read_text("utf-8"):
        raise ValueError("Exported stream contains the name of an omitted stream")
    # Remove 3 of the twenty 10 ms frames. Both primary fragments must
    # survive, even if the longest individual piece is now the other stream.
    run(cli, "trim", "dual.json", "--remove", "0.083..0.117", "-o", "split.json")
    run(dotnet, "Probe.dll", "fragments", "split.json", "2", "17")
    run(cli, "merge", "dual.json", "dual.json", "-o", "paired.json")
    run(dotnet, "Probe.dll", "fragments", "paired.json", "2", "40")
    run(cli, "trim", "paired.json", "--remove", "0.083..0.117", "-o", "paired-cut.json")
    run(dotnet, "Probe.dll", "fragments", "paired-cut.json", "4", "34")
    run(cli, "merge", "dual.json", "split.json", "-o", "mixed.json")
    run(dotnet, "Probe.dll", "fragments", "mixed.json", "3", "37")
    run(cli, "import", "mixed.json", "--archive", "-o", "mixed.rustcapx.json")
    archive = json.loads((tmp / "mixed.rustcapx.json").read_bytes())
    if len(archive["runs"]) != 6:
        raise ValueError("Rust did not preserve the six original stream fragments")
    fixtures = sorted(FIXTURES.glob("*.csv"))
    if not fixtures:
        raise SystemExit("No CSV fixtures")
    for i, fixture in enumerate(fixtures):
        dest = f"import-{i}.json"
        print(fixture.name, flush=True)
        run(cli, "import", fixture, "--output", dest)
        run(dotnet, "Probe.dll", "read", dest)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, default=ROOT / "target" / "debug" / ("rustcapx-cli.exe" if os.name == "nt" else "rustcapx-cli"))
    parser.add_argument("--model-only", action="store_true", help="Check the C# writer and reader control only")
    parser.add_argument("--capframex", type=Path, required=True,
                        help="Path to a trusted CapFrameX source checkout for this optional test")
    args = parser.parse_args()
    if not (args.capframex / "source/CapFrameX.Data/RecordManager.cs").is_file():
        parser.error("--capframex must point to the root of a CapFrameX source checkout")
    if not args.model_only and not args.cli.is_file():
        parser.error("Build rustcapx-cli first or pass --cli FILE")
    target = ROOT / "target"
    target.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="legacy-interop-", dir=target) as workspace:
        verify(Path(workspace), None if args.model_only else args.cli.resolve(), args.capframex.resolve())


if __name__ == "__main__":
    main()

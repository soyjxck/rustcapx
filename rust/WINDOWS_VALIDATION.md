# Windows validation with recorded evidence

The validation scripts and migration notes are in the [source bundle](SOURCE_BUNDLE.md). If you have the portable desktop ZIP, extract the matching source archive and run the commands from its root.

`rust/tools/qualify_windows.py` reads finished recordings of the native DXGI and Direct3D 9 collector and of PresentMon. It shows side by side what they can and cannot prove. It works offline through `rustcapx-cli import` and `rustcapx-cli analyze`. It never starts a recording, a game or a sensor, and it changes no setting.

For a game with the floating overlay off and on, use the separate [HUD comparison](#compare-hud-off-and-on) and [game compatibility worksheet](#game-compatibility-worksheet).

**RustCapX 0.6.1 test plan** · The [earlier results](../RUST_MIGRATION.md#rtx-4090-validation-plan) cover several builds. RustCap 0.4.1 captured 464 DXGI calls in four seconds on the *Trails from Zero* title screen while another window had focus. Its HUD, shortcut and paired collector checks used test windows. RustCapX 0.5.0 also passed a physical Alt+O and F11 test on the focused title screen. A second F11 stopped recording at 110 frames, monitoring resumed and Alt+O closed the HUD. In 0.5.1, the CLI reproduced the earlier file’s analysis offline. A separate D3D11 test saved 57 calls in two seconds using commands sent to the registered handlers. It did not exercise physical shortcuts. These checks do not establish gameplay, exclusive fullscreen, VRR, frame generation, input latency or overhead results for 0.5.1, 0.6.0 or 0.6.1.

## Public tester checklist

The [0.6.1 beta](https://github.com/soyjxck/rustcapx/releases/tag/v0.6.1) uses GPUI and Direct3D 11. Record the ZIP's SHA-256 and the build information from `BUILD-INFO.txt`. For a [local build](PACKAGING.md#build-the-windows-programs), include the source commit and any local changes. Keep separate results even if both executables show the same version number.

Use any supported Windows x64 PC. Mark each item **pass**, **fail**, **blocked** or **not run**. A replay is enough for the first checks. Only try live capture where permitted. If tracing is denied, report the error and skip the live steps.

- [ ] **Clean Windows start.** Use a separate Windows installation without an existing profile. For the beta, [verify and extract the entire package](README.md#updates-and-recovery) into a fresh writable folder. For a local build, copy the programs into their own folder outside `target`. Launch `.\rustcapx.exe --portable` as a standard user. Check that Harbor opens, switch themes, exit and relaunch the same way. Verify the theme persists and settings stay in `RustCapX-Data`. Flag any missing runtime or graphics error.
- [ ] **GPUI controls.** In **Capture**, select **Example replay**, set a start delay and cancel the countdown. In **Overlay**, choose **Replay open run**. Pause, seek with the pointer and use **Home** and **End** on the focused replay slider. Check that the metrics follow the cursor and the example stays unchanged. Check keyboard focus, scrolling and long labels in both themes at a narrow window width.
- [ ] **Replay.** Close the app and run `.\rustcapx.exe --portable --demo-hud`. Check that the HUD updates with the main window minimized and clicks reach the window beneath. Exit and reopen normally in portable mode before testing keys.
- [ ] **Physical keys in a game.** Enable **Overlay → Game shortcut** and **Settings → Session controls → Global hotkeys**. Note any registration conflict. Minimize RustCapX, focus a permitted windowed or borderless game and physically press **Alt+O**. Check the HUD updates without taking focus. Press **F11** once and keep the game focused for the default 20 seconds. Expect the HUD to hide during recording and monitoring to resume after saving. Repeat with a second **F11** to stop early. Press **Alt+O** to dismiss monitoring. Check both files in **Library** for the renderer, duration and frames. Monitoring alone should add no file.
- [ ] **Second physical display.** Use an extended desktop and record both resolutions and scaling factors. In **Capture** or **Overlay**, choose the other screen under **Companion**. Start replay or monitoring separately. Minimize the main window and check placement, readability, updates and game focus. Close the companion and check the session continues. During replay, reopen it and disconnect that display if practical. The companion should close without moving onto the first screen. Test **Large view** separately by moving the main window to display two during replay and pressing **Esc** to return.
- [ ] **Manual upgrade to 0.6.1.** Use a disposable copy of the 0.6.0 beta with a backed-up portable profile and a sample recording. Follow the [manual upgrade steps](README.md#upgrading-to-rustcapx). Confirm the version in **Settings → Updates**, check the saved preferences and reopen the sample. Test restoration in a fresh folder with the verified earlier package and copied profile.
- [ ] **In-app update.** The updater skips GitHub prereleases, including 0.6.1. Standalone executables support checks only. If a newer regular release with a project-signed ZIP is available, use a disposable copy of the complete portable beta and follow [Updates and recovery](README.md#updates-and-recovery). Verify discovery, download, restart, version, preferences and reopening the sample. Mark unavailable steps **not run**.
- [ ] **Report the result.** Include the build, Windows version, GPU and driver, steps, expected and actual behavior, and any error text. For live tests add the [game worksheet](#game-compatibility-worksheet) and distinguish title screen from gameplay. Keep originals private and redact paths, account names and identifying labels from shared material.

## Try it without a game

From the repository root, with Python 3.10 or later and the Rust toolchain:

```powershell
cargo build --locked --no-default-features -j 1 --bin rustcapx-cli
python -B rust/tools/test_qualify_windows.py --example
```

The second command writes a synthetic pair below `target\` and prints the command that analyzes it. The report says `Paired recordings. Present timing: agrees.` It also says `No paired evidence`, because the files are marked as synthetic.

## Which recordings answer which question

| Question | Record | The report can show | It cannot show |
|---|---|---|---|
| Do both collectors see the same Present calls? | Both at the same time, for the same process | Matched calls and how their starts, intervals and time in `Present` differ | What reached the display, or which collector is right if they differ |
| How does a scene run with another setting or collector? | One after another, several times each | Both sets of figures and which conditions differ | That equal figures mean agreement, or what caused a difference |
| What does one file hold? | One file | Observed values, gaps, losses and sensors | Anything about the other collector |

## Record later, when you decide to

> These commands start live traces. Use them only when the PC is ready for a live test and the game permits it. Windows requires trace rights, which an elevated session or a member of Performance Log Users has. rustcapx-cli never asks for elevation and changes no permissions.

For a pair, start both within a few seconds. Task Manager shows the process ID under **Details**.

```powershell
# First console
.\rustcapx-cli.exe capture --native --pid 4242 --duration 60 --output native.json
# Second console
.\rustcapx-cli.exe capture --presentmon C:\Tools\PresentMon.exe --pid 4242 --duration 60 --output presentmon.json
```

- **Length.** 30 to 120 seconds are enough. P0.1, the 0.1% low and P99.9 need 1,000 intervals.
- **Originals.** Keep the files as rustcapx-cli saved them. A trimmed, merged or raw export file loses its recorder, its loss counts or the meaning of its clock, and cannot be paired. The tool finds the common window by itself.
- **Overhead.** Two collectors cost more than one. A pair checks the collectors. It is no performance measurement.
- **Your own PresentMon CSV.** Record it with `--qpc_time_ms`, or it lacks the performance counter. Add `--track_frame_type` for the labels and a `--session_name` of its own.
- **Separate recordings.** Keep scene, settings, limiter, driver and frame generation the same, and write them down, since the files do not hold them. Make at least three runs of each. `rustcapx-cli compare` shows how far runs of one collector differ. A difference between collectors within that range means nothing.

## Analyze

```powershell
python -B rust/tools/qualify_windows.py --native native.json --presentmon presentmon.json --origin recorded --output evidence.json
```

This prints the report and saves the same data as JSON. Name only one recording to see what it holds.

| Option | Effect |
|---|---|
| `--origin recorded` or `synthetic` | Your statement about the files. Without `recorded` nothing counts as evidence. |
| `--same-scene` | Your statement that separate recordings show the same scene. The report repeats it as unverified. |
| `--native-run N`, `--presentmon-run N` | Chooses a swap chain. By default it is the one both files have, else the one with the most rows. |
| `--json` | Prints JSON instead of text. |
| `--output FILE` | Also saves the JSON. An existing file is never replaced. |
| `--include-labels` | Adds names, IDs, dates and import notes. See [Privacy](#privacy). |
| `--require-paired-evidence` | Ends with exit code 3 unless every condition is met. |
| `--cli FILE` | Uses another rustcapx-cli, such as `target\release\rustcapx-cli.exe`. The default is the debug build. |

Exit codes: 0 report, 1 no report, 2 wrong command line, 3 unmet requirement.

## Read the report

**RESULT** starts with the kind of evidence.

| Recordings | Meaning |
|---|---|
| Paired | The same process and swap chain, and at least half of the calls line up on the performance counter. |
| Independent | All others, such as runs made one after another. Both columns are shown, without a difference. |
| Overlapping, do not line up | The same stream at the same time, but the calls do not match. Find out why first. |
| Different applications | Described one by one and not compared. |

For a pair, **Present timing** is one of these:

- **agrees**: at least 99% of the calls on either side have a partner, and the P99 of the interval differences is at most 0.1 ms.
- **differs**: calls are missing on one side, or the intervals differ by more.
- **partly observable**: what can be matched agrees. The rest are PresentMon rows that do not tell when `Present` was called.
- **too short**: fewer than 100 intervals can be compared.

Paired evidence requires known recorders, original files, `--origin recorded`, separate trace sessions, matching direct Present timing and no synthetic input or reported losses. A missing loss counter stays unknown, so inspect that warning before trusting a pair. Reconstructed intervals from older PresentMon tables can be compared for diagnosis but cannot meet this evidence check. **CHECKS** lists the reasons and remaining uncertainties.

**How calls are matched.** A native row is stamped at the call. PresentMon 2 stamps the start of the CPU work, so the tool adds `MsCPUBusy` to get the call ([column definitions](https://github.com/GameTechDev/PresentMon/blob/main/README-ConsoleApplication.md)). PresentMon writes 0 there for a frame the application did not present, and the tool does not guess the call of such a row. Two calls belong together if they are the nearest to each other and at most 0.25 ms apart. The limits are conventions of this tool, and every report repeats them. The 0.1 ms leave room for the stamps of two sessions. The [notes on the CapFrameX build of PresentMon](https://github.com/CXWorld/CapFrameX/blob/46f7632635c42618b958417e90d0a9fd4fa02134/source/CapFrameX.PresentMonInterface/PresentMon/README.md) report differences below 0.04 ms for 99.9% of the values.

**Frame generation.** The native collector measures Present calls. It cannot identify generated frames. If returns are missing it may include refused calls. A driver may label frames as `Application` even with generation enabled. For RTX 4090 analysis, inspect the display intervals and note bursts separately. Treat `Presents per app frame` as a ratio of the available labels.

**Missing is not zero.** `unknown` and `-` mean that the file does not say. `not observable` means that no `Present` call can tell it, such as display times in a native recording. If the results of the calls are not `recorded`, calls that the runtime refused may count as native frames.

**Sensors** shows which readings exist and how much of the run they cover. It keeps the fields of one GPU feed together, counts the other feeds, and omits adapter identifiers. The order of preference is NVML, discrete HWiNFO, Windows counters and integrated HWiNFO. With comparable feeds the one with more load coverage wins. A feed can be missing a metric even when another device reports it. Windows 3D engine use and NVIDIA GPU utilization measure different activity. Logical CPU tracks are counted separately. A feed label cannot establish which card rendered the game.

**Sensor warnings** remain visible even if the capture has readings from another source. The report flags interrupted feeds, a fallback that lacks NVIDIA metrics, discarded sample history and HWiNFO reads without a shared lock. These issues affect the interpretation of sensor measurements independently of the Present timing comparison.

**Repeat a figure.** `Its range` gives the common window on the axis of each file. `rustcapx-cli analyze native.json --run 1 --range START..END` shows the same figures.

## What no report proves

- Which GPU rendered the frames. A GPU label is text in a file.
- That separate recordings show the same scene.
- Displayed or dropped frames and latency from native data.
- Anything beyond the two files.

## Privacy

A report has no names, paths, dates, process IDs, swap chain addresses, sensor names or absolute counter times. It has the SHA-256 and size of each input, so that it can be tied to the files later. `--include-labels` adds names. Comments stay out even then. If rustcapx-cli cannot read a file, the tool does not quote the reason, because it can contain names. Run `rustcapx-cli analyze FILE` to see it.

The tool works on copies in `target\windows-evidence-*` and deletes them at the end. If it is killed, delete that folder yourself.

## Bounds

256 MiB per input, 128 MiB as an archive, 300,000 rows per run and 180 seconds per rustcapx-cli call. Larger recordings are refused.

## For other programs

Without `--include-labels`, the same files, options and rustcapx-cli version give the same bytes. A later run can therefore confirm a report.

| Field | Content |
|---|---|
| `comparison.kind` | `paired`, `independent`, `unresolved`, `mismatched` or `single` |
| `comparison.pairing` | Counts, shares, `ranges_s` and differences as PresentMon minus native. `null` unless the calls were matched. |
| `comparison.present_figures[]` | `metric`, `native`, `presentmon`, `difference` (`null` unless paired) and `enough_intervals` |
| `conclusion` | `present_timing`, `paired_evidence`, `unmet` and `text` |
| `captures.native`, `captures.presentmon` | `input`, `source`, `run`, `time`, `rows`, `losses`, `calls`, `channels`, `origin`, `sensors`, `metrics` and `notes`, or `null` |
| `checks[]` | `status` (`conflict`, `attention`, `unknown` or `ok`), `area` and `text` |
| `claims_hardware_run` | Always `false` |

## If a result surprises you

| Report | Likely reason |
|---|---|
| Independent, although both ran together | The process or swap chain differs, a file was edited, or a CSV lacks the counter or `MsCPUBusy`. **PAIRING** and **SOURCE AND CLOCK** show which. |
| Overlapping, do not line up | The game reports its own app timing to PresentMon, as some frame generation runtimes do. The rebuilt time is then that of the application's call. |
| Native Presents without a partner | Lost events, or calls that the runtime refused while the results are not `recorded`. |
| PresentMon rows without a partner | Lost native events, or presents outside the native DXGI and D3D9 event paths. |
| Intervals differ, starts match | PresentMon 2.0 to 2.3 reports `FrameTime`, which runs from one CPU start to the next. |
| All starts are equal to the tick | One recording in two forms, or synthetic data. |

## Compare HUD off and on

`rust/tools/compare_hud.py` compares **separate repetitions** of one scene. Use original saved desktop recordings and one collector. From the repository root with a built debug CLI, the following single command reads three pairs and writes a new JSON report.

```powershell
python -B rust/tools/compare_hud.py --origin recorded --same-scene --mode borderless `
  --pair off1.json on1.json --pair off2.json on2.json --pair off3.json on3.json `
  --output hud-borderless.json
```

- Always list **off first, on second** within each `--pair`, even when the on recording was made first. One pair is enough to inspect the numbers. For a repeated comparison, plan at least three neighboring pairs per build. Alternate which condition goes first to reduce warm-up and order bias. Four pairs give each order two repetitions.
- To compare **two builds** in one report, add `--before old-off1.json old-on1.json` for each earlier pair to the same command. The `--pair` files are the newer build. The build assignment, recorded origin, unchanged scene and mode are your declarations. No file proves them.
- Use `--source presentmon` for RustCapX recordings made with the PresentMon console. Native Windows capture (DXGI or D3D9) is the default. Mixed-runtime results remain descriptive. Match the API as well as PID and swap chain. Never sum rates across runtimes. Choose a stream separately in any multi-stream recording, for example `--pair "off.json#2" "on.json#1"`. Stream numbers start at 1. Check the game stream in Analysis first.
- Use `--cli FILE` to select another local rustcapx-cli, `--json` to print JSON, or `--require-evidence` to return 3 for a descriptive-only report. Invalid input returns 1 and a command-line error returns 2. The tool never overwrites an output. It uses the same input bounds as the collector check, works on one private copy at a time under `target/hud-comparison-*`, and omits identifying labels, paths and absolute clocks. JSON includes the input hashes, stream numbers, coverage, counters and individual measurements.

### Repeat a planned check

Choose the repetition count and any acceptable loss **before** looking at the results. Warm up the same scene first. For example, run off/on, on/off, off/on, on/off. Save this plan as a UTF-8 CSV beside the recordings. Keep the plan private since it contains file names.

```csv
stage,off,on
after,off1.json,on1.json
after,off2.json,on2.json
after,off3.json,on3.json
after,off4.json,on4.json
```

```powershell
python -B rust/tools/compare_hud.py --origin recorded --same-scene --mode borderless `
  --pairs-file pairs.csv --max-fps-loss-pct 2 --output hud-check.json
```

`--pairs-file` replaces all `--pair` and `--before` arguments. Use the exact header above. Each row starts with `after` or `before`. Include at least one `after` row. Relative paths start at the CSV folder. Quote names containing commas and append `#N` inside the quotes to select a stream. A missing file stops the check. Keep every planned pair, including slow ones, and record interruptions in the worksheet.

`--max-fps-loss-pct` is optional. The example uses 2% only to illustrate the rule. It requires evidence for **all** supplied builds and tests **each after pair** against its own off baseline at full precision. A change of −2% meets that limit. A single −3% exceeds it even if the median is zero. Earlier pairs provide context and have no loss limit. The tool still prints the report on exit 3 and saves it if you supplied `--output`.

| JSON `fps_loss_budget.status` | Exit | Meaning |
|---|---|---|
| `within` | 0 | Every observed after pair met the chosen limit. |
| `exceeded` | 3 | At least one after pair exceeded it. |
| `insufficient_evidence` | 3 | A comparison limit prevented a verdict. Inspect `limits`. |

The budget accepts 0 to 100 inclusive. `fps_loss_budget.after_pairs_over_limit` lists the affected pair numbers even when evidence is insufficient. Without the option, `fps_loss_budget` is `null`. This checks observed average Present FPS only. It gives no guarantee about future runs or frame-time spikes.

### Read a HUD comparison

**Check the pairing first.** The counter gives the order and the gap in seconds between the last row of the earlier stream and the first row of the later stream. Pair numbers follow input order within each build. If another supplied recording from either build falls between the two runs (`intervening_runs`), the report stays descriptive. The same applies if the counts of off-first and on-first pairs differ by more than one in either build. The tool cannot detect omitted runs or explain long gaps. Check the log and compare the two orders separately in `summary.by_first`. Opposite shifts can cancel in the overall median.

**What changed?** Each row uses measured Present intervals. Within a pair the change is on minus off, and FPS change in percent is 100 times that difference divided by off FPS. Negative FPS change means fewer Presents per second. Positive frame-time change means longer intervals. The table shows the median and full range across repetitions, giving each pair equal weight. A median of differences can differ from a difference of medians. With two builds the last table subtracts the earlier medians from the newer ones, separately for off, on and the paired difference. For example, moving from −4% to −1% is +3 percentage points. Check the off baseline and the spread before attributing a shift to the overlay. The range is descriptive and gives no confidence level.

**What counts?** The tool identifies the offending pair and stops on any of these problems. It never drops outliers.

- Switched or reversed HUD requests, conflicting OBS requests, edited, merged or synthetic runs, unknown recorders or inconsistent process identity.
- Differences in application, runtime, requested duration, sensor tracks, known CPU/GPU labels or PresentMon settings.
- Identical inputs or overlapping performance-counter windows. Keep all repetitions on the same Windows boot. The tool checks the clock against the timeline and, for native capture, against individual Present intervals.
- An incomplete trace or a trace or selected stream whose duration differs from the request by over 10%. Each stream needs at least 100 valid intervals, no gaps after the first row, ordered timestamps and interval totals within 2% of the stream span. Average Present FPS must agree with 1,000 divided by the mean interval in milliseconds.
- Reported losses, unreadable rows, failed or invisible native Presents or reconstructed intervals.

**What remains uncertain?** Older desktop files and CLI captures lack `metadata.rustcapx_desktop`. Their off/on labels come solely from argument order and remain unverified. Missing trace loss counters, unknown DXGI results or over 1% of calls without results, sensor failures or truncation, evidence of generated frames or bursts, insufficient repetitions, fixed order and missing declarations also limit the report to descriptive results.

A recorded HUD request cannot establish visibility. Present timing cannot establish displayed FPS, input latency, game compatibility or causation. A limiter may hide an FPS cost. The [in-memory HUD example](README.md#measure-hud-work-on-a-saved-recording) measures a different part of the work.

## Game compatibility worksheet

Keep a separate row and report for each game, graphics API, display mode and frame-generation setting. Record the game and RustCapX builds, Windows and driver versions, GPU, scene, resolution, refresh rate, scaling, VSync/VRR, limiter, HUD layout and sampling settings alongside the originals. Keep OBS and telemetry fixed. Note the actual order, warm-up and any interruptions. For saved desktop runs check the opt-in that permits the floating HUD during recording. Confirm that it was visible throughout **on** and absent throughout **off**. A replay or the editor preview cannot establish this.

| Game / API | Mode (`--mode`) | Game frames in saved file | HUD visible, updates, correct monitor | Click-through, focus, Alt+Tab, clean close | Off/on report and observations |
|---|---|---|---|---|---|
| — | `windowed` | Not run | Not run | Not run | Not run |
| — | `borderless` | Not run | Not run | Not run | Not run |
| — | `exclusive` | Not run | Not run | Not run | Not run |

The desktop HUD uses a separate window. It may be hidden in exclusive fullscreen. Record a hidden HUD as a visibility failure even when the game produces valid timing data. For a Vulkan title, record the actual API manually. PresentMon can label it `Other`. A missing native DXGI stream alone says nothing about visibility. Keep blocked or unsupported cases explicit and respect the game's rules.

## RTX 4090 worksheet

The rows below are blank tests for 0.6.1. The Windows smoke test described in `RUST_MIGRATION.md` under **What the Windows smoke test covered** used a small local window. It covered target exit, interruption of an individual recorder, a second recording and exact trace cleanup separately from these game checks. Record one row at a time and keep the originals beside the JSON report.

| Test | Look for | Result |
|---|---|---|
| Both collectors, frame generation off, fixed limiter, 60 s | Paired, agrees, no losses | Not run |
| The same with DLSS frame generation | Paired, agrees, bursts, display intervals present | Not run |
| Ctrl+C in both consoles during a recording | End `stopped`, files saved | Not run |
| Close the game during a recording | End `process exited`, files saved | Not run |
| A second pair right after the first | Paired, agrees. `logman query -ets` lists no `RustCapX-` session afterwards | Not run |
| Both with `--sensors` | GPU readings from NVML, coverage near 100% | Not run |
| A capture using only `--logical-cpu` | Individual processor tracks, no GPU reads, and a heat map on replay | Not run |
| `--hwinfo` with an existing feed, then with sharing unavailable | Distinct readings when available, gaps and warnings otherwise | Not run |
| A Vulkan game | Record whether native sees indirect DXGI calls or no frames. Check the PresentMon stream and API label separately. | Not run |
| An account without trace rights | A clear error and no file | Not run |
| Three runs each without and with a collector | The game's own benchmark result stays within the spread of repeated runs | Not run |

## Check the tool

```powershell
python -B rust/tools/test_qualify_windows.py
python -B rust/tools/test_compare_hud.py
```

The collector tests run every scenario against a stand-in and, if the debug build exists, against rustcapx-cli itself. A skipped `WithCfx` means that only the stand-in was tested. Pass `--cli FILE` to require a certain rustcapx-cli. The HUD comparison tests use synthetic recordings and the Python stand-in only.

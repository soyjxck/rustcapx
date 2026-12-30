# Migrating from CapFrameX to RustCap

RustCap 0.2 captures and analyzes frame timing, compares runs, and draws a desktop overlay. The **Pacer** page offers launch settings for [supported game engines](rust/README.md#limit-a-compatible-game), checks recorded rates, simulates limits and measures local timer waits. A renderer can enforce a cap through the Rust library, C/C++ SDK or explicit Vulkan layer. **The desktop cannot impose a frame cap or scanline synchronization on an arbitrary game.** The FPS field also sets the reference period for scoring recorded intervals.

[User guide](rust/README.md) · [Developer kit](rust/DEVELOPER_KIT.md) · [Windows validation](rust/WINDOWS_VALIDATION.md) · [Portable build and notices](rust/PACKAGING.md) · [Rust workspace](Cargo.toml) · [Reference version 1.9.3.3](https://github.com/CXWorld/CapFrameX/tree/46f7632635c42618b958417e90d0a9fd4fa02134)

## Try RustCap on Windows

The desktop is `rustcap.exe`, the command line is `rustcap-cli.exe`, and the read-only local MCP server is `rustcap-mcp.exe`. If you used the earlier Rust preview, change the executable paths in your launchers. Previous session files, layout exports and the original MCP tool names remain readable. See [the upgrade notes](rust/README.md#where-records-go) for profile locations.

Open the extracted `rustcap.exe` as a normal user. For a portable profile in a writable directory, launch `.\rustcap.exe --portable`. The three **Harbor flythrough** runs are synthetic. Use `.\rustcap.exe --portable --demo-hud` to preview the floating overlay on these recordings. Neither a game, a sensor driver, RTSS nor PresentMon is required. The desktop needs an OpenGL graphics context.

1. Open a copy of a CSV or CapFrameX JSON. Check the selected process and swap chain. Distinct swap chains can represent different workloads within one recording.
2. In **Analysis**, compare **Present**, **Display** and **Application** where the file supports them. Look for import warnings and missing values. **Consistency** shows the average change between adjacent frame times and the time spent over a selected frame budget.
3. Drag to select the same scene in each run. Keep the selection as a new copy before exporting. Use **+ Compare** and inspect the graphs and outliers. A merged record retains separate runs.
4. Choose **Replay open run** or **Replay selection** on **Capture** or **Overlay** to see the recorded data on a movable timeline. You can view the HUD inside the editor while keeping the separate window disabled.
5. For a virtual trial, choose **Pacer → GPU busy** and a row range. Compare **Cadence**, **Balanced** and **Strict** with the real recording kept open. These trials treat each duration as serial work. CPU and GPU work in a game can overlap, and a Present interval can already include idle time.
6. Save a RustCap archive to preserve the complete record. For compatible JSON, older CapFrameX sees the largest stream of each capture and all its selected parts. Rust restores the remaining tracks. Keep the original since a legacy re-save can discard extensions.
7. Use **Share** for manual exchange. Default summaries omit program, hardware and process labels. An optional public note goes to everyone with folder access. For a full run, review the contents and confirm the warning first. Use **Save original** on receipt to keep the exact bytes.

### Try the limiter without a game

From the repository root with the Rust toolchain, Windows SDK, Visual Studio C++ tools and Python 3.11 or later available, run the following.

```powershell
cargo build --locked -j 1 --bins
.\target\debug\rustcap-cli.exe pace --fps 100 --work-ms 4,25,4,4 --policy cadence --samples --json
.\target\debug\rustcap-cli.exe pace --fps 100 --work-ms 4,25,4,4 --policy balanced --samples --json
.\target\debug\rustcap-cli.exe pace --fps 100 --work-ms 4,25,4,4 --policy strict --samples --json
.\target\debug\rustcap-cli.exe pace --fps 120 --probe 60 --json
python -B rust/tools/check_pacing.py --keep
```

The first three commands after the build simulate the same workload. At 100 FPS the 25 ms stall produces release intervals of 10, 25, 5 and 10 ms with Cadence. Balanced and Strict both give 10, 25, 10 and 10 ms. Balanced preserves the original schedule through small timer delays. Strict enforces a full period between releases even after a small delay. The next command actually waits on the CPU, measures wake-up lateness and reports missed slots. Scheduling delays can lower throughput. No timer test establishes display latency.

Open the printed `pacing-demo.json` path. In **Compare → Frame pacing**, select **100** and **Present**. The CLI equivalent is `rustcap-cli.exe compare pacing-demo.json --pacing 100`. Both synthetic runs average 100 FPS. A steady 10 ms cadence has zero successive change. Alternating 6 and 14 ms intervals have 8 ms of successive change, P1 of 71.43 FPS and half their frames over a 10 ms budget. Neither run trips the default stutter rule. Select **Inspect** to see where the changes occurred. This example checks the analyzer against known input. It does not measure a game or enforce a wait.

## Why the original build needed private code

The public project contains the [integration adapter](https://github.com/CXWorld/CapFrameX/tree/46f7632635c42618b958417e90d0a9fd4fa02134/source/CapFrameX.OSD.Integration), but the [original build rules](https://github.com/CXWorld/CapFrameX/blob/46f7632635c42618b958417e90d0a9fd4fa02134/source/Directory.Build.props) select a separate renderer project when present. Without that checkout the solution uses [seven prebuilt DLLs](https://github.com/CXWorld/CapFrameX/blob/46f7632635c42618b958417e90d0a9fd4fa02134/external/CapFrameX.OSD-prebuilt/README.md). They contain editor controls, interop, the native core, two DirectX hooks and two Vulkan layers. A public adapter and prebuilt libraries let someone compile the client without the ability to rebuild or audit the renderer.

The Rust desktop uses its own [overlay renderer](rust/src/overlay.rs) and [tile reader](rust/src/templates.rs) in a click-through window. It loads none of the private binaries and registers no layer. The separate [developer kit](rust/DEVELOPER_KIT.md) lets a cooperating program composite an RGBA HUD or limit its own presents. Public layouts and recordings are test inputs. The optional compatibility check compiles a small subset of the original record classes with an installed .NET SDK.

## Coverage and remaining differences

| Area | Rust implementation | Boundary |
|---|---|---|
| Capture | [Windows DXGI and D3D9](rust/src/native_capture.rs), optional [PresentMon](rust/src/capture.rs), countdown, stop, monitor-only and benchmark series | Native pairs Present starts and returns, excludes test and failed calls where results exist, and reports result gaps. It cannot establish display cadence, GPU completion, drops or frame origin. |
| Frame analysis | [Statistics](rust/src/analysis.rs), [consistency](rust/src/analysis/consistency.rs), [timeline inspection](rust/src/synchronization.rs), [diagnostics](rust/src/diagnostics.rs), per-run clocks and selections | Missing observations are distinguished from measured zeros. Application timing falls back to present timing if labels cannot establish the distinction. Bursts alone cannot establish frame generation. |
| Repeated runs | [Series](rust/src/desktop/series.rs), manual groups, outliers, comparison plots and reports | Repetitions start manually. The primary stream by row count can differ from the scene you intended. Inspect each original when multiple streams are present. |
| Files | [CSV import](rust/src/csv_import.rs), [JSON compatibility](rust/src/session_json.rs), archive, trim, exclude, merge, raw CSV, summary CSV, HTML and JSON, PNG of this app | Individual source files are limited to 512 MiB. Original settings and accounts are separate. Full records and raw exports can contain identifying details. |
| Sensors | [Local sampling](rust/src/telemetry.rs), [HWiNFO shared memory](rust/src/hwinfo.rs), [coverage and efficiency](rust/src/sensors.rs), [power log alignment](rust/src/power_log.rs) | Opt-in CPU, [logical processor](rust/src/logical_cpu.rs), RAM, NVML and Windows GPU counters. An existing HWiNFO feed adds supported sensor values. No privileged hardware service or vendor driver installation. |
| Overlay | Monitor selection, seven [built-in dashboards](rust/src/desktop/designs/dashboards.rs), editable layouts, CPU heat maps, public tiles, bounded embedded PNGs and OBS text. [In-process HUD](rust/src/overlay/host.rs) for applications that draw the texture themselves | Desktop window for windowed and borderless use. For exclusive fullscreen use Large view on a second monitor. Drawing inside the game needs host integration. Some legacy widgets, icons and custom fonts remain unsupported. |
| Pacing | [Deadline scheduling](rust/src/pacer.rs), [host SDK](rust/host-sdk/README.md), [Vulkan pacing](rust/vulkan-pacer/README.md), [simulator](rust/src/pace_lab.rs) | Windows x64 developer libraries are separate. The Vulkan layer requires the host to enable it and provide a target rate. Each queue has one limiter. |
| Exchange | [Verified folder copies](rust/src/sync_folder.rs) with public summaries or explicitly approved full archives | An external sync program handles transport. The checksum cannot verify authorship. No account service or background publishing. |
| Automation | [CLI](rust/src/cli.rs) and [five read-only stdio tools](rust/src/automation.rs) for explicitly named files | No web listener, remote capture control, account login, cloud uploads, auto-updater or network catalog. |
| Delivery | Windows CI, local x64 [portable ZIP](rust/package.ps1), [source ZIP](rust/SOURCE_BUNDLE.md) and separate SDK | Unsigned by default. The app can request signing with an existing publisher certificate and timestamp service. No MSI, service registration, automatic startup or public release. |

### Differences to check before switching

**Starting a run.** With Native Windows and Monitor only, **Auto-monitor** can watch a selected executable for the rest of the session. Focus for one second starts an unsaved preview without sensors or OBS. Stop disarms the watcher. Use Find windows or enter the PID of the process doing the rendering. The configurable global shortcuts start disabled. With foreground selection enabled, the capture shortcut targets the focused window once. It can select a launcher or another app, so keep the game in focus. Manual Start uses the selected PID. Start and save sounds are optional. A failed save leaves the record available for recovery.

**Monitoring and recording.** The capture shortcut normally stops monitoring without saving. During monitoring, choose **Start recording** or explicitly assign the shortcut to that action for the current session. RustCap discards the rolling preview and closes its trace before opening another trace for the same PID. Use **Allow game restarts** to group separate recordings across PIDs when the executable name, runtime and settings match. This grouping cannot distinguish installations with the same filename.

**Frame generation and PC latency.** Check the [Frame delivery panel](rust/src/desktop/analytics/delivery.rs) for measured coverage, frame labels and known drop flags. The [HUD](rust/src/overlay/readout.rs) can use measured Display intervals for stutter and low FPS when the source reports reliable display timing. Present events alone cannot prove what reached the panel. Check the selected timing in Analysis. A recorded multiplier cannot identify the upscaler or label individual frames. PC latency needs a compatible, instrumented source. Native DXGI cannot supply it.

**Sensors and records.** Capture-time hardware sampling and attaching system details to a saved capture are separate opt-ins. An imported power log differs from live PMD acquisition. Review metadata before sharing full archives. Use the library browser to inspect older recordings without redirecting new recordings into that collection.

**Desktop.** The interface is English only. There is no system tray mode, cloud account or remote control service.

## RTX 4090 validation plan

### Updated standalone preview, 30 December 2026

Use **Overlay → Set up game HUD** for a live session. Choose **Native Windows**, pick the renderer with **Find windows**, then start manually or enable **Auto-monitor**. For titles that hide a floating window, use **Large view** on the other display. For another graphics API, try the optional PresentMon console. Check **Analysis → Frame delivery** before interpreting generated, dropped or displayed frames.

**Live validation.** Checks used a normal Windows account with no new drivers, hooks or sensor polling.

| Test | Result | What remains open |
| --- | --- | --- |
| Direct3D 9, small window | All 76 Present calls inside a four-second capture matched the program's timestamps. All 75 interval differences were below one counter tick. | This verifies the API path with a test program. No Direct3D 9 game was tested. |
| Direct3D 11, RTX 4090 | All 173 calls and returns matched the test window over six seconds. RustCap and the separately supplied PresentMon console matched all 169 calls in their overlap. The P99 absolute interval difference was 0.0039 ms. | Display delivery and frame generation require other measurements. |
| Auto-monitor and the floating HUD | A focused test application triggered monitoring. The first readout appeared in 1.89 seconds. The HUD followed two swap chains, kept the target in focus and passed nine hit tests each in windowed and 3840 × 2160 borderless modes. The preview ended without a recording. | A desktop test window cannot establish compatibility with protected or exclusive games. |
| Trails from Zero, opening sequence | Two four-second recordings saved 464 calls each. With the HUD requested first, the descriptive comparison measured 116.002 FPS on and 116.017 off. The game closed and both traces ended. | The game lacked focus when sampled. These short runs cannot establish focused-game visibility or the FPS cost of the overlay. |

**Earlier checks using private compatibility inputs.** The full feature set passed 1,589 Rust tests and the smaller configuration passed 998. They overlap. Four documentation tests, both Clippy configurations, the timer scenarios and 1,936 independent checks across 11 CSVs also passed. The game launch options were tested as command arguments and environment settings. Compatibility with a particular game or anti-cheat policy still needs to be established.

**HUD drawing cost.** The saved STALKER 2 file was replayed offline with the same release example in both builds. Four 20-update runs per build alternated in two groups of old, new, new, old. The layout stayed at 1× with 28,764 pixels. The median of the four median update times fell from 0.808 ms to 0.623 ms (23%). The median of their P95 times fell from 0.921 ms to 0.793 ms. This measures frame calculations and software painting together. It excludes sensors, desktop composition and the game. The sample cannot predict a change in game FPS.

**Before sharing a build.** The packager adds and verifies the Google and Canonical font credits and EGL and WGL registry notices. The [remaining checks](rust/REDISTRIBUTION.md) cover third-party attribution, license choices, runtime distribution, artwork and source fixtures. Windows SDK signing tools are available on the test PC. No current-user code signing certificate with a usable private key was found. The unsigned archive is for local evaluation.

### Short live game check, 30 December 2026

**Trails from Zero** (Steam, Direct3D 11, 3840 × 2160 client area). Only the opening sequence was exercised, with a local portrait mod installed. The check drove the RustCap desktop library using its own egui events in an isolated test application. The HUD was a real Windows window. The test sent no game input, used no injection, changed no display modes and started no sensor polling.

- At the initial standalone commit, a five-second manual stop saved 581 Present calls and their returns. The HUD showed 54 live readouts. All 144 sampled hit tests reached the game.
- With the updated code, two four-second timed recordings each saved 464 Present calls, including 463 valid intervals. The new comparison tool found 116.014 and 116.015 Present FPS with the HUD requested off and on respectively. No trace loss was reported. Each trace went away and the game closed normally.
- In the updated run, the external window was absent when disabled and present with the expected click-through flags in 14 samples when enabled. None hit the HUD. Those points also missed the game window. The game did not have foreground focus during sampling. This leaves actual visibility over a focused game, exclusive presentation and the impact on performance unverified. One short pair in an opening sequence cannot quantify overhead. Use the [matched scene worksheet](rust/WINDOWS_VALIDATION.md) for that.

**Frame generation replay.** A separate offline check uses the supplied STALKER 2 FrameView recording. Across the last 1,500 rows, P1 is 105.31 FPS on measured Display intervals and 68.01 FPS on Present intervals. All 183 rows in the final second report instrumented latency, averaging 28.38 ms. The regression test checks Display P1 and 1% low, low stutter and the disappearance of latency when those last readings are missing. This is recorded data from another machine.

### Portable 0.2.0 preview checks, 30 December 2026

- **Capture.** In a six-second check on the RTX 4090, the packaged CLI matched all 172 Direct3D 11 Present calls and returns timed by a small test window. No trace loss was reported. The signed PresentMon console and native capture matched 169 of 169 calls over their common 5.86 seconds. The P99 absolute difference between intervals was 0.0106 ms. Both traces closed. RustCap recorded the console's SHA-256 and left its file version empty, consistent with the missing Windows version resource. The packaged desktop opened both recordings together.
- **Live HUD.** A test harness running the updated desktop library monitored two swap chains without saving. The HUD drew over a 500 × 300 window and a borderless 3840 × 2160 window. Pixel samples showed clear edges and visible text. All nine hit tests per mode reached the test window. The HUD never took focus. These checks kept DXGI in windowed mode.
- **Packaged replay.** The floating HUD had transparent margins and a translucent panel over a controlled solid background. All nine hit tests reached that background before and after sampling. Replay advanced while minimized, restored and closed normally.
- **Offline HUD cost.** On the same saved STALKER 2 recording, 20 updates of the default layout at 1× took a median of 0.819 ms and a P95 of 1.393 ms for calculation and CPU drawing together. The earlier build measured 0.776 ms and 0.874 ms respectively. The higher tail warrants repeated measurements. These short samples exclude the compositor, sensors and game, so they cannot establish an FPS penalty.
- **Regression checks.** 1,553 Rust tests with all features, 988 with default features disabled, four documentation tests and 171 Python tests passed. The two Rust configurations overlap. Both Clippy runs passed with warnings denied. Independent calculations passed 1,936 checks across 11 CSVs. Pacing simulations and the staged CLI and read-only MCP smoke tests passed.
- **Distribution.** The local unsigned ZIP passed file, source fingerprint and dependency checks. Requiring a publisher correctly rejected it. The [redistribution review](rust/REDISTRIBUTION.md), a trusted signing identity, independent verification and broader game coverage remain open.

### What the Windows smoke test covered

On 30 December 2026 a short Windows x64 test used a 400 × 240 D3D11 window on the default adapter. The native collector matched all 147 Present calls and their returns in a five-second trace against performance counters in the test program. A second, paired test used the signed PresentMon console from the legacy checkout as a reference. Within the overlapping 5.63 seconds, the two collectors matched all 166 calls with a P99 absolute interval difference of 0.0105 ms and no reported event or buffer loss. The reference console is optional and stays out of the portable ZIP.

At 125% desktop scaling, the first OpenGL overlay lost transparency on the actual desktop even though its screenshot looked correct. The [Windows overlay](rust/src/overlay/layered.rs) now sends the renderer's pixels to a layered window. A repeat over two solid backgrounds confirmed transparent edges, a translucent panel and mouse pass-through. Replay continued while the app was minimized. This exercise covered one desktop configuration. The original two samples did not log the adapter name.

Later runs queried the adapter used by the test window itself and confirmed an **NVIDIA GeForce RTX 4090**. Native capture saved 87 frames on target exit and 61 after a stop request. The optional console could take several seconds to supply its first row. RustCap now tells you when its first frame has arrived, and the recording clock excludes startup. A repeat with the console saved 176 consecutive calls on target exit and 101 on stop. The test queried each trace by its exact name and confirmed cleanup. A six-second check of two interleaved swap chains matched all 45 calls on one and 94 on the other, including a change of active window. The legacy export selected the larger stream and the RustCap archive retained both. No game benchmark, sensor sampling or display mode qualification was performed.

### What the HUD covered

The desktop HUD was visible above the test program's windowed D3D11 swap chain and its borderless flip-discard window spanning the 3840 × 2160 primary display. The program rendered into small 400 × 240 buffers and kept the combined rate below 24 calls per second. During a 7.21-second capture, all 168 calls and returns matched the program's own timestamps across the two streams. The test checked the panel, foreground readings and clear edges against known backing colors. Nine Windows hit tests per mode reached the underlying application, and the HUD never took focus. The two-second borderless phase kept DXGI in windowed mode.

This corresponds most closely to CapFrameX's **Hook-Free** option. RustCap's **Overlay → Set up game HUD** prepares a monitor-only session. Choose a window or enter the renderer's process ID and start monitoring. The HUD stays on the display chosen in the editor by default. Enable **Follow a borderless game across displays** to follow the focused game while it fills a display. Returning to the selected display after a focus change can leave the HUD over another application. Window geometry alone cannot establish exclusive fullscreen. Graphics API support for the selected capture source determines whether it has readings to show. The optional Vulkan pacing layer draws no HUD.

| In the original desktop | In RustCap |
| --- | --- |
| In-game, the original default for new profiles, with DirectX or Vulkan integration and compatibility fallbacks | No automatic injection or game profiles. Choose a compatible windowed or borderless mode. |
| Hook-Free, a separate display overlay | The closest match. Pick a display and a process. The floating HUD is click-through and independent of the capture source. The **REPLAY** label identifies offline data. |
| RTSS, a separate server | No RTSS client or server required. The Rust desktop does not enforce a limit on an arbitrary game. |
| Off | Turn off **External overlay** to capture with no floating window. |

**Monitor for** has its own session timer, up to four hours. Ending monitoring discards the preview. Switching back to **Record** restores the capture timer, up to one hour. Start a new session to follow a game that relaunches with a new process ID.

### Live limiter checks

The C interface paced a small Direct3D 11 window on the RTX 4090 at a strict 15 FPS. The shortest of 179 measured SDK release intervals was 66.7208 ms. An independent five-second native recording found 74 matching calls and 73 intervals, averaging 14.93 FPS. A separate run of the same scene using only its 30 FPS safety ceiling averaged 29.41 FPS. These are two short, separate observations. No comparison of overhead is implied.

The [explicit Vulkan layer](rust/vulkan-pacer/README.md) ran with the Windows Vulkan 1.4.357 loader, one FIFO swapchain and the same model of GPU. The test requested the layer at instance creation. With no limit, Present went directly to the driver. With a strict 10 FPS limit it went through RustCap. The two runs averaged 24.26 and 9.97 returns per second respectively. These timings include the driver. The layer was visible only to the test application. No loader registration was needed.

To inspect two saved recordings together, use `rustcap.exe --portable --compare before.rustcap.json after.rustcap.json`. The first run is the baseline. Short recordings can validate call matching, but a single frame can dominate a tail statistic. Look for the sample-size warning.

### What still needs a repeatable game scene

Start with saved records. Run the [offline checks and RTX 4090 worksheet](rust/WINDOWS_VALIDATION.md) on a matched pair of recordings. A CPU-rendered preview cannot establish click-through, transparency, game compatibility or presentation on your monitor. **RTX 4090 game compatibility and overhead remain unqualified.**

When the machine is suitable for live testing and the test is authorized, use a repeatable scene and a single frame limiter. Separate runs with and without frame generation. Begin with telemetry and the floating overlay disabled. Compare the same scene with each integration enabled separately to check overhead. Use the same clock in both halves of a comparison. Check how many valid display intervals exist and inspect reported drops before attributing a spike to the game.

An earlier private compatibility check used a Stalker 2 FrameView recording from an RTX 5090. The [synthetic 2× example](fixtures/synthetic/recordings/SyntheticFrameView2x.csv) exercises the same distinction with generated timings. In the original recording, the two clocks gave very different results. The original reports a 2× multiplier and contains 3,652 display intervals. Present timing marks about 97.7% of the measured time as stutter. Display timing marks 0% under the same rule. This result applies to that file and the chosen clock. It cannot establish another GPU's performance or estimate input latency.

Before relying on capture results, verify normal stop, cancellation, target exit, trace permissions, lost-event reporting, a missing console, unsupported sensor readings and a second capture after shutdown. For the overlay check borderless visibility, click-through, mixed DPI and display configuration changes. For release work verify the dependency notices, signing and reproducibility on a clean machine.

## Offline checks

The [guide](rust/README.md#offline-verification) has the commands. [Independent CSV calculations](rust/tools/verify_metrics.py) cover present and display timing on nine reproducible synthetic recordings. The earlier eleven-file compatibility results used separate private inputs. The [optional compatibility check](rust/README.md#optional-check-against-capframex) uses a separate, trusted CapFrameX checkout. It reopens new records with the original C# reader and checks raw frame exports with isolated methods from the original CSV reader. [Package verification](rust/tools/verify_package.py) checks the ZIP, files, PE headers, Windows resources and source fingerprint, with an optional staged CLI and stdio smoke test. Keep the source tree unchanged between packaging and verification.

# Migrating from CapFrameX to RustCapX

The [RustCapX 0.6.1 Windows x64 beta](https://github.com/soyjxck/rustcapx/releases/tag/v0.6.1) uses GPUI and Direct3D 11. You can keep your existing CapFrameX installation and try RustCapX with copies of your recordings. The two apps have separate settings. RustCapX can capture frame times, analyze runs and display a floating HUD without RTSS.

**The closest match is CapFrameX’s Hook-Free overlay.** The RustCapX desktop draws a separate window. It cannot force a HUD into exclusive fullscreen or apply a frame cap or scanline sync to an arbitrary game.

[User guide](rust/README.md) · [Windows checks](#rtx-4090-validation-plan) · [Developer kit](rust/DEVELOPER_KIT.md) · [CapFrameX reference source](https://github.com/CXWorld/CapFrameX/tree/46f7632635c42618b958417e90d0a9fd4fa02134)

## Try RustCapX on Windows

1. [Download the 0.6.1 beta manually](https://github.com/soyjxck/rustcapx/releases/tag/v0.6.1). Follow the release instructions to verify the ZIP with its detached project signature (`.zip.sig`). The Windows executables are unsigned, so Windows may warn about an unknown publisher.
2. Extract the entire ZIP to a fresh, writable folder. For an isolated profile, open PowerShell there and run `.\rustcapx.exe --portable`. Settings and recordings stay in `RustCapX-Data` beside the executable. Launching without `--portable` uses the [normal Windows profile](rust/README.md#where-records-go).
3. Try the [Harbor flythrough walkthrough](README.md#try-it-without-a-game). All three runs are synthetic. To launch a floating replay directly, run `.\rustcapx.exe --portable --demo-hud`.

The updater skips GitHub prereleases. When moving from 0.5.1, close the old app first and use the same launch mode. For portable mode, copy your previous `RustCapX-Data` folder beside the new executable before opening it. If you used **RustCap** before the rename, follow the [one-time upgrade guide](rust/README.md#upgrading-to-rustcapx).

### Bring over a recording

1. In **Library → Browse…**, choose the folder containing your existing CapFrameX JSON or supported CSV files. Browsing leaves your save location unchanged. Open one file and check the import notes, process and swap chain.
2. In **Analysis**, compare **Present**, **Display** and **Application** where measured. Drag over a scene. Choose **Capture → Replay selection** to review it offline or **Keep selection** in Analysis to make a copy.
3. Pin runs with **+ Compare**. Match the scene and timing source across runs. Separate swap chains within one recording can represent simultaneous workloads. Treat each benchmark repetition as its own recording.
4. Choose the output that fits your reader. Keep the original, particularly if you plan to save again in an older version of CapFrameX.

| Goal | What to use |
| --- | --- |
| Retain all streams, missing values and independent sensor clocks in RustCapX | **Export → RustCapX archive** |
| Open a copy in CapFrameX | **Save copy** writes compatible JSON. The legacy reader sees the stream with the most frames in each recording. RustCapX restores the others from its extensions. Saving again in another app can discard them. |
| Give the legacy reader a particular stream | For the second run, use `.\rustcapx-cli.exe import input.json --run 2 --output second.json`. |
| Share a result | Summary exports omit identifying labels by default. Review raw CSV, screenshots, notes and full records for private data. A shared folder makes a copy available to everyone with access. |

The file limit is 512 MiB per input. See [storage, export and upgrade notes](rust/README.md#where-records-go) for details, including profiles from the earlier Rust preview.

## Coverage and remaining differences

| CapFrameX workflow | RustCapX 0.6.1 beta |
| --- | --- |
| Hook-Free HUD | **Overlay → Set up game HUD** enables a click-through window and selects **Monitor only**. Choose a display in the editor. **Companion** opens a separate dashboard. **Large view** uses RustCapX’s main window on a second display. |
| Integrated DirectX or Vulkan overlay | Exclusive fullscreen or protected surfaces may hide the desktop HUD. A cooperating host can draw the [SDK overlay](rust/host-sdk/README.md) itself. The [Vulkan layer](rust/vulkan-pacer/README.md) provides pacing only. |
| RTSS frame limit | [Compatible games](rust/README.md#limit-a-compatible-game) can receive a launch option for Source, Godot or DXVK. Other games need their own limiter or a driver setting. Set the analysis budget with **Target FPS** in **Analysis → Pacing**. |
| Capture without an overlay | Leave **External overlay** off. [Native Windows](rust/README.md#live-capture-on-windows) listens for Direct3D 9 and DXGI Present calls. For other graphics paths, try a separately installed, trusted PresentMon 2 console and verify that it reports the required data. |
| Benchmark series | Start each run manually or choose **Repeat automatically** to schedule the next recording after a successful save. You control the game and reset the scene. RustCapX uses the largest stream by frame count and keeps every original. Check the selected stream before comparing results. |
| Sensors and stream output | [Opt-in sensors and OBS](rust/README.md#sensors-and-obs) can use Windows counters, NVML or an existing HWiNFO feed. Attaching system details is a separate choice. A power log can be aligned after recording. |
| Accounts and automation | Use [folder sharing](rust/README.md#sharing-between-pcs), the [CLI](rust/README.md#command-line) or [local MCP server](rust/README.md#local-mcp-server) with explicit grants for live capture and visual edits. The portable package supports [automatic updates](rust/README.md#updates-and-recovery). There is no hosted account service or remote capture control. |

### Differences to check before switching

**Check access.** Live capture requires [Windows trace permissions](rust/README.md#windows-trace-permissions). If access is denied, check membership in **Performance Log Users** before starting the game.

**Find the renderer.** Start with a windowed or borderless game. In **Capture**, choose **Native Windows → Find windows** and select the game’s rendering process. A launcher can have a different PID. Windows must permit event tracing. If access is denied, saved recordings and example replay remain available.

**Separate preview and recording.** Select **Monitor only** and choose **Start monitoring** for live readings. **Auto-monitor** can start a preview after the selected executable has focus for one second. The setting lasts for the current session. Stopping manually disarms it. **Start recording** discards the preview and opens a fresh trace. The floating HUD normally hides during recording. Enable **Settings → Recording preferences → Show overlay during recordings** to keep it visible. The default capture length is 20 seconds.

**Use the familiar shortcuts.** Turn on **Overlay → Game shortcut** once. To record with **F11**, enable **Settings → Session controls → Global hotkeys** each session. Minimize RustCapX and press **Alt+O** in the focused game to monitor it. Press **F11** while monitoring to start a recording or **Alt+O** to stop monitoring. RustCapX preserves your saved key choices. If CapFrameX already owns these shortcuts, change one app’s bindings or close it first.

**Check which clock you are reading.** Native capture measures when the application calls Present and, where available, how long the call takes. It cannot tell which frames appeared on screen. Avoid adding counts from different graphics APIs. Both can report the same frame.

- For frame generation, check **Analysis → Pacing → Frame delivery** for coverage and frame labels. **Application** can fall back to Present timing when labels are missing. A multiplier alone cannot identify generated frames.
- The HUD shows current Present FPS. It can use measured Display intervals for lows and stutter when [coverage is sufficient](rust/README.md#measurement-conventions). PC latency requires an instrumented source.
- Check **Consistency** for changes between adjacent frame times. Two runs can have the same mean FPS and very different pacing.

### Try the limiter without a game

For this optional example, use the [source checkout and build tools](rust/README.md#build-from-source) and Python 3.11 or newer. From the repository root, build the CLI and generate two synthetic recordings.

```powershell
cargo build --locked -j 1 --no-default-features --bin rustcapx-cli
python -B rust/tools/check_pacing.py --keep
```

Open the printed `pacing-demo.json` in RustCapX. In **Compare → Frame pacing**, set **Target FPS** to **100** and choose **Present**. Both runs average 100 FPS.

| Frame pattern | P1 FPS | Mean change between frames | Frames over 10 ms |
| --- | ---: | ---: | ---: |
| Steady 10 ms | 100 | 0 ms | 0% |
| Alternating 6 and 14 ms | 71.43 | 8 ms | 50% |

The same script checks simulated stalls and fractional frame rates. To inspect a single stall, try the following.

```powershell
.\target\debug\rustcapx-cli.exe pace --fps 100 --work-ms 4,25,4,4 --policy cadence --samples --json
```

After the 25 ms stall, Cadence allows a 5 ms interval to return to its original schedule. Repeat with `--policy balanced` and `--policy strict`. Each gives 10 ms after this stall. See [timer and simulation details](rust/README.md#simulate-and-test-the-timer) for smaller delays and live CPU wait tests.

## Why the original build needed private code

CapFrameX 1.9.3.3 includes a public [integration adapter](https://github.com/CXWorld/CapFrameX/tree/46f7632635c42618b958417e90d0a9fd4fa02134/source/CapFrameX.OSD.Integration). Its [build rules](https://github.com/CXWorld/CapFrameX/blob/46f7632635c42618b958417e90d0a9fd4fa02134/source/Directory.Build.props) use a separate renderer checkout when available and otherwise select [prebuilt libraries](https://github.com/CXWorld/CapFrameX/blob/46f7632635c42618b958417e90d0a9fd4fa02134/external/CapFrameX.OSD-prebuilt/README.md). These allow the client to build without the renderer source.

RustCapX builds its own [overlay renderer](rust/src/overlay.rs) and [layout reader](rust/src/templates.rs). The desktop installs no drivers, registers no Vulkan layer and injects no code into a game. Only the [optional legacy reader test](rust/README.md#optional-check-against-capframex) requires a separate CapFrameX checkout and .NET SDK.

## RTX 4090 validation plan

Use the [public tester checklist](rust/WINDOWS_VALIDATION.md#public-tester-checklist) to repeat these checks on your PC. Results refer to application Present calls on a single Windows PC with an RTX 4090. They do not establish displayed frames, latency or monitoring overhead. The earlier results below apply to the builds named in each section. They do not verify live game behavior in 0.6.1.

### RustCapX 0.5.1, 1 January 2027

- The released build (718d5ce) analyzed the 0.5.0 *Trails from Zero* file offline. Both CLIs returned identical JSON analysis with a 120 FPS reference. Physical shortcuts in that game were tested on 0.5.0.
- In the successful D3D11 test, commands went directly to the registered shortcut handlers. The two-second timer saved 57 calls, all inside the host brackets. The largest interval difference was 0.0143 ms. The host lost focus during recording, so monitoring stayed off.
- The replay HUD passed nine of nine click-through checks on each of a 500 × 300 window and a 3840 × 2160 borderless window. It never took focus.
- The same CLI binary matched 84 of 84 D3D12 calls with 83 intervals. The Vulkan host exposed 69 DXGI calls during a four-second trace. Both traces closed without reported event or buffer loss. Other Vulkan presentation paths remain unverified.

### RustCapX 0.5.0, 1 January 2027

The rename build (`5531d7a`) opened the Harbor example in both themes and started with existing preferences. The local package passed all 15 file checks, project signature verification and CLI and MCP smoke tests. The old and new CLIs returned identical metrics and pacing for all 56 intervals in a saved 57-frame test-window recording. This checked file compatibility. No public update download was exercised.

In a separate test of the same build, a tester used the physical shortcuts with RustCapX minimized and the *Trails from Zero* title screen in focus. **Alt+O** opened the HUD. **F11** started recording and a second **F11** stopped it after 0.94 seconds. The HUD disappeared during capture, returned after saving and closed with **Alt+O**. The game retained focus and the trace closed. One file matched the game process, with 110 DXGI calls, 109 positive intervals, no failed calls and no reported event or buffer loss. This verified the HUD window state and manual stop. It did not measure legibility, automatic stop, gameplay or overhead.

### RustCap 0.4.1, 1 January 2027

These checks used one Windows installation with an RTX 4090 and one physical display (build `98dc0c1`).

| Target | Observation | Limit |
| --- | --- | --- |
| *Trails from Zero* title screen, 3840 × 2160 | Capture by PID recorded 464 DXGI calls on one swap chain in four seconds, with no failed calls or reported event or buffer loss. | Another window had focus. Gameplay and in-game HUD visibility remain untested by this run. |
| Focused D3D11 test window | Monitoring opened the HUD. Recording hid it, saved 57 frames in two seconds and resumed monitoring. Dismissal closed the trace. | Messages went directly to the registered Alt+F21 and F11 handlers. This bypassed physical keys and the default Alt+O binding. |
| Minimized replay over a test window | All nine hit tests reached the host in each mode (500 × 300 windowed and 3840 × 2160 borderless). The HUD never took focus. | These were window hit tests. Physical clicks in a game still need checking. |
| D3D12 test window | The host and native CLI agreed on 84 calls and 83 intervals over six seconds. | One instrumented host. |
| Vulkan test window | The host logged 118 successful submissions over its lifetime. Native capture saw 70 DXGI calls during four seconds. | The windows differed in time. This was indirect DXGI observation, so the counts cannot establish Vulkan coverage or losses. |
| DXGI test window with both collectors | Native and PresentMon matched 168 of 168 calls over 5.839 shared seconds. The maximum absolute interval difference was 0.0032 ms. | Both ran concurrently. Automatic fallback and display timing were outside this comparison. |

Six separate two-second replay samples on a lightweight host gave median rates of 28.93 Present calls/s with the HUD off and 28.77 with it on. CPU accounting was coarse and only five of nine points hit the host in the last sample. These samples cannot quantify game overhead or establish a regression.

Eight isolated 0.4.0 → 0.4.1 update cases covered restart, backup restoration, rollback, busy-state refusal and tamper rejection using local transfers on the same Windows installation.

### Updated standalone preview, 30 December 2026

The following checks used local Windows x64 builds from before the rename to RustCapX. They establish what was measured on one machine. They do not qualify every game, driver or display mode.

| Check | Result |
| --- | --- |
| Direct3D 9 test window | The packaged CLI matched all 77 Present calls and returns inside four seconds against timestamps from the test program. |
| Direct3D 11 test windows on an RTX 4090 | Two overlapping swap chains produced 50 and 97 calls in seven seconds. The CLI kept them separate and matched all 147 starts and returns. Both the D3D9 and D3D11 tests reported no lost events and closed their traces. |
| Live HUD on an RTX 4090 | A separate instrumented desktop test verified a 500 × 300 window and a 3840 × 2160 borderless window. All nine hit tests per mode reached the underlying test window. The HUD never took focus. Monitoring ended without saving a recording. Both tests used windowed DXGI presentation. |
| Packaged desktop | Two saved test recordings opened together with four streams. The replay HUD passed 72 click-through checks, displayed transparent edges and a translucent panel, and continued updating while the main window was minimized. |

### What the Windows smoke test covered

Earlier tests checked manual stop, target exit, a second recording and trace cleanup. In a separate paired Direct3D 11 check, native capture and a locally supplied PresentMon console matched all 169 calls in their common 5.86 seconds. The P99 absolute difference between reported intervals was 0.0106 ms. This compares two measurements of Present timing. Display latency requires separate measurements.

### Short live game check, 30 December 2026

Earlier builds recorded the opening sequence of *Trails from Zero* using Direct3D 11. Four short recordings each saved 464 Present calls. The game lacked foreground focus during part of the testing. A later attempt produced no matched pairs that met the test criteria. The recordings can be replayed, but they do not establish HUD visibility over a focused game or the cost of enabling it.

### Live limiter checks

A small Direct3D 11 program using the host SDK averaged 14.93 Present calls per second with a strict 15 FPS target. A separate Vulkan application explicitly enabled the pacing layer and averaged 9.97 returns per second at a 10 FPS target. These applications opted into pacing. Launch options for specific engines were checked as arguments and environment settings. Individual games can ignore or override them.

### What still needs a repeatable game scene

Use the [Windows validation worksheet](rust/WINDOWS_VALIDATION.md#rtx-4090-worksheet) for a specific game, driver and display mode. Keep the scene, timing source and limiter fixed. Compare repeated runs with the HUD off and on. Test frame generation separately and check display timing coverage before interpreting results. Exclusive fullscreen, anti-cheat compatibility, variable refresh and game overhead remain unverified.

## Offline checks

The [offline verification guide](rust/README.md#offline-verification) uses nine [synthetic recordings](fixtures/synthetic/recordings/). The RustCapX 0.5.0 package passed 1,584 independent checks across 4,433 frames. The [source bundle](rust/SOURCE_BUNDLE.md) includes the generator. Original third-party recordings and layouts are unnecessary for these checks.

Before the GPUI migration, two local builds of the same revision on one machine produced byte-identical unsigned Windows ZIPs with LLVM-MinGW UCRT. One build used a fresh checkout and an empty build directory. For the 0.6.1 GPUI desktop, use the [Windows x64 MSVC packaging checks](rust/PACKAGING.md#build-the-zip). The earlier result does not establish reproducibility with MSVC.

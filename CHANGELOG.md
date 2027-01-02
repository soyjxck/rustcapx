# RustCapX changelog

## 0.6.1 — [Windows x64 beta](https://github.com/soyjxck/rustcapx/releases/tag/v0.6.1)

[Download this beta manually](README.md#get-started), including when upgrading from 0.6.0. Verify the ZIP with the detached project signature on the release page. The Windows executables are unsigned.

- Switch between [Hibiki Dusk](docs/media/analysis-dark.png) and [Hibiki Daylight](docs/media/analysis-light.png) using the sun or moon button or **Settings → Appearance**. Existing dark and light preferences carry over. The floating HUD keeps its own colors.
- Read average FPS, P1 FPS, P99 frame time and stutter time together above the frame chart. The four metrics wrap into two rows in narrow windows.
- See interval coverage and mean frame-to-frame change side by side in **Frame delivery**. Hover over a change value for the full description.
- Preview the desktop at different Windows display scales with [`desktop_preview --scale`](rust/README.md#offline-verification).

## 0.6.0 — [Windows x64 beta](https://github.com/soyjxck/rustcapx/releases/tag/v0.6.0)

[Download this beta manually](README.md#get-started), including when upgrading from 0.5.1. The Windows executables are unsigned. Verify the ZIP with its detached project signature (`.zip.sig`) as described on the release page.

- Move the Windows desktop to [RustBurner’s GPUI fork](https://github.com/soyjxck/gpui/tree/v0.3.0-hibiki.1) and Direct3D 11. Try the [Harbor flythrough walkthrough](README.md#try-it-without-a-game) in either theme.
- Use the RustCapX desktop logo on the website, in exported HTML reports and on the CLI and MCP executables.
- Keep the floating game HUD in its own click-through window. The desktop renderer change leaves the capture backends and recording formats in place.
- Keep the desktop responsive after a file picker closes. Restore keyboard zoom, make focus visible while scrolling and confirm unsaved settings on exit.
- Preserve completed captures after a failed write. Report gaps in native and imported recordings and keep separate streams apart in merged exports.
- Calculate 1% and 0.1% low averages from the slowest intervals by rank. On capped runs, ties at the percentile boundary previously pulled ordinary frames into the average.
- Make the host SDK build independently and include the required cache information when optional MCP tools are enabled.
- Verify dependencies and license notices against the [Windows inventory](rust/REDISTRIBUTION.md) when building the [portable ZIP with MSVC](rust/PACKAGING.md#build-the-zip).

## 0.5.1 — [Windows x64 beta](https://github.com/soyjxck/rustcapx/releases/tag/v0.5.1)

This release uses egui and OpenGL.

- Keep the close prompt open when a game screenshot or video fails on the same frame as a close request, so the error stays visible.
- Separate the MIT license from historical CapFrameX notices and verify the attribution files when packaging. Include PresentMon credits in the desktop package and Vulkan header notices in the developer kit.
- Check the portable ZIP on a fresh Windows runner before release. Keep the signed update files and release key outside CI.
- Document [which games and test windows were checked](RUST_MIGRATION.md#rtx-4090-validation-plan) and [how to test shortcuts, a second monitor and recovery](rust/WINDOWS_VALIDATION.md#public-tester-checklist).

## 0.5.0 — Source preview

- RustCap is now **RustCapX**. Use the [one-time upgrade guide](rust/README.md#upgrading-to-rustcapx) to bring your recordings and preferences with you.
- Update shortcuts and scripts to use `rustcapx.exe` and `rustcapx-cli.exe`. The [MCP server](rust/README.md#local-mcp-server) is now `rustcapx-mcp.exe`, with tool names beginning with `rustcapx_`.
- [Rebuild integrations](rust/DEVELOPER_KIT.md#upgrading-an-integration) against the renamed SDK and Vulkan layer.

## 0.4.1 — Source preview

- Verify a Windows beta against its reviewed source archive and the project signature. See [the beta checks](rust/PACKAGING.md#check-a-project-signed-beta).
- Include the font positioning algorithm attribution and check more LLVM-MinGW runtime inputs.
- Keep private compatibility fixtures out of the public history checks and clarify automatic benchmark repetitions.

## 0.4.0 — Source preview

- Enable **Game shortcut** once to open a temporary HUD with **Alt+O** in a focused game. Enable **Global hotkeys** for the session to record with **F11**. New profiles use 20-second recordings.
- Optionally retry a silent native monitor with a trusted PresentMon console. Approval expires when the app closes.
- Save PNG screenshots or MP4 videos of a selected window independently of frame timing.
- Read optional RustBurner telemetry in the desktop, CLI and host SDK.
- Refresh navigation, library rows and metric cards in both themes. Expand German, French and Spanish coverage for analysis, game launch and the companion view.

## 0.3.0 — Source preview

- Analyze a recording with 15 local MCP tools, including stutters, regressions and timing coverage. Optional startup grants add library refresh, capture of a specific PID, sensor snapshots and visual preferences. See [access controls](rust/README.md#local-mcp-server).
- Save per-game presets, repeat a benchmark after each successful save, or use a separate companion window on a second monitor.
- Inspect **Analysis → Insights**, additional Windows GPU engine counters, HWiNFO readings and separate CSV latency tracks. **Capture** in the CLI can try native Windows events before an explicitly selected PresentMon console.
- Choose English, German, French or Spanish for the main controls. Some messages and advanced panels remain in English.
- Find shared copies by ID, select a personal sync folder, and use six additional game or engine presets in Pacer.

## 0.2.0 — Source preview

The desktop runs on Windows x64 independently of CapFrameX and RTSS. [Build from source](rust/README.md#build-from-source) and try the three synthetic *Harbor flythrough* runs without a game. This preview has no public Windows download. The [portable ZIP](rust/PACKAGING.md#build-the-zip) is an optional local build.

### Capture and monitor

- Record Direct3D 9 and DXGI Present calls for one process. The recorder separates runtimes and swap chains so simultaneous streams can be inspected individually.
- Choose a rendering window, enable optional global shortcuts or let **Auto-monitor** start a preview when the game receives focus. **Start recording** discards the preview and starts a fresh trace.
- Customize a click-through HUD for windowed and borderless games. **Large view** puts live readings or a replay on a second display. To keep the HUD visible during a saved run, enable **Settings → Show overlay during recordings**.

### Analyze and compare

- Open CapFrameX JSON and supported CSVs, replay a selection, pin runs for comparison and export a full-fidelity archive. Summary exports omit identifying labels by default.
- Compare Present, Display and Application timing where the recording supports them. **Frame delivery** shows measurement coverage, drop flags and instrumented latency. The HUD uses Present timing for current FPS and can use measured Display intervals for lows and stutter.
- Analyze saved runs with the CLI, compare [matched HUD-off and HUD-on recordings](rust/WINDOWS_VALIDATION.md#compare-hud-off-and-on) or give an MCP client access to selected recordings through a read-only local server.

### Frame pacing

- Request a limit at launch in [compatible Source, Godot or DXVK games](rust/README.md#limit-a-compatible-game). Check a recording against a target rate or simulate how different pacing policies recover from a stall.
- Developers can integrate the [host SDK](rust/host-sdk/README.md) or explicitly enable the [Vulkan pacing layer](rust/vulkan-pacer/README.md). Setting a reference FPS in Analysis leaves a running game unchanged.

### Windows updates

- **Settings → Updates** can check GitHub on demand or automatically. The default is manual.
- Complete portable builds can install a verified update immediately and restart, or download it automatically and install it on exit. The updater backs up the previous package and attempts to restore it if a file is locked.
- Each update requires a separate `.zip.sig` signature from the project. Windows Authenticode signing is optional. Installations that already use Authenticode also require the same publisher certificate. See [updates and recovery](rust/README.md#updates-and-recovery) for upgrading an earlier preview.

### Building and verification

- The [source bundle](rust/SOURCE_BUNDLE.md) includes reproducible synthetic recordings and layouts. Tests that need the original CapFrameX fixtures are optional.
- Choose the default MSVC build or an optional Windows UCRT build with LLVM-MinGW. Packaging checks the executable resources, runtime dependencies, notices and embedded fonts. The UCRT build also checks its linker maps.
- Export verified programs for [external signing](rust/PACKAGING.md#sign-the-verified-executables-elsewhere). Reassembly compares each program with the reviewed copy and checks its signature, publisher and timestamp.

### Known limits

Native capture is experimental. Present calls alone cannot establish displayed FPS, frame generation or input latency. The optional PresentMon console is a separate download. Protected surfaces and exclusive fullscreen can hide the HUD even when capture succeeds. See [migration notes and Windows test results](RUST_MIGRATION.md#rtx-4090-validation-plan) before relying on a particular configuration.

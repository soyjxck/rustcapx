# RustCap changelog

## 0.2.0 — Unreleased preview

This Windows x64 preview runs independently of CapFrameX and RTSS. Start with the built-in sample to explore three runs without opening a game.

### Capture and monitor

- Record DXGI or Direct3D 9 Present calls for one process. RustCap keeps runtimes and swap chains separate. A game can report the same frame through both APIs, so avoid adding their counts.
- Select a game window, configure global shortcuts or opt into automatic monitoring. Starting a recording discards the monitoring preview and begins a fresh trace.
- Customize a click-through overlay for windowed and borderless games. Enable **Settings → Show overlay during recordings** to keep it visible while recording. **Large view** puts live or replay readings in RustCap’s main window for a second display.

### Review and compare

- Open CapFrameX records and supported CSV files, select a scene, compare runs and replay a recording. Export a summary with identifying labels omitted by default.
- Inspect Present, Display and Application timing when available. The HUD shows Present FPS and uses measured Display intervals for lows and stutter when coverage is sufficient.
- Use the CLI to analyze saved runs or compare repeated HUD-off and HUD-on recordings with the [offline tools](rust/WINDOWS_VALIDATION.md).

### Build and verification

- Build an optional Windows UCRT package with LLVM-MinGW. RustCap checks the Windows resources, linked startup object, imported DLLs and target-specific notices.
- Export the three verified programs for signing elsewhere. Assembly checks their original executable images, publisher and timestamps. Release verification now requires the pinned candidate manifest hash.

- The source bundle includes nine generated recordings, eight original layouts and a local Git history check. The optional compatibility tests can still read separately supplied originals.
- The Windows package checks the reviewed dependency inventory, embedded fonts and notices. It omits the unused eframe fallback artwork. The signing readiness check is available without opening any private keys.

### Frame limits and compatibility

- Request a limit at launch in compatible Source, Godot and DXVK games. Other applications can integrate the host SDK or explicitly enable the Vulkan pacing layer.
- Native capture is experimental. Present events alone cannot establish displayed FPS or input latency. The optional PresentMon console is a separate download.
- Exclusive fullscreen and protected surfaces can hide the overlay even when capture works. See the [tested configurations and remaining gaps](RUST_MIGRATION.md#rtx-4090-validation-plan).

<p align="center">
  <a href="https://soyjxck.github.io/rustcapx/"><img src="docs/media/header.svg" width="100%" alt="RustCapX — Frame timing and analysis for Windows"></a>
</p>

<div align="center">

**Find the stutter your average FPS hides.**

Record frame times, compare runs and watch a live HUD on Windows. No RTSS, driver installation or game injection required.

<a href="#get-started"><img src="docs/media/start.svg" height="42" alt="Get started"></a>
&nbsp;
<a href="https://github.com/soyjxck/rustcapx/releases/tag/v0.5.1"><img src="docs/media/portable.svg" height="42" alt="Download the Windows x64 beta"></a>
&nbsp;
<a href="https://ko-fi.com/soyjack"><img src="docs/media/kofi.svg" height="42" alt="Support RustCapX on Ko-fi"></a>
&nbsp;
<a href="https://buymeacoffee.com/soyjack"><img src="docs/media/coffee.svg" height="42" alt="Buy Me a Coffee"></a>

[![Latest version](https://img.shields.io/github/v/release/soyjxck/rustcapx?include_prereleases&sort=date&label=version&color=3875bf&labelColor=282C34)](https://github.com/soyjxck/rustcapx/releases)
[![Total release asset downloads](https://img.shields.io/github/downloads/soyjxck/rustcapx/total?label=downloads&color=2278c4&labelColor=282C34)](https://github.com/soyjxck/rustcapx/releases)
[![GitHub stars](https://img.shields.io/github/stars/soyjxck/rustcapx?style=flat&label=stars&color=e7ac3b&labelColor=282C34)](https://github.com/soyjxck/rustcapx/stargazers)
[![Open issues](https://img.shields.io/github/issues/soyjxck/rustcapx?label=issues&color=8658bb&labelColor=282C34)](https://github.com/soyjxck/rustcapx/issues)
[![license MIT](https://img.shields.io/badge/license-MIT-298168?labelColor=282C34)](LICENSE)
[![Windows x64](https://img.shields.io/badge/Windows-x64-0078D6?labelColor=282C34)](https://github.com/soyjxck/rustcapx/releases)
[![Rust and egui](https://img.shields.io/badge/Rust-egui-b75e31?labelColor=282C34)](rust/Cargo.toml)

[Website](https://soyjxck.github.io/rustcapx/) · [Quick start](#get-started) · [Game support](#will-it-work-with-my-game) · [Updates](#updates) · [User guide](rust/README.md) · [Coming from CapFrameX](RUST_MIGRATION.md)

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/media/analysis-dark.png">
  <img src="docs/media/analysis-light.png" width="100%" alt="RustCapX Analysis showing 125.4 FPS on average and six long frame intervals in the synthetic Harbor flythrough.">
</picture>

The example above averages **125.4 FPS**, yet the longest frame interval takes **35.67 ms**. At 120 FPS the budget is just 8.33 ms. You can explore those spikes in RustCapX without starting a game.

## Get started

**[Download the Windows x64 beta](https://github.com/soyjxck/rustcapx/releases/tag/v0.5.1)** and follow the verification steps on the release page. Extract the entire ZIP into a writable folder, then run `rustcapx.exe` or `.\rustcapx.exe --portable`. The ZIP carries a project signature. Windows may warn about an unknown publisher. This prerelease requires a manual download.

Already using RustCap? [Upgrade manually once](rust/README.md#upgrading-to-rustcapx) to keep your settings and recordings. You can also [build a portable ZIP](rust/PACKAGING.md#build-the-zip) or run from source.

On Windows x64, install stable [Rust](https://rustup.rs/) with the MSVC toolchain, the Visual Studio C++ build tools and a Windows SDK. The desktop needs OpenGL. Open PowerShell at the root of the extracted source or checkout and run the following command.

```powershell
cargo run --locked -j 1 --bin rustcapx
```

The first build downloads the locked dependencies. RustCapX opens **Harbor flythrough**, three synthetic runs generated on your PC.

1. **Find a hitch.** In **Analysis**, drag across the spike near 14 seconds. Hover over a frame to see how far it missed the budget. Double-click to reset the range.
2. **Compare runs.** Pin the baseline with **+ Compare**, select a second run and pin it too. Open **Compare → Frame pacing** to see both against the same target.
3. **Try the HUD.** Open **Overlay → Replay open run** or launch the floating sample with the command below. The **REPLAY** label distinguishes it from live data.

```powershell
cargo run --locked -j 1 --bin rustcapx -- --demo-hud
```

For a self-contained copy, [build the portable ZIP](rust/PACKAGING.md#build-the-zip), extract it to a writable folder outside `target` and run `.\rustcapx.exe --portable`. Keep the adjacent `RustCapX-Data` folder when upgrading.

## Record a game

1. Enable **Overlay → Game shortcut** once. Leave RustCapX open or minimized.
2. Focus a windowed or borderless game and press **Alt+O**. Press it again to stop monitoring. This shortcut alone saves nothing.
3. To benchmark, enable **Settings → Session controls → Global hotkeys** before starting the monitor. Press **F11** in the game for a fresh 20-second recording. Press it again to finish early.

For manual selection, use **Overlay → Set up game HUD → Find windows**, pick the rendering window and choose **Start monitoring**. If a launcher hands off to another process, wait for the game and select it again. See [shortcut behavior and troubleshooting](rust/README.md#monitor-a-game).

**Monitor only** discards the preview on stop. **Start recording** begins a fresh capture. The HUD pauses during recording by default to reduce overhead. Enable **Settings → Show overlay during recordings** beforehand to keep it visible.

You can also save a screenshot or video of a selected window or show sensor readings shared by RustBurner. The [MCP server](rust/README.md#local-mcp-server) requires separate permission for live access.

## Will it work with my game?

| Feature | What to expect |
| --- | --- |
| Native capture | Experimental Windows event tracing records Direct3D 9 and DXGI Present calls, including common Direct3D 11 and 12 paths. Windows must grant tracing access. RustCapX keeps multiple swap chains separate. |
| Vulkan and OpenGL | Native capture misses most of these paths. A separately installed [PresentMon 2 console](rust/README.md#live-capture-on-windows) may provide readings. |
| Floating HUD | A click-through desktop window works best over windowed or borderless games. Exclusive fullscreen and protected surfaces can hide it even when capture works. Try **Large view** on another display. |
| Frame generation and latency | Present calls alone cannot establish displayed FPS or input latency. **Frame delivery** shows which measurements your source actually provides. |
| Frame limiting | [Request a limit at launch](rust/README.md#limit-a-compatible-game) for supported Source, Godot or DXVK titles. Changing the reference FPS in Analysis only changes the comparison budget. |

See [test results by version](RUST_MIGRATION.md#rtx-4090-validation-plan) and the [Windows tester checklist](rust/WINDOWS_VALIDATION.md#public-tester-checklist). Keep game protections enabled. Check the game's rules before using monitoring tools.

## Updates

Open **Settings → Updates**. **Manual** is the default. Use **Check for updates** to look on GitHub now or **Notify me** to check at startup and daily while idle.

With the complete portable package, choose **Download and verify** followed by **Install and restart**. For automatic downloads and installation when you quit, select **Install on exit**. RustCapX verifies each update with its built-in public key and keeps a backup. No paid Windows signing certificate is required.

GitHub prereleases require a manual download. The updater checks regular releases only. Running directly from Cargo lets you check for updates only. See [first install and recovery](rust/README.md#updates-and-recovery).

## Analyze an existing recording

Drop a CapFrameX JSON file or a supported CSV onto the desktop. To try the CLI without a graphics context, analyze one of the [synthetic fixtures](fixtures/synthetic/recordings/).

```powershell
cargo run --locked -j 1 --no-default-features --bin rustcapx-cli -- analyze fixtures/synthetic/recordings/SyntheticPresentMon.csv
```

Explore the [CLI](rust/README.md#command-line), [local MCP tools](rust/README.md#local-mcp-server), [sensor sampling and OBS](rust/README.md#sensors-and-obs), the [host SDK](rust/host-sdk/README.md) or the [explicit Vulkan pacing layer](rust/vulkan-pacer/README.md).

## Build and verify

```powershell
cargo build --workspace --locked -j 1
cargo test --workspace --locked --all-targets --all-features -j 1 -- --test-threads=1
```

The workspace builds independently of CapFrameX. See [offline verification](rust/README.md#offline-verification), [Windows validation](rust/WINDOWS_VALIDATION.md), [source bundles](rust/SOURCE_BUNDLE.md) and [release packaging](rust/PACKAGING.md).

## Help and feedback

- [Report a bug](CONTRIBUTING.md#report-a-bug) using synthetic data when possible. Raw recordings can reveal application names, paths and hardware details.
- [Contribute a change](CONTRIBUTING.md#prepare-a-change-for-review) or [report a security concern privately](SECURITY.md).
- Read the [changelog](CHANGELOG.md) and [migration guide](RUST_MIGRATION.md).

## Origins and licenses

RustCapX is an independent Rust rewrite based on the public [CapFrameX source](https://github.com/CXWorld/CapFrameX/tree/46f7632635c42618b958417e90d0a9fd4fa02134). The [MIT license](LICENSE) retains the original copyright. The [historical notices](rust/notices/capframex-NOTICE.txt) cover components of the original application. See the [distribution guide](rust/PACKAGING.md#where-rustcapx-ends) for what this build includes. RustCapX has no affiliation with the Rust Project, Rust Foundation, Facepunch or CapFrameX.

Public tests use original synthetic inputs. The [fonts](rust/fonts/README.md) and [dependency notices](rust/notices/) have their own terms. See [redistribution review](rust/REDISTRIBUTION.md) before sharing a build.

<p align="center">
  <a href="https://soyjxck.github.io/rustcapx/"><img src="docs/media/header.svg" width="100%" alt="RustCapX — Frame timing and analysis for Windows"></a>
</p>

<div align="center">

**Find the stutter your average FPS hides.**

Record frame times, compare runs and watch a live HUD on Windows. No RTSS, driver installation or game injection required.

<a href="#get-started"><img src="docs/media/start.svg" height="42" alt="Get started"></a>
&nbsp;
<a href="https://github.com/soyjxck/rustcapx/releases/tag/v0.6.1"><img src="docs/media/portable.svg" height="42" alt="Download RustCapX 0.6.1 beta for Windows x64"></a>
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
[![Rust with GPUI](https://img.shields.io/badge/Rust-GPUI-B84A22?labelColor=282C34&logo=rust&logoColor=white)](rust/Cargo.toml)

[Website](https://soyjxck.github.io/rustcapx/) · [Quick start](#get-started) · [Game support](#will-it-work-with-my-game) · [Updates](#updates) · [User guide](rust/README.md) · [Coming from CapFrameX](RUST_MIGRATION.md)

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/media/analysis-dark.png">
  <img src="docs/media/analysis-light.png" width="100%" alt="RustCapX frame analysis showing 125.4 FPS on average and six spikes above 30 ms in the synthetic Harbor flythrough.">
</picture>

The example above averages **125.4 FPS**, yet the longest frame interval takes **35.67 ms**. At 120 FPS the budget is just 8.33 ms. You can explore those spikes in RustCapX without starting a game.

**New in 0.6.1** · Switch between [Hibiki Dusk](docs/media/analysis-dark.png) and [Hibiki Daylight](docs/media/analysis-light.png) with the sun or moon button in the top right. The desktop remembers your choice and keeps your game HUD colors separate.

## Get started

The **[RustCapX 0.6.1 beta for Windows x64](https://github.com/soyjxck/rustcapx/releases/tag/v0.6.1)** uses GPUI and Direct3D 11. The updater skips GitHub prereleases, so download this beta manually even if you have 0.6.0.

1. Download `rustcapx-0.6.1-x64-unsigned-preview.zip`, its checksum (`.zip.sha256`) and its detached project signature (`.zip.sig`). Follow the verification steps on the release page before extracting the ZIP. The Windows executables are unsigned, so Windows may warn about an unknown publisher.
2. Extract the entire ZIP to a fresh, writable folder. If upgrading an existing portable profile, close the old app and copy its `RustCapX-Data` folder beside the new executable.
3. Run `rustcapx.exe` for a normal profile or `.\rustcapx.exe --portable` to keep settings and recordings in `RustCapX-Data` beside the app.

Coming from **RustCap**? Follow the [one-time upgrade guide](rust/README.md#upgrading-to-rustcapx).

### Try it without a game

RustCapX opens **Harbor flythrough**, three synthetic runs generated on your PC.

1. **Find a hitch.** In **Analysis → Pacing**, select **Baseline** and **Present**. Drag across the spike near 47.6 seconds and hover over it to see the 35.67 ms interval. Double-click the chart to reset the range.
2. **Compare runs.** Pin **Baseline** with **+ Compare**, select **Balanced** and pin it too. Open **Compare → Frame pacing** to compare both runs against the same target.
3. **Try the HUD.** In **Overlay**, turn on **External overlay** and choose **Replay open run**. The floating HUD shows **REPLAY**. Choose **Stop replay** before monitoring a game.

To launch the floating sample directly from the extracted folder, run the following in PowerShell.

```powershell
.\rustcapx.exe --demo-hud
```

### Build the GPUI desktop from source

RustCapX uses [the same GPUI fork as RustBurner](https://github.com/soyjxck/gpui/tree/v0.3.0-hibiki.1). On Windows x64, install [Rust](https://rustup.rs/) 1.100 or later with the MSVC toolchain, Visual Studio C++ build tools and a Windows SDK with `fxc.exe`. Open PowerShell at the repository root and run the following command.

```powershell
cargo run --locked -j 1 --bin rustcapx
```

The first build fetches the [locked crates and Git dependencies](rust/SOURCE_BUNDLE.md#build-the-extracted-copy). You can also [build all three Windows programs](rust/PACKAGING.md#build-the-windows-programs). Keep portable profiles outside `target` so `cargo clean` cannot erase them.

## Record a game

**Before you start**, check [Windows trace permissions](rust/README.md#windows-trace-permissions). Live monitoring and recording normally require membership in **Performance Log Users** or an elevated session. Opening recordings and replaying the sample need neither.

1. Enable **Overlay → Game shortcut** once. To record with **F11**, also turn on **Settings → Session controls → Global hotkeys** each time you open RustCapX.
2. Leave RustCapX open or minimized. Focus a windowed or borderless game and press **Alt+O** to monitor it. Monitoring alone saves no file.
3. While monitoring, press **F11** to start a fresh recording. It ends after 20 seconds by default. Press **F11** again to finish early. If monitoring resumes, press **Alt+O** to stop it.

For manual selection, use **Overlay → Set up game HUD → Find windows**, pick the rendering window and choose **Start monitoring**. If a launcher hands off to another process, wait for the game and select it again. See [shortcut behavior and troubleshooting](rust/README.md#monitor-a-game).

**Monitor only** discards the preview on stop. **Start recording** begins a fresh capture. The HUD pauses during recording by default to reduce overhead. Enable **Settings → Recording preferences → Show overlay during recordings** beforehand to keep it visible.

You can also save a screenshot or video of a selected window or show sensor readings shared by RustBurner. The [MCP server](rust/README.md#local-mcp-server) requires separate permission for live access.

## Will it work with my game?

| Feature | What to expect |
| --- | --- |
| Native capture | Experimental Windows event tracing records Direct3D 9 and DXGI Present calls, including common Direct3D 11 and 12 paths. Windows must grant tracing access. RustCapX keeps multiple swap chains separate. |
| Vulkan and OpenGL | Native capture misses most of these paths. A separately installed [PresentMon 2 console](rust/README.md#live-capture-on-windows) may provide readings. |
| Floating HUD | A click-through desktop window works best over windowed or borderless games. Exclusive fullscreen and protected surfaces can hide it even when capture works. Try **Large view** on another display. |
| Frame generation and latency | Present calls alone cannot establish displayed FPS or input latency. **Frame delivery** shows which measurements your source actually provides. |
| Frame limiting | [Request a limit at launch](rust/README.md#limit-a-compatible-game) for supported Source, Godot or DXVK titles. **Ref. FPS** in the sidebar shows the target for analysis and pacing simulations. Changing it does not cap a running game. |

See [test results by version](RUST_MIGRATION.md#rtx-4090-validation-plan) and the [Windows tester checklist](rust/WINDOWS_VALIDATION.md#public-tester-checklist). Keep game protections enabled. Check the game's rules before using monitoring tools.

## Updates

GitHub prereleases such as **0.6.1 beta** require a [manual download](#get-started). The updater checks regular releases only.

Open **Settings → Updates**. **Manual** is the default. Use **Check for updates** to look on GitHub now or **Notify me** to check at startup and daily while idle.

With the complete portable package, choose **Download and verify** followed by **Install and restart**. For automatic downloads and installation when you quit, select **Install on exit**. RustCapX checks the detached project signature with its built-in public key and keeps a backup.

Cargo builds can check for updates but cannot install them. See [first install and recovery](rust/README.md#updates-and-recovery).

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

The workspace builds independently of CapFrameX. See the [Windows build instructions](rust/README.md#build-from-source), [offline verification](rust/README.md#offline-verification), [Windows validation](rust/WINDOWS_VALIDATION.md), [source bundles](rust/SOURCE_BUNDLE.md) and [release packaging](rust/PACKAGING.md).

## Help and feedback

- [Report a bug](CONTRIBUTING.md#report-a-bug) using synthetic data when possible. Raw recordings can reveal application names, paths and hardware details.
- [Contribute a change](CONTRIBUTING.md#prepare-a-change-for-review) or [report a security concern privately](SECURITY.md).
- Read the [changelog](CHANGELOG.md) and [migration guide](RUST_MIGRATION.md).

## Origins and licenses

RustCapX is an independent Rust rewrite based on the public [CapFrameX source](https://github.com/CXWorld/CapFrameX/tree/46f7632635c42618b958417e90d0a9fd4fa02134). The [MIT license](LICENSE) retains the original copyright. The [historical notices](rust/notices/capframex-NOTICE.txt) cover components of the original application. See the [distribution guide](rust/PACKAGING.md#where-rustcapx-ends) for what this build includes. RustCapX has no affiliation with the Rust Project, Rust Foundation, Facepunch or CapFrameX.

Public tests use original synthetic inputs. The [fonts](rust/fonts/README.md) and [dependency notices](rust/notices/) have their own terms. See [redistribution review](rust/REDISTRIBUTION.md) before sharing a build.

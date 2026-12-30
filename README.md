<p align="center">
  <img src="docs/media/header.svg" width="100%" alt="RustCap — Frame timing and analysis for Windows">
</p>

<div align="center">

**Record frame times, find stutters and compare runs without RTSS.**

<a href="#get-started"><img src="docs/media/start.svg" height="42" alt="Get started"></a>
&nbsp;
<a href="rust/PACKAGING.md#build-the-zip"><img src="docs/media/portable.svg" height="42" alt="Build a portable ZIP"></a>
&nbsp;
<a href="https://ko-fi.com/soyjack"><img src="docs/media/kofi.svg" height="42" alt="Support RustCap on Ko-fi"></a>

[![Preview 0.2.0](https://img.shields.io/badge/preview-0.2.0-ff8974?labelColor=282C34)](CHANGELOG.md)
[![Windows x64](https://img.shields.io/badge/Windows-x64-0078D6?labelColor=282C34)](#get-started)
[![Rust 2024](https://img.shields.io/badge/Rust-2024-b75e31?labelColor=282C34)](rust/Cargo.toml)
[![License MIT](https://img.shields.io/badge/license-MIT-298168?labelColor=282C34)](LICENSE)

[Compatibility](#will-it-work-with-my-game) · [User guide](rust/README.md) · [Coming from CapFrameX](RUST_MIGRATION.md) · [Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.md)

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/media/analysis-dark.png">
  <img src="docs/media/analysis-light.png" width="100%" alt="RustCap analyzing the synthetic Harbor flythrough. Frame time spikes stand out above the 8.33 ms budget.">
</picture>

RustCap is a Windows desktop app written in Rust. A game can average 125 FPS and still hitch. Drag across a spike in **Analysis** to isolate it, inspect how frames reached the display, then compare the same scene after changing a setting.

## Get started

**0.2.0 is an unsigned preview.** This is [soyjxck/rustcap](https://github.com/soyjxck/rustcap), the Windows frame timing app. The `rustcap` package on crates.io is an unrelated network library. Use this repository for source and verify any download against the project’s published checksums and publisher information.

You can build it locally with the stable Rust MSVC toolchain, Visual Studio C++ build tools and a Windows SDK. From the repository root, run this command in PowerShell.

```powershell
cargo run --locked -j 1 --bin rustcap
```

- **Explore the sample.** The app opens three synthetic runs of *Harbor flythrough*. Open **Analysis**, select a range and choose **+ Compare**. Switch between Light and Dark with the sun or moon in the header.
- **Watch a game.** Start a windowed or borderless game, choose **Overlay → Set up game HUD**, then **Find windows**. Select the rendering process and choose **Start monitoring**. Monitoring discards the preview when you stop.
- **Record a run.** Choose **Start recording** to begin a fresh trace. The HUD pauses while recording by default. Enable **Settings → Show overlay during recordings** if you want it to stay visible.
- **Keep it portable.** [Build the ZIP](rust/PACKAGING.md#build-the-zip), extract it into a writable folder and run `.\rustcap.exe --portable`. Settings and captures stay beside the app in `RustCap-Data`.

The sample needs an OpenGL-capable display. Live capture needs Windows event tracing permissions. RustCap installs no service or driver and requires no game injection.

## What you can measure

- **Capture** records Direct3D 9 and DXGI Present calls. Optional **Auto-monitor** starts an unsaved preview when your chosen game comes into focus. A separately installed PresentMon console can supply additional metrics.
- **Analysis** keeps swap chains and graphics runtimes separate. **Frame delivery** shows how much of the recording actually has display timing, frame classifications, drop flags and instrumented latency.
- **Overlay** gives you a customizable, click-through HUD. Use **Large view** on a second display or replay a saved recording. Try `.\rustcap.exe --portable --demo-hud` without a game.
- **Pacer** can [request a frame limit at launch](rust/README.md#limit-a-compatible-game), check recorded rates against the target and test the local timer. Developers can integrate the [host SDK](rust/host-sdk/README.md) or [explicit Vulkan layer](rust/vulkan-pacer/README.md).
- **Automation** includes `rustcap-cli` and a read-only `rustcap-mcp` server over standard input and output. Check recordings for private information before sharing them.

## Will it work with my game?

Capture, HUD visibility and frame limiting work independently. A launcher can have a different process ID from the game. If you see no readings, wait for the game to begin rendering and select its window again.

| What you want | What to expect |
| --- | --- |
| FPS and frame times in a Direct3D game | Native capture listens for Direct3D 9 and DXGI Present calls, including typical Direct3D 11 and 12 paths. Windows must allow event tracing. See the [live checks](RUST_MIGRATION.md#updated-standalone-preview-30-december-2026) for tested configurations. |
| OpenGL, most Vulkan games or DXGI multiplane overlays | Native capture misses these paths. If available, manually select a trusted PresentMon 2 console and check that it produces readings for that game. It is a separate download. |
| A visible HUD | A game can record successfully while the overlay is hidden. Try windowed or borderless mode, or use **Large view** on a second display. For saved runs, turn on **Settings → Show overlay during recordings** before recording. Protected and anti-cheat titles remain untested. |
| Frame generation or latency | Native FPS counts Present calls. Use a source with measured display intervals to assess displayed smoothness. PC latency also requires instrumentation. |
| A frame rate limit | Use **Pacer → Game frame limit at launch** with compatible Source, Godot or DXVK games. Otherwise use the in-game or per-game driver limiter. |

## Build and verify

```powershell
cargo build --workspace --locked -j 1
cargo test --workspace --locked --all-targets --all-features -j 1 -- --test-threads=1
```

See [all verification commands](rust/README.md#offline-verification), [Windows packaging](rust/PACKAGING.md), [redistribution review](rust/REDISTRIBUTION.md), [game and overlay checks](rust/WINDOWS_VALIDATION.md), [source bundles](rust/SOURCE_BUNDLE.md) and the [developer kit](rust/DEVELOPER_KIT.md). The desktop, CLI and SDK build from this workspace alone. The optional legacy reader check takes a separate CapFrameX checkout.

## Help and feedback

See [Contributing](CONTRIBUTING.md) for checks and bug reports. Follow the [security policy](SECURITY.md) to report a security issue privately.

## Origins and licenses

RustCap is an independent Rust rewrite based on the public [CapFrameX 1.9.3.3 source](https://github.com/CXWorld/CapFrameX/tree/46f7632635c42618b958417e90d0a9fd4fa02134). The original MIT copyright and permission notice are preserved in [LICENSE](LICENSE). The original installer, drivers and private overlay binaries are outside this repository. RustCap is independent of the Rust Project, Rust Foundation, Facepunch and CapFrameX.

The required tests use [original synthetic recordings and layouts](fixtures/synthetic/). You can [reproduce the recordings and check the source archive](rust/SOURCE_BUNDLE.md). The public source excludes upstream recordings and overlay artwork. The [fonts](rust/fonts/README.md) and [dependency notices](rust/notices/) have their own terms. Review the [distribution checklist](rust/PACKAGING.md#before-you-share-it) before publishing a build or its source archive.

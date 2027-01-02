# RustCapX developer kit for Windows x64

The kit is separate from the desktop download. It contains two ways for a renderer to request a frame limit. Use one limiter at a time. The desktop FPS reference, saved captures, and OBS output do not change another program's presentation timing.

## Pick an integration

The developer kit includes `host-sdk/README.md` and `vulkan-pacer/README.md` beside this guide. If you have the portable desktop ZIP, open those files under `rust/` in the matching source archive instead.

| You control | Integration | What the renderer does |
| --- | --- | --- |
| A Rust render loop | `rustcapx::pacer::Pacer` | Call `wait()` once per submitted frame immediately before Present. |
| A C or C++ render loop | Host interface | Link the import library and ship the sibling DLL with the host. Only call the SDK in the application you develop. |
| A fullscreen renderer | Host interface or `rustcapx::overlay::host::HostHud` | Composite a supplied premultiplied RGBA texture into your own render target before presenting. The host owns scaling, compositing and color management. |
| A Vulkan application using the standard loader | Explicit pacing layer | Have the application request the layer and choose a rate. The layer uses the same pacing engine. |

The DLLs in this kit have no reason to be in a third-party game's folder. Do not replace system libraries. No driver, service, registry entry or global environment change is required. A protected application can prohibit overlays or layers. Follow the application's rules.

## Upgrading an integration

If upgrading from RustCap, version 0.5.0 changed the names of the libraries and their exported functions. Renaming an old DLL leaves its exported names unchanged. Rebuild your application with the matching kit.

- **Rust** — Update the dependency and imports to `rustcapx`.
- **C and C++** — Include `rustcapx_host.h`, update calls to `rustcapx_host_…` and constants to `RUSTCAPX_HOST_…`, then link `rustcapx_host.dll.lib`. Ship the matching `rustcapx_host.dll`.
- **Vulkan** — Use the new manifest and DLL together. Update the requested layer to `VK_LAYER_RUSTCAPX_frame_pacer` and pass `RUSTCAPX_VULKAN_FPS` and any optional `RUSTCAPX_VULKAN_POLICY` to your own process.

## Choose a deadline

The limiter sleeps on the thread that calls it. Keep a pacer per independent stream and call it from the presentation path. Reset it after a known pause, device reset or scene load. Keep other work, event processing and device locks off that wait path. A slow frame, OS wake-up delay, queued GPU work or a blocking Present can reduce throughput. A target period is a scheduling goal. It does not measure scanout or control display refresh.

The default `Policy::Cadence` keeps an absolute schedule. A late release can leave less than a period until the next one. With `Policy::Balanced`, small timer delays keep the grid. Work that finishes past the deadline or a wake-up at least a quarter period late starts a new grid. For a hard minimum between pacer releases use `Policy::Strict`. This can reduce throughput after a late wake-up. The first call and the first call after a reset set the clock and return immediately. Exclude those calls when measuring achieved throughput.

To measure an uncapped interval in the C or C++ host, call `rustcapx_host_pacer_set_enabled(pacer, 0)` and continue calling `rustcapx_host_pacer_wait` once per frame. Set it to `1` to resume pacing at the saved rate. Each mode change clears the interval clock. Ignore the first all-zero sample after a change. Link and deploy the matching header, import library and DLL together.

In a Rust project using the source distribution, the library dependency can be declared with `rustcapx = { path = "path/to/rust", default-features = false }` for the limiter alone. Turn on the `hud` feature to draw the HUD without linking the GPUI desktop.

```rust
fn submit_frames(mut present: impl FnMut(), frames: usize) -> anyhow::Result<()> {
    let mut pacer = rustcapx::pacer::Pacer::new(60_000.0 / 1_001.0)?;
    for _ in 0..frames {
        // Schedule frame work and composite the latest HUD texture here.
        let sample = pacer.wait();
        present();
        // Collect sample.interval_ms, sample.wait_ms and sample.late_ms off the hot path.
        let _ = sample;
    }
    Ok(())
}
```

Use the same frame loop and scene when comparing two limits. A renderer can prepare a HUD at a lower frequency than the frame rate and keep presenting the last texture. Do not submit a new GPU resource per frame. Honor the ownership and thread rules in the header.

## Check a local build

Use the matching portable application for the following commands. The first creates two clearly labeled simulated runs. The second waits in the CLI itself, with no renderer, monitor, game or driver query.

```powershell
.\rustcapx-cli.exe pace --fps 120 --work-ms 4,6,10,5 --frames 96 --output simulation.rustcapx.json
.\rustcapx-cli.exe pace --fps 60000/1001 --probe 60 --json
```

Open the simulation in **Compare** and choose **Present**. The timer probe measures CPU release times on this machine. It cannot establish GPU performance or actual visible cadence. Check real frame generation and display pacing separately with valid display timestamps.

## Build from source

Use Rust 1.100 or newer for Windows x64 MSVC, the Windows SDK and Python 3.11 or newer. The developer kit archive depends on the [Windows desktop notice inventory](REDISTRIBUTION.md). To build the libraries locally and run the CPU-only C and C++ checks, open an x64 Visual Studio developer shell at the source root.

```powershell
cargo fetch --locked --target x86_64-pc-windows-msvc
cargo build --locked -j 1 -p rustcapx-host -p rustcapx-vulkan-pacer
python -B -X utf8 rust/tools/developer_kit.py --check-debug-host
```

### Packaging a reviewed revision

These archive steps require a matching desktop inventory and cached dependencies. Set `$portableZip` to the path from the first command and `$kitZip` to the path from the second.

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File rust\package.ps1 -Offline
python -B -X utf8 rust/tools/developer_kit.py --build $portableZip
python -B -X utf8 rust/tools/developer_kit.py --verify $kitZip
```

Every build uses a new directory in `target`. The verifier checks the ZIP and sidecar, hashes, expected source files, target architecture, linked file version and type, named exports and static imports without loading either DLL. These checks detect inconsistencies. A user with write access to both a ZIP and its checksum can change both. This local preview has no publisher signature or hardware qualification.

In an x64 Visual Studio developer shell, add `--check-host` to the build command to compile and run the ABI checks as both C and C++. This also runs a 13-frame CPU example. Only the host DLL built in that invocation is used. The check never registers a layer or starts Vulkan. The kit’s `BUILD.json` records a successful run as `host_abi_checked: true`. This is build information, with the same trust limits as the other unsigned metadata.

The kit includes the app’s license inventory, Rust standard library notices, the SDK build’s dependency list and additional notices for the libraries. `THIRD-PARTY-LICENSES.txt` retains the historical CapFrameX notices and PresentMon credits. Keep the loader header credits in `vulkan-pacer/README.md` and the Apache terms in `notices/vulkan-headers-LICENSE.txt` with the Vulkan layer. Redistribution review remains open.

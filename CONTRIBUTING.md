# Contributing to RustCapX

## Report a bug

For suspected vulnerabilities, tampering or unintended data disclosure, follow the [private reporting instructions](SECURITY.md#report-privately). Treat issues and pull requests as public.

[Search existing issues](https://github.com/soyjxck/rustcapx/issues) for the same behavior. Add new steps to a matching report or [open a bug report](https://github.com/soyjxck/rustcapx/issues/new?template=bug_report.yml).

Include the RustCapX version (for example, 0.6.0 beta), Windows version, steps, expected result and actual result. For a local build, include the commit. A source build and a live game are both optional.

- **Analysis or replay.** Try the [built-in sample](rust/README.md#try-it-without-a-game) or a [synthetic CSV](fixtures/synthetic/recordings/). Give the run, selected time range, timing view (Present, Display or Application) and the value you expected.
- **Capture or overlay.** Say whether readings advanced, whether the HUD appeared during monitoring and recording, and whether the saved run reopened. Include the capture source, game version, graphics API, window mode, GPU and driver if known. Mention frame generation, limiters and other overlays.
- **Updates.** Include the installed version, target release tag if available, [update mode](rust/README.md#updates-and-recovery) and the step that failed. Say whether you extracted the complete portable package or ran a Cargo build. Keep temporary download URLs private.

Share a short redacted message or an example with invented values. Keep recordings, traces, crash dumps and full logs private. Crop out account names, paths, device IDs and unrelated windows. Leave protections enabled and skip live reproduction if a game's rules are unclear.

## Suggest a feature

[Open a feature request](https://github.com/soyjxck/rustcapx/issues/new?template=feature_request.yml) with the task you want to complete, where the current workflow falls short and an example of the result. For a large change, discuss the approach there before starting implementation.

## Build and check a change

Use the Windows x64 MSVC Rust toolchain, Visual Studio C++ build tools and a Windows SDK. The [GPUI desktop build](rust/README.md#build-from-source) uses Direct3D 11 and the SDK’s shader compiler. Keep the [GPUI fork and scheduler revisions](rust/SOURCE_BUNDLE.md#build-the-extracted-copy) pinned in Cargo.lock.

Open PowerShell at the repository root. Fetch the dependencies once, then try the CLI on synthetic data without starting a game or recording a trace.

```powershell
cargo fetch --locked --target x86_64-pc-windows-msvc
cargo run --locked --no-default-features -j 1 --bin rustcapx-cli -- analyze fixtures/synthetic/recordings/SyntheticPresentMon.csv
```

For the desktop sample, run `cargo run --locked -j 1 --bin rustcapx`. Check a code change with the following commands.

```powershell
cargo build --workspace --locked -j 1
cargo fmt --all --check
cargo clippy --workspace --locked --all-targets --all-features -j 1 -- -D warnings
cargo test --workspace --locked --all-targets --all-features -j 1 -- --test-threads=1
```

The [offline checks](rust/README.md#offline-verification) cover the CLI, Python tools, builds without the desktop and UI previews. For a documentation change, check links, examples and formatting.

## Prepare a change for review

Fork [RustCapX](https://github.com/soyjxck/rustcapx) if you need a place to push changes. Create a focused branch from the latest `main` and open a pull request targeting `soyjxck/rustcapx` on `main`. Explain the user-visible effect, list the checks you ran and flag any untested hardware or game behavior. For a timing fix, include a small synthetic regression case with the expected values and the clock used. For UI changes, [render the synthetic sample in both themes](rust/README.md#offline-verification) to check readability. Check keyboard focus and controls at a narrow window width.

Before pushing, review the diff and commit metadata for personal information. Use synthetic fixtures and leave generated packages, local captures and signing material out of Git.

Keep normal tests independent of games and hardware. Mark device-dependent Rust tests with `#[ignore]` and document how to run them. See the [Windows validation guide](rust/WINDOWS_VALIDATION.md) for recording comparisons.

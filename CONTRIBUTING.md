# Contributing to RustCap

## Build and check a change

Use a current stable x64 Rust MSVC toolchain, Visual Studio C++ build tools and a Windows SDK. Run these commands from the repository root in PowerShell.

```powershell
cargo build --workspace --locked -j 1
cargo fmt --all --check
cargo clippy --workspace --locked --all-targets --all-features -j 1 -- -D warnings
cargo test --workspace --locked --all-targets --all-features -j 1 -- --test-threads=1
```

Run `cargo run --locked -j 1 --bin rustcap` to try the built-in sample. The [offline checks](rust/README.md#offline-verification) cover the CLI, Python tools, builds without the desktop and UI previews.

## Report a compatibility issue

Try the sample or a saved recording first. For a game-specific issue, include whatever you already know.

- RustCap version or commit, Windows version, GPU model and driver version
- Game version, graphics API, window mode, frame generation and any active frame limit
- Capture source, overlay settings, steps to reproduce, expected result and actual result
- Whether frame counts advanced, whether the HUD was visible and whether the saved run reopened

A short description or synthetic example is usually enough. Remove private paths, account names, window titles and device IDs from logs or screenshots. Full recordings and archives can identify your machine. Review any attachment before sharing it.

Respect the game’s rules. Skip live reproduction if protection or anti-cheat restrictions are unclear. Leave protections enabled and avoid injecting code into the game.

## Prepare a change for review

Keep the change focused. Explain the user-visible effect, list the checks you ran and flag any untested hardware or game behavior. For a timing fix, include a small regression case with the expected values and the clock used. For UI changes, sample screenshots in both themes help reviewers check readability.

Keep normal tests independent of games and hardware. Mark device-dependent Rust tests with `#[ignore]` and document how to run them. See the [Windows validation guide](rust/WINDOWS_VALIDATION.md) for recording comparisons.

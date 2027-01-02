# RustCapX source bundle

`rust/tools/source_bundle.py` packs the RustCapX workspace into a ZIP that builds and tests on its own. The C#
solution of CapFrameX, the prebuilt overlay DLLs, the drivers and the Git history stay out. If the extracted
copy builds, RustCapX needs none of them.

## Make a bundle

The script needs Python 3.11 or newer and nothing else. From the root of the repository:

```powershell
python -B rust/tools/source_bundle.py
```

Every run creates its own folder, `target\source-check-<random>\`, with:

- `rustcapx-<version>-source.zip`
- `rustcapx-<version>-source\`, the ZIP extracted and compared with the checkout byte by byte
- `rustcapx-<version>-source.zip.sha256`, which is written last. A folder without it belongs to a run that did
  not finish.

There is no option for another place. The script never overwrites or deletes a file, so remove old run
folders yourself. It starts no other program and uses no network. If a check fails, it prints the reason and
ends with exit code 1. The checks of the checkout come before the first file is written.

## Build the extracted copy

Use Rust 1.100 or newer for Windows x64 MSVC, Visual Studio C++ tools and a Windows SDK with `fxc.exe`. Change to
the folder in the last line of the output. The archive includes Cargo manifests and
the lockfile. Fetch dependencies once on a connected system if the Cargo cache is cold.
The remaining commands work offline and build beside the extracted copy.

```powershell
cargo fetch --locked --target x86_64-pc-windows-msvc
cargo build --workspace --bins --locked --offline -j 1 --target-dir ..\build
cargo test --workspace --all-targets --all-features --locked --offline -j 1 --target-dir ..\build -- --test-threads=1
python -B rust/tools/verify_metrics.py --cli ..\build\debug\rustcapx-cli.exe
python -B rust/tools/check_pacing.py --cli ..\build\debug\rustcapx-cli.exe
python -B rust/tools/source_bundle.py --verify .
```

The last command checks that the build and tests left the extracted files unchanged.
The desktop uses the same GPUI tag as RustBurner. The verifier checks the two direct
manifest declarations and the exact names, versions and full Git source IDs in Cargo.lock.

| Git source | Required revision |
|---|---|
| [soyjxck/gpui](https://github.com/soyjxck/gpui), tag `v0.3.0-hibiki.1` | `dde808e1b48e916968a8e87d6299a87b57ff9852` |
| [Veykril/async-task](https://github.com/Veykril/async-task), required by the GPUI scheduler | `e91a66cfe9fbdbebe189d86a30d7957cececdc71` |

Cargo also locks a registry copy of `async-task 4.8.0`. Preserve both distinct sources.
The two Git repositories remain external to the ZIP. The adapted RustBurner editor
and UI helpers carry the [original MIT text](notices/RustBurner-MIT.txt) in the ZIP.
Check the [Windows notice inventory and redistribution limits](REDISTRIBUTION.md) before shipping binaries.

## Check a bundle later

```powershell
python -B rust/tools/source_bundle.py --verify <ZIP or extracted folder>
```

This only reads and extracts nothing. A ZIP needs its `.sha256` file beside it. In an extracted folder, a
`target` folder beside a `Cargo.toml` is skipped.

Check legacy portable ZIPs with the verifier from their original trusted source revision.
The [GPUI packaging checks](PACKAGING.md) require the Windows x64 MSVC build to match the reviewed inventory.

## What is in it

| Part | Files |
|---|---|
| Root | `Cargo.toml`, `Cargo.lock`, `LICENSE`, `README.md`, `RUST_MIGRATION.md`, `CHANGELOG.md`, `CONTRIBUTING.md`, `SECURITY.md`, `.gitignore`, `.gitattributes` and optional `rust-toolchain.toml` |
| `.github/` | Windows CI workflow, issue and pull request templates, and sponsor links |
| `rust/` | Rust, C and C++ source, Cargo files, Markdown, Python and PowerShell scripts, the application manifest, the license notices and the manifest of the Vulkan layer |
| `docs/index.html`, `docs/.nojekyll`, `docs/site/` | The static GitHub Pages site and its individually listed styles, script, icon, web fonts and license. |
| `docs/media/` | The README banner, four action buttons and two sample Analysis views. No other files from this directory are collected. |
| Fixtures | Nine synthetic recordings, four overlay layouts and four starter designs under `fixtures/synthetic/`. The strip layout embeds an original two-pixel PNG for the decoder test. |
| `SOURCE-FILES.sha256` | The SHA-256 of every other file, readable for `sha256sum -c` |

The script skips Cargo output and Python bytecode. It never collects the original recordings,
overlay templates or starter designs from private compatibility runs. Run
`python -B rust/tools/generate_recordings.py --check` to reproduce the CSV bytes in memory.
Every generated recording carries the `Synthetic` runtime marker.

## Check the public Git history

A source ZIP omits history. Making an existing private repository public can expose deleted files
through its earlier commits, branches and tags. Use a fresh repository for the first public snapshot.
Copy only the verified archive entries, leaving out the generated `SOURCE-FILES.sha256` manifest.
Keep private compatibility inputs and the repository containing them private.

From a complete checkout of the proposed public repository, run
`python -B rust/tools/check_public_history.py`. The audit checks all local refs, rejects inherited
fixtures, compares the committed files with the source bundle, and looks for private paths and common
credential patterns. Commit authors, committers and taggers must use approved no-reply addresses.
Shallow clones are rejected. Review the author identity and the actual contents
yourself. The check cannot see unfetched refs, server-side data or every possible secret.
If a fixture changes, review both versions before revising the historical fixture policy.
Keep replaced, reviewed screenshot and font hashes by path in `check_public_history.py`. Only
the current hashes in `source_bundle.py` apply to HEAD and the source ZIP.

## What the script refuses

- a missing file. `REQUIRED` in the script names those that have to be there, such as the fixtures, the
  sources of the three programs, the C header of the host SDK and the manifest of the Vulkan layer.
- any other file in `rust/` or a fixture folder, such as a recording, a program or a log. It lists the names
  and does not read the files.
- a symbolic link or a junction in any of these paths, also as `target`
- any binary file except the two Host Grotesk faces in TTF and WOFF2 formats and the two reviewed Analysis PNGs. Each is checked by exact name and SHA-256. Both the site and the source archive include the fonts’ SIL Open Font License.
- a text with the path of the checkout or of your user folder
- an external dependency outside crates.io and the exact Git pins above, a missing or
  malformed registry checksum, a dependency override or a mismatch between the local
  packages and `Cargo.lock`
- a `.cargo` folder in the root. cargo applies it to the extracted copy too, and it can hold access tokens.
- files that change while the script reads them

If the workspace needs a new fixture or another type of file, update `FIXTURES` or `RUST_FILE` in the script.
Both creation and verification check the fixture bytes against `FIXTURE_SHA256`. This prevents a personal
recording saved over a known filename from entering the source archive. Before updating the digest, review
the exact changed files, their provenance, attribution and any identifying information. The digest is
SHA-256 over the sorted `sha256sum` lines for the listed fixture paths, as computed by `fixture_digest`.

## Same files, same ZIP

The entries are sorted and dated 1980-01-01, and hold no name of a user or PC. They are not compressed, because
other versions of zlib write other bytes. Git may check out text with
other line endings on another PC. Those are other files and give another ZIP.

`--verify` packs the files of a ZIP again and compares the result with it. That reveals a comment, data before
or after the archive, a second file of the same name, a link or a changed date. The names then have to pass the
rules above, so none can lead out of the folder.

## Limits

- The hashes show that nothing changed. They do not show who made the bundle: whoever can replace the ZIP can
  replace the `.sha256` file too.
- The script checks names and types, not what a text says. A private note in a `.md` or `.rs` file gets in.
  Read the names in `SOURCE-FILES.sha256` and [Before you share it](PACKAGING.md#before-you-share-it) before you
  give a bundle to somebody.
- The crates are not in the ZIP. Without them in the cargo cache, the first build needs the network.
- `verify_legacy.py` is an optional cross-check. It requires a [separate checkout](README.md#optional-check-against-capframex) of the original C# source.
- cargo also applies the settings in your user folder and in the folders above the copy, and takes the crates
  from the cache of this PC. Only a build on another PC shows that nothing from this one is needed.

`python -B rust/tools/test_source_bundle.py` tests the script itself with a small made-up workspace.

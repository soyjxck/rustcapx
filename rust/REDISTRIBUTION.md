# Reviewing a RustCapX distribution

**Redistribution remains open.** Keep the review with the SHA-256 of each archive. Recheck
the hash after rebuilding, signing or changing notices. Record which build you reviewed,
who checked it, the license choices and evidence, and which issues still need a decision.

## Review the Windows ZIP offline

Use the matching checkout and Python 3.11 or newer. Keep the original ZIP name and its
`.zip.sha256` beside it. First follow the [verification instructions](PACKAGING.md) for the
unsigned preview or obtain the [signed verification](PACKAGING.md#check-a-signed-package)
against an independently trusted publisher. The latter can require a network connection.
Then run the same offline review for either ZIP from the repository root.

```powershell
python -B -X utf8 rust/tools/review_licenses.py $zip
```

The ZIP check only reads files and needs neither Cargo nor a crate cache. It prints the ZIP
hash, declared and selected terms, counts by build role and the attribution checks.
Exit code 0 means the mechanical checks passed. Exit code 1 means
an input or check failed. Investigate the named entry before proceeding. Neither outcome
authenticates the publisher or grants permission to ship.

| Check | Limit |
| --- | --- |
| ZIP members, sidecar and every internal checksum, plus byte comparisons of `LICENSE` and `Cargo.lock` with this checkout | Anyone replacing the ZIP could also replace the checksums. Use the separate verifier for executables and the source fingerprint. |
| All 163 rows in [the reviewed Windows inventory](notices/windows.json), including 137 program dependencies and 26 build-only dependencies. Each name, version, role, declared license, repository and locked archive checksum must match. | The inventory covers this x64 desktop configuration. Other targets and features need their own review. Compilation alone cannot establish what the linker retained. |
| Every one of the 440 labels must have its reviewed SHA-256 after CRLF normalization and trimming outer whitespace. Identical texts may share a block. Dropping both a TSV entry and its notice still fails. | Source ranges identify reviewed excerpts. A scan for conventional filenames cannot find every embedded work. Reinspect source and generated code on changes. |
| Pinned upstream supplements, the [Host Grotesk notice](fonts/OFL-HostGrotesk.txt), four egui font notices, EGL and WGL headers and the eframe change notice | The Rust standard library HTML gets marker checks only. Compare it with the exact compiler used. |
| Six expected TrueType files inside `rustcapx.exe`. The two Host Grotesk instances must match this checkout. Four egui fonts must match pinned SHA-256 hashes. | This checks for the expected bytes. It cannot rule out additional fonts or artwork, or tell which assets appear on screen. |
| Recognizable text for every declared alternative and one recorded selection per required group. Unexpected terms, changed fonts and additional reported static libraries stop the check. | The checks cover the known expressions in this build. They cannot interpret arbitrary SPDX or determine compliance. |

## Recheck the source of each notice

Use a local directory containing the locked `.crate` archives. This optional, offline check
reads the archives in memory and uses no compiler or unpacked source tree.

```powershell
$cache = Join-Path $HOME '.cargo/registry/cache/index.crates.io-1949cf8c6b5b557f'
python -B -X utf8 rust/tools/review_licenses.py --cache $cache
python -B -X utf8 rust/tools/review_licenses.py --cache $cache --llvm-mingw
```

The checker compares archive hashes with the Windows inventory and `Cargo.lock`, reads
the published metadata, license files and reviewed line ranges, and checks the four font
files. In `DEPENDENCIES.tsv`, `#Lx-Ly` means lines x through y inclusive, starting at one.
The [supplement manifest](notices/manifest.json) records the exact URL and SHA-256 of each
local text. `repo/` entries come from the parent workspace at the revision recorded in
`.cargo_vcs_info.json`. For `component/` entries, `evidence` identifies the parent crate's
reference to a separate work. The URL pins the notice revision, including a line range
for an excerpt. Only some references specify the exact original revision.

On upgrades, compare the compiled rows with the previous inventory, inspect new files,
source headers, embedded data, enabled features and build scripts, then review each
selection and digest. Recheck supplemental texts against their pinned upstream URLs.
The cache check reads the local copies and cannot authenticate their remote origin.
Run both checks for the updated build. Keep the review with the matching source revision.

## License selections and attributions

The `selected` field in [windows.json](notices/windows.json) records the choice for each
crate. The build uses Apache-2.0 wherever offered except for `clap` and `clap_builder`
(MIT, matching their source headers) and `moxcms` and `pxfm` (BSD-3-Clause, with the dated
source notices). The Unlicense/MIT alternatives use MIT. Single terms are unchanged.
The ZIP keeps all the offered texts. For combined terms keep the following together.

| Crate | Selected terms and additional evidence |
| --- | --- |
| `dpi` | Apache-2.0 and MIT, including `LICENSE-LIBM-MIT` and the `src/libm.rs` credits |
| `encoding_rs` | Apache-2.0 and BSD-3-Clause, including the WHATWG notice |
| `unicode-ident` | Apache-2.0 and Unicode-3.0 |
| `epaint_default_fonts` | Apache-2.0, OFL-1.1 and Ubuntu-font-1.0, plus the individual font notices below |

The 24 MIT blocks without a copyright line have separate `mit_evidence` entries. Twenty-one
include the published `Cargo.toml` authors field. This identifies package authors only.
`pin-project-lite` and `serde_json` publish no authors field, so the package preserves
their original manifest sections and selects Apache-2.0. The remaining block is the
`tectonic_cfg_support` MIT text in `cfg_aliases/NOTICES.md`. The [cited macro source](https://github.com/tectonic-typesetting/tectonic/blob/f2439b936470ad27bdf92882064bc4702ee01899/cfg_support/src/lib.rs#L1-L2)
supplies the Tectonic Project credit. None of these additions changes the original grants.

The component selections in [manifest.json](notices/manifest.json) apply alongside the
crate selections. In particular, keep the following evidence with the ZIP.

- `serde_json 1.0.157` enables the `lexical` parser through `float_roundtrip`. Its
  `src/lexical/mod.rs` header credits Alexander Huszagh and offers the same alternatives.
  The selection is Apache-2.0. The documentation macro in `image 0.25.10` credits
  Guillaume Gomez. Its source excerpt travels with the [doc-comment MIT text](notices/doc-comment-LICENSE.txt)
  even though the macro is for documentation. Recheck the JPEG module's separate
  notice if enabling that codec. This Windows build uses the PNG feature.
- The subpixel binning code in `epaint 0.33.3` credits
  [cosmic-text](https://github.com/pop-os/cosmic-text/blob/974ddaed96b334f560b606ebe5d2ca2d2f9f23ef/src/glyph_cache.rs).
  The ZIP includes the reference at `src/text/font.rs` lines 60–61 and
  [System76’s MIT notice](notices/cosmic-text-LICENSE-MIT.txt). The inventory also
  preserves `emath`’s reference to the signed-zero trick in `ordered-float`,
  `tempfile`’s standard library credit and both `typenum` references to `num::pow::pow`.
  These last two crates do not identify exact revisions for those references.
- The [Rust implementation of zmij 1.0.23](https://github.com/dtolnay/zmij/blob/7b7cc48b58028e8af7be87e94c0c1c8936f1a57c/README.md#L11-L14)
  identifies the original C++ implementation by revision. Its
  [published MIT grant](https://github.com/dtolnay/zmij/blob/7b7cc48b58028e8af7be87e94c0c1c8936f1a57c/LICENSE-MIT)
  matches the locked crate byte for byte and has no named copyright holder. Preserve
  that text verbatim and the package author metadata in their separate entries.
  [Victor Zverovich's MIT notice](notices/zmij-cpp-LICENSE.txt) applies to the
  [C++ source](https://github.com/vitaut/zmij/blob/b32688a1849d1b8f092c1740c61a6b05ea4679ae/LICENSE).
- `winit` and `cursor-icon` carry the W3C license, short notices and original document
  references from their keyboard and cursor headers. Other retained credits include
  the `tracing-core` spin license, the joint `memoffset` raw-field MIT header and
  `clap_builder`'s textwrap and vec-map sources. Keep the distinction between a
  pinned notice revision and the version from which a contributor took code.

### Source references without a version

The following comparisons support the Apache-2.0 choices recorded above. The
crate comments do not identify a unique originating commit. The comparison
revisions below show matching code patterns and the terms available at the time.

| Locked source and retained credit | Earlier comparison |
| --- | --- |
| [typenum 1.20.1](https://github.com/paholg/typenum/blob/0db9a0f731981f29266b63586c29fa07e4477b1a/src/type_operators.rs#L105-L146) names `num::pow::pow` twice. Both credits already appear in the [2016 implementation](https://github.com/paholg/typenum/blob/33175142ad8da2b84ba120a49a241ced8438bb81/src/type_operators.rs#L77-L114). | [num's repeated squaring](https://github.com/rust-num/num/blob/8489f0c388baf529c559b93ffe86b841160f68c2/traits/src/pow.rs#L15-L34) has the same sequence of operations. The [crate manifest](https://github.com/rust-num/num/blob/8489f0c388baf529c559b93ffe86b841160f68c2/traits/Cargo.toml) offers MIT or Apache-2.0. |
| [tempfile 3.27.0](https://github.com/Stebalien/tempfile/blob/5c8fa12eb584931b4f1bccfde87eb72fbfa7dc61/src/spooled.rs#L216-L224) credits the Rust standard library for a [2023 vectored-write check](https://github.com/Stebalien/tempfile/blob/141c773eb71e110a54168f88880a0d80183e3163/src/spooled.rs#L175). | [Rust 1.68.2 cursor code](https://github.com/rust-lang/rust/blob/9eb3afe9ebe9c7d2b84b71002d44f4a0edac95e0/library/std/src/io/cursor.rs#L502) also sums lengths with saturating arithmetic. The [Rust copyright file](https://github.com/rust-lang/rust/blob/9eb3afe9ebe9c7d2b84b71002d44f4a0edac95e0/COPYRIGHT) states the dual license. |

The Apache terms through the end of the conditions match those shipped with
each crate after whitespace normalization. Neither comparison repository had
a top-level NOTICE file at the cited revision.

## Capture and loader references

The Windows ZIP includes the [PresentMon reference credits](notices/presentmon-LICENSE.txt)
in `THIRD-PARTY-LICENSES.txt`. The optional console runs as a separate,
user-selected process. RustCapX includes neither that executable nor its drivers.
The credits retain Intel and NVIDIA file headers and the
[PresentMon MIT grant](https://github.com/GameTechDev/PresentMon/blob/aa8aef7d0b206c59b1ca9c5af7d276bf76da7c54/LICENSE.txt).
They cover the following interoperability references.

- [DXGI event layouts](src/native_capture/events.rs) refer to the
  [1.7.0 packed payloads](https://github.com/GameTechDev/PresentMon/blob/47669ad0efaddc9787772d5e4900734417b2c07c/PresentData/ETW/Microsoft_Windows_DXGI.h)
  and [reviewed event descriptors](https://github.com/GameTechDev/PresentMon/blob/aa8aef7d0b206c59b1ca9c5af7d276bf76da7c54/PresentData/ETW/Microsoft_Windows_DXGI.h).
- [Call matching](src/native_capture/calls.rs) references
  [thread matching](https://github.com/GameTechDev/PresentMon/blob/aa8aef7d0b206c59b1ca9c5af7d276bf76da7c54/PresentData/PresentMonTraceConsumer.cpp)
  and [return filtering](https://github.com/GameTechDev/PresentMon/blob/aa8aef7d0b206c59b1ca9c5af7d276bf76da7c54/PresentMon/OutputThread.cpp).
- [CSV columns](src/csv_import/row.rs) reference the
  [1.9.2 column guide](https://github.com/GameTechDev/PresentMon/blob/9e3ffa42bae83007f4bad5d1f1ce5b34fdf3bd54/README.md#csv-columns)
  and [CSV writer](https://github.com/GameTechDev/PresentMon/blob/aa8aef7d0b206c59b1ca9c5af7d276bf76da7c54/PresentMon/CsvOutput.cpp).
  [Timing reconstruction](src/csv_import/presents.rs) also references the
  [2.2.0 calculations](https://github.com/GameTechDev/PresentMon/blob/535b0032a685b9dd74bc7ef518779c21966f8b52/PresentMon/OutputThread.cpp).

The [optional Vulkan layer](vulkan-pacer/README.md#loader-interface-credits)
adapts portions of the loader header in [interface.rs](vulkan-pacer/src/interface.rs).
The source archive and separate developer kit include the layer credits and
[Apache-2.0 text](notices/vulkan-headers-LICENSE.txt). The text matches the
[Vulkan-Headers license](https://github.com/KhronosGroup/Vulkan-Headers/blob/b5c8f996196ba4aa6d8f97e52b5d3b6e70f7e4e2/LICENSES/Apache-2.0.txt)
at the reviewed revision. That tree contains no separate NOTICE file. The
portable desktop ZIP omits the layer.

## Embedded fonts and graphics

The desktop [adds two Host Grotesk faces](src/desktop/theme/typefaces.rs) to egui's defaults.
Keep the [static instance details](fonts/README.md) with the source and review the naming
and modification conditions. The other four fonts come from `epaint_default_fonts 0.33.3`.
In `THIRD-PARTY-LICENSES.txt`, find the following entries under that crate's name.

| Font in the executable | Notice in the ZIP |
| --- | --- |
| `Hack-Regular.ttf` | `fonts/Hack-Regular.txt` includes the Source Foundry MIT notice, DejaVu statement and Bitstream Vera terms. |
| `emoji-icon-font.ttf` | `fonts/emoji-icon-font-mit-license.txt` includes John Slegers' MIT notice. |
| `NotoEmoji-Regular.ttf`, version 1.05 uh | `fonts/OFL.txt` includes the 2013 Google Inc. credit and Noto trademark line above the [SIL Open Font License 1.1](https://openfontlicense.org/open-font-license-official-text/). |
| `Ubuntu-Light.ttf`, version 0.83 | `fonts/UFL.txt` includes the 2011 Canonical Ltd. credit and trademark line above the [Ubuntu Font Licence 1.0](https://canonical.com/legal/font-licence). |

The crate supplies generic OFL and UFL texts. The packager adds the copyright and trademark
lines from the corresponding TrueType `name` records (IDs 0 and 7). On upgrades, compare the
cached crate archive to its `Cargo.lock` checksum, inspect the fonts and adjacent notices,
then update [the packager](package.ps1) and [the verifier](tools/verify_package.py) together.
Recheck any repackaged copy for user-visible credits. Older ZIPs without these headers fail
the current checks.

The Windows build generates bindings through `glutin_egl_sys` and `glutin_wgl_sys`.
Alongside the gl-rs Apache license, the packager includes the permission notice from
`khronos_api 3.1.0, api_egl/api/egl.xml` and the Apache header from
`khronos_api 3.1.0, api/xml/wgl.xml`. Check the selected registries again if the target,
extensions or graphics backend change.

The portable packaging step omits `eframe 0.33.3`'s fallback `data/icon.png` and disables
its fallback path. RustCapX [sets its own window icon](src/desktop/startup.rs). Keep the
eframe workspace licenses and the change notice in both `THIRD-PARTY-LICENSES.txt`
and `BUILD-INFO.txt`. The executable verifier checks for the original fallback PNG.

## Choose the Windows runtime

Check the exact `Target` line of `BUILD-INFO.txt` before reviewing the package. A verifier
uses the [MSVC inventory](notices/windows.json) for the default build. For the optional
`x86_64-pc-windows-gnullvm` build it [replaces one Windows import library](notices/gnullvm.json).
Both inventories use the same Cargo lockfile. The two commands above check each cache inventory
separately. Reviewing a ZIP selects its matching inventory automatically.

The [LLVM-MinGW build](PACKAGING.md#build-the-zip) uses the Windows Universal CRT via
system imports. It still needs startup objects and compiler runtime code. The packager
pins the three startup objects, MinGW support libraries, compiler builtins, unwind library
and both UCRT import archives. In this toolchain the `libmsvcrt.a` and `libucrt.a` files
are identical and include statically linked `libucrt_extra` helpers. The package includes
[the toolchain notices](notices/llvm-mingw-NOTICE.txt) with pinned source references. Review
any new toolchain release, CRT variant or statically linked component before changing the pins.
Check each private link map and the imported DLLs, including the absence of a bundled VC runtime,
MinGW support DLLs and extra runtime installers. These checks establish which build was tested.
They cannot grant redistribution rights. See the [Rust target description](https://doc.rust-lang.org/rustc/platform-support/windows-gnullvm.html)
and [Microsoft CRT documentation](https://learn.microsoft.com/en-us/cpp/c-runtime-library/crt-library-features).

## Decisions for the portable ZIP

- Keep the original CapFrameX MIT attribution and permission text in [LICENSE](../LICENSE).
  The [historical component notices](notices/capframex-NOTICE.txt) travel separately
  in `THIRD-PARTY-LICENSES.txt`. Use the build inventory to identify what ships.
  Review any new code taken from PresentMon, hardware libraries, drivers or vendor SDKs.
- Recheck the recorded selections and component notices against the exact build. Check
  upstream NOTICE files, change notices and generated bindings even for build-only crates.
- Confirm that the installed Rust toolchain notice matches the one in the ZIP.
- For **MSVC** packages inspect the exact MSVC toolset and Windows SDK that supplied static runtime code. For the 2026 toolset,
  check the [Community terms](https://visualstudio.microsoft.com/license-terms/vs2026-ga-community/),
  [Visual Studio redistribution list](https://learn.microsoft.com/en-us/visualstudio/releases/2026/redistribution)
  and [Windows SDK static library list](https://learn.microsoft.com/en-us/legal/windows-sdk/redist#static-lib-files).
  Record the publisher's eligibility, applicable downstream terms and distribution decision for
  the linked MSVC startup and runtime objects (`libcmt`, `libvcruntime`) and the SDK's `libucrt`.
  Resolve any uncertainty with the licensor or counsel before distributing binaries. Static
  runtime updates require rebuilding. Each program carries a RustCapX copyright field.
- Review RustCapX naming, the application icon and third-party marks independently. See the
  [Rust Foundation trademark policy](https://rustfoundation.org/policy/rust-trademark-policy/).
  Keep the owner and Windows purpose visible to distinguish unrelated projects. The Windows
  signature check verifies publisher identity and file integrity.

## Separate review for source and developer files

Verify the [source bundle](SOURCE_BUNDLE.md) and inspect its `SOURCE-FILES.sha256` and actual
contents. The portable ZIP review does not inspect or clear the source archive.

- The public bundle uses original synthetic inputs. Regenerate the CSVs with
  `python -B rust/tools/generate_recordings.py --check` and check the fixture digest.
  The original recordings, adapted layouts, vendor logos and starter designs stay private.
  Keep their existing notices with private copies. A later removal commit still leaves
  those files in history. Follow the [public history checks](SOURCE_BUNDLE.md#check-the-public-git-history).
- Check the bundled fonts, notices, source headers, examples and documentation. The source
  archive includes SDK and Vulkan layer sources. Review a compiled [developer kit](DEVELOPER_KIT.md)
  separately against its own binaries, headers, `SDK-DEPENDENCIES.tsv` and notices. Revisit
  dependency coverage if vendoring crates or distributing any additional files.

Run the offline tests with `python -B -X utf8 rust/tools/test_review_licenses.py`.

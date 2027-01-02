# Packaging RustCapX

For the [0.6.1 beta](https://github.com/soyjxck/rustcapx/releases/tag/v0.6.1), follow the
[manual installation instructions](README.md#updates-and-recovery). Its detached project
signature covers the ZIP. The three Windows executables are unsigned, so Windows may
warn about an unknown publisher. The updater skips this GitHub prerelease.

The GPUI desktop targets Windows x64 MSVC. You can build the programs alone or
create an unsigned local ZIP. The [dependency and notice checks](REDISTRIBUTION.md)
cover the release features in this checkout. A successful build does not give
permission to publish or sign a release.

## Build the Windows programs

Use stable Rust 1.100 or newer for `x86_64-pc-windows-msvc`,
Visual Studio C++ build tools with a Windows SDK that includes `fxc.exe`, Windows PowerShell 5.1 and Python 3.11
or newer on `PATH`. From a trusted checkout, fetch the locked inputs once, then build offline.

```powershell
cargo fetch --locked --target x86_64-pc-windows-msvc
powershell -NoProfile -ExecutionPolicy Bypass -File rust\package.ps1 -BuildOnly -Offline
```

The last line names `target\x86_64-pc-windows-msvc\release`, containing `rustcapx.exe`,
`rustcapx-cli.exe` and `rustcapx-mcp.exe`. For a normal development build, use
`cargo build --locked --bins`. Neither command produces an update package.

The script checks the [source pins](SOURCE_BUNDLE.md#build-the-extracted-copy), the
actual sources in Cargo metadata and the compiled GPUI, Windows platform and D3D11
artifacts. It runs one compiler job, remaps local paths and checks for changes during
the build. `-BuildOnly` rejects signing options and `-OutputRoot`. It never invokes the
programs it builds. To exercise just the CLI and read-only MCP server on synthetic inputs,
run `python -B -X utf8 rust/tools/windows_build.py --smoke-local` after that trusted build.

## Build the ZIP

Before building a local ZIP, check the pinned crate archives and Git commit objects.
Use the same Cargo home as the build. The first command also reports changes in the
Windows dependency graph and compiler roles.

```powershell
python -B -X utf8 rust/tools/review_licenses.py --pending
python -B -X utf8 rust/tools/review_licenses.py --cache
```

Without `-BuildOnly` the script checks the pinned Git dependency inventory before
running Cargo or looking up a signing certificate. Compiler artifacts, supplementary
texts and source excerpts must match the reviewed rows. Both modes reject unapproved
inputs, imported libraries and GPUI test features.

The remaining ZIP, signing and candidate instructions describe the distribution process
for a reviewed build. For a 0.5.1 archive use the trusted source checkout that produced
it, including its original verifier, lockfile and notice inventory. The GPUI packager
supports MSVC only. Legacy LLVM-MinGW verification remains tied to its original inputs.

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File rust\package.ps1 -Offline
```

| Option | Effect |
|---|---|
| `-Offline` | Cargo uses cached registry crates and Git sources. Signing still requires network access. |
| `-OutputRoot <folder>` | Puts the package into another folder. Inside the repository only `target\` is allowed. |
| `-PublisherThumbprint <SHA-1>` | Signs the programs with this certificate. Needs the next option too. |
| `-TimestampUrl <address>` | The time stamping server for the signatures. |

Each successful packaging run creates a folder at `target\portable\<UTC time>-<random>\` with

- `rustcapx-<version>-x64-unsigned-preview\`, the files to look at or start
- `rustcapx-<version>-x64-unsigned-preview.zip`, the same files packed
- `rustcapx-<version>-x64-unsigned-preview.zip.sha256`

The last line of the output is the path of the ZIP. The script never overwrites or deletes a package, so
remove old run folders yourself. If a check fails, the script stops with the reason and there is no `.zip`.

To verify a local build with Python 3.11 or newer, supply the ZIP path from the last line.

```powershell
python -B -X utf8 rust/tools/verify_package.py $zip
python -B -X utf8 rust/tools/verify_package.py $zip --smoke
```

The first command checks the archive against its sidecar, internal manifest and current checkout.
It reads the PE resource directory of each executable to verify the product name, the version, the
standard-user application manifest and the same seven RustCapX icon sizes in all three programs.
The second also runs the matching staged CLI and stdio server on an existing CSV, and calls an MCP
tool by its former `cfx_` name too. Use it only for your own trusted build under `target\portable`.
Neither check starts a trace or opens the desktop. The checksums detect changed files. They do not
authenticate the publisher. Both commands refuse a signed package, because
[its check](#check-a-signed-package) needs to know who has to have signed it.

## Prepare an offline candidate

Use Python 3.11 or later, a local checkout and the unsigned ZIP from `rust/package.ps1 -Offline`.
Use the ZIP path from the last line of that build as `$zip`. Keep its `.sha256` file beside it.

```powershell
python -B -X utf8 rust/tools/release_candidate.py prepare $zip
# Use the folder printed on the last line as $candidate.
python -B -X utf8 rust/tools/release_candidate.py check $candidate
python -B -X utf8 rust/tools/review_licenses.py $zip
```

`prepare` creates a fresh `target\candidate-<random>\` with the unsigned ZIP, a matching
[source ZIP](SOURCE_BUNDLE.md) and both SHA-256 sidecars. It writes `CANDIDATE.json` last with
the ZIP hashes and build fingerprint. A missing manifest means the run did not finish.
`check` repeats the checks against this checkout and rejects missing, changed or extra files.
Both commands compare the build fingerprint with the inputs in the source archive. Use a clean
checkout without bytecode or nested build output under `rust/` and keep using `python -B`.
These commands never build, execute packaged programs, contact a server, sign or upload anything.

**Keep the candidate private.** Keep the manifest hash with your review
notes outside the folder. Review the license inventory, [distribution questions](#before-you-share-it),
[Windows evidence](WINDOWS_VALIDATION.md) and [independent build comparison](#compare-two-builds).
The license report and checksums cannot grant permission to distribute.

### Check a project-signed beta

Use this route for a Windows beta whose ZIP carries the RustCapX project signature and whose three
programs lack Authenticode signatures. Windows can still warn about an unknown publisher or block
the programs. If the executables have Authenticode signatures, follow the
[publisher verification route](#compare-an-independently-verified-signed-build) instead.

Start from the trusted checkout used to build the candidate. Use the SHA-256 recorded for
`CANDIDATE.json` at review time as `$manifestHash`. Obtain it independently of the files under
test. Keep the five candidate files unchanged. In a separate local folder place exactly the
original `rustcapx-X.Y.Z-x64-unsigned-preview.zip`, its `.zip.sha256` and its
[`.zip.sig`](#sign-a-reviewed-zip). Set `$zip` to the full path of that copy of the ZIP.

On Windows, run the offline technical check before making any release declaration.

```powershell
python -B -X utf8 rust/tools/release_candidate.py check-beta $candidate $zip --manifest-sha256 $manifestHash
```

The checker verifies the candidate, its source and the exact ZIP bytes. It checks a temporary
copy under `target/` with `sign_update.ps1 -Verify` and the offline license inventory tool.
It then checks the handoff files again. The verifier uses the embedded public key and needs
no private key. It does not run the packaged programs. Record the ZIP and signature digests.
Passing the check establishes neither publisher trust nor permission to distribute.

Only after reviewing both archives, the Windows test evidence and reproducibility, and receiving
explicit permission for this beta, repeat the same checks with the three declarations.

```powershell
python -B -X utf8 rust/tools/release_candidate.py release-beta $candidate $zip --manifest-sha256 $manifestHash `
  --licenses-reviewed --evidence-reviewed --permission-to-release
```

These flags record what the caller asserts in the command output. Both commands leave publication
to the maintainer. A GitHub prerelease is suitable for manual beta downloads. The updater ignores
prereleases and only selects newer versions from regular releases.

### Sign the verified executables elsewhere

If the publisher key is on another Windows PC, a token or a managed signing service, export only
the three executables already tested. Keep the original SHA-256 printed for `CANDIDATE.json`
separate from the candidate and supply it as `$manifestHash`. Recomputing it from a replacement
folder would defeat the pin. No credentials or keys are needed for export.

```powershell
python -B -X utf8 rust/tools/release_candidate.py export-signing $candidate --manifest-sha256 $manifestHash
```

The last output line names a fresh local folder. The command sends nothing. Have the authorized
publisher apply one SHA-256 Authenticode signature and a trusted RFC 3161 timestamp to each program.
Keep their three original filenames in an otherwise empty local folder, `$returned`. Obtain the signing
certificate's SHA-1 thumbprint independently as `$thumbprint`. On a trusted Windows machine run

```powershell
python -B -X utf8 rust/tools/release_candidate.py assemble-signed $candidate $returned `
  --manifest-sha256 $manifestHash --publisher-thumbprint $thumbprint
```

Assembly checks the original candidate, compares all executable images, then asks Windows to check
publisher, trust, timestamp and revocation before writing a fresh signed ZIP and sidecar. The Windows
checks require network access. Keep the signed ZIP path as `$signed`. Continue with the independent
verification below. The resulting ZIP still needs explicit release approval.

### Compare an independently verified signed build

`release` is a separate, read-only offline check. It requires the original candidate manifest pin,
a matching signed ZIP and sidecar, the publisher thumbprint from an independent source and
a trusted record of [successful Windows verification](#check-a-signed-package).

Windows verification needs network access to check revocation. On the trusted verification PC,
when that check is authorized, save the three standard output lines of the following command as
a new UTF-8 file. Omit `--smoke` and discard the output if the command fails.

```powershell
python -B -X utf8 rust/tools/verify_package.py $signed --publisher-thumbprint $thumbprint
```

Record the report's SHA-256 on that PC with `(Get-FileHash -LiteralPath $report -Algorithm SHA256).Hash`.
Obtain this value (`$reportHash`) through a trusted channel independent of the files being checked.
Anyone can forge a text report and supply a matching hash. Keep the report and signed ZIP outside
the candidate folder. Run the following **only after** the evidence and rights reviews are complete
and you have explicit permission for these exact artifacts.

```powershell
python -B -X utf8 rust/tools/release_candidate.py release $candidate $signed --manifest-sha256 $manifestHash `
  --publisher-thumbprint $thumbprint --verification-report $report --verification-sha256 $reportHash `
  --licenses-reviewed --evidence-reviewed --permission-to-release
```

The command checks the report against its pin, publisher and exact ZIP hash. It compares the three
programs' Authenticode hashes, source fingerprint, documents and notices with the local candidate.
It also runs the offline license checks on the signed ZIP. Any failure stops the comparison.
It relies on that prior Windows check for signature trust and revocation. Repeat the Windows check
if the result is stale. The last three switches are your declarations. The tool cannot establish
that a review took place or that permission was granted. Success publishes nothing.

Run `python -B -X utf8 rust/tools/test_release_candidate.py` for offline tests with synthetic archives
and reports.

## Sign the programs

**No package has been signed with this script yet.** Check your first one as described below before you
give it to anybody.

You need:

- a code signing certificate from an authority that Windows trusts, in the personal store of the current
  user (`CurrentUser\My`). Its private key can be on a token. Windows asks for the PIN if there is one.
- the Windows SDK Signing Tools for Desktop Apps, a component of the Windows SDK
- the address of the RFC 3161 time stamping server that your certificate authority names
- a network connection, also with `-Offline`: for the timestamp, and to ask whether the certificates of
  you and of signtool have been revoked

Check the local prerequisites offline before starting a build. The command is read-only and
reports counts without names, paths or thumbprints.

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File rust\tools\signing_readiness.ps1
```

Exit code 0 means the x64 SDK tool and its two DLLs are present and at least one certificate in
`CurrentUser\My` is a candidate. Exit code 1 lists what needs attention. The check requires a
current end-entity certificate with explicit code signing usage and a key association. It excludes
certificates whose key usage forbids digital signatures or whose subject matches the issuer
(possibly self-signed). It never opens a key, runs signtool or checks trust, signatures or revocation.

To see only the candidates' thumbprints, add `-ShowThumbprints` in a private console. Independently
confirm the intended publisher's thumbprint before setting `$thumbprint`. Set `$server` to the
authority's time stamping URL. The following command builds and signs the package and goes online.

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File rust\package.ps1 -Offline `
  -PublisherThumbprint $thumbprint -TimestampUrl $server
```

1. Before the build, the script looks for the certificate and for signtool. It takes signtool from the
   newest installed SDK and only if Microsoft signed it. `PATH` does not count.
2. It builds and checks the programs as for an unsigned package.
3. It signs copies in the folder `signing\` of the run, with SHA-256 and a timestamp. What cargo built stays
   unsigned.
4. signtool and Windows check the copies: the signature of exactly this certificate, the timestamp, the
   certificate chain and revocation. Apart from the signature nothing may differ from the checked programs.
5. The signed programs are packed. `SHA256SUMS.txt` contains the hashes of the signed files, and the names
   of the folder and the ZIP say `signed` instead of `unsigned`.

If a step fails there is no ZIP, and never an unsigned one in its place. The same goes if one of the two
options is missing or empty, for example because a variable in your release script was not set. Only a call
without both options gives an unsigned preview.

The script takes no password, PIN or key file and has no option for one. It creates no certificate and
does not change what the PC trusts. A self-signed certificate is refused. `BUILD-INFO.txt` names the
thumbprint and nothing else about you, but every signature contains your certificate, and everybody can
read the name in it. The time stamping server sees a hash and your IP address, not the program.

### Check a signed package

```powershell
python -B -X utf8 rust/tools/verify_package.py $zip --publisher-thumbprint $thumbprint
```

This accepts only programs that this certificate signed, with a timestamp and a chain that Windows
trusts, and it makes all other checks of an unsigned package too. For the signatures it copies the
programs to a temporary folder. It does not start them unless you add `--smoke`. The two modes never
replace each other: with a publisher, an unsigned package is refused, and without one a signed package is.

**Take the thumbprint from the publisher and not from the package.** Whoever exchanges the ZIP can also
exchange every name and checksum in it.

`verify_signing.ps1` checks only the programs of an extracted package. It needs neither Python nor the
matching source:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File rust\tools\verify_signing.ps1 `
  -SignedFolder $folder -ExpectedThumbprint $thumbprint
```

What this proves, and what it does not:

- The signatures cover the three programs. The ZIP, the documents, the license files and the checksums
  carry none.
- A signature names a publisher. It does not say that a program was tested or is harmless, and SmartScreen
  can still warn about it.
- A root certificate that you installed yourself counts as trusted on this PC and nowhere else. Check a
  release on a PC that has none.
- Without an answer from the revocation servers the check fails. It also fails once the certificate has
  been revoked, even for programs that were signed before that. Thanks to the timestamp, a signature
  stays valid after the certificate has expired.
- Windows checks the certificate of the time stamping server too. Whether that one was revoked is not
  asked.

### Tests

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File rust\tools\test_signing_readiness.ps1
python -B -X utf8 rust/tools/test_package.py
```

The tests use made-up programs and answers, and need no certificate, network or build. They expect a refusal
for a wrong publisher, a missing timestamp, a revoked or unknown certificate, a tool that is not from
Microsoft, programs that were changed after signing, checksums of the unsigned files, options that are
empty, and a check that reports success without having checked every program.

Set `$env:RUSTCAPX_WINDOWS_TRUST = 1` to let Windows verify the SDK signing tool. To also test a
signed executable, set `$env:RUSTCAPX_SIGNED_SAMPLE` to the path of a trusted, signed x64 program.
The trust checks use the network for revocation checks and sign nothing.

## What is in it

| File | Contents |
|---|---|
| `rustcapx.exe` | Desktop app |
| `rustcapx-cli.exe` | Command line |
| `rustcapx-mcp.exe` | Local MCP server over standard input and output. File arguments grant read-only analysis. Additional permissions require startup flags. |
| `README.md` | A copy of `rust/README.md` |
| `PACKAGING.md` | Build and distribution notes |
| `DEVELOPER_KIT.md` | Overview of the optional host SDK and Vulkan layer supplied separately |
| `WINDOWS_VALIDATION.md` | Collecting and comparing recording evidence on Windows |
| `SOURCE_BUNDLE.md` | Rebuilding and verifying the separate source bundle |
| `LICENSE` | MIT license with the original CapFrameX copyright |
| `THIRD-PARTY-LICENSES.txt` | Historical CapFrameX notices, PresentMon credits, RustBurner MIT text, dependency and runtime licenses, and an inventory of missing texts |
| `RUST-STD-COPYRIGHT.html` | Notices of the Rust standard library, from the installed toolchain |
| `DEPENDENCIES.tsv` | Each compiled crate's version, build role, license, repository, notice paths and full Cargo source ID |
| `Cargo.lock` | Exact versions, registry checksums and Git revisions |
| `BUILD-INFO.txt` | Commit, source fingerprint, compiler, thumbprint of the publisher or `none`, the Windows DLLs each program imports, and the hash of each program without its signature |
| `SHA256SUMS.txt` | Hashes of all files above |

The MSVC build links the C runtime statically. The portable layout has no runtime installer.
The Microsoft runtime code built into the executables remains subject to the
[Visual Studio terms](https://visualstudio.microsoft.com/license-terms/vs2026-ga-community/)
and [Windows SDK terms](https://learn.microsoft.com/en-us/legal/windows-sdk/redist).
The project MIT license applies to RustCapX code. If you redistribute these binaries, keep
the applicable notices and terms with them. Do not extract or redistribute Microsoft
components separately under the project license. Install a new build to receive fixes
to the statically linked runtime.

`rustcapx.exe --portable` stores new profiles beside it in `RustCapX-Data`. Earlier previews used
`RustCap-Data` or `CapFrameX-Data`. The ZIP excludes all three. Distribute the verified ZIP to avoid
sharing anyone’s personal files. See the [one-time upgrade steps](README.md#upgrading-to-rustcapx).

## What the script refuses

- a `Cargo.lock` that does not fit the manifests
- source files that change during the build
- a program compiled from a repository file outside `rust/`, such as an embedded DLL, image or template
- any source outside the pinned registry and Git inputs, or any dependency without reviewed notices
- a supplemental license that fails its SHA-256 check or names a different upstream revision
- a program that is not x64, opens a console where it should not (or the reverse), is a .NET program,
  contains a second program, asks for administrator rights, or imports a DLL that is not part of Windows
- a program that already carries a signature before the script signs it
- a file that contains the path of your user folder, cargo folder or repository
- a ZIP whose contents differ from the files that were checked

With a publisher it also refuses:

- a thumbprint or time stamping server that is empty, missing or malformed
- a certificate that is not in `CurrentUser\My`, has no private key there, is not made for code signing, is
  outside its dates, self-signed, untrusted or revoked
- a `signtool.exe` that Microsoft did not sign
- a signature of another certificate, without a timestamp, or with a warning from signtool
- a signed program that differs from the checked one in more than its signature

The ZIP holds the files of the table and nothing else: no installer, driver, service, autostart entry,
overlay DLL, PresentMon or C# binary. The libraries and headers for developers are a package of their own,
see `rust/DEVELOPER_KIT.md`. The script does not start the programs, so a finished ZIP does not prove that
they work.

## Compare two builds

MSVC uses `/Brepro`. The build remaps local paths and gives ZIP entries the base commit time.
For an independent check, use two clean local copies with the same line endings, compiler, SDK
and linker. Compare `SHA256SUMS.txt` before comparing the ZIP hashes. A second run in the same
checkout can reuse Cargo artifacts and alone cannot establish reproducibility.

Every signature is different. To compare a signed package with your own unsigned build, use the hashes at
the end of `BUILD-INFO.txt`: they leave the signature out, so both builds have the same ones if the
programs are the same.

`BUILD-INFO.txt` lists the Git base separately from the fingerprint over the Cargo files and
everything in `rust/`. A local preview can contain substantial work beyond its base commit.

## Preparing an in-app update

RustCapX verifies an ECDSA P-256 signature over the exact ZIP bytes with SHA-256. A release
consists of the portable ZIP and a separate 64-byte `.zip.sig` file in IEEE P1363 format.
The public key is embedded in the desktop at build time. The `unsigned-preview` label means
the executables lack Windows Authenticode signatures. Both kinds of ZIP need a project
signature. This check runs before extraction and does not grant Windows publisher trust.

### Sign a reviewed ZIP

Use a trusted checkout of the exact revision that built the release. Use Windows PowerShell 5.1
as the release account. Copy the approved ZIP and its `.zip.sha256` into a fresh folder outside
the five-file candidate directory. Set `$zip` to the ZIP path and `$reviewedHash` to its SHA-256
from the independent review. For an Authenticode build also supply `-PublisherThumbprint` with
the reviewed publisher thumbprint to the signing command.

```powershell
.\rust\tools\sign_update.ps1 -Sign -Package $zip -ExpectedSha256 $reviewedHash
.\rust\tools\sign_update.ps1 -Verify -Package $zip
```

Signing checks the digest, the package against this source tree and the Windows key against
the embedded public key. It creates `$zip.sig` beside the ZIP without changing either the
archive or an existing signature. Verification requires only the two files and an independently
trusted checkout containing the correct public key. The tools never upload anything.

To make an approved build available to the in-app updater, publish both files together in a regular GitHub
release at `soyjxck/rustcapx` tagged `vX.Y.Z`. Use the original names
`rustcapx-X.Y.Z-x64-unsigned-preview.zip` and `rustcapx-X.Y.Z-x64-unsigned-preview.zip.sig`
(or the corresponding `signed-preview` pair). Keep the ZIP at or below 64 MiB. The
[release API](https://docs.github.com/en/rest/releases/releases#list-releases) must report
uploaded assets with canonical URLs, exact sizes and a SHA-256 digest for the ZIP.
RustCapX ignores drafts, prereleases, source archives, unmatched files and versions at or
below the installed version. It prefers the Authenticode pair at equal versions.
A previously Authenticode-signed install requires all three programs to retain the same
trusted, timestamped signing certificate. Keep the existing 15 files and sorted checksums.

### Protect the signing key

The release account retains the original Windows CNG key name `RustCap.Release.v1` across the
rename to RustCapX. The key uses the
Microsoft Software Key Storage Provider. Signing access belongs to that Windows user, so
keep untrusted build jobs and pull requests off the signing account. Do not store private
key material in the source tree, release, logs or CI. The signer permits encrypted export
for backup and does not enable plaintext export. Keep a protected offline backup and test
recovery before depending on the key.

For a new independent project only, run `.\rust\tools\sign_update.ps1 -Initialize` once.
It refuses to replace an existing key. Pin its public output in `$rustCapXPublicKey` in
`rust/src/desktop/updates/verify.ps1` **before** the first build. The `-PublicKey` option
prints just that public value later. Forks also need their own feed URLs and tests.
Existing users trust only the key in their current executable. To rotate a healthy key,
sign a transition release containing the next public key with the old key. Plan a manual
verified reinstall for anyone who skips the transition. If the key is lost or compromised,
stop publishing updates and distribute a fresh trusted installation independently.

First installations and GitHub prereleases require a manual download. Verify the ZIP from
an independent trusted checkout before extraction. Test upgrades on a separate Windows
installation, including normal exit, restart, locked files, backup recovery and portable data.

## Before you share it

The build provides a technical inventory. Distribution still requires review.

1. **License texts.** Check the missing-text list at the start of `THIRD-PARTY-LICENSES.txt`.
   The source tree includes supplemental notices under `rust/notices` for locked crates.
   The manifest records the upstream revision and origin of each supplemental notice.
   Each supplement is matched to the crate version and its `.cargo_vcs_info.json` commit.
   SHA-256 covers UTF-8 text with LF line endings. Update those entries when changing dependencies.
2. **Name and logo.** The programs are called RustCapX and have an icon of their own, so that nobody takes
   them for CapFrameX. The MIT license covers the code of CapFrameX and does not mention its name or logo.
   Whether the name RustCapX is free is a separate question. Nothing here checks it.
3. **Signature.** [Verify the project-signed beta](#check-a-project-signed-beta) and disclose that
   Windows can warn about or block its unsigned programs. For an Authenticode release,
   [sign the programs](#sign-the-programs), check the finished ZIP, and publish the thumbprint
   independently. In-app updates require the separate project signature for either build.
4. **Review.** Someone has to read the inventory of the exact build and decide. The script collects the
   licenses and judges none of them.

### Where RustCapX ends

| Part | State |
|---|---|
| `rust/` | Rewrites public C# code of CapFrameX, which is under the MIT license. `LICENSE` has to go along. |
| Crates | Match each compiled crate by name, version and source in `DEPENDENCIES.tsv`. The registry and Git builds of `async-task` share a version number. |
| RustBurner | The adapted GPUI editor and UI helpers retain the [MIT grant and Afterglow contributors credit](notices/RustBurner-MIT.txt). |
| Fonts | Review the two [Host Grotesk instances](fonts/README.md) and the four `epaint_default_fonts` assets against the actual desktop and software HUD build. |
| Rust standard library | MIT or Apache 2.0, with the notices in `RUST-STD-COPYRIGHT.html`. |
| C runtime | The MSVC build includes static Microsoft runtime code. Review it against the exact toolset and Windows SDK. |
| Windows imports | Check the PE imports and all static libraries reported by Cargo build scripts separately from the toolchain runtime. |
| CapFrameX credits | The [historical notices](notices/capframex-NOTICE.txt) travel in `THIRD-PARTY-LICENSES.txt`. They describe the upstream project. The table below identifies excluded components. |
| PresentMon | The user selects a separately installed console. RustCapX references event layouts, call handling and CSV data. The [reference credits](notices/presentmon-LICENSE.txt) accompany the desktop ZIP. |
| Vulkan layer | The [loader header license](notices/vulkan-headers-LICENSE.txt) travels with the source and the separate developer kit. The desktop ZIP excludes the layer. |

The following components of [upstream CapFrameX](https://github.com/CXWorld/CapFrameX/tree/46f7632635c42618b958417e90d0a9fd4fa02134)
have separate terms. The [public source bundle](SOURCE_BUNDLE.md) excludes all these components.
Keep any original compatibility fixtures outside the public repository, including its history.

| Source | Terms |
|---|---|
| `source/LibreHardwareMonitorLib` | MPL 2.0, which stays with code translated from it |
| `benchlab-service` | GPL 3.0 |
| `external/CapFrameX.OSD-prebuilt` | Built from a private repository, with no license in the folder except that of MinHook |
| `fixtures/overlay-templates` | Some layouts are adapted from other authors and need their notice. Several contain logos of hardware vendors. |
| `source/CapFrameX.IGCL`, `CapFrameX.ADLX`, `CapFrameX.RTSSInterface` | Headers of Intel, AMD and the author of RTSS, with their own terms or none stated |

## CI

`.github/workflows/rust.yml` checks the formatting, clippy, the build without the desktop feature, and all
tests, with one compiler job and one test at a time. It runs on pushes to `main`, on pull requests
and by manual dispatch. It can only read the repository, uses no secrets
and uploads nothing. All runs link the GPUI desktop, CLI and MCP server, parse the PowerShell scripts
and run offline checks. They also verify the Windows notice inventory, create a temporary
unsigned ZIP, smoke-test the CLI and MCP server and check a local candidate against its
source archive. No CI step signs, uploads or publishes an archive. Pushes audit the full
history. A manual dispatch can request the same audit after fetching branches and tags.

- The checkout includes only the generated examples under `fixtures/synthetic/`. The optional .NET interoperability
  check against a separate CapFrameX checkout runs locally.
- Tests that need a GPU, an ETW session, PresentMon or a running game have to be marked `#[ignore]`.
- The compiler is the one of the `windows-2025` runner image. A newer image can bring new clippy warnings
  that fail an unchanged commit. A `rust-toolchain.toml` in the root of the repository fixes the version,
  which rustup then downloads on the runner.
- The checkout action is pinned to a commit. `git ls-remote --tags https://github.com/actions/checkout`
  lists newer ones.

The workflow tests the software HUD separately. The host SDK checks require `rustcapx/hud`
and reject a build that pulled in the GPUI desktop. CI also checks overlay layouts and
runs an independent Python calculation over the CSV fixtures.
It has no release or deployment job.

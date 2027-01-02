"""Prepare and check local RustCapX candidates without building, signing or publishing.

Use the unsigned ZIP from rust/package.ps1 -Offline. Only assemble-signed asks Windows
to check signatures and revocation online. The offline release command needs a pinned
record of Windows publisher verification. The beta commands verify the project signature
without Authenticode. See rust/PACKAGING.md for the review requirements.
"""
import argparse
import csv
import io
import json
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import zipfile
import zlib

sys.dont_write_bytecode = True
import review_licenses
import source_bundle as source
import verify_package as package
from verify_package import ROOT, require, sha

MANIFEST = "CANDIDATE.json"
UNSIGNED_NOTE = "Local build. Signing, hardware validation and redistribution review remain open."
SIGNED_NOTE = ("Hardware validation and redistribution review remain open. "
               "The signature covers the three programs, not the other files.")


def fingerprint(files):
    """Get-SourceFingerprint over the build inputs actually included in the source ZIP."""
    paths = {name.replace("/", "\\"): data for name, data in files.items()
             if name.startswith("rust/") or name in ("Cargo.toml", "Cargo.lock", source.TOOLCHAIN)}
    return sha("\n".join(f"{sha(paths[name])}  {name}" for name in sorted(paths)).encode())


def archive_bytes(path):
    for file in (path, Path(f"{path}.sha256")):
        require(not source.is_folder(file), f"Expected a file: {file}")
    data = path.read_bytes()
    require(Path(f"{path}.sha256").read_text("utf-8") == source.sidecar(path.name, data).decode(),
            f"Sidecar mismatch for {path.name}")
    return data


def inspect(folder, preparing=False, *, manifest_sha256=None):
    """Reconstruct the manifest from verified inputs. Never follow names from a manifest."""
    require(source.is_folder(folder), "Expected a candidate folder")
    files = source.collect(ROOT)
    package.check_notice_sources(files["Cargo.lock"].decode())
    name = source.bundle_name(files).removesuffix("-source")
    portable = folder / f"{name}-x64-unsigned-preview.zip"
    bundle = folder / f"{name}-source.zip"
    expected = {p.name + suffix for p in (portable, bundle) for suffix in ("", ".sha256")}
    if not preparing:
        expected.add(MANIFEST)
    require({p.name for p in folder.iterdir()} == expected, "Missing or unexpected candidate files")
    hashes = {p.name: sha(archive_bytes(p)) for p in (portable, bundle)}
    bundled = source.verify(bundle)
    del bundled[source.MANIFEST]
    require(bundled == files, "Source ZIP differs from this checkout")
    source.check_private(bundled, (ROOT, Path.home()))
    programs = package.verify(portable)
    build = fingerprint(bundled)
    require(f"Source fingerprint: {build}" in programs["BUILD-INFO.txt"].decode().splitlines(),
            "Portable build inputs differ from the source ZIP. Check for generated files in rust/")
    for path in (portable, bundle):
        require(sha(archive_bytes(path)) == hashes[path.name], f"{path.name} changed during checks")
    manifest = json.dumps({"kind": "unsigned local preview", "source_fingerprint": build,
                           "sha256": hashes}, indent=2, sort_keys=True).encode() + b"\n"
    if preparing:
        source.write_new(folder / MANIFEST, manifest)
    else:
        require(not source.is_folder(folder / MANIFEST) and (folder / MANIFEST).read_bytes() == manifest,
                "Candidate manifest mismatch")
    if manifest_sha256 is not None:
        require(sha(manifest) == manifest_sha256.lower(), "Candidate differs from the independently pinned SHA-256")
        # Bind the files returned by the verifier to one read of the pinned ZIP.
        pinned, digest, _, _ = review_licenses.read_package(portable)
        require(digest == hashes[portable.name] and pinned == programs, "Preview changed during verification")
    print(f"{sha(manifest)}  {MANIFEST}")
    return portable, programs, build, hashes[portable.name]


def new_folder(prefix):
    target = ROOT / "target"
    target.mkdir(exist_ok=True)
    require(source.is_folder(target), "Expected a local target folder")
    return Path(tempfile.mkdtemp(prefix=prefix, dir=target))


def prepare(portable):
    files = source.collect(ROOT)
    package.check_notice_sources(files["Cargo.lock"].decode())
    name = source.bundle_name(files)
    require(portable.name == name.removesuffix("-source") + "-x64-unsigned-preview.zip",
            "Expected the unsigned preview ZIP for the current version")
    preview = archive_bytes(portable)
    files[source.MANIFEST] = source.manifest(files)
    source.check_bundle(files)
    source.check_private(files, (ROOT, Path.home()))
    folder = new_folder("candidate-")
    for filename, data in ((portable.name, preview), (f"{name}.zip", source.pack(name, files))):
        source.write_new(folder / filename, data)
        source.write_new(folder / f"{filename}.sha256", source.sidecar(filename, data))
    inspect(folder, preparing=True)  # Write CANDIDATE.json last, only on success.
    return folder


def local_folder(folder):
    """Reject redirected handoff paths, including links above the named folder."""
    path = folder.absolute()
    require(not path.drive.startswith("\\\\"), "Use a local folder")
    for part in (*reversed(path.parents), path):
        require(source.is_folder(part), "Expected a folder")


def signed_info(original, version, publisher):
    """Update only the three known unsigned fields from package.ps1."""
    title = f"RustCapX {version}, unsigned preview"
    lines = original.decode("utf-8").split("\n")
    require(lines[:4] == [title, "", UNSIGNED_NOTE, ""], "Unexpected unsigned preview header")
    labels = [i for i, line in enumerate(lines) if line.startswith("Authenticode publisher:")]
    require(len(labels) == 1 and lines[labels[0]] == "Authenticode publisher: none",
            "Unexpected preview publisher field")
    lines[0] = f"RustCapX {version}, signed preview"
    lines[2] = SIGNED_NOTE
    lines[labels[0]] = f"Authenticode publisher: {publisher}"
    return "\n".join(lines).encode()


def assemble(portable, preview, folder, publisher):
    local_folder(folder)
    require({path.name for path in folder.iterdir()} == package.BINARIES.keys(),
            "Expected exactly the three signed RustCapX programs")
    files = preview.copy()
    version = portable.name.removeprefix("rustcapx-").removesuffix("-x64-unsigned-preview.zip")
    files["BUILD-INFO.txt"] = signed_info(preview["BUILD-INFO.txt"], version, publisher)
    signed = {}
    for name in package.BINARIES:
        path = folder / name
        require(not source.is_folder(path) and path.stat().st_nlink == 1,
                f"Expected a regular, unlinked file for {name}")
        require(path.stat().st_size < 256 * 1024**2, f"Unexpected size for {name}")
        data = path.read_bytes()
        image = package.check_executable(name, data, signed=True)
        require(image == package.split_signature(name, preview[name])[0],
                f"{name} differs from the reviewed preview")
        signed[name] = data

    # Only these in-memory bytes are checked by Windows and subsequently packaged.
    package.check_publisher(signed, publisher)
    files.update(signed)
    files["SHA256SUMS.txt"] = "".join(
        f"{sha(files[name])}  {name}\n" for name in sorted(package.FILES - {"SHA256SUMS.txt"})
    ).encode()
    stem = portable.stem.replace("-unsigned-preview", "-signed-preview")
    raw = source.pack(stem, files)
    require(len(raw) < 256 * 1024**2, "Unexpected signed ZIP size")
    path = new_folder("signed-preview-") / f"{stem}.zip"
    source.write_new(path, raw)
    source.write_new(Path(f"{path}.sha256"), source.sidecar(path.name, raw))
    return path


def signing_handoff(args):
    local_folder(args.folder)
    portable, preview, _, _ = inspect(args.folder, manifest_sha256=args.manifest_sha256)
    if args.command == "export-signing":
        path = new_folder("signing-inputs-")
        for name in package.BINARIES:
            source.write_new(path / name, preview[name])
        print("Exported unsigned programs for external signing. Nothing was sent.")
    else:
        path = assemble(portable, preview, args.programs, args.publisher_thumbprint)
        print("Signed preview assembled. Independent verification and release review are still required.")
    print(path)


def beta_files(path, digest):
    """Read only the three expected local handoff files, with the updater's size limits."""
    local_folder(path.parent)
    limits = {path.name: 64 * 1024**2, path.name + ".sig": 64, path.name + ".sha256": 256}
    require({p.name for p in path.parent.iterdir()} == limits.keys(),
            "Expected only the beta ZIP, .zip.sha256 and .zip.sig in a separate folder")
    files = {}
    for name, limit in limits.items():
        file = path.parent / name
        require(not source.is_folder(file) and file.stat().st_nlink == 1,
                f"Expected a regular, unlinked file for {name}")
        with file.open("rb") as stream:
            data = stream.read(limit + 1)
        require(0 < len(data) <= limit, f"Unexpected size for {name}")
        files[name] = data
    require(len(files[path.name + ".sig"]) == 64, "Expected a 64-byte project signature")
    require(sha(files[path.name]) == digest, "Beta ZIP differs from the pinned candidate")
    require(files[path.name + ".sha256"] == source.sidecar(path.name, files[path.name]),
            "Beta ZIP sidecar mismatch")
    return files


def check_beta(args):
    """Verify an exact unsigned candidate with the updater's pinned project key."""
    local_folder(args.folder)
    portable, _, _, digest = inspect(args.folder, manifest_sha256=args.manifest_sha256)
    archive = args.package
    require(archive.name == portable.name, "Expected the unsigned preview ZIP of the same version")
    files = beta_files(archive, digest)
    # Check one snapshot, even if something changes the release files between tools.
    target = ROOT / "target"
    target.mkdir(exist_ok=True)
    local_folder(target)
    with tempfile.TemporaryDirectory(prefix="check-beta-", dir=target) as temp:
        snapshot = Path(temp) / archive.name
        for name, data in files.items():
            source.write_new(snapshot.parent / name, data)
        result = package.run_powershell(ROOT / "rust/tools/sign_update.ps1",
                                        "-Verify", "-Package", snapshot)
        expected = f"RustCapX project signature verified for {digest}  {archive.name}"
        require(result.returncode == 0 and not result.stderr.strip()
                and result.stdout.splitlines() == [expected.encode()],
                "Project signature verification did not confirm the pinned ZIP")
        review_licenses.review(snapshot)
        require(beta_files(snapshot, digest) == files, "Beta snapshot changed during verification")
    require(beta_files(archive, digest) == files, "Beta files changed during verification")
    print(f"{digest}  {archive.name}")
    print(f"{sha(files[archive.name + '.sig'])}  {archive.name}.sig")
    print("Project signature verified. The Windows programs have no Authenticode publisher.")
    if args.command == "release-beta":
        print("License review, evidence review and release permission were declared by the caller.")
    else:
        print("Technical check only. Distribution has not been approved.")
    print("Nothing was signed or published.")


def check_release(args):
    """Use a trusted external receipt. package.verify(..., publisher) would go online."""
    portable, preview, build, _ = inspect(args.folder, manifest_sha256=args.manifest_sha256)
    signed = args.signed
    require(signed.name == portable.name.replace("-unsigned-preview", "-signed-preview"),
            "Expected a separate signed preview ZIP of the same version")
    receipt = args.verification_report.read_bytes()
    require(sha(receipt) == args.verification_sha256.lower(),
            "Verification report differs from the independently pinned SHA-256")
    contents, digest, _, kind = review_licenses.read_package(signed)
    require(kind == "signed", "Expected a signed package")
    inventory = csv.DictReader(io.StringIO(preview["DEPENDENCIES.tsv"].decode()), delimiter="\t")
    publisher = args.publisher_thumbprint
    expected = [
        f"Verified {len(package.FILES)} files, {sum(1 for _ in inventory)} dependency entries and source fingerprint",
        f"The programs are signed and timestamped by {publisher}",
        f"{digest}  {signed.name}",
    ]
    require(receipt.decode("utf-8-sig").splitlines() == expected,
            "Expected a successful verify_package.py report for this ZIP and pinned publisher")

    # Compare the exact bytes named by that receipt. Only signing and build metadata may differ.
    del contents["SHA256SUMS.txt"]
    info = contents.pop("BUILD-INFO.txt").decode().splitlines()
    preview_info = preview["BUILD-INFO.txt"].decode().splitlines()
    require(package.uses_llvm_mingw(info) == package.uses_llvm_mingw(preview_info),
            "Signed build target differs from the reviewed preview")
    for label, value in (("Source fingerprint", build), ("Authenticode publisher", publisher)):
        require([line for line in info if line.startswith(label + ":")] == [f"{label}: {value}"],
                f"Signed package has unexpected {label}")
    for name in package.BINARIES:
        image = package.check_executable(name, contents.pop(name), signed=True)
        require(image == package.split_signature(name, preview[name])[0] and f"{image}  {name}" in info,
                f"{name} differs from the reviewed preview")
    for name, content in contents.items():
        require(content == preview[name], f"{name} differs from the reviewed preview")
    review_licenses.review(signed)
    require(sha(archive_bytes(signed)) == digest, "Signed ZIP changed during review")
    print(f"{digest}  {signed.name}")
    print("Offline comparison passed against the supplied Windows report and review declarations.")
    print("No fresh trust check was made. Nothing was signed or published.")


def main(arguments=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    commands = parser.add_subparsers(dest="command", required=True)
    prepare_cmd = commands.add_parser("prepare", help="Stage the unsigned ZIP and matching sources")
    prepare_cmd.add_argument("unsigned", type=Path)
    check = commands.add_parser("check", help="Recheck an unsigned local candidate")
    check.add_argument("folder", type=Path)
    export = commands.add_parser("export-signing", allow_abbrev=False,
                                 help="Copy the reviewed programs into a new local folder for signing")
    signed = commands.add_parser("assemble-signed", allow_abbrev=False,
                                 help="Check externally signed programs with Windows online and make a local ZIP")
    release = commands.add_parser("release", allow_abbrev=False,
                                  help="Check a signed ZIP against a candidate and trusted evidence")
    beta = commands.add_parser("check-beta", allow_abbrev=False,
                               help="Check a project-signed beta ZIP offline without release approval")
    beta_release = commands.add_parser("release-beta", allow_abbrev=False,
                                       help="Repeat the project-signed beta check with review declarations")
    for command in (export, signed, release, beta, beta_release):
        command.add_argument("folder", type=Path)
        command.add_argument("--manifest-sha256", required=True, metavar="SHA256",
                             help="Independent SHA-256 pin for the reviewed CANDIDATE.json")
    signed.add_argument("programs", type=Path, help="Folder containing only the three signed programs")
    signed.add_argument("--publisher-thumbprint", required=True, type=package.thumbprint, metavar="SHA1")
    release.add_argument("signed", type=Path)
    release.add_argument("--publisher-thumbprint", required=True, type=package.thumbprint, metavar="SHA1")
    release.add_argument("--verification-report", type=Path, required=True, metavar="FILE",
                         help="Successful signed verify_package.py stdout from a trusted Windows PC")
    release.add_argument("--verification-sha256", required=True, metavar="SHA256",
                         help="Independent SHA-256 pin for the trusted verification report")
    for command in (beta, beta_release):
        command.add_argument("package", type=Path, help="Unsigned preview ZIP beside its .sha256 and .sig")
    for command in (release, beta_release):
        command.add_argument("--licenses-reviewed", action="store_true", required=True,
                             help="Confirm review of redistribution rights for both archives")
        command.add_argument("--evidence-reviewed", action="store_true", required=True,
                             help="Confirm review of test, hardware and reproducibility evidence")
        command.add_argument("--permission-to-release", action="store_true", required=True,
                             help="Confirm explicit permission for this release")
    args = parser.parse_args(arguments)
    try:
        if args.command == "release":
            check_release(args)
        elif args.command in ("check-beta", "release-beta"):
            check_beta(args)
        elif args.command in ("export-signing", "assemble-signed"):
            signing_handoff(args)
        else:
            if args.command == "prepare":
                folder = prepare(args.unsigned)
            else:
                folder = args.folder
                inspect(folder)
            print("Unsigned local preview only. Distribution has not been approved.")
            print(folder)
    except (OSError, ValueError, KeyError, IndexError, struct.error, zipfile.BadZipFile,
            RuntimeError, csv.Error, zlib.error, subprocess.SubprocessError) as error:
        sys.exit(f"release_candidate.py: {error}")


if __name__ == "__main__":
    main()

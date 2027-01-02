"""Pack the Rust workspace and its public fixtures into a source ZIP that builds on its own.

Without an option this creates target/source-check-*/ with the ZIP, its .sha256 file and an
extracted copy for an isolated build. The same files always give the same ZIP. With --verify it
only reads. It starts neither cargo nor git nor any other program and needs no network.
"""
import argparse
import hashlib
import io
import os
from pathlib import Path
import re
import stat
import sys
import tempfile
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parents[2]
CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"
MANIFEST = "SOURCE-FILES.sha256"  # The only file of a bundle that is not in the checkout.

# A Git tag alone is mutable. Pin Cargo's full source IDs and the exact crates
# allowed from each repository independently of the files under verification.
GPUI_URL = "https://github.com/soyjxck/gpui"
GPUI_TAG = "v0.3.0-hibiki.1"
GPUI_SOURCE = f"git+{GPUI_URL}?tag={GPUI_TAG}#dde808e1b48e916968a8e87d6299a87b57ff9852"
ASYNC_TASK_REV = "e91a66cfe9fbdbebe189d86a30d7957cececdc71"
GIT_PACKAGES = {
    (name, "0.3.0"): GPUI_SOURCE for name in """
        gpui gpui-macros gpui_bench_metrics gpui_derive_refineable gpui_http_client
        gpui_platform_windows gpui_refineable gpui_renderer_d3d11 gpui_scheduler
        gpui_shared_string gpui_sum_tree gpui_util
    """.split()
}
GIT_PACKAGES["async-task", "4.8.0"] = (
    f"git+https://github.com/Veykril/async-task?rev={ASYNC_TASK_REV}#{ASYNC_TASK_REV}")
# Cargo locks this one for an optional feature of GPUI, but nothing compiles it or needs its notices.
UNUSED_GIT_PACKAGES = {("gpui_bench_metrics", "0.3.0")}
# The programs need the two packages themselves. The tests also need their test-support.
WINDOWS = ("target", "cfg(windows)")
GPUI_DECLARATIONS = {
    ("dependencies", "gpui"), (*WINDOWS, "dependencies", "gpui_platform_windows"),
    ("dev-dependencies", "gpui"), (*WINDOWS, "dev-dependencies", "gpui_platform_windows"),
}

# Upstream licenses are independent of the checked-out or bundled hash manifest.
# The project MIT text stays in LICENSE. The Windows ZIP carries the following
# texts in THIRD-PARTY-LICENSES.txt, preserving the installer's file list.
PORTABLE_NOTICES = {
    "rust/notices/capframex-NOTICE.txt": "872f7b833925fe63ffb1dde5a7749177d6e19893f8b1e079500f53209908b936",
    "rust/notices/presentmon-LICENSE.txt": "c2e703c5d769cf989d3189b668370b39b52c6e99a96f6b7501295ed1231e2cd6",
    "rust/notices/RustBurner-MIT.txt": "93421730df6784d0976ff3d8eda0bfcc5fbe924c4320ad79f250153f4c1d9bd1",
}
PROJECT_LICENSES = {
    "LICENSE": "e2f1ea2dc7dc666cac54bf486c24ee363c2472a1b3341041f9f6680213836f12",
    **PORTABLE_NOTICES,
    "rust/notices/vulkan-headers-LICENSE.txt": "cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30",
}

SCREENSHOTS = {
    "docs/media/analysis-dark.png": "9750f9c3dc43713fc11ceb0f1bc737990d06f7d670642fb8767a615a13bfe12a",
    "docs/media/analysis-light.png": "221ab37213306e46c65b8374b715785b89dc41f968f950b266f56190dd1bb973",
}
WEB_FONTS = {
    "docs/site/HostGrotesk-Text.woff2": "d7d7d707402eb4ca5e407ffd885e8f61f211331aa620d93ae00a7de3782252b4",
    "docs/site/HostGrotesk-Semibold.woff2": "6a66913165e0f5ae1d13e71f4629385ae0661664a4ef35f08ebd045b3d7d22af",
}
ROOT_FILES = {
    "Cargo.toml", "Cargo.lock", "LICENSE", "README.md", "RUST_MIGRATION.md",
    "CHANGELOG.md", "CONTRIBUTING.md", "SECURITY.md",
    "docs/media/header.svg", "docs/media/start.svg", "docs/media/portable.svg", "docs/media/kofi.svg",
    "docs/media/coffee.svg", ".github/FUNDING.yml",
    ".gitignore", ".gitattributes", ".github/workflows/rust.yml", ".github/ISSUE_TEMPLATE/bug_report.yml",
    ".github/ISSUE_TEMPLATE/feature_request.yml", ".github/PULL_REQUEST_TEMPLATE.md",
    "docs/.nojekyll", "docs/index.html", "docs/site/style.css", "docs/site/site.js",
    "docs/site/mark.svg", "docs/site/OFL-HostGrotesk.txt", *WEB_FONTS, *SCREENSHOTS,
}
TOOLCHAIN = "rust-toolchain.toml"  # Optional.

# Only the desktop and web fonts and two reviewed sample renders may be binary.
FONTS = {
    **WEB_FONTS,
    "rust/fonts/HostGrotesk-Text.ttf": "38c3a1aec9af58c8e7342adc7a2bfc29245b36fd89d75c1183794a91e3f47643",
    "rust/fonts/HostGrotesk-Semibold.ttf": "f9eaead6992e77627b003f76fa70de5ef3ccc34dc0b57ec6635453c9e551288a",
}

# These original inputs make the public build independent of upstream recordings
# and designs. Never walk the legacy directories, even in a private checkout.
FIXTURES = {
    "fixtures/synthetic/layouts": "strip.json history.json heat.json rows.json",
    "fixtures/synthetic/designs": "hybrid.json saved.json loads.json clocks.json",
    "fixtures/synthetic/recordings": """
        SyntheticFrameView2x.csv SyntheticFrameView6x.csv SyntheticFrameViewDual.csv
        SyntheticFrameViewBattery.csv SyntheticPresentMon.csv SyntheticPresentMonNoTime.csv
        SyntheticHeader.csv SyntheticOCAT.csv SyntheticShort.csv""",
}
FIXTURE_FILES = {f"{folder}/{name}" for folder, names in FIXTURES.items() for name in names.split()}
# Pin the examples independently of the manifest provided inside the ZIP.
FIXTURE_SHA256 = "a2c26c0047c901086531a2b10e515fafc6fd5a4dc1e1519b60bd9bba0eabd9fb"

# rust/ may hold source and documents in every folder, but data only where a tool expects it. The
# folder names have no dots, so a name that matches can neither leave rust/ nor be hidden.
RUST_FILE = re.compile(r"""
    rust/ (?:[\w-]+/)* (?: [\w-]+\.(?:rs|toml|c|cpp|h|md|py|ps1|manifest) | Cargo\.lock | LICENSE )
    | rust/notices/ [\w-]+\.txt
    | rust/(?:notices|vulkan-pacer)/ [\w-]+\.json
    """, re.ASCII | re.VERBOSE)

REQUIRED = ROOT_FILES | FIXTURE_FILES | {MANIFEST} | set(FONTS) | set(PROJECT_LICENSES) | {f"rust/{name}" for name in (
    "fonts/OFL-HostGrotesk.txt",
    "Cargo.toml", "build.rs", "package.ps1", "README.md", "PACKAGING.md", "SOURCE_BUNDLE.md",
    "src/lib.rs", "src/main.rs", "src/rustcapx_cli.rs", "src/rustcapx_mcp.rs", "src/mark.svg",
    "host-sdk/include/rustcapx_host.h", "vulkan-pacer/rustcapx_vulkan_pacer.json",
    "notices/manifest.json", "notices/windows.json", "notices/gnullvm.json",
    "notices/llvm-mingw-NOTICE.txt", "windows/application.manifest",
    "tools/source_bundle.py", "tools/generate_recordings.py", "tools/check_public_history.py",
    "src/desktop/updates.rs", "src/desktop/updates/feed.rs", "src/desktop/updates/install.rs",
    "src/desktop/updates/windows.rs", "src/desktop/updates/fetch.ps1", "src/desktop/updates/verify.ps1",
    "tools/test_update_fetch.ps1", "tools/test_update_verification.ps1", "tools/test_readme.py",
    "tools/sign_update.ps1",
    "tools/windows_build.py", "tools/review_licenses.py", "tools/verify_package.py", "tools/signing_readiness.ps1")}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def listing(names):
    """The first names for an error message, one per line."""
    names = sorted(names)
    rest = [f"and {len(names) - 20} more"] if len(names) > 20 else []
    return "".join(f"\n  {name}" for name in names[:20] + rest)


# --- Folders ------------------------------------------------------------------------------------

def is_folder(path):
    """Tell a folder from a file. Links are refused, because they can lead out of the project."""
    info = os.lstat(path)
    # Windows reports a junction as a plain folder. Only this attribute gives it away.
    reparse = getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
    folder = stat.S_ISDIR(info.st_mode)
    require(not reparse and (folder or stat.S_ISREG(info.st_mode)),
            f"This is a link or a special file: {path}")
    return folder


def locate(root, name):
    """The path of a file or folder in the project. No part of its name may be a link."""
    path = root
    for part in name.split("/"):
        path = path / part
        is_folder(path)
    return path


def list_files(root, folder=""):
    """The names of all files below a folder, except what cargo built there."""
    names = []
    for entry in os.listdir(root / folder):
        name = f"{folder}/{entry}" if folder else entry
        if not is_folder(root / name):
            names.append(name)
        # cargo builds beside a Cargo.toml. Elsewhere a folder of this name can hold source, such as
        # tests/target/main.rs, which cargo compiles without being told.
        elif entry != "target" or not os.path.lexists(root / folder / "Cargo.toml"):
            names += list_files(root, name)
    return names


def read_folder(folder):
    """Read an extracted bundle. The names come first: a wrong folder can hold gigabytes."""
    names = list_files(folder)
    check_names(names)
    return {name: (folder / name).read_bytes() for name in names}


def write_new(path, data):
    """Write a file. One that exists already is an error."""
    with open(path, "xb") as file:
        file.write(data)


def write_folder(folder, files):
    """Write the files of a bundle into a new folder."""
    folder.mkdir()
    for name, data in files.items():
        require(is_expected(name), f"Refused to write {name}")
        path = folder / name
        path.parent.mkdir(parents=True, exist_ok=True)
        write_new(path, data)


# --- Rules --------------------------------------------------------------------------------------

def is_expected(name):
    return name in REQUIRED or name == TOOLCHAIN or RUST_FILE.fullmatch(name) is not None


def check_names(names):
    unexpected = [name for name in names if not is_expected(name)]
    require(not unexpected, "These files do not belong in the bundle. If the workspace needs them, "
            f"extend the rules at the top of rust/tools/source_bundle.py:{listing(unexpected)}")


def is_text(data):
    try:
        return "\0" not in data.decode("utf-8")
    except UnicodeDecodeError:
        return False


def load_toml(files, name):
    try:
        return tomllib.loads(files[name].decode("utf-8"))
    except tomllib.TOMLDecodeError as error:
        raise ValueError(f"{name}: {error}") from error


def package_id(files, name):
    """The name and version of the package that a Cargo.toml describes."""
    package = load_toml(files, name)["package"]
    version = package.get("version", "0.0.0")
    if isinstance(version, dict):  # version.workspace = true
        version = load_toml(files, "Cargo.toml")["workspace"]["package"]["version"]
    return package["name"], version


def packages(files):
    return {package_id(files, name) for name in files if name.endswith("/Cargo.toml")}


def git_declarations(table, path):
    """Find Git sources even under target, workspace, patch or renamed dependency tables."""
    if "git" in table:
        yield path, table
    for key, value in table.items():
        if isinstance(value, dict):
            yield from git_declarations(value, (*path, key))


def check_packages(files, *, require_gpui=False):
    """Check local packages, registry checksums and the two explicitly pinned Git sources."""
    locked, git, registry = set(), set(), set()
    direct = set()
    for name in files:
        if name.endswith("Cargo.toml"):
            data = load_toml(files, name)
            if name == "rust/Cargo.toml" and "desktop" in data.get("features", {}):
                require_gpui = True
            require(not ({"patch", "replace"} & data.keys()), f"{name}: unexpected dependency override")
            for path, dep in git_declarations(data, ()):
                require(name == "rust/Cargo.toml" and path in GPUI_DECLARATIONS
                        and dep["git"] == GPUI_URL and dep.get("tag") == GPUI_TAG
                        and not ({"branch", "rev", "path", "package", "registry", "workspace"} & dep.keys()),
                        f"{name}: unexpected Git dependency or GPUI tag")
                direct.add(path)
        if not name.endswith("Cargo.lock"):
            continue
        data = load_toml(files, name)
        require(not data.get("patch"), f"{name}: unexpected dependency override")
        for package in data["package"]:
            key = package["name"], package["version"]
            if "source" not in package:
                locked.add(key)
            elif package["source"] == CRATES_IO:
                checksum = package.get("checksum")
                # blocking and gpui_scheduler use different async-task sources at the same version.
                require(isinstance(checksum, str) and re.fullmatch(r"[a-f0-9]{64}", checksum)
                        and (key not in GIT_PACKAGES or key == ("async-task", "4.8.0"))
                        and (name, key) not in registry,
                        f"{name}: unexpected registry package or checksum for {key[0]}")
                registry.add((name, key))
            else:
                require(name == "Cargo.lock" and key in GIT_PACKAGES and key not in git
                        and package["source"] == GIT_PACKAGES[key] and "checksum" not in package,
                        f"{name}: unexpected source for {key[0]}")
                git.add(key)
    if require_gpui or direct or git:
        require(direct == GPUI_DECLARATIONS and git == GIT_PACKAGES.keys(),
                "Incomplete GPUI dependency declarations or Git pins in Cargo.lock")
    differing = packages(files) ^ locked
    require(not differing, "These packages are in Cargo.lock or in the bundle, but not in both. An "
            f"outdated Cargo.lock needs a cargo build first:{listing(map(' '.join, differing))}")


def manifest(files):
    """The hashes of all other files, in the format of sha256sum."""
    names = sorted(name for name in files if name != MANIFEST)
    return "".join(f"{sha(files[name])}  {name}\n" for name in names).encode()


def fixture_digest(files):
    return sha(manifest({name: files[name] for name in FIXTURE_FILES}))


def check_bundle(files):
    """Check the names, the kind, the crates and the hashes of all files of a bundle."""
    check_names(files)
    missing = REQUIRED - files.keys()
    require(not missing, f"These files are missing:{listing(missing)}")
    require(len({name.lower() for name in files}) == len(files),
            "Two names differ only in upper and lower case")
    for name, expected in FONTS.items():
        require(sha(files[name]) == expected, f"Unexpected font contents: {name}")
    for name, expected in PROJECT_LICENSES.items():
        require(sha(files[name]) == expected, f"Unexpected upstream license contents: {name}")
    for name, expected in SCREENSHOTS.items():
        require(sha(files[name]) == expected, f"Unexpected preview contents: {name}")
    binary = [name for name, data in files.items()
              if name not in FONTS and name not in SCREENSHOTS and not is_text(data)]
    require(not binary, f"These files are not UTF-8 text:{listing(binary)}")
    check_packages(files)
    require(files[MANIFEST] == manifest(files), f"The files do not match {MANIFEST}")
    require(fixture_digest(files) == FIXTURE_SHA256,
            "Unexpected fixture contents. Check the synthetic examples against their reviewed inputs")


def bundle_name(files):
    """The name of the ZIP without its suffix, which is also the folder inside it."""
    _, version = package_id(files, "rust/Cargo.toml")
    require(re.fullmatch(r"[0-9]+(?:\.[0-9]+){2}(?:-[0-9A-Za-z.]+)?", version),
            f"Unexpected version of the Rust package: {version}")
    return f"rustcapx-{version}-source"


def path_pattern(folder):
    """Find the path of a folder with any separators, drive notation and case."""
    drive = folder.drive
    start = rf"(?:{re.escape(drive)}|/{re.escape(drive[0])})" if drive else r"(?<![\w.-])"
    parts = "".join(r"[\\/]+" + re.escape(part) for part in folder.parts[1:])
    return re.compile(start + parts + r"(?![\w-])", re.IGNORECASE)


# The folder of a user on any PC. On a CI runner nothing else would notice a path of the maintainer.
# Examples may use Jane or another invented name of this list, or a placeholder such as <user>.
USER_FOLDER = re.compile(r"""
    (?: \b[a-z]: | (?<![\w.:/\\-]) (?:/[a-z])? ) [\\/]+ (?:users|home) [\\/]+
    (?! (?:jane|example|somebody|public|default)\b | [<{%$*\[] ) [^\\/\s"'`<>|]+
    """, re.IGNORECASE | re.VERBOSE)


def check_private(files, folders):
    """Refuse a text with the path of a folder on this PC or of a user, which mostly names a person."""
    # C:\RustCapX or /root name nobody.
    paths = [(path_pattern(folder), "a path of this PC") for folder in folders if len(folder.parts) >= 3]
    for name, data in files.items():
        if (digest := FONTS.get(name) or SCREENSHOTS.get(name)) and sha(data) == digest:
            continue
        text = data.decode("utf-8")
        for pattern, kind in (*paths, (USER_FOLDER, "the folder of a user")):
            found = pattern.search(text)
            if found:
                line = text.count("\n", 0, found.start()) + 1
                raise ValueError(f"{name}, line {line}, contains {kind}: {found[0]}")


# --- ZIP ----------------------------------------------------------------------------------------

def pack(folder, files):
    """The bytes of a ZIP, which depend on nothing but the names and contents of the files."""
    output = io.BytesIO()
    with zipfile.ZipFile(output, "w") as archive:
        for name in sorted(files):
            # A new entry is dated 1980-01-01. It is not compressed either: another version of zlib
            # would give other bytes.
            entry = zipfile.ZipInfo(f"{folder}/{name}")
            entry.create_system = 3  # Unix, for the permissions in the next line
            entry.external_attr = (stat.S_IFREG | 0o644) << 16
            archive.writestr(entry, files[name])
    return output.getvalue()


def unpack(folder, data):
    """Check every byte of a ZIP and return its files."""
    try:
        with zipfile.ZipFile(io.BytesIO(data)) as archive:
            entries = archive.infolist()
            # Read as they are, the files cannot take more memory than the ZIP itself.
            plain = all((entry.compress_type, entry.flag_bits, entry.compress_size) ==
                        (zipfile.ZIP_STORED, 0, entry.file_size) for entry in entries)
            require(plain and sum(entry.file_size for entry in entries) <= len(data),
                    "The ZIP has compressed, encrypted or overlapping files")
            files = {entry.filename.removeprefix(f"{folder}/"): archive.read(entry)
                     for entry in entries}
    except (EOFError, NotImplementedError, zipfile.BadZipFile) as error:
        raise ValueError(f"The ZIP is damaged: {error}") from error
    # zipfile accepts data around the ZIP, a second file of the same name, links, backslashes and any
    # metadata without a word. Packing the files again leaves all of that out, so the bytes differ.
    require(pack(folder, files) == data, "The ZIP has something in it that this script never writes")
    check_bundle(files)
    require(bundle_name(files) == folder, "The ZIP is named after another version")
    return files


def sidecar(name, data):
    """The contents of the .sha256 file beside a ZIP, in the format of sha256sum."""
    return f"{sha(data)}  {name}\n".encode()


# --- Commands -----------------------------------------------------------------------------------

def collect(root):
    """Read the files of a bundle from a checkout. Unexpected ones are refused unread."""
    require(not os.path.lexists(root / ".cargo"),
            f"cargo applies {root / '.cargo'} to the extracted copy as well, and it can hold access "
            "tokens. The bundle does not contain it, so move it away for this run")
    names = set(ROOT_FILES)
    if os.path.lexists(root / TOOLCHAIN):
        names.add(TOOLCHAIN)
    for folder in ("rust", "fixtures/synthetic"):
        locate(root, folder)  # Refuses a link above the folder.
        names.update(list_files(root, folder))
    names = {name for name in names if not name.endswith(".pyc")}
    check_names(names)
    return {name: locate(root, name).read_bytes() for name in names}


def create(root):
    """Write a bundle into a new folder below target/ and return the path of its ZIP."""
    files = collect(root)
    require(collect(root) == files,
            "Files changed while they were read. Run the script again when nobody edits them")
    files[MANIFEST] = manifest(files)
    check_bundle(files)
    check_private(files, (root, Path.home()))
    name = bundle_name(files)

    target = root / "target"
    if not os.path.lexists(target):
        target.mkdir()
    require(is_folder(target), f"This is not a folder: {target}")
    run = Path(tempfile.mkdtemp(prefix="source-check-", dir=target))
    package = run / f"{name}.zip"
    write_new(package, pack(name, files))
    data = package.read_bytes()
    write_folder(run / name, unpack(name, data))
    require(read_folder(run / name) == files, "The extracted copy differs from the checkout")
    # Last, so that a run without this file is recognized as unfinished.
    write_new(run / f"{package.name}.sha256", sidecar(package.name, data))
    return package


def verify(path):
    """Check a ZIP and its .sha256 file, or an extracted copy, and return the files."""
    if path.is_dir():
        files = read_folder(path)
        check_bundle(files)
        return files
    data = path.read_bytes()
    require(Path(f"{path}.sha256").read_bytes() == sidecar(path.name, data),
            "The ZIP does not match its .sha256 file")
    return unpack(path.stem, data)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--verify", type=Path, metavar="PATH",
                        help="Check a ZIP or an extracted copy without writing anything")
    args = parser.parse_args()
    try:
        path = args.verify.resolve() if args.verify else create(ROOT)
        files = verify(path)
    except (OSError, ValueError, KeyError, TypeError) as error:
        sys.exit(f"source_bundle.py: {error}")
    print(f"Verified {len(files)} files: {', '.join(sorted(map(' '.join, packages(files))))}")
    if path.is_file():
        print(f"{sha(path.read_bytes())}  {path}")
    if not args.verify:
        print(f"Extracted copy: {path.with_suffix('')}")


if __name__ == "__main__":
    main()

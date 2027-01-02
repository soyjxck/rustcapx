"""Independently check a locally built Windows preview against its source tree.

The default operation reads the ZIP and sidecar, without extracting or running any
files, and accepts only an unsigned preview. --publisher-thumbprint accepts only programs
signed by that publisher. It copies them to a temporary folder, where Windows checks the
signatures without running anything. Neither mode falls back to the other.
--smoke additionally executes this checkout's staged CLI and MCP binaries.
Use --smoke only with your own trusted output from rust/package.ps1.
"""
import argparse
import csv
import hashlib
import io
import json
import os
from pathlib import Path
import re
import struct
import subprocess
import sys
import tempfile
import tomllib
import zipfile

sys.dont_write_bytecode = True
from source_bundle import CRATES_IO, GIT_PACKAGES, PORTABLE_NOTICES, PROJECT_LICENSES, UNUSED_GIT_PACKAGES

ROOT = Path(__file__).resolve().parents[2]
FIXTURES = ROOT / "fixtures" / "synthetic" / "recordings"
BINARIES = {"rustcapx.exe": 2, "rustcapx-cli.exe": 3, "rustcapx-mcp.exe": 3}
# The same Windows components as package.ps1, checked again on the archived bytes.
SYSTEM_DLLS = frozenset("""
    advapi32 bcrypt bcryptprimitives comctl32 combase comdlg32 d3d11 dcomp dwmapi dwrite dxgi
    gdi32 imm32 kernel32 ntdll ole32 oleaut32 opengl32 pdh propsys rpcrt4 shcore shell32 shlwapi
    tdh uiautomationcore user32 userenv uxtheme version windowscodecs winmm ws2_32
""".split())
DOCUMENTS = {
    "README.md": ROOT / "rust" / "README.md",
    "PACKAGING.md": ROOT / "rust" / "PACKAGING.md",
    "DEVELOPER_KIT.md": ROOT / "rust" / "DEVELOPER_KIT.md",
    "WINDOWS_VALIDATION.md": ROOT / "rust" / "WINDOWS_VALIDATION.md",
    "SOURCE_BUNDLE.md": ROOT / "rust" / "SOURCE_BUNDLE.md",
    "Cargo.lock": ROOT / "Cargo.lock",
    "LICENSE": ROOT / "LICENSE",
}
FILES = set(BINARIES) | set(DOCUMENTS) | {
    "THIRD-PARTY-LICENSES.txt", "RUST-STD-COPYRIGHT.html", "DEPENDENCIES.tsv",
    "BUILD-INFO.txt", "SHA256SUMS.txt",
}
SIGNATURE_CHECK = ROOT / "rust" / "tools" / "verify_signing.ps1"
MSVC_TARGET = "Target: x86_64-pc-windows-msvc, release profile, static C runtime"
GNULLVM_TARGET = "Target: x86_64-pc-windows-gnullvm, release profile, Windows UCRT"
MSVC_CRATE = "windows_x86_64_msvc 0.52.6"
GNULLVM_CRATE = "windows_x86_64_gnullvm 0.52.6"
MISSING = "Crates for which the package still lacks a license text"

# include_bytes! keeps these TrueType files intact. Find them by their first
# 16 bytes, then check the entire file without needing a local Cargo cache.
FONT_CRATE = "epaint_default_fonts 0.33.3"
EGUI_FONTS = {
    "Hack-Regular.ttf": ("00010000001101000004001044534947", 309408,
                         "15f55cc0c85a2988d2b4b3a8cdb5d77fdfbaf319e1bb5309d725db9818fb7125"),
    "NotoEmoji-Regular.ttf": ("00010000000d00800003005047504f53", 418804,
                              "415dc6290378574135b64c808dc640c1df7531973290c4970c51fdeb849cb0c5"),
    "Ubuntu-Light.ttf": ("00010000001201000004002047504f53", 361676,
                         "80307b8da7649aa4ee4d484b232140e3ce1ec0ca093073d3c53c8f5a5ced7a70"),
    "emoji-icon-font.ttf": ("00010000000b0080000300304f532f32", 317864,
                            "3a706840d2f888b83c184f7d41900dbaa0151a806c4d130cc88539d53fedef0a"),
}
# SHA-256 of the packaged bodies after normalizing CRLF and trimming the
# ends. OFL and UFL include the font-specific headers from Get-EguiFontCredits.
FONT_NOTICES = {
    "fonts/Hack-Regular.txt": "1b7cf37d5c48d3727717e5cce59235cce6a38df1c873c84b2481450460c8eed5",
    "fonts/OFL.txt": "249ecf510c4a2aab3dade0d1ecfd87e1921b3e383c1efb8a7855197f93bda971",
    "fonts/UFL.txt": "1e225c9a4a78fd83df28b9cc8fc39201aee7ce22fa798b97051abefd78a2984e",
    "fonts/emoji-icon-font-mit-license.txt": "c655c7118399c1858e4c3e1bc425803b64589bbe6a81872fef3481f26bdb3408",
}
REGISTRY_CRATE = "khronos_api 3.1.0"
REGISTRY_NOTICES = {
    "api/xml/wgl.xml": "53adc730f864543fc17a2181385dd27b69a60129c5fbec054bfd48b1487af1c2",
    "api_egl/api/egl.xml": "bd2073fc0fcb2ae970fa606f430d632b04487e7bf8c8c16db64b2516a9997e74",
}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def check_embedded_fonts(desktop, root):
    for name in ("HostGrotesk-Text.ttf", "HostGrotesk-Semibold.ttf"):
        font = (root / "rust/fonts" / name).read_bytes()
        require(font and font in desktop, f"Missing or changed embedded font {name}")
    for name, (prefix, size, digest) in EGUI_FONTS.items():
        start = desktop.find(bytes.fromhex(prefix))
        require(start >= 0 and sha(desktop[start:start+size]) == digest,
                f"Missing or changed embedded font {name}")


def notice_blocks(sections):
    """Each block has one or more 'crate version, file or URL' labels sharing a body."""
    index = {}
    for block in sections:
        labels, separator, body = block.partition("\n" + "-" * 100 + "\n\n")
        require(separator and labels and body.strip(), f"Missing notice text near {block[:80]!r}")
        for label in labels.splitlines():
            require(label not in index, f"Duplicate notice label {label}")
            index[label] = body.strip()
    return index


def check_asset_notices(label, texts):
    """The parent crate's own license cannot stand in for a bundled asset."""
    if label == FONT_CRATE:
        pins = FONT_NOTICES
    elif label == REGISTRY_CRATE:
        pins = REGISTRY_NOTICES
    else:
        raise ValueError(f"Review bundled assets for {label}")
    for path, digest in pins.items():
        require(sha(texts.get(path, "").encode()) == digest, f"{label} check attribution and license in {path}")


def notice_label(package):
    """Keep registry labels stable and bind Git notices to their complete Cargo source ID."""
    name, version = package["name"], package["version"]
    require(re.fullmatch(r"[a-zA-Z0-9_-]+", name) and re.fullmatch(r"[a-zA-Z0-9.+-]+", version),
            "Invalid dependency identity")
    label = f"{name} {version}"
    source = package.get("source", CRATES_IO)  # The six-column 0.5.1 inventory is registry-only.
    if source == CRATES_IO:
        return label
    require(source and source == GIT_PACKAGES.get((name, version)), f"Unapproved source for {label}")
    return f"{label} ({source})"


def supplements_for(label, manifest):
    """Workspace texts and separately licensed components have different upstreams."""
    result = {}
    for item in manifest:
        if label.replace(" ", "-", 1) not in item["crates"]:
            continue
        filename, revision = item["file"], item["revision"]
        require(re.fullmatch(r"[a-z0-9-]+-(?:LICENSE(?:-[A-Z0-9]+)?|NOTICE)\.txt", filename)
                and re.fullmatch("[a-f0-9]{40}", revision)
                and re.fullmatch(r"https://(?:raw\.githubusercontent\.com/[\w.-]+/[\w.-]+"
                                 r"|gitlab\.[\w.-]+/[\w./-]+/-/raw)/" + revision + r"/\S+",
                                 item["source"]), f"Invalid supplement provenance for {label}")
        if "published_revision" in item:
            # This repository added the omitted license after publishing 4.1.0. Both commits
            # have the same Cargo.toml declaring MIT. No other workspace revision may drift.
            require(label == "seahash 4.1.0" and filename == "seahash-LICENSE.txt" and
                    item["published_revision"] == "94b632aeac099031c373599313d5b5f0acbbaec0" and
                    revision == "3088c5c912b70b586d27bf553fbe964e025a2c89" and
                    item["source"] == f"https://gitlab.redox-os.org/redox-os/seahash/-/raw/{revision}/LICENSE" and
                    item["sha256"] == "23f18e03dc49df91622fe2a76176497404e46ced8a715d9d2b67a7446571cca3" and
                    "evidence" not in item, f"Unexpected license correction for {label}")
        path = ("component/" if "evidence" in item else "repo/") + filename
        require(path not in result, f"Duplicate supplement for {label}, {path}")
        result[path] = item
    return result


def uses_llvm_mingw(metadata):
    """Select the inventory from one exact build target, never from the package's own TSV."""
    targets = [line for line in metadata if re.match(r"\s*target\s*:", line, re.I)]
    require(len(targets) == 1 and targets[0] in (MSVC_TARGET, GNULLVM_TARGET),
            "Unexpected or ambiguous Windows build target")
    return targets[0] == GNULLVM_TARGET


def check_notice_sources(lock):
    """Require a review for each Git source at its exact locked revision.

    Registry archive checks run separately. A registry notice with the same
    name and version must never stand in for a dependency from a Git workspace.
    package.ps1 compares the packages it really compiled, so an unused one cannot slip in.
    """
    packages = tomllib.loads(lock)["package"]
    git = [p for p in packages if p.get("source", CRATES_IO) != CRATES_IO
           and (p["name"], p["version"]) not in UNUSED_GIT_PACKAGES]
    if git:
        reviewed = windows_inventory(ROOT)
        missing = []
        for package in git:
            label = notice_label(package)
            if reviewed.get(label, {}).get("source") != package["source"]:
                missing.append(label)
        require(not missing, "GPUI packaging is blocked. Review the following Git dependencies "
                "in rust/REDISTRIBUTION.md before distribution: " + ", ".join(sorted(missing))
                + ". review_licenses.py --pending also lists the packages from crates.io without a review")
    return packages


def windows_inventory(root, *, llvm_mingw=False):
    """The two reviewed builds differ only in their Windows import library."""
    folder = root / "rust/notices"
    reviewed = json.loads((folder / "windows.json").read_text("utf-8"))
    if llvm_mingw:
        replacement = json.loads((folder / "gnullvm.json").read_text("utf-8"))
        require(MSVC_CRATE in reviewed and GNULLVM_CRATE not in reviewed and
                set(replacement) == {GNULLVM_CRATE}, "Review the Windows import library substitution")
        del reviewed[MSVC_CRATE]
        reviewed.update(replacement)
    return reviewed


def check_llvm_mingw_notice(text, root):
    """The complete toolchain notice belongs in the preamble before the missing-text list."""
    notice = (root / "rust/notices/llvm-mingw-NOTICE.txt").read_text("utf-8-sig").strip()
    text = text.replace("\r\n", "\n")
    preamble = text.partition("\n\n" + "=" * 100 + "\n")[0]
    before, marker, _ = preamble.partition(MISSING + "\n")
    require(notice and marker and f"\n{notice}\n" in before and text.count(notice) == 1,
            "Missing, duplicate or changed LLVM-MinGW notice")


def check_reviewed_inventory(inventory, blocks, root, check_terms=None, *, llvm_mingw=False):
    """Compare every row and labeled text with the reviewed Windows build, even for indirect crates."""
    folder = root / "rust/notices"
    reviewed = windows_inventory(root, llvm_mingw=llvm_mingw)
    supplements = json.loads((folder / "manifest.json").read_text("utf-8"))
    notices = blocks.copy()
    seen = set()
    for row in inventory:
        label = notice_label(row)
        require(label in reviewed and label not in seen, f"Unreviewed or duplicate dependency {label}")
        seen.add(label)
        pin = reviewed[label]
        require(pin.get("source", CRATES_IO) == row.get("source", CRATES_IO),
                f"Changed dependency source for {label}")
        paths = row["license files"].replace("\\", "/").split(" ")
        pinned = supplements_for(label, supplements)
        require(pinned.keys() <= set(paths), f"Missing supplement for {label}")
        texts = {}
        for path in paths:
            require(path and path not in texts and not {"", ".", ".."}.intersection(path.split("/")),
                    f"Invalid or duplicate license file for {label}: {path}")
            item = pinned.get(path)
            require(item or not path.startswith(("repo/", "component/")), f"Unknown supplement for {label}: {path}")
            key = f"{label}, {item['source'] if item else path}"
            require(key in notices, f"Missing notice for {key}")
            texts[path] = notices.pop(key)
            if item:
                body = (folder / item["file"]).read_text("utf-8")
                require(sha(body.encode()) == item["sha256"] and texts[path] == body.strip(),
                        f"Changed supplement for {key}")
                if "evidence" in item:
                    require(item["evidence"] in paths and item["evidence"] != path,
                            f"Missing component attribution for {label}, {path}")
                elif row.get("source", CRATES_IO) != CRATES_IO:
                    require(item["revision"] == row["source"].split("#")[1],
                            f"Changed Git workspace revision for {label}")
        if check_terms:
            check_terms(row["name"], label, row["license"], texts, pin.get("no_text", ()))
        # A package can name no repository. That is null in its metadata and review and empty in the TSV.
        require((row.get("used in"), row["license"], row.get("repository") or None) ==
                (pin["role"], pin["license"], pin["repository"]), f"Changed dependency metadata for {label}")
        missing = pin["files"].keys() ^ texts.keys()
        require(not missing, f"Review notice coverage for {label}: {sorted(missing)}")
        for path, body in texts.items():
            require(sha(body.encode()) == pin["files"][path], f"Changed notice for {label}, {path}")
    require(not notices, f"Unlisted notice {next(iter(notices), '')}")
    require(seen == reviewed.keys(), f"Missing reviewed dependencies: {sorted(reviewed.keys() - seen)}")
    return reviewed


def check_project_notices(license_bytes, notices, root):
    """Verify non-crate credits before parsing the inventory and its per-crate notices."""
    require(sha(license_bytes) == PROJECT_LICENSES["LICENSE"], "Unexpected project MIT license")
    text = notices.replace("\r\n", "\n")
    preamble = text.partition("\n\n" + "=" * 100 + "\n")[0].partition(MISSING + "\n")[0]
    for path, digest in PORTABLE_NOTICES.items():
        data = (root / path).read_bytes()
        require(sha(data) == digest, f"Unexpected upstream license contents: {path}")
        body = data.decode("utf-8").rstrip("\n")
        require(f"\n{body}\n" in preamble and text.count(body) == 1,
                f"Missing, duplicate or changed upstream notice: {path}")


def check_asset_inventory(inventory, notices, desktop, *, llvm_mingw=False):
    """Check both the inventory paths and the labeled bodies for each asset."""
    if llvm_mingw:
        check_llvm_mingw_notice(notices, ROOT)
    needed = {}
    names = {row["name"] for row in inventory}
    if "epaint_default_fonts" in names or any(bytes.fromhex(p) in desktop for p, _, _ in EGUI_FONTS.values()):
        needed["epaint_default_fonts"] = "programs"
    if names.intersection({"khronos_api", "glutin_egl_sys", "glutin_wgl_sys"}):
        needed["khronos_api"] = "build only"
    if not needed and not llvm_mingw:
        return
    blocks = notice_blocks(notices.split("\n\n" + "=" * 100 + "\n")[2:])
    for name, role in needed.items():
        rows = [row for row in inventory if row["name"] == name]
        require(len(rows) == 1 and rows[0].get("used in") == role, f"Check the {name} inventory")
        label = notice_label(rows[0])
        paths = rows[0]["license files"].replace("\\", "/").split()
        check_asset_notices(label, {p: blocks.get(f"{label}, {p}", "") for p in paths})
    check_reviewed_inventory(inventory, blocks, ROOT, llvm_mingw=llvm_mingw)


def thumbprint(text):
    """Return the SHA-1 thumbprint of a certificate in capitals.

    An empty value, such as an unset variable, is an error. It must not select the unsigned mode.
    """
    require(re.fullmatch("[0-9A-Fa-f]{40}", text),
            "The publisher has to be named by 40 hexadecimal digits without spaces")
    return text.upper()


def source_fingerprint():
    """Hash the inputs of the build like Get-SourceFingerprint in package.ps1."""
    paths = [ROOT / name for name in ("Cargo.toml", "Cargo.lock",
                                     "rust-toolchain.toml", ".cargo/config.toml")]
    paths.extend((ROOT / "rust").rglob("*"))
    files = {p.relative_to(ROOT).as_posix().replace("/", "\\"): p
             for p in paths if p.is_file()}
    lines = [f"{sha(files[name].read_bytes())}  {name}" for name in sorted(files)]
    return sha("\n".join(lines).encode())


def check_version(name, version, number):
    """Read fixed file type and both version numbers in a Win32 RT_VERSION block."""
    prefix = "VS_VERSION_INFO\0".encode("utf-16-le")
    require(len(version) >= 92 and version[6:6 + len(prefix)] == prefix and
            struct.unpack_from("<HHH", version) == (len(version), 52, 0),
            f"{name} invalid version resource")
    major, minor, patch = map(int, number.split("."))
    hi, lo = major << 16 | minor, patch << 16
    library = name.endswith(".dll")
    fixed = struct.unpack_from("<13I", version, 40)
    require(fixed[:6] == (0xfeef04bd, 0x10000, hi, lo, hi, lo)
            and fixed[9] == (2 if library else 1), f"{name} file type or version mismatch")
    for field in ("RustCapX", name, number, "LegalCopyright", "Copyright (c) 2026 RustCapX contributors"):
        require((field + "\0").encode("utf-16-le") in version, f"{name} missing {field}")
    require("CapFrameX".encode("utf-16-le") not in version,
            f"{name} has the name of the original app in its version resource")


def check_resources(name, payload, pe):
    """Check linked resources, even when an unreachable string also occurs in code.

    Layout per https://learn.microsoft.com/windows/win32/debug/pe-format
    All resources built by build.rs have an integer type, ID and a single language.
    """
    sections, = struct.unpack_from("<H", payload, pe + 6)
    optional, = struct.unpack_from("<H", payload, pe + 20)
    entries = pe + 24 + optional
    rva, size = struct.unpack_from("<II", payload, pe + 24 + 112 + 2 * 8)
    require(rva and size, f"{name} missing resource directory")
    for i in range(sections):
        start, length, raw = struct.unpack_from("<III", payload, entries + i * 40 + 12)
        if start <= rva and rva + size <= start + length:
            offset = raw + rva - start
            directory = payload[offset:offset+size]
            break
    else:
        raise ValueError(f"{name} has no section containing the resource directory")

    def children(offset, nested):
        named, numbered = struct.unpack_from("<HH", directory, offset + 12)
        require(named == 0 and numbered <= 64, f"{name} unexpected resource table")
        result = {}
        for i in range(numbered):
            ident, ptr = struct.unpack_from("<II", directory, offset + 16 + i * 8)
            require(bool(ptr & 0x80000000) == nested and ident not in result,
                    f"{name} invalid resource entry")
            result[ident] = ptr & 0x7fffffff
        return result

    types = children(0, True)

    def read(kind, ident=1):
        require(kind in types, f"{name} missing resource type {kind}")
        ids = children(types[kind], True)
        require(ident in ids, f"{name} missing resource {kind}/{ident}")
        languages = children(ids[ident], False)
        require(len(languages) == 1, f"{name} unexpected resource languages")
        address, count = struct.unpack_from("<II", directory, next(iter(languages.values())))
        require(rva <= address and address + count <= rva + size, f"{name} resource outside table")
        return directory[address-rva:address-rva+count]

    versions = re.findall(r'^version\s*=\s*"([0-9.]+)"',
                          (ROOT / "rust/Cargo.toml").read_text("utf-8"), re.M)
    require(len(versions) == 1, "Cannot identify application version")
    check_version(name, read(16), versions[0])
    if name.endswith(".dll"):
        require(24 not in types or 1 not in children(types[24], True),
                "DLL carries an application manifest")
        return
    manifest = read(24)
    require(manifest == (ROOT / "rust/windows/application.manifest").read_bytes()
            and b'<requestedExecutionLevel level="asInvoker" uiAccess="false"' in manifest,
            f"{name} unexpected application manifest")
    if name == "rustcapx.exe":
        check_embedded_fonts(payload, ROOT)
    group = read(14)
    sizes = (16, 24, 32, 48, 64, 128, 256)
    require(struct.unpack_from("<HHH", group) == (0, 1, len(sizes)), f"{name} invalid icon group")
    for i, expected in enumerate(sizes):
        w, h, bits, length, ident = struct.unpack_from("<BB4xHIH", group, 6 + 14 * i)
        bitmap = read(3, ident)
        require((w or 256) == (h or 256) == expected and bits == 32 and len(bitmap) == length
                and struct.unpack_from("<III", bitmap) == (40, expected, 2 * expected),
                f"{name} invalid {expected}px icon")


def split_signature(name, payload):
    """Return the Authenticode hash of a program and its signature, None for an unsigned one.

    The SHA-256 hash leaves out what signing changes: the checksum, the header entry of the
    certificate table and the table, which has to end the file. A signed and an unsigned copy
    of one build have the same hash. Layout as for check_resources, "The Attribute Certificate
    Table" and appendix A.
    """
    pe, = struct.unpack_from("<I", payload, 0x3C)
    checksum, entry = pe + 24 + 64, pe + 24 + 112 + 4 * 8
    table, size = struct.unpack_from("<II", payload, entry)
    end, signature = len(payload), None
    if table or size:
        require(table > entry and table % 8 == 0 and size > 16 and table + size == end,
                f"{name} has a damaged certificate table")
        length, revision, kind = struct.unpack_from("<IHH", payload, table)
        require((revision, kind) == (0x200, 2) and (length + 7) // 8 * 8 == size,
                f"{name} does not have exactly one PKCS#7 signature")
        end, signature = table, payload[table+8:table+length]
    content = payload[:checksum] + payload[checksum+4:entry] + payload[entry+8:end]
    return sha(content + bytes(-end % 8)), signature


def check_signature_data(name, image, signature):
    """Check what Windows lets pass: another hash algorithm, or data behind the signature."""
    count = max(signature[1] - 0x80, 0)
    length = int.from_bytes(signature[2:2+count], "big") if count else signature[1]
    end = 2 + count + length
    require(signature[0] == 0x30 and end <= len(signature) and not any(signature[end:]),
            f"{name} has other data behind its signature")
    # The hash as an octet string. It is only in a signature that was made for this content.
    require(b"\x04\x20" + bytes.fromhex(image) in signature[:end],
            f"{name} was changed after signing or not signed with SHA-256")


def check_imports(name, payload, pe, *, llvm_mingw):
    """Check the PE32+ DLL descriptors without loading the program or any dependencies."""
    header = pe + 24
    sections, = struct.unpack_from("<H", payload, pe + 6)
    optional, = struct.unpack_from("<H", payload, pe + 20)
    directory = header + 112
    table = header + optional
    require(0 < sections <= 96 and table + sections * 40 <= len(payload) and
            optional >= 112 + 14 * 8 and struct.unpack_from("<I", payload, header + 108)[0] >= 14,
            f"{name} incomplete import headers")
    require(payload[directory + 13 * 8:directory + 14 * 8] == bytes(8),
            f"{name} contains delay-loaded dependencies")

    def resolve(rva, count):
        # Map only file-backed bytes. An import name may be in a different section
        # from its descriptor, and its terminator must be inside that section.
        for index in range(sections):
            start, size, raw = struct.unpack_from("<III", payload, table + index * 40 + 12)
            if start <= rva and rva + count <= start + size and raw + size <= len(payload):
                return raw + rva - start, raw + size
        raise ValueError(f"{name} import outside a file-backed section")

    address, size = struct.unpack_from("<II", payload, directory + 8)
    require(address and 40 <= size <= 256 * 20 and size % 20 == 0,
            f"{name} invalid import directory")
    offset, _ = resolve(address, size)
    stop = offset + size - 20
    require(payload[stop:stop+20] == bytes(20), f"{name} missing import terminator")
    ucrt = False
    for descriptor in range(offset, stop, 20):
        dll, thunk = struct.unpack_from("<II", payload, descriptor + 12)
        require(dll and thunk, f"{name} incomplete import descriptor")
        first, end = resolve(dll, 1)
        last = payload.find(b"\0", first, min(first + 256, end))
        require(last > first, f"{name} unterminated DLL name")
        library = payload[first:last].decode("ascii").lower()
        api_set = re.fullmatch(r"api-ms-win-(?:[a-z0-9]+-)+l\d+-\d+-\d+\.dll", library)
        require(api_set or library.endswith(".dll") and library[:-4] in SYSTEM_DLLS,
                f"{name} imports an unexpected DLL: {library!r}")
        ucrt |= library.startswith("api-ms-win-crt-")
    require(ucrt == llvm_mingw, f"{name} C runtime imports disagree with the build target")


def check_executable(name, payload, signed):
    """Check one program and return its Authenticode hash."""
    require(payload[:2] == b"MZ", f"{name} does not have a DOS header")
    pe, = struct.unpack_from("<I", payload, 0x3C)
    require(payload[pe:pe+6] == b"PE\0\0\x64\x86", f"{name} is not x86-64")
    header = pe + 24
    require(struct.unpack_from("<H", payload, header)[0] == 0x20B, f"{name} is not PE32+")
    subsystem, = struct.unpack_from("<H", payload, header + 68)
    require(subsystem == BINARIES[name], f"{name} subsystem {subsystem}")
    require(payload[header+112+14*8:header+112+15*8] == bytes(8), f"{name} contains CLR code")
    require(b"requireAdministrator" not in payload, f"{name} requests elevation")
    check_resources(name, payload, pe)
    image, signature = split_signature(name, payload)
    if signed:
        require(signature is not None, f"{name} is not signed")
        check_signature_data(name, image, signature)
    else:
        require(signature is None, f"{name} is signed, but the package says it is not")
    return image


def run_powershell(script, *arguments):
    """Run a script of this folder in the PowerShell that is part of Windows."""
    require(sys.platform == "win32", "Only Windows can check this")
    program = Path(os.environ["SystemRoot"], "System32/WindowsPowerShell/v1.0/powershell.exe")
    # PowerShell 7 hands down a module path on which this version finds the wrong modules.
    environment = {k: v for k, v in os.environ.items() if k.upper() != "PSMODULEPATH"}
    return subprocess.run([program, "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass",
                           "-File", script, *arguments],
                          env=environment, capture_output=True, timeout=600)


def check_publisher(programs, publisher):
    """Let Windows check signature, timestamp, certificate chain and revocation."""
    with tempfile.TemporaryDirectory(prefix="rustcapx-", ignore_cleanup_errors=True) as folder:
        for name, payload in programs.items():
            Path(folder, name).write_bytes(payload)
        result = run_powershell(SIGNATURE_CHECK, "-SignedFolder", folder,
                                "-ExpectedThumbprint", publisher)
    require(result.returncode == 0, "Windows does not confirm the publisher: "
            + result.stderr.decode(errors="replace").strip())
    # A script that did not run can end without an error too. Only a line for each program counts.
    lines = [json.loads(line) for line in result.stdout.splitlines()]
    expected = [{"file": name, "sha256": sha(payload), "publisher": publisher}
                for name, payload in programs.items()]
    require(len(lines) == len(expected) and all(item in lines for item in expected),
            "The signature check did not cover every program")


def verify(path, publisher=None):
    """Check a package and return its files by name.

    publisher is the thumbprint that has to have signed the programs. The package is never asked
    for it. None stands for the unsigned preview and refuses a signed package.
    """
    folder = path.stem
    if publisher is None:
        require(folder.endswith("-x64-unsigned-preview"), "This is not an unsigned preview. "
                "To check a signed one, name its publisher with --publisher-thumbprint")
    else:
        publisher = thumbprint(publisher)
        require(folder.endswith("-x64-signed-preview"), "This is not a signed preview, "
                "and naming a publisher rules out the unsigned mode")
    # The receipt and every subsequent check must describe one bounded snapshot.
    limit = 256 * 1024**2
    size = path.stat().st_size
    require(0 < size < limit, "Unexpected ZIP size")
    with path.open("rb") as stream:
        raw = stream.read(size + 1)
    require(len(raw) == size, "ZIP size changed during verification")
    sidecar = Path(f"{path}.sha256").read_text("utf-8").strip()
    require(sidecar == f"{sha(raw)}  {path.name}", "ZIP sidecar mismatch")
    with zipfile.ZipFile(io.BytesIO(raw)) as archive:
        expected = {f"{folder}/{name}" for name in FILES}
        require(len(archive.infolist()) == len(expected) and set(archive.namelist()) == expected,
                "Missing, duplicate or unexpected files")
        require(sum(e.file_size for e in archive.infolist()) < limit, "Unexpected ZIP size")
        data = {name: archive.read(f"{folder}/{name}") for name in FILES}
    manifest = data["SHA256SUMS.txt"].decode("utf-8").splitlines()
    hashes = [f"{sha(data[name])}  {name}" for name in sorted(FILES - {"SHA256SUMS.txt"})]
    require(manifest == hashes, "A file does not match SHA256SUMS.txt")
    for name, original in DOCUMENTS.items():
        require(data[name] == original.read_bytes(), f"{name} differs from the source copy")
    check_notice_sources(data["Cargo.lock"].decode())
    images = {name: check_executable(name, data[name], publisher is not None) for name in BINARIES}
    metadata = data["BUILD-INFO.txt"].decode("utf-8").splitlines()
    llvm_mingw = uses_llvm_mingw(metadata)
    for name in BINARIES:
        pe, = struct.unpack_from("<I", data[name], 0x3C)
        check_imports(name, data[name], pe, llvm_mingw=llvm_mingw)
    require(f"Authenticode publisher: {publisher or 'none'}" in metadata,
            "BUILD-INFO.txt names another publisher")
    require(all(f"{image}  {name}" in metadata for name, image in images.items()),
            "A program is not the one that BUILD-INFO.txt describes")
    if publisher is not None:
        check_publisher({name: data[name] for name in BINARIES}, publisher)
    require(f"Source fingerprint: {source_fingerprint()}" in metadata,
            "Current source tree differs from the package")
    inventory = list(csv.DictReader(io.StringIO(data["DEPENDENCIES.tsv"].decode("utf-8")),
                                    delimiter="\t"))
    require(inventory and all(row["license"] and row["license files"] for row in inventory),
            "Check the dependency license inventory")
    notices = data["THIRD-PARTY-LICENSES.txt"].decode("utf-8").replace("\r\n", "\n")
    check_project_notices(data["LICENSE"], notices, ROOT)
    font_license = (ROOT / "rust/fonts/OFL-HostGrotesk.txt").read_text("utf-8").strip()
    require(font_license and font_license in notices,
            "Missing Host Grotesk font license")
    require(f"{MISSING}\nnone\n" in notices,
            "Missing supplemental notices")
    check_asset_inventory(inventory, notices, data["rustcapx.exe"], llvm_mingw=llvm_mingw)
    print(f"Verified {len(FILES)} files, {len(inventory)} dependency entries and source fingerprint")
    print("The programs are unsigned" if publisher is None else
          f"The programs are signed and timestamped by {publisher}")
    print(sidecar)
    return data


def smoke(path, data):
    stage = path.parent / path.stem
    require(stage.resolve().is_relative_to((ROOT / "target/portable").resolve()),
            "Smoke tests only run binaries staged under this checkout's target/portable")
    for name in BINARIES:
        program = stage / name
        require(program.resolve().parent == stage.resolve() and program.read_bytes() == data[name],
                f"Staged program differs from ZIP: {name}")
    smoke_programs(stage)


def smoke_programs(stage):
    """Only called for the verified staging directory or an explicit local CI build."""
    def run(name, *args, stdin=b""):
        return subprocess.run([stage / name, *args], cwd=stage, input=stdin, capture_output=True,
                              check=True, timeout=30).stdout

    print(run("rustcapx-cli.exe", "--version").decode().strip())
    recording = FIXTURES / "SyntheticPresentMon.csv"
    result = json.loads(run("rustcapx-cli.exe", "analyze", recording, "--pacing", "120", "--json"))
    first, = result["runs"]
    require(first["metrics"]["valid"] == first["pacing"]["valid"] == 1024, "Unexpected CLI data")
    calls = [
        ("tools/list", {}),
        ("tools/call", {"name": "rustcapx_analyze_run", "arguments": {"session": 1, "run": 1}}),
        ("tools/call", {"name": "rustcapx_analyze_run", "arguments": {"session": 1, "path": "x"}}),
        # The former name of the tool. A client that still uses it has to get the same answer.
        ("tools/call", {"name": "cfx_analyze_run", "arguments": {"session": 1, "run": 1}}),
    ]
    requests = []
    for i, (method, params) in enumerate(calls):
        params["_meta"] = {"io.modelcontextprotocol/protocolVersion": "2026-07-28",
                           "io.modelcontextprotocol/clientCapabilities": {}}
        requests.append(json.dumps({"jsonrpc": "2.0", "id": i+1, "method": method, "params": params}))
    raw = run("rustcapx-mcp.exe", recording, stdin=("\n".join(requests) + "\n").encode())
    require(recording.name.encode() not in raw and b"Pace.exe" not in raw, "MCP leaked labels")
    # A refused request has no result.
    listing, stats, invalid, former = [json.loads(line).get("result") for line in raw.splitlines()]
    recorded = {
        "list_sessions", "analyze_run", "frame_samples", "compare_runs", "sensor_summary",
        "stutters", "freezes", "low_fps_windows", "run_consistency", "regressions",
        "sensor_timeline", "frame_delivery", "latency_coverage", "diagnostics", "insights",
    }
    require(len(listing["tools"]) == len(recorded)
            and {tool["name"] for tool in listing["tools"]} == {"rustcapx_" + name for name in recorded},
            "Unexpected default MCP tools")
    require(stats["structuredContent"]["statistics"]["valid"] == 1024 and invalid["isError"],
            "Unexpected result or unapproved path accepted")
    require(former == stats, "MCP does not accept the former name of a tool")
    print("CLI and read-only MCP smoke tests passed")


def main(arguments=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=Path)
    parser.add_argument("--publisher-thumbprint", metavar="SHA1", type=thumbprint,
                        help="Accept only programs signed with the certificate that has this "
                             "thumbprint. Take it from the publisher, not from the package")
    parser.add_argument("--smoke", action="store_true",
                        help="Run this checkout's trusted staged CLI and MCP binaries")
    args = parser.parse_args(arguments)
    package = args.package.resolve()
    contents = verify(package, args.publisher_thumbprint)
    if args.smoke:
        smoke(package, contents)


if __name__ == "__main__":
    main()

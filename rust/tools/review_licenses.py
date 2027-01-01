"""Review a verified RustCapX Windows ZIP or audit the reviewed notices against cached crates.

Use verify_package.py separately for executable, source and publisher checks.
This reads the ZIP, its .sha256 and local reference files. It never extracts,
runs programs, contacts a publisher or grants redistribution approval.
"""
import argparse
from collections import Counter
import io
import json
from pathlib import Path
import re
import sys
import tarfile
import tomllib
import zipfile
import zlib

sys.dont_write_bytecode = True
from verify_package import (EFRAME_CHANGE, EGUI_FONTS, FILES, FONT_CRATE, MISSING, REGISTRY_CRATE,
                            REGISTRY_NOTICES, ROOT, check_asset_notices, check_embedded_fonts,
                            check_llvm_mingw_notice, check_project_notices, check_reviewed_inventory, notice_blocks,
                            require, sha, supplements_for, uses_llvm_mingw, windows_inventory)

HEADER = "name\tversion\tused in\tlicense\trepository\tlicense files"
HOST = "Host Grotesk 1.003, static text and semibold instances"
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"

# Check every declared alternative even when the build selects just one.
MARKERS = {
    "0BSD": ("permission to use, copy, modify, and/or distribute", "warranties"),
    "Apache-2.0": ("apache license version 2.0", "end of terms and conditions"),
    "BSD-2-Clause": ("redistribution and use in source and binary forms", "possibility of such damage"),
    "BSD-3-Clause": ("redistribution and use in source and binary forms", "endorse or promote"),
    "BSL-1.0": ("boost software license", "in the software"),
    "ISC": ("permission to use, copy, modify, and/or distribute", "the above copyright notice"),
    "MIT": ("permission is hereby granted, free of charge", "the above copyright notice and this permission notice",
            "other dealings in the software"),
    "Unicode-3.0": ("unicode license v3", "unicode, inc."),
    "Unlicense": ("this is free and unencumbered software", "unlicense.org"),
    "Zlib": ("the origin of this software must not be misrepresented", "this notice may not be removed"),
}
COMBINED = {
    "dpi": "Apache-2.0 AND MIT",
    "encoding_rs": "(Apache-2.0 OR MIT) AND BSD-3-Clause",
    "unicode-ident": "(MIT OR Apache-2.0) AND Unicode-3.0",
    "epaint_default_fonts": "(MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0",
}


def read_package(path):
    """Bind the report and both sets of hashes to a single read of the archive."""
    match = re.fullmatch(r"rustcapx-(\d+\.\d+\.\d+)-x64-(unsigned|signed)-preview\.zip", path.name)
    require(match, "Expected a portable RustCapX x64 preview ZIP")
    limit = 256 * 1024**2
    require(path.stat().st_size < limit, "Unexpected ZIP size")
    raw = path.read_bytes()
    digest = sha(raw)
    require(Path(f"{path}.sha256").read_text("utf-8").strip() == f"{digest}  {path.name}",
            "ZIP sidecar mismatch")
    with zipfile.ZipFile(io.BytesIO(raw)) as archive:
        names = {f"{path.stem}/{name}" for name in FILES}
        require(len(archive.infolist()) == len(names) and set(archive.namelist()) == names,
                "Missing, duplicate or unexpected ZIP entries")
        require(sum(item.file_size for item in archive.infolist()) < limit, "Unexpected ZIP size")
        files = {name: archive.read(f"{path.stem}/{name}") for name in FILES}
    hashes = [f"{sha(files[name])}  {name}" for name in sorted(FILES - {"SHA256SUMS.txt"})]
    require(files["SHA256SUMS.txt"].decode().splitlines() == hashes, "SHA256SUMS.txt mismatch")
    for name in ("LICENSE", "Cargo.lock"):
        require(files[name] == (ROOT / name).read_bytes(), f"{name} differs from the checkout")
    return files, digest, *match.groups()


def notice_index(text, version, *, llvm_mingw=False):
    """Each block has one or more 'crate version, file or URL' labels sharing a body."""
    if llvm_mingw:
        check_llvm_mingw_notice(text, ROOT)
    sections = text.replace("\r\n", "\n").split("\n\n" + "=" * 100 + "\n")
    require(len(sections) >= 3 and sections[0].startswith(f"Third-party licenses of RustCapX {version}\n"),
            "Invalid third-party notice header")
    require(EFRAME_CHANGE in sections[0].splitlines(), "Missing eframe change notice")
    require(sections[0].partition(MISSING + "\n")[2] == "none",
            "Review the missing-text list in THIRD-PARTY-LICENSES.txt")
    font = (ROOT / "rust/fonts/OFL-HostGrotesk.txt").read_text("utf-8").strip()
    require(font and sections[1] == f"{HOST}\n\n{font}", "Missing or changed Host Grotesk notice")
    return notice_blocks(sections[2:])


def check_terms(name, label, expression, texts):
    """Recognize only the simple alternatives and four combined expressions above."""
    if name in ("epaint_default_fonts", "khronos_api"):
        check_asset_notices(label, texts)
    if name in COMBINED:
        require(expression == COMBINED[name], f"{label} expected {COMBINED[name]}, got {expression}")
        if name == "epaint_default_fonts":
            # The crate's own MIT notice cannot stand in for either MIT font notice.
            expression = "MIT OR Apache-2.0"
        expression = expression.replace("(", "").replace(")", "")
    else:
        require(" AND " not in expression, f"{label} needs review of combined terms {expression!r}")
    # Cargo also used '/' for alternatives in older manifests.
    bodies = [" ".join(body.lower().split()) for path, body in texts.items()
              if re.fullmatch(r"(licen[cs]e|copying|unlicense)[^/#]*", path, re.I) or path.startswith("repo/")]
    require(bodies, f"{label} lacks a crate-level license")
    for term in re.split(r" AND | OR |/", expression):
        require(term in MARKERS, f"{label} needs review of license expression {expression!r}")
        require(any(all(marker in body for marker in MARKERS[term]) for body in bodies),
                f"{label} lacks recognizable {term} text")


def check_attribution(notices):
    """Identify leads to inspect. Credits can also be elsewhere in the sources."""
    leads = []
    for label, body in notices.items():
        text = " ".join(body.lower().split())
        if all(marker in text for marker in MARKERS["MIT"]):
            if not re.search(r"^\s*(?:©|copyright\s+(?!notice))", body, re.I | re.M):
                leads.append(label)
    return sorted(leads)


def check_selections(reviewed, notices):
    """Validate one selection per AND group in the expressions accepted by check_terms."""
    evidence = {}
    for label, pin in reviewed.items():
        groups = pin["license"].split(" AND ")
        selected = pin["selected"].split(" AND ")
        require(len(groups) == len(selected) and all(
            choice in re.split(r" OR |/", group.strip("()")) for choice, group in zip(selected, groups)
        ), f"Review license selection for {label}")
        for path, source in pin.get("mit_evidence", {}).items():
            require(source in pin["files"] and source != path, f"Missing attribution evidence for {label}, {path}")
            if source.startswith("Cargo.toml#"):
                metadata = tomllib.loads(notices[f"{label}, {source}"])
                require(metadata.get("authors"), f"Missing package author metadata for {label}")
            elif source.startswith("Cargo.toml.orig#"):
                package = tomllib.loads(notices[f"{label}, {source}"])["package"]
                require(f"{package['name']} {package['version']}" == label and "authors" not in package
                        and pin["selected"] == "Apache-2.0", f"Check unattributed package for {label}")
            else:
                require(label == "cfg_aliases 0.2.2" and source == "component/tectonic-NOTICE.txt",
                        f"Unreviewed attribution evidence for {label}")
            evidence[f"{label}, {path}"] = source
    leads = set(check_attribution(notices))
    require(leads == evidence.keys(), f"Review MIT attribution for {sorted(leads ^ evidence.keys())}")


def check_inventory(tsv, lock, version, notices, *, llvm_mingw=False):
    packages = tomllib.loads(lock)["package"]
    locked = {f"{p['name']} {p['version']}": p["checksum"] for p in packages if p.get("source") == REGISTRY
              and re.fullmatch("[a-f0-9]{64}", p.get("checksum", ""))}
    app = next((p for p in packages if p["name"] == "rustcapx" and p["version"] == version), None)
    require(app, "RustCapX version differs from Cargo.lock")
    lines = tsv.splitlines()
    require(lines and lines[0] == HEADER and len(lines) > 1, "Invalid DEPENDENCIES.tsv header or no rows")
    rows = {}
    inventory = []
    for number, line in enumerate(lines[1:], 2):
        fields = line.split("\t")
        require(len(fields) == 6 and all(f.strip() == f and f for f in fields),
                f"Missing or malformed field in DEPENDENCIES.tsv line {number}")
        name, release, role, expression, repository, _ = fields
        label = f"{name} {release}"
        require(label in locked, f"{label} is not locked from crates.io")
        require(label not in rows, f"Duplicate dependency {label}")
        require(role in ("programs", "build only"), f"Invalid role for {label}")
        require(re.fullmatch(r"https?://\S+", repository), f"Check repository for {label}")
        rows[label] = role, expression
        inventory.append(dict(zip(HEADER.split("\t"), fields)))
    # The lockfile also includes dependencies for other targets and features.
    # This desktop build uses all of rustcapx's current direct dependencies.
    programs = {label for label, (role, _) in rows.items() if role == "programs"}
    for dep in app["dependencies"]:
        require(any(dep in (label, label.split()[0]) for label in programs),
                f"Missing direct program dependency {dep}")
    require(FONT_CRATE in programs, "Review the bundled egui fonts and their version")
    if any(label.startswith(("glutin_egl_sys ", "glutin_wgl_sys ")) for label in rows):
        require(REGISTRY_CRATE in rows and rows[REGISTRY_CRATE] == ("build only", "Apache-2.0"),
                "Review the Khronos registries used for generated bindings")
    reviewed = check_reviewed_inventory(inventory, notices, ROOT, check_terms, llvm_mingw=llvm_mingw)
    for label, pin in reviewed.items():
        require(pin["checksum"] == locked[label], f"Changed crate checksum for {label}")
    check_selections(reviewed, notices)
    return reviewed


def crate_files(archive, ident, checksum, paths):
    """Read only needed members from one exact locked .crate, without extracting any paths."""
    raw = archive.read_bytes()
    require(sha(raw) == checksum, f"Changed crate archive for {ident}")
    files = {}
    with tarfile.open(fileobj=io.BytesIO(raw), mode="r|gz") as package:
        for item in package:
            if not item.isfile():
                continue
            prefix, _, path = item.name.partition("/")
            require(prefix == ident, f"Unexpected crate directory in {archive}")
            if path in paths:
                require(path not in files, f"Duplicate file in {ident}: {path}")
                files[path] = package.extractfile(item).read()
            elif not path.startswith(("tests/", "examples/", "benches/")) and not path.endswith(".rs"):
                require(not re.search(r"(^|/)(licen[cs]e|copying|copyright|notice|unlicense)[^/]*$|^fonts/.+\.txt$",
                                      path, re.I), f"Unreviewed notice in {ident}: {path}")
    require(paths == files.keys(), f"Missing files in {ident}: {sorted(paths - files.keys())}")
    return files


FONT_HEADERS = {
    "fonts/OFL.txt": ("Noto Emoji (NotoEmoji-Regular.ttf, Version 1.05 uh)\n"
                      "Copyright 2013 Google Inc. All Rights Reserved.\nNoto is a trademark of Google Inc."),
    "fonts/UFL.txt": ("Ubuntu Light (Ubuntu-Light.ttf, 0.83)\n"
                      "Copyright 2011 Canonical Ltd.  Licensed under the Ubuntu Font Licence 1.0\n"
                      "Ubuntu and Canonical are registered trademarks of Canonical Ltd."),
}


def crate_notice(label, path, files):
    name, _, span = path.partition("#")
    text = files[name].decode("utf-8-sig").replace("\r\n", "\n")
    if span:
        match = re.fullmatch(r"L(\d+)-L(\d+)", span)
        require(match, f"Invalid source range for {label}, {path}")
        first, last = map(int, match.groups())
        lines = text.splitlines()
        require(1 <= first <= last <= len(lines), f"Invalid source range for {label}, {path}")
        text = "\n".join(lines[first-1:last])
    elif label == REGISTRY_CRATE and path in REGISTRY_NOTICES:
        match = re.search(r"Copyright \(c\).*?(?=\n\s*--[>-])", text, re.S)
        require(match, f"Missing registry notice in {path}")
        text = match.group()
    elif label == FONT_CRATE and path in FONT_HEADERS:
        text = FONT_HEADERS[path] + "\n\n" + text.strip()
    return text.strip()


def audit_cache(cache, *, llvm_mingw=False):
    """Recheck the baseline without a ZIP, compiler, unpacked registry or live network."""
    folder = ROOT / "rust/notices"
    manifest = json.loads((folder / "manifest.json").read_text("utf-8"))
    reviewed = windows_inventory(ROOT, llvm_mingw=llvm_mingw)
    lock = (ROOT / "Cargo.lock").read_text("utf-8")
    packages = tomllib.loads(lock)["package"]
    versions = [p["version"] for p in packages if p["name"] == "rustcapx"]
    require(len(versions) == 1, "Check the RustCapX lockfile version")
    inventory, notices = [HEADER], {}
    for label, pin in reviewed.items():
        name, version = label.split()
        ident = name + "-" + version
        supplements = supplements_for(label, manifest)
        inputs = {path.partition("#")[0] for path in pin["files"] if path not in supplements}
        inputs.add("Cargo.toml")
        if any("evidence" not in item for item in supplements.values()):
            inputs.add(".cargo_vcs_info.json")
        if label == FONT_CRATE:
            inputs.update("fonts/" + font for font in EGUI_FONTS)
        files = crate_files(cache / (ident + ".crate"), ident, pin["checksum"], inputs)
        metadata = tomllib.loads(files["Cargo.toml"].decode())["package"]
        require((metadata["name"], metadata["version"]) == (name, version), f"Wrong crate identity for {label}")
        if label == FONT_CRATE:
            for font, (_, _, digest) in EGUI_FONTS.items():
                require(sha(files["fonts/" + font]) == digest, f"Changed bundled font {font}")
        for path in pin["files"]:
            if path in supplements:
                item = supplements[path]
                if "evidence" not in item:
                    revision = json.loads(files[".cargo_vcs_info.json"])["git"]["sha1"]
                    require(revision == item["revision"], f"Changed workspace revision for {label}")
                key = item["source"]
                text = (folder / item["file"]).read_text("utf-8").strip()
            else:
                key = path
                text = crate_notice(label, path, files)
            notices[f"{label}, {key}"] = text
        inventory.append("\t".join((name, version, pin["role"], metadata["license"],
                                    metadata["repository"], " ".join(pin["files"]))))
    check_inventory("\n".join(inventory), lock, versions[0], notices, llvm_mingw=llvm_mingw)
    print(f"Checked {len(reviewed)} locked crate archives, {len(notices)} notice labels, "
          f"{len(check_attribution(notices))} MIT attribution records and four crate fonts.")
    print("This checks the reviewed inputs only. Review the actual ZIP separately.")


def review(path):
    files, digest, version, kind = read_package(path)
    info = files["BUILD-INFO.txt"].decode().splitlines()
    require(info and info[0] == f"RustCapX {version}, {kind} preview", "Unexpected build identity")
    llvm_mingw = uses_llvm_mingw(info)
    require(EFRAME_CHANGE in info, "Missing eframe change notice in BUILD-INFO.txt")
    native = [line for line in info if line.startswith("Other C libraries linked statically:")]
    require(native == ["Other C libraries linked statically: none"], f"Review static libraries {native}")
    standard = files["RUST-STD-COPYRIGHT.html"].decode()
    require(all(s in standard for s in ("Rust Standard Library", "Apache License, Version 2.0", "MIT",
                                        "Out-of-tree dependencies", "</html>")),
            "Check the Rust standard library notice")
    text = files["THIRD-PARTY-LICENSES.txt"].decode()
    check_project_notices(files["LICENSE"], text, ROOT)
    notices = notice_index(text, version, llvm_mingw=llvm_mingw)
    reviewed = check_inventory(files["DEPENDENCIES.tsv"].decode(), files["Cargo.lock"].decode(),
                               version, notices, llvm_mingw=llvm_mingw)
    rows = {label: (p["role"], p["license"]) for label, p in reviewed.items()}
    check_embedded_fonts(files["rustcapx.exe"], ROOT)
    print(f"{path.name}  SHA-256 {digest}")
    programs = sum(role == "programs" for role, _ in rows.values())
    print(f"Checked {len(rows)} crates ({programs} programs, {len(rows) - programs} build only), "
          f"{len(notices)} notice labels, six embedded fonts and Rust library notice markers.")
    print("Checked Noto Emoji and Ubuntu Light credits with their font licenses.")
    if REGISTRY_CRATE in rows:
        print("Checked the EGL and WGL registry notices for generated Windows bindings.")
    counts = Counter(rows.values())
    print("Programs  Build only  Declared license -> Selected for this build")
    for expression in sorted({expression for _, expression in rows.values()}):
        choices = sorted({p["selected"] for p in reviewed.values() if p["license"] == expression})
        print(f"{counts['programs', expression]:8d}  {counts['build only', expression]:10d}  "
              f"{expression} -> {', '.join(choices)}")
    for label, (role, expression) in sorted(rows.items()):
        if " AND " in expression:
            print(f"Review all parts of {label} ({role}): {expression}")
    print(f"Checked evidence for {len(check_attribution(notices))} MIT texts without a copyright line.")
    print("Package authors are not necessarily copyright holders. See rust/notices/windows.json for selections.")
    if llvm_mingw:
        print("Checked the LLVM-MinGW notice and the import library selection in rust/notices/gnullvm.json.")
    print("Redistribution remains open. Review font naming, license choices, generated code,")
    print("the LLVM-MinGW runtime and branding." if llvm_mingw else "the Visual Studio static runtime and branding.")
    print("Review source fixtures and recording privacy separately (rust/REDISTRIBUTION.md).")
    print("This offline review does not verify signatures or establish permission to distribute.")


def main(arguments=None):
    parser = argparse.ArgumentParser(description=__doc__)
    inputs = parser.add_mutually_exclusive_group(required=True)
    inputs.add_argument("package", type=Path, nargs="?")
    inputs.add_argument("--cache", type=Path, help="Directory containing the locked .crate archives")
    parser.add_argument("--llvm-mingw", action="store_true",
                        help="With --cache, check the GNU/LLVM inventory instead of MSVC. ZIPs select their own target.")
    args = parser.parse_args(arguments)
    if args.llvm_mingw and not args.cache:
        parser.error("--llvm-mingw is only for --cache")
    try:
        if args.cache:
            audit_cache(args.cache, llvm_mingw=args.llvm_mingw)
        else:
            review(args.package)
    except (OSError, ValueError, KeyError, RuntimeError, tarfile.TarError, zipfile.BadZipFile, zlib.error) as error:
        print(f"License review failed: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())

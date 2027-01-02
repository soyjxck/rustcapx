"""Review a verified RustCapX Windows ZIP, audit the reviewed notices against Cargo's caches or list
the packages that still need a review.

Use verify_package.py separately for executable, source and publisher checks.
This reads the ZIP, its .sha256 and local reference files. It never extracts,
contacts a publisher or grants redistribution approval. Git reads the locked commits in
Cargo's clones. Only --pending runs Cargo, offline, to ask what it compiles.
"""
import argparse
from collections import Counter, namedtuple
import functools
import io
import json
import os
from pathlib import Path
import posixpath
import re
import subprocess
import sys
import tarfile
import tomllib
import zipfile
import zlib

sys.dont_write_bytecode = True
from check_public_history import Rejected, git, objects
from source_bundle import CRATES_IO as REGISTRY, is_text
from verify_package import (EGUI_FONTS, FILES, FONT_CRATE, MISSING, REGISTRY_CRATE,
                            REGISTRY_NOTICES, ROOT, check_asset_notices, check_embedded_fonts,
                            check_llvm_mingw_notice, check_notice_sources, check_project_notices,
                            check_reviewed_inventory, notice_blocks, notice_label, require, sha, supplements_for,
                            uses_llvm_mingw, windows_inventory)

TRIPLE = "x86_64-pc-windows-msvc"
HEADER = "name\tversion\tused in\tlicense\trepository\tlicense files"
SOURCE_HEADER = HEADER + "\tsource"
HOST = "Host Grotesk 1.003, static text and semibold instances"
# The file names that Get-LicenseFiles in package.ps1 collects.
NOTICE = re.compile(r"(^|/)(licen[cs]e|copying|copyright|notice|unlicense)[^/]*$|^fonts/.+\.txt$", re.I)
# Cargo also used '/' for alternatives in older manifests, with or without spaces.
ALTERNATIVE = re.compile(r" OR |\s*/\s*")
COPYRIGHT = re.compile(r"copyright\s+(?:\(c\)|©|\d{4})|(?:\(c\)|©)\s*\d{4}", re.I)
# Comments that may name another work. A person has to read them.
CREDIT = re.compile(COPYRIGHT.pattern + r"|licensed under|spdx-license|"
                    r"\b(?:adapted|ported|copied|borrowed|translated|taken) from\b|"
                    r"\b(?:based on|derived from|inspired by)\b.*https?://", re.I)

# Check every declared alternative even when the build selects just one.
MARKERS = {
    "0BSD": ("permission to use, copy, modify, and/or distribute", "warranties"),
    "Apache-2.0": ("apache license version 2.0", "end of terms and conditions"),
    "BSD-2-Clause": ("redistribution and use in source and binary forms", "possibility of such damage"),
    "BSD-3-Clause": ("redistribution and use in source and binary forms", "endorse or promote"),
    "BSL-1.0": ("boost software license", "in the software"),
    "CC0-1.0": ("cc0 1.0 universal", "statement of purpose"),
    "ISC": ("permission to use, copy, modify, and/or distribute", "the above copyright notice"),
    "MIT": ("permission is hereby granted, free of charge", "the above copyright notice and this permission notice",
            "other dealings in the software"),
    "MIT-0": ("mit no attribution", "permission is hereby granted, free of charge"),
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
    require(sections[0].partition(MISSING + "\n")[2] == "none",
            "Review the missing-text list in THIRD-PARTY-LICENSES.txt")
    font = (ROOT / "rust/fonts/OFL-HostGrotesk.txt").read_text("utf-8").strip()
    require(font and sections[1] == f"{HOST}\n\n{font}", "Missing or changed Host Grotesk notice")
    return notice_blocks(sections[2:])


def check_terms(name, label, expression, texts, no_text=()):
    """Recognize only the simple alternatives and four combined expressions above.

    no_text names the alternatives whose text the package does not carry, as recorded in its review.
    """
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
    bodies = [" ".join(body.lower().split()) for path, body in texts.items()
              if re.fullmatch(r"(licen[cs]e|copying|unlicense)[^/#]*", path, re.I) or path.startswith("repo/")]
    require(bodies, f"{label} lacks a crate-level license")
    terms = [term for group in expression.split(" AND ") for term in ALTERNATIVE.split(group)]
    require(set(no_text) <= set(terms), f"Check the missing license texts recorded for {label}")
    for term in terms:
        require(term in MARKERS, f"{label} needs review of license expression {expression!r}")
        found = any(all(marker in body for marker in MARKERS[term]) for body in bodies)
        require(found != (term in no_text),
                f"{label} lacks recognizable {term} text" if not found else
                f"{label} does carry the {term} text that its review calls missing")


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
    manifest = json.loads((ROOT / "rust/notices/manifest.json").read_text("utf-8"))
    for label, pin in reviewed.items():
        groups = pin["license"].split(" AND ")
        selected = pin["selected"].split(" AND ")
        require(len(groups) == len(selected) and all(
            choice in ALTERNATIVE.split(group.strip("()")) for choice, group in zip(selected, groups)
        ), f"Review license selection for {label}")
        require(not set(selected) & set(pin.get("no_text", ())), f"{label} needs the text of its selected license")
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
            # A supplemental license carries its pinned URL as the label in the ZIP.
            supplement = supplements_for(label, manifest).get(path)
            key = supplement["source"] if supplement else path
            evidence[f"{label}, {key}"] = source
    leads = set(check_attribution(notices))
    require(leads == evidence.keys(), f"Review MIT attribution for {sorted(leads ^ evidence.keys())}")


def inventory_rows(tsv, packages):
    """Bind each TSV row to its exact locked source before looking up any notice."""
    locked = {}
    git = False
    for package in packages:
        if "source" not in package:
            continue
        label = notice_label(package)
        require(label not in locked, f"Duplicate lockfile identity {label}")
        if package["source"] == REGISTRY:
            require(re.fullmatch("[a-f0-9]{64}", package.get("checksum", "")),
                    f"Missing registry checksum for {label}")
        else:
            require("checksum" not in package, f"Unexpected Git checksum for {label}")
            git = True
        locked[label] = package
    lines = tsv.splitlines()
    require(len(lines) > 1 and (lines[0] == SOURCE_HEADER or (not git and lines[0] == HEADER)),
            "Invalid DEPENDENCIES.tsv header or no rows")
    columns = lines[0].split("\t")
    inventory = {}
    for number, line in enumerate(lines[1:], 2):
        fields = line.split("\t")
        require(len(fields) == len(columns) and all(
            f.strip() == f and (f or column == "repository") for column, f in zip(columns, fields)),
                f"Missing or malformed field in DEPENDENCIES.tsv line {number}")
        row = dict(zip(columns, fields))
        label = notice_label(row)
        require(label in locked, f"{label} is not locked from this source")
        require(label not in inventory, f"Duplicate dependency {label}")
        require(row["used in"] in ("programs", "build only"), f"Invalid role for {label}")
        # Empty if the package names none. Its review has to say the same.
        require(re.fullmatch(r"(https?://\S+)?", row["repository"]), f"Check repository for {label}")
        inventory[label] = row
    return inventory, locked


def check_inventory(tsv, lock, version, notices, *, llvm_mingw=False):
    packages = check_notice_sources(lock)
    app = next((p for p in packages if p["name"] == "rustcapx" and p["version"] == version), None)
    require(app, "RustCapX version differs from Cargo.lock")
    inventory, locked = inventory_rows(tsv, packages)
    # The lockfile also includes dependencies for other targets and features.
    # This desktop build uses all of rustcapx's current direct dependencies.
    programs = {label for label, row in inventory.items() if row["used in"] == "programs"}
    for dep in app["dependencies"]:
        require(any(dep in (label, label.split()[0]) for label in programs),
                f"Missing direct program dependency {dep}")
    require(FONT_CRATE in programs, "Review the bundled egui fonts and their version")
    if any(label.startswith(("glutin_egl_sys ", "glutin_wgl_sys ")) for label in inventory):
        require(REGISTRY_CRATE in inventory and inventory[REGISTRY_CRATE]["used in"] == "build only"
                and inventory[REGISTRY_CRATE]["license"] == "Apache-2.0",
                "Review the Khronos registries used for generated bindings")
    reviewed = check_reviewed_inventory(inventory.values(), notices, ROOT, check_terms, llvm_mingw=llvm_mingw)
    for label, pin in reviewed.items():
        if locked[label]["source"] == REGISTRY:
            require(pin["checksum"] == locked[label]["checksum"], f"Changed crate checksum for {label}")
        else:
            require(pin["source"] == locked[label]["source"], f"Changed Git source for {label}")
    check_selections(reviewed, notices)
    return reviewed


# What a locked package was published with: its files by path, the [package] table with inherited
# fields, the commit and the notices at the root of a workspace in Git.
Published = namedtuple("Published", "files metadata revision root")


def is_notice(path):
    return not path.startswith(("tests/", "examples/", "benches/")) and not path.endswith(".rs") \
        and NOTICE.search(path) is not None


def crate_contents(archive, ident, checksum):
    """Read one exact locked .crate in memory, without extracting any paths."""
    raw = archive.read_bytes()
    require(sha(raw) == checksum, f"Changed crate archive for {ident}")
    files = {}
    with tarfile.open(fileobj=io.BytesIO(raw), mode="r|gz") as package:
        for item in package:
            if not item.isfile():
                continue
            prefix, _, path = item.name.partition("/")
            require(prefix == ident, f"Unexpected crate directory in {archive}")
            require(path not in files, f"Duplicate file in {ident}: {path}")
            files[path] = package.extractfile(item).read()
    return files


def reviewed_files(ident, files, paths):
    """Only the needed files. Every other notice of the package has to be reviewed first."""
    for path in files.keys() - paths:
        require(not is_notice(path), f"Unreviewed notice in {ident}: {path}")
    require(paths <= files.keys(), f"Missing files in {ident}: {sorted(paths - files.keys())}")
    return {path: files[path] for path in paths}


def crate_files(archive, ident, checksum, paths):
    return reviewed_files(ident, crate_contents(archive, ident, checksum), paths)


@functools.lru_cache(maxsize=None)
def git_tree(clones, source):
    """Cargo's clone of a locked Git source and all files of the commit as {path: (mode, blob)}."""
    url, _, revision = source.removeprefix("git+").partition("#")
    name = url.partition("?")[0].rstrip("/").rpartition("/")[2].removesuffix(".git")
    for clone in sorted(clones.glob(f"{name}-*")):
        try:
            records = git(clone, "ls-tree", "-rz", "--full-tree", revision)
        except Rejected:  # A clone of another repository with this name.
            continue
        fields = [record.split(b"\t", 1) for record in records.removesuffix(b"\0").split(b"\0")]
        return clone, {path.decode(): (mode, oid) for entry, path in fields for mode, _, oid in [entry.split()]}
    raise ValueError(f"{source} is not in {clones}. Run cargo fetch --locked first")


def git_contents(clones, package):
    """Read one package of a Git source at its locked commit, which covers the contents like a checksum.

    Git stores the licenses of a workspace as links to its root. On Windows, Cargo's checkout has text
    files with the path instead. Here a link stands for the file it leads to.
    """
    clone, tree = git_tree(clones, package["source"])

    def read(ids):
        return {oid: body for oid, _, body in objects(clone, ids)}

    links = read({oid for mode, oid in tree.values() if mode == b"120000"})

    def blob(path):
        for _ in range(8):
            require(path in tree, f"A link of {package['name']} leads to a missing file: {path}")
            mode, oid = tree[path]
            if mode != b"120000":
                return oid
            path = posixpath.normpath(posixpath.join(posixpath.dirname(path), links[oid].decode()))
        raise ValueError(f"Too many links for {path}")

    manifests = {posixpath.dirname(path): oid for path, (_, oid) in tree.items()
                 if posixpath.basename(path) == "Cargo.toml"}
    bodies = read(set(manifests.values()))
    tables = {folder: tomllib.loads(bodies[oid].decode()) for folder, oid in manifests.items()}
    folders = [folder for folder, table in tables.items() if table.get("package", {}).get("name") == package["name"]]
    require(len(folders) == 1, f"Expected one folder of {package['name']} in {package['source']}")
    folder = folders[0]

    def inside(path, parent):
        return not parent or path.startswith(parent + "/")

    # A package does not contain other packages in its folder.
    nested = [other for other in tables if other != folder and inside(other, folder)]
    paths = {path: blob(path) for path in tree
             if inside(path, folder) and not any(inside(path, other) for other in nested)}
    root = {path: blob(path) for path in tree if folder and "/" not in path and is_notice(path)}
    bodies = read(set(paths.values()) | set(root.values()))
    shared = tables.get("", {}).get("workspace", {}).get("package", {})
    metadata = {key: shared[key] if isinstance(value, dict) and value.get("workspace") else value
                for key, value in tables[folder]["package"].items()}
    return Published({path[len(folder) + 1 if folder else 0:]: bodies[oid] for path, oid in paths.items()}, metadata,
                     package["source"].partition("#")[2], {path: bodies[oid] for path, oid in root.items()})


def published(cache, package):
    """Read a locked package from Cargo's caches. cache is the folder with the .crate archives."""
    if package["source"] != REGISTRY:
        # Cargo keeps its clones beside the registry: registry/cache/<index> and git/db.
        return git_contents(cache.resolve().parents[2] / "git/db", package)
    ident = f"{package['name']}-{package['version']}"
    files = crate_contents(cache / f"{ident}.crate", ident, package["checksum"])
    commit = json.loads(files[".cargo_vcs_info.json"])["git"]["sha1"] if ".cargo_vcs_info.json" in files else None
    return Published(files, tomllib.loads(files["Cargo.toml"].decode())["package"], commit, {})


def credit_lines(files, pattern=CREDIT):
    """Every line outside the license files that the pattern finds, as (path, number, text)."""
    for path, data in sorted(files.items()):
        if is_notice(path) or path.startswith(("tests/", "examples/", "benches/")) or not is_text(data):
            continue
        for number, line in enumerate(data.decode("utf-8-sig").splitlines(), 1):
            if pattern.search(line):
                yield path, number, line.strip()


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


def check_git_credits(label, pin, source, notices):
    """Nobody else looks at the sources of a fork. Every foreign credit in it has to be in the package.

    That is any license file at the root of its workspace and any copyright line in its files.
    """
    texts = set(notices.values())
    for path, data in source.root.items():
        require(data.decode("utf-8-sig").replace("\r\n", "\n").strip() in texts,
                f"Unreviewed notice at the root of {label}: {path}")
    spans = [(path.partition("#")[0], *map(int, re.findall(r"\d+", path.partition("#")[2])))
             for path in pin["files"] if "#" in path]
    for path, number, line in credit_lines(source.files, COPYRIGHT):
        require(any(path == name and first <= number <= last for name, first, last in spans),
                f"Unreviewed credit in {label}: {path} line {number}: {line}")


def audit_cache(cache, *, llvm_mingw=False):
    """Recheck the baseline without a ZIP, compiler, unpacked registry or live network."""
    folder = ROOT / "rust/notices"
    manifest = json.loads((folder / "manifest.json").read_text("utf-8"))
    reviewed = windows_inventory(ROOT, llvm_mingw=llvm_mingw)
    lock = (ROOT / "Cargo.lock").read_text("utf-8")
    packages = check_notice_sources(lock)
    versions = [p["version"] for p in packages if p["name"] == "rustcapx"]
    require(len(versions) == 1, "Check the RustCapX lockfile version")
    locked = {notice_label(package): package for package in packages if "source" in package}
    inventory, notices, sources = [SOURCE_HEADER], {}, {}
    for label, pin in reviewed.items():
        require(label in locked, f"{label} is not in Cargo.lock. See --pending")
        package = locked[label]
        supplements = supplements_for(label, manifest)
        inputs = {path.partition("#")[0] for path in pin["files"] if path not in supplements}
        inputs.add("Cargo.toml")
        if label == FONT_CRATE:
            inputs.update("fonts/" + font for font in EGUI_FONTS)
        source = published(cache, package)
        files = reviewed_files(label, source.files, inputs)
        metadata = source.metadata
        require((metadata["name"], metadata["version"]) == (package["name"], package["version"]),
                f"Wrong crate identity for {label}")
        if label == FONT_CRATE:
            for font, (_, _, digest) in EGUI_FONTS.items():
                require(sha(files["fonts/" + font]) == digest, f"Changed bundled font {font}")
        for path in pin["files"]:
            if path in supplements:
                item = supplements[path]
                require("evidence" in item or source.revision == item.get("published_revision", item["revision"]),
                        f"Changed workspace revision for {label}")
                key = item["source"]
                text = (folder / item["file"]).read_text("utf-8").strip()
            else:
                key = path
                text = crate_notice(label, path, files)
            notices[f"{label}, {key}"] = text
        if package["source"] != REGISTRY:
            sources[label] = source
        inventory.append("\t".join((package["name"], package["version"], pin["role"], metadata["license"],
                                    metadata.get("repository") or "", " ".join(pin["files"]), package["source"])))
    check_inventory("\n".join(inventory), lock, versions[0], notices, llvm_mingw=llvm_mingw)
    for label, source in sources.items():
        check_git_credits(label, reviewed[label], source, notices)
    print(f"Checked {len(reviewed)} locked packages, {len(sources)} of them from Git, {len(notices)} notice labels, "
          f"{len(check_attribution(notices))} MIT attribution records and four crate fonts.")
    print("This checks the reviewed inputs only. Review the actual ZIP separately.")


def reachable_packages(metadata):
    """Traverse non-test dependency edges that Cargo can actually build.

    cargo tree can list a build dependency even for a crate with build = false.
    Such an edge cannot compile anything. Keep a package reached by another
    path, including dependencies of a real build script or procedural macro.
    """
    packages = {p["id"]: p for p in metadata["packages"]}
    nodes = {n["id"]: n for n in metadata["resolve"]["nodes"]}
    todo = [key for key in metadata["workspace_members"] if packages[key]["name"] == "rustcapx"]
    require(len(todo) == 1, "Expected a single RustCapX workspace package")
    seen = set()
    while todo:
        key = todo.pop()
        if key in seen:
            continue
        seen.add(key)
        script = any("custom-build" in target["kind"] for target in packages[key]["targets"])
        for edge in nodes[key]["deps"]:
            if any(kind["kind"] is None or (kind["kind"] == "build" and script)
                   for kind in edge["dep_kinds"]):
                todo.append(edge["pkg"])
    return {notice_label(packages[key]) for key in seen if packages[key].get("source")}


def compiled_packages(packages):
    """Ask Cargo what it compiles for the three programs, as {label: role}.

    Cargo.lock also has the packages of other systems and of the tests, which need no review.
    """
    locked = {(p["name"], p["version"], p["source"] == REGISTRY): notice_label(p)
              for p in packages if "source" in p}
    roles = {}
    # Procedural macros, build scripts and what only they use run during the build.
    for role, edges in (("build only", "no-dev"), ("programs", "no-dev,no-build,no-proc-macro")):
        result = subprocess.run(
            [os.environ.get("CARGO", "cargo"), "tree", "--frozen", "--package", "rustcapx", "--target", TRIPLE,
             "--edges", edges, "--prefix", "none", "--format", "{p}"],
            cwd=ROOT, stdout=subprocess.PIPE, encoding="utf-8")
        require(result.returncode == 0, "Cargo could not list the packages. Run cargo fetch --locked first")
        for line in result.stdout.splitlines():
            name, version, rest = re.fullmatch(r"(\S+) v(\S+)(.*)", line).groups()
            if label := locked.get((name, version, "(https://" not in rest)):
                roles[label] = role
    result = subprocess.run(
        [os.environ.get("CARGO", "cargo"), "metadata", "--frozen", "--format-version=1",
         "--filter-platform", TRIPLE], cwd=ROOT, stdout=subprocess.PIPE, encoding="utf-8")
    require(result.returncode == 0, "Cargo could not resolve the Windows build targets")
    reachable = reachable_packages(json.loads(result.stdout))
    programs = {label for label, role in roles.items() if role == "programs"}
    require(FONT_CRATE in programs and programs <= reachable,
            "Cargo listed another selection of program dependencies")
    return {label: role for label, role in roles.items() if label in reachable}


def draft(label, role, package, source):
    """The mechanical part of a row for windows.json. What a person decides is empty or missing.

    That is the license selection, excerpts such as src/lib.rs#L1-L3 and supplements.
    """
    files = {path: sha(crate_notice(label, path, source.files).encode())
             for path in sorted(source.files) if is_notice(path)}
    origin = {"checksum": package["checksum"]} if package["source"] == REGISTRY else {"source": package["source"]}
    return dict(role=role, license=source.metadata.get("license"), selected="",
                repository=source.metadata.get("repository"), **origin, files=files)


def list_pending(cache, *, drafts=False):
    """List what the programs contain and nobody has reviewed. Return the number of differences."""
    packages = tomllib.loads((ROOT / "Cargo.lock").read_text("utf-8"))["package"]
    locked = {notice_label(p): p for p in packages if "source" in p}
    roles = compiled_packages(packages)
    reviewed = windows_inventory(ROOT)
    manifest = json.loads((ROOT / "rust/notices/manifest.json").read_text("utf-8"))
    missing = {}
    for label in sorted(roles.keys() - reviewed.keys()):
        source = published(cache, locked[label])
        missing[label] = draft(label, roles[label], locked[label], source), source
    if drafts:
        print(json.dumps({label: row for label, (row, _) in missing.items()}, indent=2))
        return len(missing)
    print(f"{len(missing)} of {len(roles)} packages in the Windows programs have no row in rust/notices/windows.json.")
    for label, (row, source) in missing.items():
        print(f"\n{label}\n  {row['role']}, {row['license']}, {row['repository'] or 'no repository'}")
        supplements = supplements_for(label, manifest)
        texts = {path: crate_notice(label, path, source.files) for path in row["files"]}
        texts |= {path: (ROOT / "rust/notices" / item["file"]).read_text("utf-8") for path, item in supplements.items()}
        print("  Texts: " + (", ".join(texts) or "none"))
        try:
            check_terms(locked[label]["name"], label, row["license"] or "no license", texts)
        except ValueError as error:
            print(f"  {error}. The package was made from commit {source.revision or 'unknown'}")
        for path in source.root:
            print(f"  At the root of its repository: {path}")
        lines = {}
        for path, number, line in credit_lines(source.files):
            # A header that only differs in its year would fill pages.
            lines.setdefault(re.sub(r"\d+", "#", line), []).append((path, number, line))
        for (path, number, line), *others in lines.values():
            print(f"  {path} line {number}: {line[:160]}" + (f" (and {len(others)} more)" if others else ""))
    changed = [label for label in sorted(roles.keys() & reviewed.keys())
               if (roles[label], locked[label].get("checksum"), locked[label]["source"]) != (
                   reviewed[label]["role"], reviewed[label].get("checksum"), reviewed[label].get("source", REGISTRY))]
    obsolete = sorted(reviewed.keys() - roles.keys())
    for title, labels in (("Another role or checksum than in the review", changed),
                          ("Reviewed, but no longer compiled. Remove these rows", obsolete)):
        if labels:
            print(f"\n{title}:\n  " + "\n  ".join(labels))
    return len(missing) + len(changed) + len(obsolete)


def registry_cache():
    """The folder of the .crate archives from crates.io in the Cargo home of this user."""
    home = Path(os.environ.get("CARGO_HOME") or Path.home() / ".cargo")
    folders = sorted((home / "registry/cache").glob("index.crates.io-*"))
    require(folders, f"No crates from crates.io in {home}. Run cargo fetch --locked first")
    return folders[-1]


def review(path):
    files, digest, version, kind = read_package(path)
    check_notice_sources(files["Cargo.lock"].decode())
    info = files["BUILD-INFO.txt"].decode().splitlines()
    require(info and info[0] == f"RustCapX {version}, {kind} preview", "Unexpected build identity")
    llvm_mingw = uses_llvm_mingw(info)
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
    inputs.add_argument("--cache", type=Path, nargs="?", const=True,
                        help="Audit the reviewed notices. Names the folder of the locked .crate archives, "
                             "by default the one in Cargo's home")
    inputs.add_argument("--pending", action="store_true",
                        help="List every package of the programs that has no reviewed row yet, with what to look at")
    parser.add_argument("--drafts", action="store_true",
                        help="With --pending, print rows for windows.json instead. Each still needs its license "
                             "selection, excerpts and supplements")
    parser.add_argument("--llvm-mingw", action="store_true",
                        help="With --cache, check the GNU/LLVM inventory instead of MSVC. ZIPs select their own target.")
    args = parser.parse_args(arguments)
    if args.llvm_mingw and not args.cache:
        parser.error("--llvm-mingw is only for --cache")
    if args.drafts and not args.pending:
        parser.error("--drafts is only for --pending")
    try:
        if args.pending:
            return 1 if list_pending(registry_cache(), drafts=args.drafts) else 0
        if args.cache:
            audit_cache(registry_cache() if args.cache is True else args.cache, llvm_mingw=args.llvm_mingw)
        else:
            review(args.package)
    except (OSError, ValueError, KeyError, RuntimeError, Rejected, tarfile.TarError, zipfile.BadZipFile,
            zlib.error) as error:
        print(f"License review failed: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())

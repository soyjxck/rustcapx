"""Prepare the portable build's eframe path override from a reviewed Cargo archive.

Run from the checkout with Python 3.11 or newer. Pass the registry Cargo.toml
reported by the initial locked metadata query and a new directory under target/.
The registry remains untouched. Cargo receives the generated override.toml on
both the second metadata query and the build.
"""
import argparse
import hashlib
import io
import json
from pathlib import Path
import re
import sys
import tarfile
import tomllib

ROOT = Path(__file__).resolve().parents[2]
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
VERSION = "0.33.3"
CRATE = f"eframe-{VERSION}"
NATIVE = "src/native/epi_integration.rs"
ICON = "data/icon.png"
ORIGINAL = b'    crate::icon_data::from_png_bytes(&include_bytes!("../../data/icon.png")[..]).unwrap()'
REPLACEMENT = (b'    // RustCap portable build omits the fallback artwork.\n'
               b'    egui::IconData::default()')


def checked_archive(manifest):
    """Read once and hash the bytes that will be unpacked, including in offline builds."""
    manifest = manifest.resolve(strict=True)
    if (manifest.name != "Cargo.toml" or manifest.parent.name != CRATE
            or manifest.parents[2].name != "src" or manifest.parents[3].name != "registry"):
        raise ValueError(f"Expected the registry manifest of {CRATE}")
    index = manifest.parents[1]
    archive = index.parents[1] / "cache" / index.name / f"{CRATE}.crate"
    lock = tomllib.loads((ROOT / "Cargo.lock").read_text("utf-8"))
    entries = [p for p in lock["package"] if p["name"] == "eframe"]
    if len(entries) != 1 or entries[0]["version"] != VERSION or entries[0].get("source") != REGISTRY:
        raise ValueError(f"Expected a single crates.io entry for {CRATE} in Cargo.lock")
    review = json.loads((ROOT / "rust/notices/windows.json").read_bytes())
    data = archive.read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    if digest != entries[0].get("checksum") or digest != review[f"eframe {VERSION}"]["checksum"]:
        raise ValueError(f"{CRATE} archive differs from Cargo.lock or the Windows review")
    return data


def portable_files(data):
    """Accept regular files under the pinned crate root, then make one exact source change."""
    files = {}
    seen = set()
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as archive:
        for entry in archive:
            prefix, _, name = entry.name.partition("/")
            if (prefix != CRATE or not entry.isfile() or name.casefold() in seen
                    or any(not re.fullmatch(r"[a-zA-Z0-9_.-]+", part) or part.endswith(".")
                           for part in name.split("/"))):
                raise ValueError(f"Unexpected archive member {entry.name!r}")
            seen.add(name.casefold())
            files[name] = archive.extractfile(entry).read()
    required = {"Cargo.toml", ".cargo_vcs_info.json", "src/lib.rs", NATIVE, ICON}
    if not required <= files.keys():
        raise ValueError(f"Incomplete {CRATE} archive")
    package = tomllib.loads(files["Cargo.toml"].decode("utf-8"))["package"]
    if package["name"] != "eframe" or package["version"] != VERSION:
        raise ValueError("Unexpected crate manifest")
    if files[NATIVE].count(ORIGINAL) != 1:
        raise ValueError("Review the eframe fallback icon loader")
    files[NATIVE] = files[NATIVE].replace(ORIGINAL, REPLACEMENT)
    del files[ICON]
    return files


def stage(manifest, out):
    out = out.absolute()
    target = ROOT / "target"
    if out == target or not out.is_relative_to(target) or out.resolve() != out:
        raise ValueError("Use a fresh directory under this checkout's target/")
    files = portable_files(checked_archive(manifest))
    if files["Cargo.toml"] != manifest.read_bytes():
        raise ValueError("Registry manifest differs from the reviewed archive")
    out.mkdir(parents=True, exist_ok=False)
    directory = out / CRATE
    for name, body in files.items():
        path = directory / name
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("xb") as stream:
            stream.write(body)
    paths = json.dumps([directory.as_posix()], ensure_ascii=False)
    with (out / "override.toml").open("x", encoding="utf-8", newline="\n") as stream:
        stream.write(f"paths = {paths}\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--manifest", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    stage(args.manifest, args.out)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError, tarfile.TarError) as error:
        sys.exit(f"stage_eframe.py: {error}")

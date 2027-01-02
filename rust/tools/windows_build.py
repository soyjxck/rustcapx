"""Read the checked Windows build inputs for package.ps1 without starting Cargo.

Source pins permit local compilation. Only reviewed redistribution inputs can
enter a package, including an unsigned preview.
"""
import argparse
import json
import sys

import source_bundle as source
import verify_package as verify


def build_inputs(root, *, build_only):
    files = source.collect(root)
    source.check_packages(files, require_gpui=True)
    for name, digest in source.PROJECT_LICENSES.items():
        source.require(source.sha(files[name]) == digest, f"Unexpected upstream license contents: {name}")
    if not build_only:
        verify.check_notice_sources(files["Cargo.lock"].decode())
    # Cargo's package IDs can omit the commit. Match metadata's source field
    # against the full lockfile identity, including the Git fragment.
    sources = {}
    for package in source.load_toml(files, "Cargo.lock")["package"]:
        if "source" in package:
            label = verify.notice_label(package)
            source.require(label not in sources, f"Duplicate dependency identity: {label}")
            sources[label] = package["source"]
    return sources


def smoke_local(root):
    """Run only the CLI and MCP from this checkout's trusted -BuildOnly output."""
    folder = "target/x86_64-pc-windows-msvc/release"
    for name in verify.BINARIES:
        path = source.locate(root, f"{folder}/{name}")
        source.require(path.is_file(), f"Missing local build of {name}")
    verify.smoke_programs(root / folder)


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    options = parser.add_mutually_exclusive_group()
    options.add_argument("--build-only", action="store_true", help="Local compilation only, no ZIP or signing")
    options.add_argument("--smoke-local", action="store_true",
                         help="Run the CLI and MCP only after a trusted local MSVC -BuildOnly run")
    args = parser.parse_args()
    try:
        if args.smoke_local:
            smoke_local(source.ROOT)
        else:
            print(json.dumps(build_inputs(source.ROOT, build_only=args.build_only)))
    except (OSError, ValueError, KeyError, TypeError) as error:
        sys.exit(f"windows_build.py: {error}")


if __name__ == "__main__":
    main()

"""Build or verify the optional x64 developer kit for the local, unsigned preview.

Give --build the portable ZIP from package.ps1 to reuse its validated notices and
the exact source identity. --verify checks a completed kit against this checkout.
--verify never executes an archive. Only the explicit host checks run the
locally built host DLL. No command calls Vulkan or makes a layer discoverable.
"""
from __future__ import annotations

import argparse
import csv
import io
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import tomllib
import zipfile

sys.dont_write_bytecode = True
from source_bundle import CRATES_IO, PROJECT_LICENSES
from verify_package import (ROOT, check_notice_sources, check_project_notices, check_resources,
                            notice_label, require, sha, source_fingerprint, verify as verify_app)

TRIPLE = "x86_64-pc-windows-msvc"
TARGET = ROOT / "target"
RUST = ROOT / "rust"
# Everything in a payload is either a checked-in source, a compiled artifact or
# a notice from the corresponding build. No recursive copy of target/release.
DLLS = {"rustcapx_host": "host-sdk", "rustcapx_vulkan_pacer": "vulkan-pacer"}
NOTICES = ("LICENSE", "Cargo.lock", "RUST-STD-COPYRIGHT.html", "THIRD-PARTY-LICENSES.txt",
           "DEPENDENCIES.tsv")
MAX_BYTES = 128 * 1024**2


def windows_library(name, data):
    """Inspect PE headers without loading the library. Return its named exports."""
    require(name in DLLS, "Unknown DLL")
    require(0x100 < len(data) < MAX_BYTES and data[:2] == b"MZ", "Invalid image")

    def unpack(fmt, offset):
        require(0 <= offset <= len(data) - struct.calcsize("<" + fmt), "Truncated image")
        return struct.unpack_from("<" + fmt, data, offset)

    pe, = unpack("I", 0x3C)
    require(data[pe:pe + 6] == b"PE\0\0\x64\x86", "Expected an x64 PE file")
    sections, = unpack("H", pe + 6)
    size, flags = unpack("HH", pe + 20)
    opt = pe + 24
    require(0 < sections <= 96 and flags & 0x2000 and size >= 240 and
            unpack("H", opt)[0] == 0x20B, "Expected a 64-bit DLL")
    require(unpack("I", opt + 108)[0] == 16, "Invalid PE directory count")
    for index in (4, 13, 14):
        require(unpack("II", opt + 112 + index * 8) == (0, 0),
                "Unexpected certificate, delayed import or managed library")
    ranges = []
    for idx in range(sections):
        addr, raw_size, offset = unpack("III", opt + size + 40 * idx + 12)
        require(offset + raw_size <= len(data), "Truncated section")
        ranges.append((addr, addr + raw_size, offset))

    def file_offset(rva, length=1):
        for start, end, offset in ranges:
            if start <= rva and rva + length <= end:
                return offset + rva - start
        raise ValueError("Reference outside the image")

    def text_at(rva):
        start = file_offset(rva)
        end = data.find(b"\0", start, start + 1024)
        require(end > start, "Invalid PE string")
        return data[start:end].decode("ascii")

    exports, export_size, imports, import_size = unpack("IIII", opt + 112)
    require(export_size >= 40, "Truncated export directory")
    directory = file_offset(exports, 40)
    functions, count, targets, names, ordinals = unpack("IIIII", directory + 20)
    require(0 < count == functions < 2048, "Unnamed exports or unexpected number of exports")
    target_table = file_offset(targets, 4 * count)
    ordinal_table = file_offset(ordinals, 2 * count)
    for i in range(count):
        ordinal, = unpack("H", ordinal_table + 2*i)
        require(ordinal < count, "Invalid exported symbol reference")
        address, = unpack("I", target_table + 4*ordinal)
        require(address and not exports <= address < exports + export_size, "Forwarded or missing export")
        file_offset(address)
    table = file_offset(names, 4 * count)
    symbols = {text_at(unpack("I", table + i * 4)[0]) for i in range(count)}
    require(len(symbols) == count, "Duplicate exports")
    if name == "rustcapx_host":
        require(all(s.startswith("rustcapx_host_") for s in symbols)
                and any("pacer" in s for s in symbols) and any("hud" in s for s in symbols),
                "Missing host interface or unexpected exports")
    else:
        require("vkNegotiateLoaderLayerInterfaceVersion" in symbols, "Missing layer negotiation")

    allowed = set(("advapi32 bcrypt bcryptprimitives combase comctl32 comdlg32 dwmapi gdi32 "
                   "imm32 kernel32 ntdll ole32 oleaut32 opengl32 pdh rpcrt4 shcore shell32 "
                   "shlwapi tdh user32 userenv uxtheme version winmm ws2_32").split())
    require(20 <= import_size <= 64 * 1024, "Bad import directory")
    for index in range(import_size // 20):
        row = unpack("IIIII", file_offset(imports + 20 * index, 20))
        if not any(row):
            break
        module = text_at(row[3]).lower()
        require(module.endswith(".dll") and (module[:-4] in allowed or
                re.fullmatch(r"api-ms-win-[a-z0-9-]+\.dll", module)), f"Unexpected import {module}")
    else:
        raise ValueError("Unterminated import directory")
    return sorted(symbols)


def source_files():
    files = {"README.md": (RUST / "DEVELOPER_KIT.md").read_bytes()}
    for name in ("host-sdk/include/rustcapx_host.h", "host-sdk/README.md",
                 "host-sdk/examples/host_loop.c", "host-sdk/tests/abi.c",
                 "vulkan-pacer/README.md", "vulkan-pacer/rustcapx_vulkan_pacer.json",
                 "notices/vulkan-headers-LICENSE.txt"):
        path = RUST / name
        require(path.resolve(strict=True) == path and path.is_file(), f"Missing or linked kit source {name}")
        files[name] = path.read_bytes()
    # vk_layer.h declarations live in interface.rs outside the ash dependency.
    require(sha(files["notices/vulkan-headers-LICENSE.txt"])
            == PROJECT_LICENSES["rust/notices/vulkan-headers-LICENSE.txt"],
            "Different Vulkan-Headers Apache license")
    manifests = [p for p in files if p.startswith("vulkan-pacer/") and p.endswith(".json")]
    require(len(manifests) == 1 and manifests[0].count("/") == 1, "Expected one layer manifest")
    layer = json.loads(files[manifests[0]])["layer"]
    require(layer["name"] == "VK_LAYER_RUSTCAPX_frame_pacer" and layer["library_arch"] == "64"
            and layer["library_path"].replace("\\", "/") in ("rustcapx_vulkan_pacer.dll",
                                                             "./rustcapx_vulkan_pacer.dll")
            and not {"enable_environment", "disable_environment"}.intersection(layer),
            "Expected an explicit layer with a sibling DLL")
    return files


def cargo(args, env):
    proc = subprocess.run(["cargo", *args, "--locked", "--offline"], check=True, env=env,
                          stdout=subprocess.PIPE, cwd=ROOT)
    return proc.stdout.decode("utf-8")


def sdk_artifacts(output):
    """Check the actual SDK feature selection, including on a warm Cargo build."""
    artifacts = [item for item in map(json.loads, output.splitlines()) if item.get("reason") == "compiler-artifact"]
    for name, kind in (("rustcapx", "lib"), ("rustcapx_host", "cdylib")):
        features = [item["features"] for item in artifacts
                    if item["target"]["name"] == name and kind in item["target"]["kind"]]
        require(len(features) == 1 and "hud" in features[0] and "desktop" not in features[0],
                f"The host SDK requires {name}/hud without the desktop feature")
    require(not any(item["target"]["name"].startswith("gpui") for item in artifacts),
            "The host SDK must not compile GPUI")
    return artifacts


def build_libraries():
    temp = TARGET / "tmp"
    temp.mkdir(parents=True, exist_ok=True)
    # RUSTC stands for RUSTC_WRAPPER and the like as well. It also drops every RUSTCAPX_ variable, which
    # is fine: no build step reads one.
    env = {k: v for k, v in os.environ.items() if not re.match(
        r"RUSTC|RUSTFLAGS|CARGO_(BUILD|ENCODED|INCREMENTAL|PROFILE|TARGET)", k, re.I)}
    home = Path.home()
    cargo_home = Path(env.get("CARGO_HOME", home / ".cargo"))
    remap = [(home, "home"), (cargo_home, "cargo"), (ROOT, "rustcapx")]
    flags = ["-Ctarget-feature=+crt-static", "-Clink-arg=/Brepro"]
    flags.extend(f"--remap-path-prefix={path}={label}" for path, label in remap)
    env.update(CARGO_BUILD_JOBS="1", RAYON_NUM_THREADS="1", CARGO_INCREMENTAL="0",
               CARGO_TARGET_DIR=str(TARGET), CARGO_ENCODED_RUSTFLAGS="\x1f".join(flags),
               TMP=str(temp), TEMP=str(temp), TMPDIR=str(temp))
    meta = json.loads(cargo(["metadata", "--format-version=1", "--filter-platform", TRIPLE], env))
    packages = {p["id"]: p for p in meta["packages"]}
    compiled = set()
    files = {}
    output = cargo(["build", "--release", "--jobs=1", "--target", TRIPLE, "--lib",
                    "-p", "rustcapx-host", "-p", "rustcapx-vulkan-pacer",
                    "--message-format=json-render-diagnostics"], env)
    for item in sdk_artifacts(output):
        package = item["package_id"]
        if package not in meta["workspace_members"]:
            compiled.add(package)
            continue
        name = item["target"]["name"]
        if name not in DLLS or "cdylib" not in item["target"]["kind"]:
            continue
        matches = [Path(p) for p in item["filenames"] if Path(p).name == name + ".dll"]
        require(len(matches) == 1 and matches[0].resolve().parent == TARGET / TRIPLE / "release",
                "Unexpected DLL output location")
        dll = matches[0]
        files[f"{DLLS[name]}/{dll.name}"] = dll.read_bytes()
        if name == "rustcapx_host":
            lib = dll.with_suffix(".dll.lib")
            require(lib.is_file() and not lib.is_symlink(), "Missing MSVC import library")
            files[f"host-sdk/{lib.name}"] = lib.read_bytes()
    require(len(files) == 3, "Incomplete kit build")
    for path, _ in remap:
        for spelling in (str(path), str(path).replace("\\", "\\\\"), path.as_posix()):
            for data in files.values():
                for enc in ("utf-8", "utf-16le"):
                    require(spelling.encode(enc).lower() not in data.lower(),
                            "A binary embeds a local path")
    return files, [packages[key] for key in sorted(compiled)]


def covered_registry_crates(rows):
    """The HUD SDK compiles registry crates only. A Git notice cannot cover a namesake."""
    supplied = set()
    for row in rows:
        notice_label(row)  # Reject unknown sources even for an otherwise unused row.
        if row["license files"] and row.get("source", CRATES_IO) == CRATES_IO:
            supplied.add((row["name"], row["version"]))
    return supplied


def dependencies(files, compiled):
    # Most dependencies are also in the app. Include a superset of notices and
    # cover every additional crate compiled for the two libraries separately.
    rows = list(csv.DictReader(io.StringIO(files["DEPENDENCIES.tsv"].decode()), delimiter="\t"))
    covered = covered_registry_crates(rows)
    names = []
    for p in compiled:
        name, version = p["name"], p["version"]
        require(p["source"] == CRATES_IO and p["license"], "Unknown dependency source or license")
        names.append(f"{name}\t{version}\t{p['license']}")
        if (name, version) in covered:
            continue
        src = Path(p["manifest_path"]).parent
        notices = [f for f in src.iterdir() if f.is_file() and not f.is_symlink() and
                   f.name.upper().startswith(("LICENSE", "COPYING", "NOTICE"))]
        require(notices, f"Missing license text for {name} {version}")
        for f in notices:
            files[f"notices/{name}-{version}/{f.name}"] = f.read_bytes()
    require(names, "Empty SDK dependency list")
    files["SDK-DEPENDENCIES.tsv"] = ("name\tversion\tlicense\n" + "\n".join(sorted(names)) + "\n").encode()


def expected_exports(name, header):
    if name == "rustcapx_vulkan_pacer":
        return ["vkNegotiateLoaderLayerInterfaceVersion"]
    functions = re.findall(r"RUSTCAPX_HOST_CALL\s+(rustcapx_host_[A-Za-z0-9_]+)\s*\(",
                           header.decode())
    require(len(functions) >= 12 and len(set(functions)) == len(functions),
            "Missing or duplicate C declarations")
    return sorted(functions)


def check_notices(files):
    def rows(name):
        return list(csv.DictReader(io.StringIO(files[name].decode()), delimiter="\t"))
    check_project_notices(files["LICENSE"], files["THIRD-PARTY-LICENSES.txt"].decode("utf-8"), ROOT)
    items = rows("SDK-DEPENDENCIES.tsv")
    supplied = covered_registry_crates(rows("DEPENDENCIES.tsv"))
    locked = {(p["name"], p["version"]) for p in check_notice_sources(files["Cargo.lock"].decode())
              if p.get("source") == CRATES_IO}
    require(items and any(r["name"] == "ash" for r in items), "Missing Vulkan binding inventory")
    unique = set()
    for row in items:
        key = (row["name"], row["version"])
        require(key in locked and key not in unique and row["license"], "Invalid SDK dependency")
        unique.add(key)
        if key not in supplied:
            prefix = "notices/" + "-".join(key) + "/"
            require(any(p.startswith(prefix) and buf.strip() for p, buf in files.items()),
                    f"Missing notice for {key}")


def inspect(files):
    expected = source_files()
    for name, content in expected.items():
        require(files.get(name) == content, f"{name} changed")
    required = set(expected) | set(NOTICES) | {"SDK-DEPENDENCIES.tsv", "BUILD.json",
                "host-sdk/rustcapx_host.dll.lib", "SHA256SUMS.txt"}
    required.update(f"{folder}/{name}.dll" for name, folder in DLLS.items())
    require(required <= set(files) and all(re.fullmatch(
        r"notices/[\w.+-]+/(?:LICENSE|COPYING|NOTICE)[\w.-]*", name, re.I)
        for name in set(files) - required), "Missing or unexpected kit files")
    require(files["Cargo.lock"] == (ROOT / "Cargo.lock").read_bytes()
            and files["LICENSE"] == (ROOT / "LICENSE").read_bytes(), "Different project metadata")
    require(files["host-sdk/rustcapx_host.dll.lib"].startswith(b"!<arch>\n"),
            "Invalid import library")
    check_notices(files)
    info = json.loads(files["BUILD.json"])
    expected_version = tomllib.loads((RUST / "Cargo.toml").read_text("utf-8"))["package"]["version"]
    require(info["source"] == source_fingerprint() and info["target"] == TRIPLE
            and info["version"] == expected_version and info["signed"] is False,
            "Different source, version or target")
    require(type(info.get("host_abi_checked")) is bool, "Missing host ABI test status")
    for name, folder in DLLS.items():
        data = files[f"{folder}/{name}.dll"]
        symbols = windows_library(name, data)
        check_resources(name + ".dll", data, struct.unpack_from("<I", data, 0x3c)[0])
        require(symbols == info["exports"][name]
                == expected_exports(name, files["host-sdk/include/rustcapx_host.h"]),
                f"Export table mismatch for {name}")
    require(files["SHA256SUMS.txt"] == checksums(files), "Invalid checksum manifest")


def checksums(files):
    return "".join(f"{sha(files[n])}  {n}\n" for n in sorted(files)
                   if n != "SHA256SUMS.txt").encode()


def verify_kit(path):
    require(path.stat().st_size <= MAX_BYTES, "Oversize kit")
    digest = sha(path.read_bytes())
    require(Path(f"{path}.sha256").read_text("utf-8").strip() == f"{digest}  {path.name}",
            "Invalid sidecar")
    prefix = path.stem + "/"
    with zipfile.ZipFile(path) as archive:
        entries = archive.infolist()
        require(len(entries) <= 256 and sum(e.file_size for e in entries) <= MAX_BYTES,
                "Oversize kit archive")
        for e in entries:
            require(e.filename.startswith(prefix) and len(e.filename) <= 255 and
                    all(re.fullmatch(r"[\w.+-]+", part) and not part.startswith(".")
                        for part in e.filename.split("/")), "Invalid archive entry")
        require(len(entries) == len({e.filename.casefold() for e in entries}), "Duplicate files")
        files = {e.filename[len(prefix):]: archive.read(e) for e in entries}
    inspect(files)
    print(f"Verified {len(files)} developer files and two x64 export tables")
    print("C and C++ ABI check reported at build time:",
          "passed" if json.loads(files["BUILD.json"])["host_abi_checked"] else "not run")
    print(f"{digest}  {path}")


def check_measurements(stdout):
    """The first release sets the origin. Twelve more at 60 Hz take at least 200 ms."""
    timing = re.search(rb"^12 intervals with a limit of 60\.00 frames per second:\r?\n"
                       rb"([0-9]{1,6}\.[0-9]{3}) ms on average,", stdout, re.M)
    require(timing is not None and float(timing[1]) >= 16.66,
            "The host did not pace twelve intervals at 60 FPS")


def check_local_host(files):
    """Only use the products of this build. --verify never executes an archive's contents."""
    compiler = shutil.which("cl.exe")
    require(compiler is not None and os.environ.get("VSCMD_ARG_TGT_ARCH", "").lower() in {"amd64", "x64"},
            "Start a Visual Studio x64 developer shell to check the host")
    # A fresh worker folder has only the host library. It cannot load the Vulkan layer.
    work = Path(tempfile.mkdtemp(prefix="host-check-", dir=TARGET))
    for name in ("rustcapx_host.dll", "rustcapx_host.dll.lib", "include/rustcapx_host.h",
                 "tests/abi.c", "examples/host_loop.c"):
        with (work / Path(name).name).open("xb") as out:
            out.write(files["host-sdk/" + name])
    env = {k: v for k, v in os.environ.items() if k.upper() not in {"CL", "_CL_", "LINK", "_LINK_"}}
    env.update(TMP=str(work), TEMP=str(work), TMPDIR=str(work))
    for name, language, source in (("abi_c", "C", "abi.c"), ("abi_cpp", "P", "abi.c"),
                                   ("host_loop", "C", "host_loop.c")):
        flags = ["/std:c17"] if language == "C" else ["/std:c++17", "/EHsc"]
        subprocess.run([compiler, "/nologo", "/utf-8", "/W4", "/WX", "/MT", "/O1",
                        *flags, "/T" + language, source, f"/Fo{name}.obj", f"/Fe{name}.exe",
                        "/link", "/INCREMENTAL:NO", "rustcapx_host.dll.lib"],
                       cwd=work, env=env, timeout=90, check=True)
        args = ["60", "13", "example.bmp"] if name == "host_loop" else []
        run = subprocess.run([work / (name + ".exe"), *args], cwd=work, env=env, capture_output=True,
                             timeout=15)
        print(run.stdout.decode(errors="replace").strip())
        require(run.returncode == 0 and not run.stderr, run.stderr.decode(errors="replace") or
                f"ABI check failed for {name}")
        if args:
            bmp = (work / "example.bmp").read_bytes()
            check_measurements(run.stdout)
            require(bmp.startswith(b"BM") and len(bmp) >= 26
                    and struct.unpack_from("<ii", bmp, 18) == (640, 360),
                    "Synthetic host did not produce the expected frames")
        else:
            require(b"passed" in run.stdout, f"{name} did not confirm the ABI")
    print(f"Verified C, C++ and the CPU-only sample in {work}")


def check_debug_host():
    """Compile the local crate and its C consumers without building a release kit."""
    require(sys.platform == "win32", "Use the Windows x64 MSVC toolchain")
    env = dict(os.environ, CARGO_BUILD_JOBS="1", RAYON_NUM_THREADS="1")
    output = cargo(["build", "--jobs=1", "--lib", "-p", "rustcapx-host",
                    "--message-format=json-render-diagnostics"], env)
    dlls = [Path(name) for item in sdk_artifacts(output)
            if item["target"]["name"] == "rustcapx_host" and "cdylib" in item["target"]["kind"]
            for name in item["filenames"] if Path(name).name == "rustcapx_host.dll"]
    root = Path(env.get("CARGO_TARGET_DIR", TARGET)).resolve()
    require(len(dlls) == 1 and dlls[0].resolve().parent == root / "debug", "Expected a local debug DLL")
    files = source_files()
    for path in [dlls[0], dlls[0].with_suffix(".dll.lib")]:
        require(path.is_file() and not path.is_symlink(), f"Missing local {path.name}")
        files[f"host-sdk/{path.name}"] = path.read_bytes()
    TARGET.mkdir(exist_ok=True)
    check_local_host(files)


def build(app_path, check_host=False):
    require(sys.platform == "win32", "Build on Windows with the MSVC toolchain")
    stamp = source_fingerprint()
    app = verify_app(app_path)
    files = source_files()
    files.update({name: app[name] for name in NOTICES})
    output, compiled = build_libraries()
    files.update(output)
    dependencies(files, compiled)
    symbols = {name: windows_library(name, files[f"{folder}/{name}.dll"])
               for name, folder in DLLS.items()}
    require(source_fingerprint() == stamp, "Project changed while building the SDK")
    versions = re.findall(r'^version\s*=\s*"([0-9.]+)"', (RUST / "Cargo.toml").read_text("utf-8"), re.M)
    require(len(versions) == 1, "Cannot identify package version")
    version = versions[0]
    files["BUILD.json"] = (json.dumps(dict(source=stamp, target=TRIPLE, signed=False,
        version=version, exports=symbols, host_abi_checked=False), sort_keys=True, indent=2) + "\n").encode()
    files["SHA256SUMS.txt"] = checksums(files)
    inspect(files)
    if check_host:
        check_local_host(files)
        info = json.loads(files["BUILD.json"])
        info["host_abi_checked"] = True
        files["BUILD.json"] = (json.dumps(info, sort_keys=True, indent=2) + "\n").encode()
        files["SHA256SUMS.txt"] = checksums(files)
        inspect(files)
    stage = Path(tempfile.mkdtemp(prefix="developer-kit-", dir=TARGET))
    stem = f"rustcapx-{version}-sdk-x64-unsigned-preview"
    path = stage / (stem + ".zip")
    with zipfile.ZipFile(path, "x", compression=zipfile.ZIP_DEFLATED, compresslevel=6) as dest:
        for name, data in sorted(files.items()):
            item = zipfile.ZipInfo(f"{stem}/{name}")
            item.compress_type = zipfile.ZIP_DEFLATED
            dest.writestr(item, data)
            file = stage / stem / name
            file.parent.mkdir(exist_ok=True, parents=True)
            with file.open("xb") as out:
                out.write(data)
    with Path(f"{path}.sha256").open("x", encoding="utf-8", newline="\n") as sidecar:
        sidecar.write(f"{sha(path.read_bytes())}  {path.name}\n")
    verify_kit(path)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--build", metavar="APP_ZIP", type=Path, help="Build with the notices of this local portable ZIP")
    group.add_argument("--verify", metavar="SDK_ZIP", type=Path, help="Read a local SDK archive without extracting it")
    group.add_argument("--check-debug-host", action="store_true", help="Build and test the local debug DLL with C and C++")
    parser.add_argument("--check-host", action="store_true", help="With --build only, compile and run the C and C++ checks for this build in an x64 developer shell")
    args = parser.parse_args()
    if args.build:
        build(args.build.resolve(), args.check_host)
    elif args.check_host:
        parser.error("--check-host needs --build. Verification does not run third-party code")
    elif args.check_debug_host:
        check_debug_host()
    else:
        verify_kit(args.verify.resolve())

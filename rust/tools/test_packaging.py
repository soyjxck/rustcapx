"""Run package.ps1 in a copy of this checkout and give its ZIP to every tool that has to accept it.

Cargo and rustc are stand-ins that print prepared answers, so nothing is compiled. The packages keep their
names, versions and sources from Cargo.lock, but their files and reviews are invented, like the programs,
which are header fields with the embedded fonts behind them. Only the font crate is the real one.
"""
from contextlib import redirect_stdout
import io
import json
import os
from pathlib import Path
import struct
import sys
import tempfile
import tomllib
import unittest
from unittest import mock

sys.dont_write_bytecode = True
import release_candidate as candidate
import review_licenses as review
import source_bundle as source
import test_package as pe
import verify_package as package

ROOT = source.ROOT
NOTICES = ROOT / "rust/notices"
APACHE = (NOTICES / "egui-LICENSE-APACHE.txt").read_text("utf-8")
MIT = (NOTICES / "slug-LICENSE-MIT.txt").read_text("utf-8").replace("Eric Lengyel", "Jane Doe")
FILLER = "The rest of this invented text only has to make it as long as a license. " * 8
BSD = f"Redistribution and use in source and binary forms. Nobody may use names to endorse or promote. {FILLER}"
CC0 = f"Creative Commons Legal Code\n\nCC0 1.0 Universal\n\nStatement of Purpose\n\n{FILLER}"
# What GPUI needs from Windows, beside what every program needs.
LIBRARIES = (b"KERNEL32.dll", b"api-ms-win-core-synch-l1-2-0.dll", b"d3d11.dll", b"dcomp.dll", b"DWrite.dll",
             b"dxgi.dll", b"PROPSYS.dll", b"UIAutomationCore.dll", b"WindowsCodecs.dll")


def font_crate():
    try:
        return review.registry_cache() / "epaint_default_fonts-0.33.3.crate"
    except ValueError:
        return None


@unittest.skipUnless(sys.platform == "win32", "needs Windows PowerShell")
@unittest.skipUnless((font_crate() or Path()).is_file(), "needs the locked crates, see cargo fetch --locked")
class Packaging(unittest.TestCase):
    def setUp(self):
        target = ROOT / "target"
        target.mkdir(exist_ok=True)
        folder = tempfile.TemporaryDirectory(prefix="packaging-", dir=target, ignore_cleanup_errors=True)
        self.addCleanup(folder.cleanup)
        self.home = Path(folder.name).resolve() / "home"
        self.root = self.home.with_name("checkout")
        self.write(self.root, source.collect(ROOT))
        self.lock = tomllib.loads((ROOT / "Cargo.lock").read_text("utf-8"))["package"]
        self.manifest = json.loads((NOTICES / "manifest.json").read_text("utf-8"))
        self.reviews, self.packages, self.artifacts = {}, [], []
        self.add_packages()
        self.features = {}
        self.programs = {
            "rustcapx.exe": pe.program("rustcapx.exe", libraries=LIBRARIES, size=2004) + self.fonts,
            "rustcapx-cli.exe": pe.program("rustcapx-cli.exe"),
            "rustcapx-mcp.exe": pe.program("rustcapx-mcp.exe"),
        }
        self.inputs = ["rust/src/lib.rs", "rust/src/mark.svg"]

    @staticmethod
    def write(folder, files):
        for name, data in files.items():
            path = folder / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data if isinstance(data, bytes) else data.encode())

    def locked(self, name, git=False):
        found = [p for p in self.lock if p["name"] == name.split()[0] and name in (p["name"], f"{name.split()[0]} {p['version']}")
                 and (p["source"] != source.CRATES_IO) == git]
        self.assertEqual(len(found), 1, name)
        return found[0]

    def add(self, name, files, *, folder=None, license="MIT", role="programs", git=False,
            repository="https://example.org", texts=None, **review_fields):
        """One compiled package with its files, and a review that fits. texts are those behind links."""
        locked = self.locked(name, git)
        label = package.notice_label(locked)
        if folder is None:
            folder = self.home / f"registry/src/test/{locked['name']}-{locked['version']}"
            self.write(folder, {".cargo-ok": "", ".cargo_vcs_info.json": '{"git": {"sha1": "' + "1" * 40 + '"}}'})
        self.write(folder, {"Cargo.toml": f'[package]\nname = "{locked["name"]}"\n'} | files)
        digests = {path: review.sha(text.strip().encode()) for path, text in (files | (texts or {})).items()
                   if review.is_notice(path)}
        for path, item in package.supplements_for(label, self.manifest).items():
            excerpt, _, span = item["evidence"].partition("#L")
            first, last = map(int, span.split("-L"))
            # The credit has to be in the lines that the real manifest names.
            lines = (folder / excerpt).read_text("utf-8").split("\n") if (folder / excerpt).exists() else []
            lines += [""] * (last + 1 - len(lines))
            lines[first - 1:last] = [f"// Copyright (c) 2026 Jane Doe, {path} {n}" for n in range(first, last + 1)]
            self.write(folder, {excerpt: "\n".join(lines)})
            digests[path] = review.sha((NOTICES / item["file"]).read_text("utf-8").strip().encode())
            digests[item["evidence"]] = review.sha("\n".join(lines[first - 1:last]).encode())
        self.reviews[label] = dict(role=role, license=license, selected=license, repository=repository,
                                   source=locked["source"], files=digests) | review_fields
        if "checksum" in locked:
            self.reviews[label]["checksum"] = locked["checksum"]
        self.compiled(locked, folder, license, repository, role)
        return folder

    def compiled(self, locked, folder, license, repository, role):
        ident = f"{locked['source']}#{locked['name']}@{locked['version']}"
        self.packages.append(dict(id=ident, name=locked["name"], version=locked["version"], source=locked["source"],
                                  license=license, repository=repository, manifest_path=str(folder / "Cargo.toml")))
        triple = review.TRIPLE + "\\" if role == "programs" else ""
        self.artifacts.append(dict(reason="compiler-artifact", package_id=ident, executable=None,
                                   target={"kind": ["lib"]}, filenames=[f"{self.root}\\target\\{triple}release\\x"]))

    def add_packages(self):
        # Upstream texts of the real crates do not fit invented ones, except for the credits in GPUI.
        real = {"epaint_default_fonts-0.33.3", *(crate for item in self.manifest for crate in item["crates"]
                                                 if crate.startswith("gpui"))}
        self.manifest = [item | {"crates": crates} for item in self.manifest
                         if (crates := [crate for crate in item["crates"] if crate in real])]
        fonts = self.locked("epaint_default_fonts")
        files = review.crate_contents(font_crate(), "epaint_default_fonts-0.33.3", fonts["checksum"])
        folder = self.home / "registry/src/test/epaint_default_fonts-0.33.3"
        self.write(folder, files | {".cargo-ok": b""})
        row = json.loads((NOTICES / "windows.json").read_text("utf-8"))[package.FONT_CRATE]
        self.reviews[package.FONT_CRATE] = row
        self.compiled(fonts, folder, row["license"], row["repository"], "programs")
        self.fonts = b"".join(files[f"fonts/{name}"] for name in package.EGUI_FONTS)
        self.fonts += b"".join((ROOT / f"rust/fonts/HostGrotesk-{name}.ttf").read_bytes() for name in ("Text", "Semibold"))

        app = next(p for p in self.lock if p["name"] == "rustcapx")
        for name in app["dependencies"]:
            if name == "encoding_rs":
                self.add(name, {"LICENSE-APACHE": APACHE, "LICENSE-MIT": MIT, "LICENSE-WHATWG": BSD},
                         license=review.COMBINED[name], selected="MIT AND BSD-3-Clause")
            elif "gpui" not in name:
                self.add(name, {"LICENSE": MIT})
        self.add("autocfg", {"LICENSE": MIT}, role="build only")
        self.add("dunce", {"LICENSE": CC0}, license="CC0-1.0 OR MIT-0 OR Apache-2.0", selected="CC0-1.0",
                 no_text=["MIT-0", "Apache-2.0"])
        self.add("zune-inflate", {"LICENSE-MIT": MIT}, license="MIT / Zlib", selected="MIT", no_text=["Zlib"],
                 repository=None)
        # Both sources of one version. Git packages come from a checkout whose licenses are links, which Cargo
        # writes as text files on Windows.
        self.add("async-task", {"LICENSE-MIT": MIT})
        checkouts = self.home / "git/checkouts"
        self.write(checkouts / "async-task-0/e91a66c", {".cargo-ok": "", ".git/LICENSE": "not a file of the package"})
        self.add("async-task", {"LICENSE-MIT": MIT}, folder=checkouts / "async-task-0/e91a66c", git=True)
        self.gpui = checkouts / "gpui-0/dde808e"
        self.write(self.gpui, {".cargo-ok": "", "LICENSE-APACHE": APACHE,
                               "LICENSE-rust-glass": (NOTICES / "rust-glass-LICENSE.txt").read_bytes()})
        for name, _ in sorted(source.GIT_PACKAGES.keys() - source.UNUSED_GIT_PACKAGES - {("async-task", "4.8.0")}):
            nested = name == "gpui_derive_refineable"
            folder = self.gpui / ("crates/gpui_refineable/derive_refineable" if nested else f"crates/{name}")
            link = "../" * (3 if nested else 2) + "LICENSE-APACHE"
            self.add(name, {"LICENSE-APACHE": link}, folder=folder, git=True, license="Apache-2.0",
                     role="build only" if nested or name == "gpui-macros" else "programs",
                     texts={"LICENSE-APACHE": APACHE})

    def run_packager(self, *arguments):
        """Write what the test changed and return the exit code and the output of package.ps1."""
        release = self.root / "target" / review.TRIPLE / "release"
        artifacts = [item | {"features": self.features.get(item["package_id"].rpartition("#")[2], [])}
                     for item in self.artifacts]
        app = "path+file:///rustcapx"
        for name, data in self.programs.items():
            inputs = " ".join(str(self.root / path).replace(" ", "\\ ") for path in self.inputs)
            self.write(release, {name: data, name.replace(".exe", ".d"): f"{release / name}: {inputs}\n"})
            artifacts.append(dict(reason="compiler-artifact", package_id=app, features=[], target={"kind": ["bin"]},
                                  filenames=[str(release / name)], executable=str(release / name)))
        version = source.package_id(source.collect(ROOT), "rust/Cargo.toml")[1]
        metadata = {"workspace_members": [app], "packages": [
            dict(id=app, name="rustcapx", version=version, source=None, license="MIT", repository=None,
                 manifest_path=str(self.root / "rust/Cargo.toml")), *self.packages]}
        tools = self.home / "bin"
        self.write(tools, {
            "sysroot/share/doc/rust/COPYRIGHT-library.html":
                "<html>Rust Standard Library, Apache License, Version 2.0, MIT, Out-of-tree dependencies</html>",
            "metadata": json.dumps(metadata), "build": "\n".join(map(json.dumps, artifacts)) + "\n",
            "--version": "stand-in 1.100.0\n", "--print=sysroot": f"{tools / 'sysroot'}\n", "-vV": f"host: {review.TRIPLE}\n",
            # Each answer is in the file named by the first argument.
            "answer.py": "import pathlib, sys\n"
                         "sys.stdout.buffer.write(pathlib.Path(__file__).with_name(sys.argv[1]).read_bytes())\n",
            **{f"{name}.cmd": f'@"{sys.executable}" -I "%~dp0answer.py" %*\r\n' for name in ("cargo", "rustc")}})
        self.write(self.root / "rust/notices", {"windows.json": json.dumps(self.reviews),
                                                "manifest.json": json.dumps(self.manifest)})
        environment = {"PATH": f"{tools};{os.environ['PATH']}", "CARGO_HOME": str(self.home)}
        with mock.patch.dict(os.environ, environment):
            result = package.run_powershell(self.root / "rust/package.ps1", "-Offline", *arguments)
        return result.returncode, (result.stdout + result.stderr).decode(errors="replace")

    def refuse(self, reason, *arguments):
        code, output = self.run_packager(*arguments)
        self.assertNotEqual(code, 0, output)
        # PowerShell breaks an error message into lines of the width of its console.
        self.assertIn(reason.replace(" ", ""), "".join(output.split()), output)
        self.assertFalse((self.root / "target/portable").exists())

    def test_local_build_needs_no_review_but_has_to_be_fit_for_a_package(self):
        reviews, self.reviews = self.reviews, {}
        code, output = self.run_packager("-BuildOnly")
        self.assertEqual(code, 0, output)
        self.assertEqual(output.splitlines()[-1], str(self.root / "target" / review.TRIPLE / "release"))
        self.reviews = reviews
        name = "rustcapx-cli.exe"
        delayed = bytearray(self.programs[name])
        struct.pack_into("<II", delayed, pe.PE + 24 + 112 + 13 * 8, 4096, 32)
        for reason, program in (
            ("uses the dynamic Windows CRT", pe.program(name, libraries=(pe.PortableImports.ucrt,))),
            ("unapproved imports in rustcapx-cli.exe and the matching verifier: NVML.dll",
             pe.program(name, libraries=(b"KERNEL32.dll", b"NVML.dll"))),
            ("Review delay-loaded dependencies", bytes(delayed)),
        ):
            with self.subTest(reason), mock.patch.dict(self.programs, {name: program}):
                self.refuse(reason, "-BuildOnly")
        with self.subTest("inputs"), mock.patch.object(self, "inputs", ["rust/src/lib.rs", "docs/site/mark.svg"]):
            self.refuse("compiled from files outside rust", "-BuildOnly")
        with self.subTest("features"), mock.patch.dict(self.features, {"gpui@0.3.0": ["image", "test-support"]}):
            self.refuse("gpui was compiled with test-support", "-BuildOnly")

    def test_every_tool_accepts_the_package(self):
        code, output = self.run_packager()
        self.assertEqual(code, 0, output)
        path = Path(output.splitlines()[-1])
        documents = {name: self.root / file.relative_to(ROOT) for name, file in package.DOCUMENTS.items()}
        for module in (package, review, candidate):
            self.enterContext(mock.patch.object(module, "ROOT", self.root))
        self.enterContext(mock.patch.object(package, "DOCUMENTS", documents))
        self.enterContext(mock.patch.object(package, "check_resources"))  # The programs have no resources.
        with redirect_stdout(io.StringIO()) as report:
            files = package.verify(path)
            review.review(path)
            folder = candidate.prepare(path)
        self.assertTrue((folder / candidate.MANIFEST).is_file())
        self.assertIn(f"Checked {len(self.reviews)} crates", report.getvalue())
        notices = files["THIRD-PARTY-LICENSES.txt"].decode()
        blocks = review.notice_index(notices, package_version(files))
        for name, *_ in source.GIT_PACKAGES:
            if name.startswith("gpui") and name != "gpui_bench_metrics":
                label = f"{name} 0.3.0 ({source.GPUI_SOURCE})"
                self.assertEqual(blocks[f"{label}, LICENSE-APACHE"], APACHE.strip())
        for holder in ("Mohammad Amara", "Eric Lengyel", "Microsoft Corporation"):
            self.assertIn(holder, notices)
        rows = files["DEPENDENCIES.tsv"].decode()
        self.assertIn("\nzune-inflate\t0.2.54\tprograms\tMIT / Zlib\t\tLICENSE-MIT\t", rows)

    def test_what_the_review_does_not_cover_is_refused(self):
        label = f"gpui_sum_tree 0.3.0 ({source.GPUI_SOURCE})"
        with self.subTest("a package"):
            row = self.reviews.pop("dunce 1.0.5")
            self.refuse("Not reviewed: dunce 1.0.5. No longer compiled: .")
            self.reviews["dunce 1.0.5"] = row
        with self.subTest("a credit at the root of the repository"):
            self.write(self.gpui, {"NOTICE": "Parts are by Jane Doe."})
            self.refuse("Review NOTICE at the root of the repository of")
            (self.gpui / "NOTICE").unlink()
        license = self.gpui / "crates/gpui_sum_tree/LICENSE-APACHE"
        for reason, text in (("no license text, only a name or a link that leads nowhere", "../../LICENSE-MIT"),
                             ("no license text, only a name or a link that leads nowhere", "../../../../../bin/build"),
                             ("Missing crate-level license", "Apache License, version 2.0")):
            with self.subTest(text):
                license.write_text(text, "utf-8")
                self.reviews[label]["files"]["LICENSE-APACHE"] = review.sha(text.encode())
                self.refuse(reason)


def package_version(files):
    return files["BUILD-INFO.txt"].decode().split(",")[0].removeprefix("RustCapX ")


if __name__ == "__main__":
    unittest.main()

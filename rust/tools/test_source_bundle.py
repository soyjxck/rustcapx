"""Tests of source_bundle.py. They bundle a small made-up workspace in a temporary folder in target/.

The typefaces and one fixture-integrity test use this checkout. No cargo, git or network access.
"""
from contextlib import redirect_stdout
import hashlib
import io
import os
from pathlib import Path, PurePosixPath, PureWindowsPath
import struct
import sys
import tempfile
import unittest
from unittest import mock
import xml.etree.ElementTree as ET
import zipfile

# A __pycache__ in rust/ would become part of the source fingerprint of a package.
sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
import source_bundle as bundle
import windows_build

TARGET = bundle.ROOT / "target"
NAME = "rustcapx-1.2.3-source"
LOCK = f"""version = 4

[[package]]
name = "anyhow"
version = "1.0.0"
source = "{bundle.CRATES_IO}"
checksum = "{'0' * 64}"

[[package]]
name = "rustcapx"
version = "1.2.3"
dependencies = ["anyhow"]

[[package]]
name = "rustcapx-host"
version = "0.1.0"
dependencies = ["rustcapx"]
""".encode()


class DesktopManifest(unittest.TestCase):
    def test_windows_loader_can_resolve_gpui_task_dialog(self):
        # Without v6, the desktop exits with STATUS_ENTRYPOINT_NOT_FOUND
        # before main. Headless previews do not link the native dialog path.
        xml = ET.parse(bundle.ROOT / "rust/windows/application.manifest")
        ns = {"a": "urn:schemas-microsoft-com:asm.v1"}
        controls = xml.find(
            "./a:dependency/a:dependentAssembly/a:assemblyIdentity"
            "[@name='Microsoft.Windows.Common-Controls']", ns)
        self.assertIsNotNone(controls)
        self.assertEqual(controls.get("version"), "6.0.0.0")
        self.assertEqual(controls.get("publicKeyToken"), "6595b64144ccf1df")
        self.assertIn(controls.get("processorArchitecture"), ("amd64", "*"))
        self.assertEqual(xml.findtext(".//{*}dpiAwareness"), "PerMonitorV2")
        self.assertEqual(xml.find(".//{*}requestedExecutionLevel").get("level"), "asInvoker")


def workspace():
    """The files of a small checkout with everything that a bundle needs."""
    files = {name: f"{name}\n".encode() for name in bundle.REQUIRED - {bundle.MANIFEST}}
    root = Path(__file__).resolve().parents[2]
    for name in (*bundle.FONTS, *bundle.SCREENSHOTS, *bundle.PROJECT_LICENSES):
        files[name] = (root / name).read_bytes()
    files.update({
        "Cargo.toml": b'[workspace]\nmembers = ["rust", "rust/host-sdk"]\n',
        "Cargo.lock": LOCK,
        "rust/Cargo.toml": b'[package]\nname = "rustcapx"\nversion = "1.2.3"\n',
        "rust/host-sdk/Cargo.toml": b'[package]\nname = "rustcapx-host"\nversion = "0.1.0"\n',
        "rust/host-sdk/README.md": b"# Host SDK\n",
        "rust/host-sdk/src/lib.rs": b"//! With the line ends of Windows.\r\n",
        "rust/host-sdk/include/rustcapx_host.h": b"#pragma once\n",
        "rust/host-sdk/examples/host.c": b"int main(void) { return 0; }\n",
    })
    return files


def complete(files):
    """The files of a bundle, with a manifest that fits them."""
    return {**files, bundle.MANIFEST: bundle.manifest(files)}


def write(root, files):
    for name, data in files.items():
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)


def contents(root):
    return {path.relative_to(root).as_posix(): path.read_bytes()
            for path in root.rglob("*") if path.is_file()}


def link_folder(existing, link):
    """Link a folder the way that needs no special rights: with a junction on Windows."""
    if os.name == "nt":
        import _winapi
        _winapi.CreateJunction(str(existing), str(link))
    else:
        os.symlink(existing, link, target_is_directory=True)


class Rules(unittest.TestCase):
    def test_synthetic_fixture_bytes_are_pinned(self):
        files = {name: (bundle.ROOT / name).read_bytes() for name in bundle.FIXTURE_FILES}
        self.assertEqual(bundle.fixture_digest(files), bundle.FIXTURE_SHA256)

    def test_only_known_names_are_expected(self):
        for name in ("README.md", "Cargo.toml", "rust-toolchain.toml", bundle.MANIFEST, "rust/src/cli/pace.rs",
                     "docs/index.html", "docs/.nojekyll", "docs/site/site.js", "docs/site/HostGrotesk-Text.woff2",
                     "rust/DEVELOPER_KIT.md", "rust/notices/gl-rs-LICENSE.txt",
                     "rust/host-sdk/Cargo.toml", "rust/host-sdk/Cargo.lock",
                     "rust/host-sdk/include/rustcapx_host.h", "rust/host-sdk/examples/host.c",
                     "rust/vulkan-pacer/rustcapx_vulkan_pacer.json",
                     "rust/tools/test_source_bundle.py",
                     "fixtures/synthetic/layouts/strip.json",
                     "fixtures/synthetic/recordings/SyntheticShort.csv"):
            self.assertTrue(bundle.is_expected(name), name)
        for name in ("", "fixtures/overlay-templates/Slick-Overlay-LICENSE.txt",
                     "fixtures/recordings/ShortFile.csv", "fixtures/synthetic/recordings/Personal.csv",
                     ".github/workflows/upload.yml", "PRIVATE.md", "CLAUDE.md", ".git/HEAD", ".cargo/config.toml",
                     "review/REVIEW.md", "external/CapFrameX.OSD-prebuilt/README.md",
                     "docs/site/other.woff2", "docs/site/draft.html", "docs/media/private.png",
                     "rust", "rust/", "rust/capture.json", "rust/host-sdk/capture.json",
                     "rust/tests/run.csv", "rust/notes.txt", "rust/src/shot.png", "rust/fonts/Other.ttf",
                     "rust/rustcapx-cli.exe", "rust/host-sdk/host.dll", "rust/host-sdk/host.obj",
                     "rust/.env", "rust/.cargo/config.toml", "rust/src/.lib.rs",
                     "rust/src/lib.rs.orig", "rust/src/lib.rs\n", "rust/src/\u00e4.rs",
                     "rust/src/a b.rs", "rust/src/../../lib.rs", "../rust/src/lib.rs",
                     "/rust/src/lib.rs", "C:/rust/src/lib.rs", "rust\\src\\lib.rs",
                     "rust/src/lib.rs:stream.rs", "fixtures/overlay-templates/Mine.json",
                     "fixtures/overlay-templates/layout_basic.png",
                     "fixtures/recordings/Mine.csv",
                     "fixtures/recordings/shortfile.csv",
                     "source/CapFrameX/App.xaml.cs"):
            self.assertFalse(bundle.is_expected(name), name)

    def test_crates_come_from_crates_io_or_from_the_bundle(self):
        files = workspace()
        bundle.check_packages(files)
        source = bundle.CRATES_IO.encode()
        locks = {
            "a crate outside the bundle": LOCK + b'\n[[package]]\nname = "osd"\nversion = "1.0.0"\n',
            "a private repository": LOCK.replace(source, b"git+https://example.com/osd#0123"),
            "no checksum": LOCK.replace(b"checksum", b"note"),
            "bad checksum": LOCK.replace(b"0" * 64, b"not-a-checksum"),
            "an outdated version": LOCK.replace(b'"1.2.3"', b'"1.2.2"'),
        }
        for label, lock in locks.items():
            with self.subTest(label), self.assertRaises(ValueError):
                bundle.check_packages({**files, "Cargo.lock": lock})
        forgotten = {"rust/extra/Cargo.toml": b'[package]\nname = "extra"\nversion = "0.1.0"\n'}
        with self.assertRaisesRegex(ValueError, "extra 0.1.0"):
            bundle.check_packages({**files, **forgotten})
        with self.assertRaisesRegex(ValueError, "Cargo.lock"):
            bundle.check_packages({**files, "Cargo.lock": b"[[package"})

    def test_windows_build_pins_both_async_task_sources_and_requires_review(self):
        sources = windows_build.build_inputs(bundle.ROOT, build_only=True)
        self.assertEqual(sources[f"gpui 0.3.0 ({bundle.GPUI_SOURCE})"], bundle.GPUI_SOURCE)
        task = bundle.GIT_PACKAGES["async-task", "4.8.0"]
        self.assertEqual(sources["async-task 4.8.0"], bundle.CRATES_IO)
        self.assertEqual(sources[f"async-task 4.8.0 ({task})"], task)
        self.assertEqual(windows_build.build_inputs(bundle.ROOT, build_only=False), sources)
        with mock.patch.object(windows_build.verify, "windows_inventory", return_value={}):
            with self.assertRaisesRegex(ValueError, "GPUI packaging is blocked"):
                windows_build.build_inputs(bundle.ROOT, build_only=False)

    def test_notice_preflight_follows_the_reviewed_git_revision(self):
        verify = windows_build.verify
        source = bundle.GIT_PACKAGES["async-task", "4.8.0"]
        lock = f'[[package]]\nname = "async-task"\nversion = "4.8.0"\nsource = "{source}"\n'
        label = f"async-task 4.8.0 ({source})"
        reviewed = {"async-task 4.8.0": {"source": bundle.CRATES_IO}}
        with mock.patch.object(verify, "windows_inventory", return_value=reviewed):
            with self.assertRaisesRegex(ValueError, "async-task"):
                verify.check_notice_sources(lock)
            reviewed[label] = {"source": source + "0"}
            with self.assertRaisesRegex(ValueError, "async-task"):
                verify.check_notice_sources(lock)
            reviewed[label]["source"] = source
            self.assertEqual(verify.check_notice_sources(lock)[0]["source"], source)

    def test_only_exact_git_packages_and_manifest_declarations_are_allowed(self):
        files = bundle.collect(bundle.ROOT)
        bundle.check_packages(files, require_gpui=True)
        lock = files["Cargo.lock"]
        gpui = bundle.GPUI_SOURCE.encode()
        task = bundle.GIT_PACKAGES["async-task", "4.8.0"].encode()
        for old, new in (
            (gpui, gpui.partition(b"#")[0]), (gpui, gpui[:-1] + b"0"),
            (gpui, gpui.replace(b"?tag=", b"?branch=")), (gpui, gpui.replace(b"github.com", b"example.com")),
            (task, task[:-1] + b"2"), (task, gpui), (gpui, task),
            (b'name = "gpui-macros"', b'name = "other"'),
            (b'name = "gpui"\nversion = "0.3.0"', b'name = "gpui"\nversion = "0.3.1"'),
        ):
            with self.subTest(new=new):
                self.assertIn(old, lock)
                with self.assertRaises(ValueError):
                    bundle.check_packages({**files, "Cargo.lock": lock.replace(old, new, 1)})
        manifest = files["rust/Cargo.toml"]
        tag = bundle.GPUI_TAG.encode()
        for changed in (manifest.replace(tag, b"main"), manifest.replace(b"tag =", b"branch ="),
                        manifest.replace(b"soyjxck/gpui", b"other/gpui", 1),
                        manifest.replace(b"gpui_platform_windows =", b"renamed ="),
                        manifest + b'\n[build-dependencies]\nfoo = { git = "https://example.org" }\n'):
            with self.subTest(), self.assertRaises(ValueError):
                bundle.check_packages({**files, "rust/Cargo.toml": changed})
        with self.assertRaisesRegex(ValueError, "override"):
            bundle.check_packages({**files, "Cargo.toml": files["Cargo.toml"] + b'\n[patch.crates-io]\n'})
        # A recomputed ZIP manifest cannot authorize new commits either.
        changed = complete({**files, "Cargo.lock": lock.replace(gpui, gpui[:-1] + b"0")})
        with self.assertRaisesRegex(ValueError, "unexpected source"):
            bundle.check_bundle(changed)

    def test_a_package_can_take_its_version_from_the_workspace(self):
        files = workspace()
        files["Cargo.toml"] += b'[workspace.package]\nversion = "0.1.0"\n'
        files["rust/host-sdk/Cargo.toml"] = (
            b'[package]\nname = "rustcapx-host"\nversion.workspace = true\n')
        bundle.check_packages(files)

    def test_the_version_cannot_lead_out_of_the_folder(self):
        for version, valid in (("0.2.0", True), ("1.0.0-beta.1", True), ("1.0", False),
                               ("1.0.0/../..", False), ("..\\\\..", False), ("1.0.0\\n", False)):
            files = {"rust/Cargo.toml": f'[package]\nname = "x"\nversion = "{version}"\n'.encode()}
            with self.subTest(version):
                if valid:
                    self.assertEqual(bundle.bundle_name(files), f"rustcapx-{version}-source")
                else:
                    self.assertRaises(ValueError, bundle.bundle_name, files)

    def test_paths_of_this_pc_are_found_in_every_notation(self):
        windows = bundle.path_pattern(PureWindowsPath(r"C:\Users\Jane Doe"))
        for text in (r"in C:\Users\Jane Doe\run.json", r'"c:\\users\\jane doe\\run.json"',
                     "file:///C:/Users/Jane Doe", "/c/Users/Jane Doe/run.json"):
            self.assertIsNotNone(windows.search(text), text)
        for text in (r"C:\Users\Jane Doeson", r"D:\Users\Jane Doe", "Users/Jane Doe"):
            self.assertIsNone(windows.search(text), text)
        posix = bundle.path_pattern(PurePosixPath("/source/CapFrameX"))
        self.assertIsNotNone(posix.search("cd /source/CapFrameX"))
        self.assertIsNone(posix.search("../source/CapFrameX.Test"))

        files = {"rust/README.md": b"one\ntwo C:/Users/Jane/x\n"}
        with self.assertRaisesRegex(ValueError, "rust/README.md, line 2"):
            bundle.check_private(files, [PureWindowsPath(r"C:\Users\Jane")])
        bundle.check_private({"rust/README.md": b"/root"}, [PurePosixPath("/root")])


class Archive(unittest.TestCase):
    def setUp(self):
        self.files = complete(workspace())
        self.enterContext(mock.patch.object(bundle, "FIXTURE_SHA256", bundle.fixture_digest(self.files)))
        self.data = bundle.pack(NAME, self.files)

    def refuse(self, data, message=""):
        with self.assertRaisesRegex(ValueError, message):
            bundle.unpack(NAME, data)

    def rewrite(self, change):
        """The same ZIP after a change to the metadata of one file."""
        package = io.BytesIO()
        with zipfile.ZipFile(package, "w") as archive:
            for name in sorted(self.files):
                entry = zipfile.ZipInfo(f"{NAME}/{name}")
                entry.create_system = 3
                entry.external_attr = 0o100644 << 16
                if name == "rust/build.rs":
                    change(entry)
                archive.writestr(entry, self.files[name])
        return package.getvalue()

    def test_it_depends_on_names_and_contents_only(self):
        self.assertEqual(bundle.unpack(NAME, self.data), self.files)
        self.assertEqual(bundle.pack(NAME, dict(reversed(self.files.items()))), self.data)
        with zipfile.ZipFile(io.BytesIO(self.data)) as archive:
            self.assertEqual(archive.namelist(), [f"{NAME}/{name}" for name in sorted(self.files)])
            self.assertEqual(archive.comment, b"")
            for entry in archive.infolist():
                self.assertEqual((entry.date_time, entry.external_attr, entry.extra, entry.comment),
                                 ((1980, 1, 1, 0, 0, 0), 0o100644 << 16, b"", b""))

    def test_other_metadata_is_refused(self):
        self.assertEqual(self.rewrite(lambda entry: None), self.data)
        for field, value in (("date_time", (2026, 12, 30, 4, 0, 0)), ("comment", b"by Jane"),
                             ("extra", b"\x99\x99\0\0"), ("external_attr", 0o120777 << 16),
                             ("create_system", 0), ("compress_type", zipfile.ZIP_DEFLATED)):
            with self.subTest(field):
                self.refuse(self.rewrite(lambda entry: setattr(entry, field, value)))

    def test_data_around_the_zip_is_refused(self):
        for label, data in (("before", b"MZ" + self.data), ("after", self.data + b"\0"),
                            ("comment", self.data[:-2] + b"\2\0hi"), ("cut", self.data[:-1]),
                            ("start only", self.data[:100]), ("empty", b"")):
            with self.subTest(label):
                self.refuse(data)

    def test_a_file_cannot_claim_more_than_the_zip_holds(self):
        data = bytearray(self.data)
        entry = data.index(b"PK\1\2")  # The first file in the directory at the end.
        struct.pack_into("<II", data, entry + 20, 1 << 30, 1 << 30)
        self.refuse(bytes(data), "overlapping")

    def test_names_that_lead_elsewhere_are_refused(self):
        for name in ("../evil.rs", "rust/../../evil.rs", "/evil.rs", "C:/evil.rs", "evil.rs",
                     "rust/evil.rs:stream", "rust/evil.rs ", "rust/.git/config", "rust/evil.exe"):
            with self.subTest(name):
                files = complete({**self.files, name: b"//\n"})
                self.refuse(bundle.pack(NAME, files), "do not belong")
        slashes = f"{NAME}/rust/build.rs".encode()
        self.refuse(self.data.replace(slashes, slashes.replace(b"rust/b", b"rust\\b")))

    def test_two_files_of_one_name_are_refused(self):
        package = io.BytesIO(self.data)
        with self.assertWarns(UserWarning), zipfile.ZipFile(package, "a") as archive:
            archive.writestr(zipfile.ZipInfo(f"{NAME}/rust/build.rs"), b"// another one\n")
        self.refuse(package.getvalue())
        files = complete({**self.files, "rust/BUILD.rs": b"// another one\n"})
        self.refuse(bundle.pack(NAME, files), "upper and lower case")

    def test_changed_missing_and_added_files_are_refused(self):
        changed = {**self.files, "rust/build.rs": b"// changed\n"}
        self.refuse(bundle.pack(NAME, changed), bundle.MANIFEST)
        added = {**self.files, "rust/src/added.rs": b"// added\n"}
        self.refuse(bundle.pack(NAME, added), bundle.MANIFEST)
        for name in (*bundle.PROJECT_LICENSES, "rust/src/rustcapx_cli.rs", "rust/src/rustcapx_mcp.rs",
                     "rust/host-sdk/include/rustcapx_host.h",
                     "rust/vulkan-pacer/rustcapx_vulkan_pacer.json",
                     "fixtures/synthetic/recordings/SyntheticShort.csv"):
            files = complete({key: data for key, data in self.files.items() if key != name})
            self.refuse(bundle.pack(NAME, files), f"missing:\n  {name}")
        del self.files[bundle.MANIFEST]
        self.refuse(bundle.pack(NAME, self.files), "missing")

    def test_recomputed_manifest_cannot_hide_a_changed_upstream_license(self):
        for name in bundle.PROJECT_LICENSES:
            with self.subTest(name=name):
                changed = complete({**self.files, name: b"Missing credit"})
                self.refuse(bundle.pack(NAME, changed), "upstream license contents")

    def test_the_folder_carries_the_version(self):
        name = "rustcapx-9.9.9-source"
        with self.assertRaises(ValueError):
            bundle.unpack(name, self.data)
        with self.assertRaisesRegex(ValueError, "another version"):
            bundle.unpack(name, bundle.pack(name, self.files))


class Checkout(unittest.TestCase):
    def setUp(self):
        TARGET.mkdir(exist_ok=True)
        self.root = self.temporary_folder()
        files = workspace()
        self.enterContext(mock.patch.object(bundle, "FIXTURE_SHA256", bundle.fixture_digest(files)))
        write(self.root, files)

    def temporary_folder(self):
        folder = tempfile.TemporaryDirectory(dir=TARGET)
        self.addCleanup(folder.cleanup)
        return Path(folder.name).resolve()

    def refuse(self, message):
        """The checkout is refused before the script writes anything."""
        with self.assertRaisesRegex(ValueError, message):
            bundle.create(self.root)
        self.assertFalse((self.root / "target").exists())

    def test_a_run_writes_the_zip_its_hash_and_a_copy(self):
        package = bundle.create(self.root)
        run = package.parent
        self.assertEqual(run.parent, self.root / "target")
        self.assertRegex(run.name, "^source-check-.")
        self.assertEqual(sorted(os.listdir(run)), [NAME, f"{NAME}.zip", f"{NAME}.zip.sha256"])
        digest = hashlib.sha256(package.read_bytes()).hexdigest()
        self.assertEqual((run / f"{NAME}.zip.sha256").read_bytes(),
                         f"{digest}  {NAME}.zip\n".encode())
        self.assertEqual(contents(run / NAME), complete(workspace()))

    def test_a_run_changes_nothing_that_exists(self):
        first = bundle.create(self.root)
        before = contents(self.root)
        second = bundle.create(self.root)
        after = contents(self.root)
        self.assertNotEqual(first.parent, second.parent)
        self.assertEqual({name: data for name, data in after.items() if name in before}, before)
        added = {"/".join(name.split("/")[:2]) for name in after.keys() - before.keys()}
        self.assertEqual(added, {f"target/{second.parent.name}"})
        with self.assertRaises(FileExistsError):
            bundle.write_new(first, b"")

    def test_the_same_files_give_the_same_zip(self):
        first = bundle.create(self.root)
        os.utime(self.root / "rust/build.rs", (1_000_000_000, 1_000_000_000))
        self.assertEqual(bundle.create(self.root).read_bytes(), first.read_bytes())
        # The copy is a checkout from which the same bundle can be made.
        self.assertEqual(bundle.collect(first.with_suffix("")), workspace())
        write(self.root, {"rust/build.rs": b"// changed\n"})
        self.assertNotEqual(bundle.create(self.root).read_bytes(), first.read_bytes())

    def test_build_output_and_unused_pictures_are_left_out(self):
        write(self.root, {
            "fixtures/recordings/ShortFile.csv": b"personal recording",
            "fixtures/overlay-templates/Private.json": b"private graphic",
            "fixtures/starter-designs/minimal.json": b"private layout",
            ".github/workflows/upload.yml": b"unreviewed workflow",
            "PRIVATE.md": b"not read", "review/notes.md": b"not read",
            "rust/host-sdk/target/debug/host.dll": b"MZ\0",
            "rust/tools/__pycache__/source_bundle.cpython-311.pyc": b"\0",
            "fixtures/overlay-templates/layout_basic.png": b"\x89PNG",
        })
        self.assertEqual(bundle.collect(self.root), workspace())
        toolchain = {bundle.TOOLCHAIN: b'[toolchain]\nchannel = "stable"\n'}
        write(self.root, toolchain)
        self.assertEqual(bundle.collect(self.root), {**workspace(), **toolchain})

    def test_a_target_folder_can_hold_source(self):
        copy = bundle.create(self.root).with_suffix("")
        test = {"rust/tests/target/main.rs": b"fn main() {}\n"}
        write(self.root, test)
        self.assertEqual(bundle.collect(self.root), {**workspace(), **test})
        write(copy, test)
        with self.assertRaisesRegex(ValueError, bundle.MANIFEST):
            bundle.verify(copy)

    def test_other_files_are_refused(self):
        for name in ("rust/capture.json", "rust/tests/data/run.csv", "rust/host-sdk/host.dll",
                     "rust/.env", "fixtures/synthetic/layouts/Mine.json",
                     "fixtures/synthetic/recordings/Mine.csv",
                     "fixtures/synthetic/designs/old/minimal.json",
                     "fixtures/synthetic/imports/Mine.csv"):
            with self.subTest(name):
                write(self.root, {name: b"{}"})
                self.refuse(f"do not belong(?s:.*)\n  {name}$")
                (self.root / name).unlink()
        write(self.root, {".cargo/config.toml": b""})
        self.refuse("access tokens")

    def test_missing_files_are_refused(self):
        (self.root / "rust/package.ps1").unlink()
        self.refuse("missing:\n  rust/package.ps1")

    def test_binary_files_and_paths_of_this_pc_are_refused(self):
        for data, message in ((b"MZ\0\0", "not UTF-8 text"), (b"MZ\x90", "not UTF-8 text"),
                              ("// text".encode("utf-16"), "not UTF-8 text"),
                              (f"// {self.root}\n".encode(), "a path of this PC")):
            with self.subTest(data):
                write(self.root, {"rust/src/lib.rs": data})
                self.refuse(message)

    def test_overwritten_recording_is_refused_before_packaging(self):
        write(self.root, {"fixtures/synthetic/recordings/SyntheticShort.csv": b"my-game.exe,123,private"})
        self.refuse("Unexpected fixture contents")

    def test_accepts_only_the_reviewed_example_renders(self):
        self.assertFalse(bundle.is_expected("docs/media/my-desktop.png"))
        write(self.root, {"docs/media/analysis-light.png": b"private desktop"})
        self.refuse("Unexpected preview contents")

    def test_even_an_allowed_font_name_requires_the_exact_typeface(self):
        write(self.root, {"rust/fonts/HostGrotesk-Text.ttf": b"MZ\0"})
        self.refuse("Unexpected font contents")

    def test_a_linked_folder_is_refused(self):
        outside = self.temporary_folder()
        write(outside, {"secret.rs": b"// private\n"})
        link_folder(outside, self.root / "rust/src/linked")
        self.refuse("This is a link")

    def test_a_link_above_a_fixture_folder_is_refused(self):
        outside = self.temporary_folder()
        (self.root / "fixtures").rename(outside / "fixtures")
        link_folder(outside / "fixtures", self.root / "fixtures")
        self.refuse("This is a link")

    def test_a_linked_target_folder_is_refused(self):
        outside = self.temporary_folder()
        link_folder(outside, self.root / "target")
        with self.assertRaisesRegex(ValueError, "This is a link"):
            bundle.create(self.root)
        self.assertEqual(os.listdir(outside), [])

    def test_local_smoke_only_uses_the_expected_build_directory(self):
        folder = self.root / "target/x86_64-pc-windows-msvc/release"
        with mock.patch.object(windows_build.verify, "smoke_programs") as run:
            with self.assertRaises(OSError):
                windows_build.smoke_local(self.root)
            run.assert_not_called()
            write(folder, {name: b"inert" for name in windows_build.verify.BINARIES})
            windows_build.smoke_local(self.root)
            run.assert_called_once_with(folder)
            folder.rename(folder.with_name("outside"))
            link_folder(folder.with_name("outside"), folder)
            with self.assertRaisesRegex(ValueError, "link"):
                windows_build.smoke_local(self.root)
            run.assert_called_once_with(folder)

    def test_a_linked_file_is_refused(self):
        try:
            os.symlink(self.root / "LICENSE", self.root / "rust/src/linked.rs")
        except OSError:
            self.skipTest("Links to files need developer mode or administrator rights")
        self.refuse("This is a link")

    def test_a_change_during_the_run_is_refused(self):
        collect = bundle.collect

        def collect_and_edit(root):
            files = collect(root)
            write(root, {"rust/build.rs": b"// edited meanwhile\n"})
            return files

        with mock.patch.object(bundle, "collect", collect_and_edit):
            self.refuse("Files changed")

    def test_a_zip_and_its_copy_can_be_checked_later(self):
        package = bundle.create(self.root)
        copy = package.with_suffix("")
        self.assertEqual(bundle.verify(package), complete(workspace()))
        write(copy, {"target/debug/rustcapx-cli.exe": b"MZ\0"})
        self.assertEqual(bundle.verify(copy), complete(workspace()))
        write(copy, {"rust/src/lib.rs": b"// changed by a test\n"})
        with self.assertRaisesRegex(ValueError, bundle.MANIFEST):
            bundle.verify(copy)
        with package.open("ab") as file:
            file.write(b"\0")
        with self.assertRaisesRegex(ValueError, "does not match its .sha256 file"):
            bundle.verify(package)

    def test_the_command_line(self):
        def run(*arguments):
            output = io.StringIO()
            with mock.patch.object(sys, "argv", ["source_bundle.py", *arguments]), \
                    mock.patch.object(bundle, "ROOT", self.root), redirect_stdout(output):
                bundle.main()
            return output.getvalue().splitlines()

        summary, package, copy = run()
        self.assertIn("rustcapx 1.2.3, rustcapx-host 0.1.0", summary)
        digest, path = package.split("  ")
        self.assertEqual(digest, hashlib.sha256(Path(path).read_bytes()).hexdigest())
        self.assertEqual(copy, "Extracted copy: " + path.removesuffix(".zip"))
        self.assertEqual(run("--verify", path), [summary, package])
        self.assertEqual(run("--verify", path.removesuffix(".zip")), [summary])
        with self.assertRaises(SystemExit) as stopped:
            run("--verify", path + ".missing")
        self.assertRegex(stopped.exception.code, "^source_bundle.py: ")


if __name__ == "__main__":
    unittest.main()

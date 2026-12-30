"""Offline tests for staging eframe. Use a tiny synthetic archive and a disposable cache."""
import hashlib
import io
import json
from pathlib import Path
import sys
import tarfile
import tempfile
import tomllib
import unittest
from unittest import mock

sys.dont_write_bytecode = True
import stage_eframe as stage


class StageEframeTests(unittest.TestCase):
    def setUp(self):
        target = stage.ROOT / "target"
        target.mkdir(exist_ok=True)
        scratch = tempfile.TemporaryDirectory(dir=target, prefix="test-eframe-")
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name).resolve()
        patch = mock.patch.object(stage, "ROOT", self.root)
        patch.start()
        self.addCleanup(patch.stop)
        self.out = self.root / "target" / "portable stage"
        cache = self.root / "cargo home" / "registry"
        self.manifest = cache / "src" / "index-id" / stage.CRATE / "Cargo.toml"
        self.archive = cache / "cache" / "index-id" / f"{stage.CRATE}.crate"
        self.lock = self.root / "Cargo.lock"
        self.review = self.root / "rust/notices/windows.json"
        for file in [self.manifest, self.archive, self.review]:
            file.parent.mkdir(parents=True)
        self.files = {
            "Cargo.toml": b'[package]\nname = "eframe"\nversion = "0.33.3"\n',
            ".cargo_vcs_info.json": b'{"git":{"sha1":"example"}}',
            "src/lib.rs": b"// unchanged\n",
            "LICENSE-MIT": b"example notice\n",
            stage.ICON: b"synthetic placeholder",
            stage.NATIVE: b"fn fallback() {\n" + stage.ORIGINAL + b"\n}\n",
        }
        self.manifest.write_bytes(self.files["Cargo.toml"])
        data = self.bundle()
        self.archive.write_bytes(data)
        digest = hashlib.sha256(data).hexdigest()
        self.lock.write_text('[[package]]\nname = "eframe"\nversion = "0.33.3"\n'
                             f'source = "{stage.REGISTRY}"\nchecksum = "{digest}"\n', "utf-8")
        self.review.write_text(json.dumps({"eframe 0.33.3": {"checksum": digest}}), "utf-8")

    def bundle(self, extra=None):
        buffer = io.BytesIO()
        with tarfile.open(fileobj=buffer, mode="w:gz") as archive:
            for name, data in self.files.items():
                member = tarfile.TarInfo(f"{stage.CRATE}/{name}")
                member.size = len(data)
                archive.addfile(member, io.BytesIO(data))
            if extra is not None:
                archive.addfile(extra)
        return buffer.getvalue()

    def test_only_the_icon_and_fallback_change(self):
        archive = self.archive.read_bytes()
        stage.stage(self.manifest, self.out)
        self.assertEqual(self.archive.read_bytes(), archive)
        self.assertEqual(self.manifest.read_bytes(), self.files["Cargo.toml"])
        config = tomllib.loads((self.out / "override.toml").read_text("utf-8"))
        folder = self.out / stage.CRATE
        self.assertEqual(config, {"paths": [folder.as_posix()]})
        expected = self.files.copy()
        del expected[stage.ICON]
        expected[stage.NATIVE] = b"fn fallback() {\n" + stage.REPLACEMENT + b"\n}\n"
        actual = {path.relative_to(folder).as_posix(): path.read_bytes()
                  for path in folder.rglob("*") if path.is_file()}
        self.assertEqual(actual, expected)
        self.assertNotIn(b"include_bytes!", actual[stage.NATIVE])
        self.assertIn(b"egui::IconData::default()", actual[stage.NATIVE])

    def test_changed_archive_lock_review_or_manifest_stops_before_writing(self):
        for file, change in (
            (self.archive, lambda data: data + b"changed"),
            (self.lock, lambda data: data.replace(b"registry+", b"git+")),
            (self.lock, lambda data: data.replace(b'checksum = "', b'checksum = "0')),
            (self.review, lambda data: data.replace(b'"checksum": "', b'"checksum": "0')),
            (self.manifest, lambda data: data + b"\n"),
        ):
            with self.subTest(file=file.name):
                previous = file.read_bytes()
                file.write_bytes(change(previous))
                with self.assertRaises(ValueError):
                    stage.stage(self.manifest, self.out)
                self.assertFalse(self.out.exists())
                file.write_bytes(previous)

    def test_unexpected_loader_or_missing_provenance_is_rejected(self):
        for copies in [0, 2]:
            self.files[stage.NATIVE] = stage.ORIGINAL * copies
            with self.assertRaisesRegex(ValueError, "fallback icon loader"):
                stage.portable_files(self.bundle())
        del self.files[".cargo_vcs_info.json"]
        with self.assertRaisesRegex(ValueError, "Incomplete"):
            stage.portable_files(self.bundle())

    def test_wrong_root_traversal_duplicates_and_links_are_rejected(self):
        link = tarfile.TarInfo(f"{stage.CRATE}/alias")
        link.type = tarfile.SYMTYPE
        link.linkname = "src/lib.rs"
        for extra in (tarfile.TarInfo("other/src.rs"), tarfile.TarInfo(f"{stage.CRATE}/../x"),
                      tarfile.TarInfo(f"{stage.CRATE}/cargo.toml"), link):
            with self.subTest(name=extra.name), self.assertRaisesRegex(ValueError, "archive member"):
                stage.portable_files(self.bundle(extra))

    def test_fixed_path_is_rechecked_without_overwriting_anything(self):
        with self.assertRaises(FileNotFoundError):
            stage.stage(self.manifest, self.out, check=True)
        self.assertFalse(self.out.exists())
        stage.stage(self.manifest, self.out, reuse_verified=True)
        crate = self.out / stage.CRATE
        config = self.out / "override.toml"
        before = config.stat().st_mtime_ns
        stage.stage(self.manifest, self.out, reuse_verified=True)
        stage.stage(self.manifest, self.out, check=True)
        self.assertEqual(before, config.stat().st_mtime_ns)
        for file in (config, crate / "src/lib.rs", crate / stage.NATIVE):
            original = file.read_bytes()
            file.write_bytes(b"changed")
            for mode in ({"check": True}, {"reuse_verified": True}):
                with self.subTest(file=file.name, mode=mode), self.assertRaises(ValueError):
                    stage.stage(self.manifest, self.out, **mode)
                self.assertEqual(file.read_bytes(), b"changed")
            file.write_bytes(original)
        (crate / "LICENSE-MIT").unlink()
        with self.assertRaisesRegex(ValueError, "Incomplete"):
            stage.stage(self.manifest, self.out, reuse_verified=True)

    def test_stable_copy_rejects_extra_files_folders_and_hard_links(self):
        stage.stage(self.manifest, self.out)
        crate = self.out / stage.CRATE
        extra = crate / "build.rs"
        extra.write_bytes(b"")
        with self.assertRaisesRegex(ValueError, "staged file"):
            stage.stage(self.manifest, self.out, reuse_verified=True)
        extra.unlink()
        extra.mkdir()
        with self.assertRaisesRegex(ValueError, "staged directory"):
            stage.stage(self.manifest, self.out, check=True)
        extra.rmdir()
        (self.root / "alias").hardlink_to(crate / "Cargo.toml")
        with self.assertRaisesRegex(ValueError, "staged file"):
            stage.stage(self.manifest, self.out, check=True)

    def test_destination_is_fresh_and_inside_target(self):
        for out in [self.root / "outside", self.root / "target", self.out / ".." / ".." / "outside"]:
            with self.subTest(out=out), self.assertRaises(ValueError):
                stage.stage(self.manifest, out)
        self.out.mkdir(parents=True)
        with self.assertRaises(FileExistsError):
            stage.stage(self.manifest, self.out)
        self.assertEqual(list(self.out.iterdir()), [])


if __name__ == "__main__":
    unittest.main()

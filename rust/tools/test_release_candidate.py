"""Exercise the local candidate and signing handoff with synthetic files and mocked trust."""
from contextlib import redirect_stderr, redirect_stdout
import io
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

sys.dont_write_bytecode = True
import release_candidate as candidate
import test_package as pe
import test_source_bundle as tree

package, source = candidate.package, candidate.source


class Candidates(unittest.TestCase):
    def setUp(self):
        target = candidate.ROOT / "target"
        target.mkdir(exist_ok=True)
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory(dir=target)))
        files = tree.workspace()
        for name in ("Cargo.lock", "rust/Cargo.toml"):
            files[name] = files[name].replace(b"1.2.3", b"9.9.9")  # Version in pe.write_package.
        files["rust/notices/manifest.json"] = b"[]"
        tree.write(self.root, files)
        docs = {name: self.root / path.relative_to(package.ROOT)
                for name, path in package.DOCUMENTS.items()}
        for path in docs.values():
            if not path.exists():
                path.write_bytes(b"test document\n")
        self.enterContext(mock.patch.object(source, "FIXTURE_SHA256", source.fixture_digest(files)))
        self.enterContext(mock.patch.object(candidate, "ROOT", self.root))
        self.enterContext(mock.patch.multiple(package, ROOT=self.root, DOCUMENTS=docs,
                                             check_resources=mock.Mock()))
        self.enterContext(mock.patch.object(candidate.review_licenses, "ROOT", self.root))
        self.review = self.enterContext(mock.patch.object(candidate.review_licenses, "review"))
        self.enterContext(mock.patch.object(package.subprocess, "run",
                                            side_effect=AssertionError("Started a process")))
        self.enterContext(mock.patch.object(pe, "FINGERPRINT", package.source_fingerprint()))
        self.preview = pe.write_package(self.root, "unsigned", pe.UNSIGNED, "none")
        self.output = self.enterContext(redirect_stdout(io.StringIO()))
        candidate.main(["prepare", str(self.preview)])
        self.folder = Path(self.output.getvalue().splitlines()[-1])

    def release(self, programs=pe.SIGNED, publisher=pe.PUBLISHER, path=None):
        if path is None:
            path = pe.write_package(self.root, "signed", programs, publisher)
        receipt = self.root / "verification.txt"
        receipt.write_bytes((
            f"Verified {len(package.FILES)} files, 1 dependency entries and source fingerprint\r\n"
            f"The programs are signed and timestamped by {pe.PUBLISHER}\r\n"
            f"{package.sha(path.read_bytes())}  {path.name}\r\n"
        ).encode("utf-8-sig"))
        return ["release", str(self.folder), str(path), "--publisher-thumbprint", pe.PUBLISHER.lower(),
                "--verification-report", str(receipt), "--verification-sha256",
                package.sha(receipt.read_bytes()), "--licenses-reviewed", "--evidence-reviewed",
                "--permission-to-release", "--manifest-sha256",
                package.sha((self.folder / candidate.MANIFEST).read_bytes())]

    def refuse(self, reason, *args):
        with self.assertRaisesRegex(SystemExit, reason):
            candidate.main(list(map(str, args)))

    @staticmethod
    def rewrite_info(path, old, new):
        files, *_ = candidate.review_licenses.read_package(path)
        files["BUILD-INFO.txt"] = files["BUILD-INFO.txt"].replace(old, new, 1)
        files["SHA256SUMS.txt"] = "".join(
            f"{package.sha(files[name])}  {name}\n" for name in sorted(files) if name != "SHA256SUMS.txt"
        ).encode()
        data = source.pack(path.stem, files)
        path.write_bytes(data)
        Path(f"{path}.sha256").write_bytes(source.sidecar(path.name, data))

    def handoff(self, programs=pe.SIGNED):
        # Add the review note from package.ps1 to the minimal PE test fixture.
        note = b"Local build. Signing, hardware validation and redistribution review remain open."
        self.rewrite_info(self.preview, b"\n", b"\n\n" + note + b"\n\n")
        self.folder = candidate.prepare(self.preview)
        pin = package.sha((self.folder / candidate.MANIFEST).read_bytes()).upper()
        inputs = self.root / "returned"
        tree.write(inputs, programs)
        return ["assemble-signed", str(self.folder), str(inputs), "--manifest-sha256", pin,
                "--publisher-thumbprint", pe.PUBLISHER.lower()]

    def test_export_requires_the_independent_pin_and_writes_only_unsigned_programs(self):
        pin = package.sha((self.folder / candidate.MANIFEST).read_bytes())
        args = ["export-signing", str(self.folder), "--manifest-sha256"]
        for value in ("", "0" * 64, pin[:32]):
            self.refuse("independently pinned", *args, value)
        self.assertFalse(list(self.folder.parent.glob("signing-inputs-*")))
        before = tree.contents(self.folder)
        paths = set()
        for _ in range(2):
            candidate.main(args + [pin])
            path = Path(self.output.getvalue().splitlines()[-1])
            self.assertEqual(path.parent, self.folder.parent)
            self.assertEqual(tree.contents(path), pe.UNSIGNED)
            paths.add(path)
        self.assertEqual(len(paths), 2)
        self.assertEqual(tree.contents(self.folder), before)

    def test_handoff_rejects_a_verifier_result_from_a_different_read(self):
        pin = package.sha((self.folder / candidate.MANIFEST).read_bytes())
        files = package.verify(self.preview)
        files["rustcap.exe"] = pe.program("rustcap.exe", b"different")
        with mock.patch.object(package, "verify", return_value=files):
            self.refuse("changed during verification", "export-signing", self.folder, "--manifest-sha256", pin)

    def test_only_the_verified_bytes_are_packaged_and_still_need_a_release_review(self):
        args = self.handoff()
        before = tree.contents(self.folder)
        unsigned = package.verify(self.preview)

        def verify_once(programs, publisher):
            self.assertEqual((programs, publisher), (pe.SIGNED, pe.PUBLISHER))
            self.assertFalse(list(self.folder.parent.glob("signed-preview-*")))
            (Path(args[2]) / "rustcap.exe").write_bytes(b"changed after verification")

        with mock.patch.object(package, "check_publisher", side_effect=verify_once) as trust:
            candidate.main(args)
            trust.assert_called_once()
        path = Path(self.output.getvalue().splitlines()[-1])
        self.assertEqual(path.name, "rustcap-9.9.9-x64-signed-preview.zip")
        self.assertEqual(set(tree.contents(path.parent)), {path.name, path.name + ".sha256"})
        self.assertEqual(tree.contents(self.folder), before)
        self.review.assert_not_called()
        with mock.patch.object(package, "check_publisher") as trust:
            signed = package.verify(path, pe.PUBLISHER)
            trust.assert_called_once_with(pe.SIGNED, pe.PUBLISHER)
        for name, body in signed.items():
            if name not in ("BUILD-INFO.txt", "SHA256SUMS.txt"):
                self.assertEqual(body, pe.SIGNED.get(name, unsigned[name]))
        info = signed["BUILD-INFO.txt"].decode()
        self.assertTrue(info.startswith("RustCap 9.9.9, signed preview\n\nHardware validation"))
        self.assertNotIn("Local build", info)
        candidate.main(self.release(path=path))
        self.review.assert_called_once_with(path)

    def test_untrusted_returns_cannot_produce_a_signed_zip(self):
        args = self.handoff()
        folder = Path(args[2])
        name = "rustcap.exe"
        file = folder / name
        self.refuse("independently pinned", *args[:4], "f" * 64, *args[5:])
        file.unlink()
        self.refuse("exactly the three", *args)
        file.mkdir()
        self.refuse("regular, unlinked", *args)
        file.rmdir()
        file.hardlink_to(folder / "rustcap-cli.exe")
        self.refuse("regular, unlinked", *args)
        file.unlink()
        for reason, content in (("is not signed", pe.UNSIGNED[name]),
                                ("does not have a DOS header", b"broken"),
                                ("differs from the reviewed preview", pe.sign(pe.program(name, b"other"))),
                                ("other data behind", pe.sign(pe.UNSIGNED[name], b"hidden"))):
            file.write_bytes(content)
            self.refuse(reason, *args)
        file.write_bytes(pe.SIGNED[name])
        (folder / "BUILD-INFO.txt").write_bytes(b"Untrusted metadata")
        self.refuse("exactly the three", *args)
        self.assertFalse(list(self.folder.parent.glob("signed-preview-*")))

    def test_handoff_refuses_redirected_paths_even_above_the_executable_folder(self):
        args = self.handoff()
        link = self.root / "link"
        tree.link_folder(self.root / "target", link)
        args[1] = str(link / self.folder.name)
        self.refuse("link or a special file", *args)
        args[1] = str(self.folder)
        link = self.root / "signed-link"
        tree.link_folder(Path(args[2]), link)
        args[2] = str(link)
        self.refuse("link or a special file", *args)

    def test_failure_to_confirm_windows_trust_leaves_no_zip(self):
        args = self.handoff()
        with mock.patch.object(package, "check_publisher", side_effect=ValueError("Revocation unavailable")):
            self.refuse("Revocation unavailable", *args)
        self.assertFalse(list(self.folder.parent.glob("signed-preview-*")))

    def test_handoff_flags_are_required_and_cannot_be_abbreviated(self):
        args = self.handoff()
        for cmd in (args[:3] + args[5:], args[:5], args[:3] + ["--manifest"] + args[4:],
                    args[:5] + ["--publisher", pe.PUBLISHER], args[:6] + ["bad"],
                    ["export-signing", args[1]]):
            with redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as end:
                candidate.main(cmd)
            self.assertEqual(end.exception.code, 2)

    def test_prepare_and_recheck_leave_a_local_preview(self):
        self.assertEqual(self.folder.parent, self.root / "target")
        self.assertEqual(len(list(self.folder.iterdir())), 5)
        self.assertIn("Unsigned local preview only", self.output.getvalue())
        before = tree.contents(self.folder)
        candidate.main(["check", str(self.folder)])
        self.assertEqual(before, tree.contents(self.folder))
        self.assertNotEqual(candidate.prepare(self.preview), self.folder)
        self.assertEqual(before, tree.contents(self.folder))
        self.refuse("unsigned preview ZIP", "prepare", self.release()[2])

    def test_checks_fail_on_modified_inputs_even_with_a_fresh_sidecar(self):
        portable = self.folder / self.preview.name
        portable.write_bytes(portable.read_bytes() + b"other bytes")
        self.refuse("Sidecar mismatch", "check", self.folder)
        Path(f"{portable}.sha256").write_bytes(source.sidecar(portable.name, portable.read_bytes()))
        self.refuse("manifest mismatch", "check", self.folder)

    def test_changed_checkout_and_extra_files_are_refused(self):
        (self.root / "README.md").write_bytes(b"Different source-only file")
        self.refuse("Source ZIP differs", "check", self.folder)
        (self.folder / "private.log").write_bytes(b"")
        self.refuse("unexpected candidate", "check", self.folder)

    def test_missing_or_edited_manifest_never_counts_as_a_finished_run(self):
        path = self.folder / candidate.MANIFEST
        path.write_bytes(b"{}")
        self.refuse("manifest mismatch", *self.release())
        path.unlink()
        self.refuse("Missing", "check", self.folder)

    def test_build_inputs_excluded_from_source_zip_are_detected(self):
        tree.write(self.root, {"rust/tools/__pycache__/unexpected.pyc": b"cache"})
        with mock.patch.object(pe, "FINGERPRINT", package.source_fingerprint()):
            preview = pe.write_package(self.root, "unsigned", pe.UNSIGNED, "none")
        self.refuse("Portable build inputs differ", "prepare", preview)
        self.assertEqual(list((self.root / "target").glob("*/CANDIDATE.json")),
                         [self.folder / candidate.MANIFEST])

    def test_offline_comparison_only_uses_pinned_evidence(self):
        args = self.release()
        before = tree.contents(self.root)
        candidate.main(args)
        self.review.assert_called_once_with(Path(args[2]))
        self.assertIn("No fresh trust check", self.output.getvalue())
        self.assertEqual(tree.contents(self.root), before)

    def test_release_rejects_a_new_source_zip_even_when_the_build_is_unchanged(self):
        args = self.release()
        # The root README travels with the sources but is outside the build fingerprint.
        (self.root / "README.md").write_bytes(b"Different release instructions\n")
        updated = candidate.prepare(self.preview)
        self.assertEqual(package.source_fingerprint(), pe.FINGERPRINT)
        args[1] = str(updated)
        self.refuse("independently pinned", *args)
        self.review.assert_not_called()

    def test_release_requires_the_exact_reviewed_target_even_with_a_fresh_report(self):
        for new_target, reason in (
            (package.GNULLVM_TARGET, "target differs"),
            (package.MSVC_TARGET + "\n" + package.GNULLVM_TARGET, "ambiguous Windows build target"),
            ("", "ambiguous Windows build target"),
        ):
            with self.subTest(target=new_target):
                path = pe.write_package(self.root, "signed", pe.SIGNED, pe.PUBLISHER)
                self.rewrite_info(path, package.MSVC_TARGET.encode(), new_target.encode())
                self.refuse(reason, *self.release(path=path))
        self.review.assert_not_called()

    def test_a_license_check_failure_blocks_release(self):
        self.review.side_effect = ValueError("Unlisted notice")
        self.refuse("Unlisted notice", *self.release())

    def test_every_release_requirement_is_explicit_and_cannot_be_abbreviated(self):
        args = self.release()
        for start, count in ((3, 2), (5, 2), (7, 2), (9, 1), (10, 1), (11, 1), (12, 2)):
            with self.subTest(args[start]), redirect_stderr(io.StringIO()), \
                    self.assertRaises(SystemExit) as end:
                candidate.main(args[:start] + args[start + count:])
            self.assertEqual(end.exception.code, 2)
        for index, replacement in ((4, ""), (4, "bad"), (10, "--evidence"), (12, "--manifest")):
            with redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as end:
                candidate.main(args[:index] + [replacement] + args[index+1:])
            self.assertEqual(end.exception.code, 2)

    def test_unsigned_package_and_wrong_publisher_never_pass_release(self):
        args = self.release()
        args[2] = str(self.preview)
        self.refuse("separate signed", *args)
        args = self.release()
        args[4] = pe.OTHER
        self.refuse("pinned publisher", *args)
        self.refuse("unexpected Authenticode publisher", *self.release(publisher=pe.OTHER))
        self.refuse("is not signed", *self.release(pe.UNSIGNED))

    def test_modified_report_and_stale_zip_are_refused(self):
        args = self.release()
        receipt = Path(args[6])
        receipt.write_bytes(b"Success!\n")
        self.refuse("independently pinned", *args)
        args[8] = package.sha(receipt.read_bytes())
        self.refuse("successful verify_package", *args)
        args = self.release()
        path = Path(args[2])
        path.write_bytes(path.read_bytes() + b"changed")
        Path(f"{path}.sha256").write_bytes(source.sidecar(path.name, path.read_bytes()))
        self.refuse("successful verify_package", *args)

    def test_a_different_signed_program_is_refused_even_with_a_matching_report(self):
        name = "rustcap-cli.exe"
        changed = pe.SIGNED | {name: pe.sign(pe.program(name, b"different build"))}
        self.refuse("differs from the reviewed preview", *self.release(changed))


if __name__ == "__main__":
    unittest.main()

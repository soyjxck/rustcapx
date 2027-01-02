"""Exercise the local candidate and signing handoff with synthetic files and mocked trust."""
from contextlib import redirect_stderr, redirect_stdout
import io
from pathlib import Path
import subprocess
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
        files["rust/notices/windows.json"] = b"{}"  # No Git revisions reviewed in this checkout.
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
        files["rustcapx.exe"] = pe.program("rustcapx.exe", b"different")
        with mock.patch.object(package, "verify", return_value=files):
            self.refuse("changed during verification", "export-signing", self.folder, "--manifest-sha256", pin)

    def test_only_the_verified_bytes_are_packaged_and_still_need_a_release_review(self):
        args = self.handoff()
        before = tree.contents(self.folder)
        unsigned = package.verify(self.preview)

        def verify_once(programs, publisher):
            self.assertEqual((programs, publisher), (pe.SIGNED, pe.PUBLISHER))
            self.assertFalse(list(self.folder.parent.glob("signed-preview-*")))
            (Path(args[2]) / "rustcapx.exe").write_bytes(b"changed after verification")

        with mock.patch.object(package, "check_publisher", side_effect=verify_once) as trust:
            candidate.main(args)
            trust.assert_called_once()
        path = Path(self.output.getvalue().splitlines()[-1])
        self.assertEqual(path.name, "rustcapx-9.9.9-x64-signed-preview.zip")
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
        self.assertTrue(info.startswith("RustCapX 9.9.9, signed preview\n\nHardware validation"))
        self.assertNotIn("Local build", info)
        candidate.main(self.release(path=path))
        self.review.assert_called_once_with(path)

    def test_untrusted_returns_cannot_produce_a_signed_zip(self):
        args = self.handoff()
        folder = Path(args[2])
        name = "rustcapx.exe"
        file = folder / name
        self.refuse("independently pinned", *args[:4], "f" * 64, *args[5:])
        file.unlink()
        self.refuse("exactly the three", *args)
        file.mkdir()
        self.refuse("regular, unlinked", *args)
        file.rmdir()
        file.hardlink_to(folder / "rustcapx-cli.exe")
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

    @mock.patch.object(package, "windows_inventory", return_value={})
    def test_unreviewed_git_inputs_block_candidate_and_release_before_handoff(self, _inventory):
        release = self.release()
        tree.write(self.root, {"Cargo.lock": (source.ROOT / "Cargo.lock").read_bytes()})
        before = tree.contents(self.root)
        for command in (("prepare", self.preview), ("check", self.folder), release):
            self.refuse("GPUI packaging is blocked", *command)
        self.review.assert_not_called()
        self.assertEqual(tree.contents(self.root), before)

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

    def beta(self):
        folder = self.root / "beta"
        path = folder / self.preview.name
        tree.write(folder, {
            path.name: (self.folder / path.name).read_bytes(),
            path.name + ".sha256": (self.folder / (path.name + ".sha256")).read_bytes(),
            path.name + ".sig": b"s" * 64,
        })
        pin = package.sha((self.folder / candidate.MANIFEST).read_bytes())
        return ["check-beta", str(self.folder), str(path), "--manifest-sha256", pin]

    def verified(self):
        digest = package.sha(self.preview.read_bytes())
        output = f"RustCapX project signature verified for {digest}  {self.preview.name}\r\n"
        return subprocess.CompletedProcess([], 0, output.encode(), b"")

    def test_project_beta_checks_the_exact_zip_offline_without_declaring_approval(self):
        args = self.beta()
        before = tree.contents(self.root)

        def verify(script, flag, parameter, snapshot):
            self.assertEqual(script, self.root / "rust/tools/sign_update.ps1")
            self.assertEqual((flag, parameter), ("-Verify", "-Package"))
            self.assertEqual(snapshot.parent.parent, self.root / "target")
            self.assertEqual(tree.contents(snapshot.parent), tree.contents(Path(args[2]).parent))
            return self.verified()

        with mock.patch.object(package, "run_powershell", side_effect=verify) as verifier:
            candidate.main(args)
            verifier.assert_called_once()
        self.review.assert_called_once_with(verifier.call_args.args[-1])
        self.assertIn("Technical check only. Distribution has not been approved", self.output.getvalue())
        self.assertIn("no Authenticode publisher", self.output.getvalue())
        self.assertIn(f"{package.sha(b's' * 64)}  {self.preview.name}.sig", self.output.getvalue())
        self.assertEqual(tree.contents(self.root), before)

    def test_beta_release_requires_the_pin_and_all_review_declarations(self):
        check = self.beta()
        release = ["release-beta", *check[1:], "--licenses-reviewed", "--evidence-reviewed",
                   "--permission-to-release"]
        for cmd in (check[:3], check[:3] + ["--manifest", check[4]], check + ["--licenses-reviewed"],
                    release[:3] + release[5:], release[:5] + release[6:], release[:6] + release[7:],
                    release[:7], release[:7] + ["--permission"]):
            with self.subTest(cmd), redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as end:
                candidate.main(cmd)
            self.assertEqual(end.exception.code, 2)
        with mock.patch.object(package, "run_powershell", return_value=self.verified()) as verifier:
            candidate.main(release)
            verifier.assert_called_once()
        self.assertIn("declared by the caller", self.output.getvalue())
        self.review.side_effect = ValueError("Notice omitted")
        with mock.patch.object(package, "run_powershell", return_value=self.verified()):
            self.refuse("Notice omitted", *release)

    def test_beta_requires_all_and_only_the_candidate_assets_with_a_trusted_pin(self):
        args = self.beta()
        path = Path(args[2])
        self.refuse("independently pinned", *args[:4], "f" * 64)
        self.refuse("unsigned preview ZIP", *args[:2], self.release()[2], *args[3:])
        for file in list(path.parent.iterdir()):
            data = file.read_bytes()
            file.unlink()
            self.refuse("Expected only the beta ZIP", *args)
            file.write_bytes(data)
        (path.parent / "extra").write_bytes(b"private")
        self.refuse("Expected only the beta ZIP", *args)
        self.review.assert_not_called()

    def test_beta_rejects_a_changed_zip_with_a_fresh_sidecar_and_stale_signatures(self):
        args = self.beta()
        path = Path(args[2])
        signature = Path(f"{path}.sig")
        for size in (0, 63, 65):
            signature.write_bytes(b"s" * size)
            self.refuse("size|64-byte", *args)
        signature.write_bytes(b"s" * 64)
        sidecar = Path(f"{path}.sha256")
        sidecar.write_bytes(b"stale")
        self.refuse("sidecar mismatch", *args)
        path.write_bytes(path.read_bytes() + b"different ZIP")
        sidecar.write_bytes(source.sidecar(path.name, path.read_bytes()))
        self.refuse("differs from the pinned candidate", *args)
        self.review.assert_not_called()

    def test_beta_rejects_links_and_verifier_failure_or_unrelated_success(self):
        args = self.beta()
        valid = self.verified().stdout
        for result in (subprocess.CompletedProcess([], 1, valid, b""),
                       subprocess.CompletedProcess([], 0, b"", b""),
                       subprocess.CompletedProcess([], 0, b"stale", b""),
                       subprocess.CompletedProcess([], 0, valid + valid, b""),
                       subprocess.CompletedProcess([], 0, valid, b"failure")):
            with mock.patch.object(package, "run_powershell", return_value=result):
                self.refuse("Project signature verification", *args)
        signature = Path(args[2] + ".sig")
        (self.root / "linked").hardlink_to(signature)
        self.refuse("regular, unlinked", *args)
        link = self.root / "folder-link"
        tree.link_folder(signature.parent, link)
        self.refuse("link or a special file", *args[:2], link / self.preview.name, *args[3:])
        self.review.assert_not_called()

    def test_beta_refuses_signature_replacement_during_review(self):
        args = self.beta()

        def replace(snapshot):
            Path(args[2] + ".sig").write_bytes(b"x" * 64)
            self.assertEqual(Path(f"{snapshot}.sig").read_bytes(), b"s" * 64)

        self.review.side_effect = replace
        with mock.patch.object(package, "run_powershell", return_value=self.verified()):
            self.refuse("Beta files changed during verification", *args)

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
        name = "rustcapx-cli.exe"
        changed = pe.SIGNED | {name: pe.sign(pe.program(name, b"different build"))}
        self.refuse("differs from the reviewed preview", *self.release(changed))


if __name__ == "__main__":
    unittest.main()

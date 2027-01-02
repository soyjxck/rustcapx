"""Negative tests for package signing. They need no certificate, key, network or build.

The programs in these tests are a few header fields without code, and their signatures are filler
that Windows would never accept. The PowerShell functions of package.ps1 and verify_signing.ps1 are
tested by test_package_signing.ps1, which one of the tests runs.

RUSTCAPX_WINDOWS_TRUST=1 adds tests that let Windows judge real files: the signed PE file named by
RUSTCAPX_SIGNED_SAMPLE and the signtool of the installed SDK. They read the trusted roots of this PC and go online for
revocation. They use no certificate of yours, sign nothing and start neither file.
"""
from contextlib import redirect_stderr, redirect_stdout
import hashlib
import io
import json
import os
from pathlib import Path
import re
import struct
import subprocess
import sys
import tempfile
import unittest
from unittest import mock
import zipfile

sys.dont_write_bytecode = True
import verify_package as package

PE = 0x80
CHECKSUM, ENTRY = PE + 24 + 64, PE + 24 + 144
PUBLISHER = "0123456789ABCDEF0123456789ABCDEF01234567"
OTHER = "FEDCBA9876543210FEDCBA9876543210FEDCBA98"
FINGERPRINT = "5" * 64
WINDOWS_TRUST = os.environ.get("RUSTCAPX_WINDOWS_TRUST") == "1"


def version_block(kind, *texts, copyright=True):
    """The parts of a version resource of 0.2.0 that check_version reads."""
    block = bytearray(40)
    block[6:38] = "VS_VERSION_INFO\0".encode("utf-16-le")
    block += struct.pack("<13I", 0xfeef04bd, 0x10000, 2, 0, 2, 0,
                         0x3f, 2, 0x40004, kind, 0, 0, 0)
    if copyright:
        texts += ("LegalCopyright", "Copyright (c) 2026 RustCapX contributors")
    block += "\0".join((*texts, "0.2.0", "")).encode("utf-16-le")
    struct.pack_into("<HHH", block, 0, len(block), 52, 0)
    return block


class VersionTests(unittest.TestCase):
    def test_file_type_and_linked_versions_must_match_the_project(self):
        for name, kind in (("rustcapx-cli.exe", 1), ("rustcapx_host.dll", 2)):
            block = version_block(kind, "RustCapX", name)
            package.check_version(name, block, "0.2.0")
            with self.assertRaisesRegex(ValueError, "missing LegalCopyright"):
                package.check_version(name, version_block(kind, "RustCapX", name, copyright=False), "0.2.0")
            for offset in (0, 6, 40, 48, 56, 76):
                bad = bytearray(block)
                bad[offset] ^= 1
                with self.subTest(name=name, offset=offset), self.assertRaises(ValueError):
                    package.check_version(name, bad, "0.2.0")
            with self.assertRaises(ValueError):
                package.check_version(name, block, "0.1.0")

    def test_product_and_file_have_to_carry_the_names_of_rustcapx(self):
        name = "rustcapx-cli.exe"
        for reason, *texts in (("missing RustCapX", "CapFrameX Rust", name),
                               ("missing rustcapx-cli.exe", "RustCapX", "cfx.exe"),
                               ("original app", "RustCapX", name, "CapFrameX command line")):
            with self.subTest(reason), self.assertRaisesRegex(ValueError, reason):
                package.check_version(name, version_block(1, *texts), "0.2.0")


def program(name, content=b"", *, libraries=(b"KERNEL32.dll",), size=1004):
    """The header fields that the checks read. Signing has to fill up this odd size."""
    data = bytearray(size)
    data[:2] = b"MZ"
    struct.pack_into("<I", data, 0x3C, PE)
    data[PE:PE+6] = b"PE\0\0\x64\x86"
    struct.pack_into("<H", data, PE + 6, 1)
    struct.pack_into("<H", data, PE + 20, 240)
    struct.pack_into("<H", data, PE + 24, 0x20B)
    struct.pack_into("<H", data, PE + 24 + 68, package.BINARIES[name])
    struct.pack_into("<I", data, PE + 24 + 108, 16)
    # One file-backed section, beginning at file offset 512 and RVA 4096.
    struct.pack_into("<III", data, PE + 24 + 240 + 12, 4096, len(data) - 512, 512)
    struct.pack_into("<II", data, PE + 24 + 120, 4096 + 128, 20 * (len(libraries) + 1))
    cursor = 640 + 20 * (len(libraries) + 1)
    for i, dll in enumerate(libraries):
        struct.pack_into("<II", data, 640 + i * 20 + 12, 4096 + cursor - 512, 4096)
        data[cursor:cursor + len(dll)] = dll
        cursor += len(dll) + 1
    text = name.encode() + content
    data[600:600+len(text)] = text
    return bytes(data)


class PortableImports(unittest.TestCase):
    name = "rustcapx.exe"
    ucrt = b"API-MS-WIN-CRT-runtime-l1-1-0.dll"

    def check(self, data, mingw=False):
        package.check_imports(self.name, data, PE, llvm_mingw=mingw)

    def test_packager_and_verifier_approve_the_same_windows_dlls(self):
        script = (package.ROOT / "rust/package.ps1").read_text("utf-8")
        names = script.partition("$windowsLibraries = @(")[2].partition(")")[0]
        self.assertEqual(package.SYSTEM_DLLS, set(re.findall(r"'([a-z0-9_]+)'", names)))

    def test_crt_selection_follows_actual_imports(self):
        common = (b"KeRnEl32.dll", b"api-ms-win-core-synch-l1-2-0.dll")
        for mingw in (True, False):
            with self.subTest(mingw=mingw):
                payload = program(self.name, libraries=common + ((self.ucrt,) if mingw else ()))
                self.check(payload, mingw)
                with self.assertRaisesRegex(ValueError, "runtime imports"):
                    self.check(payload, not mingw)
        with self.assertRaisesRegex(ValueError, "runtime imports"):
            self.check(program(self.name, self.ucrt), True)

    def test_unexpected_direct_and_delay_dependencies(self):
        for dll in (b"VCRUNTIME140.dll", b"libunwind.dll", b"ucrtbase.dll", b"msvcrt.dll",
                    b"api-ms-win-crt-unknown.dll", b"api-ms-win-core-synch-l1-2-0.dll.exe"):
            with self.subTest(dll=dll), self.assertRaisesRegex(ValueError, "unexpected DLL"):
                self.check(program(self.name, libraries=(self.ucrt, dll)), True)
        for pair in ((4096, 0), (0, 32), (4096, 32)):
            data = bytearray(program(self.name))
            struct.pack_into("<II", data, PE + 24 + 112 + 13 * 8, *pair)
            with self.subTest(pair=pair), self.assertRaisesRegex(ValueError, "delay-loaded"):
                self.check(data)

    def test_incomplete_descriptors_and_invalid_rvas_are_rejected(self):
        for offset, value in ((PE + 24 + 108, 13), (PE + 24 + 120, 1), (PE + 24 + 124, 41),
                              (640 + 12, 0), (640 + 16, 0), (640 + 12, 9999), (660, 1)):
            data = bytearray(program(self.name))
            struct.pack_into("<I", data, offset, value)
            with self.subTest(offset=offset, value=value), self.assertRaises(ValueError):
                self.check(data)
        data = bytearray(program(self.name))
        data[680:] = b"A" * (len(data) - 680)
        with self.assertRaisesRegex(ValueError, "unterminated DLL"):
            self.check(data)


def image_hash(data):
    """The Authenticode hash of an unsigned file, worked out apart from verify_package."""
    kept = data[:CHECKSUM] + data[CHECKSUM+4:ENTRY] + data[ENTRY+8:]
    return hashlib.sha256(kept + bytes(-len(data) % 8)).hexdigest()


def sign(data, behind=b""):
    """Add what signtool adds to a file. The signature is filler around the right hash."""
    content = b"\x04\x20" + bytes.fromhex(image_hash(data)) + b"filler" * 50
    entry = b"\x30\x82" + struct.pack(">H", len(content)) + content + behind
    entry += bytes(-len(entry) % 8)
    signed = bytearray(data + bytes(-len(data) % 8))
    struct.pack_into("<I", signed, CHECKSUM, 0xBEEF)
    struct.pack_into("<II", signed, ENTRY, len(signed), len(entry) + 8)
    return bytes(signed) + struct.pack("<IHH", len(entry) + 8, 0x200, 2) + entry


UNSIGNED = {name: program(name) for name in package.BINARIES}
SIGNED = {name: sign(data) for name, data in UNSIGNED.items()}


def write_package(folder, kind, programs, publisher, late=None, *, omit_notice=None):
    """Write a package that is right in everything but its programs and what it says about them.

    late replaces files after SHA256SUMS.txt was made.
    """
    stem = f"rustcapx-9.9.9-x64-{kind}-preview"
    files = {name: path.read_bytes() for name, path in package.DOCUMENTS.items()} | programs
    files["RUST-STD-COPYRIGHT.html"] = b"notices"
    files["DEPENDENCIES.tsv"] = (b"name\tversion\tlicense\tlicense files\n"
                                 b"example\t1.0.0\tMIT\tLICENSE\n")
    texts = [(package.ROOT / name).read_bytes() for name in package.PORTABLE_NOTICES if name != omit_notice]
    files["THIRD-PARTY-LICENSES.txt"] = b"\n" + b"\n".join(texts) + b"\n" + package.MISSING.encode() + b"\nnone\n"
    files["THIRD-PARTY-LICENSES.txt"] += (package.ROOT / "rust/fonts/OFL-HostGrotesk.txt").read_bytes()
    lines = [f"RustCapX 9.9.9, {kind} preview", f"Source fingerprint: {FINGERPRINT}",
             "Target: x86_64-pc-windows-msvc, release profile, static C runtime",
             f"Authenticode publisher: {publisher}",
             *(f"{image_hash(data)}  {name}" for name, data in UNSIGNED.items())]
    files["BUILD-INFO.txt"] = "\n".join(lines).encode()
    files["SHA256SUMS.txt"] = "\n".join(
        f"{package.sha(files[name])}  {name}" for name in sorted(files)).encode()
    path = Path(folder, f"{stem}.zip")
    with zipfile.ZipFile(path, "w") as archive:
        for name, data in (files | (late or {})).items():
            archive.writestr(f"{stem}/{name}", data)
    Path(f"{path}.sha256").write_text(f"{package.sha(path.read_bytes())}  {path.name}\n", "utf-8")
    return path


class PackageTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory(prefix="rustcapx-", ignore_cleanup_errors=True)
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        # These synthetic signing cases exercise the legacy registry-only path.
        lock = self.folder / "Cargo.lock"
        lock.write_text('[[package]]\nname = "rustcapx"\nversion = "9.9.9"\n', "utf-8")
        self.enterContext(mock.patch.dict(package.DOCUMENTS, {"Cargo.lock": lock}))
        # Icons and version resources are not the subject here. Windows is only asked where a test
        # expects it, so a wrong package that gets as far as PowerShell fails the test.
        self.powershell = mock.Mock(side_effect=AssertionError("PowerShell was started"))
        for name, stand_in in {"check_resources": mock.Mock(), "run_powershell": self.powershell,
                               "source_fingerprint": lambda: FINGERPRINT}.items():
            patch = mock.patch.object(package, name, stand_in)
            patch.start()
            self.addCleanup(patch.stop)

    def windows_answers(self, change=lambda lines: lines, code=0, error=b""):
        """Answer like verify_signing.ps1 for programs that pass, or with what change makes of it."""
        def answer(script, *arguments):
            self.assertEqual(script, package.SIGNATURE_CHECK)
            given = dict(zip(arguments[::2], arguments[1::2]))
            lines = [{"file": file.name, "sha256": package.sha(file.read_bytes()),
                      "publisher": given["-ExpectedThumbprint"]}
                     for file in sorted(Path(given["-SignedFolder"]).iterdir())]
            output = "".join(json.dumps(line) + "\r\n" for line in change(lines))
            return subprocess.CompletedProcess([], code, output.encode(), error)
        self.powershell.side_effect = answer

    def verify(self, path, publisher=None):
        with redirect_stdout(io.StringIO()) as output:
            package.verify(path, publisher)
        return output.getvalue()

    def refuse(self, reason, path, publisher=None):
        with self.assertRaisesRegex(ValueError, reason):
            self.verify(path, publisher)

    def refuse_signed(self, reason, changed):
        """Refuse a signed package in which some programs are replaced."""
        path = write_package(self.folder, "signed", SIGNED | changed, PUBLISHER)
        self.refuse(reason, path, PUBLISHER)


class Modes(PackageTest):
    """The caller decides what has to be proven. A package cannot talk the check into less."""

    @mock.patch.object(package, "windows_inventory", return_value={})
    def test_gpui_lock_cannot_use_legacy_notices_or_reach_publisher_checks(self, _inventory):
        package.DOCUMENTS["Cargo.lock"].write_bytes((package.ROOT / "Cargo.lock").read_bytes())
        for kind, programs, publisher in (("unsigned", UNSIGNED, None), ("signed", SIGNED, PUBLISHER)):
            path = write_package(self.folder, kind, programs, publisher or "none")
            self.refuse("GPUI packaging is blocked", path, publisher)
        self.powershell.assert_not_called()

    def test_upstream_notices_are_required_even_with_recomputed_checksums(self):
        self.assertEqual(len(package.FILES), 15)
        for name in package.PORTABLE_NOTICES:
            with self.subTest(name=name):
                path = write_package(self.folder, "unsigned", UNSIGNED, "none", omit_notice=name)
                self.refuse("upstream notice", path)

    def test_receipt_and_zip_checks_use_the_same_bytes(self):
        path = write_package(self.folder, "unsigned", UNSIGNED, "none")
        receipt = package.sha(path.read_bytes())
        original = zipfile.ZipFile

        def replace_after_checksum(snapshot):
            path.write_bytes(b"changed after the hash check")
            return original(snapshot)

        with mock.patch.object(zipfile, "ZipFile", side_effect=replace_after_checksum):
            self.assertIn(receipt, self.verify(path))
        self.refuse("ZIP sidecar mismatch", path)

    def test_an_unsigned_preview_does_not_pass_for_a_signed_one(self):
        path = write_package(self.folder, "unsigned", UNSIGNED, "none")
        self.assertIn("The programs are unsigned", self.verify(path))
        self.refuse("not a signed preview", path, PUBLISHER)

    def test_a_signed_preview_passes_only_for_its_publisher(self):
        path = write_package(self.folder, "signed", SIGNED, PUBLISHER)
        self.refuse("--publisher-thumbprint", path)
        self.refuse("names another publisher", path, OTHER)
        self.powershell.assert_not_called()
        self.windows_answers()
        self.assertIn(f"signed and timestamped by {PUBLISHER}", self.verify(path, PUBLISHER.lower()))

    def test_a_package_that_only_calls_itself_signed(self):
        self.refuse("rustcapx.exe is not signed",
                    write_package(self.folder, "signed", UNSIGNED, PUBLISHER), PUBLISHER)

    def test_a_single_unsigned_program(self):
        for name in package.BINARIES:
            with self.subTest(name):
                self.refuse_signed(f"{re.escape(name)} is not signed", {name: UNSIGNED[name]})

    def test_a_signature_in_an_unsigned_preview(self):
        programs = UNSIGNED | {"rustcapx-cli.exe": SIGNED["rustcapx-cli.exe"]}
        self.refuse("rustcapx-cli.exe is signed, but",
                    write_package(self.folder, "unsigned", programs, "none"))

    def test_a_publisher_that_is_no_thumbprint(self):
        path = write_package(self.folder, "unsigned", UNSIGNED, "none")
        for text in ("", " ", PUBLISHER[1:], "0" + PUBLISHER, PUBLISHER[1:] + "G", PUBLISHER + "\n",
                     "\u200e" + PUBLISHER, " ".join(re.findall("..", PUBLISHER))):
            with self.subTest(text):
                self.refuse("40 hexadecimal digits", path, text)
                with redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as end:
                    package.main([str(path), "--publisher-thumbprint", text])
                self.assertEqual(end.exception.code, 2)


class SignedBytes(PackageTest):
    def test_signature_checks_are_never_started_for_an_unexpected_crt(self):
        name = "rustcapx-mcp.exe"
        other = sign(program(name, libraries=(PortableImports.ucrt,)))
        self.refuse_signed("runtime imports", {name: other})
        self.powershell.assert_not_called()

    def test_signing_keeps_the_hash_of_a_program(self):
        for name, data in UNSIGNED.items():
            self.assertEqual(package.split_signature(name, data), (image_hash(data), None))
            image, signature = package.split_signature(name, SIGNED[name])
            self.assertEqual(image, image_hash(data))
            package.check_signature_data(name, image, signature)

    def test_a_program_that_was_changed_after_signing(self):
        changed = SIGNED["rustcapx-cli.exe"].replace(b"rustcapx-cli.exe", b"rustcapx-cli.exE")
        self.refuse_signed("rustcapx-cli.exe was changed after signing", {"rustcapx-cli.exe": changed})

    def test_another_program_with_a_signature_of_its_own(self):
        other = sign(program("rustcapx-cli.exe", b" of another build"))
        self.refuse_signed("not the one that BUILD-INFO.txt describes", {"rustcapx-cli.exe": other})

    def test_data_behind_a_signature(self):
        self.refuse_signed("rustcapx-cli.exe has other data behind its signature",
                           {"rustcapx-cli.exe": sign(UNSIGNED["rustcapx-cli.exe"], b"payload")})

    def test_damaged_certificate_tables(self):
        good = SIGNED["rustcapx-cli.exe"]
        table, size = struct.unpack_from("<II", good, ENTRY)

        def altered(layout, offset, value):
            data = bytearray(good)
            struct.pack_into(layout, data, offset, value)
            return bytes(data)

        for what, data in {
            "data behind the table": good + bytes(8),
            "end cut off": good[:-8],
            "no offset": altered("<I", ENTRY, 0),
            "no size": altered("<I", ENTRY + 4, 0),
            "old revision": altered("<H", table + 4, 0x100),
            "other kind of certificate": altered("<H", table + 6, 1),
            "room for a second signature": altered("<I", table, size - 16),
        }.items():
            with self.subTest(what), self.assertRaisesRegex(ValueError, "damaged|exactly one"):
                package.split_signature("rustcapx-cli.exe", data)

    def test_checksums_from_before_signing(self):
        path = write_package(self.folder, "signed", UNSIGNED, PUBLISHER, late=SIGNED)
        self.refuse("does not match SHA256SUMS.txt", path, PUBLISHER)


class AnswerOfWindows(PackageTest):
    def setUp(self):
        super().setUp()
        self.path = write_package(self.folder, "signed", SIGNED, PUBLISHER)

    def test_a_refusal(self):
        reason = "rustcapx-cli.exe is signed with the certificate"
        self.windows_answers(lambda lines: [], code=1, error=reason.encode())
        self.refuse(f"does not confirm the publisher: {reason}", self.path, PUBLISHER)

    def test_success_without_a_line_for_every_program(self):
        for what, change in {
            "no output": lambda lines: [],
            "a program is missing": lambda lines: lines[1:],
            "one program twice": lambda lines: lines[1:] + lines[1:2],
            "one program too many": lambda lines: lines + [{"file": "other.exe"}],
            "other bytes": lambda lines: [line | {"sha256": "0" * 64} for line in lines],
            "another publisher": lambda lines: [line | {"publisher": OTHER} for line in lines],
        }.items():
            with self.subTest(what):
                self.windows_answers(change)
                self.refuse("did not cover every program", self.path, PUBLISHER)

    def test_success_with_other_output(self):
        self.powershell.side_effect = lambda *_: subprocess.CompletedProcess([], 0, b"Done\r\n", b"")
        self.refuse("Expecting value", self.path, PUBLISHER)


@unittest.skipUnless(sys.platform == "win32", "needs Windows PowerShell")
class PowerShell(unittest.TestCase):
    def test_windows_powershell_is_used_without_the_modules_of_another(self):
        environment = {"SystemRoot": r"X:\Windows", "PSModulePath": r"X:\PowerShell\7\Modules"}
        with mock.patch.dict(os.environ, environment), \
                mock.patch.object(package.subprocess, "run") as run:
            package.run_powershell("check.ps1", "-SignedFolder", "folder")
        command = [str(part) for part in run.call_args.args[0]]
        self.assertEqual(command[0], r"X:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe")
        self.assertIn("-NoProfile", command)
        self.assertEqual(command[-4:], ["-File", "check.ps1", "-SignedFolder", "folder"])
        self.assertNotIn("PSMODULEPATH", [name.upper() for name in run.call_args.kwargs["env"]])

    def test_signing_functions(self):
        script = Path(__file__).with_name("test_package_signing.ps1")
        result = package.run_powershell(script, *(["-WindowsTrust"] if WINDOWS_TRUST else []))
        output = (result.stdout + result.stderr).decode(errors="replace")
        self.assertEqual(result.returncode, 0, output)
        self.assertRegex(output, r"\b[1-9]\d* passed, 0 failed")


@unittest.skipUnless(WINDOWS_TRUST, "set RUSTCAPX_WINDOWS_TRUST=1 to let Windows check real files")
class RealSignature(unittest.TestCase):
    def test_only_the_certificate_that_signed_a_program_confirms_it(self):
        sample = os.environ.get("RUSTCAPX_SIGNED_SAMPLE")
        if not sample:
            self.skipTest("set RUSTCAPX_SIGNED_SAMPLE to a trusted signed x64 executable")
        signed = Path(sample).read_bytes()

        def refuse(reason, data, publisher):
            with self.assertRaisesRegex(ValueError, reason) as refused:
                package.check_publisher({"tool.exe": data}, publisher)
            return str(refused.exception)

        # The refusal names the certificate that did sign it.
        message = refuse("is signed with the certificate", signed, PUBLISHER)
        signer = re.search("certificate ([0-9A-F]{40}) of", message)[1]
        package.check_publisher({"tool.exe": signed}, signer)

        changed = bytearray(signed)
        changed[len(changed) // 2] ^= 1
        refuse("HashMismatch", bytes(changed), signer)
        refuse("no usable signature", UNSIGNED["rustcapx-cli.exe"], signer)


if __name__ == "__main__":
    unittest.main()

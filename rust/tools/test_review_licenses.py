"""Offline tests using made-up ZIPs and inert bytes in place of programs."""
from contextlib import redirect_stderr, redirect_stdout
import csv
import io
import json
from pathlib import Path
import sys
import tarfile
import tempfile
import tomllib
import unittest
from unittest import mock
import zipfile

sys.dont_write_bytecode = True
import review_licenses as review
import verify_package as verify


class WindowsReviewTests(unittest.TestCase):
    def test_a_build_dependency_needs_a_script_or_another_live_edge(self):
        def node(name, *edges):
            return {"id": name, "deps": [{"pkg": target, "dep_kinds": [{"kind": kind}]}
                                          for target, kind in edges]}

        packages = [{"id": name, "name": name, "version": "1", "source": review.REGISTRY,
                     "targets": [{"kind": ["lib"]}]} for name in ("rustcapx", "derive", "helper", "leaf")]
        packages[0]["source"] = None
        nodes = [node("rustcapx", ("derive", None), ("helper", "dev")),
                 node("derive", ("helper", "build")), node("helper", ("leaf", None)), node("leaf")]
        metadata = {"packages": packages, "workspace_members": ["rustcapx"], "resolve": {"nodes": nodes}}
        self.assertEqual(review.reachable_packages(metadata), {"derive 1"})
        packages[1]["targets"].append({"kind": ["custom-build"]})
        all_three = {"derive 1", "helper 1", "leaf 1"}
        self.assertEqual(review.reachable_packages(metadata), all_three)
        packages[1]["targets"].pop()
        nodes[0] = node("rustcapx", ("derive", None), ("helper", None))
        self.assertEqual(review.reachable_packages(metadata), all_three)

    def test_legacy_gnullvm_substitution_cannot_reuse_gpui_review(self):
        with self.assertRaisesRegex(ValueError, "Windows import library substitution"):
            verify.windows_inventory(review.ROOT, llvm_mingw=True)
        replacement = json.loads((review.ROOT / "rust/notices/gnullvm.json").read_text("utf-8"))
        self.assertEqual(replacement[verify.GNULLVM_CRATE]["checksum"],
                         "24d5b23dc417412679681396f2b49f3de8c1473deb516bd34410872eff51ed0d")

    def test_pinned_seahash_license_correction_cannot_drift(self):
        manifest = json.loads((review.ROOT / "rust/notices/manifest.json").read_text("utf-8"))
        item, = [item for item in manifest if "seahash-4.1.0" in item["crates"]]
        for key in ("revision", "source", "published_revision", "sha256"):
            with self.subTest(key), self.assertRaises(ValueError):
                verify.supplements_for("seahash 4.1.0", [item | {key: "0" * len(item[key])}])

    def test_cache_override_is_explicit_and_cannot_force_a_zip_target(self):
        with mock.patch.object(review, "audit_cache") as audit:
            self.assertEqual(review.main(["--cache", "cache", "--llvm-mingw"]), 0)
            audit.assert_called_once_with(Path("cache"), llvm_mingw=True)
        with redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as err:
            review.main(["preview.zip", "--llvm-mingw"])
        self.assertEqual(err.exception.code, 2)

    def test_gpui_inventory_retains_reviewed_archives_and_upstream_revisions(self):
        folder = review.ROOT / "rust/notices"
        reviewed = json.loads((folder / "windows.json").read_text("utf-8"))
        manifest = json.loads((folder / "manifest.json").read_text("utf-8"))
        lock = tomllib.loads((review.ROOT / "Cargo.lock").read_text("utf-8"))["package"]
        hashes = {label: pin.get("checksum", pin.get("source")) for label, pin in reviewed.items()}
        locked = {verify.notice_label(pkg): pkg.get("checksum", pkg["source"]) for pkg in lock if "source" in pkg}
        self.assertEqual({label: locked[label] for label in hashes}, hashes)
        self.assertEqual(review.sha(json.dumps(hashes, sort_keys=True).encode()),
                         "69cbd067269a40edc7f8d8161ec92e4c48d096888015a2e46e10108234782b02")
        self.assertEqual(len(reviewed), 293)
        self.assertEqual(sum(p["role"] == "programs" for p in reviewed.values()), 257)
        self.assertEqual(sum("source" in p for p in reviewed.values()), 12)
        self.assertEqual(sum(len(p["files"]) for p in reviewed.values()), 812)
        self.assertEqual(sum(len(p.get("mit_evidence", {})) for p in reviewed.values()), 53)
        for label, pin in reviewed.items():
            supplements = verify.supplements_for(label, manifest)
            self.assertEqual(set(supplements), {f for f in pin["files"] if f.startswith(("repo/", "component/"))})
            for path, item in supplements.items():
                body = (folder / item["file"]).read_text("utf-8")
                self.assertEqual(review.sha(body.encode()), item["sha256"])
                self.assertEqual(review.sha(body.strip().encode()), pin["files"][path])
                if "evidence" in item:
                    self.assertIn(item["evidence"], pin["files"])
                    self.assertIn(item["selected"], review.MARKERS)
        http_client = verify.notice_label(next(p for p in lock if p["name"] == "gpui_http_client"))
        for label, paths in {
            http_client: ["src/async_body.rs#L12-L13", "component/isahc-LICENSE.txt"],
            "epaint 0.33.3": ["src/text/font.rs#L60-L61", "component/cosmic-text-LICENSE-MIT.txt"],
            "emath 0.33.3": ["src/ordered_float.rs#L131-L132"],
            "tempfile 3.27.0": ["src/spooled.rs#L219-L219"],
            "typenum 1.20.1": ["src/type_operators.rs#L105-L105", "src/type_operators.rs#L146-L146"],
            "image 0.25.10": ["src/lib.rs#L293-L298", "component/doc-comment-LICENSE.txt"],
            "serde_json 1.0.157": ["src/lexical/mod.rs#L1-L9"],
            "libm 0.2.16": ["src/math/exp2.rs#L1-L25"],
            "seahash 4.1.0": ["repo/seahash-LICENSE.txt"],
            "accesskit_consumer 0.39.3": ["repo/accesskit-LICENSE-CHROMIUM.txt", "src/node.rs#L1-L9"],
            "futures-channel 0.3.34": ["src/mpsc/queue.rs#L1-L26"],
            "zmij 1.0.23": ["component/zmij-cpp-LICENSE.txt", "README.md#L11-L14"],
        }.items():
            self.assertTrue(set(paths) <= reviewed[label]["files"].keys(), label)

    @mock.patch.object(review, "windows_inventory", return_value={})
    @mock.patch.object(verify, "windows_inventory", return_value={})
    def test_gpui_requires_notice_review_before_cache_or_zip_inventory(self, _inventory, _cache):
        lock = (review.ROOT / "Cargo.lock").read_text("utf-8")
        with self.assertRaisesRegex(ValueError, "GPUI packaging is blocked"):
            review.check_inventory("", lock, "0.5.1", {})
        for mingw in (False, True):
            with self.assertRaisesRegex(ValueError, "GPUI packaging is blocked"):
                review.audit_cache(Path("unused"), llvm_mingw=mingw)

    def test_same_version_notices_require_both_cargo_sources(self):
        packages = tomllib.loads((review.ROOT / "Cargo.lock").read_text("utf-8"))["package"]
        sources = [p["source"] for p in packages if p["name"] == "async-task" and p["version"] == "4.8.0"]
        git, = [source for source in sources if source.startswith("git+")]
        prefix = "async-task\t4.8.0\tprograms\tMIT\thttps://example.org\tLICENSE\t"
        tsv = "\n".join([review.SOURCE_HEADER, prefix + review.REGISTRY, prefix + git])
        registry_label = "async-task 4.8.0"
        git_label = f"{registry_label} ({git})"
        rows, locked = review.inventory_rows(tsv, packages)
        self.assertEqual(set(rows), {registry_label, git_label})
        self.assertEqual(locked[git_label]["source"], git)
        self.assertEqual(locked[registry_label]["source"], review.REGISTRY)
        for changed in (tsv.replace(git, review.REGISTRY), tsv.replace(git, git[:-1] + "0"),
                        tsv.replace(review.SOURCE_HEADER, review.HEADER), tsv.replace(git, "")):
            with self.subTest(changed=changed), self.assertRaises(ValueError):
                review.inventory_rows(changed, packages)

        # Inert texts and a synthetic review exercise the identity join only.
        pins, notices = {}, {}
        for label, row in rows.items():
            text = f"distinct notice for {label}"
            pins[label] = dict(role="programs", license="MIT", repository=row["repository"],
                               source=row["source"], files={"LICENSE": review.sha(text.encode())})
            notices[f"{label}, LICENSE"] = text
        with mock.patch.object(verify, "windows_inventory", return_value=pins):
            verify.check_reviewed_inventory(rows.values(), notices, review.ROOT)
            with self.assertRaisesRegex(ValueError, "Missing reviewed dependencies"):
                registry_notice = f"{registry_label}, LICENSE"
                verify.check_reviewed_inventory([rows[registry_label]], {registry_notice: notices[registry_notice]},
                                                review.ROOT)
            notices[f"{git_label}, LICENSE"] = notices[f"{registry_label}, LICENSE"]
            with self.assertRaisesRegex(ValueError, "Changed notice"):
                verify.check_reviewed_inventory(rows.values(), notices, review.ROOT)


class ReviewTests(unittest.TestCase):
    def setUp(self):
        target = review.ROOT / "target"
        target.mkdir(exist_ok=True)
        folder = tempfile.TemporaryDirectory(dir=target, prefix="review-test-")
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        rust = review.ROOT / "rust"
        manifest = json.loads((rust / "notices/manifest.json").read_text("utf-8"))
        pins = [item | {"crates": ["egui-0.33.3", "epaint_default_fonts-0.33.3"]}
                for item in manifest if "ecolor-0.33.3" in item["crates"]]
        host_files = ["fonts/HostGrotesk-Text.ttf", "fonts/HostGrotesk-Semibold.ttf"]
        for name in host_files + ["fonts/OFL-HostGrotesk.txt"] + ["notices/" + p["file"] for p in pins]:
            path = self.root / "rust" / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes((rust / name).read_bytes())
        (self.root / "rust/notices/manifest.json").write_text(json.dumps(pins), "utf-8")
        lock = '[[package]]\nname = "rustcapx"\nversion = "0.2.0"\ndependencies = ["egui"]\n'
        for name in ("egui", "epaint_default_fonts", "helper", "unused_target"):
            lock += (f'[[package]]\nname = "{name}"\nversion = "0.33.3"\n'
                     f'source = "{review.REGISTRY}"\nchecksum = "{"a" * 64}"\n')
        (self.root / "Cargo.lock").write_bytes(lock.encode())
        license_text = (review.ROOT / "LICENSE").read_bytes()
        (self.root / "LICENSE").write_bytes(license_text)
        self.enterContext(mock.patch.object(review, "ROOT", self.root))
        self.enterContext(mock.patch.object(verify, "ROOT", self.root))
        # Stand-ins for the four crate fonts and license bodies need no Cargo cache.
        assets = {name: b"font " + name.encode() for name in verify.EGUI_FONTS}
        self.enterContext(mock.patch.object(verify, "EGUI_FONTS", {
            name: (data[:8].hex(), len(data), review.sha(data)) for name, data in assets.items()
        }))
        fonts = {path: f"Notice for {path}" for path in verify.FONT_NOTICES}
        fonts["fonts/OFL.txt"] = ("Noto Emoji (NotoEmoji-Regular.ttf, Version 1.05 uh)\n"
                                  "Copyright 2013 Google Inc. All Rights Reserved.\n"
                                  "Noto is a trademark of Google Inc.\n\n" + fonts["fonts/OFL.txt"])
        fonts["fonts/UFL.txt"] = ("Ubuntu Light (Ubuntu-Light.ttf, 0.83)\n"
                                  "Copyright 2011 Canonical Ltd.  Licensed under the Ubuntu Font Licence 1.0\n"
                                  "Ubuntu and Canonical are registered trademarks of Canonical Ltd.\n\n"
                                  + fonts["fonts/UFL.txt"])
        self.enterContext(mock.patch.object(verify, "FONT_NOTICES",
                                           {p: review.sha(text.encode()) for p, text in fonts.items()}))
        repo_files = " ".join("repo/" + p["file"] for p in pins)
        font_files = " ".join(p.replace("/", "\\") for p in fonts)
        self.rows = [
            "name\tversion\tused in\tlicense\trepository\tlicense files",
            f"egui\t0.33.3\tprograms\tMIT OR Apache-2.0\thttps://example.org\t{repo_files}",
            "epaint_default_fonts\t0.33.3\tprograms\t(MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0"
            f"\thttps://example.org\t{font_files} {repo_files}",
            "helper\t0.33.3\tbuild only\tMIT/Apache-2.0\thttps://example.org\tLICENSE-MIT LICENSE-APACHE",
        ]
        host = (rust / "fonts/OFL-HostGrotesk.txt").read_text("utf-8").strip()
        header = ["Third-party licenses of RustCapX 0.2.0"]
        for path in verify.PORTABLE_NOTICES:
            body = (rust.parent / path).read_bytes()
            (self.root / path).write_bytes(body)
            header.append(body.decode().rstrip("\n"))
        sections = ["\n\n".join([*header, review.MISSING + "\nnone"]), f"{review.HOST}\n\n{host}"]
        for p in pins:
            labels = [f"{name} 0.33.3, {p['source']}" for name in ("egui", "epaint_default_fonts")]
            labels.append("helper 0.33.3, " + p["file"].removeprefix("egui-").removesuffix(".txt"))
            body = (rust / "notices" / p["file"]).read_text("utf-8").strip()
            sections.append("\n".join(labels) + "\n" + "-" * 100 + "\n\n" + body)
        for path, text in fonts.items():
            sections.append(f"epaint_default_fonts 0.33.3, {path}\n" + "-" * 100 + "\n\n" + text)
        self.notices = ("\n\n" + "=" * 100 + "\n").join(sections) + "\n"
        self.pins = self.root / "rust/notices/windows.json"
        self.reviewed = {}
        blocks = review.notice_index(self.notices, "0.2.0")
        for row in csv.DictReader(self.rows, delimiter="\t"):
            label = f"{row['name']} {row['version']}"
            supplements = verify.supplements_for(label, pins)
            digests = {}
            for path in row["license files"].replace("\\", "/").split():
                key = supplements[path]["source"] if path in supplements else path
                digests[path] = review.sha(blocks[f"{label}, {key}"].encode())
            self.reviewed[label] = dict(role=row["used in"], license=row["license"], repository=row["repository"],
                                        selected="MIT" + (" AND OFL-1.1 AND Ubuntu-font-1.0"
                                                          if label == verify.FONT_CRATE else ""),
                                        checksum="a" * 64, files=digests)
        self.pins.write_text(json.dumps(self.reviewed), "utf-8")
        self.files = {name: b"inert" for name in review.FILES}
        self.files["rustcapx.exe"] = (b"".join((rust / path).read_bytes() for path in host_files)
                                     + b"".join(assets.values()))
        self.files["Cargo.lock"] = lock.encode()
        self.files["LICENSE"] = license_text
        self.files["RUST-STD-COPYRIGHT.html"] = (
            b"<html>Rust Standard Library, Apache License, Version 2.0, MIT, Out-of-tree dependencies</html>")

    def package(self, kind="unsigned", target=verify.MSVC_TARGET, **changes):
        path = self.root / f"rustcapx-0.2.0-x64-{kind}-preview.zip"
        data = self.files.copy()
        data["BUILD-INFO.txt"] = (f"RustCapX 0.2.0, {kind} preview\n"
                                  f"{target}\n"
                                  "Other C libraries linked statically: none\n").encode()
        data["DEPENDENCIES.tsv"] = ("\n".join(self.rows) + "\n").encode()
        data["THIRD-PARTY-LICENSES.txt"] = self.notices.encode()
        data.update(changes)
        if "SHA256SUMS.txt" not in changes:
            data["SHA256SUMS.txt"] = "".join(f"{review.sha(data[k])}  {k}\n"
                for k in sorted(data) if k != "SHA256SUMS.txt").encode()
        with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as archive:
            for name, content in data.items():
                archive.writestr(f"{path.stem}/{name}", content)
        Path(f"{path}.sha256").write_text(f"{review.sha(path.read_bytes())}  {path.name}\n", "utf-8")
        return path

    def llvm_fixture(self):
        # Keep the small synthetic inventory but give it both targets in its lockfile.
        library = self.reviewed.pop("helper 0.33.3") | {"role": "programs"}
        self.reviewed[verify.MSVC_CRATE] = library
        self.pins.write_text(json.dumps(self.reviewed), "utf-8")
        self.pins.with_name("gnullvm.json").write_text(json.dumps({verify.GNULLVM_CRATE: library}), "utf-8")
        lock = self.files["Cargo.lock"].decode()
        for label in (verify.MSVC_CRATE, verify.GNULLVM_CRATE):
            name, version = label.split()
            lock += (f'[[package]]\nname = "{name}"\nversion = "{version}"\n'
                     f'source = "{review.REGISTRY}"\nchecksum = "{"a" * 64}"\n')
        self.files["Cargo.lock"] = lock.encode()
        (self.root / "Cargo.lock").write_bytes(lock.encode())
        self.rows[-1] = self.rows[-1].replace("helper\t0.33.3\tbuild only",
                                              verify.GNULLVM_CRATE.replace(" ", "\t") + "\tprograms")
        notice = "Reviewed LLVM-MinGW notice\n\nComponent terms."
        self.pins.with_name("llvm-mingw-NOTICE.txt").write_bytes(("\r\n" + notice + "\r\n").encode())
        self.notices = self.notices.replace("helper 0.33.3,", verify.GNULLVM_CRATE + ",")
        self.notices = self.notices.replace(review.MISSING, notice + "\n\n" + review.MISSING)
        return notice

    def test_llvm_signed_and_unsigned_packages_use_the_same_reviewed_credits(self):
        self.llvm_fixture()
        inventory = list(csv.DictReader(self.rows, delimiter="\t"))
        verify.check_asset_inventory(inventory, self.notices, self.files["rustcapx.exe"], llvm_mingw=True)
        self.notices = self.notices.replace("\n", "\r\n")
        for kind in ("signed", "unsigned"):
            with redirect_stdout(io.StringIO()) as output:
                review.review(self.package(kind, target=verify.GNULLVM_TARGET))
            self.assertIn("Checked the LLVM-MinGW notice", output.getvalue())
            self.assertNotIn("Visual Studio static runtime", output.getvalue())

    def test_llvm_toolchain_notice_cannot_be_omitted_truncated_or_relocated(self):
        notice = self.llvm_fixture()
        inventory = list(csv.DictReader(self.rows, delimiter="\t"))
        for replacement in ("", notice[:-1], notice + "\n" + notice, "prefix" + notice):
            changed = self.notices.replace(notice, replacement)
            if not replacement:
                changed += "\n" + notice + "\n"
            with self.subTest(replacement=replacement), self.assertRaisesRegex(ValueError, "LLVM-MinGW notice"):
                review.review(self.package(target=verify.GNULLVM_TARGET,
                                           **{"THIRD-PARTY-LICENSES.txt": changed.encode()}))
            with self.assertRaisesRegex(ValueError, "LLVM-MinGW notice"):
                verify.check_asset_inventory(inventory, changed, self.files["rustcapx.exe"], llvm_mingw=True)

    def test_target_is_unique_and_cannot_disagree_with_the_reviewed_inventory(self):
        self.llvm_fixture()
        for target in ("", verify.GNULLVM_TARGET + " extra", verify.MSVC_TARGET + "\n" + verify.GNULLVM_TARGET,
                       verify.GNULLVM_TARGET + "\n" + verify.GNULLVM_TARGET):
            with self.subTest(target=target), self.assertRaisesRegex(ValueError, "Windows build target"):
                review.review(self.package(target=target))
        with self.assertRaisesRegex(ValueError, "Unreviewed.*gnullvm"):
            review.review(self.package(target=verify.MSVC_TARGET))
        self.rows[-1] = self.rows[-1].replace("x86_64_gnullvm", "x86_64_msvc")
        self.notices = self.notices.replace(verify.GNULLVM_CRATE, verify.MSVC_CRATE)
        with self.assertRaisesRegex(ValueError, "Unreviewed.*msvc"):
            review.review(self.package(target=verify.GNULLVM_TARGET))
        with self.assertRaisesRegex(ValueError, "Unreviewed.*msvc"):
            verify.check_asset_inventory(list(csv.DictReader(self.rows, delimiter="\t")),
                                         self.notices, self.files["rustcapx.exe"], llvm_mingw=True)
        self.pins.with_name("gnullvm.json").write_text(json.dumps(self.reviewed), "utf-8")
        with self.assertRaisesRegex(ValueError, "import library substitution"):
            verify.windows_inventory(self.root, llvm_mingw=True)

    def test_signed_and_unsigned_read_only(self):
        for kind in ("signed", "unsigned"):
            path = self.package(kind)
            output = io.StringIO()
            with redirect_stdout(output), mock.patch("subprocess.Popen", side_effect=AssertionError):
                self.assertEqual(review.main([str(path)]), 0)
            self.assertIn(review.sha(path.read_bytes()), output.getvalue())
            self.assertIn("3 crates (2 programs, 1 build only)", output.getvalue())
            self.assertIn("Noto Emoji and Ubuntu Light credits", output.getvalue())
            self.assertIn("Redistribution remains open", output.getvalue())
            self.assertFalse(path.with_suffix("").exists())

    def test_historical_credits_must_appear_once_and_in_full(self):
        for name in verify.PORTABLE_NOTICES:
            text = (self.root / name).read_text("utf-8").rstrip("\n")
            for replacement in ("", text[1:], text + "\n\n" + text):
                with self.subTest(name=name), self.assertRaisesRegex(ValueError, "upstream notice"):
                    changed = self.notices.replace(text, replacement)
                    review.review(self.package(**{"THIRD-PARTY-LICENSES.txt": changed.encode()}))

    def test_malformed_inventory_and_unknown_terms(self):
        original = "\n".join(self.rows)
        for old, new, reason in [
            ("used in", "role", "header"), ("helper\t0.33.3", "helper\t0.33.4", "not locked"),
            ("build only", "unknown", "role"), ("MIT/Apache-2.0", "", "field"),
            ("MIT/Apache-2.0", "GPL-3.0-only", "needs review"),
            ("MIT/Apache-2.0", "MIT OR LicenseRef-private", "needs review"),
            ("MIT/Apache-2.0", "MIT OR ISC", "lacks recognizable ISC"),
            (" AND Ubuntu-font-1.0", "", "expected"), ("programs", "build only", "direct program"),
            ("repo/egui-LICENSE-MIT.txt", "MISSING", "supplement"),
            ("LICENSE-MIT LICENSE-APACHE", "LICENSE-MIT LICENSE-MIT", "duplicate license"),
            (self.rows[-1], self.rows[-1] + "\n" + self.rows[-1], "Duplicate dependency"),
        ]:
            with self.subTest(new=new), self.assertRaisesRegex(ValueError, reason):
                review.review(self.package(**{"DEPENDENCIES.tsv": original.replace(old, new).encode()}))

    def test_self_consistent_hashes_do_not_cover_missing_or_misassigned_notices(self):
        label = "helper 0.33.3, LICENSE-MIT"
        for old, new, reason in [
            ("none\n", "helper 0.33.3\n", "missing-text"),
            ("Host Grotesk Project Authors", "Unknown", "Host Grotesk"),
            (label, "helper 0.33.4, LICENSE-MIT", "Missing notice"),
            (label, label + "\n" + label, "Duplicate notice"),
            (label, label + "\nother 0.1, LICENSE", "Unlisted notice"),
            ("Emil Ernerfeldt", "Someone else", "Changed supplement"),
            ("Notice for fonts/OFL.txt", "Notice for fonts/UFL.txt", "fonts/OFL.txt"),
            ("Notice for fonts/UFL.txt", "", "fonts/UFL.txt"),
            ("Notice for fonts/Hack-Regular.txt", "", "Missing notice text"),
            ("Copyright 2013 Google Inc. All Rights Reserved.\n", "", "fonts/OFL.txt"),
            ("Copyright 2011 Canonical Ltd.", "Copyright 2013 Google Inc.", "fonts/UFL.txt"),
            ("Noto is a trademark of Google Inc.\n", "", "fonts/OFL.txt"),
            ("Ubuntu and Canonical are registered trademarks of Canonical Ltd.\n", "", "fonts/UFL.txt"),
        ]:
            with self.subTest(old=old), self.assertRaisesRegex(ValueError, reason):
                text = self.notices.replace(old, new, 1)
                review.review(self.package(**{"THIRD-PARTY-LICENSES.txt": text.encode()}))

    def test_embedded_font_bytes_must_match_even_with_valid_notices(self):
        desktop = self.files["rustcapx.exe"]
        for name in verify.EGUI_FONTS:
            # Preserve the identifying prefix, change the last byte.
            bad = desktop.replace(name.encode(), name[:-1].encode() + b"?")
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, name):
                review.review(self.package(**{"rustcapx.exe": bad}))
        with self.assertRaisesRegex(ValueError, "HostGrotesk-Text"):
            review.review(self.package(**{"rustcapx.exe": desktop[1:]}))

    def test_verifier_checks_credits_even_if_the_font_row_is_removed(self):
        inventory = list(csv.DictReader(self.rows, delimiter="\t"))
        desktop = self.files["rustcapx.exe"]
        verify.check_asset_inventory(inventory, self.notices, desktop)
        for credit, path in [("Copyright 2013 Google Inc.", "fonts/OFL.txt"),
                             ("Copyright 2011 Canonical Ltd.", "fonts/UFL.txt")]:
            with self.subTest(credit=credit), self.assertRaisesRegex(ValueError, path):
                verify.check_asset_inventory(inventory, self.notices.replace(credit, ""), desktop)
        with self.assertRaisesRegex(ValueError, "epaint_default_fonts inventory"):
            verify.check_asset_inventory(inventory[:1] + inventory[2:], self.notices, desktop)

    def test_generated_bindings_need_their_own_registry_headers(self):
        texts = {p: f"Khronos notice from {p}" for p in verify.REGISTRY_NOTICES}
        self.enterContext(mock.patch.object(verify, "REGISTRY_NOTICES",
                                           {p: review.sha(t.encode()) for p, t in texts.items()}))
        notices = self.notices
        for path, text in texts.items():
            notices += ("\n" + "=" * 100 + f"\n{verify.REGISTRY_CRATE}, {path}\n" + "-" * 100
                        + "\n\n" + text + "\n")
        inventory = list(csv.DictReader(self.rows, delimiter="\t"))
        inventory.append({"name": "glutin_egl_sys"})
        desktop = self.files["rustcapx.exe"]
        with self.assertRaisesRegex(ValueError, "khronos_api inventory"):
            verify.check_asset_inventory(inventory, notices, desktop)
        inventory.append({"name": "khronos_api", "version": "3.1.0", "used in": "build only",
                          "license files": " ".join(texts).replace("/", "\\")})
        # This partial registry fixture has no crate-level notices.
        with mock.patch.object(verify, "check_reviewed_inventory"):
            verify.check_asset_inventory(inventory, notices, desktop)
        apache = (self.root / "rust/notices/egui-LICENSE-APACHE.txt").read_text("utf-8")
        for path, text in texts.items():
            with self.subTest(path=path), self.assertRaisesRegex(ValueError, path):
                verify.check_asset_inventory(inventory, notices.replace(text, apache), desktop)
            with self.subTest(path=path), self.assertRaisesRegex(ValueError, path):
                review.check_terms("khronos_api", verify.REGISTRY_CRATE, "Apache-2.0",
                                   texts | {"LICENSE": apache, path: apache})

    def test_hashes_layout_and_reference_files(self):
        for name, reason in [("SHA256SUMS.txt", "SHA256SUMS"), ("extra.dll", "unexpected"),
                             ("LICENSE", "LICENSE"), ("Cargo.lock", "Cargo.lock"),
                             ("RUST-STD-COPYRIGHT.html", "standard library")]:
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, reason):
                review.review(self.package(**{name: b"changed"}))
        path = self.package()
        path.write_bytes(path.read_bytes() + b"changed")
        with redirect_stderr(io.StringIO()) as output:
            self.assertEqual(review.main([str(path)]), 1)
        self.assertIn("sidecar mismatch", output.getvalue())

    def test_new_static_library_needs_review(self):
        info = (b"RustCapX 0.2.0, signed preview\n"
                b"Target: x86_64-pc-windows-msvc, release profile, static C runtime\n"
                b"Other C libraries linked statically: static=thirdparty\n")
        with self.assertRaisesRegex(ValueError, "thirdparty"):
            review.review(self.package("signed", **{"BUILD-INFO.txt": info}))

    def test_removing_an_indirect_dependency_and_all_its_labels_fails_both_verifiers(self):
        self.rows.pop()
        self.notices = "\n".join(line for line in self.notices.split("\n") if not line.startswith("helper "))
        with self.assertRaisesRegex(ValueError, "Missing reviewed dependencies.*helper"):
            review.review(self.package())
        with self.assertRaisesRegex(ValueError, "Missing reviewed dependencies.*helper"):
            verify.check_asset_inventory(list(csv.DictReader(self.rows, delimiter="\t")),
                                         self.notices, self.files["rustcapx.exe"])

    def test_altered_role_repository_selection_or_checksum_requires_review(self):
        helper = self.reviewed["helper 0.33.3"]
        for field, replacement, reason in [("repository", "https://example.net", "metadata"),
                                           ("role", "programs", "metadata"),
                                           ("license", "Apache-2.0", "metadata"),
                                           ("selected", "BSD-3-Clause", "selection"),
                                           ("checksum", "b" * 64, "checksum")]:
            with self.subTest(field=field), mock.patch.dict(helper, {field: replacement}):
                self.pins.write_text(json.dumps(self.reviewed), "utf-8")
                with self.assertRaisesRegex(ValueError, reason):
                    review.review(self.package())

    def test_omitted_or_edited_source_and_nested_notices_fail_after_rehashing(self):
        helper = self.reviewed["helper 0.33.3"]
        for path in ("src/lexical/mod.rs#L1-L9", "src/lib.rs#L293-L298", "src/spin/LICENSE", "Cargo.toml#L17-L17"):
            with self.subTest(path=path), mock.patch.dict(helper["files"], {path: review.sha(b"Original credit")}):
                self.pins.write_text(json.dumps(self.reviewed), "utf-8")
                with self.assertRaisesRegex(ValueError, "notice coverage"):
                    review.review(self.package())
                changed = self.notices + "\n" + "=" * 100 + f"\nhelper 0.33.3, {path}\n" + "-" * 100 + "\n\nOther credit\n"
                tsv = "\n".join(self.rows) + " " + path
                with self.assertRaisesRegex(ValueError, "Changed notice"):
                    review.review(self.package(**{"DEPENDENCIES.tsv": tsv.encode(),
                                                   "THIRD-PARTY-LICENSES.txt": changed.encode()}))

    def test_component_requires_the_exact_notice_and_parent_reference(self):
        root = self.pins.parent
        manifest = root / "manifest.json"
        original = json.loads(manifest.read_text("utf-8"))
        source = "src/lib.rs#L1-L1"
        filename = "macro-LICENSE.txt"
        body = (root / "egui-LICENSE-MIT.txt").read_text("utf-8")
        (root / filename).write_bytes(body.encode())
        url = "https://raw.githubusercontent.com/example/macro/" + "d" * 40 + "/LICENSE"
        item = dict(file=filename, sha256=review.sha(body.encode()), source=url, revision="d" * 40,
                    crates=["helper-0.33.3"], evidence=source, selected="MIT")
        manifest.write_text(json.dumps(original + [item]), "utf-8")
        files = self.reviewed["helper 0.33.3"]["files"]
        files["component/" + filename] = review.sha(body.strip().encode())
        files[source] = review.sha(b"// macro credit")
        self.pins.write_text(json.dumps(self.reviewed), "utf-8")
        self.rows[-1] += " component/" + filename
        self.notices += "\n" + "=" * 100 + f"\nhelper 0.33.3, {url}\n" + "-" * 100 + "\n\n" + body.strip() + "\n"
        with self.assertRaisesRegex(ValueError, "Missing component attribution"):
            review.review(self.package())
        self.rows[-1] += " " + source
        self.notices += "\n" + "=" * 100 + f"\nhelper 0.33.3, {source}\n" + "-" * 100 + "\n\n// macro credit\n"
        with redirect_stdout(io.StringIO()):
            review.review(self.package())
        (root / filename).write_bytes((body + "changed").encode())
        with self.assertRaisesRegex(ValueError, "Changed supplement"):
            review.review(self.package())
        item["revision"] = "b" * 40
        manifest.write_text(json.dumps(original + [item]), "utf-8")
        with self.assertRaisesRegex(ValueError, "supplement provenance"):
            review.review(self.package())

    def test_complete_mit_markers_do_not_excuse_missing_or_changed_attribution(self):
        mit = (self.root / "rust/notices/egui-LICENSE-MIT.txt").read_text("utf-8")
        no_credit = mit[mit.index("Permission is hereby granted"):]
        blocks = {"helper 0.33.3, LICENSE-MIT": no_credit}
        with self.assertRaisesRegex(ValueError, "MIT attribution"):
            review.check_selections(self.reviewed, blocks)
        helper = self.reviewed["helper 0.33.3"]
        helper["mit_evidence"] = {"LICENSE-MIT": "Cargo.toml#L17-L17"}
        with self.assertRaisesRegex(ValueError, "Missing attribution evidence"):
            review.check_selections(self.reviewed, blocks)
        with self.assertRaisesRegex(ValueError, "selection"):
            self.reviewed[verify.FONT_CRATE]["selected"] = "MIT"
            review.check_selections(self.reviewed, blocks)

    def test_cache_checks_archive_hash_paths_and_source_ranges_without_extracting(self):
        archive = self.root / "helper-0.33.3.crate"
        with tarfile.open(archive, "w:gz") as package:
            for name in ("src/lib.rs", "src/spin/LICENSE"):
                item = tarfile.TarInfo("helper-0.33.3/" + name)
                body = b"code\r\n// original credit\r\n// license\r\ncode"
                item.size = len(body)
                package.addfile(item, io.BytesIO(body))
        checksum = review.sha(archive.read_bytes())
        paths = {"src/lib.rs", "src/spin/LICENSE"}
        files = review.crate_files(archive, "helper-0.33.3", checksum, paths)
        self.assertEqual(review.crate_notice("helper", "src/lib.rs#L2-L3", files), "// original credit\n// license")
        self.assertFalse((self.root / "helper-0.33.3").exists())
        for span in ("L0-L2", "L2-L9", "L3-L2", "L5"):
            with self.assertRaisesRegex(ValueError, "source range"):
                review.crate_notice("helper", "src/lib.rs#" + span, files)
        with self.assertRaisesRegex(ValueError, "Unreviewed notice"):
            review.crate_files(archive, "helper-0.33.3", checksum, {"src/lib.rs"})
        with self.assertRaisesRegex(ValueError, "Missing files"):
            review.crate_files(archive, "helper-0.33.3", checksum, paths | {"LICENSE"})
        with self.assertRaisesRegex(ValueError, "Changed crate archive"):
            review.crate_files(archive, "helper-0.33.3", "a" * 64, paths)

    def test_nested_notices_do_not_cover_the_parent_crate(self):
        for name in ("src/spin/LICENSE", "component/doc-comment-LICENSE.txt", "NOTICES.md", "lib.rs#L1-L9"):
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, "crate-level"):
                review.check_terms("helper", "helper 0.33.3", "MIT", {name: "text"})

    def test_advisory_identifies_mit_text_without_a_credit(self):
        mit = (self.root / "rust/notices/egui-LICENSE-MIT.txt").read_text("utf-8")
        no_credit = mit[mit.index("Permission is hereby granted"):]
        notices = {"named": mit, "unnamed": no_credit, "other": "Third-party terms"}
        self.assertEqual(review.check_attribution(notices), ["unnamed"])

    def test_combined_terms_need_evidence_for_every_part(self):
        mit = (self.root / "rust/notices/egui-LICENSE-MIT.txt").read_text("utf-8")
        with self.assertRaisesRegex(ValueError, "Apache-2.0"):
            review.check_terms("dpi", "dpi 0.1.2", "Apache-2.0 AND MIT", {"LICENSE": mit})
        with self.assertRaisesRegex(ValueError, "combined terms"):
            review.check_terms("new", "new 0.1.2", "MIT AND ISC", {"LICENSE": mit})


if __name__ == "__main__":
    unittest.main()

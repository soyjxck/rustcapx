"""In-memory release history. No Git repositories, processes or network are needed."""

import contextlib
import io
from pathlib import Path
import unittest
from unittest import mock

import check_public_history as history


class PublicHistoryTests(unittest.TestCase):
    def setUp(self):
        self.info = b"true\nfalse\n\n"
        self.refs = b"refs/heads/main\0A\0commit\0\n"
        self.commits = b"A T\n"
        self.trees = {"T": b"100644 blob B\tREADME.md\0"}
        self.index = b"100644 B 0\tREADME.md\0"
        self.data = {b"A": (b"commit", b"tree T\n\nPublic snapshot\n"),
                     b"B": (b"blob", b"Read me\n")}
        self.grafts = self.enterContext(mock.patch.object(history.os.path, "lexists", return_value=False))
        self.enterContext(mock.patch.object(history, "git", side_effect=self.read))
        self.bundle = self.enterContext(mock.patch.object(history.source, "collect",
                                                         return_value={"README.md": b"Read me\n"}))
        self.enterContext(mock.patch.object(history.source, "check_bundle"))

    def read(self, root, command, *args, data=b""):
        if command == "rev-parse":
            if "--git-path" in args:
                return b".git/info/grafts\n"
            return b"A\n" if "--verify" in args else self.info
        if command == "for-each-ref":
            return self.refs
        if command == "rev-list":
            self.assertIn("--all", args)
            self.assertIn("HEAD", args)
            return self.commits
        if command == "ls-tree":
            self.assertIn("-rz", args)
            return self.trees[args[-1]]
        if command == "ls-files":
            return self.index
        if command == "cat-file":
            out = bytearray()
            for oid in data.splitlines():
                kind, body = self.data[oid]
                out.extend(b"%s %s %d\n%s\n" % (oid, kind, len(body), body))
            return bytes(out)
        self.fail("unexpected Git command")

    def rejected(self, message):
        with self.assertRaisesRegex(history.Rejected, message):
            history.audit(Path.cwd())

    def old(self, tree):
        self.refs += b"refs/remotes/origin/other\0C\0commit\0\n"
        self.commits += b"C U\n"
        self.trees["U"] = tree
        self.data[b"C"] = b"commit", b"tree U\n\nPrevious snapshot\n"

    def test_clean_snapshot_and_annotated_tag(self):
        self.refs += b"refs/tags/v1\0D\0tag\0commit\n"
        self.data[b"D"] = b"tag", b"object A\ntype commit\n\nReviewed\n"
        self.assertEqual(history.audit(Path.cwd()), (1, 1))
        self.data[b"D"] = b"tag", b"ghp_" + b"z" * 36
        self.rejected("credential")

    def test_deleted_or_renamed_artifact_is_rejected_even_if_blob_is_shared(self):
        self.old(b"")
        for name in ("fixtures/recordings/in.csv", "fixtures/overlay-templates/in.json",
                     "fixtures/starter-designs/in.json", "fixtures/synthetic/designs/unknown.json",
                     "fixtures/synthetic/other/file.csv", "target/out.rs", "review/data.md",
                     "rust/RustCap-Data/a.md", "rust/RustCapX-Data/a.md",
                     "rust/target/main.rs", "rust/credentials.toml", ".env", "SOURCE-FILES.sha256"):
            with self.subTest(name=name):
                self.trees["U"] = b"100644 blob B\t" + name.encode() + b"\0"
                self.rejected("fixture|unapproved")

    def test_history_of_approved_synthetic_path_must_also_be_reviewed(self):
        path = b"fixtures/synthetic/designs/hybrid.json"
        self.trees["T"] += b"100644 blob B\t" + path + b"\0"
        self.index += b"100644 B 0\t" + path + b"\0"
        self.bundle.return_value[path.decode()] = b"Read me\n"
        self.assertEqual(history.audit(Path.cwd()), (1, 2))
        self.old(b"100644 blob D\t" + path + b"\0")
        self.rejected("historical fixture")

    def test_previous_screenshot_allowed_only_at_reviewed_path_outside_tip(self):
        name = b"docs/media/analysis-dark.png"
        path = name.decode()
        old = b"previous example"
        self.old(b"100644 blob D\t" + name + b"\0")
        self.data[b"D"] = b"blob", old
        self.rejected("historical binary")
        with mock.patch.dict(history.HISTORICAL_BINARY_PINS, {path: {"earlier", history.source.sha(old)}}):
            self.assertEqual(history.audit(Path.cwd()), (2, 1))
            self.trees["U"] += b"100644 blob D\trust/notes.md\0"
            self.rejected("another path")
            self.trees["U"] = b"100644 blob D\t" + name + b"\0"
            self.trees["U"] = self.trees["U"].replace(b"dark", b"light")
            self.rejected("historical binary")
            self.trees["U"] = self.trees["U"].replace(b"light", b"dark")
            self.trees["T"] += self.trees["U"]
            self.index += b"100644 D 0\t" + name + b"\0"
            self.bundle.return_value[path] = old
            self.rejected("historical binary")

    def test_old_file_or_message_cannot_hide_credentials(self):
        self.old(b"100644 blob D\trust/notes.md\0")
        self.data[b"D"] = b"blob", b"-----BEGIN " + b"PRIVATE KEY-----"
        self.rejected("credential")
        self.data[b"D"] = b"blob", b"Ordinary notes\n"
        self.assertEqual(history.audit(Path.cwd()), (2, 1))
        self.data[b"C"] = b"commit", b'password="' + b"q" * 32 + b'"'
        self.rejected("credential")

    def test_personal_addresses_are_rejected_in_every_role(self):
        hidden = b"Jane Doe <1234+jane@users.noreply.github.com> 1 +0000"
        github = b"GitHub <noreply@github.com> 1 +0000"
        personal = b"Jane Doe <jane.doe@example.com> 1 +0000"
        commit = b"tree T\nauthor %s\ncommitter %s\n%s\nPublic snapshot\n\n%s\n"
        tag = b"object A\ntype commit\ntag v1\ntagger %s\n\nReviewed\n"
        merged = b"mergetag object A\n type commit\n tag v1\n tagger %s\n \n Reviewed\n"
        self.refs += b"refs/tags/v1\0D\0tag\0commit\n"

        def history_of(author=hidden, committer=github, tagger=hidden, embedded=b"", trailer=b"Reviewed-by: Jane"):
            self.data[b"A"] = b"commit", commit % (author, committer, embedded, trailer)
            self.data[b"D"] = b"tag", tag % tagger

        history_of(embedded=merged % hidden, trailer=b"Co-Authored-By: A tool <noreply@example.com>")
        self.assertEqual(history.audit(Path.cwd()), (1, 1))
        for role, changed in {
            "author": dict(author=personal), "committer": dict(committer=personal),
            "embedded tag": dict(embedded=merged % personal),
            "co-author": dict(trailer=b"Co-authored-by: Jane Doe <jane.doe@example.com>"),
            "lookalike": dict(author=b"Jane <jane@users.noreply.github.com.example.com> 1 +0000"),
        }.items():
            with self.subTest(role):
                history_of(**changed)
                self.rejected("commit A names a personal e-mail address")
        history_of(tagger=personal)
        self.rejected("tag D names a personal e-mail address")
        # Only the named object is accepted, and its other checks stay.
        with mock.patch.dict(history.ACCEPTED_ADDRESSES, {"D": "public already"}):
            self.assertEqual(history.audit(Path.cwd()), (1, 1))
            history_of(author=personal, tagger=personal)
            self.rejected("commit A")
        with mock.patch.dict(history.ACCEPTED_ADDRESSES, {"A": "public already"}):
            history_of(author=personal, trailer=b"ghp_" + b"z" * 36)
            self.rejected("credential")

    def test_accepted_addresses_name_one_object_and_a_reason(self):
        for oid, reason in history.ACCEPTED_ADDRESSES.items():
            self.assertRegex(oid, r"\A[0-9a-f]{40}\Z")
            self.assertTrue(reason.strip())

    def test_a_user_folder_of_another_pc_is_found_without_knowing_it(self):
        # Put together here, because the same rule covers this file.
        for folder in (rb"C:\Users" + b"\\", b"/c/Users/", b"/home/"):
            with self.subTest(folder):
                self.data[b"A"] = b"commit", b"tree T\n\nReproduced with " + folder + b"mallory/run.json\n"
                self.rejected("Private path")
        self.data[b"A"] = b"commit", rb"tree T" + b"\n\n" + rb"Like C:\Users\Jane Doe\run.json or C:\Users\<name>"
        self.assertEqual(history.audit(Path.cwd()), (1, 1))

    def test_incomplete_or_rewritten_history(self):
        self.info = b"true\ntrue\n\n"
        self.rejected("non-shallow")
        self.info = b"true\nfalse\n\n"
        self.grafts.return_value = True
        self.rejected("grafts")
        self.grafts.return_value = False
        self.refs += b"refs/replace/F\0A\0commit\0\n"
        self.rejected("replacement")

    def test_indirect_tree_and_special_entries_are_not_ignored(self):
        self.refs = b"refs/tags/v1\0D\0tag\0tree\n"
        self.rejected("annotated commit")
        for fields in (b"120000 blob B", b"160000 commit C"):
            with self.assertRaises(history.Rejected):
                history.entries(fields + b"\tREADME.md\0")
        with self.assertRaises(history.Rejected):
            history.entries(b"100644 B 2\tREADME.md\0", index=True)

    def test_exact_index_and_bundle_match(self):
        self.index = b"100644 Z 0\tREADME.md\0"
        self.rejected("index")
        self.index = b"100644 B 0\tREADME.md\0"
        self.bundle.return_value["README.md"] = b"Changed\n"
        self.rejected("bytes")
        self.bundle.return_value["LICENSE"] = b"Another file\n"
        self.rejected("file lists")

    def test_errors_do_not_print_private_values(self):
        self.bundle.side_effect = ValueError("sensitive file and contents")
        output = io.StringIO()
        with contextlib.redirect_stderr(output):
            self.assertEqual(history.main(["--repo", "."]), 1)
        self.assertIn("source bundle", output.getvalue())
        self.assertNotIn("sensitive", output.getvalue())
        self.bundle.side_effect = None
        self.data[b"A"] = b"commit", b"tree T\nauthor Jane Doe <jane.doe@example.com> 1 +0000\n\nText\n"
        with contextlib.redirect_stderr(output):
            self.assertEqual(history.main(["--repo", "."]), 1)
        self.assertIn("commit A names a personal", output.getvalue())
        self.assertNotIn("jane", output.getvalue().lower())


if __name__ == "__main__":
    unittest.main()

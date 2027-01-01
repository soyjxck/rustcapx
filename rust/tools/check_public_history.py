"""Check a complete local release checkout before making its Git refs public.

Read only. Audit HEAD, the index, all local refs (including remote-tracking refs),
and their reachable commits, annotated tags and files. Reflogs, unreachable objects
and refs that have never been fetched are outside this check. Credential patterns
are a screen, not a substitute for reviewing the contents and author information.
"""

import argparse
import io
import os
from pathlib import Path
import re
import subprocess
import sys

import source_bundle as source


class Rejected(Exception):
    """Only fixed, non-sensitive messages may reach the terminal."""


def require(condition, message):
    if not condition:
        raise Rejected(message)


def git(root, *args, data=b""):
    # Disregard inherited repository overrides and tracing. No transport (including
    # a promisor fetch), optional index writes, replacement objects or fsmonitor.
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith("GIT_")}
    env.update(GIT_ALLOW_PROTOCOL="", GIT_NO_LAZY_FETCH="1", GIT_OPTIONAL_LOCKS="0",
               GIT_TERMINAL_PROMPT="0", GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)
    result = subprocess.run(
        ["git", "--no-pager", "--no-replace-objects", "-c", "core.fsmonitor=false", *args],
        cwd=root, env=env, input=data, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
    )
    require(result.returncode == 0, "Git could not read the complete local repository.")
    return result.stdout


# Previous synthetic screenshots remain in history. Only the current pins in
# source_bundle are allowed at HEAD, including in the distributed source ZIP.
HISTORICAL_SCREENSHOTS = {
    "docs/media/analysis-dark.png": "b93b1f0d70c6467bafe0d98f2d53ee63b7d306de89a6649ca401974762051580",
    "docs/media/analysis-light.png": "8c748ec880578965d45b8121994773a996246eeaa3883eb8c01935941a80d9b1"
}

PRIVATE = re.compile(r"(?:^|/)(?:(?:target|review|portable|rustcapx?-data|logs|__pycache__)/|"
                     r"(?:secrets?|credentials?|passwords?|id_rsa|id_ed25519)(?:[./]|$))", re.I)
CREDENTIAL = re.compile(
    rb"-----BEGIN (?:[A-Z0-9]+ )*PRIVATE KEY-----|"
    rb"\b(?:gh[pousr]_|github_pat_|glpat-|sk-(?:proj-|ant-)?|xox[baprs]-)[a-zA-Z0-9_-]{20,}|"
    rb"\b(?:AKIA|ASIA)[A-Z0-9]{16}\b|"
    rb"""(?i:\b(?:api[_-]?key|access[_-]?token|password|secret|token)\b["']?\s*[:=]\s*["']"""
    rb"""[a-z0-9_+./=-]{12,}["']|\bBearer [a-z0-9_+./=-]{20,})"""
)


def entries(data, *, index=False):
    files = {}
    for record in data.removesuffix(b"\0").split(b"\0"):
        fields, raw = record.split(b"\t", 1)
        name = raw.decode("utf-8")
        mode, second, third = fields.split()
        oid = second if index else third
        require(mode in (b"100644", b"100755") and (third == b"0" if index else second == b"blob"),
                "Links, submodules or unresolved index entries are present.")
        if name.startswith("fixtures/"):
            require(name.startswith(("fixtures/synthetic/recordings/", "fixtures/synthetic/layouts/",
                                     "fixtures/synthetic/designs/")) and name in source.FIXTURE_FILES,
                    "A tree contains inherited or unapproved fixture paths.")
        require(name not in files and name != source.MANIFEST and source.is_expected(name)
                and not PRIVATE.search(name), "A tree contains a private or unapproved path.")
        files[name] = mode, oid
    return files


def objects(root, ids):
    # Batch reads avoid starting one Git process per file. Never interpret object
    # contents as names, command arguments or error messages.
    names = sorted(ids)
    for first in range(0, len(names), 32):
        batch = names[first:first + 32]
        stream = io.BytesIO(git(root, "cat-file", "--batch", data=b"\n".join(batch) + b"\n"))
        for oid in batch:
            actual, kind, size = stream.readline().split()
            body = stream.read(int(size))
            require(actual == oid and len(body) == int(size) and stream.read(1) == b"\n",
                    "An object could not be read completely.")
            yield oid, kind, body


def audit(repo):
    root = repo.resolve(strict=True)
    info = git(root, "rev-parse", "--is-inside-work-tree", "--is-shallow-repository",
               "--show-prefix").splitlines()
    require(info == [b"true", b"false", b""], "Use the root of a complete, non-shallow checkout.")
    grafts = git(root, "rev-parse", "--git-path", "info/grafts").rstrip(b"\r\n")
    require(not os.path.lexists(root / os.fsdecode(grafts)), "Git grafts are present.")
    refs = git(root, "for-each-ref", "--format=%(refname)%00%(objectname)%00%(objecttype)%00%(*objecttype)")
    tags = set()
    for row in refs.splitlines():
        name, oid, kind, target = row.split(b"\0")
        require(not name.startswith(b"refs/replace/"), "Git replacement refs are present.")
        require(not CREDENTIAL.search(name), "Possible credential in a ref name.")
        require(kind == b"commit" or (kind == b"tag" and target == b"commit"),
                "A ref does not directly identify a commit or an annotated commit tag.")
        if kind == b"tag":
            tags.add(oid)

    head = git(root, "rev-parse", "--verify", "HEAD^{commit}").strip()
    history = git(root, "rev-list", "--all", "HEAD", "--no-commit-header", "--format=%H %T")
    commits = dict(row.split() for row in history.splitlines())
    require(head in commits, "HEAD is absent from the reachable history.")
    current = entries(git(root, "ls-tree", "-rz", "--full-tree", commits[head].decode()))
    blobs = {}
    for tree in set(commits.values()):
        files = current if tree == commits[head] else entries(
            git(root, "ls-tree", "-rz", "--full-tree", tree.decode()))
        for name, (_, oid) in files.items():
            if name in source.FIXTURE_FILES:
                require(name in current and current[name][1] == oid,
                        "A historical fixture differs from the reviewed input.")
            blobs[oid] = name
    require(entries(git(root, "ls-files", "--stage", "-z"), index=True) == current,
            "The index differs from the committed tree.")

    try:
        sources = source.collect(root)
        source.check_bundle({**sources, source.MANIFEST: source.manifest(sources)})
    except (ValueError, OSError, KeyError):
        raise Rejected("The checkout failed the source bundle checks.") from None
    require(current.keys() == sources.keys(), "HEAD and the source bundle have different file lists.")
    digests = {}
    for oid, kind, body in objects(root, blobs.keys() | commits.keys() | tags):
        expected = b"blob" if oid in blobs else b"commit" if oid in commits else b"tag"
        require(kind == expected, "A reachable object has an unexpected type.")
        name = blobs.get(oid, "")
        digest = source.sha(body)
        if kind == b"blob":
            digests[oid] = digest
            if name in source.FONTS or name in source.SCREENSHOTS:
                historical = current.get(name, (None, None))[1] != oid
                require(digest in (source.FONTS.get(name), source.SCREENSHOTS.get(name))
                        or (historical and digest == HISTORICAL_SCREENSHOTS.get(name)),
                        "A historical binary is not a reviewed asset.")
                continue
            require(source.is_text(body), "Unexpected binary data in history.")
        require(not CREDENTIAL.search(body), "Possible credential in reachable history.")
        try:
            source.check_private({name: body}, (root, Path.home()))
        except ValueError:
            raise Rejected("Private path or unreadable text in reachable history.") from None
    require(all(source.sha(data) == digests[current[name][1]] for name, data in sources.items()),
            "Committed bytes differ from the source bundle.")
    return len(commits), len(current)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, default=source.ROOT, help="Root of the local release checkout")
    args = parser.parse_args(argv)
    try:
        commits, files = audit(args.repo)
    except Rejected as error:
        print(f"Public history check failed. {error}", file=sys.stderr)
        return 1
    except (OSError, ValueError, KeyError, OverflowError):
        print("Public history check failed. Incomplete or invalid local data.", file=sys.stderr)
        return 1
    print(f"Checked {commits} reachable commits across all local refs. "
          f"{files} committed files match the source bundle.")
    return 0


if __name__ == "__main__":
    sys.exit(main())

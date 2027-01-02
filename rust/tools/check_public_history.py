"""Check a complete local release checkout before making its Git refs public.

Read only. Audit HEAD, the index, all local refs (including remote-tracking refs),
and their reachable commits, annotated tags and files. Reflogs, unreachable objects
and refs that have never been fetched are outside this check. Credential patterns
are a screen, not a substitute for reviewing the contents. Authors, committers, taggers
and the people named in trailers may only have no-reply addresses.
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
    """Only fixed, non-sensitive messages and object hashes may reach the terminal."""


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


# Previous synthetic screenshots and pre-STAT fonts remain in history. Only the current pins in
# source_bundle are allowed at HEAD, including in the distributed source ZIP.
HISTORICAL_BINARY_PINS = {
    "rust/fonts/HostGrotesk-Semibold.ttf": {
        "4b935e982eb327aedf779451e823b4262fd150f8bbb7a150c073c666eb051cc1",
    },
    "rust/fonts/HostGrotesk-Text.ttf": {
        "e2bb8cf7f7177fd64fc2149ffd7740840e552a7d0290e825d5103dd2ce1004d9",
    },
    "docs/media/analysis-dark.png": {
        "9750f9c3dc43713fc11ceb0f1bc737990d06f7d670642fb8767a615a13bfe12a",
        "b93b1f0d70c6467bafe0d98f2d53ee63b7d306de89a6649ca401974762051580",
        "3aa3235b33d431b71db5005ba9a4663ab8ab27ab33fa9a52044d27ac75860985",
    },
    "docs/media/analysis-light.png": {
        "221ab37213306e46c65b8374b715785b89dc41f968f950b266f56190dd1bb973",
        "8c748ec880578965d45b8121994773a996246eeaa3883eb8c01935941a80d9b1",
        "31a66bb1348d5b9f0d808f1bd149372ac5b452a8232e5ec1bca8b2f146e0274a",
    },
}

# Commits and tags that stay although they name a personal address, because they were public before
# anyone noticed. Each entry is the full hash of the object and the reason for keeping it:
#     "0123456789abcdef0123456789abcdef01234567": "Made on github.com without the private address",
ACCEPTED_ADDRESSES = {
}

# Nobody reads these. Every other address in a commit or tag stays in all clones for good.
NO_REPLY = re.compile(rb"(?:\d+\+)?[\w-]+(?:\[bot\])?@users\.noreply\.github\.com|no-?reply@[\w.-]+", re.I)
# The headers, also those of a tag that a merge embeds, and trailers such as Co-authored-by.
IDENTITY = re.compile(rb"^ ?(?:author|committer|tagger) .*<([^<>\n]*)> -?\d+ [+-]\d{4}$|"
                      rb"^ ?(?:[\w-]+-by|cc):.*<([^<>\n]*@[^<>\n]*)>", re.I | re.M)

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
            # One blob can appear under several paths, even in the same tree.
            # A reviewed binary at one path must not exempt any of the others.
            blobs.setdefault(oid, set()).add(name)
    require(entries(git(root, "ls-files", "--stage", "-z"), index=True) == current,
            "The index differs from the committed tree.")

    try:
        sources = source.collect(root)
        source.check_bundle({**sources, source.MANIFEST: source.manifest(sources)})
    except (ValueError, OSError, KeyError, TypeError):
        raise Rejected("The checkout failed the source bundle checks.") from None
    require(current.keys() == sources.keys(), "HEAD and the source bundle have different file lists.")
    digests = {}
    for oid, kind, body in objects(root, blobs.keys() | commits.keys() | tags):
        expected = b"blob" if oid in blobs else b"commit" if oid in commits else b"tag"
        require(kind == expected, "A reachable object has an unexpected type.")
        digest = source.sha(body)
        if kind == b"blob":
            digests[oid] = digest
            binary = False
            for name in blobs[oid]:
                if name not in source.FONTS and name not in source.SCREENSHOTS:
                    continue
                binary = True
                historical = current.get(name, (None, None))[1] != oid
                require(digest in (source.FONTS.get(name), source.SCREENSHOTS.get(name))
                        or (historical and digest in HISTORICAL_BINARY_PINS.get(name, ())),
                        "A historical binary is not a reviewed asset.")
            if binary:
                require(len(blobs[oid]) == 1, "A reviewed binary also appears at another path.")
                continue
            require(source.is_text(body), "Unexpected binary data in history.")
        elif oid.decode() not in ACCEPTED_ADDRESSES:
            addresses = [header or trailer for header, trailer in IDENTITY.findall(body)]
            require(all(not address or NO_REPLY.fullmatch(address) for address in addresses),
                    f"The {kind.decode()} {oid.decode()} names a personal e-mail address. Make it again "
                    "with a no-reply address, or add its hash to ACCEPTED_ADDRESSES in check_public_history.py.")
        require(not CREDENTIAL.search(body), "Possible credential in reachable history.")
        try:
            source.check_private({"": body}, (root, Path.home()))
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

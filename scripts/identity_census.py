#!/usr/bin/env python3
"""Identity census: no machine or personal identity in what the repository publishes.

A gate, not a report. It exits 1 when a scanned text names:

- `private-ipv4`: an address in 10/8, 172.16/12, 192.168/16 or 100.64/10 (a LAN, a VPN or a
  carrier NAT). Examples use the documentation ranges (192.0.2/24, 198.51.100/24, 203.0.113/24),
  which never match;
- `personal-mail`: an address at a personal mail provider;
- `denylist#N`: line N of the private denylist — names of machines, accounts, employers, home
  paths — which is never committed, because the list itself is the information it guards.

The denylist is read from `IDENTITY_DENYLIST` (newline-separated; CI's secret) and from
`<git common dir>/info/identity-denylist` (local, shared by every worktree, never tracked). Each
non-blank line not starting with `#` is a case-insensitive Python regular expression.

The report names the path, the line and the class only (in `--history` mode also the commit). It
never prints the matched text or a denylist entry: a gate that quotes what it found publishes it
into a CI log.

Modes:
  (default)           every tracked file, as it is in the working tree; a symlink as its target
                      text (what git stores), never the file it points at
  --staged            every staged file, as it is in the index (the pre-commit hook)
  --message FILE      one commit message (the commit-msg hook)
  --history           every blob reachable from `git rev-list --all`, once per blob id and named
                      by the first commit and path that carry it, every path name those blobs
                      were stored at (one that matches is withheld from the report), and every
                      commit message. What a push of the whole history would publish; run in CI
  --require-denylist  fail when no denylist is configured, instead of saying so

Binary files (a NUL in the first 8 KiB) are skipped and counted. Every other tracked file is
scanned; nothing is exempt. The last lines count the findings by class.
"""

import collections
import errno
import os
import re
import stat
import subprocess
import sys
import tempfile

GENERIC = (
    (
        "private-ipv4",
        re.compile(
            r"(?<![\d.])"
            r"(?:10\.\d{1,3}|172\.(?:1[6-9]|2\d|3[01])|192\.168|100\.(?:6[4-9]|[7-9]\d|1[01]\d|12[0-7]))"
            r"\.\d{1,3}\.\d{1,3}(?!\.?\d)"
        ),
    ),
    (
        "personal-mail",
        re.compile(
            # The look-behind starts a match only at a token's first character: without it a long
            # unbroken token (a base64 blob in a fixture) is re-scanned from every offset.
            r"(?<![A-Za-z0-9._%+-])[A-Za-z0-9._%+-]+@(?:gmail|googlemail|outlook|hotmail|live|icloud"
            r"|me|mac|yahoo|aol"
            r"|gmx|web|posteo|mailbox|proton|protonmail)\.[a-z]{2,3}(?:\.[a-z]{2})?\b",
            re.IGNORECASE,
        ),
    ),
)


def git(*args):
    return subprocess.run(["git", *args], check=True, capture_output=True).stdout


def denylist():
    """The configured patterns as (class, regex), and where they came from."""
    lines = []
    sources = []
    from_env = os.environ.get("IDENTITY_DENYLIST", "")
    if from_env.strip():
        lines += from_env.splitlines()
        sources.append("IDENTITY_DENYLIST")
    common = git("rev-parse", "--git-common-dir").decode().strip()
    local = os.path.join(common, "info", "identity-denylist")
    if os.path.isfile(local):
        with open(local, encoding="utf-8") as source:
            lines += source.read().splitlines()
        sources.append("<git common dir>/info/identity-denylist")
    patterns = []
    for number, line in enumerate(lines, start=1):
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        try:
            patterns.append((f"denylist#{number}", re.compile(line.strip(), re.IGNORECASE)))
        except re.error:
            sys.exit(f"identity census: denylist line {number} is not a valid regular expression")
    return patterns, sources


def read_worktree(path):
    """What a commit of `path` publishes, or None for what it cannot hold (a submodule folder).

    Opened without following a final symlink and without blocking: a tracked link is scanned as
    its target text, the bytes git stores for it, so a link to `/dev/zero` or a FIFO cannot stall
    or exhaust the scan.
    """
    try:
        fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    except FileNotFoundError:
        return None
    except OSError as error:
        if error.errno == errno.ELOOP:
            return os.fsencode(os.readlink(path))
        raise
    with os.fdopen(fd, "rb") as source:
        if not stat.S_ISREG(os.fstat(source.fileno()).st_mode):
            return None
        return source.read()


def scan(name, data, classes, hits):
    """Appends `(name, line, class)` for every class matching `data`; False when `data` is binary."""
    if b"\0" in data[:8192]:
        return False
    text = data.decode("utf-8", errors="replace")
    found = set()
    for label, pattern in classes:
        for match in pattern.finditer(text):
            found.add((text.count("\n", 0, match.start()) + 1, label))
    hits.extend((name, number, label) for number, label in sorted(found))
    return True


def history_objects():
    """What `git rev-list --all` reaches: `(blobs, paths)`.

    `blobs` lists every blob once per blob id as `(blob, commit, path)`, named by the oldest commit
    whose diff introduces it; `paths` maps every path a blob was ever stored at to the oldest commit
    that stores one there. Every blob in a reachable tree appears in some such diff: a root
    commit's whole tree, or a change against a parent (`-m` diffs a merge against each parent, so a
    conflict resolution is not missed).
    """
    raw = git(
        "log", "--all", "--reverse", "--root", "-m", "--no-renames", "--raw", "--no-abbrev",
        "--format=%H",
    )
    blobs = {}
    paths = {}
    commit = None
    for line in raw.decode("utf-8", errors="replace").splitlines():
        if not line:
            continue
        if not line.startswith(":"):
            commit = line
            continue
        meta, _, path = line.partition("\t")
        fields = meta[1:].split(" ")
        new_mode, blob = fields[1], fields[3]
        # A deletion carries no new blob; a submodule entry names a commit of another repository.
        if new_mode in ("000000", "160000"):
            continue
        paths.setdefault(path, commit)
        blobs.setdefault(blob, (commit, path))
    return [(blob, commit, path) for blob, (commit, path) in blobs.items()], paths


def read_blobs(blobs):
    """Yields `(blob, commit, path, bytes)` for each `(blob, commit, path)`, through one `git cat-file`."""
    with tempfile.TemporaryFile() as listing:
        listing.write("".join(f"{blob}\n" for blob, _, _ in blobs).encode())
        listing.seek(0)
        with subprocess.Popen(["git", "cat-file", "--batch"], stdin=listing, stdout=subprocess.PIPE) as batch:
            for blob, commit, path in blobs:
                header = batch.stdout.readline().split()
                if len(header) != 3:
                    sys.exit(f"identity census: git cat-file could not read blob {blob}")
                data = batch.stdout.read(int(header[2]))
                batch.stdout.read(1)
                yield blob, commit, path, data
        if batch.returncode:
            sys.exit("identity census: git cat-file failed")


def scan_history(classes, hits):
    """Scans every reachable path name, blob and commit message; returns `(scanned, binary)`.

    A path name that matches a class is itself identity, so it is reported as a finding without
    the path, and the findings in the blobs stored at it name the blob id instead of the path.
    """
    blobs, paths = history_objects()
    withheld = set()
    for path, commit in paths.items():
        for label in sorted({label for label, pattern in classes if pattern.search(path)}):
            hits.append((f"{commit[:12]}:<path withheld>", "path", label))
            withheld.add(path)
    scanned = binary = 0
    for blob, commit, path, data in read_blobs(blobs):
        shown = f"<path withheld, blob {blob[:12]}>" if path in withheld else path
        if scan(f"{commit[:12]}:{shown}", data, classes, hits):
            scanned += 1
        else:
            binary += 1
    for entry in git("log", "--all", "-z", "--format=%H%n%B").split(b"\0"):
        if not entry:
            continue
        commit, _, body = entry.partition(b"\n")
        scan(f"{commit.decode()[:12]}:commit message", body, classes, hits)
        scanned += 1
    return scanned, binary


def main(argv):
    args = list(argv)
    require = "--require-denylist" in args
    staged = "--staged" in args
    history = "--history" in args
    message = None
    if "--message" in args:
        at = args.index("--message")
        if at + 1 >= len(args):
            sys.exit("identity census: --message needs a file")
        message = args[at + 1]

    os.chdir(git("rev-parse", "--show-toplevel").decode().strip())
    deny, sources = denylist()
    if not deny:
        if require:
            sys.exit("identity census: no denylist configured (IDENTITY_DENYLIST or info/identity-denylist)")
        print(
            "identity census: no denylist configured; only private-ipv4 and personal-mail ran",
            file=sys.stderr,
        )
    classes = (*GENERIC, *deny)
    hits = []

    if message is not None:
        with open(message, "rb") as source:
            scan("commit message", source.read(), classes, hits)
        scanned, binary = 1, 0
    elif history:
        scanned, binary = scan_history(classes, hits)
    else:
        if staged:
            listed = git("diff", "--cached", "--name-only", "-z", "--diff-filter=ACMR")
        else:
            listed = git("ls-files", "-z")
        paths = [p.decode() for p in listed.split(b"\0") if p]
        scanned = binary = 0
        for path in paths:
            if staged:
                data = git("show", f":{path}")
            else:
                data = read_worktree(path)
                if data is None:
                    continue
            if scan(path, data, classes, hits):
                scanned += 1
            else:
                binary += 1

    for name, number, label in hits:
        print(f"{name}:{number}: {label}")
    by_class = collections.Counter(label for _, _, label in hits)
    for label, count in sorted(by_class.items()):
        print(f"identity census: {label}: {count}", file=sys.stderr)
    summary = (
        f"identity census: {len(hits)} finding(s); {scanned} scanned, {binary} binary skipped; "
        f"classes: generic + {len(deny)} denylist "
        f"({', '.join(sources) or 'none'})"
    )
    print(summary, file=sys.stderr)
    return 1 if hits else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

#!/usr/bin/env python3
"""Run a cargo command in a snapshot of one exact commit (standalone, stdlib only).

    snaprun.py --repo R --commit SHA --trees DIR [--seed TARGET ...] [--profile release]
               [--source-tar TAR] [--artifact NAME=REL ...] --out OUT -- cargo build ...

Builds never run in a live, shared checkout. The snapshot is a detached git worktree at
SHA under --trees (or an extracted `git archive` on a host without the repo). Its target/
is seeded once from the newest candidate profile dir with `cp -a --reflink=always`; when
reflink fails it builds cold, never a full copy. Nothing goes under /tmp (tmpfs).
Artifacts are copied to OUT/artifact/NAME with meta.json beside them.
"""

import argparse
import fcntl
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as stream:
        for block in iter(lambda: stream.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def on_tmpfs(path):
    path = str(Path(path).absolute())
    best, kind = "", ""
    for line in Path("/proc/mounts").read_text().splitlines():
        parts = line.split()
        if path == parts[1] or path.startswith(parts[1].rstrip("/") + "/"):
            if len(parts[1]) >= len(best):
                best, kind = parts[1], parts[2]
    return kind in ("tmpfs", "ramfs") or path.startswith("/tmp/")


def git(tree, *args):
    return subprocess.run(["git", "-C", str(tree), *args], check=True, capture_output=True, text=True,
                          stdin=subprocess.DEVNULL).stdout.strip()


def snapshot(args, tree):
    if tree.exists():
        return
    partial = tree.with_name(tree.name + ".partial")
    if args.source_tar:
        shutil.rmtree(partial, ignore_errors=True)
        partial.mkdir(parents=True)
        subprocess.run(["tar", "-x", "-f", args.source_tar, "-C", str(partial)], check=True)
        partial.rename(tree)
        return
    subprocess.run(["git", "-C", args.repo, "worktree", "prune"], capture_output=True)
    git(args.repo, "worktree", "add", "--detach", "--quiet", str(tree), args.commit)
    if git(tree, "rev-parse", "HEAD") != args.commit:
        raise SystemExit(f"snapshot {tree} is not at {args.commit}")


def same_file(a, b):
    try:
        if a.stat().st_size != b.stat().st_size:
            return False
        with open(a, "rb") as x, open(b, "rb") as y:
            while True:
                left, right = x.read(1 << 20), y.read(1 << 20)
                if left != right:
                    return False
                if not left:
                    return True
    except OSError:
        return False


def source_files(tree):
    """Relative paths of the tree's source files: git's view in a worktree, else every file
    outside target/ (an extracted source archive)."""
    if (tree / ".git").exists():
        listed = subprocess.run(["git", "-C", str(tree), "ls-files", "-z", "--cached", "--others",
                                 "--exclude-standard"], check=True, capture_output=True, stdin=subprocess.DEVNULL).stdout
        return [n for n in listed.decode(errors="surrogateescape").split("\0") if n]
    names = []
    for root, dirs, files in os.walk(tree):
        if Path(root) == tree:
            dirs[:] = [d for d in dirs if d != "target"]
        names += [str(Path(root, f).relative_to(tree)) for f in files]
    return names


def align_mtimes(tree, source):
    """Make cargo's mtime freshness in `tree` match the seed's source tree `source`.

    Cargo judges a path crate fresh when none of its source files is newer than its recorded
    build. A seed copies artifacts with their old mtimes, but `tree`'s checkout mtimes say
    nothing about which sources those artifacts were built from: a tree checked out before the
    seed's artifacts were built looks fresh against them even where its sources differ, and
    serves a stale rlib (labd test 1018-200059-crown-load-tests-9f0a: flora's new function
    "not found"). So every file identical to the source tree's takes that file's mtime (it is
    exactly as fresh there as here), and every other file is stamped now, newer than any
    seeded artifact, so its crate rebuilds. With no usable source tree (no Cargo.toml there)
    every file is stamped now. Returns (identical, stamped)."""
    tree = Path(tree)
    source = Path(source) if source and (Path(source) / "Cargo.toml").is_file() else None
    now = time.time_ns()
    identical = stamped = 0
    for name in source_files(tree):
        mine = tree / name
        theirs = source / name if source else None
        if mine.is_symlink() or not mine.is_file():
            continue
        if theirs is not None and theirs.is_file() and same_file(mine, theirs):
            mtime = theirs.stat().st_mtime_ns
            identical += 1
        else:
            mtime = now
            stamped += 1
        if mine.stat().st_mtime_ns != mtime:
            os.utime(mine, ns=(mtime, mtime))
    return identical, stamped


def seed(args, tree, log):
    target = tree / "target"
    if (target / args.profile).exists():
        return f"reused {target}"
    candidates = [Path(s).expanduser() / args.profile for s in args.seed]
    candidates += [t / "target" / args.profile for t in Path(args.trees).glob("*") if t != tree and t.is_dir()]
    candidates = [c for c in candidates if c.is_dir() and not on_tmpfs(c)]
    if not candidates:
        return "cold: no seed target"
    source = max(candidates, key=lambda c: c.stat().st_mtime)
    (target / args.profile).parent.mkdir(parents=True, exist_ok=True)
    started = time.monotonic()
    done = subprocess.run(["cp", "-a", "--reflink=always", str(source), str(target / args.profile)],
                          capture_output=True, text=True, stdin=subprocess.DEVNULL)
    if done.returncode:
        shutil.rmtree(target / args.profile, ignore_errors=True)
        log.write(f"reflink seed from {source} failed ({done.stderr.strip()[-200:]}); building cold\n")
        return f"cold: reflink from {source} failed"
    # The seed's source tree is the directory holding its target/; without one (a bare target
    # dir), every source file is stamped now and only non-path dependencies stay fresh.
    origin = source.parent.parent if source.parent.name == "target" else None
    identical, stamped = align_mtimes(tree, origin)
    note = f"; mtimes: {identical} files as in {origin}, {stamped} stamped now"
    return f"seeded from {source} in {time.monotonic() - started:.1f}s{note}"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--repo")
    parser.add_argument("--commit", required=True)
    parser.add_argument("--trees", required=True)
    parser.add_argument("--seed", action="append", default=[])
    parser.add_argument("--profile", default="release")
    parser.add_argument("--source-tar")
    parser.add_argument("--target-dir")
    parser.add_argument("--artifact", action="append", default=[])
    parser.add_argument("--out", required=True)
    parser.add_argument("command", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    command = args.command[1:] if args.command[:1] == ["--"] else args.command
    trees, out = Path(args.trees).expanduser(), Path(args.out)
    for path in (trees, out):
        if on_tmpfs(path):
            raise SystemExit(f"refusing tmpfs path {path}")
    trees.mkdir(parents=True, exist_ok=True)
    out.mkdir(parents=True, exist_ok=True)
    tree = trees / args.commit[:16]
    log = sys.stderr
    with open(trees / f"{args.commit[:16]}.lock", "w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        snapshot(args, tree)
        seeded = seed(args, tree, log)
    log.write(f"snapshot {tree} at {args.commit}; {seeded}\n")
    log.flush()
    os.utime(tree)
    target = Path(args.target_dir or tree / "target").resolve()
    if on_tmpfs(target):
        raise SystemExit(f"refusing tmpfs target {target}")
    env = os.environ | {"CARGO_TARGET_DIR": str(target)}
    rc = subprocess.run(command, cwd=tree, env=env, stdin=subprocess.DEVNULL).returncode
    if args.source_tar is None and git(tree, "rev-parse", "HEAD") != args.commit:
        raise SystemExit("snapshot HEAD moved during the build")
    if rc:
        return rc
    meta = dict(commit=args.commit, seed=seeded, tree=str(tree), command=command, files={})
    for item in args.artifact:
        name, _, relative = item.partition("=")
        source = target / relative
        destination = out / "artifact" / name
        destination.parent.mkdir(parents=True, exist_ok=True)
        temporary = destination.with_name(f".{name}.tmp")
        subprocess.run(["cp", "--reflink=auto", str(source), str(temporary)], check=True)
        temporary.replace(destination)
        meta["files"][name] = sha256(destination)
    if args.artifact:
        (out / "artifact" / "meta.json").write_text(json.dumps(meta, indent=1) + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())

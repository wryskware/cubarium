#!/usr/bin/env python3
"""Run a cargo command in a snapshot of one exact commit (standalone, stdlib only).

    snaprun.py --repo R --commit SHA --trees DIR [--seed TARGET ...] [--profile release]
               [--source-tar TAR] [--artifact NAME=REL ...] --out OUT -- cargo build ...

Builds never run in a live, shared checkout. The snapshot is a detached git worktree at
SHA under --trees (or an extracted `git archive` on a host without the repo). Its target/
is seeded once from the newest candidate profile dir: when that candidate's target is a btrfs
subvolume, target/ becomes a writable snapshot of it (one metadata operation); otherwise
target/ is a new subvolume (a plain directory off btrfs) and the profile is copied in with
`cp -a --reflink=always`; when reflink fails it builds cold, never a full copy. The seed runs
once per tree under the tree's lock, into a temporary name renamed into place (seed()). labd's janitor
deletes a pruned tree's target with `btrfs subvolume delete` (delete_tree). Nothing goes
under /tmp (tmpfs).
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


def fs_type(path):
    """The filesystem type of the mount holding `path` (longest /proc/mounts prefix)."""
    path = str(Path(path).absolute())
    best, kind, options = "", "", ""
    for line in Path("/proc/mounts").read_text().splitlines():
        parts = line.split()
        if path == parts[1] or path.startswith(parts[1].rstrip("/") + "/"):
            if len(parts[1]) >= len(best):
                best, kind, options = parts[1], parts[2], parts[3]
    return kind, options


def is_subvolume(path):
    """True when `path` is the root of a btrfs subvolume (inode 256 on btrfs)."""
    path = Path(path)
    try:
        return (path.is_dir() and not path.is_symlink() and path.stat().st_ino == 256
                and fs_type(path.resolve())[0] == "btrfs")
    except OSError:
        return False


def subvolume_rm_allowed(path):
    """True when this user may `btrfs subvolume delete` under `path`: root, or a mount with
    user_subvol_rm_allowed. LABD_SUBVOL_RM=delete|rm forces the answer (tests)."""
    forced = os.environ.get("LABD_SUBVOL_RM", "auto")
    if forced in ("delete", "rm"):
        return forced == "delete"
    return os.geteuid() == 0 or "user_subvol_rm_allowed" in fs_type(Path(path).resolve())[1].split(",")


def make_target(path):
    """Create an empty target directory: a btrfs subvolume where possible, else a directory."""
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    if fs_type(path.parent.resolve())[0] == "btrfs":
        done = subprocess.run(["btrfs", "subvolume", "create", str(path)], capture_output=True,
                              stdin=subprocess.DEVNULL)
        if done.returncode == 0:
            return "subvolume"
    path.mkdir(parents=True, exist_ok=True)
    return "directory"


def snapshot_target(source, target):
    """Make `target` a writable snapshot of the subvolume `source`. True on success."""
    if not is_subvolume(source) or os.path.lexists(target):
        return False
    Path(target).parent.mkdir(parents=True, exist_ok=True)
    done = subprocess.run(["btrfs", "subvolume", "snapshot", str(source), str(target)], capture_output=True,
                          stdin=subprocess.DEVNULL)
    return done.returncode == 0


def io_full_avg60(path="/proc/pressure/io"):
    """The "full" avg60 percent of IO pressure (0.0 when PSI is unavailable)."""
    try:
        for line in Path(os.environ.get("LABD_PSI_IO", path)).read_text().splitlines():
            if line.startswith("full "):
                return float(line.split("avg60=")[1].split()[0])
    except (OSError, IndexError, ValueError):
        pass
    return 0.0


def delete_tree(tree, log=None):
    """Delete a snapshot tree. Its target/ subvolume goes by `btrfs subvolume delete`, which
    returns at once while the btrfs cleaner frees the space in the background; the rest (the
    source checkout) is left for the caller's rm. Returns (subvolume deleted, rm argv): the
    caller runs the argv (rm -rf at the lowest best-effort IO priority) detached. Without user_subvol_rm_allowed
    the delete falls back to that rm for the whole tree, and says so in `log`."""
    tree = Path(tree)
    target = tree / "target"
    deleted = False
    if is_subvolume(target):
        if subvolume_rm_allowed(target):
            done = subprocess.run(["btrfs", "subvolume", "delete", str(target)], capture_output=True, text=True,
                                  stdin=subprocess.DEVNULL, timeout=120)
            deleted = done.returncode == 0
            if not deleted and log:
                log(f"btrfs subvolume delete {target} failed ({done.stderr.strip()[-200:]}); rm -rf instead")
        elif log:
            log(f"WARNING: {target} is a subvolume but its mount lacks user_subvol_rm_allowed; "
                "rm -rf at low IO priority instead (slow, as much IO as a full delete)")
    # Best-effort at the lowest level, not idle (-c 3): /build's BFQ can starve idle-class IO, and an
    # idle-class rm holding a btrfs transaction commit stalls every writer behind it.
    return deleted, ["ionice", "-c", "2", "-n", "7", "nice", "-n", "19", "rm", "-rf", "--", str(tree)]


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


def tree_lock(trees, name, mode=fcntl.LOCK_EX):
    """Open and flock <trees>/<name>.lock (the janitor takes the same lock before pruning <name>).
    Returns the open file (closing it releases the lock), or None when a non-blocking lock is held."""
    stream = open(Path(trees) / f"{name}.lock", "a")
    try:
        fcntl.flock(stream, mode)
    except BlockingIOError:
        stream.close()
        return None
    return stream


def seed_candidates(args, tree):
    """Profile dirs to seed from, newest first: the --seed targets, then other snapshot trees. Never a
    tree being made (.partial) or being deleted (.trash-*): a pruned tree vanishes under the copy
    (1022-011516-lifespan-tests-check-ws-0b3f seeded from a .trash-* tree and lost its target)."""
    candidates = [Path(s).expanduser() / args.profile for s in args.seed]
    candidates += [t / "target" / args.profile for t in Path(args.trees).glob("*")
                   if t != tree and t.is_dir() and not t.name.startswith(".") and not t.name.endswith(".partial")]
    found = []
    for c in candidates:
        try:
            if c.is_dir() and not on_tmpfs(c):
                found.append((c.stat().st_mtime, c))
        except OSError:
            continue
    return [c for _, c in sorted(found, key=lambda pair: pair[0], reverse=True)]


def seed(args, tree, log):
    """Seed tree/target/<profile> once. The caller holds the tree's lock (tree_lock), so one seed per
    tree runs at a time; every seed is built under a temporary name and renamed into place, so a
    seed that fails removes only its own temporary copy and never a target another job uses. When
    no seed works, the profile dir is still created (claimed) under the lock: the next job at this
    commit then finds it and builds into it rather than copying over a running cold build."""
    target = tree / "target"
    profile_dir = target / args.profile
    if profile_dir.exists():
        return f"reused {target}"
    started = time.monotonic()
    tag = f"seed-{os.getpid()}-{time.monotonic_ns()}"
    how = None
    for source in seed_candidates(args, tree):
        origin_tree = source.parent.parent
        # A candidate snapshot tree is held with a shared lock while it is read: the janitor
        # (exclusive, non-blocking) then skips it. A held candidate is passed over.
        guard = None
        if origin_tree.parent == Path(args.trees):
            guard = tree_lock(args.trees, origin_tree.name, fcntl.LOCK_SH | fcntl.LOCK_NB)
            if guard is None:
                continue
        try:
            source_target = source.parent.resolve()
            if not target.exists() and is_subvolume(source_target):
                temporary = tree / f".target.{tag}"
                if snapshot_target(source_target, temporary):
                    # The snapshot carries the source's .wrysk-tree marker; rustc-gentle would
                    # refuse to build this tree into a target that names another tree.
                    if (temporary / ".wrysk-tree").exists():
                        (temporary / ".wrysk-tree").write_text(f"{tree}\n")
                    (temporary / args.profile).mkdir(parents=True, exist_ok=True)
                    try:
                        os.rename(temporary, target)
                    except OSError:
                        delete_tree_target(temporary)
                    else:
                        how = f"snapshot of {source_target}"
                        break
            if not target.exists():
                make_target(target)
            temporary = target / f".{args.profile}.{tag}"
            done = subprocess.run(["cp", "-a", "--reflink=always", str(source), str(temporary)],
                                  capture_output=True, text=True, stdin=subprocess.DEVNULL)
            if done.returncode == 0:
                try:
                    os.rename(temporary, profile_dir)
                except OSError:
                    shutil.rmtree(temporary, ignore_errors=True)
                    return f"reused {target} (appeared during the seed)"
                how = f"reflink copy of {source}"
                break
            shutil.rmtree(temporary, ignore_errors=True)
            log.write(f"reflink seed from {source} failed ({done.stderr.strip()[-200:]})\n")
        finally:
            if guard:
                guard.close()
    if how is None:
        if not target.exists():
            make_target(target)
        profile_dir.mkdir(parents=True, exist_ok=True)
        log.write("no usable seed; building cold\n")
        return "cold: no usable seed target"
    # The seed's source tree is the directory holding its target/; without one (a bare target
    # dir), every source file is stamped now and only non-path dependencies stay fresh.
    origin = source.parent.parent if source.parent.name == "target" else None
    identical, stamped = align_mtimes(tree, origin)
    note = f"; mtimes: {identical} files as in {origin}, {stamped} stamped now"
    return f"seeded: {how} in {time.monotonic() - started:.1f}s{note}"


def delete_tree_target(path):
    """Remove a target this process just created: a subvolume by `btrfs subvolume delete` when
    allowed, else rm."""
    if is_subvolume(path) and subvolume_rm_allowed(path):
        if subprocess.run(["btrfs", "subvolume", "delete", str(path)], capture_output=True,
                          stdin=subprocess.DEVNULL).returncode == 0:
            return
    shutil.rmtree(path, ignore_errors=True)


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
    with tree_lock(trees, args.commit[:16]):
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

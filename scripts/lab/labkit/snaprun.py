#!/usr/bin/env python3
"""Run a cargo command in a snapshot of one exact commit (standalone, stdlib only).

    snaprun.py --repo R --commit SHA --slots DIR --slot-count N [--slot-wait-s S] [--seed TARGET ...]
               [--profile release] [--artifact NAME=REL ...] --out OUT -- cargo build ...
    snaprun.py [--repo R] --commit SHA --trees DIR [--source-tar TAR] ...   (per-commit trees)
    snaprun.py --trees DIR --lease-tree SHA [--lease-tree SHA ...] -- COMMAND ...

Builds never run in a live, shared checkout. With --slots (labd's local builds and tests) the
build leases one of a fixed pool of persistent worktrees, <slots>/<k> (lease_slot), resets it to
SHA in place (prepare_slot) and releases it when the command and the artifact copy are done:
nothing is created or deleted per commit. See "Build slots" below.

Otherwise (--trees: remote hosts, and labd with [build] slots = 0) the snapshot is a detached
git worktree at SHA under --trees (or an extracted `git archive` on a host without the repo). Its target/
is seeded once from the newest candidate profile dir: when that candidate's target is a btrfs
subvolume, target/ becomes a writable snapshot of it (one metadata operation); otherwise
target/ is a new subvolume (a plain directory off btrfs) and the profile is copied in with
`cp -a --reflink=always`; when reflink fails it builds cold, never a full copy. The seed runs
once per tree under the tree's lock, into a temporary name renamed into place (seed()). A job holds
its tree's lock to its end, so a second job of the commit on the host takes the next tree,
<commit16>-2 and on (pick_tree), rather than waiting for the first job's run. labd's janitor
deletes a pruned tree's target with `btrfs subvolume delete` (delete_tree). Nothing goes
under /tmp (tmpfs).
With --target-dir (a remote host's shared target; --source-tar required) the job holds that target,
or the host's next one while it is held (shared_targets), from before cargo to the end of its
command. Its tree is then not a per-commit tree under --trees but the held target's own checkout,
<target's parent>/checkouts/<target's name>, refreshed to SHA (refresh_checkout), and the tree's
mtimes are set against the target (present_tree, "the host's shared target" below): never another
tree's units.
Artifacts are copied to OUT/artifact/NAME with meta.json beside them.
Jobs that read source trees after building must wrap their entire command with --lease-tree
for each commit. Shared lease locks outlive builds; the job inherits them so killing just the
wrapper cannot unprotect its surviving child. Process exit releases the locks automatically.
The janitor takes an exclusive lease before pruning. Lease and build lock files stay in place
to prevent waiters and new callers from locking different inodes.
"""

import argparse
import base64
from contextlib import ExitStack
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time
import zlib

try:
    from . import build_cache
except ImportError:  # Also shipped as standalone scripts to execution hosts.
    import build_cache


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as stream:
        for block in iter(lambda: stream.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def mounts():
    """/proc/mounts lines; none on a host without /proc (macOS: no btrfs, no tmpfs checks there)."""
    try:
        return Path("/proc/mounts").read_text().splitlines()
    except OSError:
        return []


def on_tmpfs(path):
    path = str(Path(path).absolute())
    best, kind = "", ""
    for line in mounts():
        parts = line.split()
        if path == parts[1] or path.startswith(parts[1].rstrip("/") + "/"):
            if len(parts[1]) >= len(best):
                best, kind = parts[1], parts[2]
    return kind in ("tmpfs", "ramfs") or path.startswith("/tmp/")


def fs_type(path):
    """The filesystem type of the mount holding `path` (longest /proc/mounts prefix)."""
    path = str(Path(path).absolute())
    best, kind, options = "", "", ""
    for line in mounts():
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


def full_commit(repo, commit):
    """`commit` as its full sha when `repo` knows it, else unchanged (the checks below then fail
    on it by name). A spec may name its commit by a short sha; every check here compares full
    ones (`rev-parse HEAD`), so a short sha used to abort a ready slot as "not at" its own commit."""
    try:
        return git(repo, "rev-parse", "--verify", "--quiet", f"{commit}^{{commit}}") or commit
    except subprocess.CalledProcessError:
        return commit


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


# One commit, several trees. A job holds its tree's lock for its whole command (the snapshot, the
# seed or the shared target's presentation, the build and the run), so a second job of the same
# commit on one host used to wait silently for the first one's whole run: three hours behind a
# grow job, 1210-102519-opening-world-seed-6-8478. A second job now takes its own copy of the
# source, as a second checkout would: <commit16>-2, -3 ... (pick_tree). Since LABD-CHECKOUT a job
# with a shared --target-dir runs in that target's checkout instead (run_in_checkout); these trees
# are labd's local ones with [build] slots = 0.
TREE_COPIES = 8   # most trees of one commit on a host; past them a job waits for one (wait note)


def tree_names(commit):
    """A commit's tree names on a host, in the order a job tries them."""
    base = commit[:16]
    return [base] + [f"{base}-{k}" for k in range(2, TREE_COPIES + 1)]


def pick_tree(trees, commit, log, poll_s=5.0):
    """Lock the first of the commit's trees no other job holds (tree_names) and return (its path,
    the lock). While all are held (TREE_COPIES jobs of one commit on one host) it waits for any,
    with a wait note (write_wait)."""
    names, waited = tree_names(commit), False
    try:
        while True:
            for name in names:
                stream = tree_lock(trees, name, fcntl.LOCK_EX | fcntl.LOCK_NB)
                if stream is not None:
                    if name != names[0]:
                        log.write(f"tree {names[0]} is in use by another job of this commit: using {name}\n")
                    return Path(trees) / name, stream
            if not waited:
                log.write(f"waiting for a tree of {commit[:16]}: all {len(names)} are in use by jobs of this commit\n")
                log.flush()
                write_wait(f"a tree of commit {commit[:16]}", f"{len(names)} jobs of this commit")
                waited = True
            time.sleep(poll_s)
    finally:
        if waited:
            write_wait(None)


def write_wait(what, holder=None):
    """Tell labd what this task waits for (labd's poll reads $LABD_WAIT_FILE, which taskwrap.py
    sets, into `lab status`), or that it waits no longer (what = None). Without the variable (run
    by hand, or by an older wrapper) it does nothing. Never fails the job."""
    path = os.environ.get("LABD_WAIT_FILE")
    if not path:
        return
    try:
        if what is None:
            Path(path).unlink(missing_ok=True)
            return
        temporary = Path(path).with_name(f".{Path(path).name}.{os.getpid()}")
        temporary.write_text(json.dumps(dict(what=what, holder=holder, since=time.time())) + "\n")
        os.replace(temporary, path)
    except OSError:
        pass


def run_with_tree_leases(trees, commits, command):
    """Keep every named tree available until the job command exits (including its builds)."""
    with ExitStack() as leases:
        inherited = []
        for commit in sorted(set(commits)):
            if not commit or any(c not in "0123456789abcdefABCDEF" for c in commit):
                raise ValueError("--lease-tree requires a hexadecimal commit")
            stream = leases.enter_context(tree_lock(trees, commit[:16] + ".lease", fcntl.LOCK_SH))
            inherited.append(stream.fileno())
        return subprocess.call(command, pass_fds=tuple(inherited))


def seed_candidates(args, tree):
    """Profile dirs to seed from, newest first: the --seed targets, then other snapshot trees. Never a
    tree being made (.partial) or being deleted (.trash-*): a pruned tree vanishes under the copy
    (1022-011516-lifespan-tests-check-ws-0b3f seeded from a .trash-* tree and lost its target)."""
    candidates = [Path(s).expanduser() / args.profile for s in args.seed]
    if getattr(args, "trees", None):   # a build slot seeds from --seed only (never another slot)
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
        if getattr(args, "trees", None) and origin_tree.parent == Path(args.trees):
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


def link_target(tree, target_dir):
    """tree/target as a link to the host's shared target dir (made if missing): cargo builds there
    (CARGO_TARGET_DIR) and a script's target/<profile>/... path finds the same files."""
    shared = Path(target_dir).expanduser().resolve()
    shared.mkdir(parents=True, exist_ok=True)
    link = tree / "target"
    # A tree's earlier job may have held another of the host's shared targets: point the link at
    # the one this job holds.
    if link.is_symlink() and Path(os.readlink(link)) != shared:
        link.unlink()
    if not link.exists() and not link.is_symlink():
        link.symlink_to(shared)
    return f"linked {link} -> {shared}"


# ------------------------------------------------------------------ the host's shared target
# Remote cargo-test and tree jobs build every commit's tree into one shared --target-dir. Cargo
# names a workspace crate's units by its path relative to the workspace root (-C metadata), so
# every tree's cubarium-voxel is the same unit there, and cargo judges it fresh by mtimes alone:
# no source file newer than the unit's last build. A tree unpacked from `git archive` carries its
# commit's time on every file, older than any build another tree made since, so a newer commit
# was handed the older tree's rlibs and test binaries (1207-230351-weather-timing-fauna-vox-99bb,
# -234238-...-be79: "no field dry_season_jitter_days"; a test can as well pass against old code).
#
#   <target>/.labd-hold.lock     held exclusively from present_tree through the end of the job's
#                                command (and inherited by it), so one tree at a time builds and
#                                runs out of the target: nextest runs each test as a new process
#                                of a binary another tree's build would replace. A host has
#                                LABD_SHARED_TARGETS of them (target, target-2, ...; default 2), each
#                                with its own record below; a job takes the first one free
#   <target>/.labd-holder.json   who holds it (for the waiting job's log)
#   <target>/.labd-sources.json  the tree last presented to cargo here: {path: [sha1, mtime_ns]}
#
# present_tree gives each of the tree's files the mtime its content was first presented with
# (unchanged since: every unit built since then was built from this content) and stamps every
# other file now (newer than every unit built so far, so its crate and its dependants rebuild).
# A warm job rebuilds just the crates whose files differ from the tree before it, as a checkout
# in one worktree would. remote_prune deletes only unit dirs under the profile dirs, never these.
#
# One checkout per shared target (LABD-CHECKOUT, 2026-12-13). Cargo judges a unit fresh without
# its tree's path, so a test binary of a crate no commit since has changed is reused as built, and
# it carries env!("CARGO_MANIFEST_DIR") of the tree it was built in. With a tree per commit under
# trees/ that path pointed at a tree the janitor had since pruned, and a test reading a fixture
# through it failed with NotFound (cubarium-voxel's dry_soil map test: 1213-175251-birth-hitches-suite-
# c7dc on eidolon, 1213-181125-birth-hitches2-suite-ec2a on vesper). Every job in a target now builds
# and runs from one fixed path, <target's parent>/checkouts/<target's name>, refreshed to its commit
# while it holds the target, as a developer's one checkout per target dir would be: every binary in
# the target names a live tree, holding the files of the commit being tested.

HOLD_LOCK = ".labd-hold.lock"
HOLDER = ".labd-holder.json"
SOURCES = ".labd-sources.json"
# 2: trees are the target's checkout. A record of version 1 was made by per-commit trees, whose
# binaries name trees the janitor prunes: it counts as no record, so each target rebuilds once.
RECORD_VERSION = 2
CHECKOUTS = "checkouts"


def file_sha1(path):
    digest = hashlib.sha1()
    with open(path, "rb") as stream:
        for block in iter(lambda: stream.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def present_tree(target, tree):
    """Set the mtimes of `tree`'s source files for cargo's freshness against the shared `target`,
    and record the tree there (SOURCES). The caller holds the target (hold_target). Returns
    (kept, stamped): files given their recorded mtime, files stamped now."""
    target, tree = Path(target), Path(tree)
    try:
        recorded = json.loads((target / SOURCES).read_text())
        last = recorded["files"] if recorded.get("version") == RECORD_VERSION else {}
        if not isinstance(last, dict):
            last = {}
    except (OSError, ValueError, KeyError, TypeError, AttributeError):
        last = {}   # never presented (or unreadable): every file is stamped now, a full workspace rebuild
    now = time.time_ns()
    files, kept, stamped = {}, 0, 0
    for name in source_files(tree):
        mine = tree / name
        if mine.is_symlink() or not mine.is_file():
            continue
        digest = file_sha1(mine)
        entry = last.get(name)
        # A malformed entry (outside corruption) counts as no record for that file: stamped now.
        if (isinstance(entry, list) and len(entry) == 2 and entry[0] == digest
                and isinstance(entry[1], int) and not isinstance(entry[1], bool) and entry[1] > 0):
            mtime, kept = entry[1], kept + 1
        else:
            mtime, stamped = now, stamped + 1
        if mine.stat().st_mtime_ns != mtime:
            os.utime(mine, ns=(mtime, mtime))
        files[name] = [digest, mtime]
    # Written after every mtime is set; a path this tree lacks leaves the record, so a tree that
    # brings it back stamps it now. A crash before this line leaves the old record, still true.
    temporary = target / f".{SOURCES}.{os.getpid()}"
    temporary.write_text(json.dumps(dict(version=RECORD_VERSION, tree=str(tree), files=files)) + "\n")
    os.replace(temporary, target / SOURCES)
    return kept, stamped


def shared_targets(base):
    """The host's shared targets, in the order a job tries them: `base`, then `base`-2 ... -N
    (N = LABD_SHARED_TARGETS, default 2). A job holds one for its whole command, a long run included
    (1208-061244-rs-verify-game512-30d held eidolon's only one for ~5 h, and every other job there
    waited), so a second one lets other jobs build and run meanwhile."""
    base = Path(base)
    try:
        count = max(1, int(os.environ.get("LABD_SHARED_TARGETS", "2")))
    except ValueError:
        count = 2
    return [base] + [base.with_name(f"{base.name}-{k}") for k in range(2, count + 1)]


def hold_target(target, commit, log, poll_s=5.0):
    """Hold one of the host's shared targets (shared_targets(target): the first free one; while all
    are held, wait for any) exclusively for a job of `commit`, and name it the holder (HOLDER).
    Returns (the open lock file: closing every copy releases it, the target held). The caller then
    refreshes the target's checkout and presents it (refresh_checkout, present_tree)."""
    targets = shared_targets(target)
    stream, waited = None, False
    while stream is None:
        for candidate in targets:
            candidate.mkdir(parents=True, exist_ok=True)
            attempt = open(candidate / HOLD_LOCK, "a")
            try:
                fcntl.flock(attempt, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                attempt.close()
                continue
            stream, target = attempt, candidate
            break
        if stream is None:
            if not waited:
                holders = []
                for candidate in targets:
                    try:
                        holder = json.loads((candidate / HOLDER).read_text())
                    except (OSError, ValueError):
                        holder = {}
                    holder = holder if isinstance(holder, dict) else {}
                    # An older snaprun named only its per-commit tree, <commit16>.
                    held_by = str(holder.get("commit") or Path(str(holder.get("tree", "?"))).name)[:16]
                    log.write(f"waiting for a shared target: {candidate} held by a job of {held_by} "
                              f"(pid {holder.get('pid', '?')}); one job builds and runs in each at a time\n")
                    holders.append(f"{candidate.name}: {held_by} (pid {holder.get('pid', '?')})")
                log.flush()
                write_wait("a shared target", "; ".join(holders))
                waited = True
            time.sleep(poll_s)
    if waited:
        write_wait(None)
    try:
        (target / HOLDER).write_text(json.dumps(dict(commit=commit, tree=str(checkout_path(target)),
                                                     pid=os.getpid(), since=time.time())) + "\n")
    except BaseException:
        stream.close()
        raise
    return stream, target


def checkout_path(target):
    """The shared target's own source tree: <target's parent>/checkouts/<target's name>."""
    return Path(target).parent / CHECKOUTS / Path(target).name


def refresh_checkout(target, commit, source_tar):
    """Make the held `target`'s checkout (checkout_path) the source of `commit`, at the same path
    every time. A checkout already at the commit is kept; otherwise the archive is unpacked beside
    it and swapped in, and the old one deleted. Leftovers of a job killed midway (.<name>.partial,
    .<name>.trash) go first. The caller holds the target, so nothing else touches these paths.
    Returns (the checkout, a note)."""
    tree = checkout_path(target)
    home = tree.parent
    home.mkdir(parents=True, exist_ok=True)
    marker = home / f"{tree.name}.commit"
    partial, trash = home / f".{tree.name}.partial", home / f".{tree.name}.trash"
    for leftover in (partial, trash):
        shutil.rmtree(leftover, ignore_errors=True)
    try:
        at = marker.read_text().strip()
    except OSError:
        at = None
    if at == commit and tree.is_dir():
        return tree, f"checkout {tree} already at {commit[:16]}"
    started = time.monotonic()
    marker.unlink(missing_ok=True)   # from here until the new one is in place it claims no commit
    partial.mkdir()
    subprocess.run(["tar", "-x", "-f", str(source_tar), "-C", str(partial)], check=True,
                   stdin=subprocess.DEVNULL)
    if tree.exists() or tree.is_symlink():
        tree.rename(trash)
    partial.rename(tree)
    marker.write_text(commit + "\n")
    # rmtree never follows the old tree's target link (--link-target) into the shared target.
    shutil.rmtree(trash, ignore_errors=True)
    return tree, f"checkout {tree} refreshed to {commit[:16]} in {time.monotonic() - started:.1f}s"


def run_in_checkout(args, command, out, log):
    """A remote cargo-test or tree job (--target-dir): hold a shared target, refresh its checkout to
    the commit, present it, and run there to the end of the command, which inherits the hold."""
    hold, target = hold_target(Path(args.target_dir).expanduser().resolve(), args.commit, log)
    with hold:
        args.target_dir = str(target)   # the target cargo, the link and the collection below use
        tree, how = refresh_checkout(target, args.commit, args.source_tar)
        started = time.monotonic()
        kept, stamped = present_tree(target, tree)
        note = (f"{target} held; {how}; mtimes: {kept} files as last presented, {stamped} stamped now "
                f"in {time.monotonic() - started:.1f}s")
        if args.link_target:
            seeded = link_target(tree, target)
        else:
            # cargo builds in the shared target (CARGO_TARGET_DIR): the checkout keeps a plain target/
            # of its own for tests that write scratch under it.
            (tree / "target").mkdir(exist_ok=True)
            seeded = f"no seed: cargo builds in {target}"
        seeded += f"; shared target {note}"
        log.write(f"snapshot {tree} at {args.commit}; {seeded}\n")
        log.flush()
        return build_and_collect(args, command, tree, out, seeded, hold)


def delete_tree_target(path):
    """Remove a target this process just created: a subvolume by `btrfs subvolume delete` when
    allowed, else rm."""
    if is_subvolume(path) and subvolume_rm_allowed(path):
        if subprocess.run(["btrfs", "subvolume", "delete", str(path)], capture_output=True,
                          stdin=subprocess.DEVNULL).returncode == 0:
            return
    shutil.rmtree(path, ignore_errors=True)


# ------------------------------------------------------------------ build slots
# A fixed pool of persistent worktrees, <slots>/0 .. <slots>/<count-1>, each with its own target/
# (a btrfs subvolume, seeded once when the slot is made and never deleted in normal operation).
# Making and deleting a tree per commit kept /build's drive in garbage collection (2026-10-22).
#
#   <slots>/pool.lock   held exclusively for milliseconds while a job picks its slot (lease_slot)
#                       and while a fresh lease turns shared; nothing slow runs under it
#   <slots>/<k>.lock    the lease: shared while jobs use the slot at its commit (several jobs at
#                       one commit share a slot, as they shared one tree before), exclusive while
#                       a job resets or seeds it, and exclusive (non-blocking) while the nightly
#                       sweep prunes stale units in its target (scripts/host/sweep-build-cache.sh)
#   <slots>/<k>.json    {"sha", "ready", "used"}: the commit the slot is (being) reset to, whether
#                       that reset finished, and when the slot was last leased (epoch seconds)
#
# Freshness: a reset is `git update-index --refresh`, `git checkout --detach --force SHA` (git
# rewrites only the paths that differ, stamping them now) and `git clean -ffdx -e /target`. Every artifact in the slot's
# target was built before the reset, so every source file whose content differs from what an
# artifact was built from is newer than it, and cargo rebuilds exactly those crates. The one
# exception is the seed, whose artifacts come from another tree: align_mtimes runs once, right
# after it, and never again (re-aligning later would hand a slot's own newer artifacts older
# mtimes from the seed's tree and serve stale rlibs).

LEASE_BUSY_RC = 75   # EX_TEMPFAIL: every slot stayed busy for the whole --slot-wait-s


class SlotsBusy(Exception):
    pass


def slot_state(slots, k):
    try:
        return json.loads((Path(slots) / f"{k}.json").read_text())
    except (OSError, ValueError):
        return {}


def write_slot_state(slots, k, **state):
    path = Path(slots) / f"{k}.json"
    temporary = path.with_name(f".{k}.json.{os.getpid()}")
    temporary.write_text(json.dumps(state) + "\n")
    os.replace(temporary, path)


def changed_files(repo, a, b):
    """How many paths differ between commits a and b (the rebuild a reset from a to b causes), or
    None when git cannot compare them (an unknown or garbage-collected commit)."""
    if not repo or not a or not b:
        return None
    try:
        done = subprocess.run(["git", "-C", str(repo), "diff", "--name-only", "--no-renames", "-z", a, b],
                              capture_output=True, stdin=subprocess.DEVNULL, timeout=60)
    except (OSError, subprocess.SubprocessError):
        return None
    if done.returncode:
        return None
    return len([n for n in done.stdout.split(b"\0") if n])


def rank_slots(repo, commit, states, count):
    """Slots to reset for `commit`, best first (the slot already at `commit` is lease_slot's own
    first choice). Made slots whose commit git can compare come first, fewest changed files first:
    the closest commit, which is usually the same branch or the most recent build; ties go to the
    most recently used. Then made slots git cannot compare, least recently used first. Slots never
    made come last, lowest number first, so the pool grows only as far as concurrency needs."""
    close, unknown, unmade = [], [], []
    for k in range(count):
        state = states.get(k) or {}
        if state.get("sha") == commit:
            continue
        used = float(state.get("used") or 0)
        if not state:
            unmade.append(k)
            continue
        distance = changed_files(repo, state.get("sha"), commit) if state.get("ready") else None
        if distance is None:
            unknown.append((used, k))
        else:
            close.append((distance, -used, k))
    return [k for *_, k in sorted(close)] + [k for _, k in sorted(unknown)] + unmade


def _try_lock(slots, k, mode):
    stream = open(Path(slots) / f"{k}.lock", "a")
    try:
        fcntl.flock(stream, mode | fcntl.LOCK_NB)
    except BlockingIOError:
        stream.close()
        return None
    return stream


class Lease:
    """One job's hold on a slot. `reset` says the job holds it exclusively and must prepare it
    (prepare_slot), then call share(); release() (or closing every inherited copy of the file
    descriptor) ends the lease."""

    def __init__(self, slots, k, stream, reset):
        self.slots, self.k, self.stream, self.reset = Path(slots), k, stream, reset
        self.path = self.slots / str(k)

    def fileno(self):
        return self.stream.fileno()

    def share(self):
        """Turn the exclusive lease shared, so other jobs at this commit may join. flock's
        conversion is not atomic, so it happens under the pool lock: no chooser can pass the
        slot over or take it in between (they all lock non-blocking under that lock)."""
        with pool_lock(self.slots):
            fcntl.flock(self.stream, fcntl.LOCK_SH)
        self.reset = False

    def release(self):
        if self.stream:
            self.stream.close()
            self.stream = None


def pool_lock(slots):
    """The pool's chooser lock, as a context manager (the open file; closing it unlocks)."""
    stream = open(Path(slots) / "pool.lock", "a")
    fcntl.flock(stream, fcntl.LOCK_EX)
    return stream


def lease_slot(repo, slots, count, commit, wait_s, log=None, poll_s=2.0, clock=time.monotonic):
    """Lease a slot for `commit`: the slot already at it (shared with any job there), else the best
    free slot by rank_slots (exclusive, to be reset). A slot at `commit` that is held exclusively
    (being reset to it, or swept) is waited for rather than reset elsewhere. When no slot frees
    within wait_s seconds, raises SlotsBusy; no tree is ever made beyond the pool."""
    slots = Path(slots)
    slots.mkdir(parents=True, exist_ok=True)
    deadline = clock() + wait_s
    said = False
    while True:
        with pool_lock(slots):
            states = {k: slot_state(slots, k) for k in range(count)}
            mine = [k for k in range(count) if states[k].get("sha") == commit]
            for k in mine:
                stream = _try_lock(slots, k, fcntl.LOCK_SH)
                if stream is None:
                    continue
                if states[k].get("ready") and (slots / str(k) / ".git").exists():
                    write_slot_state(slots, k, **(states[k] | dict(used=time.time())))
                    return Lease(slots, k, stream, reset=False)
                # A reset to this commit died half way (its exclusive lock went with it), or the
                # slot's checkout is gone: redo it.
                try:
                    fcntl.flock(stream, fcntl.LOCK_EX | fcntl.LOCK_NB)
                except BlockingIOError:
                    stream.close()
                    continue
                write_slot_state(slots, k, sha=commit, ready=False, used=time.time())
                return Lease(slots, k, stream, reset=True)
            if not mine:
                for k in rank_slots(repo, commit, states, count):
                    stream = _try_lock(slots, k, fcntl.LOCK_EX)
                    if stream is None:
                        continue
                    write_slot_state(slots, k, sha=commit, ready=False, used=time.time())
                    return Lease(slots, k, stream, reset=True)
        left = deadline - clock()
        if left <= 0:
            held = ", ".join(f"{k}@{(states[k].get('sha') or '?')[:12]}" for k in range(count))
            raise SlotsBusy(f"all {count} build slot(s) under {slots} stayed busy for {wait_s:g}s ({held})")
        if log and not said:
            log.write(f"waiting up to {wait_s:g}s for a build slot under {slots}\n")
            log.flush()
            said = True
        time.sleep(min(poll_s, left))


def ensure_worktree(repo, slot, commit, log):
    """Make the slot's worktree at `commit` when it has none. Returns True when it was made. A slot
    whose checkout is broken (a crash while it was made) is remade around its target, which is
    moved aside and back: a target is never deleted or reseeded here."""
    if (slot / ".git").exists():
        done = subprocess.run(["git", "-C", str(slot), "rev-parse", "--verify", "HEAD"], capture_output=True,
                              stdin=subprocess.DEVNULL)
        if done.returncode == 0:
            return False
        log.write(f"slot {slot} has a broken checkout; remaking it (its target is kept)\n")
    kept = None
    if slot.exists():
        if (slot / "target").exists():
            kept = slot.with_name(f".{slot.name}.target")
            os.rename(slot / "target", kept)
        subprocess.run(["ionice", "-c", "2", "-n", "7", "nice", "-n", "19", "rm", "-rf", "--", str(slot)],
                       stdin=subprocess.DEVNULL, check=True)
    elif slot.with_name(f".{slot.name}.target").exists():
        kept = slot.with_name(f".{slot.name}.target")   # a remake that died after moving it aside
    subprocess.run(["git", "-C", str(repo), "worktree", "prune"], capture_output=True, stdin=subprocess.DEVNULL)
    git(repo, "worktree", "add", "--detach", "--force", "--quiet", str(slot), commit)
    if kept:
        os.rename(kept, slot / "target")
    return True


def prepare_slot(args, lease, log):
    """Bring a leased slot (held exclusively) to args.commit: make it if new, else reset it in
    place; seed its target once, when it has none. Returns a note for the log and meta.json."""
    slot, commit = lease.path, args.commit
    made = ensure_worktree(args.repo, slot, commit, log)
    if not made:
        # Re-stat the index first: align_mtimes (after the seed) or a test touching a file leaves
        # entries stat-dirty, and `checkout --force` rewrites every stat-dirty file, stamping it now
        # (after the seed, the whole tree: a full rebuild). Refreshed, git rewrites only the paths
        # whose content differs. Exit 1 just means some file really is modified; checkout fixes it.
        subprocess.run(["git", "-C", str(slot), "update-index", "-q", "--refresh"], capture_output=True,
                       stdin=subprocess.DEVNULL)
        git(slot, "checkout", "--detach", "--force", "--quiet", commit)
        # -x drops ignored build products and test output too; -e /target keeps the target.
        git(slot, "clean", "-ffdxq", "-e", "/target")
    if git(slot, "rev-parse", "HEAD") != commit:
        raise SystemExit(f"slot {slot} is not at {commit}")
    note = f"{'made' if made else 'reset'} slot {slot}"
    if not (slot / "target").exists():
        # The slot's one seed: a snapshot of the newest --seed target when that is a subvolume
        # (all of its profiles), else a reflink copy of its profile, else cold. Never again.
        note += "; " + seed(args, slot, log)
        (slot / "target" / ".wrysk-tree").write_text(f"{slot}\n")
    # Still exclusive here: run_in_slot only shares the lease after prepare_slot returns.
    # Pruning is housekeeping: a tree cargo can't describe still builds (or fails) on its own.
    try:
        result = build_cache.prune(slot / "target", build_cache.workspace_names(slot))
        log.write(build_cache.summary(result) + f" in {slot / 'target'}\n")
    except (OSError, ValueError, subprocess.SubprocessError) as e:
        log.write(f"build cache prune skipped in {slot / 'target'}: {e}\n")
    log.flush()
    previous = slot_state(lease.slots, lease.k)
    write_slot_state(lease.slots, lease.k, sha=commit, ready=True, used=previous.get("used", time.time()))
    return note


def run_in_slot(args, command, out, log):
    """Lease, prepare, build, copy artifacts, release. Returns the exit status."""
    try:
        lease = lease_slot(args.repo, args.slots, args.slot_count, args.commit, args.slot_wait_s, log)
    except SlotsBusy as error:
        log.write(f"{error}; no tree was made. Raise [build] slots or slot_wait_s, or find the holder "
                  f"(fuser {Path(args.slots)}/*.lock)\n")
        return LEASE_BUSY_RC
    try:
        if lease.reset:
            try:
                note = prepare_slot(args, lease, log)
            except BaseException:
                write_slot_state(lease.slots, lease.k, sha=None, ready=False, used=time.time())
                raise
            lease.share()
        else:
            note = f"joined slot {lease.path} at its commit"
        log.write(f"slot {lease.path} at {args.commit}; {note}\n")
        log.flush()
        return build_and_collect(args, command, lease.path, out, note, lease)
    finally:
        lease.release()


def build_and_collect(args, command, tree, out, seeded, lease=None):
    target = Path(args.target_dir or tree / "target").expanduser().resolve()
    if on_tmpfs(target):
        raise SystemExit(f"refusing tmpfs target {target}")
    env = os.environ | {"CARGO_TARGET_DIR": str(target)}
    # The command inherits the lease: a build or test process that outlives snaprun keeps its slot
    # from being reset under it.
    pass_fds = ()
    if lease is not None:
        os.set_inheritable(lease.fileno(), True)
        pass_fds = (lease.fileno(),)
    rc = subprocess.run(command, cwd=tree, env=env, stdin=subprocess.DEVNULL, pass_fds=pass_fds).returncode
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


# ----------------------------------------------------------------------------- resuming a nextest run
# LAB-UNBLOCK (2026-12-06): the hour-long render suite was cut off twice in a day by the 5090's VRAM
# watchdog. `lab revive` of such a cargo-test job (labkit/daemon.py, labkit/kinds/cargo_test.py) runs
# only the tests that had not passed: it reads the PASS lines of the stopped run's log and hands them
# here, compressed, as --resume-skip. nextest ignores libtest's `-- --skip` once `-E` is given, and a
# filterset of ~1,200 exact names is over Linux's 128 KiB limit for one argument, so the names go into
# a nextest tool config written beside the outputs: a profile whose default-filter leaves them out,
# inheriting the run's own profile (and so the repository's test groups).
RESUME_PROFILE = "labd-resume"
PASS_LINE = re.compile(r"^\s+PASS \[[^\]]*\]\s+(?:\(\s*\d+/\d+\)\s+)?(\S+)\s+(\S+)\s*$")


def passed_tests(text):
    """{binary id: [test names]} of the PASS lines of nextest's output (every attempt in the log)."""
    passed = {}
    for line in text.splitlines():
        hit = PASS_LINE.match(line)
        if hit and hit.group(2) not in passed.setdefault(hit.group(1), []):
            passed[hit.group(1)].append(hit.group(2))
    return {binary: names for binary, names in passed.items() if names}


def encode_skip(passed):
    return base64.b64encode(zlib.compress(json.dumps(passed, sort_keys=True).encode(), 9)).decode()


def decode_skip(text):
    return json.loads(zlib.decompress(base64.b64decode(text)).decode())


def resume_command(command, passed, config_path):
    """`command` (a `cargo nextest run ...`) with a nextest profile that leaves out the `passed`
    tests ({binary id: [names]}), written to `config_path`. Any other command is returned unchanged."""
    if not passed or command[:3] != ["cargo", "nextest", "run"]:
        return command
    rest, inherits, index = [], "default", 3
    while index < len(command):
        arg = command[index]
        if arg == "--":
            rest += command[index:]
            break
        if arg in ("--profile", "-P") and index + 1 < len(command):
            inherits, index = command[index + 1], index + 2
            continue
        if arg.startswith("--profile="):
            inherits, index = arg.split("=", 1)[1], index + 1
            continue
        rest.append(arg)
        index += 1
    groups = " | ".join(f"(binary_id(={binary}) & ({' | '.join(f'test(={name})' for name in names)}))"
                        for binary, names in sorted(passed.items()))
    profile = f"[profile.{RESUME_PROFILE}]\n" + (f'inherits = "{inherits}"\n' if inherits != "default" else "") \
        + f"default-filter = {json.dumps(f'not ({groups})')}\n"
    Path(config_path).write_text(profile)
    return ["cargo", "nextest", "run", "--tool-config-file", f"labd-resume:{Path(config_path).resolve()}",
            "--profile", RESUME_PROFILE, *rest]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--repo")
    parser.add_argument("--commit")
    parser.add_argument("--lease-tree", action="append", default=[])
    parser.add_argument("--trees")
    parser.add_argument("--slots")
    parser.add_argument("--slot-count", type=int, default=4)
    parser.add_argument("--slot-wait-s", type=float, default=900)
    parser.add_argument("--seed", action="append", default=[])
    parser.add_argument("--profile", default="release")
    parser.add_argument("--source-tar")
    parser.add_argument("--target-dir")
    parser.add_argument("--link-target", action="store_true",
                        help="with --target-dir: make the tree's target/ a link to it (a tree job's scripts "
                             "name target/release/...; labkit/portrun.py); no seeding")
    parser.add_argument("--artifact", action="append", default=[])
    parser.add_argument("--out")
    parser.add_argument("--resume-skip", help="tests that passed in an earlier run (labd's revive): left out")
    parser.add_argument("command", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    command = args.command[1:] if args.command[:1] == ["--"] else args.command
    if args.resume_skip and args.out:
        Path(args.out).mkdir(parents=True, exist_ok=True)
        passed = decode_skip(args.resume_skip)
        command = resume_command(command, passed, Path(args.out) / "labd-resume-nextest.toml")
        sys.stderr.write(f"snaprun: resuming: {sum(map(len, passed.values()))} tests that passed before are "
                         f"left out ({Path(args.out) / 'labd-resume-nextest.toml'})\n")
    if args.lease_tree:
        if not args.trees or args.slots or not command:
            parser.error("--lease-tree requires --trees and a command, without --slots")
        trees = Path(args.trees).expanduser()
        if on_tmpfs(trees):
            parser.error(f"refusing tmpfs path {trees}")
        trees.mkdir(parents=True, exist_ok=True)
        return run_with_tree_leases(trees, args.lease_tree, command)
    if not args.commit or not args.out:
        parser.error("building requires --commit and --out")
    if args.repo:
        args.commit = full_commit(args.repo, args.commit)
    use_slots = bool(args.slots and args.repo and not args.source_tar)
    if not use_slots and not args.trees:
        parser.error("give --slots with --repo, or --trees")
    if args.target_dir and not args.source_tar:
        parser.error("--target-dir requires --source-tar (the shared target's checkout is unpacked from it)")
    if args.link_target and not args.target_dir:
        parser.error("--link-target requires --target-dir")
    out = Path(args.out)
    pool = Path(args.slots if use_slots else args.trees).expanduser()
    for path in (pool, out):
        if on_tmpfs(path):
            raise SystemExit(f"refusing tmpfs path {path}")
    pool.mkdir(parents=True, exist_ok=True)
    out.mkdir(parents=True, exist_ok=True)
    log = sys.stderr
    if use_slots:
        args.slots, args.trees = str(pool), None
        return run_in_slot(args, command, out, log)
    if args.target_dir:
        return run_in_checkout(args, command, out, log)
    trees = pool
    tree, lock = pick_tree(trees, args.commit, log)
    with lock:
        snapshot(args, tree)
        seeded = seed(args, tree, log)
        log.write(f"snapshot {tree} at {args.commit}; {seeded}\n")
        log.flush()
        os.utime(tree)
        return build_and_collect(args, command, tree, out, seeded)


if __name__ == "__main__":
    sys.exit(main())

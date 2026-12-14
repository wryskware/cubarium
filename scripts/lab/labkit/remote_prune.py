#!/usr/bin/env python3
"""Disk pruning under a remote host's labd root (standalone, stdlib only: labd sends this file's
source over ssh and runs it with the host's python, so a host needs no bootstrap for it).

    python3 - '<json request>' < remote_prune.py

labd's janitor (daemon.py prune_remotes) runs it on each remote host at most once a tick and
reads one JSON report line back. Before 2026-12-07 nothing pruned a remote root: vesper's
~/cubarium-train/lab/trees held 68 per-commit trees, 214 GB apparent (each cargo-test tree carried a
dead reflink seed of an older tree's target/debug; snaprun no longer seeds a tree whose build
goes to the shared --target-dir), eidolon's 260 trees, a 251 GB target and 65 GB of artifacts.

Request fields:
  root             labd's root on the host (absolute)
  keep             per-commit trees kept, newest (mtime) first; snaprun touches a tree on every use.
                   A shared target's checkout (<root>/checkouts/, snaprun LABD-CHECKOUT) is never
                   pruned: the job holding the target refreshes it in place
  protect          tree names (commit[:16]) a running or pending task names: never deleted
  protect_art      artifact dir names (daemon.safe_key) a running or pending task stages: never deleted
  budget_gb        labd's whole footprint under root (apparent bytes, so reflinked data counts in
                   full: on the safe side); null = no budget pruning
  allow_target     the shared <root>/target may lose units (labd sets it only when nothing of its
                   own runs on the host: a cargo build writes there)
  max_gb           most bytes budget pruning removes in one call (pacing)
  art_min_age_s    an artifact newer than this is kept (an upload may still be landing)
  trash_busy_s     a .trash-* dir younger than this counts as its rm still running

One call deletes at most one tree: a leftover .trash-* older than trash_busy_s first (its rm
died), else the oldest tree beyond `keep` that nothing protects. No tree goes while a younger
.trash-* exists. A tree is renamed aside under its snaprun locks (<name>.lock and
<name>.lease.lock, exclusive, non-blocking: a held tree is skipped) and removed by a detached rm at
the lowest priority. Over budget, artifacts go oldest first, then (allow_target only) whole cargo
units of the shared target, oldest first: every deps/, build/, .fingerprint/ and examples/ entry
of one <name>-<hash16> together, and incremental/<name>-<hash> dirs; cargo rebuilds a missing unit.
Report: trees left, the tree deleted, artifacts and target units deleted, bytes, free bytes.
"""

import fcntl
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time

UNIT = re.compile(r"^(.+)-([0-9a-f]{16})(?:\..*)?$")
UNIT_DIRS = ("deps", "build", ".fingerprint", "examples")


def size_of(path):
    """Apparent bytes under path, never following links (a tree's target link counts as a link)."""
    try:
        info = os.lstat(path)
    except OSError:
        return 0
    if os.path.islink(path) or not os.path.isdir(path):
        return info.st_size
    total = 0
    for top, _dirs, files in os.walk(path):
        for name in files:
            try:
                total += os.lstat(os.path.join(top, name)).st_size
            except OSError:
                pass
    return total


def newest_mtime(path):
    try:
        newest = os.lstat(path).st_mtime
    except OSError:
        return 0.0
    if os.path.isdir(path) and not os.path.islink(path):
        for top, dirs, files in os.walk(path):
            for name in files + dirs:
                try:
                    newest = max(newest, os.lstat(os.path.join(top, name)).st_mtime)
                except OSError:
                    pass
    return newest


def remove(path):
    if os.path.isdir(path) and not os.path.islink(path):
        shutil.rmtree(path, ignore_errors=True)
    else:
        try:
            os.unlink(path)
        except OSError:
            pass


def detached_rm(path):
    """Delete a renamed-aside tree in the background at the lowest priority: its target may be a
    btrfs subvolume (snaprun make_target), deleted as one when the mount allows it."""
    q = "'" + str(path).replace("'", "'\\''") + "'"
    low = "ionice -c3 nice -n 19" if sys.platform.startswith("linux") and shutil.which("ionice") else "nice -n 19"
    # Never through a link: a command task's tree/target links to the shared target (--link-target).
    script = (f"[ -L {q}/target ] || btrfs subvolume delete {q}/target >/dev/null 2>&1; {low} rm -rf {q}")
    subprocess.Popen(["sh", "-c", script], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                     stderr=subprocess.DEVNULL, start_new_session=True)


def try_lock(path):
    stream = open(path, "a")
    try:
        fcntl.flock(stream, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        stream.close()
        return None
    return stream


def list_trees(trees):
    """(name, mtime) of live trees, newest first; leftover .trash-* dirs with their mtimes."""
    live, trash = [], []
    if not trees.is_dir():
        return live, trash
    for entry in trees.iterdir():
        if not entry.is_dir() or entry.is_symlink():
            continue
        try:
            mtime = entry.stat().st_mtime
        except OSError:
            continue
        if entry.name.startswith(".trash-"):
            trash.append((entry, mtime))
        elif not entry.name.startswith(".") and not entry.name.endswith(".partial"):
            live.append((entry.name, mtime))
    live.sort(key=lambda item: item[1], reverse=True)
    return live, trash


def prune_tree(trees, live, trash, keep, protect, now, trash_busy_s):
    """At most one delete. Returns (deleted name or None, why)."""
    stale = [t for t, mtime in trash if now - mtime >= trash_busy_s]
    if any(now - mtime < trash_busy_s for _, mtime in trash):
        return None, "a tree rm is still running"
    if stale:
        detached_rm(stale[0])
        return stale[0].name, "leftover trash"
    for name, _ in reversed(live[keep:]):   # oldest first
        if name in protect:
            continue
        locks = []
        try:
            for lock_name in (name + ".lease.lock", name + ".lock"):
                stream = try_lock(trees / lock_name)
                if stream is None:
                    break
                locks.append(stream)
            else:
                aside = trees / f".trash-{name}-{int(now)}"
                os.rename(trees / name, aside)
                os.utime(aside, (now, now))   # its age now says how long its rm has run
                detached_rm(aside)
                return name, "beyond keep"
        finally:
            for stream in locks:
                stream.close()
    return None, "nothing to prune"


def artifact_units(artifacts, protect, now, min_age_s):
    """(mtime, bytes, path, name) of deletable artifact dirs, oldest first."""
    units = []
    if not artifacts.is_dir():
        return units
    for entry in artifacts.iterdir():
        if entry.name in protect or entry.is_symlink():
            continue
        mtime = newest_mtime(entry)
        if now - mtime < min_age_s:
            continue
        units.append((mtime, size_of(entry), entry, entry.name))
    units.sort(key=lambda u: u[0])
    return units


def target_units(target):
    """(mtime, bytes, [paths], label) of the shared target's cargo units, oldest first."""
    groups = {}
    if not target.is_dir():
        return []
    for profile in target.iterdir():
        if not profile.is_dir() or profile.is_symlink():
            continue
        for sub in UNIT_DIRS:
            folder = profile / sub
            if not folder.is_dir():
                continue
            for entry in folder.iterdir():
                match = UNIT.match(entry.name)
                if match:   # one unit = one hash: deps/libfoo-H.rlib, deps/foo-H.d, .fingerprint/foo-H, build/foo-H
                    groups.setdefault((profile.name, "unit", match[2]), []).append(entry)
        incremental = profile / "incremental"
        if incremental.is_dir():
            for entry in incremental.iterdir():
                groups.setdefault((profile.name, "incremental", entry.name), []).append(entry)
    units = []
    for (profile, name, tag), paths in groups.items():
        mtime = max(newest_mtime(p) for p in paths)
        units.append((mtime, sum(size_of(p) for p in paths), paths, f"{profile}/{name}-{tag}"))
    units.sort(key=lambda u: u[0])
    return units


def prune(request, now=None):
    now = time.time() if now is None else now
    root = Path(request["root"])
    trees = root / "trees"
    report = dict(root=str(root), deleted_tree=None, deleted_artifacts=[], target_units=0, freed=0)
    live, trash = list_trees(trees)
    deleted, why = prune_tree(trees, live, trash, int(request.get("keep", 2)), set(request.get("protect", [])),
                              now, float(request.get("trash_busy_s", 3600)))
    report["deleted_tree"], report["tree_note"] = deleted, why
    kept = [name for name, _ in live if name != deleted]
    report["trees_left"] = len(kept)
    budget = request.get("budget_gb")
    if budget is not None and root.is_dir():
        # Trash on its way out is not counted: its rm is already running.
        used = sum(size_of(entry) for entry in root.iterdir() if entry.name != "trees")
        used += sum(size_of(trees / name) for name in kept)
        report["used"] = used
        excess = used - float(budget) * 1e9
        room = float(request.get("max_gb", 50)) * 1e9
        if excess > 0:
            for _, size, path, name in artifact_units(root / "artifacts", set(request.get("protect_art", [])), now,
                                                      float(request.get("art_min_age_s", 6 * 3600))):
                if excess <= 0 or room <= 0:
                    break
                remove(path)
                report["deleted_artifacts"].append(name)
                excess, room, report["freed"] = excess - size, room - size, report["freed"] + size
        if excess > 0 and request.get("allow_target"):
            # Every shared target the host has (snaprun.shared_targets: target, target-2, ...), oldest
            # units first across them all.
            shared = [root / "target"] + sorted(p for p in root.glob("target-*") if p.name[7:].isdigit())
            for _, size, paths, _label in sorted((u for t in shared for u in target_units(t)),
                                                 key=lambda unit: unit[0]):
                if excess <= 0 or room <= 0:
                    break
                for path in paths:
                    remove(path)
                report["target_units"] += 1
                excess, room, report["freed"] = excess - size, room - size, report["freed"] + size
        report["over"] = max(0.0, excess)
    probe = root
    while not probe.exists() and probe != probe.parent:
        probe = probe.parent
    stat = os.statvfs(probe)
    report["free"] = stat.f_bavail * stat.f_frsize
    return report


def main():
    request = json.loads(sys.argv[1])
    print("LABPRUNE " + json.dumps(prune(request)))
    return 0


if __name__ == "__main__":
    sys.exit(main())

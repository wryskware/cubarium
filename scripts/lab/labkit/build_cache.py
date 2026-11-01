#!/usr/bin/env python3
"""Prune only workspace-owned Cargo units. Callers must exclude running builds.

WRYSK_BUILD_KEEP (default 2) retains the newest K hashes per profile and target
name, and independently per incremental name. Optional age cutoffs apply only
to our units too. Sizes are apparent bytes, including reflink-shared data.

Orphans go whatever their age or rank: a unit named for no target the workspace
has now (a test renamed or merged into tests/it/ leaves its old binaries behind:
2026-10-31, about 150 GB across labd's four slots). Only two kinds can be told
from an external crate's units: a hash whose deps/ or examples/ entries include an
executable (cargo builds tests, bins and examples for workspace members only) and
an incremental dir (cargo builds incrementally for local packages only).
"""

import argparse
from collections import defaultdict
from dataclasses import dataclass
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import sys


ARTIFACT = re.compile(r"^(.+)-([0-9a-f]{16})(?:\..*)?$")
INCREMENTAL = re.compile(r"^(.+)-([a-zA-Z0-9]+)$")
SUBDIRS = ("deps", "examples", "build", ".fingerprint")


def workspace_names(repo):
    """Metadata has only workspace packages with --no-deps; include every target kind."""
    done = subprocess.run(
        ["cargo", "metadata", "--no-deps", "--format-version", "1"], cwd=repo,
        capture_output=True, text=True, check=True, timeout=120,
        stdin=subprocess.DEVNULL,
    )
    metadata = json.loads(done.stdout)
    members = set(metadata["workspace_members"])
    return {name.replace("-", "_")
            for package in metadata["packages"] if package["id"] in members
            for name in [package["name"], *(target["name"] for target in package["targets"])]}


def keep_count():
    keep = int(os.environ.get("WRYSK_BUILD_KEEP", "2"))
    if keep < 1:
        raise ValueError("WRYSK_BUILD_KEEP must be at least 1")
    return keep


def file_stats(path):
    """Max file mtime and bytes without following symlinks out of the target."""
    info = path.lstat()
    if not stat.S_ISDIR(info.st_mode):
        return info.st_mtime_ns, info.st_size
    newest, size = 0, 0
    for root, dirs, files in os.walk(path, followlinks=False):
        for name in files + [d for d in dirs if (Path(root) / d).is_symlink()]:
            info = (Path(root) / name).lstat()
            newest = max(newest, info.st_mtime_ns)
            size += info.st_size
    # Empty units use directory mtime; populated units use their files only.
    return newest or info.st_mtime_ns, size


@dataclass
class Unit:
    profile: Path
    name: str
    key: str
    paths: list
    newest: int
    size: int
    incremental: bool = False
    orphan: bool = False


def executable(sub, path):
    """A test, bin or example program: no lib prefix, no extension, a file."""
    return (sub in ("deps", "examples") and not path.name.startswith("lib")
            and "." not in path.name and path.is_file() and not path.is_symlink())


def profile_dirs(target):
    # Native profiles and target-triple profiles (including custom profile names).
    for root, dirs, _ in os.walk(target, followlinks=False):
        depth = len(Path(root).relative_to(target).parts)
        if depth and any(name in dirs for name in (*SUBDIRS, "incremental")):
            yield Path(root)
            dirs[:] = []
        elif depth >= 2:
            dirs[:] = []


def units(target, ours):
    ours = {name.replace("-", "_") for name in ours}
    for profile in profile_dirs(Path(target)):
        hashes = defaultdict(list)
        for sub in SUBDIRS:
            folder = profile / sub
            if not folder.is_dir() or folder.is_symlink():
                continue
            for path in folder.iterdir():
                match = ARTIFACT.fullmatch(path.name)
                if match:
                    name, key = match.groups()
                    name = name.replace("-", "_")
                    # Rust libraries have a lib prefix; executables and package dirs do not.
                    if sub in ("deps", "examples") and name not in ours and name.startswith("lib"):
                        name = name[3:]
                    hashes[key].append((sub, name, path))
        for key, entries in hashes.items():
            programs = [name for sub, name, path in entries if executable(sub, path)]
            # Protect even a hash collision with an external unit. Fingerprints/build dirs
            # use the package name, which can differ from the lib/test/example target name.
            if any(name not in ours for _, name, _ in entries) and not programs:
                continue
            if programs:
                # A hash shared with another crate's library (a collision): only the programs and
                # their .d go. The fingerprint/build dirs could be either's, so they stay then.
                shared = any(sub in ("deps", "examples") and path.name.startswith("lib")
                             for sub, _, path in entries)
                entries = [(sub, name, path) for sub, name, path in entries
                           if (name in programs if sub in ("deps", "examples") else not shared)]
            name = programs[0] if programs else \
                next((name for sub, name, _ in entries if sub in ("deps", "examples")), entries[0][1])
            paths = [path for _, _, path in entries]
            stats = [file_stats(path) for path in paths]
            yield Unit(profile, name, key, paths, max(t for t, _ in stats), sum(s for _, s in stats),
                       orphan=name not in ours)
        incremental = profile / "incremental"
        if incremental.is_dir() and not incremental.is_symlink():
            for path in incremental.iterdir():
                match = INCREMENTAL.fullmatch(path.name)
                if not match or not path.is_dir() or path.is_symlink():
                    continue
                name, key = match.groups()
                name = name.replace("-", "_")
                newest, size = file_stats(path)
                yield Unit(profile, name, key, [path], newest, size, True, orphan=name not in ours)


def prune(target, ours, keep=None, *, dry_run=False, artifact_cutoff=None, incremental_cutoff=None):
    """Delete whole owned hashes, ranked by max file mtime in each profile/name group."""
    keep = keep_count() if keep is None else keep
    if keep < 1:
        raise ValueError("keep must be at least 1")
    groups = defaultdict(list)
    for unit in units(target, ours):
        groups[unit.profile, unit.name, unit.incremental].append(unit)
    doomed = []
    for group in groups.values():
        group.sort(key=lambda unit: (unit.newest, unit.key), reverse=True)
        for rank, unit in enumerate(group):
            cutoff = incremental_cutoff if unit.incremental else artifact_cutoff
            if unit.orphan or rank >= keep or (cutoff is not None and unit.newest < cutoff * 10**9):
                doomed.append(unit)
    if not dry_run:
        for unit in doomed:
            for path in unit.paths:
                if path.is_dir() and not path.is_symlink():
                    shutil.rmtree(path)
                else:
                    path.unlink()
    return {"units": len(doomed), "bytes": sum(unit.size for unit in doomed),
            "paths": [str(path) for unit in doomed for path in unit.paths]}


def summary(result, dry_run=False):
    return (f"latest/age owned units: {'would delete' if dry_run else 'deleted'} "
            f"{result['units']} units, {result['bytes']} bytes")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("target", type=Path)
    parser.add_argument("--repo", required=True, type=Path)
    parser.add_argument("--keep", type=int)
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument("--artifact-cutoff", type=int)
    parser.add_argument("--incremental-cutoff", type=int)
    args = parser.parse_args()
    try:
        result = prune(args.target, workspace_names(args.repo), args.keep, dry_run=args.dry_run,
                       artifact_cutoff=args.artifact_cutoff, incremental_cutoff=args.incremental_cutoff)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"build-cache: {error}", file=sys.stderr)
        return 1
    print(json.dumps(result))
    return 0


if __name__ == "__main__":
    sys.exit(main())

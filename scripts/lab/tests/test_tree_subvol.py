"""labd snapshot trees as btrfs subvolumes: snaprun's seed snapshots a subvolume target, and the
daemon's tree pruning deletes target subvolumes (immediate at job end, paced in the janitor).

Fixtures live under /build/scratch-dyntest/build-subvol (btrfs; never /tmp, RAM tmpfs). The
tests skip when that directory is not on btrfs.
"""

import argparse
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import types

import pytest

from labkit import snaprun
from labkit.daemon import Daemon

SCRATCH = Path(os.environ.get("BUILD_SUBVOL_SCRATCH", "/build/scratch-dyntest/build-subvol"))


def btrfs(*args):
    subprocess.run(["btrfs", *map(str, args)], check=True, capture_output=True, timeout=120)


def destroy(path):
    path = Path(path)
    subvols = [Path(r) for r, _, _ in os.walk(path) if Path(r) != path and snaprun.is_subvolume(r)]
    for sub in sorted(subvols, key=lambda p: len(p.parts), reverse=True):
        subprocess.run(["btrfs", "subvolume", "delete", str(sub)], capture_output=True)
    shutil.rmtree(path, ignore_errors=True)


@pytest.fixture
def base():
    SCRATCH.mkdir(parents=True, exist_ok=True)
    if snaprun.fs_type(SCRATCH)[0] != "btrfs":
        pytest.skip(f"{SCRATCH} is not on btrfs")
    path = Path(tempfile.mkdtemp(dir=SCRATCH, prefix="lab-"))
    try:
        yield path
    finally:
        destroy(path)


def source_tree(base, subvol):
    """A tiny source tree with a release profile in target/ (a subvolume or a plain directory)."""
    src = base / "src"
    src.mkdir()
    (src / "Cargo.toml").write_text("[workspace]\n")
    if subvol:
        btrfs("subvolume", "create", src / "target")
    (src / "target" / "release" / "deps").mkdir(parents=True)
    (src / "target" / "release" / "deps" / "liba.rlib").write_bytes(b"a" * 100)
    (src / "target" / "debug").mkdir()
    (src / "target" / ".wrysk-tree").write_text(f"{src}\n")
    return src


def new_tree(base):
    tree = base / "trees" / "0123456789abcdef"
    tree.mkdir(parents=True)
    (tree / "Cargo.toml").write_text("[workspace]\n")
    return tree


def seed_args(src, base):
    return argparse.Namespace(seed=[str(src / "target")], trees=str(base / "trees"), profile="release")


def test_seed_snapshots_a_subvolume_target_and_claims_its_marker(base):
    src = source_tree(base, subvol=True)
    tree = new_tree(base)
    note = snaprun.seed(seed_args(src, base), tree, open(os.devnull, "w"))
    assert note.startswith("seeded: snapshot of"), note
    assert snaprun.is_subvolume(tree / "target")
    assert (tree / "target" / "release" / "deps" / "liba.rlib").read_bytes() == b"a" * 100
    assert (tree / "target" / ".wrysk-tree").read_text().strip() == str(tree)
    assert (src / "target" / ".wrysk-tree").read_text().strip() == str(src)
    assert snaprun.seed(seed_args(src, base), tree, open(os.devnull, "w")).startswith("reused")


def test_seed_from_a_plain_target_copies_into_a_new_subvolume(base):
    src = source_tree(base, subvol=False)
    tree = new_tree(base)
    note = snaprun.seed(seed_args(src, base), tree, open(os.devnull, "w"))
    assert note.startswith("seeded: reflink copy of"), note
    assert snaprun.is_subvolume(tree / "target")
    assert (tree / "target" / "release" / "deps" / "liba.rlib").exists()
    assert not (tree / "target" / "debug").exists()


@pytest.mark.parametrize("mode", ["delete", "rm"])
def test_delete_tree(base, mode, monkeypatch):
    monkeypatch.setenv("LABD_SUBVOL_RM", mode)
    src = source_tree(base, subvol=True)
    logged = []
    deleted, argv = snaprun.delete_tree(src, log=logged.append)
    assert argv[-1] == str(src) and "rm" in argv
    if mode == "delete":
        assert deleted and not (src / "target").exists() and not logged
    else:
        assert not deleted and (src / "target").exists()
        assert "user_subvol_rm_allowed" in logged[0]


class Stub:
    """Just enough of Daemon for prune_trees and its helpers."""
    prune_trees = Daemon.prune_trees
    _remove_tree = Daemon._remove_tree
    _janitor_busy = Daemon._janitor_busy
    slots_on = Daemon.slots_on

    def __init__(self, cache, keep, slots=0):
        self.paths = types.SimpleNamespace(cache=cache)
        self.inv = types.SimpleNamespace(build=dict(keep_trees=keep, janitor_gap_s=100, janitor_io_full_max=50,
                                                    janitor_defer_on_builds=False, slots=slots))
        self.store = types.SimpleNamespace(q=lambda *a: [])
        self.events = types.SimpleNamespace(emit=lambda *a, **k: self.emitted.append(k))
        self.logs, self.emitted, self.now = [], [], 1000.0

    def log(self, text):
        self.logs.append(text)

    def clock(self):
        return self.now

    def settle(self):
        for rm in self._tree_removers.values():
            rm.wait(timeout=60)


def trees_with_targets(base, count):
    trees = []
    for i in range(count):
        tree = base / "trees" / f"tree{i}"
        tree.mkdir(parents=True)
        btrfs("subvolume", "create", tree / "target")
        (tree / "target" / "f").write_text("x")
        os.utime(tree, (1_000_000 + i, 1_000_000 + i))
        trees.append(tree)
    return trees


def test_prune_at_job_end_deletes_the_oldest_excess_tree_at_once(base, monkeypatch):
    monkeypatch.setenv("LABD_SUBVOL_RM", "delete")
    trees = trees_with_targets(base, 4)
    daemon = Stub(base, keep=2)
    daemon.prune_trees(paced=False)
    daemon.settle()
    assert not trees[0].exists() and all(t.exists() for t in trees[1:])
    assert not list((base / "trees").glob(".trash-*"))
    daemon.prune_trees(paced=False)
    daemon.settle()
    assert not trees[1].exists() and trees[2].exists() and trees[3].exists()
    daemon.prune_trees(paced=False)
    assert trees[2].exists()


def test_paced_janitor_waits_for_pressure_and_gap(base, monkeypatch):
    monkeypatch.setenv("LABD_SUBVOL_RM", "delete")
    psi = base / "psi"
    psi.write_text("full avg10=80.00 avg60=80.00 avg300=80.00 total=1\n")
    monkeypatch.setenv("LABD_PSI_IO", str(psi))
    trees = trees_with_targets(base, 4)
    daemon = Stub(base, keep=1)
    daemon.prune_trees(paced=True)
    assert all(t.exists() for t in trees) and "IO pressure" in daemon.logs[-1]
    psi.write_text("full avg10=1.00 avg60=1.00 avg300=1.00 total=1\n")
    daemon.prune_trees(paced=True)
    daemon.settle()
    assert not trees[0].exists()
    daemon.prune_trees(paced=True)   # within janitor_gap_s of the last delete
    assert trees[1].exists() and "last delete" in daemon.logs[-1]
    daemon.now += 101
    daemon.prune_trees(paced=True)
    daemon.settle()
    assert not trees[1].exists() and trees[2].exists()


def _seed_in_child(args, tree, out):
    with snaprun.tree_lock(args.trees, tree.name):
        note = snaprun.seed(args, tree, open(os.devnull, "w"))
    out.put(note)


@pytest.mark.parametrize("subvol", [True, False])
def test_two_concurrent_seeds_at_one_sha_leave_one_usable_target(base, subvol):
    import multiprocessing
    src = source_tree(base, subvol=subvol)
    tree = new_tree(base)
    args = argparse.Namespace(seed=[str(src / "target")], trees=str(base / "trees"), profile="release")
    context = multiprocessing.get_context("fork")
    out = context.Queue()
    children = [context.Process(target=_seed_in_child, args=(args, tree, out)) for _ in range(2)]
    for child in children:
        child.start()
    for child in children:
        child.join(timeout=60)
    notes = sorted(out.get(timeout=5) for _ in children)
    assert notes[0].startswith("reused") and notes[1].startswith("seeded"), notes
    assert (tree / "target" / "release" / "deps" / "liba.rlib").read_bytes() == b"a" * 100
    assert not [p for p in list(tree.iterdir()) + list((tree / "target").iterdir()) if ".seed-" in p.name]


def test_a_failed_seed_leaves_another_jobs_target_alone(base):
    src = source_tree(base, subvol=False)
    bad = src / "target" / "release" / "deps" / "unreadable"
    bad.write_bytes(b"x")
    bad.chmod(0)
    tree = new_tree(base)
    snaprun.make_target(tree / "target")
    (tree / "target" / "debug").mkdir()
    (tree / "target" / "debug" / "live").write_text("another job's build")
    try:
        note = snaprun.seed(seed_args(src, base), tree, open(os.devnull, "w"))
    finally:
        bad.chmod(0o644)
    assert note.startswith("cold"), note
    assert (tree / "target" / "debug" / "live").read_text() == "another job's build"
    # The profile is claimed (empty) so the next job at this commit builds into it, not over it.
    assert (tree / "target" / "release").is_dir() and not list((tree / "target" / "release").iterdir())
    assert not [p for p in (tree / "target").iterdir() if ".seed-" in p.name]


def test_a_tree_being_deleted_is_never_a_seed(base):
    trash = base / "trees" / ".trash-0123-1"
    (trash / "target" / "release").mkdir(parents=True)
    (trash / "target" / "release" / "x").write_text("x")
    tree = new_tree(base)
    args = argparse.Namespace(seed=[], trees=str(base / "trees"), profile="release")
    assert snaprun.seed(args, tree, open(os.devnull, "w")).startswith("cold")
    assert not (tree / "target" / "release" / "x").exists()


def test_a_candidate_held_by_the_janitor_lock_is_passed_over(base):
    other = base / "trees" / "fedcba9876543210"
    (other / "target" / "release").mkdir(parents=True)
    (other / "target" / "release" / "x").write_text("x")
    tree = new_tree(base)
    held = snaprun.tree_lock(base / "trees", other.name)   # the janitor pruning it
    try:
        args = argparse.Namespace(seed=[], trees=str(base / "trees"), profile="release")
        assert snaprun.seed(args, tree, open(os.devnull, "w")).startswith("cold")
    finally:
        held.close()

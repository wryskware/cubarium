"""Source-tree leases protect jobs between their build and later script invocations."""
import fcntl
import subprocess
import sys
import types

import pytest

from labkit import snaprun
from labkit.daemon import Daemon


def janitor(cache):
    removed = []
    daemon = types.SimpleNamespace(
        paths=types.SimpleNamespace(cache=cache),
        inv=types.SimpleNamespace(build={}),
        slots_on=lambda: True,
        store=types.SimpleNamespace(q=lambda *_: []),
        events=types.SimpleNamespace(emit=lambda *_a, **_k: None),
        _remove_tree=lambda path: removed.append(path),
    )
    return daemon, removed


def test_job_lease_keeps_all_trees_until_command_exits(tmp_path, monkeypatch):
    trees = tmp_path / "trees"
    commits = ["a" * 40, "b" * 40]
    paths = [trees / sha[:16] for sha in commits]
    for path in paths:
        path.mkdir(parents=True)
    daemon, removed = janitor(tmp_path)

    def run(command, pass_fds):
        assert len(pass_fds) == len(commits)
        # Between builds: the build lock is free, but the job still needs scripts.
        with snaprun.tree_lock(trees, commits[0][:16]):
            pass
        Daemon.prune_trees(daemon, paced=False)
        assert all(path.exists() for path in paths)
        assert not removed
        return 7

    monkeypatch.setattr(subprocess, "call", run)
    assert snaprun.run_with_tree_leases(trees, commits, ["job"]) == 7
    Daemon.prune_trees(daemon, paced=False)
    assert len(removed) == 1
    assert sum(path.exists() for path in paths) == 1
    # Waiters and future callers keep using the same lock inode after pruning.
    assert (trees / f"{removed[0].name.split('-')[1]}.lock").exists()


def test_lease_releases_when_command_cannot_start(tmp_path, monkeypatch):
    commit = "c" * 40
    def fail(_, **kwargs):
        raise FileNotFoundError("missing command")
    monkeypatch.setattr(subprocess, "call", fail)
    with pytest.raises(FileNotFoundError):
        snaprun.run_with_tree_leases(tmp_path, [commit], ["missing"])
    with snaprun.tree_lock(tmp_path, commit[:16] + ".lease", fcntl.LOCK_EX | fcntl.LOCK_NB) as lock:
        assert lock is not None


def test_snapshot_lock_covers_build_and_artifact_collection(tmp_path, monkeypatch):
    trees, out = tmp_path / "trees", tmp_path / "out"
    commit = "d" * 40
    monkeypatch.setattr(sys, "argv", ["snaprun", "--trees", str(trees), "--commit", commit,
                                      "--out", str(out), "--", "cargo", "build"])
    monkeypatch.setattr(snaprun, "on_tmpfs", lambda _: False)
    monkeypatch.setattr(snaprun, "snapshot", lambda args, tree: tree.mkdir())
    monkeypatch.setattr(snaprun, "seed", lambda *_: "seeded")
    def build(args, command, tree, output, seeded, lease=None):
        assert snaprun.tree_lock(trees, tree.name, fcntl.LOCK_EX | fcntl.LOCK_NB) is None
        daemon, removed = janitor(tmp_path)
        Daemon.prune_trees(daemon, paced=False)
        assert tree.exists() and not removed
        return 0
    monkeypatch.setattr(snaprun, "build_and_collect", build)
    assert snaprun.main() == 0
    with snaprun.tree_lock(trees, commit[:16], fcntl.LOCK_EX | fcntl.LOCK_NB) as lock:
        assert lock is not None

"""Remote disk pruning and the disk placement check (LAB-PRUNE, 2026-12-07; labkit/remote_prune.py,
daemon.py prune_remotes / disk_refusal).

Every root is a temp dir; the "remote" host is an ssh-kind host on a local transport. Sizes, ages and
budgets are explicit inputs here, never config/lab/hosts.toml's.
"""

from dataclasses import replace
import fcntl
import json
import os
from pathlib import Path
import time

import pytest

import test_fair
from labkit import remote_prune
from labkit.core import Task

NOW = 2_000_000_000.0
DAY = 86400.0


def make_tree(trees, name, age_days):
    tree = trees / name
    (tree / "src").mkdir(parents=True)
    (tree / "src" / "lib.rs").write_text("x")
    os.utime(tree, (NOW - age_days * DAY, NOW - age_days * DAY))
    return tree


def write(path, size, age_days):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(b"\0" * size)
    os.utime(path, (NOW - age_days * DAY, NOW - age_days * DAY))
    return path


@pytest.fixture
def rm(monkeypatch):
    """Record detached deletes instead of running them."""
    removed = []
    monkeypatch.setattr(remote_prune, "detached_rm", lambda path: removed.append(Path(path).name))
    return removed


def run(root, **request):
    return remote_prune.prune(dict(dict(root=str(root), keep=2), **request), now=NOW)


# ------------------------------------------------------------------ trees
def test_keeps_the_newest_n_and_deletes_only_the_oldest_excess_tree(tmp_path, rm):
    trees = tmp_path / "trees"
    for name, age in (("a" * 16, 1), ("b" * 16, 2), ("c" * 16, 3), ("d" * 16, 4)):
        make_tree(trees, name, age)
    report = run(tmp_path)
    assert report["deleted_tree"] == "d" * 16
    assert not (trees / ("d" * 16)).exists()
    assert {p.name for p in trees.iterdir() if not p.name.startswith(".")} >= {"a" * 16, "b" * 16, "c" * 16}
    assert len(rm) == 1 and rm[0].startswith(".trash-" + "d" * 16)


def test_one_delete_per_call_while_the_last_rm_is_young(tmp_path, rm):
    trees = tmp_path / "trees"
    for i, name in enumerate("abcdef"):
        make_tree(trees, name * 16, i + 1)
    assert run(tmp_path)["deleted_tree"] == "f" * 16
    # The renamed-aside tree is still there (its rm is "running"): nothing more goes this call.
    second = run(tmp_path)
    assert second["deleted_tree"] is None and "still running" in second["tree_note"]
    assert len(rm) == 1


def test_never_deletes_a_protected_tree_even_when_it_is_oldest(tmp_path, rm):
    trees = tmp_path / "trees"
    for name, age in (("a" * 16, 1), ("b" * 16, 2), ("c" * 16, 3), ("d" * 16, 9)):
        make_tree(trees, name, age)
    report = run(tmp_path, protect=["d" * 16])
    assert report["deleted_tree"] == "c" * 16
    assert (trees / ("d" * 16)).is_dir()


def test_skips_a_tree_whose_snaprun_lock_is_held(tmp_path, rm):
    trees = tmp_path / "trees"
    for name, age in (("a" * 16, 1), ("b" * 16, 2), ("c" * 16, 3), ("d" * 16, 4)):
        make_tree(trees, name, age)
    with open(trees / ("d" * 16 + ".lease.lock"), "a") as held:
        fcntl.flock(held, fcntl.LOCK_SH)
        report = run(tmp_path)
    assert report["deleted_tree"] == "c" * 16
    assert (trees / ("d" * 16)).is_dir()


def test_nothing_beyond_keep_means_no_delete(tmp_path, rm):
    trees = tmp_path / "trees"
    make_tree(trees, "a" * 16, 1)
    make_tree(trees, "b" * 16, 2)
    assert run(tmp_path)["deleted_tree"] is None and rm == []


# ------------------------------------------------------------------ budget
def budget_root(root):
    """artifacts: old 3 MB, mid 2 MB; target: debug units old (4 MB in deps + .fingerprint), new (1 MB)."""
    write(root / "artifacts" / "binary_old" / "cubarium", 3_000_000, 30)
    write(root / "artifacts" / "binary_mid" / "cubarium", 2_000_000, 10)
    write(root / "target" / "debug" / "deps" / "libold-0123456789abcdef.rlib", 3_000_000, 20)
    write(root / "target" / "debug" / ".fingerprint" / "old-0123456789abcdef" / "lib-old", 1_000_000, 20)
    write(root / "target" / "debug" / "deps" / "new-fedcba9876543210", 1_000_000, 1)


def test_budget_prunes_artifacts_oldest_first_and_stops_under_budget(tmp_path, rm):
    budget_root(tmp_path)
    # 10 MB used, budget 8 MB: the oldest artifact (3 MB) is enough.
    report = run(tmp_path, budget_gb=0.008, allow_target=True, art_min_age_s=DAY)
    assert report["deleted_artifacts"] == ["binary_old"]
    assert report["target_units"] == 0
    assert (tmp_path / "artifacts" / "binary_mid").exists()


def test_budget_takes_whole_target_units_oldest_first_after_artifacts(tmp_path, rm):
    budget_root(tmp_path)
    # Budget 2 MB: both artifacts (5 MB) then the old unit (4 MB) go; the new unit stays.
    report = run(tmp_path, budget_gb=0.002, allow_target=True, art_min_age_s=DAY)
    assert report["deleted_artifacts"] == ["binary_old", "binary_mid"]
    assert report["target_units"] == 1
    debug = tmp_path / "target" / "debug"
    assert not (debug / "deps" / "libold-0123456789abcdef.rlib").exists()
    assert not (debug / ".fingerprint" / "old-0123456789abcdef").exists()   # the unit goes whole
    assert (debug / "deps" / "new-fedcba9876543210").exists()


def test_target_is_left_alone_unless_allowed(tmp_path, rm):
    budget_root(tmp_path)
    report = run(tmp_path, budget_gb=0.001, allow_target=False, art_min_age_s=DAY)
    assert report["target_units"] == 0 and report["over"] > 0
    assert (tmp_path / "target" / "debug" / "deps" / "libold-0123456789abcdef.rlib").exists()


def test_protected_and_young_artifacts_are_kept(tmp_path, rm):
    budget_root(tmp_path)
    report = run(tmp_path, budget_gb=0.0, protect_art=["binary_old"], art_min_age_s=15 * DAY)
    assert report["deleted_artifacts"] == []    # old is protected, mid is younger than 15 days


def test_per_call_byte_cap(tmp_path, rm):
    budget_root(tmp_path)
    report = run(tmp_path, budget_gb=0.0, allow_target=True, art_min_age_s=DAY, max_gb=0.001)
    assert report["deleted_artifacts"] == ["binary_old"] and report["target_units"] == 0


# ------------------------------------------------------------------ daemon: placement on disk
class TestPlacement:
    @pytest.fixture(autouse=True)
    def harness(self):
        case = test_fair.FairTests("test_build_priority_wins_when_room_frees")
        case.setUp()
        self.case, self.d = case, case.d
        yield
        case.doCleanups()

    def far(self, free_gb, **kw):
        desktop = self.d.inv.hosts["desktop"]
        far = replace(desktop, name="far", kind="ssh", address="local", root="/nonexistent-lab",
                      disk_free_gb=free_gb, tree_disk_gb=40, min_free_gb=5, **kw)
        self.d.inv.hosts["far"] = far
        self.d._connect(far)
        self.d.disk_at["far"] = 900   # measured before every task here started (1000)
        self.case.task("busy", "busy", state="running", host="desktop", threads=8)   # desktop full
        return far

    def tree_task(self, job, submitted=1):
        remote = ["{python}", "{lab}/snaprun.py", "--commit", "e" * 40, "--trees", "{lab}/../trees",
                  "--target-dir", "{lab}/../target", "--", "true"]
        return self.case.task(job, "test", submitted=submitted, threads=2, remote_argv=remote)

    def reason(self, job, name="test"):
        return self.d.store.one("SELECT reason FROM tasks WHERE job=? AND name=?", job, name)["reason"] or ""

    def test_tree_job_skips_a_host_short_of_disk_and_says_why(self):
        self.far(free_gb=10)
        self.tree_task("tests")
        self.d.schedule()
        assert self.case.launched == []
        reason = self.reason("tests")
        assert "far: 10 GB free" in reason and "tree_disk_gb" in reason

    def test_a_small_job_still_fits_where_a_tree_job_does_not(self):
        self.far(free_gb=10)
        self.case.task("sim", "run", threads=2)
        self.d.schedule()
        assert self.case.launched == [("sim", "run", "far")]

    def test_tasks_placed_in_one_pass_count_against_free_space(self):
        self.far(free_gb=60)
        self.tree_task("one", submitted=1)
        self.tree_task("two", submitted=2)
        self.d.schedule()
        assert self.case.launched == [("one", "test", "far")]
        assert "far: 20 GB free" in self.reason("two")

    def test_tasks_started_after_the_reading_count_on_later_passes(self):
        self.far(free_gb=60)
        self.tree_task("one", submitted=1)
        self.d.schedule()
        self.tree_task("two", submitted=2)
        self.d.schedule()
        assert self.case.launched == [("one", "test", "far")]


# ------------------------------------------------------------------ daemon: the janitor on a fake remote
class TestJanitor:
    @pytest.fixture(autouse=True)
    def harness(self, tmp_path):
        case = test_fair.FairTests("test_build_priority_wins_when_room_frees")
        case.setUp()
        self.case, self.d, self.root = case, case.d, tmp_path / "lab"
        desktop = self.d.inv.hosts["desktop"]
        self.far = replace(desktop, name="far", kind="ssh", address="local", root=str(self.root),
                           python="python3", disk_budget_gb=None)
        self.d.inv.hosts["far"] = self.far
        self.d._connect(self.far)
        self.d.inv.build["remote_keep_trees"] = 1
        trees = self.root / "trees"
        now = time.time()
        for name, age in (("a" * 16, 1), ("b" * 16, 2), ("c" * 16, 3)):
            (trees / name).mkdir(parents=True)
            os.utime(trees / name, (now - age * DAY, now - age * DAY))
        yield
        case.doCleanups()

    def prune(self):
        self.d.prune_remotes()
        pending = getattr(self.d, "_remote_prunes", {}).get("far")
        if pending:
            pending[0].result(timeout=60)
        self.d.collect_remote_prunes()
        return pending

    def live(self):
        return sorted(p.name for p in (self.root / "trees").iterdir() if p.is_dir() and not p.name.startswith("."))

    def test_a_tree_a_pending_task_names_survives(self):
        remote = ["{python}", "{lab}/snaprun.py", "--commit", "c" * 40, "--trees", "{lab}/../trees", "--", "true"]
        self.case.task("later", "test", host=None, remote_argv=remote)
        assert self.prune() is not None
        assert self.live() == ["a" * 16, "c" * 16]     # b went (oldest unprotected); c is named

    def test_no_prune_while_the_host_runs_a_timing_task(self):
        self.case.task("bench", "run", state="running", host="far", meta=dict(timing=True))
        assert self.prune() is None
        assert self.live() == ["a" * 16, "b" * 16, "c" * 16]

    def test_deleted_artifact_clears_its_upload_mark(self):
        self.far.disk_budget_gb = 0
        old = self.root / "artifacts" / "binary_abc" / "cubarium"
        old.parent.mkdir(parents=True)
        old.write_bytes(b"\0" * 1000)
        os.utime(old, (time.time() - 30 * DAY,) * 2)
        os.utime(old.parent, (time.time() - 30 * DAY,) * 2)
        self.d.store.kv_set("uploaded:far:binary:abc", str(self.root))
        self.d.store.kv_set("uploaded:far:binary:keep", str(self.root))
        self.prune()
        assert not old.exists()
        assert self.d.store.kv_get("uploaded:far:binary:abc") is None
        assert self.d.store.kv_get("uploaded:far:binary:keep") == str(self.root)
        assert self.far.disk_free_gb is not None

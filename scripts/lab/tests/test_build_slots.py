"""labd build slots (snaprun.py, "Build slots"): a fixed pool of persistent worktrees leased per job
and reset to its commit in place, instead of one tree made and deleted per commit.

Fixtures are tiny git repositories and targets under /build/scratch-dyntest/labd-slots (btrfs, so
subvolumes work; never /tmp, which is RAM). Each test removes its own fixture. The tests skip when
that directory is not on btrfs.
"""

import argparse
import fcntl
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
import types
import unittest

import pytest

import test_fair
from labkit import snaprun
from labkit.daemon import Daemon

SCRATCH = Path(os.environ.get("LABD_SLOTS_SCRATCH", "/build/scratch-dyntest/labd-slots"))
SNAPRUN = Path(snaprun.__file__)
SWEEP = Path(__file__).resolve().parents[2] / "host" / "sweep-build-cache.sh"


def run(*argv, **kw):
    return subprocess.run([str(a) for a in argv], capture_output=True, text=True, timeout=120,
                          stdin=subprocess.DEVNULL, **kw)


def git(repo, *args):
    done = run("git", "-C", repo, *args)
    assert done.returncode == 0, done.stderr
    return done.stdout.strip()


def destroy(path):
    path = Path(path)
    subvols = [Path(r) for r, _, _ in os.walk(path) if Path(r) != path and snaprun.is_subvolume(r)]
    for sub in sorted(subvols, key=lambda p: len(p.parts), reverse=True):
        subprocess.run(["btrfs", "subvolume", "delete", str(sub)], capture_output=True)
    shutil.rmtree(path, ignore_errors=True)


def commit_files(repo, files, message):
    for name, text in files.items():
        (repo / name).parent.mkdir(parents=True, exist_ok=True)
        (repo / name).write_text(text)
    git(repo, "add", "-A")
    git(repo, "commit", "-q", "-m", message)
    return git(repo, "rev-parse", "HEAD")


@pytest.fixture
def fx():
    SCRATCH.mkdir(parents=True, exist_ok=True)
    if snaprun.fs_type(SCRATCH)[0] != "btrfs":
        pytest.skip(f"{SCRATCH} is not on btrfs")
    base = Path(tempfile.mkdtemp(dir=SCRATCH, prefix="t-"))
    repo = base / "repo"
    repo.mkdir()
    git(repo, "init", "-q", "-b", "main")
    git(repo, "config", "user.email", "t@example.invalid")
    git(repo, "config", "user.name", "t")
    (repo / ".gitignore").write_text("/target\n/out/\n")
    c1 = commit_files(repo, {"Cargo.toml": '[workspace]\nmembers = ["a", "b"]\n',
                             "a/Cargo.toml": '[package]\nname = "a"\nversion = "0.1.0"\n',
                             "b/Cargo.toml": '[package]\nname = "b"\nversion = "0.1.0"\n',
                             "a/src/lib.rs": "// a one\n", "b/src/lib.rs": "// b\n"}, "c1")
    c2 = commit_files(repo, {"a/src/lib.rs": "// a two\n"}, "c2")
    c3 = commit_files(repo, {"a/src/lib.rs": "// a three\n"}, "c3")
    git(repo, "checkout", "-q", "-b", "far", c1)
    far = commit_files(repo, {f"far/{i}.rs": f"// {i}\n" for i in range(8)}, "far")
    git(repo, "checkout", "-q", "main")
    ns = types.SimpleNamespace(base=base, repo=repo, slots=base / "slots", c1=c1, c2=c2, c3=c3, far=far)
    try:
        yield ns
    finally:
        subprocess.run(["git", "-C", str(repo), "worktree", "prune"], capture_output=True)
        destroy(base)


def args_for(fx, commit, seed=(), profile="release"):
    return argparse.Namespace(repo=str(fx.repo), commit=commit, seed=list(seed), trees=None, profile=profile,
                              slots=str(fx.slots), source_tar=None, target_dir=None, artifact=[])


def lease(fx, commit, count=2, wait=0.0):
    return snaprun.lease_slot(fx.repo, fx.slots, count, commit, wait, log=io.StringIO(), poll_s=0.02)


def ready_lease(fx, commit, count=2, seed=()):
    """Lease `commit` and prepare the slot as snaprun does; returns (lease, note)."""
    held = lease(fx, commit, count)
    note = None
    if held.reset:
        note = snaprun.prepare_slot(args_for(fx, commit, seed), held, io.StringIO())
        held.share()
    return held, note


def seed_tree(fx, contents_commit):
    """A stand-in for the main checkout: a copy of `contents_commit` with old mtimes and a release
    profile in a subvolume target."""
    src = fx.base / "main"
    git(fx.repo, "worktree", "add", "-q", "--detach", str(src), contents_commit)
    for root, _, files in os.walk(src):
        for name in files:
            os.utime(Path(root, name), ns=(1_000_000_000 * 10**9,) * 2)
    subprocess.run(["btrfs", "subvolume", "create", str(src / "target")], check=True, capture_output=True)
    (src / "target" / "release" / "deps").mkdir(parents=True)
    (src / "target" / "release" / "deps" / "liba.rlib").write_text("seeded")
    (src / "target" / ".wrysk-tree").write_text(f"{src}\n")
    return src


# ------------------------------------------------------------------ lease


def test_one_commit_shares_a_slot_and_another_commit_waits_for_it(fx):
    first, _ = ready_lease(fx, fx.c1, count=1)
    joined = lease(fx, fx.c1, count=1)
    assert (joined.k, joined.reset) == (first.k, False)
    with pytest.raises(snaprun.SlotsBusy):
        lease(fx, fx.c2, count=1, wait=0.1)
    # A job holds the lease, so an exclusive taker (the nightly sweep's flock -n -x) is refused too.
    assert run("flock", "-n", "-x", fx.slots / "0.lock", "true").returncode != 0
    first.release()
    with pytest.raises(snaprun.SlotsBusy):
        lease(fx, fx.c2, count=1, wait=0.1)   # the joined job still holds it
    joined.release()
    again = lease(fx, fx.c2, count=1)
    assert (again.k, again.reset) == (0, True)
    again.release()
    assert sorted(p.name for p in fx.slots.iterdir() if p.is_dir()) == ["0"]


def test_a_slot_being_reset_to_my_commit_is_waited_for_not_duplicated(fx):
    resetting = lease(fx, fx.c1, count=2)   # exclusive, not yet prepared
    assert resetting.reset
    with pytest.raises(snaprun.SlotsBusy):
        lease(fx, fx.c1, count=2, wait=0.1)
    assert not (fx.slots / "1").exists() and snaprun.slot_state(fx.slots, 1) == {}
    resetting.release()


def test_a_reset_that_died_is_redone_by_the_next_job(fx):
    dead = lease(fx, fx.c1, count=1)
    dead.release()                          # died before prepare_slot finished
    held = lease(fx, fx.c1, count=1)
    assert held.reset and held.k == 0
    held.release()


# ------------------------------------------------------------------ preference


def test_rank_prefers_fewest_changed_files_then_recent_then_lru_then_unmade(fx):
    states = {
        0: dict(sha=fx.far, ready=True, used=300),       # unrelated branch: 9 paths differ from c2
        1: dict(sha=fx.c3, ready=True, used=100),        # one path differs from c2
        2: dict(sha="0" * 40, ready=True, used=50),      # git cannot compare: LRU tier
        3: dict(sha=fx.c1, ready=False, used=10),        # a reset that never finished: LRU tier
        4: dict(sha=fx.c1, ready=True, used=200),        # one path differs, used more recently than 1
        5: {},                                           # never made
    }
    assert snaprun.rank_slots(fx.repo, fx.c2, states, 6) == [4, 1, 0, 3, 2, 5]


def test_lease_takes_the_slot_at_its_commit_then_the_closest(fx):
    a, _ = ready_lease(fx, fx.far, count=3)
    b, _ = ready_lease(fx, fx.c1, count=3)
    assert (a.k, b.k) == (0, 1)   # the pool grows only as concurrency needs it
    a.release()
    b.release()
    same = lease(fx, fx.far, count=3)
    assert (same.k, same.reset) == (0, False)
    same.release()
    closest = lease(fx, fx.c2, count=3)
    assert (closest.k, closest.reset) == (1, True)   # c1 is one file from c2; far is nine
    closest.release()


# ------------------------------------------------------------------ reset and seed


def test_reset_stamps_changed_sources_newer_than_artifacts_and_keeps_the_target(fx):
    src = seed_tree(fx, fx.c1)
    held, note = ready_lease(fx, fx.c1, count=1, seed=[src / "target"])
    slot = held.path
    assert "snapshot of" in note and snaprun.is_subvolume(slot / "target")
    assert (slot / "target" / ".wrysk-tree").read_text().strip() == str(slot)
    # A build at c1 in the slot, then leftovers a later job must not see.
    artifact = slot / "target" / "release" / "deps" / "liba-c1.rlib"
    artifact.write_text("built at c1")
    built = artifact.stat().st_mtime_ns
    unchanged = (slot / "b/src/lib.rs").stat().st_mtime_ns
    (slot / "junk.rs").write_text("untracked")
    (slot / "out").mkdir()
    (slot / "out" / "log").write_text("ignored output")
    held.release()

    held, note = ready_lease(fx, fx.c2, count=1, seed=[src / "target"])
    assert note.startswith("reset slot") and "seed" not in note
    assert git(slot, "rev-parse", "HEAD") == fx.c2
    assert (slot / "a/src/lib.rs").read_text() == "// a two\n"
    assert (slot / "a/src/lib.rs").stat().st_mtime_ns > built           # cargo rebuilds crate a
    assert (slot / "b/src/lib.rs").stat().st_mtime_ns == unchanged < built   # crate b stays fresh
    assert artifact.read_text() == "built at c1"                          # the target survives
    assert not (slot / "junk.rs").exists() and not (slot / "out").exists()
    held.release()


def test_seed_runs_once_and_mtimes_are_never_realigned(fx):
    # The seed's tree holds c2's sources with old mtimes. The slot is made at c1, so a/src/lib.rs
    # differs from the seed's and is stamped now. Resetting to c2 makes it identical to the seed's
    # file: aligning again would give it the seed's old mtime, older than the slot's own c1 build,
    # and cargo would serve the c1 rlib for c2.
    src = seed_tree(fx, fx.c2)
    held, note = ready_lease(fx, fx.c1, count=1, seed=[src / "target"])
    assert "seeded: snapshot" in note
    built_c1 = time.time_ns()
    (held.path / "target" / "release" / "deps" / "liba-c1.rlib").write_text("c1")
    (src / "target" / "release" / "deps" / "later").write_text("added to the seed after the slot was made")
    held.release()
    held, note = ready_lease(fx, fx.c2, count=1, seed=[src / "target"])
    assert (held.path / "a/src/lib.rs").read_bytes() == (src / "a/src/lib.rs").read_bytes()
    assert (held.path / "a/src/lib.rs").stat().st_mtime_ns > built_c1
    assert not (held.path / "target" / "release" / "deps" / "later").exists()
    held.release()


def test_reset_prunes_owned_hashes_under_exclusive_lease(fx, monkeypatch):
    held, _ = ready_lease(fx, fx.c1, count=1)
    slot = held.path
    paths = {}
    for name in ("a", "external"):
        for index in range(1, 4):
            key = index + (10 if name == "external" else 0)
            path = slot / "target/release/deps" / f"lib{name}-{key:016x}.rlib"
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(b"unit")
            os.utime(path, (time.time() + index, time.time() + index))
            paths[name, index] = path
    held.release()
    real_prune = snaprun.build_cache.prune
    calls = []

    def check_exclusive(target, ours, *args, **kwargs):
        assert git(slot, "rev-parse", "HEAD") == fx.c2
        with open(fx.slots / "0.lock", "a") as contender:
            with pytest.raises(BlockingIOError):
                fcntl.flock(contender, fcntl.LOCK_SH | fcntl.LOCK_NB)
        calls.append((target, ours))
        return real_prune(target, ours, *args, **kwargs)

    monkeypatch.setattr(snaprun.build_cache, "prune", check_exclusive)
    monkeypatch.setenv("WRYSK_BUILD_KEEP", "1")
    held = lease(fx, fx.c2, count=1)
    log = io.StringIO()
    try:
        snaprun.prepare_slot(args_for(fx, fx.c2), held, log)
        assert len(calls) == 1 and calls[0][0] == slot / "target"
        assert calls[0][1] == {"a", "b"}
        for (name, index), path in paths.items():
            assert path.exists() == (name == "external" or index == 3)
        assert "2 units, 8 bytes" in log.getvalue()
    finally:
        held.release()


# ------------------------------------------------------------------ snaprun end to end


def snaprun_cli(fx, commit, *extra, wait="0.2", count="1"):
    out = fx.base / f"out-{commit[:8]}-{len(list(fx.base.glob('out-*')))}"
    return run(sys.executable, SNAPRUN, "--repo", fx.repo, "--commit", commit, "--slots", fx.slots,
               "--slot-count", count, "--slot-wait-s", wait, "--out", out, *extra), out


def test_snaprun_builds_in_a_slot_and_copies_the_artifact(fx):
    script = 'mkdir -p "$CARGO_TARGET_DIR/release" && cat a/src/lib.rs > "$CARGO_TARGET_DIR/release/app"'
    done, out = snaprun_cli(fx, fx.c2, "--artifact", "app=release/app", "--", "sh", "-c", script)
    assert done.returncode == 0, done.stderr
    assert (out / "artifact" / "app").read_text() == "// a two\n"
    assert json.loads((out / "artifact" / "meta.json").read_text())["tree"] == str(fx.slots / "0")
    assert not (fx.base / "trees").exists()
    # The lease ended with the job: an exclusive lock is free again.
    assert run("flock", "-n", "-x", fx.slots / "0.lock", "true").returncode == 0


def test_a_short_sha_builds_at_its_full_commit(fx):
    # A spec naming its commit by a short sha builds there, and the slot and meta record the full sha.
    script = 'mkdir -p "$CARGO_TARGET_DIR/release" && cat a/src/lib.rs > "$CARGO_TARGET_DIR/release/app"'
    done, out = snaprun_cli(fx, fx.c2[:9], "--artifact", "app=release/app", "--", "sh", "-c", script)
    assert done.returncode == 0, done.stderr
    assert (out / "artifact" / "app").read_text() == "// a two\n"
    assert git(fx.slots / "0", "rev-parse", "HEAD") == fx.c2
    assert json.loads((out / "artifact" / "meta.json").read_text())["commit"] == fx.c2


def test_full_commit_leaves_unknown_names_alone(fx):
    assert snaprun.full_commit(fx.repo, fx.c1[:10]) == fx.c1
    assert snaprun.full_commit(fx.repo, fx.c1) == fx.c1
    assert snaprun.full_commit(fx.repo, "0" * 12) == "0" * 12


def test_all_slots_busy_fails_after_the_bound_without_making_a_tree(fx):
    held, _ = ready_lease(fx, fx.c1, count=1)
    try:
        done, out = snaprun_cli(fx, fx.c2, "--", "true", wait="0.3")
    finally:
        held.release()
    assert done.returncode == snaprun.LEASE_BUSY_RC
    assert "stayed busy" in done.stderr and "no tree was made" in done.stderr
    assert sorted(p.name for p in fx.slots.iterdir() if p.is_dir()) == ["0"]
    assert git(fx.slots / "0", "rev-parse", "HEAD") == fx.c1


def test_the_command_inherits_the_lease(fx):
    # A process the build leaves behind keeps the slot leased after snaprun exits.
    marker = fx.base / "child.pid"
    script = f'sleep 60 </dev/null >/dev/null 2>&1 & echo $! > {marker}'
    done, _ = snaprun_cli(fx, fx.c1, "--", "sh", "-c", script)
    assert done.returncode == 0, done.stderr
    pid = int(marker.read_text())
    try:
        assert run("flock", "-n", "-x", fx.slots / "0.lock", "true").returncode != 0
    finally:
        os.kill(pid, 9)


# ------------------------------------------------------------------ scheduler gate


class SlotGateTests(unittest.TestCase):
    setUp = test_fair.FairTests.setUp
    launch = test_fair.FairTests.launch
    task = test_fair.FairTests.task

    def test_a_third_commit_waits_for_a_slot_and_a_running_commit_joins(self):
        self.d.inv.build["slots"] = 2
        self.task("a", "build", state="running", threads=1, meta=dict(kind="build", slot="a" * 40))
        self.task("b", "test", state="running", threads=1, meta=dict(kind="cargo-test", slot="b" * 40))
        self.task("c", "build", threads=1, meta=dict(kind="build", slot="c" * 40))
        self.task("a2", "test", submitted=2, threads=1, meta=dict(kind="cargo-test", slot="a" * 40))
        self.d.schedule()
        self.assertEqual(self.launched, [("a2", "test", "desktop")])
        row = self.d.store.one("SELECT state, reason FROM tasks WHERE job='c'")
        self.assertEqual(row["state"], "pending")
        self.assertIn("waiting for a build slot (2/2", row["reason"])
        self.d.store.update("tasks", dict(job="b", name="test"), state="done")
        self.d.schedule()
        self.assertIn(("c", "build", "desktop"), self.launched)

    def test_slots_zero_means_no_gate(self):
        self.d.inv.build["slots"] = 0
        self.task("a", "build", state="running", threads=1, meta=dict(kind="build", tree="/x/a"))
        self.task("c", "build", threads=1, meta=dict(kind="build", tree="/x/c"))
        self.d.schedule()
        self.assertEqual(self.launched, [("c", "build", "desktop")])


# ------------------------------------------------------------------ old trees drain


class Stub:
    prune_trees = Daemon.prune_trees
    _remove_tree = Daemon._remove_tree
    _janitor_busy = Daemon._janitor_busy
    slots_on = Daemon.slots_on

    def __init__(self, cache, slots):
        self.paths = types.SimpleNamespace(cache=cache)
        self.inv = types.SimpleNamespace(build=dict(keep_trees=3, slots=slots, janitor_gap_s=100,
                                                    janitor_io_full_max=50, janitor_defer_on_builds=False))
        self.store = types.SimpleNamespace(q=lambda *a: [])
        self.events = types.SimpleNamespace(emit=lambda *a, **k: None)
        self.logs, self.now = [], 1000.0

    def log(self, text):
        self.logs.append(text)

    def clock(self):
        return self.now

    def settle(self):
        for rm in self._tree_removers.values():
            rm.wait(timeout=60)


def test_old_trees_all_drain_one_per_paced_tick_with_slots_on(fx, monkeypatch):
    monkeypatch.setenv("LABD_SUBVOL_RM", "delete")
    psi = fx.base / "psi"
    psi.write_text("full avg10=0.00 avg60=0.00 avg300=0.00 total=0\n")
    monkeypatch.setenv("LABD_PSI_IO", str(psi))
    trees = fx.base / "trees"
    old = []
    for i in range(3):   # no more than keep_trees: with slots on they all go anyway
        tree = trees / f"{i:016x}"
        tree.mkdir(parents=True)
        subprocess.run(["btrfs", "subvolume", "create", str(tree / "target")], check=True, capture_output=True)
        os.utime(tree, (1_000_000 + i, 1_000_000 + i))
        old.append(tree)
    trash = trees / ".trash-feed-1"
    (trash / "src").mkdir(parents=True)
    daemon = Stub(fx.base, slots=4)
    gone = []
    for _ in range(5):
        daemon.prune_trees(paced=True)
        daemon.settle()
        gone.append([t.name for t in [trash] + old if not t.exists()])
        before = len(daemon.logs)
        daemon.prune_trees(paced=True)       # within janitor_gap_s of that delete: nothing more goes
        daemon.settle()
        assert [t.name for t in [trash] + old if not t.exists()] == gone[-1]
        if len(gone[-1]) < 4:
            assert "last delete" in daemon.logs[-1] and len(daemon.logs) == before + 1
        daemon.now += 101
    # Trash first, then the oldest tree, one per tick, until none is left (keep_trees does not count).
    names = [trash.name] + [t.name for t in old]
    assert gone == [names[:1], names[:2], names[:3], names[:4], names[:4]]


# ------------------------------------------------------------------ nightly sweep


def sweep_env(fx, build):
    psi = fx.base / "psi-sweep"
    psi.write_text("full avg10=0.00 avg60=0.00 avg300=0.00 total=0\n")
    return os.environ | dict(WRYSK_BUILD_ROOT=str(build), XDG_STATE_HOME=str(fx.base / "state"), WRYSK_SWEEP_IDLE="1",
                             SWEEP_DEFER_ON_BUILDS="0", SWEEP_DELETE_GAP="0", SWEEP_BUSY_WAIT="0",
                             WRYSK_PSI_IO=str(psi), WRYSK_BUILD_SLICE="none", LABD_SLOTS=str(fx.slots))


def test_sweep_prunes_stale_units_in_free_slots_and_skips_leased_ones(fx):
    build = fx.base / "build"
    (build / "targets").mkdir(parents=True)
    held, _ = ready_lease(fx, fx.c1, count=1)
    deps = held.path / "target" / "release" / "deps"
    (held.path / "target" / "release" / ".fingerprint").mkdir(parents=True)
    deps.mkdir(parents=True, exist_ok=True)
    stale = deps / "liba-0123456789abcdef.rlib"
    fresh = deps / "libnew-fedcba9876543210.rlib"
    stale.write_text("old")
    fresh.write_text("new")
    external = deps / "libexternal-1111111111111111.rlib"
    external.write_text("external")
    own = []
    for index in range(1, 4):
        path = deps / f"libb-{index:016x}.rlib"
        path.write_text("own")
        os.utime(path, (time.time() + index, time.time() + index))
        own.append(path)
    month_ago = stale.stat().st_mtime - 30 * 86400
    os.utime(stale, (month_ago, month_ago))
    os.utime(external, (month_ago, month_ago))
    done = run(SWEEP, env=sweep_env(fx, build))
    assert done.returncode == 0, done.stderr
    assert "skipped busy slot" in done.stdout and stale.exists()
    assert all(path.exists() for path in own)
    held.release()
    # Keep two of our three hashes (the default count is a knob; this test sets it).
    done = run(SWEEP, env={**sweep_env(fx, build), "WRYSK_BUILD_KEEP": "2"})
    assert done.returncode == 0, done.stderr
    assert not stale.exists() and fresh.exists() and (held.path / "target").is_dir()
    assert external.exists()
    assert not own[0].exists() and all(path.exists() for path in own[1:])
    # The sweep released the lease when it was done.
    assert run("flock", "-n", "-x", fx.slots / "0.lock", "true").returncode == 0


def test_sweep_never_deletes_a_slot_target_whose_checkout_is_missing(fx):
    build = fx.base / "build"
    (build / "targets").mkdir(parents=True)
    held, _ = ready_lease(fx, fx.c1, count=1)
    held.release()
    (held.path / ".git").unlink()
    done = run(SWEEP, env=sweep_env(fx, build))
    assert done.returncode == 0, done.stderr
    assert "left alone (build slot" in done.stdout and (held.path / "target").is_dir()

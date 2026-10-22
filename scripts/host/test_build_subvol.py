"""Subvolume targets on the build drive: seed-target.sh, remove-worktree.sh, the nightly sweep
and migrate-target-subvol.sh, on tiny fixtures.

    python3 -m pytest scripts/host/test_build_subvol.py

Fixtures live under /build/scratch-dyntest/build-subvol (btrfs, so subvolumes work; never /tmp,
which is RAM tmpfs). WRYSK_BUILD_ROOT points the scripts at a stand-in build root there. The
tests skip when that directory is not on btrfs.
"""

import os
from pathlib import Path
import shutil
import subprocess
import tempfile

import pytest

SCRIPTS = Path(__file__).resolve().parent.parent
SCRATCH = Path(os.environ.get("BUILD_SUBVOL_SCRATCH", "/build/scratch-dyntest/build-subvol"))


def on_btrfs(path):
    done = subprocess.run(["stat", "-f", "-c", "%T", str(path)], capture_output=True, text=True)
    return done.stdout.strip() == "btrfs"


def is_subvol(path):
    path = Path(path)
    return path.is_dir() and not path.is_symlink() and path.stat().st_ino == 256 and on_btrfs(path)


def run(*argv, env=None, check=True, cwd=None):
    done = subprocess.run([str(a) for a in argv], capture_output=True, text=True, env=env, cwd=cwd, timeout=120,
                          stdin=subprocess.DEVNULL)
    if check and done.returncode:
        raise AssertionError(f"{argv} failed ({done.returncode}):\n{done.stdout}\n{done.stderr}")
    return done


def git(repo, *args):
    return run("git", "-C", repo, *args).stdout.strip()


def destroy(path):
    """Delete a fixture, subvolumes first (deepest first)."""
    path = Path(path)
    if not path.exists():
        return
    subvols = [Path(root) for root, _, _ in os.walk(path) if Path(root) != path and is_subvol(root)]
    for sub in sorted(subvols, key=lambda p: len(p.parts), reverse=True):
        subprocess.run(["btrfs", "subvolume", "delete", str(sub)], capture_output=True)
    shutil.rmtree(path, ignore_errors=True)


@pytest.fixture
def fx():
    SCRATCH.mkdir(parents=True, exist_ok=True)
    if not on_btrfs(SCRATCH):
        pytest.skip(f"{SCRATCH} is not on btrfs")
    base = Path(tempfile.mkdtemp(dir=SCRATCH, prefix="t-"))
    build = base / "build"
    (build / "targets").mkdir(parents=True)
    repo = base / "proj"
    repo.mkdir()
    git(repo, "init", "-q", "-b", "main")
    git(repo, "config", "user.email", "t@example.invalid")
    git(repo, "config", "user.name", "t")
    (repo / "Cargo.toml").write_text("[workspace]\n")
    (repo / "src.rs").write_text("fn main() {}\n")
    git(repo, "add", "-A")
    git(repo, "commit", "-q", "-m", "init")
    env = os.environ | dict(WRYSK_BUILD_ROOT=str(build), XDG_STATE_HOME=str(base / "state"), WRYSK_SWEEP_IDLE="1",
                            WRYSK_MIGRATE_IDLE="1", SWEEP_DEFER_ON_BUILDS="0", SWEEP_DELETE_GAP="0",
                            SWEEP_BUSY_WAIT="0", WRYSK_PSI_IO=str(base / "psi"),
                            WRYSK_BUILD_SLICE="none")
    (base / "psi").write_text("some avg10=0.00 avg60=0.00 avg300=0.00 total=0\n"
                              "full avg10=0.00 avg60=0.00 avg300=0.00 total=0\n")
    ns = type("Fx", (), dict(base=base, build=build, repo=repo, env=env, home=build / "targets" / "proj"))
    try:
        yield ns
    finally:
        destroy(base)


def fill_target(target, owner):
    """A tiny cargo-like target: two profiles with deps, fingerprints and incremental sessions."""
    (target / ".wrysk-tree").write_text(f"{owner}\n")
    (target / ".rustc_info.json").write_text("{}\n")
    for profile in ("debug", "release"):
        for sub in ("deps", ".fingerprint/x-0123456789abcdef", "incremental/x-1/s-1", "examples", "build"):
            (target / profile / sub).mkdir(parents=True)
        (target / profile / "deps" / "libx-0123456789abcdef.rlib").write_bytes(b"rlib " + profile.encode() * 100)
        (target / profile / "incremental" / "x-1" / "s-1" / "query.bin").write_bytes(b"q" * 64)
        (target / profile / "examples" / "ex").write_bytes(b"e")


def main_target(fx, subvol=True):
    home = fx.home / "main"
    home.parent.mkdir(parents=True, exist_ok=True)
    if subvol:
        run("btrfs", "subvolume", "create", home)
    else:
        home.mkdir()
    fill_target(home, fx.repo)
    (fx.repo / "target").symlink_to(home)
    return home


def worktree(fx, name):
    path = fx.repo / ".claude" / "worktrees" / name
    git(fx.repo, "worktree", "add", "-q", "--detach", str(path))
    return path


def seed(fx, tree, *extra, check=True):
    return run(SCRIPTS / "seed-target.sh", tree, *extra, env=fx.env, check=check)


def test_seed_snapshots_a_subvolume_source(fx):
    main = main_target(fx)
    tree = worktree(fx, "wt")
    out = seed(fx, tree)
    dest = fx.home / "wt"
    assert "snapshot of" in out.stdout
    assert is_subvol(dest)
    assert (tree / "target").resolve() == dest
    assert (dest / ".wrysk-tree").read_text().strip() == str(tree)
    assert (main / ".wrysk-tree").read_text().strip() == str(fx.repo)
    # Everything comes along, incremental/ included: it shares the source's blocks.
    assert (dest / "debug" / "deps" / "libx-0123456789abcdef.rlib").read_bytes().startswith(b"rlib debug")
    assert (dest / "release" / "incremental" / "x-1" / "s-1" / "query.bin").exists()
    # Writable and independent of the source.
    (dest / "debug" / "deps" / "libx-0123456789abcdef.rlib").write_bytes(b"new")
    assert (main / "debug" / "deps" / "libx-0123456789abcdef.rlib").read_bytes().startswith(b"rlib debug")
    # A second run keeps the target; a target link that is not this tree's own is refused.
    assert "already has its own target" in seed(fx, tree).stdout
    other = worktree(fx, "other")
    (other / "target").symlink_to(dest)
    refused = seed(fx, other, check=False)
    assert refused.returncode == 1 and "already exists" in refused.stderr


def test_seed_profiles_drops_unlisted_profiles_from_the_snapshot(fx):
    main_target(fx)
    tree = worktree(fx, "wt")
    seed(fx, tree, "--profiles", "debug")
    dest = fx.home / "wt"
    assert (dest / "debug" / "deps").is_dir()
    assert not (dest / "release").exists()


def test_seed_from_a_plain_directory_is_a_reflink_copy_into_a_subvolume(fx):
    main_target(fx, subvol=False)
    tree = worktree(fx, "wt")
    out = seed(fx, tree)
    dest = fx.home / "wt"
    assert "reflink copy of" in out.stdout
    assert "migrate-target-subvol.sh" in out.stderr
    assert is_subvol(dest)
    assert (dest / "debug" / "deps" / "libx-0123456789abcdef.rlib").exists()
    assert not (dest / "debug" / "incremental").exists()
    assert not (dest / "debug" / "examples").exists()
    assert (dest / ".wrysk-tree").read_text().strip() == str(tree)


def test_seed_from_another_tree(fx):
    main_target(fx)
    first = worktree(fx, "first")
    seed(fx, first)
    (fx.home / "first" / "debug" / "deps" / "only-first").write_text("x")
    second = worktree(fx, "second")
    out = seed(fx, second, "--from", "first")
    assert f"snapshot of {fx.home / 'first'}" in out.stdout
    assert (fx.home / "second" / "debug" / "deps" / "only-first").exists()


@pytest.mark.parametrize("mode", ["delete", "rm"])
def test_remove_worktree_deletes_its_target(fx, mode):
    main_target(fx)
    tree = worktree(fx, "wt")
    seed(fx, tree)
    dest = fx.home / "wt"
    out = run(SCRIPTS / "remove-worktree.sh", tree, env=fx.env | dict(WRYSK_SUBVOL_RM=mode))
    assert not tree.exists()
    assert not dest.exists()
    assert (fx.home / "main" / "debug" / "deps" / "libx-0123456789abcdef.rlib").exists()
    if mode == "delete":
        assert "deleted subvolume" in out.stdout
    else:
        assert "user_subvol_rm_allowed" in out.stderr and "rm -rf" in out.stderr


def test_remove_worktree_keeps_target_when_git_refuses(fx):
    main_target(fx)
    tree = worktree(fx, "wt")
    seed(fx, tree)
    (tree / "src.rs").write_text("changed\n")
    done = run(SCRIPTS / "remove-worktree.sh", tree, env=fx.env, check=False)
    assert done.returncode != 0
    assert tree.exists() and is_subvol(fx.home / "wt")


def test_remove_worktree_leaves_a_foreign_target_alone(fx):
    main = main_target(fx)
    tree = worktree(fx, "wt")
    (tree / "target").symlink_to(main)
    run(SCRIPTS / "remove-worktree.sh", tree, env=fx.env)
    assert not tree.exists()
    assert is_subvol(main)


def orphan(fx, name, subvol=True):
    path = fx.home / name
    path.parent.mkdir(parents=True, exist_ok=True)
    if subvol:
        run("btrfs", "subvolume", "create", path)
    else:
        path.mkdir()
    fill_target(path, fx.base / "gone" / name)
    return path


def test_sweep_deletes_orphans_up_to_the_cap(fx):
    main = main_target(fx)
    a, b, c = orphan(fx, "a"), orphan(fx, "b"), orphan(fx, "c", subvol=False)
    out = run(SCRIPTS / "host" / "sweep-build-cache.sh", env=fx.env | dict(SWEEP_MAX_DELETES="2"))
    gone = [p for p in (a, b, c) if not p.exists()]
    assert len(gone) == 2, out.stdout
    assert "deferred to the next run: 1 target(s)" in out.stdout
    assert main.exists()
    out = run(SCRIPTS / "host" / "sweep-build-cache.sh", env=fx.env | dict(SWEEP_MAX_DELETES="2"))
    assert not any(p.exists() for p in (a, b, c)), out.stdout
    assert "deleted subvolume" in (fx.base / "state" / "build-sweep.log").read_text()


def test_sweep_defers_while_io_pressure_is_high(fx):
    main_target(fx)
    a = orphan(fx, "a")
    (fx.base / "psi").write_text("some avg10=90.00 avg60=90.00 avg300=90.00 total=1\n"
                                 "full avg10=85.00 avg60=85.00 avg300=80.00 total=1\n")
    out = run(SCRIPTS / "host" / "sweep-build-cache.sh", env=fx.env | dict(SWEEP_IO_FULL_MAX="50"))
    assert a.exists()
    assert "deferred to the next run" in out.stdout and "full avg60 85%" in out.stdout


def test_sweep_dry_run_deletes_nothing(fx):
    main_target(fx)
    a = orphan(fx, "a")
    out = run(SCRIPTS / "host" / "sweep-build-cache.sh", "--dry-run", env=fx.env)
    assert a.exists() and "would delete subvolume" in out.stdout


def test_migrate_converts_a_target_in_place(fx):
    main = main_target(fx, subvol=False)
    rlib = main / "debug" / "deps" / "libx-0123456789abcdef.rlib"
    os.utime(rlib, (1_600_000_000, 1_600_000_000))
    out = run(SCRIPTS / "host" / "migrate-target-subvol.sh", fx.repo, "--old", "keep", env=fx.env)
    assert is_subvol(main), out.stdout
    assert (fx.repo / "target").resolve() == main
    assert rlib.read_bytes().startswith(b"rlib debug")
    assert int(rlib.stat().st_mtime) == 1_600_000_000
    assert (main / ".wrysk-tree").read_text().strip() == str(fx.repo)
    asides = list(fx.home.glob("main.pre-subvol-*"))
    assert len(asides) == 1 and not is_subvol(asides[0])
    assert not (fx.home / "main.subvol-new").exists()
    again = run(SCRIPTS / "host" / "migrate-target-subvol.sh", fx.repo, env=fx.env, check=False)
    assert again.returncode == 1 and "already a subvolume" in again.stderr
    # A worktree seeded afterwards gets a snapshot.
    tree = worktree(fx, "wt")
    assert "snapshot of" in seed(fx, tree).stdout


def test_migrate_dry_run_changes_nothing(fx):
    main = main_target(fx, subvol=False)
    out = run(SCRIPTS / "host" / "migrate-target-subvol.sh", fx.repo, "--dry-run", env=fx.env)
    assert "would create subvolume" in out.stdout
    assert not is_subvol(main) and not (fx.home / "main.subvol-new").exists()


def test_seed_runs_inside_the_build_slice_when_it_exists(fx):
    state = subprocess.run(["systemctl", "--user", "show", "-p", "LoadState", "--value", "background-build.slice"],
                           capture_output=True, text=True).stdout.strip()
    if state != "loaded":
        pytest.skip("background-build.slice is not loaded")
    main_target(fx)
    tree = worktree(fx, "wt")
    env = {k: v for k, v in fx.env.items() if k != "WRYSK_BUILD_SLICE"}
    out = run(SCRIPTS / "seed-target.sh", tree, env=env)
    assert "snapshot of" in out.stdout and "not available" not in out.stderr

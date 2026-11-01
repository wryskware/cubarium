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
import sys
import tempfile
import time

import pytest

SCRIPTS = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(SCRIPTS / "lab"))
from labkit import build_cache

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


def cache_unit(target, profile, name, key, stamp, package=None, library=False):
    """All the entries in one Cargo hash, dated independently of the test's wall clock."""
    package = package or name
    paths = [target / profile / "deps" / f"{'lib' if library else ''}{name}-{key}.{'rlib' if library else 'd'}",
             target / profile / ".fingerprint" / f"{package}-{key}" / "stamp",
             target / profile / "build" / f"{package}-{key}" / "out" / "built"]
    for path in paths:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(b"unit")
        os.utime(path, (stamp, stamp))
    return paths


@pytest.mark.parametrize("keep", [1, 2, 3])
def test_owned_units_keep_newest_hashes_whole_and_preserve_external(tmp_path, monkeypatch, keep):
    monkeypatch.setenv("WRYSK_BUILD_KEEP", str(keep))
    target = tmp_path / "target"
    ours = {"our_test", "our-pkg"}
    entries = {}
    for profile in ("debug", "release", "x86_64-unknown-linux-gnu/debug"):
        for name in ("our_test", "external"):
            for index in range(1, 4):
                key = f"{index + (10 if name == 'external' else 0):016x}"
                paths = cache_unit(target, profile, name, key, index * 10,
                                   package="our-pkg" if name == "our_test" else name,
                                   library=name == "external")
                # The first hash is newest only by its fingerprint file.
                stamp = 40 if index == 1 else index * 10
                os.utime(paths[1], (stamp, stamp))
                entries[profile, name, index] = paths
    build_cache.prune(target, ours)
    newest = [1, 3, 2][:keep]
    for (_, name, index), paths in entries.items():
        retained = name == "external" or index in newest
        assert all(path.exists() == retained for path in paths)
        if not retained:
            assert not paths[1].parent.exists()
            assert not paths[2].parent.parent.exists()


def test_owned_incremental_package_names_and_build_scripts(tmp_path):
    target = tmp_path / "target"
    paths = {}
    for name in ("our_test", "our_pkg", "build_script_build", "external"):
        for index in range(1, 4):
            path = target / "debug" / "incremental" / f"{name}-{index}abcdef" / "s-session" / "query.bin"
            path.parent.mkdir(parents=True)
            path.write_bytes(b"query")
            os.utime(path, (index * 10, index * 10))
            paths[name, index] = path
    package_units = [cache_unit(target, "debug", "our-pkg", f"{i:016x}", i * 10) for i in range(1, 4)]
    result = build_cache.prune(target, {"our_test", "our-pkg", "build-script-build"}, keep=2)
    # Cargo builds incrementally for local packages only, so an incremental dir named for no
    # workspace target is an orphan (a renamed test, an old path dependency): all of it goes.
    assert result["units"] == 7
    assert result["bytes"] == 6 * len(b"query") + 3 * len(b"unit")
    for (name, index), path in paths.items():
        assert path.exists() == (name != "external" and index > 1)
        if name == "external" or index == 1:
            assert not path.parent.parent.exists()
    for index, unit_paths in enumerate(package_units, start=1):
        assert all(path.exists() == (index > 1) for path in unit_paths)


def test_owned_age_rules_and_dry_run_never_touch_external(tmp_path):
    target = tmp_path / "target"
    own = cache_unit(target, "debug", "ours", "0000000000000001", 10)
    external = cache_unit(target, "debug", "external", "0000000000000002", 10, library=True)
    for name in ("ours", "external"):
        path = target / "debug" / "incremental" / f"{name}-abc" / "query.bin"
        path.parent.mkdir(parents=True)
        path.write_bytes(b"q")
        os.utime(path, (10, 10))
    plan = build_cache.prune(target, {"ours"}, dry_run=True, artifact_cutoff=20, incremental_cutoff=20)
    assert all(path.exists() for path in own + external)
    assert (target / "debug/incremental/ours-abc/query.bin").exists()
    removed = build_cache.prune(target, {"ours"}, artifact_cutoff=20, incremental_cutoff=20)
    assert removed == plan
    assert not any(path.exists() for path in own)
    assert all(path.exists() for path in external)
    assert not (target / "debug/incremental/ours-abc").exists()
    # External libraries stay; an incremental dir is never an external crate's (orphans go).
    assert not (target / "debug/incremental/external-abc").exists()


def test_workspace_names_include_packages_and_every_target_kind(tmp_path):
    (tmp_path / "Cargo.toml").write_text('''[package]
name = "our-pkg"
version = "0.1.0"
edition = "2021"
[lib]
name = "our_lib"
[[bin]]
name = "our-bin"
[[test]]
name = "our-test"
[[example]]
name = "our-example"
[[bench]]
name = "our-bench"
''')
    for file in ("src/lib.rs", "src/bin/our-bin.rs", "tests/our-test.rs", "examples/our-example.rs",
                 "benches/our-bench.rs", "build.rs"):
        path = tmp_path / file
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("fn main() {}\n")
    assert build_cache.workspace_names(tmp_path) == {
        "our_pkg", "our_lib", "our_bin", "our_test", "our_example", "our_bench", "build_script_build"}


@pytest.mark.parametrize("linked", [False, True])
@pytest.mark.parametrize("dry", [False, True])
def test_sweep_latest_owned_units_in_main_and_worktree_targets(fx, linked, dry):
    (fx.repo / "Cargo.toml").write_text('[package]\nname = "our-pkg"\nversion = "0.1.0"\n'
                                       '[lib]\nname = "our_test"\npath = "src.rs"\n')
    git(fx.repo, "add", "Cargo.toml")
    git(fx.repo, "commit", "-q", "-m", "own package")
    target = main_target(fx, subvol=False)
    if linked:
        owner = worktree(fx, "latest")
        target = fx.home / "latest"
        target.mkdir()
        (target / ".wrysk-tree").write_text(f"{owner}\n")
        (owner / "target").symlink_to(target)
    entries = {}
    now = time.time()
    for name in ("our_test", "external"):
        for index in range(1, 4):
            key = f"{index + (10 if name == 'external' else 0):016x}"
            entries[name, index] = cache_unit(
                target, "debug", name, key, now + index if name == "our_test" else now - 30 * 86400,
                package="our-pkg" if name == "our_test" else name, library=name == "external")
    sweep(fx, *(["--dry-run"] if dry else []), SWEEP_MERGED="0", WRYSK_BUILD_KEEP="2")
    for (name, index), paths in entries.items():
        assert all(path.exists() == (dry or name == "external" or index > 1) for path in paths)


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


# ---------------------------------------------------------------- the sweep's merged-worktree pass
# Rule (sweep-build-cache.sh header): a linked worktree on a branch is removed when its tip is an
# ancestor of main, it is clean, has no .keep-worktree, has been idle SWEEP_MERGED_MIN_AGE hours
# (24 by default) and holds no ignored content but caches. The branch itself stays.

HOUR = 3600


def commit_at(tree, name, age_h):
    """Commit a new file in <tree>, dated <age_h> hours ago."""
    when = f"@{int(time.time() - age_h * HOUR)} +0000"
    (Path(tree) / f"{name}.txt").write_text(f"{name}\n")
    env = os.environ | dict(GIT_AUTHOR_DATE=when, GIT_COMMITTER_DATE=when)
    run("git", "-C", tree, "add", f"{name}.txt", env=env)
    run("git", "-C", tree, "commit", "-q", "-m", name, env=env)


def age_gitdir(tree, age_h):
    """Backdate the tree's own HEAD and index, as if git last touched it <age_h> hours ago."""
    gitdir = Path(git(tree, "rev-parse", "--absolute-git-dir"))
    stamp = time.time() - age_h * HOUR
    for name in ("HEAD", "index"):
        if (gitdir / name).exists():
            os.utime(gitdir / name, (stamp, stamp))


def branch_tree(fx, name, age_h=48, merged=True):
    """A seeded worktree on branch <name> with one commit <age_h> hours old, merged into main or not."""
    if not (fx.home / "main").exists():
        main_target(fx)
        exclude = fx.repo / ".git" / "info" / "exclude"
        exclude.parent.mkdir(parents=True, exist_ok=True)
        with exclude.open("a") as f:
            f.write("/target\n__pycache__/\n/opencode.json\n/runs/\n/notes.local\n")
    path = fx.repo / ".claude" / "worktrees" / name
    git(fx.repo, "worktree", "add", "-q", "-b", name, str(path))
    seed(fx, path)
    commit_at(path, name, age_h)
    if merged:
        git(fx.repo, "merge", "-q", "--no-ff", "-m", f"merge {name}", name)
    age_gitdir(path, age_h)
    return path


def sweep(fx, *args, **env):
    return run(SCRIPTS / "host" / "sweep-build-cache.sh", *args, env=fx.env | env)


def branch_exists(fx, name):
    return run("git", "-C", fx.repo, "rev-parse", "--verify", "-q", f"refs/heads/{name}", check=False).returncode == 0


def test_sweep_removes_a_merged_clean_idle_worktree_and_keeps_its_branch(fx):
    tree = branch_tree(fx, "done")
    # Caches may go with the tree.
    (tree / "scripts" / "__pycache__").mkdir(parents=True)
    (tree / "scripts" / "__pycache__" / "x.pyc").write_bytes(b"pyc")
    (tree / "opencode.json").write_text("{}\n")
    age_gitdir(tree, 48)
    out = sweep(fx)
    assert not tree.exists(), out.stdout
    assert not (fx.home / "done").exists()          # its target went too
    assert (fx.home / "main").exists()
    assert branch_exists(fx, "done")
    assert "done" not in git(fx.repo, "worktree", "list")
    assert str(tree) in (fx.base / "state" / "build-sweep.log").read_text()


@pytest.mark.parametrize("case", ["unmerged", "dirty", "untracked", "keep", "young", "runs", "other-ignored"])
def test_sweep_keeps_a_worktree_that_fails_one_rule(fx, case):
    young = case == "young"
    tree = branch_tree(fx, case, age_h=1 if young else 48, merged=case != "unmerged")
    if young:
        age_gitdir(tree, 48)   # only the tip is young
    if case == "dirty":
        (tree / "src.rs").write_text("changed\n")
    elif case == "untracked":
        (tree / "scratch.txt").write_text("x\n")
    elif case == "keep":
        (tree / ".keep-worktree").touch()
    elif case == "runs":
        (tree / "runs" / "study").mkdir(parents=True)
        (tree / "runs" / "study" / "census.csv").write_text("t,n\n0,1\n")
    elif case == "other-ignored":
        (tree / "notes.local").write_text("x\n")
    out = sweep(fx)
    assert tree.exists(), out.stdout
    assert (fx.home / case).exists()
    if case == "runs":
        assert "runs/" in out.stdout
    if case == "keep":
        assert ".keep-worktree" in out.stdout


def test_sweep_keeps_a_fresh_worktree_on_an_old_merged_tip(fx):
    old = branch_tree(fx, "old")
    path = fx.repo / ".claude" / "worktrees" / "fresh"
    git(fx.repo, "worktree", "add", "-q", "-b", "fresh", str(path), "old")   # tip 48 h old, tree new
    out = sweep(fx)
    assert path.exists(), out.stdout
    assert not old.exists(), out.stdout


def test_sweep_merged_min_age_is_a_knob(fx):
    tree = branch_tree(fx, "done", age_h=5)
    sweep(fx)
    assert tree.exists()
    sweep(fx, SWEEP_MERGED_MIN_AGE="4")
    assert not tree.exists()


def test_sweep_merged_pass_can_be_turned_off(fx):
    tree = branch_tree(fx, "done")
    sweep(fx, SWEEP_MERGED="0")
    assert tree.exists()


def test_sweep_merged_pass_ignores_detached_trees(fx):
    branch_tree(fx, "done")
    detached = worktree(fx, "loose")
    age_gitdir(detached, 48)
    sweep(fx)
    assert detached.exists()


def test_sweep_dry_run_lists_merged_worktrees_and_removes_nothing(fx):
    tree = branch_tree(fx, "done")
    out = sweep(fx, "--dry-run")
    assert tree.exists() and (fx.home / "done").exists()
    assert f"would remove worktree {tree} (branch merged, clean, idle " in out.stdout


def test_sweep_merged_removals_share_the_delete_cap(fx):
    a, b = branch_tree(fx, "a"), branch_tree(fx, "b")
    gone_target = orphan(fx, "gone")
    sweep(fx, SWEEP_MAX_DELETES="2")
    left = [p for p in (a, b, gone_target) if p.exists()]
    assert len(left) == 1
    sweep(fx, SWEEP_MAX_DELETES="2")
    assert not any(p.exists() for p in (a, b, gone_target))
    assert branch_exists(fx, "a") and branch_exists(fx, "b")

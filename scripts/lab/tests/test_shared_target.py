"""The host's shared target (snaprun.py, "the host's shared target"): remote cargo-test and tree jobs
build every commit's tree into one --target-dir, where cargo names a workspace crate's units by its
path relative to the workspace root and judges them fresh by mtimes alone. A tree unpacked from
`git archive` carries its commit's time on every file, so a newer commit was handed an older tree's
rlibs and test binaries (1207-230351-weather-timing-fauna-vox-99bb).

Fixtures go under /build/scratch-dyntest/labd-shared-target (never /tmp, which is RAM); each test
removes its own. The cargo test skips when cargo is absent.

    cd scripts/lab && python -m pytest tests/test_shared_target.py
"""

import fcntl
import os
from pathlib import Path
import select
import shutil
import subprocess
import sys
import tempfile
import time

import pytest

from labkit import snaprun

SCRATCH = Path(os.environ.get("LABD_SHARED_TARGET_SCRATCH", "/build/scratch-dyntest/labd-shared-target"))
SNAPRUN = Path(snaprun.__file__)


@pytest.fixture
def scratch():
    SCRATCH.mkdir(parents=True, exist_ok=True)
    path = Path(tempfile.mkdtemp(dir=SCRATCH))
    yield path
    shutil.rmtree(path, ignore_errors=True)


def git(repo, *args, env=None):
    done = subprocess.run(["git", "-C", str(repo), *args], capture_output=True, text=True, timeout=60,
                          stdin=subprocess.DEVNULL, env=env)
    assert done.returncode == 0, done.stderr
    return done.stdout.strip()


def commit(repo, files, date):
    """Commit `files` dated `date` (git archive stamps every file with the commit's time)."""
    for name, text in files.items():
        (repo / name).parent.mkdir(parents=True, exist_ok=True)
        (repo / name).write_text(text)
    env = os.environ | dict(GIT_AUTHOR_DATE=date, GIT_COMMITTER_DATE=date, GIT_AUTHOR_NAME="t",
                            GIT_AUTHOR_EMAIL="t@t", GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@t")
    git(repo, "add", "-A")
    git(repo, "commit", "-q", "-m", date, env=env)
    sha = git(repo, "rev-parse", "HEAD")
    tar = repo.parent / f"{sha}.tar"
    git(repo, "archive", "--format=tar", "-o", str(tar), sha)
    return sha, tar


def write_tree(root, files, mtime_s):
    for name, text in files.items():
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
        os.utime(path, (mtime_s, mtime_s))
    return root


# ----------------------------------------------------------------- the freshness law, without cargo

def test_present_tree_orders_mtimes_against_every_earlier_build(scratch):
    """Cargo's law: a unit is reused iff none of its sources is newer than its build. After presenting
    tree B, a file whose content B shares with the tree built before must read as no newer than that
    build (kept warm), and a file B changed must read as newer than it (rebuilt)."""
    target = scratch / "target"
    target.mkdir()
    old = time.time() - 86400   # git archive's commit time: older than any build here
    a = write_tree(scratch / "a", {"lib/src/lib.rs": "fn one() {}", "app/src/main.rs": "fn main() {}",
                                   "gone.rs": "x"}, old)
    b = write_tree(scratch / "b", {"lib/src/lib.rs": "fn two() {}", "app/src/main.rs": "fn main() {}",
                                   "new.rs": "y"}, old)

    snaprun.present_tree(target, a)
    built = time.time_ns() + 1          # a build of tree A starts after A was presented
    kept, stamped = snaprun.present_tree(target, b)

    mtime = lambda tree, name: (tree / name).stat().st_mtime_ns
    assert mtime(b, "lib/src/lib.rs") > built           # changed since A's build: cargo rebuilds it
    assert mtime(b, "new.rs") > built                   # never presented: treated as changed
    assert mtime(b, "app/src/main.rs") < built          # identical: A's build of it is reused
    assert (kept, stamped) == (1, 2)

    # A path B lacks leaves the record: a tree that brings it back (even with A's content) gets it
    # stamped, since units built from B never saw it.
    again = write_tree(scratch / "c", {"gone.rs": "x"}, old)
    snaprun.present_tree(target, again)
    assert mtime(again, "gone.rs") > built


def test_returning_tree_rebuilds_after_another_tree_built(scratch):
    """A -> B -> A: B's build is newer than A's first presentation, so A's files that differ from B's
    must again read newer than B's build."""
    target = scratch / "target"
    target.mkdir()
    old = time.time() - 86400
    a = write_tree(scratch / "a", {"lib.rs": "one"}, old)
    b = write_tree(scratch / "b", {"lib.rs": "two"}, old)
    snaprun.present_tree(target, a)
    snaprun.present_tree(target, b)
    built_b = time.time_ns() + 1
    snaprun.present_tree(target, a)
    assert (a / "lib.rs").stat().st_mtime_ns > built_b


# ----------------------------------------------------------------- one tree at a time

def read_until(stream, needle, timeout_s):
    """Lines of `stream` up to one containing `needle`, within timeout_s (else what came)."""
    seen, deadline = [], time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        ready, _, _ = select.select([stream], [], [], max(0.0, deadline - time.monotonic()))
        if not ready:
            break
        line = stream.readline()
        if not line:
            break
        seen.append(line)
        if needle in line:
            break
    return "".join(seen)


def test_a_job_waits_for_the_target_and_its_command_holds_it(scratch):
    """While other jobs hold every shared target of the host, a job of another tree neither touches
    its tree's mtimes nor runs; once it runs, its command holds the target (a test process outliving
    snaprun keeps other trees out)."""
    repo = scratch / "repo"
    repo.mkdir()
    git(repo, "init", "-q")
    sha, tar = commit(repo, {"lib.rs": "one"}, "2026-01-01T00:00:00")
    target = scratch / "target"
    holders = []
    for each in snaprun.shared_targets(target):
        each.mkdir()
        holders.append(open(each / snaprun.HOLD_LOCK, "a"))
        fcntl.flock(holders[-1], fcntl.LOCK_EX)
    assert len(holders) == 2, "the default is two shared targets a host"
    probe = ("import fcntl, sys\n"
             f"s = open({str(target / snaprun.HOLD_LOCK)!r}, 'a')\n"
             "try:\n    fcntl.flock(s, fcntl.LOCK_EX | fcntl.LOCK_NB)\nexcept BlockingIOError:\n"
             "    print('held by the job')\nelse:\n    print('NOT HELD')\n")
    job = subprocess.Popen([sys.executable, str(SNAPRUN), "--commit", sha, "--trees", str(scratch / "trees"),
                            "--source-tar", str(tar), "--profile", "debug", "--out", str(scratch / "out"),
                            "--target-dir", str(target), "--", sys.executable, "-c", probe],
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, stdin=subprocess.DEVNULL)
    try:
        said = read_until(job.stderr, "waiting for a shared target", 60)
        assert "waiting for a shared target" in said, said
        assert job.poll() is None
        tree = snaprun.checkout_path(target)
        assert not tree.exists()                                          # untouched while waiting
        assert not any((each / snaprun.SOURCES).exists() for each in snaprun.shared_targets(target))
    finally:
        for holder in holders:   # both free at once: the job takes the first, `target`
            holder.close()
    stdout, stderr = job.communicate(timeout=60)
    assert job.returncode == 0, stderr
    assert stdout.strip() == "held by the job"
    assert (tree / "lib.rs").stat().st_mtime > time.time() - 600            # presented once it held


def test_a_job_takes_the_next_shared_target_while_the_first_is_held(scratch):
    """A long job holding the host's first shared target does not stop another tree's job: it takes
    the second at once, its command holds that one, its tree's target link points at it, and only
    that target records the tree."""
    repo = scratch / "repo"
    repo.mkdir()
    git(repo, "init", "-q")
    sha, tar = commit(repo, {"lib.rs": "one"}, "2026-01-01T00:00:00")
    target = scratch / "target"
    first, second = snaprun.shared_targets(target)
    first.mkdir()
    holder = open(first / snaprun.HOLD_LOCK, "a")
    fcntl.flock(holder, fcntl.LOCK_EX)
    probe = ("import fcntl, os\n"
             f"s = open({str(second / snaprun.HOLD_LOCK)!r}, 'a')\n"
             "try:\n    fcntl.flock(s, fcntl.LOCK_EX | fcntl.LOCK_NB)\nexcept BlockingIOError:\n"
             "    print('held by the job', os.environ['CARGO_TARGET_DIR'])\nelse:\n    print('NOT HELD')\n")
    try:
        done = subprocess.run([sys.executable, str(SNAPRUN), "--commit", sha, "--trees", str(scratch / "trees"),
                               "--source-tar", str(tar), "--profile", "debug", "--out", str(scratch / "out"),
                               "--target-dir", str(target), "--link-target", "--", sys.executable, "-c", probe],
                              capture_output=True, text=True, stdin=subprocess.DEVNULL, timeout=60)
    finally:
        holder.close()
    assert done.returncode == 0, done.stderr
    assert "waiting" not in done.stderr, done.stderr
    assert done.stdout.split() == ["held", "by", "the", "job", str(second.resolve())]
    tree = snaprun.checkout_path(second)   # the held target's own checkout
    assert (tree / "target").resolve() == second.resolve()
    assert (second / snaprun.SOURCES).exists() and not (first / snaprun.SOURCES).exists()


def test_a_tree_link_follows_the_target_its_job_holds(scratch):
    """A tree whose earlier job linked target/ to another shared target is re-linked to this one."""
    tree, first, second = scratch / "tree", scratch / "target", scratch / "target-2"
    tree.mkdir()
    snaprun.link_target(tree, first)
    snaprun.link_target(tree, second)
    assert (tree / "target").resolve() == second.resolve()


# ----------------------------------------------------------------- the real thing, with cargo

CRATES = {
    "Cargo.toml": '[workspace]\nmembers = ["a", "b"]\nresolver = "2"\n',
    "a/Cargo.toml": '[package]\nname = "a"\nversion = "0.1.0"\nedition = "2021"\n',
    "b/Cargo.toml": '[package]\nname = "b"\nversion = "0.1.0"\nedition = "2021"\n'
                    '[dependencies]\na = { path = "../a" }\n',
    "b/src/main.rs": 'fn main() { println!("{}", a::value()); }\n',
}


@pytest.mark.skipif(shutil.which("cargo") is None, reason="cargo is not installed")
def test_two_commits_in_one_shared_target_each_run_their_own_code(scratch):
    """The failure itself, small: commit 1 builds in the shared target, then commit 2 (an older commit
    time than that build, as every archive is) must run its own crate `a`, not commit 1's; and a commit
    changing only `b` must reuse `a`."""
    repo = scratch / "repo"
    repo.mkdir()
    git(repo, "init", "-q")
    one, one_tar = commit(repo, CRATES | {"a/src/lib.rs": "pub fn value() -> u32 { 1 }\n"},
                          "2026-01-01T00:00:00")
    two, two_tar = commit(repo, {"a/src/lib.rs": "pub fn value() -> u32 { 2 }\n"}, "2026-01-01T00:10:00")
    three, three_tar = commit(repo, {"b/src/main.rs": 'fn main() { println!("b{}", a::value()); }\n'},
                              "2026-01-01T00:20:00")
    env = os.environ | {"CARGO_BUILD_JOBS": "4", "CARGO_TERM_COLOR": "never"}

    def job(sha, tar):
        done = subprocess.run([sys.executable, str(SNAPRUN), "--commit", sha, "--trees", str(scratch / "trees"),
                               "--source-tar", str(tar), "--profile", "debug", "--out", str(scratch / "out" / sha),
                               "--target-dir", str(scratch / "target"), "--",
                               "cargo", "run", "-v", "--offline", "-p", "b"],
                              capture_output=True, text=True, timeout=200, env=env, stdin=subprocess.DEVNULL)
        assert done.returncode == 0, done.stderr[-2000:]
        return done.stdout.strip(), done.stderr

    assert job(one, one_tar)[0] == "1"
    assert job(two, two_tar)[0] == "2"           # main: "1", commit one's rlib reused as fresh
    out, err = job(three, three_tar)
    assert out == "b2"
    assert "Compiling b " in err and "Compiling a " not in err, err[-2000:]   # warm: only b rebuilt
    assert job(one, one_tar)[0] == "1"           # back to an older tree: a rebuilt again

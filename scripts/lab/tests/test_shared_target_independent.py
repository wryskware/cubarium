"""Independent checks of the host's shared cargo target (LABD-STALE), written from the requirement:

1. a job never builds against units made from other source content than its own tree's, in any
   order of trees (older-dated after newer, alternating, a tree returning);
2. warm builds stay warm: crates identical to the tree last presented are not rebuilt, a changed
   crate and its dependants are;
3. one job at a time builds and runs out of a shared target; a second waits without touching the
   target or its tree's mtimes, and proceeds when the first ends, also when the first is killed;
4. a missing or unreadable record of the last tree rebuilds everything;
5. (LABD-CHECKOUT) every job in a shared target runs from that target's one checkout,
   <root>/checkouts/<target>, so a reused binary's compile-time CARGO_MANIFEST_DIR names a live tree
   holding the current commit's files.

Every job runs snaprun.py as a remote cargo-test does (--source-tar, --trees, --target-dir). The
trees are tar files whose members all carry one date, as `git archive` stamps the commit time.
The toy program prints a tag from each crate, so which source a binary was built from is read off
its output, not inferred. Fixtures go under LABD_SHARED_TARGET_INDEP_SCRATCH (default
/build/scratch-dyntest/labd-shared-target-indep; never /tmp); each test removes its own. The cargo
tests skip when cargo is absent. LABD_SNAPRUN_UNDER_TEST runs them against another snaprun.py.

    cd scripts/lab && python -m pytest tests/test_shared_target_independent.py
"""

import fcntl
import hashlib
import io
import json
import os
from pathlib import Path
import re
import select
import shutil
import signal
import subprocess
import sys
import tarfile
import tempfile
import time
import unittest

HERE = Path(__file__).resolve().parent
SNAPRUN = Path(os.environ.get("LABD_SNAPRUN_UNDER_TEST", HERE.parent / "labkit" / "snaprun.py"))
SCRATCH = Path(os.environ.get("LABD_SHARED_TARGET_INDEP_SCRATCH", "/build/scratch-dyntest/labd-shared-target-indep"))
RECORD = ".labd-sources.json"   # scripts/lab/README.md "Remote disk": the tree last presented
LOCK = ".labd-hold.lock"        # held by the job (and its command) that uses the target
DAY = 86400
JOB_TIMEOUT_S = 120


def sha_of(label):
    return hashlib.sha1(label.encode()).hexdigest()


def write_tar(path, files, mtime_s):
    """A source archive whose every member carries `mtime_s`, as `git archive` gives a commit."""
    with tarfile.open(path, "w") as tar:
        dirs = sorted({str(p) for name in files for p in Path(name).parents if str(p) != "."})
        for name in dirs:
            info = tarfile.TarInfo(name)
            info.type, info.mode, info.mtime = tarfile.DIRTYPE, 0o755, mtime_s
            tar.addfile(info)
        for name, text in files.items():
            data = text.encode()
            info = tarfile.TarInfo(name)
            info.size, info.mode, info.mtime = len(data), 0o644, mtime_s
            tar.addfile(info, io.BytesIO(data))
    return path


def read_until(stream, needle, timeout_s):
    """Text read from `stream` until it contains `needle`, EOF, or timeout_s (bounded)."""
    fd, text, deadline = stream.fileno(), "", time.monotonic() + timeout_s
    while needle not in text:
        left = deadline - time.monotonic()
        if left <= 0 or not select.select([fd], [], [], left)[0]:
            break
        chunk = os.read(fd, 65536)
        if not chunk:
            break
        text += chunk.decode(errors="replace")
    return text


def target_state(target):
    """{relative path: (mtime_ns, size)} of every file under the target."""
    state = {}
    for root, _, files in os.walk(target):
        for name in files:
            path = Path(root, name)
            stat = path.lstat()
            state[str(path.relative_to(target))] = (stat.st_mtime_ns, stat.st_size)
    return state


class Scratch(unittest.TestCase):
    def setUp(self):
        SCRATCH.mkdir(parents=True, exist_ok=True)
        self.root = Path(tempfile.mkdtemp(dir=SCRATCH))
        self.addCleanup(shutil.rmtree, self.root, ignore_errors=True)
        self.target = self.root / "target"
        self.trees = self.root / "trees"

    def tree(self, label, files, mtime_s):
        sha = sha_of(label)
        return sha, write_tar(self.root / f"{label}.tar", files, mtime_s)

    def job_argv(self, sha, tar, command):
        return [sys.executable, str(SNAPRUN), "--commit", sha, "--trees", str(self.trees),
                "--source-tar", str(tar), "--profile", "debug", "--out", str(self.root / "out" / sha[:16]),
                "--target-dir", str(self.target), "--", *command]

    def checkout(self):
        return self.root / "checkouts" / "target"

    def tree_mtimes(self, sha=None):
        """The mtimes of the first shared target's checkout (`sha`: what it should hold, unchecked)."""
        tree = self.checkout()
        return {str(p.relative_to(tree)): p.stat().st_mtime_ns
                for p in tree.rglob("*") if p.is_file() and "target" not in p.relative_to(tree).parts}


# ----------------------------------------------------------------- real cargo, a toy workspace

def workspace(base, side):
    """app depends on base and side; side is independent of base. The binary prints both tags."""
    return {
        "Cargo.toml": '[workspace]\nmembers = ["base", "side", "app"]\nresolver = "2"\n',
        "base/Cargo.toml": '[package]\nname = "base"\nversion = "0.1.0"\nedition = "2021"\n',
        "base/src/lib.rs": f'pub fn tag() -> &\'static str {{ "{base}" }}\n',
        "side/Cargo.toml": '[package]\nname = "side"\nversion = "0.1.0"\nedition = "2021"\n',
        "side/src/lib.rs": f'pub fn tag() -> &\'static str {{ "{side}" }}\n',
        "app/Cargo.toml": '[package]\nname = "app"\nversion = "0.1.0"\nedition = "2021"\n'
                          '[dependencies]\nbase = { path = "../base" }\nside = { path = "../side" }\n',
        "app/src/main.rs": 'fn main() { println!("{} {}", base::tag(), side::tag()); }\n',
    }


@unittest.skipIf(shutil.which("cargo") is None, "cargo is not installed")
class CargoInSharedTarget(Scratch):
    def run_app(self, sha, tar):
        """Run the job; returns (what the program printed, crates compiled, crates fresh)."""
        env = os.environ | {"CARGO_BUILD_JOBS": "4", "CARGO_TERM_COLOR": "never"}
        done = subprocess.run(self.job_argv(sha, tar, ["cargo", "run", "-v", "--offline", "-p", "app"]),
                              capture_output=True, text=True, timeout=JOB_TIMEOUT_S, env=env,
                              stdin=subprocess.DEVNULL)
        self.assertEqual(done.returncode, 0, done.stderr[-3000:])
        compiled = set(re.findall(r"^\s*Compiling (\w+) v", done.stderr, re.M))
        fresh = set(re.findall(r"^\s*Fresh (\w+) v", done.stderr, re.M))
        return done.stdout.strip(), compiled, fresh

    def test_older_dated_commit_after_a_newer_build_runs_its_own_code(self):
        """The reported failure: a commit whose archive is dated before another tree's build must not
        be handed that tree's units (main's snaprun prints "base-new" here)."""
        now = time.time()
        new = self.tree("new", workspace("base-new", "side-1"), now - DAY)
        old = self.tree("old", workspace("base-old", "side-1"), now - 365 * DAY)
        self.assertEqual(self.run_app(*new)[0], "base-new side-1")
        self.assertEqual(self.run_app(*old)[0], "base-old side-1")

    def test_alternating_trees_run_their_own_code_and_rebuild_only_what_changed(self):
        now = time.time()
        a = self.tree("a", workspace("base-a", "side-1"), now - 10 * DAY)
        b = self.tree("b", workspace("base-b", "side-1"), now - 400 * DAY)   # older than a
        c = self.tree("c", workspace("base-a", "side-2"), now - 5 * DAY)     # a with side changed

        self.assertEqual(self.run_app(*a)[0], "base-a side-1")
        out, compiled, fresh = self.run_app(*b)
        self.assertEqual(out, "base-b side-1")
        self.assertEqual(compiled, {"base", "app"}, "base changed: it and its dependant rebuild")
        self.assertIn("side", fresh, "side is identical to the tree before: kept warm")

        out, compiled, fresh = self.run_app(*a)           # a returns after b built
        self.assertEqual(out, "base-a side-1")
        self.assertEqual(compiled, {"base", "app"})

        out, compiled, _ = self.run_app(*a)               # the same tree again: fully warm
        self.assertEqual(out, "base-a side-1")
        self.assertEqual(compiled, set())

        out, compiled, fresh = self.run_app(*c)
        self.assertEqual(out, "base-a side-2")
        self.assertEqual(compiled, {"side", "app"})
        self.assertIn("base", fresh)

    def test_a_missing_record_rebuilds_everything(self):
        now = time.time()
        a = self.tree("a", workspace("base-a", "side-1"), now - 10 * DAY)
        b = self.tree("b", workspace("base-b", "side-1"), now - 400 * DAY)
        self.assertEqual(self.run_app(*a)[0], "base-a side-1")
        (self.target / RECORD).unlink(missing_ok=True)
        out, compiled, _ = self.run_app(*b)
        self.assertEqual(out, "base-b side-1")
        self.assertEqual(compiled, {"base", "side", "app"}, "no record: nothing is trusted as fresh")
        self.assertEqual(self.run_app(*b)[1], set(), "the record is written again: the next job is warm")


# ----------------------------------------------------------------- unreadable records, no cargo needed

class UnreadableRecord(Scratch):
    """A record that cannot be trusted must stamp every file of the presented tree now (newer than
    any unit built so far), and the job must still run. The tree is presented once first, so a file
    whose mtime were kept from that presentation would read older than the second job's start."""

    FILES = {"Cargo.toml": "[workspace]\n", "lib/src/lib.rs": "pub fn one() {}\n"}

    def present_twice(self, record):
        sha, tar = self.tree("a", self.FILES, time.time() - 30 * DAY)
        first = subprocess.run(self.job_argv(sha, tar, [sys.executable, "-c", "pass"]), capture_output=True,
                               text=True, timeout=JOB_TIMEOUT_S, stdin=subprocess.DEVNULL)
        self.assertEqual(first.returncode, 0, first.stderr[-2000:])
        digest = hashlib.sha1(self.FILES["lib/src/lib.rs"].encode()).hexdigest()
        (self.target / RECORD).write_text(record(digest))
        before = time.time_ns()
        second = subprocess.run(self.job_argv(sha, tar, [sys.executable, "-c", "print('ran')"]),
                                capture_output=True, text=True, timeout=JOB_TIMEOUT_S, stdin=subprocess.DEVNULL)
        self.assertEqual((second.returncode, second.stdout.strip()), (0, "ran"), second.stderr[-2000:])
        stale = {n: m for n, m in self.tree_mtimes(sha).items() if m < before}
        self.assertEqual(stale, {}, "files not stamped at or after the job's start")

    def test_garbage_or_foreign_records_stamp_every_file(self):
        cases = {
            "not json": lambda d: "{not json",
            "truncated": lambda d: json.dumps(dict(version=1, files={"lib/src/lib.rs": [d, 1]}))[:-7],
            "a list": lambda d: json.dumps([["lib/src/lib.rs", d, 1]]),
            # Version 1 was written by per-commit trees, whose binaries name pruned trees.
            "an older version": lambda d: json.dumps(dict(version=1, files={"lib/src/lib.rs": [d, 1]})),
            "a newer version": lambda d: json.dumps(dict(version=3, files={"lib/src/lib.rs": [d, 1]})),
            "empty": lambda d: "",
        }
        for name, record in cases.items():
            with self.subTest(record=name):
                self.setUp()
                self.present_twice(record)

    def test_well_formed_json_of_the_wrong_shape_stamps_every_file(self):
        """The current version with entries of the wrong shape: still unreadable, never a crash that
        fails every later job on the host until someone deletes the record."""
        cases = {
            "files as a list": lambda d: json.dumps(dict(version=2, files=[["lib/src/lib.rs", [d, 1]]])),
            "mtime not a number": lambda d: json.dumps(dict(version=2, files={"lib/src/lib.rs": [d, "x"]})),
        }
        for name, record in cases.items():
            with self.subTest(record=name):
                self.setUp()
                self.present_twice(record)


# ----------------------------------------------------------------- one job at a time

class OneJobAtATime(Scratch):
    def start(self, argv):
        # One shared target, as the host had when this was written: with more (snaprun.shared_targets),
        # a second job takes the next one free and only waits when all are held.
        job = subprocess.Popen(argv, stdout=subprocess.PIPE, stderr=subprocess.PIPE, stdin=subprocess.DEVNULL,
                               start_new_session=True, env=os.environ | {"LABD_SHARED_TARGETS": "1"})
        self.addCleanup(self.reap, job)
        return job

    @staticmethod
    def reap(job):
        try:
            os.killpg(job.pid, signal.SIGKILL)   # the job's session: snaprun and its command
        except ProcessLookupError:
            pass
        job.communicate(timeout=30)

    def lock_is_free(self):
        with open(self.target / LOCK, "a") as stream:
            try:
                fcntl.flock(stream, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                return False
            return True   # closing releases it at once

    def test_a_waiting_job_touches_nothing_until_a_killed_holder_and_its_command_are_gone(self):
        archive_s = int(time.time()) - 30 * DAY
        sha_a, tar_a = self.tree("a", {"Cargo.toml": "[workspace]\n", "src/lib.rs": "a\n"}, archive_s)
        sha_b, tar_b = self.tree("b", {"Cargo.toml": "[workspace]\n", "src/lib.rs": "b\n"}, archive_s)
        fifo = self.root / "release-a"
        os.mkfifo(fifo)
        # A's command runs until the FIFO gets a writer (never, here) or it is killed.
        hold = f"import os; print('A running', os.getpid(), flush=True); open({str(fifo)!r}).read()"
        a = self.start(self.job_argv(sha_a, tar_a, [sys.executable, "-c", hold]))
        said = read_until(a.stdout, "A running", 60)
        self.assertIn("A running", said, read_until(a.stderr, "\0", 1))
        command_a = int(said.split("A running", 1)[1].split()[0])
        before = target_state(self.target)
        checkout_before = self.tree_mtimes()   # A's: the one checkout of the one target

        b = self.start(self.job_argv(sha_b, tar_b, [sys.executable, "-c", "print('B running', flush=True)"]))
        waiting = read_until(b.stderr, "waiting", 60)
        self.assertIn("waiting", waiting, f"B did not wait for the target; its stdout: {read_until(b.stdout, chr(0), 1)!r}")
        self.assertIsNone(b.poll())
        self.assertEqual(self.tree_mtimes(), checkout_before, "the checkout A runs from was touched while B waited")
        self.assertEqual((self.checkout() / "src/lib.rs").read_text(), "a\n", "B refreshed A's checkout while waiting")
        self.assertEqual(target_state(self.target), before, "the target changed while B waited")

        # Kill A's snaprun alone. Its command still runs from A's tree and still holds the target.
        # B is stopped meanwhile so that it cannot take a lock wrongly freed before we look.
        os.kill(b.pid, signal.SIGSTOP)
        try:
            os.kill(a.pid, signal.SIGKILL)
            a.wait(timeout=30)
            self.assertFalse(self.lock_is_free(), "A's command outlives A's snaprun but no longer holds the target")
        finally:
            os.kill(b.pid, signal.SIGCONT)
        self.assertIsNone(b.poll())
        self.assertEqual(target_state(self.target), before)

        os.kill(command_a, signal.SIGKILL)   # the rest of job A
        ran = read_until(b.stdout, "B running", 60)
        self.assertIn("B running", ran, "B did not proceed after A was killed")
        b.communicate(timeout=60)
        self.assertEqual(b.returncode, 0)
        self.assertTrue(all(m > archive_s * 10**9 for m in self.tree_mtimes(sha_b).values()),
                        "B's tree was not presented once it held the target")
        self.assertEqual((self.checkout() / "src/lib.rs").read_text(), "b\n", "B ran in a checkout of A's commit")


if __name__ == "__main__":
    unittest.main()

"""Independent checks of LABD-CHECKOUT, written from the requirement, not from snaprun's own tests:

1. a job with --target-dir runs in the held shared target's own fixed checkout,
   <TARGET's parent>/checkouts/<TARGET's name> (checkouts/target-2 when it holds the second target);
2. a test binary cargo reuses across commits (its crate unchanged) reads, through its compile-time
   CARGO_MANIFEST_DIR, the fixture of the commit now being run, also after the --trees dir is
   deleted between jobs (as labd's janitor does), and A's again after A, B, A;
3. a shared-target record of version 1 (made by per-commit trees) counts as no record: the
   workspace rebuilds once, and is warm again after;
4. a file in an earlier commit's archive but not in this one's is absent from the checkout while
   this job runs.

Every job runs snaprun.py as a remote cargo-test does (--source-tar, --trees, --target-dir), with
archives whose members carry one date, as `git archive` stamps a commit. Fixtures go under
LABD_CHECKOUT_INDEP_SCRATCH (default /build/scratch-dyntest/labd-checkout-indep; never /tmp); each
test removes its own. The cargo tests skip when cargo is absent. LABD_SNAPRUN_UNDER_TEST runs them
against another snaprun.py.

    cd scripts/lab && python -m pytest tests/test_checkout_independent.py
"""

import fcntl
import hashlib
import io
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import unittest

HERE = Path(__file__).resolve().parent
SNAPRUN = Path(os.environ.get("LABD_SNAPRUN_UNDER_TEST", HERE.parent / "labkit" / "snaprun.py"))
SCRATCH = Path(os.environ.get("LABD_CHECKOUT_INDEP_SCRATCH", "/build/scratch-dyntest/labd-checkout-indep"))
RECORD = ".labd-sources.json"   # scripts/lab/README.md "Remote disk": the tree last presented
LOCK = ".labd-hold.lock"        # held by the job that uses a shared target
DAY = 86400
JOB_TIMEOUT_S = 180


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


class Scratch(unittest.TestCase):
    def setUp(self):
        SCRATCH.mkdir(parents=True, exist_ok=True)
        self.root = Path(os.path.realpath(tempfile.mkdtemp(dir=SCRATCH)))
        self.addCleanup(shutil.rmtree, self.root, ignore_errors=True)
        self.target = self.root / "target"
        self.trees = self.root / "trees"

    def commit(self, label, files, mtime_s):
        """(sha, archive) of a commit named `label`."""
        sha = hashlib.sha1(label.encode()).hexdigest()
        return sha, write_tar(self.root / f"{label}.tar", files, mtime_s)

    def job(self, sha, tar, command, timeout_s=JOB_TIMEOUT_S):
        """Run one job to its end; returns the CompletedProcess, failing the test on a non-zero exit."""
        argv = [sys.executable, str(SNAPRUN), "--commit", sha, "--trees", str(self.trees),
                "--source-tar", str(tar), "--profile", "debug", "--out", str(self.root / "out" / sha[:16]),
                "--target-dir", str(self.target), "--", *command]
        env = os.environ | {"CARGO_BUILD_JOBS": "4", "CARGO_TERM_COLOR": "never", "LABD_SHARED_TARGETS": "2"}
        done = subprocess.run(argv, capture_output=True, text=True, timeout=timeout_s, env=env,
                              stdin=subprocess.DEVNULL)
        self.assertEqual(done.returncode, 0, f"job failed\nstdout: {done.stdout[-2000:]}\nstderr: {done.stderr[-3000:]}")
        return done


# ----------------------------------------------------------------- where the job runs, no cargo needed

LOOK = ("import json, os; print(json.dumps(dict(cwd=os.path.realpath(os.getcwd()), "
        "target=os.path.realpath(os.environ.get('CARGO_TARGET_DIR', '')), "
        "keep=open('keep.txt').read(), gone=os.path.exists('gone.txt'))))")


class WhereTheJobRuns(Scratch):
    A = {"Cargo.toml": "[workspace]\n", "keep.txt": "a\n", "gone.txt": "only in a\n"}
    B = {"Cargo.toml": "[workspace]\n", "keep.txt": "b\n"}

    def look(self, sha, tar):
        return json.loads(self.job(sha, tar, [sys.executable, "-c", LOOK]).stdout.strip().splitlines()[-1])

    def test_a_job_runs_in_the_fixed_checkout_of_the_first_target(self):
        a = self.commit("a", self.A, int(time.time()) - 10 * DAY)
        b = self.commit("b", self.B, int(time.time()) - 5 * DAY)
        seen_a, seen_b = self.look(*a), self.look(*b)
        checkout = str(self.root / "checkouts" / "target")
        self.assertEqual((seen_a["cwd"], seen_b["cwd"]), (checkout, checkout),
                         "both commits run from the one checkout of the target, not a tree per commit")
        self.assertEqual(seen_b["target"], str(self.target))

    def test_a_job_holding_the_second_target_runs_in_that_targets_checkout(self):
        """The checkout belongs to the target held: never the first target's while another job has it."""
        self.target.mkdir(parents=True)
        with open(self.target / LOCK, "a") as held:
            fcntl.flock(held, fcntl.LOCK_EX | fcntl.LOCK_NB)   # a job running in the first target
            seen = self.look(*self.commit("a", self.A, int(time.time()) - DAY))
        self.assertEqual(seen["target"], str(self.root / "target-2"))
        self.assertEqual(seen["cwd"], str(self.root / "checkouts" / "target-2"))
        self.assertFalse((self.root / "checkouts" / "target" / "keep.txt").exists(),
                         "the held first target's checkout was written by a job in the second")

    def test_a_file_of_an_earlier_commit_is_gone_from_the_checkout_during_a_later_job(self):
        a = self.commit("a", self.A, int(time.time()) - 10 * DAY)
        b = self.commit("b", self.B, int(time.time()) - 5 * DAY)
        first = self.look(*a)
        self.assertEqual((first["keep"], first["gone"]), ("a\n", True))
        then = self.look(*b)
        self.assertEqual(then["keep"], "b\n")
        self.assertFalse(then["gone"], "gone.txt is only in A's archive but was in the checkout during B's job")
        again = self.look(*a)
        self.assertEqual((again["keep"], again["gone"]), ("a\n", True), "A's own files come back with A")


# ----------------------------------------------------------------- real cargo: a reused test binary

def fixture_workspace(fixture):
    """One crate whose unit test reads fixture.txt through its compile-time manifest dir and prints it.
    Commits differ only in fixture.txt, which cargo does not track, so the test binary is reused."""
    return {
        "Cargo.toml": '[workspace]\nmembers = ["fix"]\nresolver = "2"\n',
        "fix/Cargo.toml": '[package]\nname = "fix"\nversion = "0.1.0"\nedition = "2021"\n',
        "fix/src/lib.rs": (
            "#[cfg(test)]\nmod tests {\n    #[test]\n    fn prints_fixture() {\n"
            '        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/fixture.txt");\n'
            '        let text = std::fs::read_to_string(path).expect("fixture through CARGO_MANIFEST_DIR");\n'
            '        println!("DIR=[{}]", env!("CARGO_MANIFEST_DIR"));\n'
            '        println!("FIXTURE=[{}]", text.trim());\n    }\n}\n'),
        "fix/fixture.txt": fixture + "\n",
    }


@unittest.skipIf(shutil.which("cargo") is None, "cargo is not installed")
class ReusedTestBinary(Scratch):
    def run_test(self, sha, tar):
        """Run fix's test in a job: (fixture printed, compile-time dir, crates compiled, crates fresh)."""
        done = self.job(sha, tar, ["cargo", "test", "-v", "--offline", "-p", "fix", "--lib", "--", "--nocapture"])
        fixture = re.findall(r"^FIXTURE=\[(.*)\]$", done.stdout, re.M)
        where = re.findall(r"^DIR=\[(.*)\]$", done.stdout, re.M)
        self.assertEqual(len(fixture), 1, done.stdout[-2000:])
        compiled = set(re.findall(r"^\s*Compiling (\w+) v", done.stderr, re.M))
        fresh = set(re.findall(r"^\s*Fresh (\w+) v", done.stderr, re.M))
        return fixture[0], where[0], compiled, fresh

    def binaries(self):
        """{path: (inode, mtime_ns)} of fix's test binaries in the shared target."""
        deps = self.target / "debug" / "deps"
        return {str(p): (p.stat().st_ino, p.stat().st_mtime_ns)
                for p in deps.glob("fix-*") if p.is_file() and p.suffix == "" and os.access(p, os.X_OK)}

    def janitor(self):
        """labd's janitor deletes trees no task names; here, all of --trees."""
        shutil.rmtree(self.trees, ignore_errors=True)
        self.assertFalse(self.trees.exists())

    def test_a_reused_test_binary_reads_the_fixture_of_the_commit_being_run(self):
        now = int(time.time())
        a = self.commit("a", fixture_workspace("fixture of A"), now - 10 * DAY)
        b = self.commit("b", fixture_workspace("fixture of B"), now - 5 * DAY)

        text, where, compiled, _ = self.run_test(*a)
        self.assertEqual(text, "fixture of A")
        self.assertEqual(where, str(self.root / "checkouts" / "target" / "fix"),
                         "the binary's compile-time manifest dir is in the target's checkout")
        self.assertIn("fix", compiled)
        built = self.binaries()
        self.assertEqual(len(built), 1, built)

        self.janitor()
        text, _, compiled, fresh = self.run_test(*b)
        self.assertEqual(text, "fixture of B", "the reused binary read another commit's fixture")
        self.assertNotIn("fix", compiled, "fix's sources did not change: this must be the reused-binary case")
        self.assertIn("fix", fresh)
        self.assertEqual(self.binaries(), built, "the test binary was rebuilt, not reused")

        self.janitor()
        text, _, compiled, _ = self.run_test(*a)
        self.assertEqual(text, "fixture of A", "A after B printed B's fixture")
        self.assertNotIn("fix", compiled)
        self.assertEqual(self.binaries(), built)

    def test_a_version_1_record_counts_as_no_record(self):
        """The old scheme's record (version 1) named per-commit trees: the target rebuilds once from
        the checkout. The same record left at version 2 keeps the build warm (the control)."""
        sha, tar = self.commit("a", fixture_workspace("fixture of A"), int(time.time()) - 10 * DAY)
        self.assertIn("fix", self.run_test(sha, tar)[2])
        record = json.loads((self.target / RECORD).read_text())
        self.assertEqual(record.get("version"), 2, "version 2 is the current record")

        self.assertEqual(self.run_test(sha, tar)[2], set(), "a current record keeps the target warm")

        old = dict(record, version=1, tree=str(self.trees / sha[:16]))   # as a per-commit tree wrote it
        (self.target / RECORD).write_text(json.dumps(old) + "\n")
        text, _, compiled, _ = self.run_test(sha, tar)
        self.assertEqual(text, "fixture of A")
        self.assertEqual(compiled, {"fix"}, "a version 1 record was trusted: nothing rebuilt")
        self.assertEqual(json.loads((self.target / RECORD).read_text()).get("version"), 2)
        self.assertEqual(self.run_test(sha, tar)[2], set(), "after the one rebuild the target is warm again")


if __name__ == "__main__":
    unittest.main()

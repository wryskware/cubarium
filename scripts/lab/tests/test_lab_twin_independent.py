"""LAB-TWIN, independent test pass (2026-12-10). Expectations come from the brief, not the code's output:

1. two jobs of one commit on one host both run their commands at once while a shared target is free
   for each; each gets its own tree (<commit16>, <commit16>-2) whose `target` link (--link-target)
   points at the shared target that job holds, never both at one;
2. a wrapper that must wait (every shared target held) writes {what, holder, since} to $LABD_WAIT_FILE
   and removes it once it stops waiting; without the variable it writes nothing and still works;
3. labd's poll reads a running unit's wait.json and cpu.json from its lab dir; the daemon keeps the
   wait in live.wrapper_wait and drops it when gone; `lab status` shows it on the running task's line;
4. taskwrap writes the task's process-tree CPU seconds to <lab_dir>/cpu.json about every 30 s; the
   poll gives (cpu seconds, age by the host's own clock); the run watch raises `idle` "cpu" for a
   remote task that uses next to no CPU, whatever the skew between the hosts' clocks;
5. with [lab] shared_targets of a remote host held by labd's running target-using tasks, a further one
   goes to another host or stays pending naming the shared target and its holders; tasks placed in the
   same pass count; remote launches carry LABD_SHARED_TARGETS.

snaprun and taskwrap run as real processes on toy inputs (no cargo: python commands). The poll runs
its real shell script through bash on this machine, standing in for another host whose `date` reads a
clock file (so the host's clock can be set far from labd's). Fixtures go under
LABD_LAB_TWIN_SCRATCH (default /build/scratch-dyntest/labd-lab-twin-indep; never /tmp); every wait is
bounded. Every child process gets LABD_WAIT_FILE removed (or set to a fixture path): a run under labd
must never write into the real job's lab dir.
"""

import contextlib
import io
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest

import test_lab_overrun_independent as overrun
import test_remote_lanes as remote
import test_shared_target_independent as st
from labkit import cli, taskwrap
from labkit.launch import SetsidLauncher

HERE = Path(__file__).resolve().parent
SNAPRUN = HERE.parent / "labkit" / "snaprun.py"
TASKWRAP = Path(taskwrap.__file__)
SCRATCH = Path(os.environ.get("LABD_LAB_TWIN_SCRATCH", "/build/scratch-dyntest/labd-lab-twin-indep"))
MIN = 60
# The daemon fixtures patch subprocess.run module-wide (labkit.gpuguard.subprocess.run is the same
# object): the stand-in host shell keeps the real one.
REAL_RUN = subprocess.run


def child_env(**extra):
    env = {k: v for k, v in os.environ.items() if k not in ("LABD_WAIT_FILE", "LABD_SHARED_TARGETS")}
    return env | {k: str(v) for k, v in extra.items()}


def wait_for(predicate, timeout_s, step_s=0.05):
    """Poll `predicate` until true or timeout_s (bounded); returns its last value."""
    deadline = time.monotonic() + timeout_s
    while True:
        value = predicate()
        if value or time.monotonic() > deadline:
            return value
        time.sleep(step_s)


# The job's command: report where it runs and what it was given, then hold until RELEASE exists (at
# most 60 s, so a broken test cannot leave it running).
REPORT = """
import json, os, sys, time
wait = os.environ.get("LABD_WAIT_FILE")
print(json.dumps(dict(cwd=os.getcwd(), link=os.path.realpath("target") if os.path.islink("target") else None,
                      cargo=os.environ.get("CARGO_TARGET_DIR"),
                      wait_file_present=bool(wait) and os.path.exists(wait))), flush=True)
deadline = time.monotonic() + 60
while not os.path.exists(sys.argv[1]) and time.monotonic() < deadline:
    time.sleep(0.05)
"""


class SnaprunCase(unittest.TestCase):
    def setUp(self):
        SCRATCH.mkdir(parents=True, exist_ok=True)
        self.root = Path(tempfile.mkdtemp(dir=SCRATCH))
        self.addCleanup(shutil.rmtree, self.root, ignore_errors=True)
        self.trees = self.root / "trees"
        self.target = self.root / "target"
        self.sha = st.sha_of("twin")
        self.tar = st.write_tar(self.root / "src.tar", {"Cargo.toml": "[workspace]\n", "src/lib.rs": "x\n"},
                                int(time.time()) - 86400)

    def start(self, name, env, sha=None, link=True):
        release = self.root / f"release-{name}"
        argv = [sys.executable, str(SNAPRUN), "--commit", sha or self.sha, "--trees", str(self.trees),
                "--source-tar", str(self.tar), "--profile", "debug", "--out", str(self.root / "out" / name),
                "--target-dir", str(self.target), *(["--link-target"] if link else []),
                "--", sys.executable, "-c", REPORT, str(release)]
        cwd = self.root / f"cwd-{name}"
        cwd.mkdir()
        job = subprocess.Popen(argv, stdout=subprocess.PIPE, stderr=subprocess.PIPE, stdin=subprocess.DEVNULL,
                               start_new_session=True, env=env, cwd=cwd)
        self.addCleanup(self.reap, job)
        job.release = release
        return job

    @staticmethod
    def reap(job):
        try:
            os.killpg(job.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        job.communicate(timeout=30)

    def report(self, job, timeout_s):
        """The command's report line, or None when it has not started its command within timeout_s."""
        text = st.read_until(job.stdout, "\n", timeout_s)
        if "\n" not in text:
            return None
        return json.loads(text.splitlines()[0])

    def finish(self, job):
        job.release.touch()
        _, err = job.communicate(timeout=60)
        self.assertEqual(job.returncode, 0, err.decode(errors="replace")[-2000:])


class TwoJobsOfOneCommit(SnaprunCase):
    def test_both_run_at_once_in_their_own_trees_each_linked_to_the_target_it_holds(self):
        """Requirement 1. The fault: the second job never started its command while the first ran."""
        env = child_env(LABD_SHARED_TARGETS=2)
        a = self.start("a", env)
        first = self.report(a, 30)
        self.assertIsNotNone(first, f"job A never started: {st.read_until(a.stderr, chr(0), 1)[-2000:]}")
        b = self.start("b", env)
        second = self.report(b, 30)
        self.assertIsNotNone(second, "job B of the same commit did not start its command while job A runs "
                                     f"(a shared target was free): {st.read_until(b.stderr, chr(0), 1)[-2000:]}")
        self.assertIsNone(a.poll(), "A is still in its command while B runs")

        # LABD-CHECKOUT: each runs in the checkout of the target it holds, <root>/checkouts/<target>.
        self.assertEqual({Path(first["cwd"]).name, Path(second["cwd"]).name}, {"target", "target-2"})
        self.assertEqual({Path(first["cwd"]).parent, Path(second["cwd"]).parent},
                         {(self.root / "checkouts").resolve()})
        self.assertEqual(Path(first["cwd"]).name, Path(first["link"]).name, "A runs in another target's checkout")
        self.assertEqual(Path(second["cwd"]).name, Path(second["link"]).name, "B runs in another target's checkout")
        targets = {self.target.resolve(), self.target.with_name("target-2").resolve()}
        self.assertIn(Path(first["link"]), targets)
        self.assertIn(Path(second["link"]), targets)
        self.assertNotEqual(first["link"], second["link"], "both trees link to one shared target")
        # cargo builds where the link points: the target the job holds.
        self.assertEqual((first["cargo"], second["cargo"]), (first["link"], second["link"]))
        self.finish(a)
        self.finish(b)


class WaitNote(SnaprunCase):
    def test_a_waiting_wrapper_names_what_it_waits_for_and_who_holds_it_and_clears_it(self):
        """Requirement 2, with one shared target and a second job of the same commit (its own tree)."""
        a = self.start("a", child_env(LABD_SHARED_TARGETS=1))
        self.assertIsNotNone(self.report(a, 30), st.read_until(a.stderr, chr(0), 1)[-2000:])
        lab = self.root / "lab-b"
        lab.mkdir()
        note = lab / "wait.json"
        started = time.time()
        b = self.start("b", child_env(LABD_SHARED_TARGETS=1, LABD_WAIT_FILE=note))
        self.assertTrue(wait_for(note.exists, 20), "B waits for the target but wrote no wait note")
        data = json.loads(note.read_text())
        self.assertLessEqual({"what", "holder", "since"}, set(data))
        self.assertIn("target", data["what"])
        # The holder is A, a job of this commit.
        self.assertRegex(data["holder"], rf"{self.sha[:16]}(?!-)")
        self.assertGreaterEqual(data["since"], started - 1)
        self.assertLessEqual(data["since"], time.time() + 1)
        self.assertIsNone(b.poll())

        a.release.touch()                      # A ends: B takes the target
        second = self.report(b, 30)
        self.assertIsNotNone(second, "B did not start once A ended")
        self.assertFalse(second["wait_file_present"], "the wait note outlived the wait")
        self.assertEqual(Path(second["cwd"]), (self.root / "checkouts" / "target").resolve())
        self.finish(a)
        self.finish(b)
        self.assertEqual(sorted(p.name for p in lab.iterdir()), [], "no note or temporary left behind")

    def test_without_the_variable_a_waiting_wrapper_writes_nothing_and_still_runs(self):
        a = self.start("a", child_env(LABD_SHARED_TARGETS=1))
        self.assertIsNotNone(self.report(a, 30), st.read_until(a.stderr, chr(0), 1)[-2000:])
        b = self.start("b", child_env(LABD_SHARED_TARGETS=1), sha=st.sha_of("other"))
        self.assertIn("waiting", st.read_until(b.stderr, "waiting", 20), "B did not wait for the target")
        a.release.touch()
        self.assertIsNotNone(self.report(b, 30), "B did not run once A ended")
        self.finish(a)
        self.finish(b)
        stray = [str(p) for p in self.root.rglob("*wait*") if "trees" not in p.relative_to(self.root).parts[:1]]
        self.assertEqual(stray, [])


# ----------------------------------------------------------------- taskwrap: cpu.json, LABD_WAIT_FILE

# The task: a grandchild burns ~1 CPU second then idles; the task holds until RELEASE (at most 60 s).
BURN = """
import os, subprocess, sys, time
wait = os.environ.get("LABD_WAIT_FILE", "")
print("wait", wait, os.path.exists(wait) if wait else None, flush=True)
burner = subprocess.Popen([sys.executable, "-c",
    "import time\\nend = time.process_time() + 1.0\\nwhile time.process_time() < end: pass\\ntime.sleep(60)"])
deadline = time.monotonic() + 60
while not os.path.exists(sys.argv[1]) and time.monotonic() < deadline:
    time.sleep(0.1)
burner.kill()
burner.wait()
"""


class TaskwrapCpu(unittest.TestCase):
    def setUp(self):
        SCRATCH.mkdir(parents=True, exist_ok=True)
        self.root = Path(tempfile.mkdtemp(dir=SCRATCH))
        self.addCleanup(shutil.rmtree, self.root, ignore_errors=True)

    def test_cpu_json_carries_the_process_trees_cpu_seconds_about_every_30_s(self):
        """Requirement 4 (wrapper side) and the LABD_WAIT_FILE taskwrap gives snaprun (requirement 2/3)."""
        lab = self.root / "lab"
        lab.mkdir()
        (lab / "wait.json").write_text('{"what": "a stale note from the last attempt"}\n')
        release = self.root / "release"
        spec = dict(lab_dir=str(lab), argv=[sys.executable, "-c", BURN, str(release)],
                    stdout=str(self.root / "stdout.log"), stderr=str(self.root / "stderr.log"))
        (self.root / "launch.json").write_text(json.dumps(spec))
        wrap = subprocess.Popen([sys.executable, str(TASKWRAP), str(self.root / "launch.json")],
                                stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                                start_new_session=True, env=child_env())
        self.addCleanup(self.reap, wrap)

        cpu = lab / "cpu.json"
        self.assertTrue(wait_for(cpu.exists, 10), "no cpu.json soon after the task started")
        first = json.loads(cpu.read_text())
        self.assertEqual(set(first), {"cpu_s", "at"})
        self.assertLess(abs(first["at"] - time.time()), 5, "`at` is the host's epoch time of the reading")

        def second_reading():
            data = json.loads(cpu.read_text())
            return data if data["at"] != first["at"] else None
        second = wait_for(second_reading, 45, step_s=0.5)
        self.assertTrue(second, "cpu.json was not written again within 45 s")
        self.assertGreater(second["at"] - first["at"], 20)
        self.assertLess(second["at"] - first["at"], 40)
        # The grandchild's ~1 s counts (the tree, not only the direct child); seconds, not clock ticks.
        self.assertGreaterEqual(second["cpu_s"], 0.8)
        self.assertLessEqual(second["cpu_s"], 3.0)

        release.touch()
        _, err = wrap.communicate(timeout=60)
        self.assertEqual(wrap.returncode, 0, err.decode(errors="replace")[-2000:])
        said = (self.root / "stdout.log").read_text().split()
        self.assertEqual(said[:3], ["wait", str(lab / "wait.json"), "False"],
                         "taskwrap points LABD_WAIT_FILE at <lab_dir>/wait.json, cleared of the last attempt's note")

    @staticmethod
    def reap(job):
        try:
            os.killpg(job.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        job.communicate(timeout=30)


# ----------------------------------------------------------------- the poll, on a host with its own clock

class HostShell:
    """bash on this machine standing in for another host's shell; its `date` prints the host's clock."""
    remote = True

    def __init__(self, root):
        self.bin = root / "host-bin"
        self.bin.mkdir(parents=True)
        (self.bin / "date").write_text('#!/bin/sh\ncat "$LABD_TEST_HOST_CLOCK"\n')
        (self.bin / "date").chmod(0o755)
        self.clock = root / "host-clock"
        self.runs = 0

    def set(self, epoch_s):
        self.clock.write_text(f"{int(epoch_s)}\n")

    def run(self, script, timeout=60):
        self.runs += 1
        env = os.environ | {"PATH": f"{self.bin}:{os.environ['PATH']}", "LABD_TEST_HOST_CLOCK": str(self.clock)}
        return REAL_RUN(["bash", "-s"], input=script, capture_output=True, text=True,
                              timeout=min(timeout, 30), env=env)


class AliveLauncher(SetsidLauncher):
    """The setsid launcher's poll with every unit reported alive (liveness is not under test here)."""

    def alive_check(self, unit, lab_dir):
        return f'echo "{unit} ALIVE"'


HOST_NOW = 2_000_000_000   # the other host's clock: far from this machine's and from labd's fixture clock


class PollTests(unittest.TestCase):
    def setUp(self):
        SCRATCH.mkdir(parents=True, exist_ok=True)
        self.root = Path(tempfile.mkdtemp(dir=SCRATCH))
        self.addCleanup(shutil.rmtree, self.root, ignore_errors=True)
        self.shell = HostShell(self.root)
        self.shell.set(HOST_NOW)

    def lab(self, unit, **files):
        path = self.root / unit
        path.mkdir()
        for name, text in files.items():
            (path / name.replace("_", ".")).write_text(text)
        return (unit, str(path))

    def test_poll_reads_cpu_by_the_hosts_own_clock_and_the_wait_note(self):
        note = dict(what="a shared target", holder="target: abc (pid 7)", since=HOST_NOW - 100)
        entries = [self.lab("u1", cpu_json=json.dumps(dict(cpu_s=12.5, at=HOST_NOW - 40)) + "\n",
                            wait_json=json.dumps(note) + "\n"),
                   self.lab("u2"),
                   self.lab("u3", cpu_json="{not json", wait_json="[1, 2]")]
        result = AliveLauncher(self.shell).poll(entries)
        self.assertEqual({u: result[u] for u in ("u1", "u2", "u3")},
                         {"u1": (None, True), "u2": (None, True), "u3": (None, True)})
        self.assertEqual(set(result.cpu), {"u1"})
        cpu_s, age = result.cpu["u1"]
        self.assertEqual(cpu_s, 12.5)
        self.assertAlmostEqual(age, 40, delta=1, msg="the age is host clock minus `at`, not this machine's clock")
        self.assertEqual(result.waits, {"u1": note})


class RemoteWatchCase(overrun.WatchCase):
    """A daemon with remote hosts (wardian, vesper) and explicit run-watch thresholds (idle after 10 and
    30 min under 0.1 of a core). wardian's poll is the real poll script run by HostShell."""

    def setUp(self):
        super().setUp()
        self.shell = HostShell(self.root)
        self.host_offset = 0.0
        self.d.launchers["wardian"] = AliveLauncher(self.shell)
        self.d.fetch_async = lambda row, final=False: False   # output mirroring is not under test
        self.cpu_s = {}

    def on_wardian(self, job):
        self.running(job, "t", 1, est_h=10)
        self.d.store.update("tasks", dict(job=job, name="t"), host="wardian", launcher="setsid")
        lab = Path(self.d.lab_dir(self.row(job, "t")))
        lab.mkdir(parents=True, exist_ok=True)
        return lab

    def host_clock(self):
        return self.now[0] + self.host_offset

    def minutes(self, count, cores):
        """`count` minutes; each, every task in `cores` ({job: cores}) used that CPU, its wrapper wrote
        cpu.json 5 s before the poll (by the host's clock), then one poll and one schedule pass."""
        for _ in range(count):
            self.now[0] += MIN
            for job, use in cores.items():
                self.cpu_s[job] = self.cpu_s.get(job, 0.0) + use * MIN
                lab = Path(self.d.lab_dir(self.row(job, "t")))
                (lab / "cpu.json").write_text(json.dumps(dict(cpu_s=round(self.cpu_s[job], 2),
                                                              at=self.host_clock() - 5)))
            self.shell.set(self.host_clock())
            self.d.poll_tasks(force=True)
            self.d.schedule()

    def status(self):
        out = io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(io.StringIO()):
            code = cli.main(["--state", str(self.paths.state), "--cache", str(self.paths.cache),
                             "--runs", str(self.paths.runs), "--hosts", str(self.paths.hosts), "status"])
        self.assertIn(code, (0, None))
        return out.getvalue()

    def running_line(self, text, job):
        lines = [line for line in text.splitlines() if line.startswith(f"  {job}/t ")]
        self.assertEqual(len(lines), 1, text)
        return lines[0]


class RemoteIdleTests(RemoteWatchCase):
    def check_idle_whatever_the_skew(self, offset):
        self.host_offset = offset
        self.on_wardian("quiet")
        self.on_wardian("busy")
        use = {"quiet": 0.02, "busy": 0.5}
        self.minutes(8, use)
        self.assertEqual(self.alarms("idle"), [], "not idle for 10 minutes yet")
        self.minutes(5, use)
        self.assertGreater(self.shell.runs, 0)
        events = self.alarms("idle")
        self.assertEqual([(e["job"], e["host"], e["what"], e["level"]) for e in events],
                         [("quiet", "wardian", "cpu", 1)], "a remote task using 2 % of a core is idle; 50 % is not")
        self.assertGreaterEqual(events[0]["idle_s"], 10 * MIN)

    def test_a_remote_task_using_next_to_no_cpu_raises_idle_with_the_host_clock_far_ahead(self):
        self.check_idle_whatever_the_skew(+1_000_000_000)

    def test_a_remote_task_using_next_to_no_cpu_raises_idle_with_the_host_clock_behind(self):
        self.check_idle_whatever_the_skew(-5_000)


class WrapperWaitTests(RemoteWatchCase):
    def test_the_wait_note_reaches_live_and_status_and_goes_when_the_wrapper_stops_waiting(self):
        lab = self.on_wardian("w")
        self.on_wardian("other")
        note = dict(what="a shared target", holder="target: 1a2b3c4d5e6f7a8b (pid 4242)", since=self.host_clock())
        (lab / "wait.json").write_text(json.dumps(note) + "\n")
        self.minutes(1, {})
        live = json.loads(self.row("w", "t")["live"])
        self.assertEqual({k: live["wrapper_wait"][k] for k in ("what", "holder")},
                         {"what": note["what"], "holder": note["holder"]})
        self.assertEqual(live["wrapper_wait"].get("since"), note["since"])
        self.assertIn("since", live, "the rest of the live column is kept")
        self.assertNotIn("wrapper_wait", json.loads(self.row("other", "t")["live"]))

        line = self.running_line(self.status(), "w")
        self.assertIn("a shared target", line)
        self.assertIn("1a2b3c4d5e6f7a8b (pid 4242)", line)
        self.assertNotIn("1a2b3c4d5e6f7a8b", self.running_line(self.status(), "other"))

        (lab / "wait.json").unlink()   # the wrapper took a target
        self.minutes(1, {})
        live = json.loads(self.row("w", "t")["live"])
        self.assertNotIn("wrapper_wait", live)
        self.assertIn("since", live)
        line = self.running_line(self.status(), "w")
        self.assertNotIn("shared target", line)
        self.assertNotIn("WAITING", line)


# ----------------------------------------------------------------- placement by shared targets

SNAPRUN_ARGV = ["python3", "/r/scripts/lab/labkit/snaprun.py", "--commit", "c" * 40, "--trees", "/r/trees",
                "--source-tar", "/r/src.tar", "--target-dir", "/r/target", "--", "python3", "run.py"]


class PlacementTests(remote.RemoteLaneCase):
    def setUp(self):
        super().setUp()
        self.d.inv.lab["shared_targets"] = 2     # explicit, not the default

    def holder(self, job, host):
        self.running(job, "t", 1, remote_argv=SNAPRUN_ARGV)
        self.d.store.update("tasks", dict(job=job, name="t"), host=host, launcher="setsid")

    def queued(self, job, hosts, argv=SNAPRUN_ARGV, submitted=2):
        return self.pending(job, "t", 1, preempt=False, l3=False, hosts=hosts, remote_argv=argv, submitted=submitted)

    def test_a_host_with_every_shared_target_held_takes_no_further_target_user(self):
        self.holder("h1", "wardian")
        self.holder("h2", "wardian")
        self.queued("only-wardian", ["wardian"])
        self.queued("either", ["wardian", "vesper"], submitted=3)
        self.queued("no-target", ["wardian"], argv=[a for a in SNAPRUN_ARGV if a not in ("--target-dir", "/r/target")],
                    submitted=4)
        self.d.schedule()
        self.assertEqual(self.state("only-wardian", "t"), "pending")
        self.assertEqual((self.state("either", "t"), self.host_of("either")), ("running", "vesper"))
        self.assertEqual((self.state("no-target", "t"), self.host_of("no-target")), ("running", "wardian"),
                         "a task holding no shared target is not kept off the host")
        reason = self.row("only-wardian", "t")["reason"] or ""
        self.assertIn("shared target", reason, "the pending task's reason names what it waits for")
        self.assertIn("h1/t", reason)
        self.assertIn("h2/t", reason)

    def test_with_a_free_target_for_each_two_target_users_are_placed_in_one_pass(self):
        """The control for the next test: nothing else keeps a second one off the host in a pass."""
        self.queued("first", ["wardian"], submitted=2)
        self.queued("second", ["wardian"], submitted=3)
        self.d.schedule()
        self.assertEqual([(self.state(j, "t"), self.host_of(j)) for j in ("first", "second")],
                         [("running", "wardian"), ("running", "wardian")])

    def test_tasks_placed_in_the_same_pass_count(self):
        self.d.inv.lab["shared_targets"] = 1
        self.queued("first", ["wardian"], submitted=2)
        self.queued("second", ["wardian"], submitted=3)
        self.d.schedule()
        states = {job: self.state(job, "t") for job in ("first", "second")}
        self.assertEqual(sorted(states.values()), ["pending", "running"], "one shared target: one of them runs")
        waiting = next(job for job, state in states.items() if state == "pending")
        placed = next(job for job, state in states.items() if state == "running")
        reason = self.row(waiting, "t")["reason"] or ""
        self.assertIn("shared target", reason, "the pending task's reason names what it waits for")
        self.assertIn(f"{placed}/t", reason)

    def test_a_remote_launch_carries_the_configured_shared_target_count(self):
        self.d.inv.lab["shared_targets"] = 3
        self.queued("go", ["wardian"])
        self.d.schedule()
        self.assertEqual(self.host_of("go"), "wardian")
        self.assertEqual(self.prepared_env("go", "wardian")["env"].get("LABD_SHARED_TARGETS"), "3")


if __name__ == "__main__":
    unittest.main()

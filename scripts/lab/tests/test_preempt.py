"""Preemption: freeze lower-priority running tasks for a short preempting task.

Fake hosts, a fake freezing launcher and isolated sqlite state; never the live daemon and never
real systemd. One test drives the setsid launcher's SIGSTOP/SIGCONT on a real local process tree
(taskwrap + sleep) through the local transport. Host sizes, caps and limits come from this file.
"""

import contextlib
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from labkit import cli  # noqa: E402
from labkit.core import Task, load_kinds  # noqa: E402
from labkit.daemon import Daemon  # noqa: E402
from labkit.hosts import Inventory  # noqa: E402
from labkit.launch import LocalTransport, SetsidLauncher, SystemdLauncher  # noqa: E402
from labkit.preempt import frozen_info, own_threads  # noqa: E402
from labkit.store import Paths, read_events  # noqa: E402

REPO = Path(__file__).resolve().parents[3]
CAP_H = 1.0            # this file's [lab] preempt_max_est_h
MAX_FREEZE_H = 2.0     # this file's [lab] max_freeze_h


class FakeFreezer:
    """Records freeze/thaw/stop; `refuse` makes chosen units fail to freeze."""
    name = "systemd"

    def __init__(self):
        self.frozen, self.calls, self.refuse = set(), [], set()

    def freeze(self, entries):
        self.calls.append(("freeze", [u for u, _ in entries]))
        out = {}
        for unit, _ in entries:
            out[unit] = unit not in self.refuse
            if out[unit]:
                self.frozen.add(unit)
        return out

    def thaw(self, entries):
        self.calls.append(("thaw", [u for u, _ in entries]))
        for unit, _ in entries:
            self.frozen.discard(unit)
        return {unit: True for unit, _ in entries}

    def stop(self, unit, lab_dir):
        self.calls.append(("stop", [unit]))
        self.frozen.discard(unit)

    def poll(self, entries):
        return {unit: (None, True) for unit, _ in entries}


class PreemptCase(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix=".preempt-test-", dir=REPO)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.paths = Paths(self.root / "state", self.root / "cache", self.root / "runs", self.root / "hosts.toml")
        self.paths.hosts.write_text(f"[lab]\npreempt_max_est_h = {CAP_H}\n[hosts.desktop]\ncpus = 8\n")
        self.now = [10_000.0]
        self.d = self.make_daemon()
        self.launched = []

    def make_daemon(self):
        inventory = Inventory(dict(
            lab=dict(preempt_max_est_h=CAP_H, max_freeze_h=MAX_FREEZE_H, progress_s=0),
            hosts=dict(desktop=dict(cpus=8, groups=[[0, 1, 2, 3], [4, 5, 6, 7]], max_cpu_fraction=1,
                                    reserve_cpus=0, max_mem_gb=16, launcher="setsid"))))
        d = Daemon(self.paths, inventory, kinds=load_kinds(), clock=lambda: self.now[0], log=lambda m: None)
        self.addCleanup(d.store.db.close)
        self.addCleanup(d.pool.shutdown)
        d.local_load = lambda: None
        self.freezer = getattr(self, "freezer", None) or FakeFreezer()
        d.launchers["desktop"] = self.freezer
        d.launch = self.launch
        memory = patch("labkit.daemon.mem_available_gb", return_value=100)
        memory.start()
        self.addCleanup(memory.stop)
        return d

    def launch(self, row, task, host, group):
        self.launched.append((row["job"], task.name, host.name, group))
        self.d.store.update("tasks", dict(job=row["job"], name=task.name), state="running", host=host.name,
                            grp=group, started=self.now[0], unit=f"u-{row['job']}-{task.name}", launcher="systemd",
                            live=json.dumps(dict(since=self.now[0])))
        return True

    def job(self, job, jp=0, submitted=1, **spec):
        self.d.store.x("INSERT OR IGNORE INTO jobs(id,kind,state,spec,out,priority,submitted) VALUES(?,?,?,?,?,?,?)",
                       job, spec.pop("kind", "command"), "running", json.dumps(spec), str(self.paths.runs / job),
                       jp, submitted)

    def running(self, job, name, threads, group=-1, jp=0, mem_gb=1.0, launcher="systemd", started=None,
                kind="command", spec=None, **kw):
        self.job(job, jp, kind=kind, **(spec or {}))
        task = Task(name=name, argv=["true"], threads=threads, mem_gb=mem_gb, l3=group >= 0, **kw)
        seq = len(self.d.store.q("SELECT name FROM tasks WHERE job=?", job))
        self.d.store.x("INSERT INTO tasks(job,name,seq,state,spec,host,grp,started,unit,launcher,live) "
                       "VALUES(?,?,?,?,?,?,?,?,?,?,?)", job, name, seq, "running", json.dumps(task.to_dict()),
                       "desktop", group, self.now[0] if started is None else started, f"u-{job}-{name}", launcher,
                       json.dumps(dict(since=self.now[0])))
        return task

    def pending(self, job, name, threads, jp=5, preempt=True, est_h=0.5, l3=True, submitted=2, spec=None, **kw):
        self.job(job, jp, submitted=submitted, **dict(spec or {}, preempt=preempt))
        task = Task(name=name, argv=["true"], threads=threads, l3=l3, est_h=est_h, **kw)
        seq = len(self.d.store.q("SELECT name FROM tasks WHERE job=?", job))
        self.d.store.x("INSERT INTO tasks(job,name,seq,state,spec) VALUES(?,?,?,?,?)", job, name, seq, "pending",
                       json.dumps(task.to_dict()))
        return task

    def row(self, job, name):
        return self.d.store.one("SELECT * FROM tasks WHERE job=? AND name=?", job, name)

    def frozen(self):
        return sorted(f"{r['job']}/{r['name']}" for r in self.d.store.q("SELECT * FROM tasks WHERE state='running'")
                      if frozen_info(r))

    def events(self, name):
        return [r for r in read_events(self.paths.events)[0] if r["event"] == name]

    def end(self, job, name, state="done"):
        self.d.store.update("tasks", dict(job=job, name=name), state=state, finished=self.now[0])

    def fill(self):
        """Both 4-thread L3 groups full of priority-0 tasks of two threads each."""
        for group in (0, 1):
            for index in (0, 1):
                self.running("bulk", f"g{group}t{index}", 2, group=group)


class VictimTests(PreemptCase):
    def test_freezes_the_minimum_lower_priority_tasks_and_starts(self):
        self.fill()
        self.pending("short", "check", 2)
        self.d.schedule()
        self.assertEqual([(j, t) for j, t, _, _ in self.launched], [("short", "check")])
        self.assertEqual(len(self.frozen()), 1)
        frozen = self.frozen()[0]
        group = self.row("bulk", frozen.split("/")[1])["grp"]
        self.assertEqual(self.launched[0][3], group)          # placed in the group it freed
        info = frozen_info(self.row("bulk", frozen.split("/")[1]))
        self.assertEqual(info["by"], ["short", "check"])
        self.assertEqual(len(self.events("task-frozen")), 1)
        # A wider task frees a whole group, not one task from each.
        self.pending("wide", "check", 4, jp=6)
        self.d.schedule()
        groups = {self.row("bulk", f.split("/")[1])["grp"] for f in self.frozen()}
        self.assertEqual(self.launched[-1][:2], ("wide", "check"))
        self.assertIn(self.launched[-1][3], groups)

    def test_equal_and_higher_priority_tasks_are_never_frozen(self):
        for group in (0, 1):
            self.running("same", f"a{group}", 2, group=group, jp=5)
            self.running("higher", f"b{group}", 2, group=group, jp=9)
        self.pending("short", "check", 2, jp=5)
        self.d.schedule()
        self.assertEqual(self.launched, [])
        self.assertEqual(self.frozen(), [])
        self.assertIn("preempt", self.row("short", "check")["reason"])

    def test_protected_builds_quick_and_timed_systemd_tasks_are_never_frozen(self):
        self.running("guard", "a", 2, group=0, spec=dict(preemptible=False))
        self.running("build", "b", 2, group=0, kind="build")
        self.running("test", "c", 2, group=1, kind="cargo-test")
        self.running("quick", "d", 2, group=1, quick=True)
        self.pending("short", "check", 2)
        self.d.schedule()
        self.assertEqual(self.launched, [])
        self.assertEqual(self.frozen(), [])
        # A timed task can't be frozen under systemd (RuntimeMaxSec runs on), but can under setsid.
        self.d.store.x("DELETE FROM tasks WHERE job='guard'")
        self.running("timed", "e", 2, group=0, timeout_h=5)
        self.d.schedule()
        self.assertEqual(self.frozen(), [])
        self.d.store.update("tasks", dict(job="timed", name="e"), launcher="setsid")
        self.d.schedule()
        self.assertEqual(self.frozen(), ["timed/e"])

    def test_a_job_that_did_not_opt_in_never_freezes(self):
        self.fill()
        self.pending("plain", "check", 2, jp=9, preempt=False)
        self.d.schedule()
        self.assertEqual((self.launched, self.frozen()), ([], []))
        self.assertIn("(reserved)", self.row("plain", "check")["reason"])
        self.assertNotIn("preempt", self.row("plain", "check")["reason"])

    def test_est_h_above_the_cap_or_missing_cannot_preempt(self):
        self.fill()
        self.pending("long", "check", 2, est_h=CAP_H * 2)
        self.pending("unknown", "check", 2, est_h=None, submitted=3)
        self.d.schedule()
        self.assertEqual((self.launched, self.frozen()), ([], []))
        self.assertIn("preempt_max_est_h", self.row("long", "check")["reason"])
        self.assertIn("no est_h", self.row("unknown", "check")["reason"])

    def test_nearly_done_tasks_are_frozen_last(self):
        hour = 3600
        self.running("bulk", "ending", 2, group=0, est_h=1, started=self.now[0] - hour + 60)
        self.running("bulk", "fresh", 2, group=0, est_h=1)
        self.running("higher", "other", 4, group=1, jp=9)
        self.pending("short", "check", 2, l3=False)
        self.d.schedule()
        self.assertEqual(self.frozen(), ["bulk/fresh"])

    def test_a_failed_freeze_undoes_the_attempt_and_launches_nothing(self):
        self.fill()
        self.freezer.refuse = {"u-bulk-g0t0", "u-bulk-g0t1", "u-bulk-g1t0", "u-bulk-g1t1"}
        self.pending("short", "check", 2)
        self.d.schedule()
        self.assertEqual((self.launched, self.frozen()), ([], []))
        self.assertTrue(self.events("freeze-failed"))
        self.assertEqual(self.freezer.calls[-1][0], "thaw")     # the failed victim is thawed and cleared
        calls = len(self.freezer.calls)
        self.d.schedule()                                       # no retry storm on the next tick
        self.assertEqual(len(self.freezer.calls), calls)
        self.assertIn("freeze failed", self.row("short", "check")["reason"])


class AccountingTests(PreemptCase):
    def test_frozen_memory_counts_threads_do_not_and_others_cannot_take_them(self):
        self.fill()
        self.pending("short", "check", 2)
        self.d.schedule()
        usage = self.d.usage()["desktop"]
        # Every running row is still charged for tasks that may not preempt (old capacity) ...
        self.assertEqual(usage.mem, 5)
        self.assertEqual(usage.threads, 10)
        # ... while a preempting task above the frozen one sees its threads free, its memory held.
        self.d.preempt.begin()
        host = self.d.inv.hosts["desktop"]
        view = self.d.preempt.view(usage, host, 5)
        self.assertEqual((view.threads, view.mem), (8, 5))
        self.assertIs(self.d.preempt.view(usage, host, 0), usage)
        # A non-preempting task never lands in the frozen task's threads.
        self.end("short", "check")
        self.pending("plain", "fill", 2, jp=9, preempt=False)
        before = len(self.launched)
        with patch.object(self.d.preempt, "thaw_pass"):
            self.d.schedule()
        self.assertEqual(len(self.launched), before)

    def test_memory_bound_task_never_freezes(self):
        self.running("bulk", "big", 2, group=0, mem_gb=14)
        self.running("bulk", "small", 2, group=1)
        self.pending("short", "check", 4, mem_gb=4)
        self.d.schedule()
        self.assertEqual((self.launched, self.frozen()), ([], []))

    def test_l3_victims_come_from_the_group_the_task_needs(self):
        self.running("bulk", "g0", 4, group=0)
        self.running("bulk", "g1a", 2, group=1)
        self.running("bulk", "g1b", 2, group=1)
        self.pending("short", "check", 3)
        self.d.schedule()
        frozen = self.frozen()
        self.assertEqual(frozen, ["bulk/g0"])        # one task frees a group; two would be needed in g1
        self.assertEqual(self.launched[0][3], 0)

    def test_external_load_does_not_count_frozen_threads(self):
        self.running("bulk", "a", 2)
        self.running("bulk", "b", 2)
        rows = self.d.store.q("SELECT spec, live FROM tasks")
        self.assertEqual(own_threads(rows, self.now[0]), 4)
        live = json.loads(self.row("bulk", "a")["live"])
        live["frozen"] = dict(at=self.now[0], by=["x", "y"])
        self.d.store.update("tasks", dict(job="bulk", name="a"), live=json.dumps(live))
        rows = self.d.store.q("SELECT spec, live FROM tasks")
        self.assertEqual(own_threads(rows, self.now[0]), 4)                # loadavg has not decayed yet
        self.assertAlmostEqual(own_threads(rows, self.now[0] + 3600), 2)   # long frozen: not runnable


class ClockTests(PreemptCase):
    def freeze_one(self):
        self.fill()
        for row in self.d.store.q("SELECT name FROM tasks WHERE job='bulk'"):
            spec = json.loads(self.row("bulk", row["name"])["spec"])
            spec["liveness"] = dict(stall_min=1, paths=["nothing/*"])
            self.d.store.update("tasks", dict(job="bulk", name=row["name"]), spec=json.dumps(spec))
        self.pending("short", "check", 2)
        self.d.schedule()
        name = self.frozen()[0].split("/")[1]
        for row in self.d.store.q("SELECT name, spec FROM tasks WHERE job='bulk' AND name<>?", name):
            spec = json.loads(row["spec"])
            spec["liveness"] = None    # only the frozen task would stall
            self.d.store.update("tasks", dict(job="bulk", name=row["name"]), spec=json.dumps(spec))
        return name

    def test_frozen_task_is_never_stalled_and_its_timer_moves_on(self):
        name = self.freeze_one()
        since = json.loads(self.row("bulk", name)["live"])["since"]
        self.now[0] += 3600
        self.d.cadence()
        self.assertEqual(self.row("bulk", name)["state"], "running")
        self.assertFalse(self.events("task-stalled"))
        self.end("short", "check")
        self.d.schedule()                     # thaws
        live = json.loads(self.row("bulk", name)["live"])
        self.assertNotIn("frozen", live)
        self.assertEqual(live["since"], since + 3600)
        self.assertEqual(live["frozen_s"], 3600)

    def test_quick_deadline_extends_by_frozen_time(self):
        self.running("q", "t", 1, quick=True, timeout_h=0.25)
        live = dict(since=self.now[0], frozen_s=600.0)
        self.d.store.update("tasks", dict(job="q", name="t"), live=json.dumps(live))
        stops = []
        self.d.stop_task = lambda row, state, reason: stops.append(reason)
        self.d.after_task = lambda *a: None
        self.now[0] += 0.25 * 3600 + 60       # past the cap in wall time, not in run time
        self.d.quick_timeouts()
        self.assertEqual(stops, [])
        self.now[0] += 600
        self.d.quick_timeouts()
        self.assertEqual(len(stops), 1)


class ThawTests(PreemptCase):
    def test_thaw_on_success_failure_and_cancel(self):
        for outcome in ("done", "failed", "cancelled"):
            with self.subTest(outcome=outcome):
                self.d.store.x("DELETE FROM tasks")
                self.d.store.x("DELETE FROM jobs")
                self.fill()
                self.pending("short", "check", 2)
                self.d.schedule()
                self.assertEqual(len(self.frozen()), 1)
                self.d.schedule()                  # still running: stays frozen
                self.assertEqual(len(self.frozen()), 1)
                if outcome == "cancelled":
                    self.d.cancel("short")
                else:
                    self.end("short", "check", outcome)
                self.d.schedule()
                self.assertEqual(self.frozen(), [])
                self.assertFalse(self.freezer.frozen)
                self.assertTrue(self.events("task-thawed"))

    def test_thaw_waits_for_capacity_while_the_freezer_runs(self):
        self.fill()
        self.pending("short", "check", 2)
        self.d.schedule()
        victim = self.frozen()[0]
        host = self.d.inv.hosts["desktop"]
        host.external_load, host.external_threads = True, 0
        # Another task in the frozen group ends: real capacity is back, the freezer still runs.
        sibling = [n for n in ("g0t0", "g0t1", "g1t0", "g1t1")
                   if self.row("bulk", n)["grp"] == self.launched[0][3] and f"bulk/{n}" != victim]
        self.end("bulk", sibling[0])
        self.d.schedule()
        self.assertEqual(self.frozen(), [])
        self.assertIn("capacity", self.events("task-thawed")[-1]["reason"])

    def test_max_freeze_thaws_regardless_and_tells_the_freezer(self):
        self.fill()
        self.pending("short", "check", 2)
        self.d.schedule()
        victim = self.frozen()[0]
        self.now[0] += MAX_FREEZE_H * 3600 + 1
        self.d.schedule()
        self.assertEqual(self.frozen(), [])
        expired = self.events("preempt-expired")
        self.assertEqual((expired[0]["job"], expired[0]["victim_task"]), ("short", victim.split("/")[1]))
        self.assertIn("preempt-expired", cli.WAKE)
        # It has had its share: it is never frozen again.
        self.pending("again", "check", 2, jp=6)
        self.d.schedule()
        self.assertNotIn(victim, self.frozen())

    def test_stopping_a_frozen_task_thaws_it_first(self):
        for launcher in (SystemdLauncher, SetsidLauncher):
            with self.subTest(launcher=launcher.name):
                scripts = []

                class Transport:
                    remote = True

                    def run(self, script, timeout=60):
                        scripts.append(script)
                        return subprocess.CompletedProcess([], 0, "", "")

                launcher(Transport()).stop("u", "/lab")
                script = scripts[0]
                thaw = "thaw" if launcher is SystemdLauncher else "-CONT"
                stop = "stop" if launcher is SystemdLauncher else "kill -TERM"
                self.assertLess(script.index(thaw), script.index(stop))


class RestartTests(PreemptCase):
    def test_restart_keeps_frozen_state_and_never_orphans(self):
        self.running("bulk", "a", 2, group=0)
        self.running("bulk", "b", 2, group=0)
        self.running("bulk", "c", 2, group=1)
        self.running("bulk", "free", 1, group=1, launcher="setsid")   # an unrecorded freeze must not survive
        self.pending("short", "check", 2)
        self.d.schedule()
        victim = self.frozen()
        self.assertEqual(len(victim), 1)
        # labd restarts: the record is in sqlite; startup re-asserts it and thaws everything else.
        self.freezer.calls.clear()
        self.d = self.make_daemon()
        self.d.preempt.reconcile()
        self.assertEqual(self.frozen(), victim)
        verbs = dict(self.freezer.calls)
        self.assertEqual(verbs["freeze"], [self.row(*victim[0].split("/"))["unit"]])
        self.assertIn("u-bulk-free", verbs["thaw"])
        self.assertTrue(self.events("frozen-reconciled"))
        # The preempting task ends while labd is down; the first pass after start thaws.
        self.end("short", "check")
        self.d.schedule()
        self.assertEqual(self.frozen(), [])


class CliTests(PreemptCase):
    def lab(self, *argv):
        output = io.StringIO()
        with contextlib.redirect_stdout(output), contextlib.redirect_stderr(output):
            code = cli.main(["--state", str(self.paths.state), "--cache", str(self.paths.cache),
                             "--runs", str(self.paths.runs), "--hosts", str(self.paths.hosts), *argv])
        return code, output.getvalue()

    def test_priority_command_makes_a_queued_job_preempt(self):
        self.fill()
        self.pending("queued", "check", 2, jp=0, preempt=False)
        self.d.schedule()
        self.assertEqual(self.launched, [])
        code, out = self.lab("priority", "queued", "5", "--preempt")
        self.assertEqual(code, 0, out)
        self.d.controls()
        row = self.d.store.one("SELECT priority, spec FROM jobs WHERE id='queued'")
        self.assertEqual((row["priority"], json.loads(row["spec"])["preempt"]), (5, True))
        self.assertTrue(self.events("priority-changed"))
        self.d.schedule()
        self.assertEqual(self.launched[0][:2], ("queued", "check"))
        code, out = self.lab("status")
        self.assertIn("FROZEN", out)
        self.assertIn("by queued/check", out)
        self.assertIn("1 frozen (2 threads)", out)

    def test_priority_warns_about_tasks_that_cannot_preempt(self):
        self.pending("long", "check", 2, jp=0, preempt=False, est_h=CAP_H * 3)
        code, out = self.lab("priority", "long", "5", "--preempt")
        self.assertEqual(code, 0)
        self.assertIn("warning", out)
        self.assertNotEqual(self.lab("priority", "nope", "5")[0], 0)


class SetsidSignalTests(unittest.TestCase):
    """The setsid launcher's freeze on a real local process tree: taskwrap + its child session."""

    def test_stop_and_continue_the_child_session(self):
        temp = tempfile.TemporaryDirectory(prefix=".preempt-setsid-", dir=REPO)
        self.addCleanup(temp.cleanup)
        lab = Path(temp.name) / "lab"
        lab.mkdir()
        spec = dict(argv=["sh", "-c", "sleep 60 & sleep 60; wait"], cwd=temp.name, env={}, lab_dir=str(lab),
                    stdout=str(lab / "out.log"), stderr=str(lab / "err.log"), group=None, cpus=None,
                    idle=False, rlimit_as_gb=None, run_study=str(REPO / "scripts/run-study.py"), hidden_script=None)
        (lab / "launch.json").write_text(json.dumps(spec))
        launcher = SetsidLauncher(LocalTransport(), sys.executable)
        taskwrap = REPO / "scripts/lab/labkit/taskwrap.py"
        launcher.start("unit", lab / "launch.json", lab, temp.name, taskwrap=taskwrap)
        self.addCleanup(launcher.stop, "unit", str(lab))
        until(lambda: (lab / "pid.json").exists())
        child = json.loads((lab / "pid.json").read_text())["child"]

        def states():
            found = {}
            for proc in Path("/proc").glob("[0-9]*"):
                try:
                    stat = (proc / "stat").read_text()
                except OSError:
                    continue
                fields = stat[stat.rindex(")") + 2:].split()
                if int(fields[3]) == child:            # session id
                    found[int(proc.name)] = fields[0]
            return found

        until(lambda: len(states()) >= 3)              # sh and both sleeps (no fixed start-up sleep)
        self.assertEqual(launcher.freeze([("unit", str(lab))]), {"unit": True})
        self.assertGreaterEqual(len(states()), 2)
        self.assertTrue(all(state == "T" for state in states().values()), states())
        self.assertEqual(launcher.poll([("unit", str(lab))])["unit"], (None, True))   # still alive
        self.assertEqual(launcher.thaw([("unit", str(lab))]), {"unit": True})
        self.assertFalse(any(state == "T" for state in states().values()), states())
        launcher.freeze([("unit", str(lab))])
        launcher.stop("unit", str(lab))                 # continues, then terminates
        until(lambda: (lab / "rc.json").exists())
        self.assertTrue((lab / "rc.json").exists())
        self.assertEqual(launcher.thaw([("unit", str(lab))]), {"unit": True})   # gone counts as thawed


def until(predicate, timeout=120):
    """Wait on a condition; the deadline only bounds a hang, so load slows this, never fails it."""
    deadline = time.monotonic() + timeout
    while not predicate():
        if time.monotonic() > deadline:
            raise AssertionError("condition not reached in time")
        time.sleep(0.02)


if __name__ == "__main__":
    unittest.main()

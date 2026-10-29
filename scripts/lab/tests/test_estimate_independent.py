"""Independent LAB-ESTIMATE checks: `lab estimate JOB[/TASK] --left H`.

Expectations come from the brief and scripts/lab/README.md (Scheduling), worked by hand; not
from test_estimate.py. Fake clocks, fake hosts and launchers, disposable sqlite under the repo
(the fixtures of test_overdue.py, test_preempt.py and test_history_independent.py). Never the
live labd, its state dir or its sqlite.
"""

import contextlib
import datetime
import io
import json
import time
import unittest
from unittest.mock import patch

import pytest

import test_fair
import test_overdue
import test_preempt
from test_history_independent import make_lab  # noqa: F401 - pytest fixture
from labkit import cli
from labkit.core import Task
from labkit.daemon import Daemon
from labkit.learn import Estimate
from labkit.store import read_events, spool

HOUR = 3600


def events(paths, name):
    return [r for r in read_events(paths.events)[0] if r["event"] == name]


def stamp(text):
    return datetime.datetime.fromisoformat(text).timestamp()


class Scheduler(unittest.TestCase):
    """test_overdue's fixture: 28-thread desktop in two 14-thread L3 groups, 30-minute slide."""
    task = test_fair.FairTests.task
    launch = test_overdue.OverdueTests.launch
    overdue_pair = test_overdue.OverdueTests.overdue_pair
    deadline = test_overdue.OverdueTests.deadline

    def setUp(self):
        test_overdue.OverdueTests.setUp(self)

    def lab(self, *argv):
        out = io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
            code = cli.main(["--state", str(self.paths.state), "--cache", str(self.paths.cache),
                             "--runs", str(self.paths.runs), "--hosts", str(self.paths.hosts), *argv])
        return code, out.getvalue()

    def control(self, target, left_h):
        spool(self.paths, "control", dict(op="estimate", target=target, left_h=left_h), f"{self.now}-estimate")
        self.d.controls()

    def ends(self, daemon=None):
        """The scheduler's running ends on desktop, by task name (after the slide)."""
        daemon = daemon or self.d
        running, _ = daemon.running_ends(daemon.host("desktop"), self.now)
        return {task.name: end for task, _, end in running}

    def lives(self):
        return {(r["job"], r["name"]): (r["live"], r["spec"]) for r in self.d.store.q("SELECT * FROM tasks")}

    def test_job_estimate_goes_through_the_spool_to_each_running_task_only(self):
        self.task("busy", "a", state="running", threads=2, est_h=16, started=self.now - 1 * HOUR)
        self.task("busy", "b", state="running", threads=2, est_h=16, started=self.now - 2 * HOUR)
        self.task("busy", "c", threads=2, est_h=1)
        self.assertEqual(self.ends(), dict(a=self.now + 15 * HOUR, b=self.now + 14 * HOUR))
        code, out = self.lab("estimate", "busy", "--left", "3")
        self.assertEqual(code, 0, out)
        # Queued, not applied by the CLI: nothing changes until labd reads its control spool.
        self.assertEqual(len(list((self.paths.state / "control").glob("*.json"))), 1)
        self.assertEqual(self.ends(), dict(a=self.now + 15 * HOUR, b=self.now + 14 * HOUR))
        self.d.controls()
        self.assertEqual(self.ends(), dict(a=self.now + 3 * HOUR, b=self.now + 3 * HOUR))
        pending = self.d.store.one("SELECT live FROM tasks WHERE job='busy' AND name='c'")
        self.assertNotIn("estimate", json.loads(pending["live"] or "{}"))
        got = {e["task"]: e for e in events(self.paths, "estimate-set")}
        self.assertEqual(sorted(got), ["a", "b"])
        for name, old in (("a", self.now + 15 * HOUR), ("b", self.now + 14 * HOUR)):
            self.assertEqual((got[name]["job"], got[name]["left_h"]), ("busy", 3))
            self.assertAlmostEqual(stamp(got[name]["was"]), old, delta=1)

    def test_estimate_survives_a_restart_on_the_same_state_dir(self):
        self.task("busy", "run", state="running", threads=2, est_h=16, started=self.now - HOUR)
        self.control("busy/run", 6)
        self.d.store.db.close()
        again = Daemon(self.paths, self.d.inv, kinds={}, clock=lambda: self.now)
        self.addCleanup(again.store.db.close)
        self.addCleanup(again.pool.shutdown)
        self.now += HOUR
        self.assertEqual(self.ends(again), dict(run=self.now + 5 * HOUR))

    def test_estimate_wins_over_est_h_and_learned_eta_due_or_not(self):
        cases = [  # (est_h, hours since start, learned eta from start or None)
            ("est_h ahead", 16, 1, None), ("est_h overdue", 9, 10.6, None),
            ("learned ahead", 16, 1, 10.0), ("learned overdue", 16, 1, 0.5)]
        for label, est_h, elapsed, eta in cases:
            with self.subTest(label):
                job = label.replace(" ", "-")
                self.task(job, "run", state="running", threads=1, est_h=est_h, started=self.now - elapsed * HOUR)
                learned = Estimate(eta_h=eta, level="key@host") if eta is not None else Estimate()
                end = lambda: self.d.predicted_end(row(), self.d.running_task(row()), "desktop", self.now)
                row = lambda: self.d.store.one("SELECT * FROM tasks WHERE job=?", job)
                with patch.object(self.d, "learned", return_value=learned):
                    self.assertNotAlmostEqual(end(), self.now + 3 * HOUR, delta=60)   # the arms differ
                    self.control(job, 3)
                    self.assertEqual(end(), self.now + 3 * HOUR)

    def test_later_estimate_replaces_earlier_and_the_slide_returns_after_the_set_end(self):
        reserved = self.overdue_pair()
        start = self.now
        self.control("busy", 1)
        self.now += HOUR / 2
        self.control("busy", 5)
        self.assertEqual(self.deadline(reserved), start + 5.5 * HOUR)
        self.now = start + HOUR + 60          # past the first estimate's end: the later one holds
        self.assertEqual(self.deadline(reserved), start + 5.5 * HOUR)
        self.now = start + 5.5 * HOUR + 60    # past the set end: now + overdue_grace_min again
        self.assertEqual(self.deadline(reserved), self.now + self.grace_min * 60)
        self.now += HOUR
        self.assertEqual(self.deadline(reserved), self.now + self.grace_min * 60)

    def test_backfill_ending_by_the_set_end_starts_where_the_slide_blocked_it(self):
        reserved = self.overdue_pair()
        # Each 7-thread L3 backfill would leave no group room for the reserved 8-thread instances,
        # so it may run only if it ends by the reserved start.
        self.task("fits", "run", submitted=3, threads=7, l3=True, est_h=2)
        self.task("toolong", "run", submitted=4, threads=7, l3=True, est_h=6)
        self.d.schedule()
        self.assertEqual(self.launched, [])   # the 30-minute slide blocks both
        self.control("busy", 5)
        self.assertEqual(self.deadline(reserved), self.now + 5 * HOUR)
        self.d.schedule()
        self.assertEqual(self.launched, [("fits", "run", "desktop")])
        self.assertEqual(self.d.store.one("SELECT state FROM tasks WHERE job='toolong'")["state"], "pending")

    def test_refused_estimates_set_nothing(self):
        self.task("busy", "run", state="running", threads=2, est_h=16, started=self.now - HOUR)
        self.task("busy", "queued", threads=2, est_h=1)
        self.task("idle", "queued", threads=2, est_h=1)
        self.task("over", "run", state="done", threads=2, est_h=1)
        self.d.store.x("UPDATE jobs SET state='done' WHERE id='over'")
        before, end = self.lives(), self.ends()
        refused = [("busy", 0), ("busy", -1), ("busy", float("nan")), ("busy", float("inf")),
                   ("nope", 3), ("over", 3), ("over/run", 3), ("busy/nope", 3), ("busy/queued", 3), ("idle", 3)]
        for target, left in refused:
            with self.subTest(cli=(target, left)):
                code, out = self.lab("estimate", target, "--left", repr(left))
                self.assertNotEqual(code, 0, out)
        self.assertEqual(list((self.paths.state / "control").glob("*.json")), [])
        for target, left in refused:   # labd refuses on its own too (state may change after the CLI checked)
            self.control(target, left)
        self.assertEqual(len(events(self.paths, "control-error")), len(refused))
        self.assertEqual(events(self.paths, "estimate-set"), [])
        self.assertEqual((self.lives(), self.ends()), (before, end))

    def test_status_shows_a_set_estimate_and_plain_overdue_by_how_much(self):
        real = time.time()
        self.task("set", "run", state="running", threads=2, est_h=16, started=real - 20 * HOUR)
        self.task("plain", "run", state="running", threads=2, est_h=16, started=real - 16.5 * HOUR)
        self.d.clock = lambda: real   # the CLI reads wall time
        self.control("set/run", 15)
        code, out = self.lab("status")
        self.assertEqual(code, 0, out)
        line = {job: next(l for l in out.splitlines() if f"{job}/run" in l) for job in ("set", "plain")}
        self.assertIn("15.0h (set)", line["set"])
        self.assertIn("overdue 30m", line["plain"])
        self.assertNotRegex(line["plain"], r"\b0m\b")


class Frozen(test_preempt.PreemptCase):
    """test_preempt's fixture: a fake freezer, 8 threads in two 4-thread groups, preempt cap 1 h."""

    def control(self, op, target, **extra):
        spool(self.paths, "control", dict(op=op, target=target, **extra), f"{self.now[0]}-{op}")
        self.d.controls()

    def end_of(self, job, name):
        row = self.row(job, name)
        return self.d.predicted_end(row, self.d.running_task(row), "desktop", self.now[0])

    def test_only_frozen_time_after_the_estimate_moves_its_end(self):
        self.running("busy", "run", 2, est_h=30, started=self.now[0] - 20 * HOUR)
        self.control("pause", "busy/run")
        self.now[0] += 2 * HOUR                          # frozen 2 h before the estimate
        self.control("resume", "busy/run")
        self.assertFalse(self.frozen())
        set_at = self.now[0]
        self.control("estimate", "busy/run", left_h=4)
        self.assertEqual(self.end_of("busy", "run"), set_at + 4 * HOUR)
        self.now[0] += HOUR
        self.control("pause", "busy/run")
        self.now[0] += 3 * HOUR                          # frozen 3 h after it
        self.control("resume", "busy/run")
        self.assertFalse(self.frozen())
        self.assertEqual(self.end_of("busy", "run"), set_at + 7 * HOUR)

    def test_preemption_keeps_ordering_victims_by_est_h(self):
        # By est_h, "ending" is nearly done (frozen last) and "fresh" is not; the estimates say the opposite.
        self.running("bulk", "ending", 2, group=0, est_h=1, started=self.now[0] - HOUR + 60)
        self.running("bulk", "fresh", 2, group=0, est_h=1)
        self.running("higher", "other", 4, group=1, jp=9)
        self.control("estimate", "bulk/ending", left_h=10)
        self.control("estimate", "bulk/fresh", left_h=0.01)
        self.assertEqual(len(events(self.paths, "estimate-set")), 2)
        self.pending("short", "check", 2, l3=False)
        self.d.schedule()
        self.assertEqual(self.frozen(), ["bulk/fresh"])

    def test_estimate_changes_no_admission_span_or_timeout(self):
        job = "quick"
        short = self.running(job, "short", 1, est_h=0.5, timeout_h=1, quick=True)
        self.running(job, "long", 1, est_h=0.5, timeout_h=1, quick=True)
        host = self.d.host("desktop")
        spans = lambda: [(self.d.admission_h(Task.from_dict(json.loads(self.row(job, n)["spec"])), host, job),
                          self.d.idle_h(Task.from_dict(json.loads(self.row(job, n)["spec"])), host, job, 1),
                          self.d.preempt_h(Task.from_dict(json.loads(self.row(job, n)["spec"])), job),
                          self.row(job, n)["spec"]) for n in ("short", "long")]
        before = spans()
        self.assertEqual(before[0][:3], (short.est_h,) * 3)
        self.control("estimate", f"{job}/short", left_h=0.1)
        self.control("estimate", f"{job}/long", left_h=5)
        self.assertEqual(len(events(self.paths, "estimate-set")), 2)
        self.assertEqual(spans(), before)
        self.now[0] += HOUR / 2           # past short's set end, inside the 1 h cap
        self.d.quick_timeouts()
        self.assertEqual([self.row(job, n)["state"] for n in ("short", "long")], ["running", "running"])
        self.now[0] += HOUR / 2 + 1       # past the cap: both end, long's 5 h estimate notwithstanding
        self.d.quick_timeouts()
        self.assertEqual([self.row(job, n)["state"] for n in ("short", "long")], ["failed", "failed"])


@pytest.mark.parametrize("how", ["requeue", "revive"])
def test_a_new_attempt_starts_with_no_estimate(make_lab, how):  # noqa: F811
    lab = make_lab()
    lab.add(est_h=10, retries=1 if how == "requeue" else 0)
    lab.start()
    lab.d.set_estimate("job", 2)
    first = lab.row()
    assert lab.d.predicted_end(first, lab.d.running_task(first), "home", lab.now) == lab.now + 2 * HOUR
    lab.now += HOUR
    lab.d.task_lost(first, "fixture loss")
    if how == "revive":
        assert lab.row()["state"] == "lost"
        lab.d.store.update("jobs", dict(id="job"), state="aborted")
        lab.d.revive("job")
    assert lab.row()["state"] == "pending"
    lab.now += HOUR
    again = lab.start()
    assert "estimate" not in json.loads(again["live"] or "{}")
    assert lab.d.predicted_end(again, lab.d.running_task(again), "home", lab.now) == lab.now + 10 * HOUR


def test_history_and_learning_match_an_identical_task_without_an_estimate(make_lab):  # noqa: F811
    def run(with_estimate):
        lab = make_lab()
        for index in range(3):
            name = f"run{index}"
            task = lab.add(name=name, est_h=2)
            lab.start(name=name)
            lab.now += HOUR / 2
            if with_estimate:
                lab.d.set_estimate(f"job/{name}", 9)
                assert "estimate" in json.loads(lab.row(name=name)["live"])
            lab.now += HOUR
            lab.end(name=name)
        lab.d.learner.refresh()
        lab.d.learn_memo.clear()
        rows = [{k: v for k, v in row.items() if k != "recorded"} for row in lab.rows()]
        specs = [r["spec"] for r in lab.d.store.q("SELECT spec FROM tasks ORDER BY name")]
        learned = lab.d.learned(task, "home", "job")
        return rows, specs, learned, [e["wall_s"] for e in events(lab.paths, "post-mortem")]

    plain, estimated = run(False), run(True)
    assert len(plain[0]) == 3 and all(r["outcome"] == "done" for r in plain[0])
    assert estimated == plain

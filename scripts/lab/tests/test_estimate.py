"""`lab estimate JOB[/TASK] --left H`: an operator's time left for a running task, ahead of the
learned eta and est_h in running ends (reservations and backfill), with fake launches and
isolated sqlite state (test_overdue's fixture)."""

import contextlib
import io
import json
import unittest

import test_fair
import test_overdue
from labkit import cli
from labkit.daemon import Daemon
from labkit.store import read_events, spool
from labkit.top import Dashboard

HOUR = 3600


class EstimateTests(unittest.TestCase):
    task = test_fair.FairTests.task
    launch = test_overdue.OverdueTests.launch
    overdue_pair = test_overdue.OverdueTests.overdue_pair
    deadline = test_overdue.OverdueTests.deadline

    def setUp(self):
        test_overdue.OverdueTests.setUp(self)

    def lab(self, *argv):
        output = io.StringIO()
        with contextlib.redirect_stdout(output), contextlib.redirect_stderr(output):
            code = cli.main(["--state", str(self.paths.state), "--cache", str(self.paths.cache),
                             "--runs", str(self.paths.runs), "--hosts", str(self.paths.hosts), *argv])
        return code, output.getvalue()

    def control(self, target, left_h):
        spool(self.paths, "control", dict(op="estimate", target=target, left_h=left_h), f"{self.now}-estimate")
        self.d.controls()

    def events(self, name):
        return [r for r in read_events(self.paths.events)[0] if r["event"] == name]

    def end(self, job, name, daemon=None):
        daemon = daemon or self.d
        row = daemon.store.one("SELECT * FROM tasks WHERE job=? AND name=?", job, name)
        return daemon.predicted_end(row, daemon.running_task(row), row["host"], self.now)

    def test_set_estimate_replaces_the_overdue_slide_and_admits_backfill_that_ends_by_it(self):
        reserved = self.overdue_pair()
        self.task("later", "long", submitted=3, threads=7, l3=True, est_h=2)
        self.assertEqual(self.deadline(reserved), self.now + self.grace_min * 60)
        self.d.schedule()
        self.assertEqual(self.launched, [])   # 2 h does not end within the 30-minute slide
        code, out = self.lab("estimate", "busy", "--left", "5")
        self.assertEqual(code, 0, out)
        self.d.controls()
        self.assertEqual(self.deadline(reserved), self.now + 5 * HOUR)
        self.d.schedule()
        self.assertEqual(self.launched, [("later", "long", "desktop")])
        events = self.events("estimate-set")
        self.assertEqual(sorted(e["task"] for e in events), ["long", "short"])
        self.assertTrue(all(e["job"] == "busy" and e["left_h"] == 5 and e["was_overdue"] and e["was"] != "unknown"
                            for e in events))
        # est_h stays the spec's: nothing is learned from or written over.
        spec = json.loads(self.d.store.one("SELECT spec FROM tasks WHERE job='busy' AND name='long'")["spec"])
        self.assertEqual(spec["est_h"], 9)

    def test_set_estimate_beats_est_h_that_is_not_yet_due(self):
        self.task("busy", "run", state="running", threads=4, est_h=16, started=self.now - HOUR)
        self.assertEqual(self.end("busy", "run"), self.now + 15 * HOUR)
        self.control("busy/run", 2)
        self.assertEqual(self.end("busy", "run"), self.now + 2 * HOUR)

    def test_later_estimate_replaces_earlier_and_frozen_time_after_it_extends_it(self):
        self.task("busy", "run", state="running", threads=4, est_h=16, started=self.now - 20 * HOUR)
        self.d.store.x("UPDATE tasks SET live=? WHERE job='busy'", json.dumps({"frozen_s": 3 * HOUR}))
        self.control("busy/run", 10)
        self.now += HOUR
        self.control("busy/run", 4)
        self.assertEqual(self.end("busy", "run"), self.now + 4 * HOUR)
        # Frozen before the estimate counts nothing; an hour frozen after it moves the end an hour.
        live = json.loads(self.d.store.one("SELECT live FROM tasks WHERE job='busy'")["live"])
        live["frozen_s"] += HOUR
        self.d.store.x("UPDATE tasks SET live=? WHERE job='busy'", json.dumps(live))
        self.assertEqual(self.end("busy", "run"), self.now + 5 * HOUR)

    def test_slide_applies_again_once_the_set_end_passes(self):
        reserved = self.overdue_pair()
        self.control("busy", 1)
        self.assertEqual(self.deadline(reserved), self.now + HOUR)
        self.now += HOUR + 60
        self.assertEqual(self.deadline(reserved), self.now + self.grace_min * 60)

    def test_estimate_survives_a_restart(self):
        self.task("busy", "run", state="running", threads=4, est_h=16, started=self.now - 20 * HOUR)
        self.control("busy/run", 6)
        again = Daemon(self.paths, self.d.inv, kinds={}, clock=lambda: self.now)
        self.addCleanup(again.store.db.close)
        self.addCleanup(again.pool.shutdown)
        self.assertEqual(self.end("busy", "run", again), self.now + 6 * HOUR)

    def test_refusals_set_nothing(self):
        self.task("busy", "run", state="running", threads=4, est_h=16, started=self.now - HOUR)
        self.task("busy", "queued", threads=4, est_h=1)
        self.task("idle", "queued", threads=4, est_h=1)
        self.task("over", "run", state="done", threads=4, est_h=1)
        self.d.store.x("UPDATE jobs SET state='done' WHERE id='over'")
        for argv in (["busy/queued", "--left", "3"], ["idle", "--left", "3"], ["over", "--left", "3"],
                     ["over/run", "--left", "3"], ["nope", "--left", "3"], ["busy/nope", "--left", "3"],
                     ["busy", "--left", "0"], ["busy", "--left", "-2"], ["busy", "--left", "inf"],
                     ["busy", "--left", "nan"]):
            with self.subTest(argv=argv):
                code, out = self.lab("estimate", *argv)
                self.assertNotEqual(code, 0, out)
        self.assertEqual(list((self.paths.state / "control").glob("*.json")), [])
        # The daemon refuses the same on its own (state can change after the CLI checked).
        for target, left in (("busy/queued", 3), ("idle", 3), ("over/run", 3), ("nope", 3), ("busy", 0),
                             ("busy", -1), ("busy", float("inf")), ("busy", float("nan"))):
            self.control(target, left)
        self.assertEqual(len(self.events("control-error")), 8)
        self.assertEqual(self.events("estimate-set"), [])
        for row in self.d.store.q("SELECT live FROM tasks"):
            self.assertNotIn("estimate", json.loads(row["live"] or "{}"))

    def test_status_and_top_show_set_time_and_plain_overdue(self):
        self.task("set", "run", state="running", threads=2, est_h=16, started=self.now - 20 * HOUR)
        self.task("plain", "run", state="running", threads=2, est_h=16, started=self.now - 18 * HOUR)
        self.control("set/run", 15)
        # The CLI reads wall time: anchor the estimate there.
        import time
        live = json.loads(self.d.store.one("SELECT live FROM tasks WHERE job='set'")["live"])
        live["estimate"]["at"] = time.time()
        self.d.store.x("UPDATE tasks SET live=?, started=? WHERE job='set'", json.dumps(live), time.time() - 20 * HOUR)
        self.d.store.x("UPDATE tasks SET started=? WHERE job='plain'", time.time() - 18 * HOUR)
        code, out = self.lab("status")
        self.assertEqual(code, 0, out)
        lines = {line.split("/")[0].strip(): line for line in out.splitlines() if "/run" in line}
        self.assertIn("left ~15.0h (set)", lines["set"])
        self.assertIn("left overdue 2.0h", lines["plain"])
        self.assertNotIn("0m", lines["plain"])
        dashboard = Dashboard(self.paths)
        self.addCleanup(dashboard.close)
        frame = "\n".join(dashboard.frame(width=200))
        self.assertRegex(frame, r"(?m)^  desktop.* run .*ETA ~1[45]h\d\dm \(set\)")


if __name__ == "__main__":
    unittest.main()

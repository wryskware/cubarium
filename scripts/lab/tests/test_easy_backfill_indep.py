"""Independent EASY admission checks: fake launches, explicit clocks, isolated state."""

import json
import unittest
from unittest.mock import patch

import test_fair


class EasyBackfillIndependentTests(unittest.TestCase):
    def setUp(self):
        # Borrow only the fixture, not FairTests' test methods.
        test_fair.FairTests.setUp(self)
        self.now = 10 * 3600
        self.d.clock = lambda: self.now
        self.host = self.d.host("desktop")
        self.host.cpus = 12
        self.host.groups = [list(range(6)), list(range(6, 12))]
        self.host.max_mem_gb = 64
        self.host.quick_overcommit_threads = 2

    def task(self, job, name="run", **kw):
        kw.setdefault("started", self.now)
        return test_fair.FairTests.task(self, job, name, **kw)

    def launch(self, row, task, host, group):
        self.launched.append((row["job"], task.name, group, self.now))
        self.d.store.update("tasks", dict(job=row["job"], name=task.name),
                            state="running", host=host.name, grp=group, started=self.now)
        return True

    def reset(self):
        self.d.store.x("DELETE FROM tasks")
        self.d.store.x("DELETE FROM jobs")
        self.launched.clear()
        self.now = 10 * 3600

    def deadline(self, task, memory=100):
        return self.d.reservation_start(task, self.host, memory, self.now)

    def state(self, job):
        return self.d.store.one("SELECT state FROM tasks WHERE job=?", job)["state"]

    def finish(self, job):
        self.d.store.x("UPDATE tasks SET state='done' WHERE job=?", job)

    def test_overlap_preserves_the_start_observed_without_backfill(self):
        starts = []
        for backfill in (False, True):
            with self.subTest(backfill=backfill):
                self.reset()
                self.task("busy", state="running", threads=8, est_h=1)
                reserved = self.task("reserved", threads=10, est_h=2, jp=20, submitted=2)
                if backfill:
                    self.task("backfill", threads=2, est_h=3, submitted=3)
                start = self.now + 3600
                self.assertEqual(self.deadline(reserved), start)
                self.d.schedule()
                expected = [("backfill", "run", -1, self.now)] if backfill else []
                self.assertEqual(self.launched, expected)
                self.now = start
                self.finish("busy")
                self.launched.clear()
                self.d.schedule()
                self.assertEqual(self.launched, [("reserved", "run", -1, start)])
                if backfill:
                    self.assertEqual(self.state("backfill"), "running")
                starts.append(self.launched[0][3])
        self.assertEqual(starts, [11 * 3600, 11 * 3600])

    def test_total_thread_room_does_not_replace_a_whole_l3_group(self):
        self.host.cpus = 18
        self.host.groups = [list(range(6)), list(range(6, 12)), list(range(12, 18))]
        self.task("blocker", state="running", threads=2, l3=True, group=0, est_h=1)
        for group in (1, 2):
            self.task("resident-" + str(group), state="running", threads=3,
                      l3=True, group=group, est_h=4)
        reserved = self.task("reserved", threads=6, l3=True, est_h=2, jp=20)
        self.task("backfill", threads=4, l3=True, est_h=3, submitted=2)
        self.assertEqual(self.deadline(reserved), self.now + 3600)
        # At that start, 3 + 3 + 4 + 6 <= 18, but no group can hold all six.
        self.d.schedule()
        self.assertEqual(self.launched, [])
        self.assertEqual(self.state("backfill"), "pending")

    def test_alternate_l3_group_keeps_the_reserved_group_free(self):
        self.task("blocker", state="running", threads=2, l3=True, group=0, est_h=1)
        self.task("resident", state="running", threads=2, l3=True, group=1, est_h=4)
        reserved = self.task("reserved", threads=6, l3=True, est_h=2, jp=20)
        self.task("backfill", threads=2, l3=True, est_h=3, submitted=2)
        start = self.now + 3600
        self.assertEqual(self.deadline(reserved), start)
        # Both groups fit the backfill now; group zero is the normal first choice.
        self.d.schedule()
        self.assertEqual(self.launched, [("backfill", "run", 1, self.now)])
        self.assertEqual(self.d.store.one("SELECT grp FROM tasks WHERE job='backfill'")["grp"], 1)
        self.now = start
        self.finish("blocker")
        self.launched.clear()
        self.d.schedule()
        self.assertEqual(self.launched, [("reserved", "run", 0, start)])
        self.assertEqual(self.state("backfill"), "running")

    def test_memory_shortfall_blocks_backfill_even_with_thread_room(self):
        for limit in ("host budget", "live memory"):
            with self.subTest(limit=limit):
                self.reset()
                self.host.max_mem_gb = 16 if limit == "host budget" else 64
                self.host.reserve_mem_gb = 0 if limit == "host budget" else 2
                memory = 100 if limit == "host budget" else 10
                self.task("busy", state="running", threads=8, mem_gb=8, est_h=1)
                reserved = self.task("reserved", threads=6, mem_gb=12, est_h=2, jp=20)
                self.task("backfill", threads=2, mem_gb=5, est_h=3, submitted=2)
                self.assertEqual(self.deadline(reserved, memory), self.now + 3600)
                # Future threads: 6 + 2 <= 12. Memory: 12 + 5 > 16, or
                # 10 live + 8 freed - 5 backfill - 2 reserve < 12 required.
                with patch("labkit.daemon.mem_available_gb", return_value=memory):
                    self.d.schedule()
                self.assertEqual(self.launched, [])
                self.assertEqual(self.state("backfill"), "pending")

    def test_overdue_window_slides_and_admits_a_backfill_ending_at_its_boundary(self):
        grace_min = 20
        self.d.inv.lab["overdue_grace_min"] = grace_min
        self.task("busy", state="running", threads=10, est_h=1, started=self.now - 7200)
        reserved = self.task("reserved", threads=12, est_h=2, jp=20)
        self.assertEqual(self.deadline(reserved), self.now + grace_min * 60)
        self.now += grace_min * 60 + 1
        self.assertEqual(self.deadline(reserved), self.now + grace_min * 60)
        self.task("too-long", threads=2, est_h=(grace_min + 1) / 60, jp=1, submitted=2)
        self.task("boundary", threads=2, est_h=grace_min / 60, submitted=3)
        self.d.schedule()
        self.assertEqual(self.launched, [("boundary", "run", -1, self.now)])
        self.assertEqual(self.state("too-long"), "pending")

    def test_backfill_must_preserve_the_second_reservation_too(self):
        self.task("early-release", state="running", threads=4, est_h=1)
        self.task("late-release", state="running", threads=4, est_h=2)
        # Reverse submission order makes priority, rather than FIFO, decide admission.
        self.task("backfill", threads=2, est_h=3, submitted=1)
        second = self.task("second", threads=11, est_h=2, jp=10, submitted=2)
        first = self.task("first", threads=6, est_h=.25, jp=20, submitted=3)
        self.assertEqual(self.deadline(first), self.now + 3600)
        self.assertEqual(self.deadline(second), self.now + 7200)
        # Safe for first: 4 + 2 + 6 == 12. Delays second: 2 + 11 > 12.
        self.d.schedule()
        self.assertEqual(self.launched, [])
        self.assertEqual(self.state("backfill"), "pending")
        self.now += 3600
        self.finish("early-release")
        self.d.schedule()
        self.assertEqual(self.launched, [("first", "run", -1, self.now)])
        self.now += 3600
        self.finish("first")  # Its quarter-hour estimate elapsed before the second release.
        self.finish("late-release")
        self.launched.clear()
        self.d.schedule()
        self.assertEqual(self.launched, [("second", "run", -1, self.now)])

    def test_higher_priority_waiter_keeps_admission_when_threads_free(self):
        self.task("busy", state="running", threads=8, est_h=1)
        self.task("lower", threads=3, est_h=3, submitted=1)
        reserved = self.task("higher", threads=12, est_h=2, jp=20, submitted=2)
        start = self.now + 3600
        self.assertEqual(self.deadline(reserved), start)
        self.d.schedule()
        self.assertEqual(self.launched, [])
        self.now = start
        self.finish("busy")
        self.d.schedule()
        self.assertEqual(self.launched, [("higher", "run", -1, start)])
        self.assertEqual(self.state("lower"), "pending")

    def test_unknown_start_admits_only_quick_tasks(self):
        for kind in ("unestimated", "frozen"):
            with self.subTest(kind=kind):
                self.reset()
                self.task("busy", state="running", threads=10,
                          est_h=None if kind == "unestimated" else 1)
                if kind == "frozen":
                    self.d.store.x("UPDATE tasks SET live=? WHERE job='busy'",
                                   json.dumps({"frozen": {"at": self.now}}))
                reserved = self.task("reserved", threads=12, est_h=2, jp=20)
                self.task("ordinary", threads=1, est_h=.01, jp=1, submitted=2)
                self.task("quick", threads=1, est_h=.01, quick=True, submitted=3)
                self.assertIsNone(self.deadline(reserved))
                # Thawing is outside admission and must never contact a real launcher here.
                with patch.object(self.d.preempt, "thaw_pass"):
                    self.d.schedule()
                self.assertEqual(self.launched, [("quick", "run", -1, self.now)])
                self.assertEqual(self.state("ordinary"), "pending")

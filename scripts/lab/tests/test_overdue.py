"""Sliding overdue reservations with fake launches, hosts and isolated sqlite state."""

import json
import math
import unittest

import test_fair


class OverdueTests(unittest.TestCase):
    task = test_fair.FairTests.task

    def setUp(self):
        test_fair.FairTests.setUp(self)
        self.now = 12 * 3600
        self.d.clock = lambda: self.now
        host = self.d.host("desktop")
        host.cpus = 28
        host.groups = [list(range(14)), list(range(14, 28))]
        # A 0.4-hour task needs 24 minutes; exercise a configurable 30-minute window.
        self.grace_min = 30
        self.d.inv.lab["overdue_grace_min"] = self.grace_min

    def launch(self, row, task, host, group):
        result = test_fair.FairTests.launch(self, row, task, host, group)
        self.d.store.update("tasks", dict(job=row["job"], name=task.name), started=self.now)
        return result

    def overdue_pair(self):
        for name, estimate, elapsed, group in (("long", 9, 10.6, 0), ("short", 1, 1.3, 1)):
            self.task("busy", name, state="running", threads=7, l3=True, group=group,
                      est_h=estimate, started=self.now - elapsed * 3600)
        # Two 8-thread instances; a single 16-thread instance cannot fit a 14-thread group.
        return self.task("first", "reserved", submitted=2, threads=16, l3=True, instances=2)

    def deadline(self, task):
        return self.d.reservation_start(task, self.d.host("desktop"), 100, self.now)

    def test_overdue_backfill_window_and_reserved_task_starts_first_when_room_frees(self):
        reserved = self.overdue_pair()
        # Seven threads in one group would leave neither group room for an 8-thread instance at the
        # reserved start, so the long task may start only if it ends by then (the window).
        self.task("later", "long", submitted=3, threads=7, l3=True, est_h=2)
        self.task("later", "short", threads=4, est_h=.4)
        self.assertEqual(self.deadline(reserved), self.now + self.grace_min * 60)

        self.d.schedule()
        self.assertEqual(self.launched, [("later", "short", "desktop")])
        self.assertIn("(reserved)", self.d.store.one(
            "SELECT reason FROM tasks WHERE job='first'")["reason"])

        self.d.store.x("UPDATE tasks SET state='done' WHERE job='busy'")
        self.task("new", "long", submitted=4, threads=4, est_h=2)
        self.launched.clear()
        self.d.schedule()
        # The reserved task starts first. Beside its instances (8 + 8) and short's 4 floating no
        # group has 7 more, so later/long now reserves; with the reserved task unestimated that
        # start is unknown, and the newcomer may not backfill past an unknown start.
        self.assertEqual(self.launched, [("first", "reserved", "desktop")])
        self.assertIn("(reserved)", self.d.store.one(
            "SELECT reason FROM tasks WHERE job='later' AND name='long'")["reason"])

    def test_deadline_slides_each_pass_and_estimate_at_now_is_overdue(self):
        reserved = self.overdue_pair()
        self.assertEqual(self.deadline(reserved), self.now + self.grace_min * 60)
        self.now += self.grace_min * 60 + 1
        self.assertEqual(self.deadline(reserved), self.now + self.grace_min * 60)
        self.d.inv.lab["overdue_grace_min"] = 10
        self.assertEqual(self.deadline(reserved), self.now + 10 * 60)
        self.d.store.x("UPDATE tasks SET started=? WHERE job='busy' AND name='short'", self.now - 3600)
        self.assertEqual(self.deadline(reserved), self.now + 10 * 60)

    def test_default_grace_provides_a_finite_backfill_window(self):
        reserved = self.overdue_pair()
        del self.d.inv.lab["overdue_grace_min"]
        deadline = self.deadline(reserved)
        self.assertTrue(math.isfinite(deadline))
        self.assertGreater(deadline, self.now)
        window_h = (deadline - self.now) / 3600
        self.task("later", "long", submitted=3, threads=7, l3=True, est_h=window_h * 2)
        self.task("later", "short", threads=4, est_h=window_h / 2)
        self.d.schedule()
        self.assertEqual(self.launched, [("later", "short", "desktop")])

    def test_frozen_and_paused_tasks_keep_unknown_ends(self):
        reserved = self.overdue_pair()
        # This task creates a future release event against which retained charges are checked.
        self.task("other", "future", state="running", threads=1, est_h=1, started=self.now)
        for frozen in ({"at": self.now}, {"at": self.now, "paused": {"at": self.now}}):
            with self.subTest(frozen=frozen):
                self.d.store.x("UPDATE tasks SET live=? WHERE job='busy'",
                               json.dumps({"frozen": frozen}))
                if "paused" in frozen:
                    # Paused tasks release threads, but their memory remains charged forever.
                    reserved.mem_gb = self.d.host("desktop").max_mem_gb
                self.assertIsNone(self.deadline(reserved))

    def test_previous_freeze_extends_estimate_before_overdue_grace_applies(self):
        reserved = self.overdue_pair()
        # Both tasks would be overdue without the accumulated two-hour freeze.
        self.d.store.x("UPDATE tasks SET live=? WHERE job='busy'", json.dumps({"frozen_s": 2 * 3600}))
        # The short task's adjusted end is 1.7 hours away; both groups need to clear.
        self.assertAlmostEqual(self.deadline(reserved), self.now + 1.7 * 3600)

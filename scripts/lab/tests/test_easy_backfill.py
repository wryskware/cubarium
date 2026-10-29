"""EASY backfill on a reserved host: a long task may start when the reserved task still fits at its
reserved start with the backfill still running (the 2026-10-28 eidolon stall).

Shape of the stall: eidolon, 24 threads in two 12-thread L3 groups. A 6-instance batch (3 threads
each, est 4 h) ran 8.4 h with 3 instances released, still holding g0 3 and g1 6. A 12-thread task
reserved the host for one whole group; its start slid to now + overdue_grace_min for as long as the
batch overran, so the old rule (end before every reserved start) refused every 3-thread 20 h task
and the host ran 9/24 threads for 10 h.

Hand-worked expectations (fixed clock, fake launches, isolated sqlite; fixture from test_fair):
  now: g0 9 free, g1 6 free. The reserved task needs one empty group at its start, so backfills
  may fill only one group: g0 takes 3 of them (9 threads), g1 would take 2. Three place, all in g0.
  When the batch ends, the reserved task starts at once in g1, and the fourth backfill fits g0.
"""

import json
from pathlib import Path
import unittest
from unittest.mock import patch

import test_fair

HOUR = 3600


class EasyBackfillTests(unittest.TestCase):
    task = test_fair.FairTests.task
    launch_base = test_fair.FairTests.launch

    def setUp(self):
        test_fair.FairTests.setUp(self)
        self.now = 40 * HOUR
        self.d.clock = lambda: self.now
        host = self.d.host("desktop")
        host.cpus, host.max_cpu_fraction, host.reserve_cpus, host.max_mem_gb = 24, 1, 0, 256
        host.groups = [list(range(12)), list(range(12, 24))]
        self.d.inv.lab["overdue_grace_min"] = 30
        self.groups = {}

    def launch(self, row, task, host, group):
        self.groups[(row["job"], task.name)] = group
        result = self.launch_base(row, task, host, group)
        self.d.store.update("tasks", dict(job=row["job"], name=task.name), started=self.now)
        return result

    def reason(self, job, name):
        return self.d.store.one("SELECT reason FROM tasks WHERE job=? AND name=?", job, name)["reason"] or ""

    def overdue(self, job, name, group, released, threads, instances, started_h_ago=8.4, est_h=4):
        task = self.task(job, name, state="running", threads=threads, instances=instances, l3=True,
                         group=json.dumps(group), est_h=est_h, started=self.now - started_h_ago * HOUR)
        out = self.d.store.one("SELECT out FROM jobs WHERE id=?", job)["out"]
        lab = Path(out) / ".lab" / name
        lab.mkdir(parents=True, exist_ok=True)
        (lab / "released.json").write_text(json.dumps({"released": released}))
        return task

    def eidolon_case(self):
        # 6 instances of 3 threads, g0 g0 g0 g1 g1 g1; instances 0, 1 (g0) and 3 (g1) released:
        # it still holds g0 3 and g1 6.
        self.overdue("batch", "slow", [0, 0, 0, 1, 1, 1], [0, 1, 3], threads=18, instances=6)
        self.task("timers", "sim", submitted=2, threads=12, l3=True, est_h=14)
        for index in range(4):
            self.task("crowns", f"c{index}", submitted=3, threads=3, l3=True, est_h=20)

    def test_long_backfill_fills_one_group_and_reserved_task_starts_when_overdue_batch_ends(self):
        self.eidolon_case()
        self.d.schedule()
        # Old rule: nothing (20 h never ends by now + 30 min). New: three, all in one group.
        self.assertEqual(self.launched, [("crowns", f"c{i}", "desktop") for i in range(3)])
        self.assertEqual({self.groups[("crowns", f"c{i}")] for i in range(3)}, {0})
        self.assertIn("(reserved)", self.reason("timers", "sim"))
        self.assertNotIn(("timers", "sim", "desktop"), self.launched)

        # The reserved task's start stays now + grace while the batch overruns: the next pass places
        # nothing more (the fourth would take the group the reserved task needs).
        self.launched.clear()
        self.now += 0.25 * HOUR
        self.d.schedule()
        self.assertEqual(self.launched, [])
        self.assertIn("(reserved)", self.reason("timers", "sim"))

        # The batch ends: the reserved task starts at once, in the group the backfills left empty.
        self.d.store.update("tasks", dict(job="batch", name="slow"), state="done")
        self.d.schedule()
        self.assertEqual(self.launched[0], ("timers", "sim", "desktop"))
        self.assertEqual(self.groups[("timers", "sim")], 1)
        self.assertEqual(self.launched[1:], [("crowns", "c3", "desktop")])
        self.assertEqual(self.groups[("crowns", "c3")], 0)

    def test_backfill_that_would_take_the_reserved_group_is_refused(self):
        # g0: a 10-thread task that runs past the reserved start (2 free); g1: the overdue 6.
        self.task("wide", "long", state="running", threads=10, l3=True, group=0, est_h=30,
                  started=self.now - HOUR)
        self.overdue("batch", "slow", [1, 1], [], threads=6, instances=2)
        self.task("timers", "sim", submitted=2, threads=12, l3=True, est_h=14)
        # Fits only g1 now; at the reserved start g1 is the only group the 12-thread task can have.
        self.task("crowns", "c0", submitted=3, threads=3, l3=True, est_h=20)
        # The same task ending by the reserved start still backfills (the first rule).
        self.task("crowns", "quick", submitted=4, threads=3, l3=True, est_h=0.4)
        self.d.schedule()
        self.assertEqual(self.launched, [("crowns", "quick", "desktop")])
        self.assertIn("(reserved)", self.reason("timers", "sim"))

    def test_backfill_takes_the_other_group_when_its_first_choice_is_the_reserved_one(self):
        # g0: the overdue 3 (free at the reserved start); g1: a 6-thread task running past it. The
        # reserved task will take g0, so a 3-thread backfill (first fit g0) must go to g1.
        self.overdue("batch", "slow", [0, 0], [1], threads=6, instances=2)
        self.task("other", "long", state="running", threads=6, l3=True, group=1, est_h=30,
                  started=self.now - HOUR)
        self.task("timers", "sim", submitted=2, threads=12, l3=True, est_h=14)
        self.task("crowns", "c0", submitted=3, threads=3, l3=True, est_h=20)
        self.d.schedule()
        self.assertEqual(self.launched, [("crowns", "c0", "desktop")])
        self.assertEqual(self.groups[("crowns", "c0")], 1)

        self.launched.clear()
        self.d.store.update("tasks", dict(job="batch", name="slow"), state="done")
        self.d.schedule()
        self.assertEqual(self.launched, [("timers", "sim", "desktop")])
        self.assertEqual(self.groups[("timers", "sim")], 0)

    def test_reserved_memory_counts_the_backfill(self):
        # Threads leave room for both; host memory does not: 200 + 60 > 256 at the reserved start.
        self.overdue("batch", "slow", [0, 1], [], threads=6, instances=2)
        self.task("timers", "sim", submitted=2, threads=12, l3=True, est_h=14, mem_gb=200)
        self.task("crowns", "big", submitted=3, threads=3, l3=True, est_h=20, mem_gb=60)
        self.task("crowns", "small", submitted=4, threads=3, l3=True, est_h=20, mem_gb=40)
        with patch("labkit.daemon.mem_available_gb", return_value=1000):
            self.d.schedule()
        self.assertEqual(self.launched, [("crowns", "small", "desktop")])


if __name__ == "__main__":
    unittest.main()

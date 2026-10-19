"""Independent tests for the placement-pass stall fix (backfill under reservations, no reservation
for outside memory, live memory spent per launch within a pass).

Fake launches, isolated sqlite state and a fixed clock (1000 s) via the existing fixtures in
test_fair.py / test_preempt.py; live memory is patched. Expectations are hand-worked from the rules:
  1. backfill on a reserved host needs a positive estimate and must end by every reserved start;
  2. a task that outside memory makes impossible on a local host records no reservation;
  3. each local launch (incl. a preempt placement) spends live memory for the rest of the pass;
     a remote launch does not.
"""

import unittest
from unittest.mock import patch

import test_fair
import test_preempt

HOUR = 3600


class StallTests(unittest.TestCase):
    # Borrow FairTests' fixture without inheriting (and re-running) its tests.
    setUp = test_fair.FairTests.setUp
    launch = test_fair.FairTests.launch
    task = test_fair.FairTests.task
    remote = test_fair.FairTests.remote

    def reason(self, job, name):
        return self.d.store.one("SELECT reason FROM tasks WHERE job=? AND name=?", job, name)["reason"] or ""

    def schedule(self, live_gb):
        with patch("labkit.daemon.mem_available_gb", return_value=live_gb):
            self.d.schedule()

    def test_outside_memory_stall_runs_small_tasks_then_big_task_takes_host_when_memory_frees(self):
        host = self.d.host("desktop")
        host.max_mem_gb, host.reserve_mem_gb = 64, 2
        # Highest priority, needs 40 GB; an outside program leaves only 24 GB available.
        self.task("big", "train", priority=10, threads=8, mem_gb=40, est_h=1)
        # Unestimated small tasks: ANY recorded reservation on desktop would hold them back.
        for index in range(3):
            self.task("sims", f"s{index}", submitted=2, threads=2, mem_gb=4)

        self.schedule(live_gb=24)
        self.assertEqual(self.launched, [("sims", f"s{i}", "desktop") for i in range(3)])
        self.assertIn("40 GB live memory on desktop", self.reason("big", "train"))
        self.assertNotIn("reserved", self.reason("big", "train"))

        # Outside memory frees; now only labd's own (unestimated) tasks stand in the way, so the big
        # task reserves the host and an unestimated newcomer may not backfill under it.
        self.launched.clear()
        self.task("sims", "late", submitted=3, threads=2, mem_gb=4)
        self.schedule(live_gb=60)
        self.assertEqual(self.launched, [])
        self.assertIn("(reserved)", self.reason("big", "train"))

        for index in range(3):
            self.d.store.update("tasks", dict(job="sims", name=f"s{index}"), state="done")
        self.schedule(live_gb=60)
        self.assertEqual(self.launched, [("big", "train", "desktop")])

    def test_backfill_must_end_before_every_reservation_not_only_the_first(self):
        # Clock 1000. busy1 ends at 1000+1h = 4600, busy2 at 1000+3h = 11800.
        self.task("busy1", "busy", state="running", threads=4, est_h=1)
        self.task("busy2", "busy", state="running", threads=2, est_h=3)
        # A (8 threads) fits only when both end: reserved start 11800, recorded first.
        self.task("A", "wide", priority=10, threads=8)
        # B (6 threads) fits once busy1 ends: reserved start 4600, recorded second.
        self.task("B", "mid", priority=5, threads=6)
        # Each fits the 2 free threads now. C ends at 8200 (before A, after B): refused, even at
        # B's own priority. E ends just after 4600: refused. D ends exactly at 4600: allowed.
        self.task("C", "equal", submitted=2, priority=5, threads=2, est_h=2)
        self.task("E", "over", submitted=3, threads=2, est_h=1.01)
        self.task("D", "exact", submitted=4, threads=2, est_h=1)
        self.d.schedule()
        self.assertEqual(self.launched, [("D", "exact", "desktop")])

    def test_remote_launch_does_not_spend_local_live_memory(self):
        host = self.d.host("desktop")
        host.reserve_mem_gb = 2
        self.remote()  # "far": an ssh copy of desktop (8 threads, 16 GB)
        self.task("busy", "busy", host="desktop", state="running", threads=6)
        # Goes to far (more free threads); far's memory is not desktop's MemAvailable.
        self.task("away", "run", threads=4, mem_gb=8)
        # Desktop has 10 - 2 = 8 GB live memory free: exactly enough, unless far's launch was charged.
        self.task("home", "run", submitted=2, threads=2, mem_gb=8, local_only=True)
        self.schedule(live_gb=10)
        self.assertEqual(self.launched, [("away", "run", "far"), ("home", "run", "desktop")])


class PreemptMemoryTests(test_preempt.PreemptCase):
    def test_preempt_placement_spends_live_memory_for_the_rest_of_the_pass(self):
        self.fill()  # 8 threads of priority-0 tasks, 1 GB each (4 GB of the 16 GB cap)
        # Two short preempting tasks, 6 GB each: each fits 10 GB of live memory alone, not both.
        # (4 + 6 + 6 = 16 GB stays within max_mem_gb, so only live memory can stop the second.)
        self.pending("urgent", "one", 2, mem_gb=6)
        self.pending("urgent2", "two", 2, mem_gb=6, submitted=3)
        with patch("labkit.daemon.mem_available_gb", return_value=10):
            self.d.schedule()
        self.assertEqual([(job, name) for job, name, _, _ in self.launched], [("urgent", "one")])
        self.assertEqual(len(self.frozen()), 1)


if __name__ == "__main__":
    unittest.main()

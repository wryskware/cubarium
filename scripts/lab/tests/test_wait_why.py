"""LAB-WAITWHY: a reserved thread wait says why it waits; scheduling is unchanged.

Wrysk, 2026-10-29: "go with A, do the wait-reason step first" (design/labd-advisor-2026-10-28.md, end
of section 1). Every eligible unplaced task used to read `waiting for N threads on HOST (reserved)`.
The reason now ends `(reserved): host full`, `(reserved): no room in one L3 group` or
`(reserved): behind a reservation for JOB/TASK [(+N more)]`, and history classes those waits
`host full`, `group room` and `behind reservation`.

Hand-worked cases on one 24-thread host with two 12-thread L3 groups (fixed clock, fake launches,
isolated sqlite; fixture from test_fair):
  host full    18 threads run floating; a 12-thread task needs 30 > 24.
  group room   8 run in g0 and 8 in g1 (4 free in each, 8 in all); a 6-thread L3 task fits the host
               (22 <= 24) but neither group (8 + 6 > 12).
  behind       20 threads run for 1 h more. Two 22-thread tasks reserve the host from then (each
               host full now). A 4-thread task fits now (24) but runs 10 h, and at the reserved
               start 4 + 22 > 24 for each: EASY backfill refuses it behind both.
"""

import json
import re
import unittest
from unittest.mock import patch

import test_fair
from labkit import history

HOUR = 3600
CAUSE = re.compile(r": (host full|no room in one L3 group|behind a reservation for \S+( \(\+\d+ more\))?)")


def strip_cause(reason):
    return CAUSE.sub("", reason or "", count=1)


class Case(unittest.TestCase):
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

    def running(self, job, threads, est_h, **kw):
        self.task(job, job, state="running", threads=threads, est_h=est_h, started=self.now - HOUR, **kw)

    # ------------------------------------------------------------------ scenarios

    def host_full(self):
        self.running("busy", 18, 30)
        self.task("big", "big", submitted=2, threads=12, est_h=2)

    def group_room(self):
        self.running("g0", 8, 30, l3=True, group=0)
        self.running("g1", 8, 30, l3=True, group=1)
        self.task("timer", "timer", submitted=2, threads=6, l3=True, est_h=2)

    def behind_two(self):
        self.running("busy", 20, 2)   # started an hour ago: ends in 1 h
        self.task("wideA", "a", submitted=2, threads=22, est_h=2)
        self.task("wideB", "b", submitted=3, threads=22, est_h=2)
        self.task("long", "fork", submitted=4, threads=4, est_h=10)

    def mixed(self):
        """A pass with all three causes and some launches: L3 batch, a reservation, backfills."""
        self.running("g0", 9, 30, l3=True, group=0)
        self.running("g1", 6, 2, l3=True, group=1)
        self.task("timers", "sim", submitted=2, threads=12, l3=True, est_h=14)
        for index in range(4):
            self.task("forks", f"f{index}", submitted=3, threads=3, l3=True, est_h=20)
        self.task("short", "s", submitted=4, threads=3, est_h=0.2)
        self.task("wide", "w", submitted=5, threads=8, l3=True, est_h=1)

    SCENARIOS = ("host_full", "group_room", "behind_two", "mixed")

    def outcome(self, scenario, passes=3):
        """Launches, groups, reservations and cause-stripped reasons over a few passes."""
        getattr(self, scenario)()
        record = []
        for step in range(passes):
            self.d.schedule()
            reasons = {f"{r['job']}/{r['name']}": strip_cause(r["reason"]) for r in self.d.store.q(
                "SELECT job, name, reason FROM tasks WHERE state='pending' ORDER BY job, name")}
            reservations = {host: [(p, s, t.name) for p, s, t in items]
                            for host, items in self.d.reservations.items()}
            record.append(dict(launched=list(self.launched), groups=dict(self.groups),
                               reservations=reservations, reasons=reasons))
            self.now += 0.6 * HOUR
            if step == 0:
                # Something ends between passes, so later passes place and reserve again.
                for job in ("busy", "g1"):
                    self.d.store.update("tasks", dict(job=job, name=job), state="done")
        return record


class WaitCauseTests(Case):
    def test_host_full(self):
        self.host_full()
        self.d.schedule()
        reason = self.reason("big", "big")
        self.assertTrue(reason.startswith("waiting for 12 threads on desktop (reserved): host full"), reason)
        self.assertEqual(history.classify(reason), "host full")

    def test_no_room_in_one_group(self):
        self.group_room()
        self.d.schedule()
        reason = self.reason("timer", "timer")
        self.assertEqual(self.launched, [])
        self.assertTrue(reason.startswith("waiting for 6 threads on desktop (reserved): no room in one L3 group"),
                        reason)
        self.assertEqual(history.classify(reason), "group room")

    def test_behind_a_reservation_names_the_first_blocker_and_counts_the_rest(self):
        self.behind_two()
        self.d.schedule()
        self.assertEqual(self.launched, [])
        self.assertIn("(reserved): host full", self.reason("wideA", "a"))
        self.assertIn("(reserved): host full", self.reason("wideB", "b"))
        reason = self.reason("long", "fork")
        self.assertTrue(reason.startswith(
            "waiting for 4 threads on desktop (reserved): behind a reservation for wideA/a (+1 more)"), reason)
        self.assertEqual(history.classify(reason), "behind reservation")

    def test_a_single_blocker_has_no_count(self):
        self.running("busy", 20, 2)
        self.task("wideA", "a", submitted=2, threads=22, est_h=2)
        self.task("long", "fork", submitted=4, threads=4, est_h=10)
        self.d.schedule()
        reason = self.reason("long", "fork")
        self.assertIn("(reserved): behind a reservation for wideA/a", reason)
        self.assertNotIn("more)", reason)

    def test_wait_record_accumulates_the_new_class(self):
        self.host_full()
        self.d.schedule()
        self.now += 61   # past WAIT_FLUSH_S, so the record is written
        self.d.schedule()
        record = json.loads(self.d.store.one("SELECT wait FROM tasks WHERE job='big'")["wait"])
        self.assertEqual(record["cls"], "host full")
        self.assertAlmostEqual(record["s"]["host full"], 61)

    def test_classify_keeps_old_and_quick_reasons(self):
        self.assertEqual(history.classify("waiting for 8 threads on home (reserved)"), "reserved")
        self.assertEqual(history.classify("waiting for 2 threads on desktop (quick pool)"), "reserved")
        # A blocker name holding a GPU word does not make the wait a GPU wait.
        self.assertEqual(history.classify(
            "waiting for 3 threads on desktop (reserved): behind a reservation for gpu-lane/timing"),
            "behind reservation")
        self.assertEqual(history.classify(
            "GPU phase: waiting for 12 threads on desktop (reserved): no room in one L3 group; idle note"),
            "group room")


class SchedulingUnchangedTests(Case):
    """The same scenarios with the labelling switched off (misfit finds nothing, no suffix: the
    reason as main wrote it) place, group and reserve identically, and reasons differ only by
    the suffix."""

    def test_same_launches_groups_reservations_and_reasons(self):
        for scenario in self.SCENARIOS:
            with self.subTest(scenario=scenario):
                self.setUp()
                labelled = self.outcome(scenario)
                self.doCleanups()
                self.setUp()
                with patch("labkit.daemon.misfit", return_value=None), \
                        patch("labkit.daemon.wait_cause", return_value=""):
                    plain = self.outcome(scenario)
                self.doCleanups()
                self.assertEqual(labelled, plain)
                if scenario == "mixed":
                    self.assertTrue(any(step["launched"] for step in labelled))
                    self.assertTrue(any(step["reservations"] for step in labelled))


class WaitsCommandTests(Case):
    def test_lab_history_waits_counts_a_pending_host_full_wait(self):
        import contextlib
        import io
        import time
        from types import SimpleNamespace as NS
        from labkit import cli
        self.host_full()
        self.now = time.time() - 2 * HOUR   # the command's window ends at the real now
        self.d.schedule()
        for _ in range(36):   # passes 100 s apart (a gap over WAIT_GAP_S would count as `other`)
            self.now += 100
            self.d.schedule()
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            cli.cmd_history(NS(source="all", kind=None, idle=False, learned=False, waits=True, hours=25),
                            self.paths)
        text = output.getvalue()
        # 12 threads x 1 h host full, counted on the host its reason names.
        self.assertRegex(text, r"desktop\s+total\s+12\.0")
        self.assertRegex(text, r"host full\s+12\.0")


class WaitHoursTests(unittest.TestCase):
    def test_thread_hours_by_host_and_class_prorated_at_the_window_edge(self):
        t0, t1 = 10 * HOUR, 20 * HOUR
        rows = [
            # Wholly inside: 4 threads x (1 h host full + 1 h behind).
            dict(host="desktop", wait={"host full": HOUR, "behind reservation": HOUR},
                 eligible_at=12 * HOUR, started=14 * HOUR, threads=4),
            # Half inside (9 h to 11 h): 2 threads x 2 h group room x 1/2.
            dict(host="desktop", wait=json.dumps({"group room": 2 * HOUR}),
                 eligible_at=9 * HOUR, started=11 * HOUR, threads=2),
            # Before the window: nothing.
            dict(host="eidolon", wait={"reserved": HOUR}, eligible_at=5 * HOUR, started=6 * HOUR, threads=8),
            # No start: not an execution that waited.
            dict(host="eidolon", wait={"reserved": HOUR}, eligible_at=15 * HOUR, started=None, threads=8),
        ]
        rows = [dict(r, wait=r["wait"] if isinstance(r["wait"], str) else json.dumps(r["wait"])) for r in rows]
        pending = [("waiting for 6 threads on eidolon (reserved): host full; note",
                    json.dumps(dict(since=18 * HOUR, cls="host full", at=t1, s={"host full": 2 * HOUR})), 6)]
        table = history.wait_hours(rows, pending, t0, t1)
        self.assertEqual(set(table), {"desktop", "eidolon"})
        self.assertAlmostEqual(table["desktop"]["host full"], 4)
        self.assertAlmostEqual(table["desktop"]["behind reservation"], 4)
        self.assertAlmostEqual(table["desktop"]["group room"], 2)
        self.assertEqual(set(table["eidolon"]), {"host full"})
        self.assertAlmostEqual(table["eidolon"]["host full"], 12)


if __name__ == "__main__":
    unittest.main()

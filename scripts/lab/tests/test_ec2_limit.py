"""EC2 limit downs: labd downs before the host's own shutdown timer and brings fetched runs home.

Temporary stores, a mocked aws-graviton.sh and launchers (the test_ec2_tail fixture), no AWS.
Expectations come from the 2026-10-28 incident brief: the host halts itself at boot +
ceil(max_hours); labd must start its limit down `limit_margin_min` (15 min by default) before
max_hours counted from its launch request, and a down labd chose requeues each task without
spending an attempt, on its home spec when its fetch succeeded and its checkpoint validates there.
"""

import json
import math
import subprocess
import unittest
from unittest.mock import Mock

import test_ec2_tail as tail
from labkit.core import Task
from labkit.hosts import allowed
from labkit.store import read_events

NAMES = ("continuation-a-s1", "continuation-b-s1", "continuation-c-s1", "continuation-d-s1")


class Ec2LimitTests(unittest.TestCase):
    setUp = tail.Ec2TailTests.setUp
    cache = tail.Ec2TailTests.cache
    task = tail.Ec2TailTests.task
    row = tail.Ec2TailTests.row

    def events(self, name):
        return [e for e in read_events(self.paths.events)[0] if e["event"] == name]

    def up(self, max_hours, launched=None):
        """The fixture's instance, up, approved for max_hours; tail moves off (tail_fraction 0)."""
        self.pool.cfg["tail_fraction"] = 0
        self.pool.s.update(max_hours=max_hours, max_usd=1000,
                           launched=self.now if launched is None else launched)

    def spec(self, name):
        return Task.from_dict(json.loads(self.row(name)["spec"]))

    # ------------------------------------------------------------ requirement 1: the limit
    def test_limit_down_starts_the_margin_before_max_hours(self):
        self.up(11)
        for name in NAMES[:2]:
            self.task(name)
        start = self.now
        self.now = start + (11 - 0.25) * 3600 - 1  # one second short of 10 h 45 min
        self.pool.tick()
        self.assertEqual(self.pool.s["state"], "up")
        self.assertEqual(self.events("ec2-limit"), [])
        self.now = start + (11 - 0.25) * 3600
        self.pool.tick()
        self.assertEqual(len(self.events("ec2-limit")), 1)
        self.assertEqual(self.events("host-down")[-1]["reason"], "limit reached")
        self.assertEqual(self.pool.s["state"], "idle")

    def test_margin_is_a_setting(self):
        self.pool.cfg["limit_margin_min"] = 60
        self.up(11)
        self.task()
        self.now += 10 * 3600 - 1
        self.pool.tick()
        self.assertEqual(self.pool.s["state"], "up")
        self.now += 1
        self.pool.tick()
        self.assertEqual(self.pool.s["state"], "idle")

    def test_tiny_approval_runs_half_its_hours_not_zero(self):
        # max_hours 0.2 (12 min) is under the 15 min margin: the margin takes at most half of it.
        self.up(0.2)
        self.task()
        start = self.now
        self.pool.tick()
        self.assertEqual(self.pool.s["state"], "up")  # never downed at once
        self.now = start + 0.1 * 3600 - 1
        self.pool.tick()
        self.assertEqual(self.pool.s["state"], "up")
        self.now = start + 0.1 * 3600
        self.pool.tick()
        self.assertEqual(self.pool.s["state"], "idle")

    def test_limit_left_uses_the_effective_limit(self):
        self.up(11, launched=self.now - 10 * 3600)
        self.assertAlmostEqual(self.pool.limit_left_h(), 0.75, places=6)

    def test_hours_count_from_the_request_and_the_launch_timeout_from_the_scripts_return(self):
        self.pool.host = None
        self.pool.s = dict(state="approved", type="mock", approval="ec2-test", max_hours=11, max_usd=1000)
        self.pool.cfg["launch_timeout_s"] = 900
        asked = self.now

        def script(*args, timeout=300):
            if args[0] == "up":
                self.now += 20 * 60  # a slow `up`: longer than the launch timeout itself
                return subprocess.CompletedProcess([], 0, "i-0abc\n", "")
            return subprocess.CompletedProcess([], 0, "", "")

        self.pool.script = Mock(side_effect=script)
        self.pool.status = Mock(return_value=({}, None))  # not running yet
        self.d._due = Mock(return_value=True)
        self.pool.launch()
        returned = self.now
        self.assertEqual(self.pool.s["state"], "launching")
        self.assertEqual(self.pool.cost()[0], (returned - asked) / 3600)  # billed from the request
        self.now = returned + 60
        self.pool.tick()
        self.assertEqual(self.pool.s["state"], "launching")
        self.now = returned + 900
        self.pool.tick()
        self.assertEqual(self.pool.s["state"], "launching")
        self.now = returned + 901
        self.pool.tick()
        self.assertEqual(self.events("host-down")[-1]["reason"], "instance never became ready")

    def race(self, margin_min):
        """An approval of 11 h: `up` boots the host 2 min in and returns at 5 min; the host halts
        itself at boot + ceil(11) h. labd ticks every minute; each blocking fetch takes 3 min and
        fails once the host has halted. Returns the deadline and the down's fetch outcomes."""
        self.pool.cfg["limit_margin_min"] = margin_min
        self.pool.cfg["tail_fraction"] = 0
        host = self.pool.host
        self.pool.s = dict(state="approved", type="mock", approval="ec2-test", max_hours=11, max_usd=1000)
        clock = dict(deadline=None)

        def script(*args, timeout=300):
            if args[0] == "up":
                clock["deadline"] = self.now + 120 + math.ceil(float(args[args.index("--hours") + 1])) * 3600
                self.now += 300
                return subprocess.CompletedProcess([], 0, "i-0abc\n", "")
            return subprocess.CompletedProcess([], 0, "", "")

        self.pool.script = Mock(side_effect=script)
        self.pool.launch()
        self.pool.host = host
        self.pool.s.update(state="up", ip="127.0.0.1")
        for name in NAMES:
            self.task(name)
        fetches = []

        def fetch(row):
            self.now += 180
            if self.now >= clock["deadline"]:
                fetches.append((row["name"], False))
                raise RuntimeError("checkpoint listing failed (System is going down)")
            fetches.append((row["name"], True))

        self.d.fetch_task = Mock(side_effect=fetch)
        while self.pool.s["state"] != "idle" and self.now < clock["deadline"] + 3600:
            self.pool.tick()
            self.now += 60
        return clock["deadline"], fetches

    def test_race_labd_downs_and_fetches_before_the_host_timer(self):
        deadline, fetches = self.race(15)
        self.assertEqual(self.events("host-down")[-1]["reason"], "limit reached")
        self.assertEqual(fetches, [(name, True) for name in NAMES])
        self.assertLess(self.now, deadline)
        self.assertEqual(self.events("ec2-down-stays"), [])
        for name in NAMES:
            self.assertEqual(self.row(name)["state"], "pending")
            self.assertEqual(self.spec(name).arch, "x86_64")

    def test_race_without_a_margin_loses_the_last_fetches(self):
        # The mechanism the margin fixes: four 3 min fetches started at max_hours overrun the timer.
        _, fetches = self.race(0)
        self.assertIn(False, [ok for _, ok in fetches])
        self.assertTrue(self.events("ec2-down-stays"))

    # ------------------------------------------------------------ requirement 2: planned downs
    def test_planned_down_requeues_fetched_runs_home_blameless(self):
        self.up(11)
        for name in NAMES[:2]:
            self.task(name)
        self.now += 11 * 3600
        self.pool.tick()
        home = self.d.inv.hosts["home"]
        for name in NAMES[:2]:
            row, task = self.row(name), self.spec(name)
            self.assertEqual(row["state"], "pending")
            self.assertEqual(row["attempts"], 0)  # the attempt EC2 lost is not counted
            self.assertEqual((task.arch, task.inputs), ("x86_64", [self.home_key]))
            self.assertEqual(task.argv, ["{input:" + self.home_key + "}", "resume={out}/run"])
            self.assertNotIn("ec2", task.hosts or [])
            self.assertTrue(allowed(task, home))
        homes = self.events("ec2-down-home")
        self.assertEqual(sorted(e["task"] for e in homes), sorted(NAMES[:2]))
        self.assertTrue(all(e["from_minute"] == 45 for e in homes))
        self.assertEqual(self.events("ec2-down-stays"), [])
        self.assertEqual(self.events("task-lost"), [])

    def test_failed_fetch_or_bad_home_checkpoint_stays_ec2_blameless_with_a_reason(self):
        self.up(11)
        for name in NAMES[:3]:
            self.task(name)
        # c's home checkpoint is incomplete (a layer missing): it cannot resume at home.
        ckpt = self.paths.runs / "sim" / NAMES[2] / "run/ckpt/m000045"
        next(p for p in ckpt.iterdir() if p.name != "minute").unlink()
        self.d.store.x("UPDATE tasks SET attempts=5")  # far past retries (0): blame would end them lost

        def fetch(row):
            if row["name"] == NAMES[1]:
                raise RuntimeError("checkpoint listing failed")

        self.d.fetch_task = Mock(side_effect=fetch)
        self.now += 11 * 3600
        self.pool.tick()
        self.assertEqual(self.spec(NAMES[0]).arch, "x86_64")
        for name in NAMES[1:3]:
            row, task = self.row(name), self.spec(name)
            self.assertEqual(row["state"], "pending")
            self.assertEqual(row["attempts"], 4)
            self.assertEqual((task.arch, task.inputs, task.hosts), ("aarch64", [self.arm_key], ["ec2"]))
            self.assertEqual(task.argv, task.resume_argv)
        stays = {e["task"]: e["why"] for e in self.events("ec2-down-stays")}
        self.assertEqual(set(stays), set(NAMES[1:3]))
        self.assertIn("fetch", stays[NAMES[1]])
        self.assertIn("checkpoint", stays[NAMES[2]])
        self.assertEqual(self.events("task-lost"), [])

    def test_a_retried_failed_down_still_brings_runs_home(self):
        self.up(11)
        self.task()
        self.pool.script = Mock(side_effect=[subprocess.CompletedProcess([], 1, "", "throttled"),
                                             subprocess.CompletedProcess([], 0, "", "")])
        self.now += 11 * 3600
        self.pool.tick()
        self.assertEqual(self.pool.s["state"], "down-failed")
        self.assertEqual(self.row()["state"], "running")
        self.d._due = Mock(return_value=True)
        self.pool.tick()
        self.assertEqual(self.pool.s["state"], "idle")
        self.assertEqual((self.row()["state"], self.spec("continuation-a-s1").arch), ("pending", "x86_64"))

    def test_spot_loss_keeps_the_ec2_spec(self):
        self.up(11)
        self.task()
        self.pool.status = Mock(return_value=({}, None))
        self.d._due = Mock(side_effect=lambda name, interval: name == "ec2-status")
        self.pool.tick()
        self.assertEqual(self.events("host-down")[-1]["reason"], "spot loss")
        self.assertEqual((self.row()["state"], self.spec("continuation-a-s1").arch), ("pending", "aarch64"))
        self.assertEqual(self.events("ec2-down-home"), [])


if __name__ == "__main__":
    unittest.main()

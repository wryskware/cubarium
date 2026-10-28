"""EC2 tail-move rules, spot-loss type steering and learned sizing (labkit/ec2.py).

Temporary stores, mocked launchers and a mocked aws-graviton.sh: no AWS, no instance. The
review's finding 3 (design/7_Research/astra-labd-advisor-2026-10-28.md) set the rules: a move
needs a reservation-safe destination, a claim on its room until it starts, a validated
checkpoint and a positive conservative benefit; cooldowns stop thrash.
"""

import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

from labkit import budget, transfer
from labkit.core import Task
from labkit.daemon import Daemon
from labkit.hosts import Host, Inventory
from labkit.learn import Estimate
from labkit.store import Paths, read_events

REPO = Path(__file__).resolve().parents[3]


class TailCase(unittest.TestCase):
    """One 16-thread local host `home`, an `up` mock instance (speed 2, $1/h), sims at 2 threads."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix=".ec2-tail-rules-", dir=REPO)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.paths = Paths(self.root / "state", self.root / "cache", self.root / "runs", self.root / "hosts.toml")
        self.paths.hosts.write_text('[hosts.home]\nkind="local"\ncpus=16\nmax_mem_gb=16\n')
        self.now = 1000.0
        data = dict(hosts=dict(home=dict(kind="local", cpus=16, groups=[list(range(16))],
                                        max_cpu_fraction=1, reserve_cpus=0, max_mem_gb=16,
                                        launcher="setsid", external_load=False)),
                    build=dict(threads=2, mem_gb=1, seed_targets=[]),
                    ec2=dict(types=["mock"], max_cpu_fraction=1, reserve_cpus=0, tail_hold_min=2,
                             tail_max_delay_frac=float("inf"),  # off here: DelayGuardTests turn it on
                             instance_types=dict(mock=dict(arch="aarch64", cpus=16, mem_gb=16, speed=2,
                                                           spot_usd_h=1, fallback="mockfb"),
                                                 mockfb=dict(arch="aarch64", cpus=16, mem_gb=16, speed=2,
                                                             spot_usd_h=1))))
        self.d = Daemon(self.paths, Inventory(data), clock=lambda: self.now, log=lambda _: None)
        self.addCleanup(self.d.store.db.close)
        self.addCleanup(lambda: self.d.pool.shutdown(wait=False))
        self.addCleanup(lambda: self.d.xfer.shutdown(wait=False))
        self.pool = self.d.ec2
        self.up()
        self.d.launchers["ec2"] = Mock()
        self.d.launchers["home"] = Mock(python=sys.executable)
        self.d.launchers["home"].name = "mock"
        self.d.fetch_task = Mock()
        self.d.cleanup_task = Mock()
        self.d.local_load = Mock()
        self.due = {"ec2-tail-check"}
        self.d._due = Mock(side_effect=lambda name, interval: name in self.due)
        self.pool.script = Mock(return_value=subprocess.CompletedProcess([], 0, "", ""))
        commit = subprocess.run(["git", "rev-parse", "HEAD"], cwd=REPO, capture_output=True,
                                text=True, check=True, timeout=5).stdout.strip()
        self.arm_key = self.d.ctx.binary(REPO, commit, arch="aarch64")
        self.home_key = self.d.ctx.binary(REPO, commit, arch="x86_64")
        for key, content in ((self.arm_key, "arm"), (self.home_key, "x86")):
            path = self.root / key.replace(":", "-")
            path.write_text(content)
            self.d.store.x("INSERT OR REPLACE INTO artifacts(key,path) VALUES(?,?)", key, str(path))

    def up(self, instance="i-mock", kind="mock"):
        self.pool.host = Host("ec2", kind="ec2", arch="aarch64", cpus=16, groups=[list(range(16))],
                              max_cpu_fraction=1, reserve_cpus=0, max_mem_gb=16, speed=2, price_usd_h=1,
                              root=str(self.root / "remote"), launcher="setsid")
        self.pool.s = dict(state="up", type=kind, instance=instance, launched=self.now, max_hours=100, max_usd=100)

    def job(self, job="sim"):
        if not self.d.store.one("SELECT id FROM jobs WHERE id=?", job):
            self.d.store.x("INSERT INTO jobs(id,kind,state,spec,out,kstate,submitted,priority) "
                           "VALUES(?,'ab','running',?,?,'{}',0,0)", job, json.dumps(dict(hours=2)),
                           str(self.paths.runs / job))

    def checkpoint(self, run, minute, complete=True):
        path = run / "ckpt" / f"m{minute:06d}"
        path.mkdir(parents=True)
        (path / "minute").write_text(str(minute))
        for layer in transfer.LAYERS:
            (path / layer).write_bytes(b"fixture" if complete else b"")

    def sim(self, name="continuation-a-s1", current=50, checkpoint=45, start=20, total=100, threads=2,
            complete=True, job="sim", **extra):
        """A running EC2 simulation. Its time left there: (total - (current - start)) / total x est_h 4 / speed 2."""
        self.job(job)
        root = self.paths.runs / job / name
        if checkpoint is not None:
            self.checkpoint(root / "run", checkpoint, complete)
        (root / "run").mkdir(parents=True, exist_ok=True)
        (root / "run/status").write_text(f"minute={current} end={start + total} speed=2")
        (root / "run/args").write_text("original\n")
        task = Task(name, ["{input:" + self.arm_key + "}", "2", "run={out}/run"], arch="aarch64", hosts=["ec2"],
                    inputs=[self.arm_key], outputs=str(root), threads=threads, l3=True, est_h=4,
                    resume_argv=["{input:" + self.arm_key + "}", "resume={out}/run"],
                    meta=dict(stage="continuation", start_minute=start, total_minutes=total), **extra)
        self.d.store.x("INSERT INTO tasks(job,name,seq,state,spec,host,grp,unit,attempts,started) "
                       "VALUES(?,?,0,'running',?,'ec2',0,?,1,?)", job, name, json.dumps(task.to_dict()), name, self.now)
        return task

    def held(self):
        self.pool.s["tail_since"] = self.now - 2 * 60

    def row(self, name="continuation-a-s1", job="sim"):
        return self.d.store.one("SELECT * FROM tasks WHERE job=? AND name=?", job, name)

    def events(self, kind):
        return [e for e in read_events(self.paths.events)[0] if e["event"] == kind]

    def plan(self):
        return self.d.store.kv_get("ec2-tail-plan", {})


class DelayGuardTests(TailCase):
    """Speed first: a move never makes the result later. EC2 and home both at speed 1 here."""

    def setUp(self):
        super().setUp()
        self.pool.host.speed = 1.0
        self.pool.cfg["tail_max_delay_frac"] = 0.1

    def test_a_move_that_finishes_no_later_happens(self):
        # Hand-worked: 0.7 of est_h 4 left on EC2 = 2.8 h; home redoes 0.05 more: 0.75 x 4 = 3.0 h <= 2.8 x 1.1.
        self.sim(checkpoint=45)
        self.held()
        self.pool.tick()
        self.assertEqual(self.row()["host"], "home")

    def test_a_move_that_would_finish_later_stays(self):
        # Hand-worked: home redoes 0.3 more: 1.0 x 4 = 4.0 h > 2.8 x 1.1 = 3.08 h, whatever it would save.
        self.sim(checkpoint=20)
        self.held()
        self.pool.tick()
        self.assertEqual(self.row()["host"], "ec2")
        self.d.launchers["ec2"].stop.assert_not_called()
        self.assertIn("would finish later at home (4.00 h there vs 2.80 h left on EC2)", self.plan()["why"])


class TailMoveRuleTests(TailCase):
    def test_a_move_that_drains_the_instance_earlier_happens(self):
        self.sim()
        self.held()
        self.pool.tick()
        row = self.row()
        self.assertEqual((row["state"], row["host"]), ("running", "home"))
        self.assertEqual(Task.from_dict(json.loads(row["spec"])).arch, "x86_64")
        # Hand-worked: 0.7 of est_h 4 left at speed 2 = 1.4 instance hours at $1. Destination: 0.75 of the
        # work (left + 0.05 replay) at speed 1 = 3 h; replay 0.2 h x 2 threads x $1/16; no transfer (free tier).
        plan = self.events("tail-plan")[0]
        self.assertAlmostEqual(plan["saved_h"], 1.4)
        self.assertAlmostEqual(plan["cost_usd"], 0.2 * 2 / 16)
        self.assertAlmostEqual(plan["benefit_usd"], 1.4 - 0.2 * 2 / 16)
        self.assertAlmostEqual(self.events("tail-moved")[0]["usd_saved"], 1.4)
        self.assertEqual(self.pool.claims, {}, "the claim ends when the task starts on its host")
        self.assertEqual(self.pool.s["state"], "idle")  # drained: down

    def test_a_move_that_saves_no_billed_time_does_not_happen(self):
        # Two equal tails, room home for one: moving it leaves the other draining just as long.
        for name in ("continuation-a-s1", "continuation-b-s1"):
            self.sim(name)
        host = self.d.inv.hosts["home"]
        host.cpus, host.groups = 2, [[0, 1]]
        self.held()
        self.pool.tick()
        self.assertEqual({self.row(n)["host"] for n in ("continuation-a-s1", "continuation-b-s1")}, {"ec2"})
        self.d.launchers["ec2"].stop.assert_not_called()
        self.assertEqual(self.plan()["moves"], [])
        self.assertIn("saves 0.00 h", self.plan()["why"])

    def unresumable(self, name):
        spec = json.loads(self.row(name)["spec"])
        spec["resume_argv"] = None
        self.d.store.update("tasks", dict(job="sim", name=name), spec=json.dumps(spec))

    def test_a_longer_unmovable_task_leaves_nothing_to_save(self):
        self.sim("continuation-a-s1", current=30)            # longest, but without a resume command
        self.unresumable("continuation-a-s1")
        self.sim("continuation-b-s1", current=60)
        self.held()
        self.pool.tick()
        self.assertEqual(self.row("continuation-b-s1")["host"], "ec2")
        self.assertIn("no resume command", self.plan()["why"])

    def local_running(self, threads, hours):
        """A local task holding `threads` on home, estimated to end in `hours`."""
        self.job("loc")
        task = Task("hold", ["true"], threads=threads, est_h=hours)
        self.d.store.x("INSERT INTO tasks(job,name,seq,state,spec,host,grp,unit,attempts,started) "
                       "VALUES('loc','hold',0,'running',?,'home',-1,'hold',1,?)", json.dumps(task.to_dict()), self.now)

    def reserve(self, threads):
        """A pending local task that waits for `threads` on home: schedule() reserves its start."""
        self.job("big")
        task = Task("big", ["true"], threads=threads, est_h=1)
        self.d.store.x("INSERT INTO tasks(job,name,seq,state,spec) VALUES('big','big',0,'pending',?)",
                       json.dumps(task.to_dict()))
        self.d.schedule()
        self.assertEqual(self.row("big", "big")["state"], "pending")
        self.assertIn("(reserved)", self.row("big", "big")["reason"])

    def test_a_destination_that_would_delay_a_reserved_start_is_refused(self):
        self.sim()
        self.local_running(threads=10, hours=1)   # 6 threads free now; the move would run 3 h there
        self.reserve(threads=16)                  # starts in 1 h on all 16 threads
        self.held()
        self.pool.tick()
        self.assertEqual(self.row()["host"], "ec2")
        self.d.launchers["ec2"].stop.assert_not_called()
        self.assertIn("would delay the reserved start of big", self.plan()["why"])

    def test_a_destination_whose_reserved_start_still_fits_is_used(self):
        self.sim()
        self.local_running(threads=10, hours=1)
        self.reserve(threads=14)                  # 14 + the moved 2 still fit at its start
        self.held()
        self.pool.tick()
        self.assertEqual((self.row()["state"], self.row()["host"]), ("running", "home"))

    def test_an_incomplete_or_merely_recent_checkpoint_is_not_proof(self):
        self.sim(checkpoint=45, complete=False)   # m000045 has empty layer files
        recent = self.paths.runs / "sim/continuation-a-s1/run/ckpt/m000049"
        recent.mkdir()                            # fresh directory, no minute file, no layers
        self.held()
        self.pool.tick()
        self.d.launchers["ec2"].stop.assert_not_called()
        self.assertEqual(self.row()["host"], "ec2")
        self.assertIn("no validated complete checkpoint", self.plan()["why"])

    def test_without_a_complete_checkpoint_at_home_after_the_fetch_nothing_starts_home(self):
        # The instance's own listing (validated there) names m000048; the fetch brings nothing.
        self.sim(checkpoint=None)
        self.d.store.kv_set("ckptseen:sim:continuation-a-s1", {"run": "m000048"})
        self.held()
        self.pool.tick()
        self.d.launchers["ec2"].stop.assert_called_once()
        row = self.row()
        self.assertEqual(row["state"], "pending")
        self.assertEqual(Task.from_dict(json.loads(row["spec"])).arch, "aarch64", "back to the EC2 task")
        self.assertIn("no complete checkpoint at home", row["reason"])
        self.d.launchers["home"].start.assert_not_called()
        self.assertEqual(len(self.events("tail-move-aborted")), 1)
        self.assertEqual(self.pool.claims, {})

    def test_task_and_instance_cooldowns_hold(self):
        self.pool.cfg.update(tail_task_cooldown_h=6, tail_instance_cooldown_min=15)
        self.sim("continuation-a-s1")
        self.sim("continuation-b-s1", current=80)  # cannot move: keeps the instance up
        self.unresumable("continuation-b-s1")
        self.held()
        self.pool.tick()
        self.assertEqual(self.row("continuation-a-s1")["host"], "home")
        # The same task back on EC2 (say a spot-loss replay) and a new long tail beside it.
        self.d.store.x("DELETE FROM tasks WHERE name='continuation-a-s1'")
        self.sim("continuation-a-s1", job="sim", checkpoint=None)
        self.checkpoint(self.paths.runs / "sim/continuation-a-s1/run", 46)
        self.now += 5 * 60
        self.pool.tick()
        self.assertEqual(self.row("continuation-a-s1")["host"], "ec2", "instance cooldown")
        self.now += 15 * 60
        self.pool.tick()
        self.assertEqual(self.row("continuation-a-s1")["host"], "ec2", "task cooldown")
        self.assertIn("moved within tail_task_cooldown_h", self.plan()["why"])
        self.now += 6 * 3600
        self.pool.s["max_hours"] = 1000
        self.pool.tick()
        self.assertEqual(self.row("continuation-a-s1")["host"], "home")


class ClaimTests(TailCase):
    """The claim holds the destination's room from the decision until the task starts there."""

    def setUp(self):
        super().setUp()
        self.d.inv.hosts["home"].up = False      # the only destination is the remote host `eid`
        eid = Host("eid", kind="ssh", cpus=4, groups=[[0, 1, 2, 3]], max_cpu_fraction=1, reserve_cpus=0,
                   max_mem_gb=16, address="local", root=str(self.root / "eid"), launcher="setsid")
        self.d.inv.hosts["eid"] = eid
        self.d._connect(eid)
        self.d.launchers["eid"] = Mock()
        self.d.launchers["eid"].name = "mock"
        # Staging is recorded but its upload never runs: the stage stays in flight until we finish it.
        self.d.prepare = Mock(return_value=(dict(cwd=str(self.root)), dict(lab=str(self.root / "lab"), taskwrap=None), []))
        self.d.xfer.submit = Mock()

    def competitor(self):
        self.job("other")
        task = Task("rival", ["true"], hosts=["eid"], threads=4, est_h=1)
        self.d.store.x("INSERT INTO tasks(job,name,seq,state,spec) VALUES('other','rival',0,'pending',?)",
                       json.dumps(task.to_dict()))

    def test_the_claim_blocks_a_competing_launch_during_and_after_failed_staging(self):
        self.sim()
        self.held()
        self.pool.tick()
        key = ("sim", "continuation-a-s1")
        self.assertIn(key, self.d.staging)
        self.assertIn(key, self.pool.claimed())
        self.competitor()
        self.d.schedule()
        self.assertNotIn(("other", "rival"), self.d.staging, "staging holds the room")
        # The upload fails: the task is pending again, but the claim still holds its room.
        self.d.finish_stage(self.d.staging[key], "upload failed", [])
        self.assertEqual(self.row()["state"], "pending")
        self.now += 60                           # past eid's transport backoff: eid takes work again
        self.d.schedule()
        self.assertNotIn(("other", "rival"), self.d.staging, "the claim holds the room")
        self.assertIn("waiting for 4 threads on eid", self.row("rival", "other")["reason"])
        self.assertEqual(self.row()["state"], "pending", "schedule() leaves the claimed task to its claim")
        # The claim stages it again on eid and, once started, lets go.
        self.pool.tick()
        self.assertIn(key, self.d.staging)
        self.d.finish_stage(self.d.staging[key], None, [])
        self.assertEqual((self.row()["state"], self.row()["host"]), ("running", "eid"))
        self.pool.tick()
        self.assertEqual(self.pool.claims, {})

    def test_an_expired_claim_frees_the_room(self):
        self.sim()
        self.held()
        self.pool.tick()
        key = ("sim", "continuation-a-s1")
        self.d.finish_stage(self.d.staging[key], "upload failed", [])
        self.d.inv.hosts["eid"].up = False       # never comes back within the claim's life
        self.now += 61 * 60
        self.pool.tick()
        self.assertEqual(self.pool.claims, {})
        self.assertEqual(self.events("tail-claim-released")[-1]["reason"],
                         "expired: not started within tail_claim_ttl_min")


class SpotLossSteeringTests(TailCase):
    def lose(self, instance):
        self.up(instance=instance)
        self.sim(f"on-{instance}")  # work on the instance keeps it up until the loss
        self.due = {"ec2-status"}
        self.pool.script = Mock(return_value=subprocess.CompletedProcess([], 0, "", ""))  # status lists nothing
        self.pool.tick()
        self.assertEqual(self.pool.s["state"], "idle")

    def request(self):
        self.job("arm")
        name = f"arm-{len(self.events('approval-needed'))}"
        task = Task(name, ["{input:" + self.arm_key + "}"], arch="aarch64", hosts=["ec2"],
                    inputs=[self.arm_key], threads=2, est_h=4)
        self.d.store.x("INSERT INTO tasks(job,name,seq,state,spec) VALUES('arm',?,0,'pending',?)",
                       name, json.dumps(task.to_dict()))
        self.pool.tick()
        return self.events("approval-needed")[-1]

    def up_types(self):
        budget.grant(self.d.store, 100, "test budget", self.now)
        self.pool.script = Mock(return_value=subprocess.CompletedProcess([], 0, "i-new\n", ""))
        request = self.events("approval-needed")[-1]
        self.pool.approve(request["approval"], max_hours=2, max_usd=5)
        args = self.pool.script.call_args.args
        return args[args.index("-t") + 1]

    def test_one_loss_keeps_the_type(self):
        self.lose("i-1")
        event = self.request()
        self.assertEqual(event["instance_type"], "mock")
        self.assertNotIn("type_note", event)
        self.assertEqual(self.up_types(), "mock,mockfb")

    def test_two_losses_switch_the_next_launch_to_the_fallback_within_the_approval(self):
        self.lose("i-1")
        self.now += 3600
        self.lose("i-2")
        event = self.request()
        self.assertEqual(event["instance_type"], "mockfb")
        self.assertIn("2 spot losses of mock", event["type_note"])
        self.assertEqual(self.up_types(), "mockfb,mock")
        self.assertEqual(self.events("ec2-launching")[-1]["instance_type"], "mockfb")
        self.assertIn("preferred over mock", self.events("ec2-launching")[-1]["type_note"])

    def test_losses_outside_the_window_or_an_unpriced_fallback_keep_the_type(self):
        self.lose("i-1")
        self.lose("i-2")
        self.now += 25 * 3600
        self.assertEqual(self.request()["instance_type"], "mock")
        self.d.store.update("approvals", dict(id=self.pool.s["approval"]), state="withdrawn")
        self.pool.s = dict(state="idle")
        self.lose("i-3")
        self.lose("i-4")
        del self.pool.cfg["instance_types"]["mockfb"]["spot_usd_h"]
        self.assertEqual(self.request()["instance_type"], "mock", "never a type outside the approved list")

    def test_an_over_budget_approval_is_still_refused(self):
        self.lose("i-1")
        self.lose("i-2")
        self.request()
        budget.grant(self.d.store, 1, "small budget", self.now)
        with self.assertRaises(budget.BudgetError):
            self.pool.approve(self.events("approval-needed")[-1]["approval"], max_hours=2, max_usd=5)
        self.assertNotIn("up", [c.args[0] for c in self.pool.script.call_args_list])


class LearnedSizingTests(TailCase):
    """worth(): learned eta and ec2's learned speed size the request once enough keys back the speed."""

    def setUp(self):
        super().setUp()
        self.pool.s = dict(state="idle")
        self.pool.host = None
        self.job("arm")
        task = Task("arm-only", ["true"], arch="aarch64", hosts=["ec2"], threads=2, est_h=4)
        self.d.store.x("INSERT INTO tasks(job,name,seq,state,spec) VALUES('arm','arm-only',0,'pending',?)",
                       json.dumps(task.to_dict()))
        self.pool.cfg["setup_h"] = 0.25

    def sized(self, keys, estimate):
        model = Mock(host_speeds=Mock(return_value=("home", {"home": (1.0, None), "ec2": (0.5, keys)})))
        with patch.object(self.d.learner, "refresh", return_value=model), \
                patch.object(self.d, "learned", return_value=estimate):
            worth, details = self.pool.worth(self.pool.eligible())
        return details["ec2_eta_h"]

    def test_sizing_uses_learned_eta_and_speed(self):
        # The mock type: speed 2, 16 usable threads; one 2-thread task. Today's: est_h 4 / 2 + setup.
        self.assertAlmostEqual(self.sized(3, Estimate(eta_h=6, level="key")), 4 / 2 + 0.25, msg="too few keys")
        # Learned speed 0.5 x type speed 2: an eta from other hosts' samples, 6 h, runs 6 h here.
        self.assertAlmostEqual(self.sized(7, Estimate(eta_h=6, level="key")), 6 + 0.25)
        # An eta measured on ec2 itself needs only the type's speed.
        self.assertAlmostEqual(self.sized(7, Estimate(eta_h=6, level="key@host")), 3 + 0.25)
        # No eta: est_h at the learned rate.
        self.assertAlmostEqual(self.sized(7, Estimate()), 4 + 0.25)
        # An earned bound on ec2 sets the longest task: 20 h / speed 2.
        self.assertAlmostEqual(self.sized(7, Estimate(eta_h=6, level="key", bound_h=20)), 10 + 0.25)


if __name__ == "__main__":
    unittest.main()

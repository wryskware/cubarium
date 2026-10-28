"""Independent requirement checks with isolated stores and inert I/O boundaries.

No provider script, simulation, transfer worker or real launcher is executed.
All numbers below are fixture inputs, not assertions about tuned defaults.
"""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import Mock, patch

from labkit import budget, ec2, transfer
from labkit.core import Task
from labkit.daemon import Daemon
from labkit.hosts import Host, Inventory
from labkit.learn import Estimate
from labkit.store import Paths, read_events

REPO = Path(__file__).resolve().parents[3]


class IndependentTailTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory(prefix=".ec2-independent-", dir=REPO)
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        self.now = 2_000_000.0
        self.paths = Paths(self.root / "state", self.root / "cache", self.root / "runs", self.root / "hosts.toml")
        self.paths.hosts.write_text('[hosts.home]\nkind="local"\ncpus=4\n')
        info = dict(arch="aarch64", cpus=16, mem_gb=32, speed=1, spot_usd_h=2)
        inventory = Inventory(dict(
            hosts=dict(home=dict(kind="local", cpus=4, groups=[[0, 1, 2, 3]], speed=2,
                                 max_cpu_fraction=1, reserve_cpus=0, max_mem_gb=32, external_load=False)),
            build=dict(threads=1, mem_gb=1, seed_targets=[]),
            ec2=dict(types=["primary"], max_cpu_fraction=1, reserve_cpus=0, reserve_mem_gb=0,
                     tail_fraction=1, tail_hold_min=1, tail_check_s=1, tail_min_benefit_usd=0.2,
                     tail_max_delay_frac=0.05, tail_local_usd_thread_h=0.1,
                     tail_task_cooldown_h=2, tail_instance_cooldown_min=3, tail_claim_ttl_min=4,
                     spot_loss_limit=3, spot_loss_window_h=2, learned_speed_min_keys=4,
                     setup_h=0.2, egress_free_gb_month=0, egress_usd_gb=0.5,
                     instance_types=dict(primary=dict(info, fallback="reserve"), reserve=dict(info)))))
        # Even an accidental call to the provider boundary is inert in every test.
        self.script = self.enterContext(patch.object(ec2.Ec2Pool, "script", autospec=True,
            return_value=subprocess.CompletedProcess([], 0, "i-abc123", "launched reserve;")))
        self.d = Daemon(self.paths, inventory, clock=lambda: self.now, log=lambda _: None)
        self.addCleanup(self.d.store.db.close)
        self.addCleanup(lambda: self.d.pool.shutdown(wait=False))
        self.addCleanup(lambda: self.d.xfer.shutdown(wait=False))
        self.d.pool.submit = Mock(side_effect=AssertionError("unexpected background work"))
        self.d.xfer.submit = Mock()  # stages are completed explicitly, never by a worker
        self.pool = self.d.ec2
        self.pool.host = Host("ec2", kind="ec2", arch="aarch64", cpus=16, groups=[list(range(16))],
                              max_cpu_fraction=1, reserve_cpus=0, max_mem_gb=32, speed=1, price_usd_h=2,
                              root=str(self.root / "remote"))
        self.pool.s = dict(state="up", type="primary", instance="i-fixture", launched=self.now,
                           max_hours=20, max_usd=40, tail_since=self.now - 61)
        self.home = self.d.inv.hosts["home"]
        for name in ("ec2", "home"):
            self.d.launchers[name] = Mock()
            self.d.launchers[name].name = "inert"
        self.d.fetch_task = Mock()
        self.d.cleanup_task = Mock()
        self.d.local_load = Mock()
        self.d._due = Mock(side_effect=lambda name, interval: name == "ec2-tail-check")
        self.d.prepare = Mock(return_value=(dict(cwd=str(self.root)),
            dict(lab=str(self.root / "lab"), taskwrap=None), []))
        self.d.learned = Mock(return_value=Estimate())
        self.model = Mock()
        self.model.host_speeds.return_value = ("home", {})
        self.d.learner.refresh = Mock(return_value=self.model)
        self.enterContext(patch("labkit.ec2.mem_available_gb", return_value=32))
        self.enterContext(patch("labkit.daemon.mem_available_gb", return_value=32))
        self.d.store.x("INSERT INTO jobs(id,kind,state,spec,out,kstate,submitted,priority) "
                       "VALUES('job','ab','running','{}',?,'{}',0,0)", str(self.paths.runs / "job"))
        # A literal source identity is sufficient: no git checkout or compiler is needed.
        self.arm = self.d.ctx.binary(REPO, "a" * 40, arch="aarch64")
        self.native = self.d.ctx.binary(REPO, "a" * 40, arch="x86_64")
        for key in (self.arm, self.native):
            path = self.root / key.replace(":", "-")
            path.write_bytes(b"cached fixture")
            self.d.store.x("INSERT INTO artifacts(key,path) VALUES(?,?)", key, str(path))

    def insert(self, task, state="running", host="ec2"):
        self.d.store.x("INSERT INTO tasks(job,name,seq,state,spec,host,grp,unit,attempts,started) "
                       "VALUES('job',?,0,?,?,?,0,?,1,?)", task.name, state, json.dumps(task.to_dict()),
                       host, task.name, self.now)
        return task

    def row(self, name="tail"):
        return self.d.store.one("SELECT * FROM tasks WHERE job='job' AND name=?", name)

    def write_run(self, run, minute=40, checkpoint=40):
        run.mkdir(parents=True, exist_ok=True)
        (run / "status").write_text(f"minute={minute} end=100")
        (run / "args").write_text("fixture\n")
        cp = run / "ckpt" / f"m{checkpoint:06d}"
        cp.mkdir(parents=True)
        (cp / "minute").write_text(str(checkpoint))
        for layer in transfer.LAYERS:
            (cp / layer).write_bytes(b"complete")
        return cp

    def tail(self, name="tail", current=40, checkpoint=40, **changes):
        out = self.paths.runs / "job" / name
        self.write_run(out / "run", current, checkpoint)
        spec = dict(arch="aarch64", hosts=["ec2"], threads=2, mem_gb=1, est_h=6,
                    inputs=[self.arm], outputs=str(out), l3=True,
                    resume_argv=["{input:" + self.arm + "}", "resume={out}/run"],
                    meta=dict(start_minute=0, total_minutes=100))
        spec.update(changes)
        return self.insert(Task(name, ["{input:" + self.arm + "}", "run={out}/run"], **spec))

    def plan(self):
        return self.pool.tail_plan(self.pool.on_ec2(), self.now)

    def events(self, name):
        return [e for e in read_events(self.paths.events)[0] if e["event"] == name]

    def remote_home(self):
        # A local-capacity SSH host exercises the real stage/finish path without SSH.
        self.home.kind = "ssh"
        self.home.root = str(self.root / "home")
        self.d.transports["home"] = Mock()

    def pending_arm(self):
        self.pool.s = dict(state="idle")
        self.pool.host = None
        return self.insert(Task("pending", ["fixture"], arch="aarch64", hosts=["ec2"],
                                threads=2, est_h=6), state="pending")

    def loss(self, at, kind="primary"):
        before = self.now
        self.now = at
        self.pool.s.update(type=kind, instance=f"i-{kind}-{at}")
        self.pool.record_loss()
        self.now = before

    def test_reservation_survives_tail_admission(self):
        self.tail()
        self.insert(Task("occupant", ["fixture"], hosts=["home"], threads=2, est_h=0.5), host="home")
        reserved = self.insert(Task("reserved", ["fixture"], hosts=["home"], threads=4, est_h=1,
                                    priority=10), state="pending", host=None)
        self.d.schedule()
        self.assertEqual(self.d.reservations["home"][0][2].name, reserved.name)
        self.assertEqual(self.plan()["moves"], [], "room now must not delay the four-thread reservation")
        # EASY also permits a long tail when the reservation can coexist with it.
        reserved.threads = 2
        deadline = self.d.reservations["home"][0][1]
        self.d.reservations["home"] = [(10, deadline, reserved)]
        self.assertEqual(len(self.plan()["moves"]), 1, "safe coexistence must remain admissible")

    def test_only_marginal_billed_time_counts(self):
        self.home.cpus, self.home.groups = 2, [[0, 1]]
        self.tail("first")
        second = self.tail("second")
        self.assertEqual(self.plan()["moves"], [], "moving one tied tail cannot shorten the bill")
        (Path(second.outputs) / "run/status").write_text("minute=90 end=100")
        plan = self.plan()
        self.assertEqual([m["task"].name for m in plan["moves"]], ["first"])
        self.assertAlmostEqual(plan["saved_h"], 3.0)  # 3.6 h minus the remaining 0.6 h

    def test_typical_finish_time_bounds_the_move(self):
        self.tail()
        self.home.speed = 0.5  # 7.2 h at home, versus 3.6 h left on EC2
        self.assertEqual(self.plan()["moves"], [], "a cheaper but slower move must stay on EC2")
        self.home.speed = 2
        self.assertEqual(len(self.plan()["moves"]), 1)

    def test_every_unfinished_run_needs_complete_layers(self):
        task = self.tail(meta=dict(batch=True))
        root = Path(task.outputs)
        batch = root / "batch"
        batch.mkdir()
        (batch / "batch.json").write_text(json.dumps(dict(args=dict(hours=100 / 60),
            runs=[dict(arm="a", seed=1), dict(arm="b", seed=1)])))
        self.write_run(batch / "a/s1/run")
        cp = self.write_run(batch / "b/s1/run")
        # A minute marker and fresh mirror timestamp cannot replace missing layer data.
        for layer in transfer.LAYERS:
            (cp / layer).unlink()
        self.d.store.kv_set("ckptfetch:job:tail", self.now)
        self.assertEqual(self.plan()["moves"], [], "the second unfinished world has only a timestamp")
        for layer in transfer.LAYERS:
            (cp / layer).write_bytes(b"complete")
        self.assertEqual(len(self.plan()["moves"]), 1)

    def test_running_resumable_and_same_commit_cache_are_required(self):
        task = self.tail()
        for field, bad in (("resume_argv", None), ("est_h", None)):
            with self.subTest(field=field):
                spec = task.to_dict()
                spec[field] = bad
                self.d.store.update("tasks", dict(job="job", name="tail"), spec=json.dumps(spec))
                self.assertEqual(self.plan()["moves"], [])
        self.d.store.update("tasks", dict(job="job", name="tail"), spec=json.dumps(task.to_dict()), state="pending")
        self.assertEqual(self.pool.tail_plan([self.row()], self.now)["moves"], [])
        self.d.store.update("tasks", dict(job="job", name="tail"), state="running")
        self.d.store.x("DELETE FROM artifacts WHERE key=?", self.native)
        # An artifact for a different commit must not satisfy the native requirement.
        wrong = self.d.ctx.binary(REPO, "b" * 40, arch="x86_64")
        (self.root / "wrong").write_bytes(b"different commit")
        self.d.store.x("INSERT INTO artifacts(key,path) VALUES(?,?)", wrong, str(self.root / "wrong"))
        self.d.ensure_input = Mock(return_value=False)  # provider/build boundary stays inert
        self.assertEqual(self.plan()["moves"], [], "missing native artifact must not stop useful EC2 work")
        self.d.ensure_input.assert_called_with(self.native, "job")
        self.d.launchers["ec2"].stop.assert_not_called()

    def test_claim_is_charged_before_stop_and_fetch(self):
        self.home.cpus, self.home.groups = 2, [[0, 1]]
        self.tail()
        seen = []
        def observe(*_):
            seen.append((bool(self.pool.claimed()), self.d.usage()["home"].threads))
        self.d.launchers["ec2"].stop.side_effect = observe
        self.d.fetch_task.side_effect = observe
        self.pool.move_tail([])
        self.assertEqual(seen, [(True, 2), (True, 2)], "destination room must be charged during stop and fetch")
        self.assertEqual((self.row()["state"], self.row()["host"]), ("running", "home"))
        self.assertFalse(self.pool.claims)

    def test_claim_survives_failed_staging_until_real_start(self):
        self.remote_home()
        self.tail()
        self.pool.move_tail([])
        key = ("job", "tail")
        self.assertIn(key, self.pool.claimed())
        self.assertEqual(self.d.usage()["home"].threads, 2, "staging and claim must not double charge")
        self.d.finish_stage(self.d.staging[key], "injected upload failure", [])
        self.now += 60
        self.assertIn(key, self.pool.claimed(), "failed staging must keep its claim")
        self.assertEqual(self.d.usage()["home"].threads, 2)
        self.insert(Task("rival", ["fixture"], hosts=["home"], threads=4, est_h=1), state="pending", host=None)
        self.d.schedule()
        self.assertNotIn(("job", "rival"), self.d.staging, "another task cannot steal claimed capacity")
        self.pool.keep_claims()
        self.d.finish_stage(self.d.staging[key], None, [])
        self.pool.keep_claims()
        self.assertEqual(self.row()["state"], "running")
        self.assertFalse(self.pool.claims, "a successful start releases the claim")

    def test_claim_expires_after_failed_staging(self):
        self.remote_home()
        self.tail()
        self.pool.move_tail([])
        self.d.finish_stage(self.d.staging[("job", "tail")], "injected upload failure", [])
        self.home.up = False
        self.now += self.pool.cfg["tail_claim_ttl_min"] * 60 - 1
        self.pool.keep_claims()
        self.assertTrue(self.pool.claims)
        self.now += 2
        self.pool.keep_claims()
        self.assertFalse(self.pool.claims, "TTL must free abandoned destination capacity")
        self.assertEqual(self.d.usage()["home"].threads, 0)

    def test_failed_fetch_never_starts_home_and_logs_abort(self):
        # The remote listing is valid; the subsequent fetch leaves no usable home checkpoint.
        for name, raises in (("empty", False), ("error", True)):
            with self.subTest(fetch=name):
                task = self.tail(name)
                cp = Path(task.outputs) / "run/ckpt/m000040"
                for layer in transfer.LAYERS:
                    (cp / layer).unlink()
                self.d.store.kv_set(f"ckptseen:job:{name}", {"run": "m000040"})
                self.d.fetch_task.side_effect = OSError("injected fetch error") if raises else None
                self.pool.s.pop("tail_last", None)
                self.pool.move_tail([])
                row = self.row(name)
                self.assertEqual(row["state"], "pending")
                spec = json.loads(row["spec"])
                self.assertEqual((spec["arch"], spec["hosts"], spec["inputs"]), ("aarch64", ["ec2"], [self.arm]))
                self.d.launchers["home"].start.assert_not_called()
                self.assertFalse(self.pool.claims)
                self.assertTrue(any(e["task"] == name for e in self.events("tail-move-aborted")),
                                "every failed fetch without a home checkpoint must emit tail-move-aborted")
                self.d.store.x("DELETE FROM tasks WHERE job='job' AND name=?", name)

    def test_task_and_instance_cooldowns(self):
        self.tail()
        self.d.store.kv_set(ec2.MOVES, {"job/tail": self.now - 2 * 3600 + 1})
        self.assertEqual(self.plan()["moves"], [], "task still within cooldown")
        self.now += 2
        self.pool.move_tail([])
        self.assertEqual(self.row()["host"], "home")
        self.tail("next")
        self.now += self.pool.cfg["tail_instance_cooldown_min"] * 60 - 1
        self.pool.move_tail([])
        self.assertEqual(self.row("next")["host"], "ec2", "instance still within cooldown")
        self.now += 2
        self.pool.move_tail([])
        self.assertEqual(self.row("next")["host"], "home")

    def test_spot_losses_steer_request_and_keep_launch_within_approval(self):
        self.pending_arm()
        for delta in (3, 2, 1):
            self.loss(self.now - delta)
        worthy, request = self.pool.worth(self.pool.eligible())
        self.assertTrue(worthy)
        self.assertEqual((request["instance_type"], request["fallback"]), ("reserve", "primary"))
        self.pool.open_request(request)
        budget.grant(self.d.store, 30, "fixture approval", self.now)
        self.pool.approve(self.pool.s["approval"], 10, 20)
        args = self.script.call_args.args[1:]
        self.assertEqual(args[args.index("-t") + 1].split(","), ["reserve", "primary"])
        self.assertNotIn("--on-demand", args)
        self.assertNotIn("--ondemand", args)

    def test_old_and_other_type_losses_do_not_steer(self):
        self.pending_arm()
        for delta in (7201, 7202, 7203):
            self.loss(self.now - delta)
        for delta in (1, 2, 3):
            self.loss(self.now - delta, kind="unrelated")
        self.loss(self.now - 1)
        self.assertEqual(self.pool.worth(self.pool.eligible())[1]["instance_type"], "primary")
        self.loss(self.now - 2)
        self.loss(self.now - 3)
        self.assertEqual(self.pool.worth(self.pool.eligible())[1]["instance_type"], "reserve")

    def test_unpriced_fallback_never_reaches_launch(self):
        self.pending_arm()
        del self.pool.cfg["instance_types"]["reserve"]["spot_usd_h"]
        for delta in (1, 2, 3):
            self.loss(self.now - delta)
        _, request = self.pool.worth(self.pool.eligible())
        self.assertEqual(request["instance_type"], "primary")
        self.pool.open_request(request)
        budget.grant(self.d.store, 30, "fixture approval", self.now)
        self.pool.approve(self.pool.s["approval"], 10, 20)
        args = self.script.call_args.args[1:]
        self.assertEqual(args[args.index("-t") + 1], "primary", "an unpriced fallback is outside the approved set")

    def test_transfer_cost_still_restricts_budget_and_instance_limit(self):
        self.pending_arm()
        for delta in (1, 2, 3):
            self.loss(self.now - delta)
        _, request = self.pool.worth(self.pool.eligible())
        self.pool.open_request(request)
        budget.grant(self.d.store, 10, "fixture approval", self.now)
        budget.record_transfer(self.d.store, self.now, "old-instance", 4 * budget.GB, "fixture")
        with self.assertRaises(budget.BudgetError):  # $8 left after $2 egress, not $10
            self.pool.approve(self.pool.s["approval"], 10, 9)
        self.script.assert_not_called()
        # The same compute-plus-transfer rule must still down an already running instance.
        self.pool.s = dict(state="up", type="reserve", instance="i-current", launched=self.now - 1800,
                           max_hours=10, max_usd=2)
        self.pool.host = Host("ec2", kind="ec2", cpus=16, price_usd_h=2)
        budget.record_transfer(self.d.store, self.now, "i-current", 3 * budget.GB, "fixture")
        self.pool.down = Mock()
        self.pool.tick()
        self.pool.down.assert_called_once_with("limit reached")  # $1 compute + $1.50 transfer

    def test_sizing_earns_speed_and_uses_longest_bound(self):
        self.pending_arm()
        self.pool.cfg["instance_types"]["primary"]["speed"] = 2
        self.home.speed = 1  # reference frame: learned EC2 ratio is 0.5
        self.d.learned.return_value = Estimate(eta_h=8, level="key", bound_h=18)
        for keys, expected in ((3, 3.2), (4, 9.2)):
            with self.subTest(keys=keys):
                self.model.host_speeds.return_value = ("home", {"home": (1, None), "ec2": (0.5, keys)})
                details = self.pool.worth(self.pool.eligible())[1]
                self.assertAlmostEqual(details["ec2_eta_h"], expected)
        # An earned speed alone cannot replace the longest task's est_h fallback.
        self.d.learned.return_value = Estimate(eta_h=1, level="key")
        self.assertAlmostEqual(self.pool.worth(self.pool.eligible())[1]["ec2_eta_h"], 3.2)
        self.d.learned.return_value = Estimate(eta_h=8, level="key@host", bound_h=18)
        self.assertAlmostEqual(self.pool.worth(self.pool.eligible())[1]["ec2_eta_h"], 9.2)

    def test_benefit_subtracts_costs_and_caps_billed_hours(self):
        self.tail(current=50, checkpoint=25)  # EC2 left 3 h; home 2.25 h, of which replay is 0.75 h
        self.insert(Task("waiting", ["fixture"], hosts=["home"], threads=2, est_h=1), state="pending", host=None)
        # Exactly 2 GB at $0.50/GB; no large checkpoint is actually allocated.
        self.enterContext(patch("labkit.ec2.fetch_gb", return_value=2))
        plan = self.plan()
        # $6 saved - $1 transfer - (2 x .75 x $.1) replay - (2 x 2.25 x $.1) displaced.
        self.assertAlmostEqual(plan["cost_usd"], 1.6)
        self.assertAlmostEqual(plan["benefit_usd"], 4.4)
        self.pool.cfg["tail_min_benefit_usd"] = 4.5
        self.assertEqual(self.plan()["moves"], [], "benefit must exceed the configured floor")
        self.pool.cfg["tail_min_benefit_usd"] = 0.2
        for cap in (dict(max_hours=0.5, max_usd=40), dict(max_hours=20, max_usd=1)):
            with self.subTest(cap=cap):
                self.pool.s.update(cap)
                self.assertEqual(self.plan()["moves"], [], "approval ends billing after half an hour anyway")

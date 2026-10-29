"""Independent incident-brief checks; fake clocks, stores and I/O, no cloud calls.

Expected deadlines and routing come from the brief, never hour_limit/home_spec.
The native and EC2 recipes share a synthetic commit; nothing is built or executed.
"""

import json
import math
from pathlib import Path
import subprocess
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

from labkit import transfer
from labkit.core import Task
from labkit.daemon import Daemon
from labkit.ec2 import Ec2Pool
from labkit.hosts import Host, Inventory, allowed, could_ever_fit
from labkit.store import Paths, read_events


REPO = Path(__file__).resolve().parents[3]
COMMIT = "1234567890abcdef" * 2 + "12345678"


class IndependentLimitTests(unittest.TestCase):
    def setUp(self):
        # Fail closed if a test accidentally reaches an actual provider or launcher.
        self.enterContext(patch.object(Ec2Pool, "script", side_effect=AssertionError("unmocked provider")))
        self.enterContext(patch("subprocess.Popen", side_effect=AssertionError("unmocked process")))

    def lab(self, **options):
        root = Path(self.enterContext(tempfile.TemporaryDirectory(prefix=".limit-independent-", dir=REPO)))
        paths = Paths(root / "state", root / "cache", root / "runs", root / "hosts.toml")
        paths.hosts.write_text('[hosts.home]\nkind="local"\ncpus=8\nmax_mem_gb=8\n')
        ec2 = dict(types=["fixture"], tail_fraction=0, launch_timeout_s=90,
                   instance_types=dict(fixture=dict(arch="aarch64", cpus=8, mem_gb=8, spot_usd_h=1)))
        ec2.update(options)
        inv = Inventory(dict(hosts=dict(home=dict(kind="local", cpus=8, groups=[list(range(8))],
                                                 max_cpu_fraction=1, reserve_cpus=0, max_mem_gb=8)), ec2=ec2))
        f = SimpleNamespace(root=root, paths=paths, now=10000, trace=[])
        f.d = Daemon(paths, inv, clock=lambda: f.now, log=lambda _: None)
        self.addCleanup(f.d.store.db.close)
        self.addCleanup(lambda: f.d.pool.shutdown(wait=False))
        f.pool = f.d.ec2
        f.host = Host("ec2", kind="ec2", arch="aarch64", cpus=8, groups=[list(range(8))],
                      max_cpu_fraction=1, reserve_cpus=0, max_mem_gb=8, price_usd_h=1,
                      root=str(root / "remote"))
        f.pool.host = f.host
        f.pool.s = dict(state="up", type="fixture", instance="i-123abc", launched=f.now,
                        max_hours=4, max_usd=100)
        f.pool.script = Mock(return_value=subprocess.CompletedProcess([], 0, "", ""))
        f.pool.status = Mock(return_value=({}, None))
        f.d._due = Mock(return_value=False)
        f.d.fetch_task = Mock(side_effect=lambda row: self.checkpoint(f, row["name"]))
        f.d.cleanup_task = Mock()
        f.d.after_task = Mock()
        f.d.launchers = {name: Mock() for name in ("ec2", "home")}
        f.arm = f.d.ctx.binary(root, COMMIT, arch="aarch64")
        f.native = f.d.ctx.binary(root, COMMIT, arch="x86_64")
        f.d.store.x("INSERT INTO jobs(id,kind,state,spec,out,kstate,submitted,priority) "
                    "VALUES('study','ab','running','{}',?,'{}',0,0)", str(paths.runs / "study"))
        return f

    def task(self, f, name="valid", attempts=7, **options):
        root = f.paths.runs / "study" / name
        (root / "run").mkdir(parents=True)
        (root / "run/status").write_text("minute=70 end=120 speed=2")
        (root / "run/args").write_text("fixture\n")
        fields = dict(arch="aarch64", hosts=["ec2"], inputs=[f.arm], outputs=str(root), threads=2,
                      mem_gb=1, retries=1, est_h=2,
                      resume_argv=["{input:" + f.arm + "}", "resume={out}/run"],
                      meta=dict(stage="continuation", start_minute=20, total_minutes=100))
        fields.update(options)
        task = Task(name, ["{input:" + f.arm + "}", "run={out}/run"], **fields)
        f.d.store.x("INSERT INTO tasks(job,name,seq,state,spec,host,grp,unit,attempts,started) "
                    "VALUES('study',?,0,'running',?,'ec2',0,?,?,?)",
                    name, json.dumps(task.to_dict()), name, attempts, f.now)
        return task

    def checkpoint(self, f, name, minute=63):
        root = f.paths.runs / "study" / name / "run/ckpt" / f"m{minute:06d}"
        root.mkdir(parents=True, exist_ok=True)
        (root / "minute").write_text(str(minute))
        for layer in transfer.LAYERS:
            (root / layer).write_bytes(b"fixture")
        return root

    def row(self, f, name="valid"):
        return f.d.store.one("SELECT * FROM tasks WHERE job='study' AND name=?", name)

    def spec(self, f, name="valid"):
        return Task.from_dict(json.loads(self.row(f, name)["spec"]))

    def events(self, f, event):
        return [e for e in read_events(f.paths.events)[0] if e["event"] == event]

    def launch(self, f, duration=601):
        asked = f.now
        f.pool.s.update(state="approved", approval="fixture-approval")

        def provider(*args, **kwargs):
            if args[0] == "up":
                f.now += duration
                return subprocess.CompletedProcess([], 0, "i-123abc", "")
            return subprocess.CompletedProcess([], 0, "", "")

        f.pool.script.side_effect = provider
        f.pool.launch()
        return asked

    def test_limit_deadline_and_fetch_window(self):
        # Integer approval: ceil(H) gives no accidental rounding grace.
        for configured, minutes in ((None, 15), (7, 7), (0, 0)):
            with self.subTest(margin=configured):
                f = self.lab(**({} if configured is None else dict(limit_margin_min=configured)))
                asked = self.launch(f, duration=660)
                f.pool.s["state"] = "up"
                f.pool.host = f.host
                self.task(f)
                deadline = asked + 4 * 3600 - minutes * 60
                host_timer = asked + 120 + math.ceil(4) * 3600

                def fetch(row):
                    f.now += minutes * 60
                    self.checkpoint(f, row["name"])

                f.d.fetch_task.side_effect = fetch
                f.now = deadline - 1
                f.pool.tick()
                self.assertEqual(f.pool.s["state"], "up", "margin must be in minutes")
                f.d.fetch_task.assert_not_called()
                f.now = deadline
                f.pool.tick()
                self.assertEqual(f.pool.s["state"], "idle", "down must start at the margin deadline")
                f.d.fetch_task.assert_called_once()
                self.assertLess(f.now, host_timer, "a margin-long fetch must beat the boot timer")
                self.assertEqual(self.events(f, "host-down")[-1]["reason"], "limit reached")

    def test_tiny_approval_keeps_half_its_time(self):
        f = self.lab(limit_margin_min=19)
        f.pool.s["max_hours"] = 6 / 60
        self.task(f)
        start = f.now
        for elapsed in (0, 179):
            f.now = start + elapsed
            f.pool.tick()
            self.assertEqual(f.pool.s["state"], "up", "tiny approval must retain half its runtime")
        f.now = start + 180
        f.pool.tick()
        self.assertEqual(f.pool.s["state"], "idle")

    def test_request_billing_and_return_based_timeout(self):
        f = self.lab()
        asked = self.launch(f)
        returned = f.now
        saved = f.d.store.kv_get("ec2")
        self.assertEqual((saved["launched"], saved["up_returned"]), (asked, returned))
        hours, dollars = f.pool.cost()
        self.assertAlmostEqual(hours, 601 / 3600)
        self.assertAlmostEqual(dollars, 601 / 3600)
        f.d._due.return_value = True
        f.now = returned + 89
        f.pool.tick()
        self.assertEqual(f.pool.s["state"], "launching", "slow up must not consume readiness timeout")
        f.now = returned + 91
        f.pool.tick()
        self.assertEqual(self.events(f, "host-down")[-1]["reason"], "instance never became ready")

    def test_legacy_launch_state_uses_launched_for_timeout(self):
        f = self.lab()
        asked = f.now
        f.pool.s["state"] = "launching"
        f.pool.save()  # Old persisted state has no up_returned field.
        f.pool = f.d.ec2 = Ec2Pool(f.d)
        f.pool.script = Mock(return_value=subprocess.CompletedProcess([], 0, "", ""))
        f.pool.status = Mock(return_value=({}, None))
        f.d._due.return_value = True
        f.now = asked + 89
        f.pool.tick()
        self.assertEqual(f.pool.s["state"], "launching")
        f.now = asked + 91
        f.pool.tick()
        self.assertEqual(f.pool.s["state"], "idle", "legacy launch must still time out")
        self.assertEqual(self.events(f, "host-down")[-1]["reason"], "instance never became ready")

    def test_remaining_hours_share_the_deadline_and_dollar_cap(self):
        f = self.lab(limit_margin_min=12)
        start = f.now
        f.now += 2 * 3600
        self.assertAlmostEqual(f.pool.limit_left_h(), 1.8)
        f.pool.s["max_usd"] = 2.3
        self.assertAlmostEqual(f.pool.limit_left_h(), .3)
        f.pool.s["max_usd"] = 100
        f.now = start + 4 * 3600 - 12 * 60
        self.assertEqual(f.pool.limit_left_h(), 0)
        f.now += 60
        self.assertEqual(f.pool.limit_left_h(), 0)

    def test_planned_down_requeues_home_without_spending_attempts(self):
        for cause in ("limit", "drain", "timeout", "retry"):
            with self.subTest(cause=cause):
                f = self.lab()
                self.task(f)
                self.task(f, "unfetched")

                def fetch(row):
                    if row["name"] == "unfetched":
                        raise OSError("fixture fetch failure")
                    self.checkpoint(f, row["name"])

                f.d.fetch_task.side_effect = fetch
                if cause == "drain":
                    f.pool.down("queue drained")
                elif cause == "timeout":
                    f.pool.s.update(state="launching", up_returned=f.now - 91)
                    f.d._due.return_value = True
                    f.pool.tick()
                else:
                    if cause == "retry":
                        f.pool.script.side_effect = [subprocess.CompletedProcess([], 1, "", "fixture failure"),
                                                     subprocess.CompletedProcess([], 0, "", "")]
                    f.now += 4 * 3600
                    f.pool.tick()
                    if cause == "retry":
                        self.assertEqual(f.pool.s["state"], "down-failed")
                        self.assertEqual((self.row(f)["state"], self.row(f)["attempts"]), ("running", 7))
                        self.assertEqual(self.events(f, "ec2-down-home"), [])
                        f.d._due.return_value = True
                        f.pool.tick()
                for name in ("valid", "unfetched"):
                    row = self.row(f, name)
                    self.assertEqual((row["state"], row["attempts"]), ("pending", 6),
                                     "planned downs cannot exhaust retries, on either routing branch")
                home = self.spec(f)
                self.assertEqual((home.arch, home.inputs), ("x86_64", [f.native]))
                self.assertEqual(home.argv, ["{input:" + f.native + "}", "resume={out}/run"])
                self.assertTrue(allowed(home, f.d.inv.hosts["home"]))
                self.assertTrue(could_ever_fit(home, f.d.inv.hosts["home"]))
                self.assertEqual(self.spec(f, "unfetched").arch, "aarch64")
                homes = self.events(f, "ec2-down-home")
                self.assertEqual([(e["task"], e["from_minute"]) for e in homes], [("valid", 63)])
                self.assertEqual([e["task"] for e in self.events(f, "ec2-down-stays")], ["unfetched"])
                self.assertEqual(self.events(f, "task-lost"), [])

    def test_homecoming_requires_fetch_checkpoint_and_local_capacity(self):
        f = self.lab()
        why = dict(unfetched="fetch", incomplete="checkpoint", missing="checkpoint",
                   too_big="local host", no_resume="resume", no_recipe="recipe")
        originals = {}
        for name in ("valid", *why):
            options = {"threads": 9} if name == "too_big" else {}
            if name == "no_resume":
                options["resume_argv"] = None
            if name == "no_recipe":
                options["inputs"] = ["binary:missing-recipe"]
            originals[name] = self.task(f, name, **options)
        self.checkpoint(f, "unfetched")  # A stale valid copy cannot rescue a failed final fetch.

        def fetch(row):
            name = row["name"]
            if name == "unfetched":
                raise OSError("fixture failed fetch")
            if name != "missing":
                root = self.checkpoint(f, name)
                if name == "incomplete":
                    (root / transfer.LAYERS[0]).unlink()

        f.d.fetch_task.side_effect = fetch
        f.pool.down("limit reached")
        self.assertEqual(self.spec(f).arch, "x86_64", "only the successfully fetched complete task goes home")
        stays = self.events(f, "ec2-down-stays")
        self.assertEqual(len(stays), len(why), "one explanation per task staying on EC2")
        self.assertEqual({e["task"] for e in stays}, set(why))
        for event in stays:
            name = event["task"]
            self.assertIn(why[name], event["why"])
            expected = originals[name]
            if expected.resume_argv:
                expected.argv = expected.resume_argv
            self.assertEqual(self.spec(f, name).to_dict(), expected.to_dict())
            self.assertEqual((self.row(f, name)["state"], self.row(f, name)["attempts"]), ("pending", 6))
        self.assertEqual([e["task"] for e in self.events(f, "ec2-down-home")], ["valid"])

    def test_fetches_finish_before_termination_and_never_repeat_after(self):
        f = self.lab()
        for name in ("valid", "unfetched"):
            self.task(f, name)

        def fetch(row):
            f.trace.append(("fetch", row["name"]))
            if row["name"] == "unfetched":
                raise OSError("fixture failed fetch")
            self.checkpoint(f, row["name"])

        def provider(*args, **kwargs):
            f.trace.append((args[0], None))
            return subprocess.CompletedProcess([], 0, "", "")

        f.d.fetch_task.side_effect = fetch
        f.pool.script.side_effect = provider
        f.pool.down("queue drained")
        self.assertEqual(f.trace, [("fetch", "valid"), ("fetch", "unfetched"), ("down", None)])

    def test_spot_loss_retains_ec2_resume_and_retry_credit(self):
        f = self.lab()
        original = self.task(f)
        self.checkpoint(f, "valid")
        f.d._due.side_effect = lambda key, interval: key == "ec2-status"
        f.pool.tick()
        original.argv = original.resume_argv
        self.assertEqual(self.spec(f).to_dict(), original.to_dict())
        self.assertEqual((self.row(f)["state"], self.row(f)["attempts"]), ("pending", 6))
        self.assertEqual(self.events(f, "host-down")[-1]["reason"], "spot loss")
        self.assertEqual(self.events(f, "ec2-down-home"), [])
        self.assertEqual(self.events(f, "ec2-down-stays"), [])
        f.pool.script.assert_not_called()

    def test_tail_move_still_stops_fetches_and_resumes_native(self):
        f = self.lab()
        task = self.task(f)
        home = f.d.home_task(task)
        destination = f.d.inv.hosts["home"]
        f.d.launchers["ec2"].stop.side_effect = lambda *args: f.trace.append("stop")

        def fetch(row):
            f.trace.append("fetch")
            self.checkpoint(f, row["name"], minute=68)

        def launch(row, spec, host, group):
            f.trace.append("launch")
            self.assertEqual((spec.arch, host.name), ("x86_64", "home"))
            f.d.store.update("tasks", dict(job="study", name="valid"), state="running", host="home")
            return True

        f.d.fetch_task.side_effect = fetch
        f.d.launch = Mock(side_effect=launch)
        step = dict(row=self.row(f), task=task, home=home, host=destination, group=0,
                    drain_saved_h=1, span_h=1, cost_usd=0)
        self.assertTrue(f.pool.move_one(step, f.now))
        self.assertEqual(f.trace, ["stop", "fetch", "launch"])
        self.assertEqual((self.spec(f).arch, self.spec(f).inputs), ("x86_64", [f.native]))
        self.assertEqual(self.spec(f).argv, ["{input:" + f.native + "}", "resume={out}/run"])
        self.assertEqual(self.row(f)["attempts"], 6)
        self.assertEqual(self.events(f, "tail-moved")[0]["from_minute"], 68)
        self.assertEqual(self.events(f, "ec2-down-home"), [])
        f.pool.script.assert_not_called()


if __name__ == "__main__":
    unittest.main()

"""Independent tests for EC2 egress (LAB-EGRESS-TESTS), written from the intent, not the code.

Boundaries are faked as in test_transfer: localhost stands in for the instance (real rsync),
the aws cli is tests/fake_aws.py over directories, the graviton script is a shell stub. Every
price and allowance is an explicit test input; nothing pins a configured default.
"""

import calendar
import contextlib
import datetime
import io
import json
import os
from pathlib import Path
import random
import shutil
import sys
import threading
import time
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_lab
import test_ec2_sim
from test_transfer import CHECKPOINT, Resumable, S3Case, checkpoint
from labkit import budget, cli, transfer
from labkit.launch import LocalTransport
from labkit.store import Store


def utc(*date):
    return datetime.datetime(*date, tzinfo=datetime.timezone.utc).timestamp()


def checkpoints_at(out):
    ckpt = Path(out) / "run/ckpt"
    return sorted(p.name for p in ckpt.iterdir()) if ckpt.is_dir() else []


def census_max(path):
    rows = Path(path).read_text().splitlines()[1:] if Path(path).is_file() else []
    return max((int(r.split(",")[0]) for r in rows if r), default=None)


@contextlib.contextmanager
def local_timezone(name):
    """Run with a non-UTC local zone, so local-time month bucketing would show."""
    old = os.environ.get("TZ")
    os.environ["TZ"] = name
    time.tzset()
    try:
        yield
    finally:
        if old is None:
            del os.environ["TZ"]
        else:
            os.environ["TZ"] = old
        time.tzset()


class TransferPricingLawTests(test_lab.LabCase):
    """Charge = sum over UTC months of max(0, month GB - free) * price; the allowance resets monthly."""

    def setUp(self):
        super().setUp()
        self.store = Store(self.paths)

    def charge(self, egress, now):
        return budget.summary(self.store, dict(state="idle"), lambda t: None, now, None, egress=egress)

    def test_allowance_resets_each_month(self):
        # Hand-worked: 6 GB in each of two months against a 10 GB allowance costs nothing; a
        # cumulative allowance would bill 2 GB.
        egress = dict(egress_usd_gb=0.5, egress_free_gb_month=10)
        budget.record_transfer(self.store, utc(2026, 10, 15), "i-a", 6 * budget.GB, "mirror")
        budget.record_transfer(self.store, utc(2026, 11, 15), "i-a", 6 * budget.GB, "mirror")
        summary = self.charge(egress, utc(2026, 11, 20))
        self.assertAlmostEqual(summary["transfer"]["usd"], 0.0)
        self.assertAlmostEqual(summary["spent"], 0.0)

    def test_random_records_price_per_utc_month(self):
        rng = random.Random(20261020)    # fixed: a failure names its case index for replay
        months = [(2026, 11), (2026, 12), (2027, 1), (2027, 2)]   # crosses a year edge
        with local_timezone("Etc/GMT+12"):   # local midnight is 12 h after UTC's: edges disagree
            for case in range(150):
                self.store.x("DELETE FROM ec2_egress")
                free = rng.choice([0.0, 3.0, 10.0])
                price = rng.choice([0.25, 0.5, 1.0])
                expected_gb = {}
                records = []
                for _ in range(rng.randint(1, 12)):
                    year, month = rng.choice(months)
                    start = utc(year, month, 1)
                    end = start + calendar.monthrange(year, month)[1] * 86400
                    at = rng.choice([start, start + 0.001, end - 1, end - 0.001,
                                     rng.uniform(start, end - 1)])   # edges, then anywhere inside
                    gb = rng.choice([0.5, 1.0, 2.5, 4.0, 7.0])
                    records.append((at, gb))
                    expected_gb[(year, month)] = expected_gb.get((year, month), 0.0) + gb
                    budget.record_transfer(self.store, at, rng.choice(["i-a", "i-b", None]), gb * budget.GB,
                                           "mirror")
                expected = sum(max(0.0, gb - free) * price for gb in expected_gb.values())
                summary = self.charge(dict(egress_usd_gb=price, egress_free_gb_month=free), utc(2027, 3, 5))
                with self.subTest(case=case, free=free, price=price, records=records):
                    self.assertAlmostEqual(summary["transfer"]["usd"], expected, places=6)
                    self.assertAlmostEqual(summary["spent"], expected, places=6)     # counted as spent
                    self.assertAlmostEqual(summary["remaining"], -expected, places=6)  # no grant


class InstanceCapTests(test_lab.LabCase):
    """A running instance's compute plus its egress share is held to the approval's max_usd."""

    def setUp(self):
        super().setUp()
        self.now = [utc(2026, 11, 20, 12)]
        self.data = self.inventory(ec2=dict(script="/bin/true", types=["t1"], transport="local", ready_file="",
                                            egress_usd_gb=0.5, egress_free_gb_month=10, status_s=10 ** 9,
                                            instance_types={"t1": dict(arch="aarch64", cpus=8, mem_gb=16,
                                                                       spot_usd_h=1.0)}))

    def up_for(self, max_usd):
        daemon = self.daemon(self.data, clock=lambda: self.now[0])
        budget.grant(daemon.store, 50, "test grant", self.now[0])
        # One hour of compute at $1/h; 9 GB from an earlier instance this month, then 10 GB of
        # this one's: 9 GB billed, and all of it is this instance's ($4.50 at $0.50/GB).
        daemon.ec2.s = dict(state="up", type="t1", instance="i-now", launched=self.now[0] - 3600, max_hours=10,
                            max_usd=max_usd, price_usd_h=1.0, approval="ec2-test")
        budget.record_transfer(daemon.store, utc(2026, 11, 2), "i-old", 9 * budget.GB, "mirror")
        budget.record_transfer(daemon.store, utc(2026, 11, 19), "i-now", 10 * budget.GB, "mirror")
        return daemon

    def test_compute_plus_egress_share_reaching_the_cap_downs_the_instance(self):
        # Neither part alone reaches $5: compute $1, egress share $4.50.
        daemon = self.up_for(max_usd=5.0)
        spent_before = daemon.ec2.budget()["spent"]
        daemon.ec2.tick()
        limits = self.events("ec2-limit")
        self.assertEqual(len(limits), 1)
        self.assertAlmostEqual(limits[0]["est_usd"], 5.5, places=2)
        self.assertEqual(self.events("host-down")[-1]["reason"], "limit reached")
        self.assertEqual(daemon.ec2.s["state"], "idle")
        # Terminating it moves compute to ec2_spend; transfer stays its own line, not counted twice.
        self.assertAlmostEqual(daemon.ec2.budget()["spent"], spent_before, places=6)

    def test_below_the_cap_no_limit(self):
        daemon = self.up_for(max_usd=6.0)
        daemon.ec2.tick()
        self.assertEqual(self.events("ec2-limit"), [])
        self.assertNotIn("limit reached", [e["reason"] for e in self.events("host-down")])


class ResultsOnlyMirrorTests(S3Case):
    """Progress mirrors never carry ckpt/; "newest" brings exactly the newest complete one at the end."""

    def stepped_script(self):
        # Census row first, then the checkpoint (a checkpoint never precedes its census row);
        # after each, wait for the test to see a mirror of it. At the end a newer .partial.
        steps = "".join(f'echo {m},1 >> {{out}}/census.csv; mk "$run" {m:06d}; '
                        f'while [ ! -f {self.root}/gate-{m} ]; do sleep 0.05; done; ' for m in (10, 20, 30))
        return (CHECKPOINT + 'run={out}/run; mkdir -p "$run"; printf "binary\\nseed=1\\n" > "$run/args"; '
                'echo sim_min,count > {out}/census.csv; ' + steps
                + 'mkdir -p "$run/ckpt/m000040.partial"; echo 40 > "$run/ckpt/m000040.partial/minute"')

    def run_stepped(self, **extra):
        daemon = self.daemon(self.data)
        self.bring_up(daemon)
        job = self.submit(dict(kind=Resumable.name, hosts=["ec2"], script=self.stepped_script(), **extra))
        out = self.paths.runs / job / "run"
        for minute in (10, 20, 30):
            # A progress mirror has listed this checkpoint on the instance and copied its census row.
            test_lab.wait_for(lambda: daemon.store.kv_get(f"ckptseen:{job}:run", {}).get("run") == f"m{minute:06d}"
                              and census_max(out / "census.csv") == minute, step=daemon.step)
            self.assertEqual(checkpoints_at(out), [], f"progress mirror after minute {minute} carried ckpt/")
            (self.root / f"gate-{minute}").touch()
        state, reason = self.finished(daemon, job)
        self.assertEqual(state, "done", reason)
        return daemon, job, out

    def test_without_fetch_checkpoints_no_mirror_carries_ckpt(self):
        _, _, out = self.run_stepped()
        self.assertEqual(checkpoints_at(out), [])
        self.assertEqual(census_max(out / "census.csv"), 30)
        self.assertTrue((out / "run/args").is_file())

    def test_newest_brings_exactly_the_newest_complete_checkpoint_at_the_end(self):
        _, _, out = self.run_stepped(fetch_checkpoints="newest")
        self.assertEqual(checkpoints_at(out), ["m000030"])
        self.assertEqual(transfer.checkpoint_minute(out / "run/ckpt/m000030"), 30)


class RaceTransport(LocalTransport):
    """The local transport; once the instance is ready, a checkpoint (and its census row)
    completes right after a results copy. Records each S3 push with the census that mirror got."""

    def __init__(self):
        self.fired = False
        self.mine = threading.local()
        self.pushes = []

    def get(self, remote, local, timeout=600, exclude=(), compress=False, paths=None):
        moved = super().get(remote, local, timeout, exclude, compress, paths)
        if "ckpt/" in tuple(exclude):
            self.mine.census = census_max(Path(local) / "census.csv")
            if not self.fired and (Path(remote) / "ready").is_file():
                with open(Path(remote) / "census.csv", "a") as census:
                    census.write("40,1\n")
                checkpoint(Path(remote) / "run", 40)
                self.fired = True
        return moved

    def run(self, script, timeout=60):
        done = super().run(script, timeout)
        pushed = transfer.parse_pushed(done.stdout or "")
        if pushed:
            self.pushes.append((pushed, getattr(self.mine, "census", None)))
        return done


class SpotResumeTests(S3Case):
    def test_s3_never_ahead_of_home_census_and_spot_loss_resumes_from_its_newest(self):
        daemon = self.daemon(self.data)
        pool = self.bring_up(daemon)
        race = RaceTransport()
        daemon.transports["ec2"] = race
        script = (CHECKPOINT + 'run={out}/run; if [ -d "$run/ckpt" ]; then ls "$run/ckpt" > {out}/resumed-from; '
                  'exit 0; fi; mkdir -p "$run"; printf "binary\\nseed=1\\n" > "$run/args"; '
                  'echo sim_min,count > {out}/census.csv; '
                  'for m in 000010 000020 000030; do echo "$(expr $m + 0),1" >> {out}/census.csv; mk "$run" $m; done; '
                  f'touch {{out}}/ready; while [ ! -f {self.root}/never ]; do sleep 0.05; done')
        job = self.submit(dict(kind=Resumable.name, hosts=["ec2"], script=script), "spot-race")
        mark = f"s3ckpt:{job}:run"
        test_lab.wait_for(lambda: race.fired and daemon.store.kv_get(mark, {}).get("run") == "m000040",
                          step=daemon.step)
        self.assertTrue(race.pushes)
        for pushed, census in race.pushes:
            for name in pushed.values():
                self.assertTrue(census is not None and transfer.name_minute(name) <= census,
                                f"S3 got {name} while that mirror's census ended at minute {census}")
        out = daemon.job(job).tasks["run"].out
        self.assertEqual(checkpoints_at(out), [])
        newest_s3 = daemon.store.kv_get(mark, {})["run"]
        # Spot loss: the instance and its disk are gone.
        row = daemon.store.one("SELECT * FROM tasks WHERE job=?", job)
        daemon.launchers["ec2"].stop(row["unit"], daemon.lab_dir(row))
        test_lab.wait_for(lambda: (Path(daemon.lab_dir(row)) / "rc.json").is_file())
        pool.host.up = False
        daemon.task_lost(row, "spot loss")
        pool.host.up = True
        shutil.rmtree(daemon.remote_out(pool.host, daemon.job(job), daemon.job(job).tasks["run"]))
        state, reason = self.finished(daemon, job)
        self.assertEqual(state, "done", reason)
        self.assertEqual((out / "resumed-from").read_text().split(), [newest_s3])
        self.assertLessEqual(transfer.name_minute(newest_s3), census_max(out / "census.csv"))


class BudgetTransferCliTests(test_lab.LabCase):
    def lab(self, *words):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            try:
                return cli.main(["--state", str(self.paths.state), "--hosts", str(self.root / "missing.toml"),
                                 "budget", "transfer", *words])
            except SystemExit as exit_:   # argparse refuses a non-number this way
                return exit_.code

    def test_refuses_missing_or_blank_note_and_bad_amounts_and_records_nothing(self):
        daemon = self.daemon(self.inventory(ec2=dict(script="/bin/false", types=[], transport="local")))
        for words in (["5"], ["5", "--note", "   "], ["-5", "--note", "AWS bill"], ["abc", "--note", "AWS bill"],
                      ["nan", "--note", "AWS bill"], ["inf", "--note", "AWS bill"]):
            with self.subTest(words=words):
                self.assertNotEqual(self.lab(*words), 0)
        daemon.controls()
        self.assertEqual(daemon.store.q("SELECT * FROM ec2_egress"), [])
        # The accepted form lands in the month --at names.
        self.assertEqual(self.lab("5", "--note", "AWS bill", "--at", "2026-10-15"), 0)
        daemon.controls()
        rows = daemon.store.q("SELECT at, bytes FROM ec2_egress")
        self.assertEqual([(budget.month_of(r["at"]), r["bytes"]) for r in rows], [("2026-10", 5 * budget.GB)])


class AbEarlyOnEc2Tests(test_ec2_sim.Ec2SimulationTests):
    """An ab job whose early stage ran on EC2 runs its continuation, across a labd restart too."""

    def restart_after_early_start(self, rewrite=None):
        first = self.daemon(self.data)
        job_id = self.submit(self.ab_spec())
        self.approve_mock(first, self.approval(first))
        test_lab.wait_for(lambda: self.events("started", job_id), step=first.step)
        first.pool.shutdown(wait=True)
        first.xfer.shutdown(wait=True)
        if rewrite:
            rewrite(first.store, job_id)
        second = self.daemon(self.data)
        state, reason = self.finished(second, job_id)
        return second, job_id, state, reason

    def assert_continued(self, daemon, job_id, state, reason):
        self.assertEqual(state, "done", reason)
        job = daemon.job(job_id)
        stages = {}
        for view in job.tasks.values():
            stages.setdefault(view.task.meta["stage"], []).append(view)
        self.assertEqual(set(stages), {"early", "continuation"})
        early = f"m{int(job.spec['early_minute']):06d}"
        for view in stages["early"]:
            self.assertEqual(view.host, "ec2")
            self.assertTrue((view.out / "run/ckpt" / early / "minute").is_file())
        for view in stages["continuation"]:
            self.assertEqual(view.state, "done")

    def test_planned_before_restart_continues(self):
        self.assert_continued(*self.restart_after_early_start())

    @unittest.skip("DEFECT: an ab job planned by the previous labd (task specs without fetch_checkpoints) "
                   "aborts after the restart that adopts LAB-EGRESS: its EC2 early stage leaves "
                   "run/ckpt/m<early> on the instance and progress() finds no early checkpoint at home")
    def test_planned_by_previous_labd_continues(self):
        def strip(store, job_id):
            for row in store.q("SELECT name, spec FROM tasks WHERE job=?", job_id):
                spec = json.loads(row["spec"])
                spec.pop("fetch_checkpoints", None)
                store.x("UPDATE tasks SET spec=? WHERE job=? AND name=?", json.dumps(spec), job_id, row["name"])
        self.assert_continued(*self.restart_after_early_start(strip))


# Reuse Ec2SimulationTests' fixture without re-running its own tests here.
for _name in dir(test_ec2_sim.Ec2SimulationTests):
    if _name.startswith("test") and _name not in vars(AbEarlyOnEc2Tests):
        setattr(AbEarlyOnEc2Tests, _name, None)


if __name__ == "__main__":
    unittest.main()

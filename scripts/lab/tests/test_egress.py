"""EC2 egress: results-only mirrors, checkpoints by request, resume without home checkpoints,
and transfer dollars in the budget. Localhost stands in for the instance; fake aws cli buckets
are directories (tests/fake_aws.py). Prices and allowances below are arbitrary test inputs."""

import contextlib
import datetime
import io
import json
from pathlib import Path
import shutil
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_lab
from test_transfer import BUCKET, CHECKPOINT, Recording, Resumable, S3Case
from labkit import budget, cli, transfer
from labkit.core import Task
from labkit.ec2 import tail_progress

# Three complete checkpoints and a census row at each; then wait for a gate file (if any).
WRITE = (CHECKPOINT + 'run={out}/run; mkdir -p "$run"; printf "binary\\nseed=1\\n" > "$run/args"; '
         'echo sim_min,count > {out}/census.csv; '
         'for m in 000010 000020 000030; do mk "$run" $m; echo "$(expr $m + 0),1" >> {out}/census.csv; done; ')


def utc(*date):
    return datetime.datetime(*date, tzinfo=datetime.timezone.utc).timestamp()


def checkpoints_at(out):
    ckpt = Path(out) / "run/ckpt"
    return sorted(p.name for p in ckpt.iterdir()) if ckpt.is_dir() else []


class EgressMirrorTests(S3Case):
    def gated(self, gate):
        return WRITE + f'while [ ! -f {gate} ]; do sleep 0.05; done'

    def test_finished_task_brings_results_not_checkpoints_and_counts_its_bytes(self):
        daemon = self.daemon(self.data)
        self.bring_up(daemon)
        gate = self.root / "gate"
        job = self.submit(dict(kind=Resumable.name, hosts=["ec2"], script=self.gated(gate)), "results-only")
        # A progress mirror has run (S3 holds the newest), then the task ends.
        test_lab.wait_for(lambda: daemon.store.kv_get(f"s3ckpt:{job}:run", {}).get("run") == "m000030",
                          step=daemon.step)
        gate.touch()
        self.assertEqual(self.finished(daemon, job)[0], "done")
        out = daemon.job(job).tasks["run"].out
        self.assertEqual((out / "census.csv").read_text().splitlines()[-1], "30,1")
        self.assertTrue((out / "run/args").is_file())
        self.assertEqual(checkpoints_at(out), [])
        self.assertEqual(self.s3_files(f"ckpt/{job}/run/run"),
                         sorted(f"m000030/{n}" for n in ("minute", *transfer.LAYERS)))
        rows = daemon.store.q("SELECT instance, bytes FROM ec2_egress")
        self.assertTrue(rows)
        self.assertEqual({r["instance"] for r in rows}, {"i-0abc123"})
        self.assertGreater(daemon.ec2.budget()["transfer"]["gb"], 0)

    def test_fetch_checkpoints_brings_them_home(self):
        for want, expected in ((True, ["m000010", "m000020", "m000030"]), ("newest", ["m000030"]),
                               (["run/ckpt/m000020", "run/ckpt/m000099"], ["m000020"])):
            with self.subTest(want=want):
                daemon = self.daemon(self.data)
                self.bring_up(daemon)
                job = self.submit(dict(kind=Resumable.name, hosts=["ec2"], script=WRITE + "true",
                                       fetch_checkpoints=want))
                self.assertEqual(self.finished(daemon, job)[0], "done")
                out = daemon.job(job).tasks["run"].out
                self.assertEqual(checkpoints_at(out), expected)
                for name in expected:   # whole checkpoints, not just their names
                    self.assertEqual(transfer.checkpoint_minute(out / "run/ckpt" / name), int(name[1:]))

    def test_without_s3_progress_mirrors_still_bring_checkpoints_home(self):
        """Home then holds the only copy a spot loss leaves."""
        data = json.loads(json.dumps(self.data))
        del data["ec2"]["s3_bucket"]
        daemon = self.daemon(data)
        self.bring_up(daemon)
        gate = self.root / "gate"
        job = self.submit(dict(kind=Resumable.name, hosts=["ec2"], script=self.gated(gate)), "no-s3")
        out = self.paths.runs / job / "run"
        test_lab.wait_for(lambda: "m000030" in checkpoints_at(out), step=daemon.step)
        self.assertEqual(daemon.store.one("SELECT state FROM tasks WHERE job=?", job)["state"], "running")
        self.assertEqual(transfer.checkpoint_minute(out / "run/ckpt/m000030"), 30)

    def test_spot_loss_resumes_from_the_newest_s3_checkpoint(self):
        daemon = self.daemon(self.data)
        pool = self.bring_up(daemon)
        script = ('if [ -f {out}/run/ckpt/m000030/minute ]; then echo ok > {out}/resumed; exit 0; fi; '
                  + self.gated(self.root / "never"))
        job = self.submit(dict(kind=Resumable.name, hosts=["ec2"], script=script), "spot")
        test_lab.wait_for(lambda: daemon.store.kv_get(f"s3ckpt:{job}:run", {}).get("run") == "m000030",
                          step=daemon.step)
        out = daemon.job(job).tasks["run"].out
        self.assertEqual(checkpoints_at(out), [])
        row = daemon.store.one("SELECT * FROM tasks WHERE job=?", job)
        daemon.launchers["ec2"].stop(row["unit"], daemon.lab_dir(row))
        test_lab.wait_for(lambda: (Path(daemon.lab_dir(row)) / "rc.json").is_file())
        # The instance is gone: nothing can be fetched, and its disk is lost with it.
        pool.host.up = False
        daemon.task_lost(row, "spot loss")
        pool.host.up = True
        view = daemon.job(job).tasks["run"]
        shutil.rmtree(daemon.remote_out(pool.host, daemon.job(job), view))
        recording = Recording()
        daemon.transports["ec2"] = recording
        self.aws_log.unlink()
        self.assertEqual(self.finished(daemon, job)[0], "done")
        self.assertEqual((out / "resumed").read_text(), "ok\n")
        self.assertEqual(len(self.pulls()), 1)
        self.assertFalse({p for p in recording.sent(out) if "/ckpt/" in p})

    def lab(self, *argv):
        with contextlib.redirect_stdout(io.StringIO()):
            return cli.main(["--state", str(self.paths.state), "--hosts", str(self.root / "missing.toml"), *argv])

    def test_an_aborted_job_revives_from_its_s3_checkpoint(self):
        """2026-10-27: a run lost past its retries aborted its job while its checkpoint sat in
        S3. `lab revive` runs it again from that checkpoint, not from the start."""
        daemon = self.daemon(self.data)
        pool = self.bring_up(daemon)
        script = ('if [ -f {out}/run/ckpt/m000030/minute ]; then echo ok > {out}/resumed; exit 0; fi; '
                  + self.gated(self.root / "never"))
        job = self.submit(dict(kind=Resumable.name, hosts=["ec2"], script=script), "revive")
        test_lab.wait_for(lambda: daemon.store.kv_get(f"s3ckpt:{job}:run", {}).get("run") == "m000030",
                          step=daemon.step)
        row = daemon.store.one("SELECT * FROM tasks WHERE job=?", job)
        daemon.launchers["ec2"].stop(row["unit"], daemon.lab_dir(row))
        test_lab.wait_for(lambda: (Path(daemon.lab_dir(row)) / "rc.json").is_file())
        retries = Task.from_dict(json.loads(row["spec"])).retries
        daemon.store.update("tasks", dict(job=job, name="run"), attempts=retries + 1)
        row = daemon.store.one("SELECT * FROM tasks WHERE job=?", job)
        pool.host.up = False
        daemon.task_lost(row, "spot loss")     # past its retries: lost, and the job aborts
        pool.host.up = True
        self.assertEqual(self.finished(daemon, job)[0], "aborted")
        out = daemon.job(job).tasks["run"].out
        shutil.rmtree(self.root / "ec2root" / "jobs" / job, ignore_errors=True)   # its disk went with it
        self.aws_log.unlink(missing_ok=True)
        self.assertEqual(self.lab("revive", job), 0)
        daemon.step()
        self.assertEqual(daemon.store.one("SELECT state FROM jobs WHERE id=?", job)["state"], "running")
        self.assertFalse((out.parent / "DONE").exists() or (daemon.job(job).out / "DONE").exists())
        self.bring_up(daemon)                  # a relaunch, approved
        self.assertEqual(self.finished(daemon, job)[0], "done")
        self.assertEqual((out / "resumed").read_text(), "ok\n")
        self.assertEqual(len(self.pulls()), 1)
        self.assertTrue(self.events("revived"))

    def test_revive_refuses_a_job_that_did_not_abort(self):
        daemon = self.daemon(self.data)
        self.bring_up(daemon)
        job = self.submit(dict(kind=Resumable.name, hosts=["ec2"], script=WRITE + "true"), "fine")
        self.assertEqual(self.finished(daemon, job)[0], "done")
        self.lab("revive", job)
        daemon.step()
        self.assertEqual(daemon.store.one("SELECT state FROM jobs WHERE id=?", job)["state"], "done")
        self.assertTrue(self.events("control-error"))

    def test_blocking_fetch_brings_only_each_runs_newest_checkpoint(self):
        """A loss with the host still up, a tail move or EC2 down: the task may resume at home."""
        daemon = self.daemon(self.data)
        self.bring_up(daemon)
        job = self.submit(dict(kind=Resumable.name, hosts=["ec2"], script=self.gated(self.root / "never")),
                          "blocking")
        test_lab.wait_for(lambda: daemon.store.kv_get(f"s3ckpt:{job}:run", {}).get("run") == "m000030",
                          step=daemon.step)
        out = daemon.job(job).tasks["run"].out
        self.assertEqual(checkpoints_at(out), [])
        daemon.fetch_task(daemon.store.one("SELECT * FROM tasks WHERE job=?", job))
        self.assertEqual(checkpoints_at(out), ["m000030"])
        self.assertEqual(transfer.checkpoint_minute(out / "run/ckpt/m000030"), 30)


class TailProgressTests(test_lab.LabCase):
    def test_listed_remote_checkpoint_counts_when_home_has_none(self):
        root = self.root / "task"
        (root / "run").mkdir(parents=True)
        (root / "run/status").write_text("minute=50 end=120")
        (root / "run/args").write_text("binary\n")
        task = Task(name="t", argv=["true"], outputs=str(root), meta=dict(start_minute=20, total_minutes=100))
        self.assertIsNone(tail_progress(task))
        left, replay, minute = tail_progress(task, {"run": "m000045"})
        self.assertEqual(minute, 45)
        self.assertAlmostEqual(left, 70 / 100)      # 30 of 100 minutes done
        self.assertAlmostEqual(replay, 5 / 100)     # minutes 45..50 replay after a move


class TransferBudgetTests(test_lab.LabCase):
    def setUp(self):
        super().setUp()
        self.now = [utc(2026, 11, 20)]
        self.data = self.inventory(ec2=dict(script="/bin/false", types=["t1"], transport="local", ready_file="",
                                            egress_usd_gb=0.5, egress_free_gb_month=10,
                                            instance_types={"t1": dict(arch="aarch64", cpus=8, mem_gb=16,
                                                                       spot_usd_h=1.0)}))

    def test_transfer_past_each_months_allowance_is_spent(self):
        daemon = self.daemon(self.data, clock=lambda: self.now[0])
        budget.grant(daemon.store, 20, "test grant", self.now[0])
        before = daemon.ec2.budget()
        # October: 12 GB out, 2 past the 10 GB allowance. November: 6 GB, all inside it.
        budget.record_transfer(daemon.store, utc(2026, 10, 3), "i-a", 7e9, "mirror")
        budget.record_transfer(daemon.store, utc(2026, 10, 30), "i-b", 5e9, "mirror")
        budget.record_transfer(daemon.store, utc(2026, 11, 2), "i-b", 6e9, "mirror")
        after = daemon.ec2.budget()
        self.assertAlmostEqual(after["transfer"]["usd"], 2 * 0.5)
        self.assertAlmostEqual(after["spent"] - before["spent"], 1.0)
        self.assertAlmostEqual(before["remaining"] - after["remaining"], 1.0)
        self.assertEqual([(m["month"], round(m["gb"], 6)) for m in after["transfer"]["months"]],
                         [("2026-10", 12.0), ("2026-11", 6.0)])
        text = budget.report(after)
        self.assertIn("transfer", text)
        self.assertIn("$1.00", text)

    def test_running_instance_carries_its_share_and_its_cap_counts_it(self):
        daemon = self.daemon(self.data, clock=lambda: self.now[0])
        budget.grant(daemon.store, 50, "test grant", self.now[0])
        budget.record_transfer(daemon.store, utc(2026, 11, 1), "i-old", 9e9, "mirror")
        daemon.ec2.s = dict(state="up", type="t1", instance="i-now", launched=self.now[0], max_hours=10,
                            max_usd=5, price_usd_h=1.0)
        budget.record_transfer(daemon.store, utc(2026, 11, 19), "i-now", 7e9, "mirror")
        summary = daemon.ec2.budget()
        # 16 GB this month: 6 billed; without i-now's 7 GB nothing would be billed.
        self.assertAlmostEqual(summary["running"]["transfer_usd"], 6 * 0.5)
        self.assertAlmostEqual(summary["committed"], 5 - 3)
        self.assertAlmostEqual(daemon.ec2.transfer_usd(), 3.0)

    def test_cli_transfer_entry_is_recorded_and_needs_a_note(self):
        daemon = self.daemon(self.data, clock=lambda: self.now[0])
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            refused = cli.main(["--state", str(self.paths.state), "--hosts", str(self.root / "missing.toml"),
                                "budget", "transfer", "183"])
            rc = cli.main(["--state", str(self.paths.state), "--hosts", str(self.root / "missing.toml"),
                           "budget", "transfer", "183", "--note", "AWS bill October", "--at", "2026-10-20"])
        self.assertNotEqual(refused, 0)
        self.assertEqual(rc, 0, err.getvalue())
        daemon.controls()
        rows = daemon.store.q("SELECT bytes, instance FROM ec2_egress")
        self.assertEqual([(r["bytes"], r["instance"]) for r in rows], [(183e9, None)])
        self.assertAlmostEqual(daemon.ec2.budget()["transfer"]["usd"], (183 - 10) * 0.5)


if __name__ == "__main__":
    import unittest
    unittest.main()

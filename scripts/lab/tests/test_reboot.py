"""A run its host's shutdown or reboot killed requeues blamelessly from its checkpoint
(2026-10-29: a reboot of eidolon recorded 8 runs failed "exit -15"); `lab revive` runs such
kills of a done job again. The fake local host's real boot id stands in for "the host now"."""

import contextlib
import io
import json
import os
from pathlib import Path
import signal
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import test_lab
from labkit import cli
from labkit.core import Kind, Task, register


@register
class Runs(Kind):
    """One task per spec run; a failed run never aborts the job (as the A/B kind)."""
    name = "test-reboot-runs"

    def plan(self, job, ctx):
        return [Task(name=run["name"], argv=["sh", "-c", run["script"]], hosts=["fake"],
                     resume_argv=["sh", "-c", run["resume"]] if run.get("resume") else None)
                for run in job.spec["runs"]]

    def progress(self, job, task, ctx):
        return None


class RebootTests(test_lab.LabCase):
    def row(self, daemon, job, name):
        return daemon.store.one("SELECT * FROM tasks WHERE job=? AND name=?", job, name)

    def running(self, daemon, job, name):
        test_lab.wait_for(lambda: self.row(daemon, job, name)["state"] == "running"
                          and (Path(daemon.lab_dir(self.row(daemon, job, name))) / "pid.json").is_file(),
                          step=daemon.step)
        return self.row(daemon, job, name)

    def sigterm(self, daemon, row, boot_id=None):
        """The shutdown's SIGTERM to the wrapper; `boot_id` rewrites the boot its rc.json names
        (None drops it, as an older taskwrap's rc.json). No daemon step runs meanwhile."""
        lab = Path(daemon.lab_dir(row))
        os.kill(json.loads((lab / "pid.json").read_text())["wrapper"], signal.SIGTERM)
        test_lab.wait_for(lambda: (lab / "rc.json").is_file())
        rc = json.loads((lab / "rc.json").read_text())
        self.assertEqual(rc["rc"], -15)
        if boot_id == "keep":
            return
        rc.pop("boot_id", None)
        if boot_id:
            rc["boot_id"] = boot_id
        (lab / "rc.json").write_text(json.dumps(rc))

    def submit_one(self, daemon, gate):
        script = f'while [ ! -f {gate} ]; do sleep 0.05; done'
        resume = 'echo resumed > {out}/resumed'
        return self.submit(dict(kind=Runs.name, runs=[dict(name="run", script=script, resume=resume)]))

    def test_a_run_its_hosts_reboot_killed_requeues_blameless_on_its_resume_path(self):
        daemon = self.daemon()
        job = self.submit_one(daemon, self.root / "never")
        row = self.running(daemon, job, "run")
        self.sigterm(daemon, row, boot_id="a-boot-before-the-reboot")
        test_lab.wait_for(lambda: self.row(daemon, job, "run")["state"] != "running", step=daemon.step)
        self.assertEqual([e["reason"][:11] for e in self.events("requeued", job)], ["host-reboot"])
        self.assertEqual(self.finished(daemon, job)[0], "done")
        view = daemon.job(job).tasks["run"]
        self.assertEqual(view.state, "done")
        self.assertEqual((view.out / "resumed").read_text(), "resumed\n")
        self.assertEqual(self.row(daemon, job, "run")["attempts"], 1)   # the killed attempt is not spent
        self.assertFalse(self.events("task-failed", job))

    def test_without_boot_ids_a_host_down_after_the_start_marks_a_reboot(self):
        daemon = self.daemon()
        job = self.submit_one(daemon, self.root / "never")
        row = self.running(daemon, job, "run")
        daemon.events.emit("host-down", host="fake", detail="test: unreachable")
        self.sigterm(daemon, row, boot_id=None)
        test_lab.wait_for(lambda: self.row(daemon, job, "run")["state"] != "running", step=daemon.step)
        self.assertEqual([e["reason"][:11] for e in self.events("requeued", job)], ["host-reboot"])
        self.assertEqual(self.finished(daemon, job)[0], "done")

    def test_a_signal_death_on_a_host_that_stayed_up_stays_ended(self):
        daemon = self.daemon()
        job = self.submit_one(daemon, self.root / "never")
        row = self.running(daemon, job, "run")
        daemon.events.emit("host-down", host="fake", detail="a blip; the boot id says it stayed up")
        self.sigterm(daemon, row, boot_id="keep")
        self.assertEqual(self.finished(daemon, job)[0], "done")
        self.assertEqual(self.row(daemon, job, "run")["state"], "cancelled")
        self.assertEqual(self.row(daemon, job, "run")["reason"], "exit -15")
        self.assertFalse(self.events("requeued", job))

    def test_revive_runs_a_done_jobs_shutdown_kills_again_and_leaves_real_failures(self):
        """Recorded as before labd requeued them: a run whose own SIGTERM is read after its
        host went down is a shutdown kill; one read before it, or a nonzero exit, is not."""
        daemon = self.daemon()
        gate = self.root / "gate"
        wait = f'while [ ! -f {gate} ]; do sleep 0.05; done; '
        job = self.submit(dict(kind=Runs.name, runs=[
            dict(name="killed", script=wait + "kill -TERM $$", resume="echo resumed > {out}/resumed"),
            dict(name="exit3", script=wait + "exit 3", resume="echo resumed > {out}/resumed"),
            dict(name="early", script="kill -TERM $$", resume="echo resumed > {out}/resumed"),
            dict(name="fine", script="true")]))
        test_lab.wait_for(lambda: self.row(daemon, job, "early")["state"] == "failed"
                          and self.row(daemon, job, "fine")["state"] == "done", step=daemon.step)
        self.running(daemon, job, "killed")
        self.running(daemon, job, "exit3")
        daemon.events.emit("host-down", host="fake", detail="test: rebooting")
        gate.write_text("")
        self.assertEqual(self.finished(daemon, job)[0], "done")
        self.assertEqual(self.row(daemon, job, "killed")["reason"], "exit -15")   # boot ids agree: failed
        out = daemon.job(job).out
        self.assertTrue((out / "DONE").exists())
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(cli.main(["--state", str(self.paths.state), "--hosts", str(self.root / "none.toml"),
                                       "revive", job]), 0)
        daemon.step()
        self.assertFalse((out / "DONE").exists())
        self.assertEqual([r["task"] for r in self.events("requeued", job)], ["killed"])
        self.assertEqual(self.finished(daemon, job)[0], "done")
        states = {name: self.row(daemon, job, name)["state"] for name in ("killed", "exit3", "early", "fine")}
        self.assertEqual(states, dict(killed="done", exit3="failed", early="failed", fine="done"))
        self.assertEqual((daemon.job(job).tasks["killed"].out / "resumed").read_text(), "resumed\n")
        self.assertTrue((out / "DONE").exists())


if __name__ == "__main__":
    unittest.main()

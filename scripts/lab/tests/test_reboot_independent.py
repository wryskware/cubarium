"""Independent checks of the host-reboot requeue and `revive` (2026-10-29: eidolon's reboot
recorded 8 sim runs failed "exit -15" with their checkpoints intact).

Written from the requirements, not from test_reboot.py. Real processes on the fake local host;
the test drives every daemon step, so it rewrites rc.json / pid.json between a run's end and the
poll that reads it. "Another boot" is any id that is not this machine's
/proc/sys/kernel/random/boot_id, which the poll reads as the host's boot now."""

import json
import os
from pathlib import Path
import signal
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import test_lab
from labkit import learn
from labkit.core import Kind, Task, register

OTHER_BOOT = "00000000-0000-4000-8000-000000000000"   # never this machine's boot id
WAIT = 30   # bounds a hang; a pass returns as soon as its condition holds


@register
class Runs(Kind):
    """One task per spec run on the fake host; a failed run never aborts the job."""
    name = "test-reboot-independent"

    def plan(self, job, ctx):
        return [Task(name=r["name"], argv=["sh", "-c", r["script"]], hosts=["fake"],
                     resume_argv=["sh", "-c", r["resume"]] if r.get("resume") else None,
                     fail_marker=r.get("fail_marker"), done_marker=r.get("done_marker"))
                for r in job.spec["runs"]]

    def progress(self, job, task, ctx):
        return None


def gated(gate, then=""):
    return f"while [ ! -f {gate} ]; do sleep 0.05; done; {then}"


RESUME = "echo resumed > {out}/resumed"


class RebootIndependentTests(test_lab.LabCase):
    def row(self, daemon, job, name):
        return daemon.store.one("SELECT * FROM tasks WHERE job=? AND name=?", job, name)

    def lab(self, daemon, job, name):
        return Path(daemon.lab_dir(self.row(daemon, job, name)))

    def running(self, daemon, job, *names):
        for name in names:
            test_lab.wait_for(lambda: self.row(daemon, job, name)["state"] == "running"
                              and (self.lab(daemon, job, name) / "pid.json").is_file(), WAIT, daemon.step)

    def wrapper_pid(self, daemon, job, name):
        return json.loads((self.lab(daemon, job, name) / "pid.json").read_text())["wrapper"]

    def rc_json(self, daemon, job, name):
        """The run's rc.json once taskwrap writes it; no daemon step meanwhile."""
        path = self.lab(daemon, job, name) / "rc.json"
        test_lab.wait_for(path.is_file, WAIT)
        return path, json.loads(path.read_text())

    def argv(self, daemon, job, name):
        return Task.from_dict(json.loads(self.row(daemon, job, name)["spec"])).argv

    def requeues(self, job):
        return [e["task"] for e in self.events("requeued", job)]

    # -- requirement 1, 2 and 7: the unit is gone with no rc.json after a reboot ----------
    def test_unit_gone_without_rc_json_in_an_earlier_boot_requeues_blamelessly_and_is_censored(self):
        """No host-down is recorded (a fast reboot): the boot ids alone say reboot. retries=0 and
        one attempt spent, so an attempt counted against it would make it lost."""
        daemon = self.daemon()
        job = self.submit(dict(kind=Runs.name, runs=[dict(name="run", script=gated(self.root / "never"),
                                                          resume=RESUME)]))
        self.running(daemon, job, "run")
        lab = self.lab(daemon, job, "run")
        os.kill(self.wrapper_pid(daemon, job, "run"), signal.SIGKILL)   # the box went: no rc.json
        pid = json.loads((lab / "pid.json").read_text())
        pid["boot_id"] = OTHER_BOOT
        (lab / "pid.json").write_text(json.dumps(pid))
        test_lab.wait_for(lambda: self.requeues(job) or self.row(daemon, job, "run")["state"] not in
                          ("running",), WAIT, daemon.step)
        self.assertEqual(self.requeues(job), ["run"])
        self.assertFalse(self.events("task-lost", job))
        self.assertEqual(self.argv(daemon, job, "run"), ["sh", "-c", RESUME])   # its resume argv
        self.assertEqual(self.finished(daemon, job, WAIT)[0], "done")
        self.assertEqual(self.row(daemon, job, "run")["state"], "done")
        self.assertEqual(self.row(daemon, job, "run")["attempts"], 1)   # the lost attempt not spent
        self.assertEqual((daemon.job(job).tasks["run"].out / "resumed").read_text(), "resumed\n")
        first = daemon.store.one("SELECT * FROM executions WHERE job=? AND task='run' ORDER BY id", job)
        self.assertEqual(first["outcome"], "host-reboot")
        sample = learn.sample_of(first)
        self.assertIsNotNone(sample)
        self.assertTrue(sample.censored)   # as a spot loss: censored, never a clean or failed sample
        self.assertFalse(sample.clean)

    def test_unit_gone_in_the_same_boot_is_no_reboot_even_after_a_host_down(self):
        """Both boot ids known and equal: a recorded host-down was a blip and must not decide."""
        daemon = self.daemon()
        job = self.submit(dict(kind=Runs.name, runs=[dict(name="run", script=gated(self.root / "never"),
                                                          resume=RESUME)]))
        self.running(daemon, job, "run")
        lab = self.lab(daemon, job, "run")
        self.assertEqual(json.loads((lab / "pid.json").read_text()).get("boot_id"),
                         Path("/proc/sys/kernel/random/boot_id").read_text().strip())
        daemon.events.emit("host-down", host="fake", detail="test: a network blip")
        os.kill(self.wrapper_pid(daemon, job, "run"), signal.SIGKILL)
        self.finished(daemon, job, WAIT)
        self.assertEqual(self.requeues(job), [])
        self.assertEqual(self.row(daemon, job, "run")["state"], "lost")   # retries=0: an ordinary loss

    # -- requirement 3: no boot id, so labd's host-down record decides --------------------
    def test_without_boot_ids_a_host_down_before_the_run_started_is_no_reboot(self):
        daemon = self.daemon()
        daemon.events.emit("host-down", host="fake", detail="test: down before this run began")
        job = self.submit(dict(kind=Runs.name, runs=[dict(name="run", script=gated(self.root / "never"),
                                                          resume=RESUME)]))
        self.running(daemon, job, "run")
        os.kill(self.wrapper_pid(daemon, job, "run"), signal.SIGTERM)
        path, rc = self.rc_json(daemon, job, "run")
        self.assertEqual(rc["rc"], -15)
        rc.pop("boot_id", None)                      # an older taskwrap's rc.json
        path.write_text(json.dumps(rc))
        self.finished(daemon, job, WAIT)
        self.assertEqual(self.requeues(job), [])
        self.assertIn(self.row(daemon, job, "run")["state"], ("cancelled", "failed"))
        self.assertEqual(self.row(daemon, job, "run")["reason"], "exit -15")

    # -- requirement 4: a nonzero exit is a real failure, whatever the boot ----------------
    def test_a_nonzero_exit_recorded_in_another_boot_stays_failed(self):
        daemon = self.daemon()
        gate = self.root / "gate"
        job = self.submit(dict(kind=Runs.name, runs=[dict(name="run", script=gated(gate, "exit 3"),
                                                          resume=RESUME)]))
        self.running(daemon, job, "run")
        gate.write_text("")
        path, rc = self.rc_json(daemon, job, "run")
        rc["boot_id"] = OTHER_BOOT
        path.write_text(json.dumps(rc))
        self.finished(daemon, job, WAIT)
        self.assertEqual(self.requeues(job), [])
        self.assertEqual((self.row(daemon, job, "run")["state"], self.row(daemon, job, "run")["reason"]),
                         ("failed", "exit 3"))

    # -- requirement 5: revive ------------------------------------------------------------
    def test_revive_requeues_only_signal_deaths_read_after_a_later_host_down(self):
        """A done job, recorded as labd did before it requeued shutdown kills (both boot ids
        agree, so each kill is recorded "exit -15"). host-down #1 precedes every start; #2 falls
        after the gated runs started and before their rc is read."""
        daemon = self.daemon()
        gate = self.root / "gate"
        daemon.events.emit("host-down", host="fake", detail="test: #1, before any run")
        job = self.submit(dict(kind=Runs.name, runs=[
            dict(name="early", script="kill -TERM $$", resume=RESUME),            # read before #2
            dict(name="checked", script='mkdir -p {out}/run && echo frozen > {out}/run/FAILED',
                 fail_marker="run/FAILED", resume=RESUME),                          # a check kill
            dict(name="unmarked", script="true", done_marker="finished", resume=RESUME),
            dict(name="fine", script="true", resume=RESUME),
            dict(name="killed", script=gated(gate, "kill -TERM $$"), resume=RESUME),
            dict(name="wrapped", script=gated(self.root / "never"), resume=RESUME),  # SIGTERM to taskwrap
            dict(name="exit3", script=gated(gate, "exit 3"), resume=RESUME)]))
        first = ("early", "checked", "unmarked", "fine")
        test_lab.wait_for(lambda: all(self.row(daemon, job, n)["state"] in ("done", "failed") for n in first),
                          WAIT, daemon.step)
        self.running(daemon, job, "killed", "wrapped", "exit3")
        daemon.events.emit("host-down", host="fake", detail="test: #2, the reboot")
        gate.write_text("")
        test_lab.wait_for(lambda: self.row(daemon, job, "killed")["state"] == "failed"
                          and self.row(daemon, job, "exit3")["state"] == "failed", WAIT, daemon.step)
        # Never a running job, though it already holds a recorded shutdown kill.
        self.assertEqual(self.state(daemon, job)[0], "running")
        with self.assertRaises(ValueError):
            daemon.revive(job)
        self.assertEqual(self.row(daemon, job, "killed")["state"], "failed")
        os.kill(self.wrapper_pid(daemon, job, "wrapped"), signal.SIGTERM)
        self.assertEqual(self.finished(daemon, job, WAIT)[0], "done")
        before = {r["name"]: (r["state"], r["reason"]) for r in daemon.store.q("SELECT * FROM tasks WHERE job=?", job)}
        self.assertEqual(before["killed"], ("failed", "exit -15"))
        self.assertEqual(before["wrapped"], ("cancelled", "exit -15"))
        self.assertEqual(before["early"], ("failed", "exit -15"))
        self.assertEqual(before["exit3"], ("failed", "exit 3"))
        self.assertEqual(before["checked"][0], "failed")
        self.assertEqual(before["unmarked"][0], "failed")
        out = daemon.job(job).out
        self.assertTrue((out / "DONE").exists())

        daemon.revive(job)
        self.assertEqual(self.state(daemon, job)[0], "running")
        self.assertFalse((out / "DONE").exists())
        self.assertEqual(sorted(self.requeues(job)), ["killed", "wrapped"])
        for name in ("killed", "wrapped"):
            row = self.row(daemon, job, name)
            self.assertEqual((row["state"], row["attempts"]), ("pending", 0))
            self.assertEqual(self.argv(daemon, job, name), ["sh", "-c", RESUME])
        for name in ("early", "checked", "unmarked", "fine", "exit3"):
            row = self.row(daemon, job, name)
            self.assertEqual((row["state"], row["reason"]), before[name], name)
        self.assertEqual(self.finished(daemon, job, WAIT)[0], "done")
        for name in ("killed", "wrapped"):
            self.assertEqual((daemon.job(job).tasks[name].out / "resumed").read_text(), "resumed\n")

    # -- requirement 6: the previous attempt's rc.json --------------------------------------
    def test_a_requeued_run_is_not_ended_by_the_last_attempts_rc_json(self):
        """The next attempt's taskwrap has not started yet (its start is a no-op here), so only
        what labd does at launch keeps the old rc.json from being read as this attempt's end."""
        daemon = self.daemon()
        job = self.submit(dict(kind=Runs.name, runs=[dict(name="run", script=gated(self.root / "never"),
                                                          resume=gated(self.root / "never"))]))
        self.running(daemon, job, "run")
        os.kill(self.wrapper_pid(daemon, job, "run"), signal.SIGTERM)
        path, rc = self.rc_json(daemon, job, "run")
        rc["boot_id"] = OTHER_BOOT
        path.write_text(json.dumps(rc))
        launcher = daemon.launchers["fake"]
        with patch.object(launcher, "start") as start:
            test_lab.wait_for(lambda: start.called and self.row(daemon, job, "run")["state"] == "running",
                              WAIT, daemon.step)
            self.assertEqual(self.requeues(job), ["run"])
            for _ in range(3):
                daemon.step()
            self.assertEqual(self.requeues(job), ["run"])           # not killed by its own past again
            self.assertFalse(self.events("task-failed", job))
            self.assertEqual(self.row(daemon, job, "run")["state"], "running")
            self.assertEqual(start.call_count, 1)


if __name__ == "__main__":
    unittest.main()

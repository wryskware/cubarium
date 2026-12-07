"""A systemd task stopped by its own timeout_h (RuntimeMaxSec) is reported as a time limit, not a cancel.

RENDER-OFFDESK, 2026-12-07: two render checks read "aborted: task test cancelled: exit -15" at exactly
their 90 min cap (wall 5400 s); nobody had cancelled them. taskwrap records any SIGTERM as a cancel, so
labd must tell the unit's own cap apart from `lab cancel` by when the task ended. Fake state, no
daemon, no systemd.
"""

import json
import unittest

import test_fair
from labkit.daemon import QUICK_LIMIT, TIMEOUT_LIMIT

CAP_H = 1.5
STARTED = 1000


class TimeoutLimitTests(unittest.TestCase):
    setUp = test_fair.FairTests.setUp
    task = test_fair.FairTests.task
    launch = test_fair.FairTests.launch

    def running(self, job, launcher):
        self.task(job, "test", state="running", threads=1, timeout_h=CAP_H, started=STARTED)
        self.d.store.update("tasks", dict(job=job, name="test"), unit=f"lab-{job}", launcher=launcher)
        return self.d.store.one("SELECT * FROM tasks WHERE job=?", job)

    def end(self, job, launcher, ran_s):
        row = self.running(job, launcher)
        self.d.task_ended(row, dict(rc=-15, cancelled=True, ended=STARTED + ran_s))
        return self.d.store.one("SELECT state, reason FROM tasks WHERE job=?", job)

    def test_a_sigterm_at_the_cap_under_systemd_is_a_time_limit(self):
        state = self.end("capped", "systemd", CAP_H * 3600 + 0.3)   # the wardian run: wall 5400.3 s
        self.assertEqual(state["state"], "failed")
        self.assertTrue(state["reason"].startswith(TIMEOUT_LIMIT), state["reason"])
        self.assertIn("90 min cap", state["reason"])
        self.assertNotIn(QUICK_LIMIT, state["reason"])
        self.assertEqual(self.d.store.one("SELECT outcome FROM executions WHERE job='capped'")["outcome"], "limit")

    def test_a_cancel_well_before_the_cap_stays_a_cancel(self):
        state = self.end("early", "systemd", CAP_H * 3600 / 2)
        self.assertEqual(state["state"], "cancelled")

    def test_setsid_has_no_runtime_cap_so_its_sigterm_stays_a_cancel(self):
        # setsid units carry no RuntimeMaxSec: a SIGTERM there came from someone, not the cap.
        state = self.end("setsid", "setsid", CAP_H * 3600 + 60)
        self.assertEqual(state["state"], "cancelled")

    def test_a_clean_exit_past_the_cap_is_still_done(self):
        row = self.running("done", "systemd")
        self.d.task_ended(row, dict(rc=0, ended=STARTED + CAP_H * 3600 + 1))
        self.assertEqual(self.d.store.one("SELECT state FROM tasks WHERE job='done'")["state"], "done")

    def test_its_own_failure_near_the_cap_keeps_its_own_reason(self):
        row = self.running("own", "systemd")
        self.d.task_ended(row, dict(rc=1, ended=STARTED + CAP_H * 3600))
        state = self.d.store.one("SELECT state, reason FROM tasks WHERE job='own'")
        self.assertEqual((state["state"], state["reason"]), ("failed", "exit 1"))


if __name__ == "__main__":
    unittest.main()

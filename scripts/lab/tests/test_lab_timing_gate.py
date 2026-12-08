"""LAB-TIMING-GATE (2026-12-07): `lab submit` refuses a whole-machine timing whose every host is held by
running jobs for longer than [lab] timing_wait_max_h (default 1 h), and says how long, by what, and the
choices. Expectations from the brief (/build/scratch/LAB-TIMING-GATE/brief.md) and its incident: a 24-thread
bench naming eidolon (24 threads) was accepted nine minutes after a 6-thread, 9-hour run started there.

Hand-worked: `far` has 24 threads; a running 6-thread task started now with est_h = 6 ends in 6 h, so a
24-thread task naming far waits about 6 h (> 1 h: refused); with est_h = 0.5 it waits 0.5 h (accepted).
The desktop (28 usable threads, no load) takes the same 24 threads now, so it is the free host named.
"""

import json
import sqlite3
import time
from unittest.mock import patch

from labkit import cli
from test_lab_gate import GateCase

WHOLE = dict(threads=24, hosts=["far"], confine="allow", why="a whole-machine bench")


class TimingGateCase(GateCase):
    def setUp(self):
        super().setUp()
        self.probe("far")

    def hold(self, host="far", threads=6, est_h=6.0, name="long-run", job_id="1207-000000-long-run-aaaa"):
        self.job(job_id)
        self.store.x("UPDATE jobs SET name=? WHERE id=?", name, job_id)
        self.task(job_id, "run", state="running", host=host, started=time.time(), threads=threads, est_h=est_h)


class RefusalTests(TimingGateCase):
    def test_a_whole_host_bench_behind_a_long_run_is_refused_with_the_wait_and_choices(self):
        self.hold()
        code, out, err = self.submit(**WHOLE)
        self.assertEqual(code, 1, out + err)
        self.assertEqual(self.spooled(), [])
        self.assertIn("refused:", err)
        self.assertRegex(err, r"far is held about (5\.9|6\.0) h by long-run \(6 threads\)")
        self.assertIn("timing_wait_max_h", err)
        self.assertIn("submit it later", err)
        self.assertIn('wait = "allow"', err)
        self.assertRegex(err, r"free now: desktop")

    def test_dry_run_shows_the_refusal_too(self):
        self.hold()
        code, out, err = self.submit(dry=True, **WHOLE)
        self.assertEqual(code, 1)
        self.assertIn("far is held about", err)
        self.assertNotIn("dry run: nothing submitted", out)

    def test_wait_allow_accepts_and_notes_the_wait(self):
        self.hold()
        code, out, err = self.submit(wait="allow", **WHOLE)
        self.assertEqual(code, 0, err)
        self.assertEqual(len(self.spooled()), 1)
        self.assertIn("wait allowed", err)
        self.assertRegex(err, r"far is held about (5\.9|6\.0) h by long-run")
        self.assertIn("waits on far behind", out)

    def test_wait_must_be_allow_or_refuse(self):
        code, _, err = self.submit(wait="yes", **WHOLE)
        self.assertEqual(code, 1)
        self.assertIn('wait must be "allow"', err)
        code, _, err = self.submit(wait="refuse", **WHOLE)
        self.assertEqual(code, 0, err)

    def test_a_timing_job_is_judged(self):
        # The desktop's 28 usable threads: 8 held for 6 h leave 20, short of the timing's 24.
        self.hold(host="desktop", threads=8)
        code, _, err = self.submit(threads=24, gpu="5090", vram_gb=4, timing=["true"])
        self.assertEqual(code, 1, err)
        self.assertRegex(err, r"desktop is held about (5\.9|6\.0) h by long-run \(8 threads\)")

    def test_a_same_host_job_is_judged(self):
        self.hold()
        code, _, err = self.submit(threads=24, hosts=["far"], same_host=True)
        self.assertEqual(code, 1, err)
        self.assertIn("far is held about", err)

    def test_no_free_host_says_so(self):
        self.hold()
        self.hold(host="desktop", threads=28, job_id="1207-000000-other-bbbb", name="other")
        code, _, err = self.submit(**WHOLE)
        self.assertEqual(code, 1, err)
        self.assertIn("no other timing host is free now", err)

    def test_load_beyond_the_holders_ask_on_a_remote_host_leaves_with_it(self):
        # The incident: eidolon busy 9.3 with a 6-thread run; the 3.3 extra threads were that run's own.
        self.probe("far", busy=9.3)
        self.hold()
        code, _, err = self.submit(**WHOLE)
        self.assertEqual(code, 1, err)
        self.assertIn("far is held about", err)


class AcceptTests(TimingGateCase):
    def test_a_wait_under_the_limit_is_accepted(self):
        self.hold(est_h=0.5)
        code, out, err = self.submit(**WHOLE)
        self.assertEqual(code, 0, err)
        self.assertIn("waits on far behind", out)

    def test_the_limit_is_the_config_key(self):
        self.paths.hosts.write_text(self.hosts_text.replace("[lab]\n", "[lab]\ntiming_wait_max_h = 8\n"))
        self.hold()
        code, _, err = self.submit(**WHOLE)
        self.assertEqual(code, 0, err)

    def test_an_unknown_end_is_accepted_with_start_time_unknown(self):
        self.hold(est_h=None)
        code, out, err = self.submit(**WHOLE)
        self.assertEqual(code, 0, err)
        self.assertIn("start time unknown", out)

    def test_a_job_that_is_not_a_timing_is_not_judged(self):
        self.hold()
        code, out, err = self.submit(threads=20, hosts=["far"], confine="allow", why="pinned")
        self.assertEqual(code, 0, err)
        self.assertIn("waits on far behind", out)

    def test_a_free_host_starts_now(self):
        code, out, err = self.submit(**WHOLE)
        self.assertEqual(code, 0, err)
        self.assertIn("starts now on far", out)

    def test_an_unreadable_store_never_blocks(self):
        self.hold()
        path = self.root / "spec.json"
        path.write_text(json.dumps(dict(kind="command", argv=["true"], mem_gb=1, **WHOLE)))
        checked = cli.check_spec(cli.read_spec(path), self.paths)

        def broken(*_, **__):
            raise sqlite3.OperationalError("unable to open database file")

        with patch("labkit.cli.Store", broken):
            lines = cli.placement_answer(checked, self.paths)
        self.assertTrue(any("start time unknown" in line for line in lines), lines)

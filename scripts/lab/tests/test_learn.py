"""Learned eta and admission bound (labkit/learn.py) and their consumers, from hand-built histories.

Expectations are hand-worked from the rules in the brief (design/labd-advisor-2026-10-28.md §2,
review finding 5): the bound is max(>= 5 clean live samples on one key and host) x margin, an
overrun or a censored run above it raises it at once to observed x margin and it comes down only
after 5 new clean samples; replay rows and kind-level fallbacks never feed admission. The policy
values are set explicitly here (margin 1.25, 5 samples, 3 for the eta), not read from defaults.
"""

import json
import subprocess
import unittest
from unittest.mock import patch

import pytest

import test_fair
from labkit import learn
from labkit.core import Task

HOUR = 3600
CFG = dict(learn.DEFAULTS, learn_bound_margin=1.25, learn_bound_min_samples=5, learn_eta_min_samples=3,
           learn_outlier_factor=4.0, learn_eta_window=20, learn_high_quantile=0.9)


def row(hours, *, source="live", host="desktop", outcome="done", rc=0, end=None, threads=2, kind="command",
        program="true", job_name=None, task="t", est_h=None, reason=None, minutes=None, planned=None):
    """An execution row as history.py writes it (only the fields learn.py reads)."""
    end = 500.0 + row.seq if end is None else end
    row.seq += 1
    progress_start = 0.0 if minutes is not None else None
    return dict(source=source, job="j", task=task, job_name=job_name, kind=kind, host=host, threads=threads,
                program=program, args=None, config=None, config_sha=None, overrides_sha=None, world_size=None,
                started=end - hours * HOUR, ended=end, recorded=end, frozen_s=0.0, paused_s=0.0, outcome=outcome,
                rc=rc, est_h=est_h, reason=reason, progress_start=progress_start,
                progress_end=None if minutes is None else progress_start + minutes, progress_total=planned)


row.seq = 0
KEYS = learn.keys_of("command", "true", None, None, None, None, None, 2, None, "t")


def model(rows):
    built = learn.Model(CFG)
    for item in rows:
        built.add(item)
    return built


def bound(rows, host="desktop"):
    return model(rows).estimate(KEYS, host).bound_h


class BoundRuleTests(unittest.TestCase):
    def test_bound_needs_five_clean_live_samples_and_never_comes_from_replay(self):
        replay = [row(1.0, source="replay") for _ in range(10)]
        estimate = model(replay).estimate(KEYS, "desktop")
        self.assertIsNone(estimate.bound_h)
        self.assertEqual((estimate.level, estimate.eta_h), ("key@host", 1.0))   # replay may feed the eta
        live = [row(h) for h in (0.4, 0.5, 0.3, 0.45)]
        # Failed runs, other hosts and replay rows are not clean live samples on this host.
        noise = [row(0.2, outcome="failed", rc=1), row(0.2, host="eidolon"), row(0.2, source="replay")]
        self.assertIsNone(bound(replay + live + noise))
        self.assertAlmostEqual(bound(replay + live + noise + [row(0.35)]), 0.5 * 1.25)
        self.assertIsNone(bound(replay + live + noise + [row(0.35)], host="eidolon"))

    def test_overrun_raises_at_once_and_resets_confidence(self):
        base = [row(h) for h in (0.4, 0.5, 0.3, 0.45, 0.35)]          # bound 0.625
        over = base + [row(0.8)]
        self.assertAlmostEqual(bound(over), 0.8 * 1.25)
        four = over + [row(0.4) for _ in range(4)]
        self.assertAlmostEqual(bound(four), 1.0)                        # not yet 5 new samples
        self.assertAlmostEqual(bound(four + [row(0.4)]), 0.4 * 1.25)    # five new: comes down

    def test_high_samples_are_never_suppressed_for_the_bound(self):
        # One sample far beyond 4x the median leaves the eta but sets the bound.
        rows = [row(h) for h in (0.1, 0.1, 0.1, 0.1, 2.0)]
        estimate = model(rows).estimate(KEYS, "desktop")
        self.assertAlmostEqual(estimate.eta_h, 0.1)
        self.assertAlmostEqual(estimate.bound_h, 2.0 * 1.25)

    def test_censored_long_run_raises_at_once_short_one_does_not(self):
        base = [row(h) for h in (0.4, 0.5, 0.3, 0.45, 0.35)]          # bound 0.625
        self.assertAlmostEqual(bound(base + [row(0.2, outcome="spot-loss")]), 0.625)
        for outcome, reason in (("spot-loss", None), ("tail-move", None), ("lost", None), ("limit", None),
                                ("cancelled", None), ("stopped-early", None), ("failed", "timed out after 1 h")):
            with self.subTest(outcome=outcome):
                self.assertAlmostEqual(bound(base + [row(0.7, outcome=outcome, rc=None, reason=reason)]), 0.7 * 1.25)
        # A plain failure is not censoring evidence, and replay censoring never feeds the bound.
        self.assertAlmostEqual(bound(base + [row(0.7, outcome="failed", rc=1)]), 0.625)
        self.assertAlmostEqual(bound(base + [row(0.7, outcome="spot-loss", source="replay")]), 0.625)
        # A raise resets confidence: four new clean samples keep it.
        raised = base + [row(0.7, outcome="cancelled")] + [row(0.3) for _ in range(4)]
        self.assertAlmostEqual(bound(raised), 0.875)

    def test_build_and_cargo_test_kinds_get_an_eta_but_no_bound(self):
        for kind in ("build", "cargo-test"):
            with self.subTest(kind=kind):
                keys = learn.keys_of(kind, "true", None, None, None, None, None, 2, None, "t")
                estimate = model([row(0.2, kind=kind) for _ in range(8)]).estimate(keys, "desktop")
                self.assertIsNone(estimate.bound_h)
                self.assertTrue(estimate.usable)
                self.assertIn(kind, estimate.bound_why)

    def test_sim_speed_predicts_remaining_minutes(self):
        # 60 sim minutes per active hour: a 30-minute remainder has an eta of half an hour. The
        # bound never scales a sample down (start-up cost): the 2 h / 120 min run bounds any run
        # up to 120 minutes, so 30 minutes gets 2 h x 1.25; 240 minutes scales every sample to 4 h.
        rows = [row(h, minutes=60 * h, planned=60 * h) for h in (1.0, 0.5, 2.0, 1.0, 0.25)]
        estimate = model(rows).estimate(KEYS, "desktop", remaining_min=30)
        self.assertEqual(estimate.model, "speed")
        self.assertAlmostEqual(estimate.eta_h, 0.5)
        self.assertAlmostEqual(estimate.bound_h, 2.0 * 1.25)
        self.assertAlmostEqual(model(rows).estimate(KEYS, "desktop", remaining_min=240).bound_h, 4.0 * 1.25)


class ConsumerTests(unittest.TestCase):
    """Through Daemon.schedule() with the test_fair fixture: one 8-thread desktop, fixed clock."""
    task = test_fair.FairTests.task

    def setUp(self):
        test_fair.FairTests.setUp(self)
        self.d.inv.lab.update(CFG)
        self.d.inv.lab["overdue_grace_min"] = 30
        self.now = 1000.0
        self.d.clock = lambda: self.now

    def launch(self, row_, task, host, group):
        return test_fair.FairTests.launch(self, row_, task, host, group)

    def history(self, rows):
        for item in rows:
            names = list(item)
            self.d.store.x(f"INSERT INTO executions({', '.join(names)}) VALUES({', '.join('?' * len(names))})",
                           *[item[n] for n in names])

    def reserved_case(self):
        # 6 of 8 threads busy for an hour; an 8-thread build reserves the host at now + 1 h.
        self.task("busy", "busy", state="running", threads=6, est_h=1, started=self.now)
        self.task("build", "build", priority=10, threads=8)
        return self.task("sims", "t", submitted=2, threads=2, est_h=5, timeout_h=7)

    def spec(self, job, name):
        return json.loads(self.d.store.one("SELECT spec FROM tasks WHERE job=? AND name=?", job, name)["spec"])

    def test_cold_start_keeps_est_h(self):
        sims = self.reserved_case()
        self.d.schedule()
        host = self.d.host("desktop")
        self.assertEqual(self.d.admission_h(sims, host, "sims"), 5)
        self.assertIn("0/5", self.d.learned(sims, host, "sims").bound_why)
        self.assertEqual(self.d.reservation_start(Task(name="x", argv=["true"], threads=8), host, 100, self.now),
                         self.now + HOUR)
        self.assertEqual(self.launched, [])   # est_h 5 ends after the reserved start
        self.assertIn("(reserved)", self.d.store.one("SELECT reason FROM tasks WHERE job='sims'")["reason"])

    def test_bound_backfill_admitted_where_inflated_est_h_refused(self):
        self.reserved_case()
        self.history([row(h) for h in (0.4, 0.3, 0.35, 0.4, 0.25)])   # bound 0.5 h, before 1 h
        self.d.schedule()
        self.assertEqual(self.launched, [("sims", "t", "desktop")])
        self.assertEqual(self.spec("sims", "t")["timeout_h"], 7)       # timeout_h never changes
        self.assertEqual(self.spec("sims", "t")["est_h"], 5)

    def test_bound_backfill_refused_when_it_would_end_after_the_reserved_start(self):
        self.reserved_case()
        self.history([row(h) for h in (0.9, 0.8, 0.85, 0.7, 0.9)])     # bound 1.125 h > 1 h
        self.d.schedule()
        self.assertEqual(self.launched, [])
        self.assertIn("(reserved)", self.d.store.one("SELECT reason FROM tasks WHERE job='sims'")["reason"])

    def test_replay_rows_never_admit_a_backfill(self):
        self.reserved_case()
        self.history([row(0.3, source="replay") for _ in range(10)])
        self.d.schedule()
        self.assertEqual(self.launched, [])

    def test_running_end_uses_the_eta_never_a_kind_hint(self):
        busy = self.task("busy", "busy", state="running", threads=6, est_h=5, started=self.now)
        wide = Task(name="x", argv=["true"], threads=8)
        host = self.d.host("desktop")
        # Kind-level data only (another key: 3 threads): a hint, the end stays started + est_h.
        self.history([row(1.0, threads=3, task="other", est_h=2.0) for _ in range(5)])
        self.d.schedule()
        self.assertEqual(self.d.learned(busy, host, "busy", running=True).level, "kind")
        self.assertEqual(self.d.reservation_start(wide, host, 100, self.now), self.now + 5 * HOUR)
        # Three samples of its own key (replay is enough for an eta): started + 1 h.
        self.history([row(1.0, threads=6, source="replay") for _ in range(3)])
        self.d.schedule()
        self.assertEqual(self.d.reservation_start(wide, host, 100, self.now), self.now + HOUR)

    def test_preemption_cap_reads_the_bound_once_earned(self):
        sims = Task(name="t", argv=["true"], threads=2, est_h=5)
        job = dict(preempt=True)
        self.task("sims", "t", threads=2, est_h=5)
        self.d.schedule()
        cap = self.d.preempt.max_est_h
        self.assertIn("est_h 5", self.d.preempt.refusal(job, sims, self.d.preempt_h(sims, "sims")))
        self.history([row(0.2) for _ in range(5)])
        self.d.schedule()
        hours = self.d.preempt_h(sims, "sims")
        self.assertAlmostEqual(hours, 0.25)
        self.assertLess(hours, cap)
        self.assertIsNone(self.d.preempt.refusal(job, sims, hours))


@pytest.fixture
def idle():
    import test_gpu_guard as guard
    c = guard.GuardCase()
    c.setUp()
    c.host = c.d.host("desktop")
    c.host.idle_overcommit = c.host.external_load = True
    c.d.inv.lab.update(CFG)
    c.d.inv.lab.update(gpu_lane_max_threads=2, idle_overcommit_max_h=0.6, idle_overcommit_margin_threads=0.75,
                       probe_s=60, idle_overcommit_timeout_factor=1.5)
    c.probe = lambda *a, **k: subprocess.CompletedProcess([], 0, str(30 * 1024), "")
    c.running("bulk", "b", c.host.usable, started=c.now[0] - 100, est_h=3)
    c.d.apply_probe(c.host, dict(up=True, busy=4, load=40, sampled_at=c.now[0] - 1))
    c.host.cpu_busy = c.host.cpus - 2 - 0.75
    with patch("labkit.gpuguard.subprocess.run", side_effect=c.probe):
        try:
            yield c
        finally:
            c.doCleanups()


def idle_history(c, hours):
    for item in [row(h, end=c.now[0] - 10 - i) for i, h in enumerate(hours)]:
        names = list(item)
        c.d.store.x(f"INSERT INTO executions({', '.join(names)}) VALUES({', '.join('?' * len(names))})",
                    *[item[n] for n in names])


@pytest.mark.parametrize("est_h, cap", [(0.5, 0.5 * 1.5), (0.1, 0.25 * 1.5)])
def test_idle_overcommit_cap_follows_its_admission_span(idle, est_h, cap):
    """The lane caps the timeout from its admission hours, so a bound only raises them: a 0.25 h
    bound never shortens est_h 0.5's 0.75 h cap, and lifts est_h 0.1's to the bound's span."""
    c = idle
    idle_history(c, [0.2] * 5)   # bound 0.25 h for (command, true, 2 threads) on the desktop
    c.pending("gpu", "t", 2, preempt=False, l3=False, gpu="5090", gpu_share=True, vram_gb=1, est_h=est_h,
              jp=0, timeout_h=10)
    c.d.schedule()
    assert c.row("gpu", "t")["state"] == "running"
    assert json.loads(c.row("gpu", "t")["spec"])["timeout_h"] == pytest.approx(cap)


def test_idle_overcommit_never_admits_on_a_learned_bound_alone(idle):
    """est_h 5 doesn't qualify; a short bound must not admit it, or a learned number would set
    the timeout that ends it."""
    c = idle
    idle_history(c, [0.2] * 5)
    c.pending("gpu", "t", 2, preempt=False, l3=False, gpu="5090", gpu_share=True, vram_gb=1, est_h=5, jp=0,
              timeout_h=10)
    c.d.schedule()
    assert c.row("gpu", "t")["state"] == "pending"


def test_idle_overcommit_without_a_bound_keeps_est_h(idle):
    c = idle
    c.pending("gpu", "t", 2, preempt=False, l3=False, gpu="5090", gpu_share=True, vram_gb=1, est_h=5, jp=0)
    c.d.schedule()
    assert c.row("gpu", "t")["state"] == "pending"

"""Independent LAB-LEARN requirements, with recorded facts and fake-clock scheduling.

No learner key/bound helpers construct the expected answers. All policy values below
are test inputs, not assertions about tuned defaults. Only temporary sqlite state and
fake launches from the fair/idle harnesses are used; no live labd or simulations.
"""

from dataclasses import replace
import json
from unittest.mock import patch

import pytest

import test_fair
import test_preempt
from test_idle_overcommit import lab as idle, queue
from labkit import cli
from labkit.core import Task
from labkit.top import Dashboard

HOUR = 3600
POLICY = dict(learn_eta_min_samples=3, learn_bound_min_samples=5,
              learn_bound_margin=1.25, learn_eta_window=20, learn_outlier_factor=4,
              learn_high_quantile=0.9)


@pytest.fixture
def lab():
    case = test_fair.FairTests(methodName="runTest")
    case.setUp()
    case.d.clock = lambda: 1_000_000.0
    case.d.inv.lab.update(POLICY)
    try:
        yield case
    finally:
        case.doCleanups()


def task(c, job="probe", **kwargs):
    argv = kwargs.pop("argv", ["probe", "size=17"])
    t = c.task(job, "run", **kwargs)
    c.d.store.update("jobs", dict(id=job), name=job)
    t.argv = argv
    c.d.store.update("tasks", dict(job=job, name=t.name), spec=json.dumps(t.to_dict()))
    return t


def record(c, t, hours, job="probe", host="desktop", **facts):
    """Insert raw execution facts through the history writer, independently of learn.py."""
    seq = c.d.store.one("SELECT COUNT(*) AS n FROM executions")["n"] + 1
    fields, _ = c.d.history.base_fields(job, t, host, -1, seq)
    end = c.d.clock() - 1000 + seq
    fields.update(started=end - hours * HOUR, ended=end, recorded=end,
                  outcome="done", rc=0, frozen_s=0, paused_s=0)
    fields.update(facts)
    return c.d.history.insert(fields)


def samples(c, t, hours, **facts):
    for duration in hours:
        record(c, t, duration, **facts)


def estimate(c, t, job="probe", host="desktop", running=None):
    c.d.learner.refresh()
    c.d.learn_memo.clear()
    return c.d.learned(t, host, job, running=running)


def row(c, job="probe", name="run"):
    return c.d.store.one("SELECT * FROM tasks WHERE job=? AND name=?", job, name)


@pytest.mark.parametrize("source,count,rc,earned", [
    pytest.param("replay", 8, 0, False, id="replay"),
    pytest.param("live", 4, 0, False, id="four"),
    pytest.param("live", 5, 0, True, id="five-with-margin"),
    pytest.param("live", 5, None, False, id="unknown-rc"),
    pytest.param("live", 5, 9, False, id="nonzero-rc"),
])
def test_bound_requires_clean_live_evidence(lab, source, count, rc, earned):
    t = task(lab, threads=2, est_h=8)
    durations = [0.5] * (count - 1) + [0.9]
    samples(lab, t, durations, source=source, rc=rc)
    result = estimate(lab, t)
    if earned:
        assert result.bound_h == pytest.approx(0.9 * 1.25)
    else:
        assert result.bound_h is None
        assert lab.d.admission_h(t, "desktop", "probe") == 8
    if source == "replay":
        assert result.eta_h == pytest.approx(0.5)  # replay still supplies descriptions


@pytest.mark.parametrize("difference", ["host", "threads", "arguments"])
def test_bound_does_not_cross_host_or_workload(lab, difference):
    t = task(lab, threads=2, est_h=8)
    samples(lab, t, [0.4] * 5)
    candidate, host = t, "desktop"
    if difference == "host":
        host = "unseen-host"
    elif difference == "threads":
        candidate = replace(t, threads=3)
    else:
        candidate = replace(t, argv=["probe", "size=18"])
    result = estimate(lab, candidate, host=host)
    assert result.eta_h is not None  # a fallback is possible, but cannot earn admission
    assert result.bound_h is None
    assert lab.d.admission_h(candidate, host, "probe") == 8


@pytest.mark.parametrize("outcome,reason", [
    ("done", None), ("spot-loss", None), ("tail-move", None), ("lost", None),
    ("limit", None), ("cancelled", None), ("stopped-early", None),
    ("failed", "task timed out"), ("failed", "timeout_h exceeded"),
])
def test_bad_news_raises_and_needs_five_new_clean_runs(lab, outcome, reason):
    t = task(lab, threads=2)
    samples(lab, t, [1] * 5)
    assert estimate(lab, t).bound_h == pytest.approx(1.25)
    record(lab, t, 9, outcome=outcome, reason=reason, rc=0 if outcome == "done" else None)
    raised = estimate(lab, t)
    assert raised.bound_h == pytest.approx(11.25)  # even a lone 9x outlier counts
    assert raised.eta_h == pytest.approx(1)
    for _ in range(4):
        record(lab, t, 0.5)
        assert estimate(lab, t).bound_h == pytest.approx(11.25)
    record(lab, t, 0.5)
    # Lowering is permitted only now; retaining a conservative bound is also safe.
    assert estimate(lab, t).bound_h >= 0.5 * 1.25


@pytest.mark.parametrize("kind,argv,meta", [
    ("build", ["probe", "size=17"], {}),
    ("cargo-test", ["probe", "size=17"], {}),
    ("command", ["cargo", "test"], {}),
    ("command", ["python3", "snaprun.py"], {}),
    ("command", ["probe", "size=17"], {"prebuild_for": "gpu-task"}),
    ("command", ["probe", "size=17"], {"slot": "build-slot"}),
])
def test_cache_sensitive_work_never_earns_bound(lab, kind, argv, meta):
    t = task(lab, threads=2, est_h=8, argv=argv, meta=dict(meta, kind=kind))
    samples(lab, t, [0.4] * 6)
    result = estimate(lab, t)
    assert result.eta_h == pytest.approx(0.4)
    assert result.bound_h is None
    assert lab.d.admission_h(t, "desktop", "probe") == 8


def test_eta_drives_running_end_status_and_top(lab, capsys):
    now = lab.d.clock()
    t = task(lab, threads=6, state="running", started=now - HOUR / 4, est_h=8)
    samples(lab, t, [0.75, 1, 1, 1, 2])  # eta 1 h, bound 2.5 h, est_h 8 h
    result = estimate(lab, t)
    assert result.eta_h == 1 and result.bound_h == 2.5
    assert lab.d.predicted_end(row(lab), t, "desktop", now) == now + 0.75 * HOUR
    wide = Task(name="wide", argv=["true"], threads=8)
    assert lab.d.reservation_start(wide, lab.d.host("desktop"), 100, now) == now + 0.75 * HOUR
    with patch("labkit.cli.time.time", return_value=now):
        cli.main(["--state", str(lab.paths.state), "--cache", str(lab.paths.cache),
                  "--runs", str(lab.paths.runs), "--hosts", str(lab.paths.hosts), "status"])
        assert "left ~" + cli.fmt_h(0.75) in capsys.readouterr().out
        dashboard = Dashboard(lab.paths)
        try:
            dashboard.learner.refresh()
            job = lab.d.store.one("SELECT * FROM jobs WHERE id='probe'")
            assert dashboard.task(job, row(lab), now).eta == pytest.approx(0.75 * HOUR)
        finally:
            dashboard.close()


def test_kind_hint_cannot_set_end_or_admission(lab):
    now = lab.d.clock()
    known = task(lab, job="old", threads=2, est_h=8)
    lab.d.store.update("jobs", dict(id="old"), name="old-family")
    samples(lab, known, [0.4] * 5, job="old")
    unknown = task(lab, threads=6, argv=["unrelated", "size=99"], state="running",
                   started=now, est_h=7)
    lab.d.store.update("jobs", dict(id="probe"), name="different-family")
    result = estimate(lab, unknown)
    assert result.level == "kind" and result.eta_h < 7
    assert lab.d.predicted_end(row(lab), unknown, "desktop", now) == now + 7 * HOUR
    assert lab.d.admission_h(unknown, "desktop", "probe") == 7
    assert lab.d.idle_h(unknown, "desktop", "probe", 1) == 7
    assert lab.d.preempt_h(unknown, "probe") == 7


@pytest.mark.parametrize("observed,est_h,source,expected", [
    pytest.param(0.4, 8, "live", "running", id="earned-short"),
    pytest.param(0.9, 0.1, "live", "pending", id="bound-past-reservation"),
    pytest.param(0.4, 8, "replay", "pending", id="replay-hint-only"),
])
def test_backfill_uses_bound_and_preserves_timeout(lab, observed, est_h, source, expected):
    now = lab.d.clock()
    task(lab, "busy", threads=6, state="running", started=now, est_h=1)
    task(lab, "reserved", threads=8, priority=10)
    t = task(lab, threads=2, submitted=2, est_h=est_h, timeout_h=13)
    samples(lab, t, [observed] * 5, source=source)
    launched = []
    original_launch = lab.d.launch

    def capture(row_, admitted, host, group):
        launched.append(admitted.timeout_h)
        return original_launch(row_, admitted, host, group)

    lab.d.launch = capture
    lab.d.schedule()
    assert row(lab)["state"] == expected
    assert json.loads(row(lab)["spec"])["timeout_h"] == 13
    if expected == "running":
        assert launched == [13]  # also catch mutations of the in-memory Task only
    else:
        assert "reserved" in row(lab)["reason"]


@pytest.mark.parametrize("est_h,observed,expected", [
    pytest.param(None, 0.2, "pending", id="missing-est"),
    pytest.param(1.2, 0.2, "pending", id="ineligible-est"),
    pytest.param(0.1, 0.8, "pending", id="bound-exceeds-lane"),
    pytest.param(0.5, 0.2, "running", id="never-lower-cap"),
    pytest.param(0.1, 0.4, "running", id="raise-cap"),
])
def test_idle_admission_and_timeout_keep_safe_side(idle, est_h, observed, expected):
    c = idle
    c.d.inv.lab.update(POLICY, idle_overcommit_timeout_factor=1.8)
    t = queue(c, est_h=est_h, timeout_h=13)
    c.host.cpu_busy = c.host.cpus - t.threads - c.d.inv.lab["idle_overcommit_margin_threads"]
    samples(c, t, [observed] * 5, job="gpu")
    c.d.schedule()
    admitted = c.row("gpu", "t")
    assert admitted["state"] == expected
    if expected == "running":
        # This lane already capped timeouts before learning: learning must not lower that cap.
        assert json.loads(admitted["spec"])["timeout_h"] == pytest.approx(max(est_h, observed * 1.25) * 1.8)
    else:
        assert json.loads(admitted["spec"])["timeout_h"] == 13


@pytest.fixture
def preempt_lab():
    case = test_preempt.PreemptCase(methodName="runTest")
    case.setUp()
    case.d.inv.lab.update(POLICY, preempt_max_est_h=1.5)
    try:
        yield case
    finally:
        case.doCleanups()


@pytest.mark.parametrize("far_hours,expected", [(None, 6), (0.8, 1), (2, 2.5)])
def test_preemption_needs_every_eligible_host(preempt_lab, far_hours, expected):
    c = preempt_lab
    c.d.inv.hosts["far"] = replace(c.d.host("desktop"), name="far")
    c.d.launchers["far"] = c.freezer
    c.running("busy-home", "run", 8, est_h=12)
    c.running("busy-far", "run", 8, est_h=12)
    c.d.store.update("tasks", dict(job="busy-far", name="run"), host="far")
    t = c.pending("probe", "run", 2, est_h=6, timeout_h=13, l3=False)
    samples(c, t, [0.2] * 5)
    if far_hours is not None:
        samples(c, t, [far_hours] * 5, host="far")
    estimate(c, t)
    hours = c.d.preempt_h(t, "probe")
    assert hours == pytest.approx(expected)
    refused = c.d.preempt.refusal(dict(preempt=True), t, hours)
    assert (refused is None) == (expected <= 1.5)
    launched = []
    original_launch = c.d.launch

    def capture(row_, admitted, host, group):
        launched.append(admitted.timeout_h)
        return original_launch(row_, admitted, host, group)

    c.d.launch = capture
    c.d.schedule()
    assert row(c)["state"] == ("running" if expected <= 1.5 else "pending")
    assert launched == ([13] if expected <= 1.5 else [])
    assert json.loads(row(c)["spec"])["timeout_h"] == 13


def test_resumed_sim_uses_remaining_minutes_without_shrinking_bound(lab, tmp_path):
    now = lab.d.clock()
    t = task(lab, threads=2, state="running", started=now - HOUR / 4,
             est_h=9, timeout_h=13, outputs=str(tmp_path),
             argv=["sim", "minutes=120"], meta=dict(start_minute=0, total_minutes=120))
    # Five executions advanced 120 minutes in two active hours each.
    samples(lab, t, [2] * 5, progress_start=0, progress_end=120, progress_total=120)
    execution = record(lab, t, 0.25, outcome=None, rc=None, progress_start=90,
                       progress_total=120, ended=None)
    lab.d.store.update("tasks", dict(job="probe", name="run"), exec_id=execution)
    (tmp_path / "run").mkdir()
    (tmp_path / "run/status").write_text("minute=105 end=120")
    result = estimate(lab, t, running=dict(progress_start=90))
    assert result.eta_h == pytest.approx(0.25)  # fifteen minutes, not the 120-minute whole run
    assert result.bound_h == pytest.approx(2.5)  # retain the startup-cost witness
    assert lab.d.predicted_end(row(lab), t, "desktop", now) == pytest.approx(now + 0.25 * HOUR)
    short = replace(t, argv=["sim", "minutes=15"], meta=dict(start_minute=0, total_minutes=15),
                    outputs=str(tmp_path / "short"))
    pending = estimate(lab, short)
    assert pending.eta_h == pytest.approx(0.25)
    assert pending.bound_h == pytest.approx(2.5)
    assert t.timeout_h == 13


@pytest.mark.parametrize("count,est_h", [(0, None), (0, 7), (1, 7), (2, 7)])
def test_cold_start_preserves_estimate_or_unknown(lab, count, est_h):
    now = lab.d.clock()
    t = task(lab, threads=6, state="running", started=now, est_h=est_h, timeout_h=13)
    samples(lab, t, [0.2] * count)
    result = estimate(lab, t)
    assert result.eta_h is None and result.bound_h is None
    assert lab.d.admission_h(t, "desktop", "probe") == est_h
    assert lab.d.idle_h(t, "desktop", "probe", 1) == est_h
    assert lab.d.preempt_h(t, "probe") == est_h
    end = None if est_h is None else now + est_h * HOUR
    assert lab.d.predicted_end(row(lab), t, "desktop", now) == end
    assert t.timeout_h == 13

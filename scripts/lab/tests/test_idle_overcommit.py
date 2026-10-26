"""Idle GPU admission through schedule(), with fake probes/launches and isolated state."""
import contextlib
import io
import json
import subprocess
from types import SimpleNamespace
from unittest.mock import Mock, patch

import pytest
import test_gpu_guard as guard
from labkit import cli
from labkit.core import Task
from labkit.daemon import Daemon


@pytest.fixture
def lab():
    c = guard.GuardCase()
    c.setUp()
    c.host = c.d.host("desktop")
    c.host.idle_overcommit = c.host.external_load = True
    # Deliberately supplied policy, independent of production tuning.
    c.d.inv.lab.update(gpu_lane_max_threads=2, idle_overcommit_max_h=0.6,
                      idle_overcommit_margin_threads=0.75, probe_s=60)
    c.free = 30
    c.probe = lambda *a, **k: subprocess.CompletedProcess([], 0, str(c.free * 1024), "")
    c.running("bulk", "t", c.host.usable, started=c.now[0] - 100, est_h=3)
    c.d.apply_probe(c.host, dict(up=True, busy=4, load=40, sampled_at=c.now[0] - 1))
    with patch("labkit.gpuguard.subprocess.run", side_effect=c.probe):
        try:
            yield c
        finally:
            c.doCleanups()


def queue(c, job="gpu", **kwargs):
    args = dict(preempt=False, l3=False, gpu="5090", gpu_share=True, vram_gb=1,
                est_h=c.d.inv.lab["idle_overcommit_max_h"], jp=0)
    args.update(kwargs)
    return c.pending(job, "t", args.pop("threads", 2), **args)


def state(c, job="gpu"):
    return c.row(job, "t")["state"]


def test_idle_admission_caps_runtime_and_keeps_running_work(lab):
    c = lab
    task = queue(c, timeout_h=10)
    c.host.cpu_busy = c.host.cpus - task.threads - c.d.inv.lab["idle_overcommit_margin_threads"]
    c.d.schedule()
    assert state(c) == "running"
    admitted = json.loads(c.row("gpu", "t")["spec"])
    assert admitted["timeout_h"] == pytest.approx(task.est_h * c.d.inv.lab.get("idle_overcommit_timeout_factor", 1.5))
    assert "idle overcommit" in admitted["meta"]["idle_overcommit"]
    assert c.d.usage()[c.host.name].threads == c.host.usable + task.threads
    assert state(c, "bulk") == "running"
    assert not c.freezer.calls


@pytest.mark.parametrize("change", ["optout", "cpu", "wide", "long", "unknown", "zero", "nan", "busy", "missing", "stale"])
def test_ineligible_or_unmeasured_tasks_wait(lab, change):
    c = lab
    kwargs = {}
    if change == "optout": c.host.idle_overcommit = False
    if change == "cpu": kwargs.update(gpu=False, gpu_share=False, vram_gb=None)
    if change == "wide": kwargs["threads"] = c.d.inv.lab["gpu_lane_max_threads"] + 1
    if change == "long": kwargs["est_h"] = c.d.inv.lab["idle_overcommit_max_h"] + 0.1
    if change == "unknown": kwargs["est_h"] = None
    if change == "zero": kwargs["est_h"] = 0
    if change == "nan": kwargs["est_h"] = float("nan")
    if change == "busy": c.host.cpu_busy = c.host.cpus - 2 - c.d.inv.lab["idle_overcommit_margin_threads"] + 0.01
    if change == "missing": c.host.cpu_busy = None
    if change == "stale": c.host.cpu_sample_at = c.now[0] - c.d.inv.lab["probe_s"] - 1
    queue(c, **kwargs)
    c.d.schedule()
    assert state(c) == "pending"
    assert not c.freezer.calls
    if change in ("busy", "missing", "stale"):
        assert "idle overcommit:" in c.row("gpu", "t")["reason"]


@pytest.mark.parametrize("constraint", ["memory", "live_memory", "vram", "gpu_slot", "l3", "host"])
def test_resource_guards_still_apply(lab, constraint):
    c = lab
    args = {}
    if constraint == "memory": args["mem_gb"] = c.host.max_mem_gb
    if constraint == "vram": c.free = 1
    if constraint == "gpu_slot": c.running("held", "t", 1, gpu=True, started=c.now[0] - 100)
    if constraint == "l3": args["l3"] = True  # full floating charge leaves no group room
    if constraint == "host": args["hosts"] = ["other"]
    queue(c, **args)
    with patch("labkit.daemon.mem_available_gb", return_value=0 if constraint == "live_memory" else 100):
        c.d.schedule()
    assert state(c) == "pending"
    assert not c.freezer.calls


@pytest.mark.parametrize("deadline", ["before", "after", "unknown"])
def test_reservations_cannot_be_bypassed_even_if_old_gpu_lane_would_allow_it(lab, deadline):
    c = lab
    duration = c.d.inv.lab["idle_overcommit_max_h"]
    bulk = json.loads(c.row("bulk", "t")["spec"])
    bulk["est_h"] = None if deadline == "unknown" else duration * (2 if deadline == "before" else 0.5)
    c.d.store.update("tasks", dict(job="bulk", name="t"), spec=json.dumps(bulk))
    # CPU-only reservation would fit beside this GPU on an otherwise empty host.
    c.pending("reserved", "t", c.host.usable - 2, preempt=False, l3=False, jp=1)
    queue(c)
    c.d.schedule()
    assert state(c) == ("running" if deadline == "before" else "pending")
    if deadline != "before":
        assert "would overlap a reserved start" in c.row("gpu", "t")["reason"]
    assert not c.freezer.calls


def test_launches_consume_one_sample_across_scheduler_passes(lab):
    c = lab
    first = queue(c, "first")
    queue(c, "second", submitted=3)
    c.host.cpu_busy = c.host.cpus - first.threads - c.d.inv.lab["idle_overcommit_margin_threads"]
    c.d.schedule()
    assert state(c, "first") == "running"
    assert state(c, "second") == "pending"
    c.d.schedule()
    assert state(c, "second") == "pending"
    # Only a new sample demonstrating further idle cycles permits another launch.
    c.now[0] += 2
    c.d.apply_probe(c.host, dict(up=True, busy=c.host.cpu_busy, sampled_at=c.now[0]))
    c.d.schedule()
    assert state(c, "second") == "running"


def test_cpu_launch_since_sample_is_also_debited(lab):
    c = lab
    c.d.store.update("tasks", dict(job="bulk", name="t"), started=c.host.cpu_sample_at)
    queue(c)
    c.d.schedule()
    assert state(c) == "pending"


def test_upload_reserves_unmeasured_cycles(lab):
    c = lab
    staged = Task("upload", ["true"], threads=3)
    c.d.staging[("upload", "t")] = SimpleNamespace(host=c.host.name, task=staged, group=-1)
    queue(c)
    c.d.schedule()
    assert state(c) == "pending"


def test_remote_3070_uses_busy_sample_instead_of_high_loadavg(lab):
    c = lab
    c.host.kind, c.host.gpu_lanes = "ssh", ["3070"]
    c.d.transports[c.host.name] = Mock()
    c.d.transports[c.host.name].run.side_effect = lambda script, **kw: (
        c.probe() if script.startswith("nvidia-smi") else subprocess.CompletedProcess([], 0, "-- cursor: test", ""))
    c.d.gpu.tick()
    queue(c, gpu="3070")
    c.d.schedule()
    assert state(c) == "running"
    assert c.host.external_threads == 0
    assert not c.freezer.calls


def test_pause_frees_threads_but_older_cpu_task_takes_them(lab):
    c = lab
    c.host.idle_overcommit = False
    c.end("bulk", "t")
    for group in range(len(c.host.groups)):
        c.running("ecology", f"g{group}", c.host.group_cap(group), group=group, started=c.now[0] - 100)
    freed = c.host.group_cap(0)
    c.pending("older", "t", freed, preempt=False, jp=0, submitted=1)
    queue(c, submitted=2)
    c.d.pause_control("pause", "ecology/g0")
    c.d.schedule()
    assert state(c, "older") == "running"
    assert state(c) == "pending"
    assert c.d.usage()[c.host.name].threads == c.host.usable
    assert "(reserved)" in c.row("gpu", "t")["reason"]


def test_status_and_hosts_explain_idle_admission(lab):
    c = lab
    c.paths.hosts.write_text(c.paths.hosts.read_text() + "idle_overcommit=true\n")
    queue(c)
    c.d.schedule()
    c.d.store.kv_set("idle-cpu:desktop", dict(busy=c.host.cpu_busy, sampled_at=c.host.cpu_sample_at))
    output = io.StringIO()
    args = SimpleNamespace(limit=20, all=True, recent=3, json=False)
    with contextlib.redirect_stdout(output), patch("labkit.cli.time.time", return_value=c.now[0]):
        cli.cmd_status(args, c.paths)
        cli.cmd_hosts(args, c.paths)
    text = output.getvalue()
    assert "idle overcommit:" in text
    assert "idle threads measured" in text
    assert "borrowed threads" in text
    assert " build threads" not in text


def test_local_probe_shares_whole_cpu_sample(lab):
    c = lab
    # Exercise local_load itself, with the kernel sampler replaced by a deterministic sample.
    def sample():
        c.d._cpu_busy, c.d._cpu_busy_window = 4.5, 2
        return 0.5
    with patch.object(c.d, "external_cpu", side_effect=sample):
        Daemon.local_load(c.d)
    assert c.host.cpu_busy == 4.5
    assert c.host.external_threads == 0.5
    assert c.host.cpu_sample_at == c.now[0] - 2

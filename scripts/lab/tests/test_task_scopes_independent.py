"""Independent task-scope CPU accounting checks; all kernel files are temporary."""

import os
from pathlib import Path
from unittest.mock import patch

import pytest

from labkit.daemon import Daemon


class CpuFiles:
    """Call only the accounting methods, without opening a daemon store or service."""

    def __init__(self, root):
        self.proc = root / "proc"
        self.proc.mkdir()
        self.slice = (root / "cgroup" / "user.slice" / "user-1000.slice"
                      / "user@1000.service" / "app.slice")
        self.unit = self.slice / "lab-job-task.service"
        self.probe = object.__new__(Daemon)
        self.probe.PROC = str(self.proc)
        self.probe.PROC_STAT = str(self.proc / "stat")

        def redirect(pattern):
            # Preserve production discovery patterns, but never inspect real cgroups.
            return str(root / "cgroup" / Path(pattern).relative_to("/sys/fs/cgroup"))

        self.probe.LAB_CGROUPS = redirect(Daemon.LAB_CGROUPS)
        self.probe.SCOPES = tuple(redirect(p) for p in Daemon.SCOPES)
        self.counters(0, 0)

    @staticmethod
    def usage(group, seconds):
        group.mkdir(parents=True, exist_ok=True)
        (group / "cpu.stat").write_text(f"usage_usec {seconds * 1_000_000}\n")

    def counters(self, busy_seconds, unit_seconds):
        # A fixed 100 ticks/s makes these synthetic core-second totals explicit.
        (self.proc / "stat").write_text(
            f"cpu 0 {busy_seconds * 100} 0 999999 0 0 0 0 0 0\n")
        self.usage(self.unit, unit_seconds)

    def scope(self, name="run-task.scope", parent="/app.slice/lab-job-task.service",
              seconds=0, comm="worker"):
        group = self.slice / name
        self.usage(group, seconds)
        (group / "cgroup.procs").write_text("701\n")
        child = self.proc / "701"
        child.mkdir(exist_ok=True)
        (child / "stat").write_text(f"701 ({comm}) S 700 1 1 0\n")
        (child / "cgroup").write_text(f"0::/app.slice/{name}\n")
        parent_dir = self.proc / "700"
        parent_dir.mkdir(exist_ok=True)
        (parent_dir / "cgroup").write_text(f"0::{parent}\n")
        return group

    def sample(self, seconds):
        with patch("labkit.daemon.time.monotonic", return_value=seconds):
            return self.probe.external_cpu()


@pytest.fixture
def cpu(tmp_path, monkeypatch):
    monkeypatch.setattr("labkit.daemon.os.getuid", lambda: 1000)
    monkeypatch.setattr("labkit.daemon.os.sysconf", lambda name: 100)
    return CpuFiles(tmp_path)


@pytest.mark.parametrize("gone", ["cgroup-file", "proc-entry"])
def test_parent_exit_preserves_scope_cpu(cpu, gone):
    """R1: all 30 core-seconds belong to the unit (10) and its scope (20)."""
    scope = cpu.scope()
    assert cpu.sample(0) is None
    cpu.counters(30, 10)
    cpu.usage(scope, 20)
    assert cpu.sample(10) == pytest.approx(0)

    parent = cpu.proc / "700"
    (parent / "cgroup").unlink()
    if gone == "proc-entry":
        parent.rmdir()
    cpu.counters(60, 20)
    cpu.usage(scope, 40)
    assert cpu.sample(20) == pytest.approx(0)


@pytest.mark.parametrize("parent", [
    "/app.slice/tmux-spawn-test.scope",
    "/app.slice/editor.service",
    "/app.slice/lab-x.slice",
    "/app.slice/lab-cache/editor.service",
    "/app.slice/xlab-y.service",
], ids=["tmux", "other-service", "lab-slice", "lab-component", "xlab-service"])
def test_only_lab_services_own_scope_cpu(cpu, parent):
    """R2: 40 busy seconds minus 10 unit seconds leaves 3 outside cores."""
    scope = cpu.scope(parent=parent)
    assert cpu.sample(0) is None
    cpu.counters(40, 10)
    cpu.usage(scope, 20)
    assert cpu.sample(10) == pytest.approx(3)


def test_ppid_after_comm_with_parentheses(cpu):
    """R3: parse after the final comm parenthesis, using the first scope pid."""
    scope = cpu.scope(comm="sd (x) y")
    (scope / "cgroup.procs").write_text("701\n999\n")
    # Only the first pid exists; its own cgroup is a scope, not the parent's unit.
    assert cpu.sample(0) is None
    cpu.counters(30, 10)
    cpu.usage(scope, 20)
    assert cpu.sample(10) == pytest.approx(0)


@pytest.mark.parametrize("unreadable", [
    "empty-procs", "missing-procs", "missing-pid-stat", "missing-ppid-cgroup",
])
def test_unreadable_scope_is_retried(cpu, unreadable):
    """R4: an incomplete scope is outside now, and reclassified once readable."""
    scope = cpu.scope()
    broken = {
        "empty-procs": scope / "cgroup.procs",
        "missing-procs": scope / "cgroup.procs",
        "missing-pid-stat": cpu.proc / "701" / "stat",
        "missing-ppid-cgroup": cpu.proc / "700" / "cgroup",
    }[unreadable]
    original = broken.read_text()
    if unreadable == "empty-procs":
        broken.write_text("")
    else:
        broken.unlink()
    assert cpu.sample(0) is None
    cpu.counters(30, 10)
    cpu.usage(scope, 20)
    assert cpu.sample(10) == pytest.approx(2)

    broken.write_text(original)
    cpu.counters(90, 20)
    cpu.usage(scope, 40)
    # Newly accounted scope: (60 busy - 10 unit - 40 scope) / 10 = 1 core.
    # Smooth the previous 2 cores with the new 1 core: .8 * 2 + .2 * 1.
    assert cpu.sample(20) == pytest.approx(1.8)


def test_scope_exit_and_new_scope_cpu(cpu):
    """R5: drop ended counters; a new scope contributes its entire usage."""
    old = cpu.scope(name="run-old.scope", seconds=90)
    cpu.counters(100, 10)
    assert cpu.sample(0) is None
    for path in old.iterdir():
        path.unlink()
    old.rmdir()
    cpu.counters(110, 20)
    assert cpu.sample(10) == pytest.approx(0)

    cpu.scope(name="run-new.scope", seconds=20)
    cpu.counters(140, 30)
    assert cpu.sample(20) == pytest.approx(0)


def test_cpu_stat_vanishes_after_listing(cpu):
    """R5: a racing cpu.stat removal still yields a valid outside-load sample."""
    scope = cpu.scope()
    assert cpu.sample(0) is None
    cpu.counters(30, 10)
    cpu.usage(scope, 20)
    stat = scope / "cpu.stat"
    real_open = open

    def vanish(path, *args, **kwargs):
        if os.fspath(path) == str(stat):
            stat.unlink()
        return real_open(path, *args, **kwargs)

    with patch("builtins.open", side_effect=vanish):
        assert cpu.sample(10) == pytest.approx(2)
    assert not stat.exists()


def test_overlapping_scope_globs_count_cpu_once(cpu):
    """R1/R5: retain 2 outside cores so double subtraction cannot hide at zero."""
    scope = cpu.scope()
    cpu.probe.SCOPES += (str(scope),)
    assert cpu.sample(0) is None
    cpu.counters(50, 10)
    cpu.usage(scope, 20)
    assert cpu.sample(10) == pytest.approx(2)


def test_nested_scope_is_discovered(cpu):
    """R6: exercise the daemon's actual globs, redirected into a fake tree."""
    scope = cpu.scope(name="study.slice/run-deep.scope")
    assert cpu.sample(0) is None
    cpu.counters(30, 10)
    cpu.usage(scope, 20)
    assert cpu.sample(10) == pytest.approx(0)

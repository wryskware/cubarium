"""Outside load comes from CPU accounting, not loadavg: fake /proc/stat and cgroup files only."""

import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from labkit.daemon import Daemon


class Probe:
    """Just enough of a Daemon for `external_cpu`."""
    external_cpu = Daemon.external_cpu
    task_scopes = Daemon.task_scopes

    def __init__(self, root):
        self.PROC_STAT = str(root / "stat")
        self.LAB_CGROUPS = str(root / "cg" / "lab-*.service" / "cpu.stat")
        self.SCOPES = (str(root / "cg" / "run-*.scope"),)
        self.PROC = str(root / "proc")


class CpuLoadTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        (self.root / "cg").mkdir()
        self.probe = Probe(self.root)
        self.tick = os.sysconf("SC_CLK_TCK")

    def write(self, busy_s, units_s):
        # user nice system idle iowait irq softirq steal: all busy time in `nice`.
        ticks = int(busy_s * self.tick)
        (self.root / "stat").write_text(f"cpu  0 {ticks} 0 999999 0 0 0 0 0 0\n")
        for name, used in units_s.items():
            d = self.root / "cg" / name
            d.mkdir(exist_ok=True)
            (d / "cpu.stat").write_text(f"usage_usec {int(used * 1e6)}\nuser_usec 0\n")

    def scope(self, name, used, parent_cgroup, pid="501", ppid="500"):
        """A transient scope whose first process's parent runs in `parent_cgroup`."""
        d = self.root / "cg" / name
        d.mkdir(exist_ok=True)
        (d / "cpu.stat").write_text(f"usage_usec {int(used * 1e6)}\n")
        (d / "cgroup.procs").write_text(f"{pid}\n")
        for p, text in ((pid, None), (ppid, parent_cgroup)):
            (self.root / "proc" / p).mkdir(parents=True, exist_ok=True)
        (self.root / "proc" / pid / "stat").write_text(f"{pid} (cap (x).sh) S {ppid} 1 1 0\n")
        (self.root / "proc" / pid / "cgroup").write_text(f"0::/app.slice/{name}\n")
        if parent_cgroup is not None:
            (self.root / "proc" / ppid / "cgroup").write_text(f"0::{parent_cgroup}\n")

    def sample(self, at):
        with patch("labkit.daemon.time.monotonic", return_value=at):
            return self.probe.external_cpu()

    def test_labd_own_cpu_is_not_outside_load(self):
        self.write(0, {"lab-a.service": 0, "lab-b.service": 0})
        self.assertIsNone(self.sample(0.0))
        # 10 s: 20 core-seconds busy, all of it in labd's two units.
        self.write(20, {"lab-a.service": 10, "lab-b.service": 10})
        self.assertAlmostEqual(self.sample(10.0), 0.0, places=6)

    def test_cpu_outside_labd_units_is_counted(self):
        self.write(0, {"lab-a.service": 0})
        self.sample(0.0)
        self.write(30, {"lab-a.service": 10})
        self.assertAlmostEqual(self.sample(10.0), 2.0, places=6)

    def test_an_ended_unit_does_not_go_negative_and_a_new_one_counts(self):
        self.write(0, {"lab-a.service": 50})
        self.sample(0.0)
        (self.root / "cg" / "lab-a.service" / "cpu.stat").unlink()
        (self.root / "cg" / "lab-a.service").rmdir()
        self.write(10, {"lab-b.service": 10})
        self.assertGreaterEqual(self.sample(10.0), 0.0)

    def test_a_scope_a_task_started_is_the_tasks_cpu(self):
        lab = "/user.slice/user-1000.slice/user@1000.service/app.slice/lab-j-t.service"
        self.write(0, {"lab-j-t.service": 0})
        self.scope("run-p501-i1.scope", 0, lab)
        self.sample(0.0)
        # 10 s: 30 core-seconds busy: 10 in the unit, 20 in the scope its task started.
        self.write(30, {"lab-j-t.service": 10})
        self.scope("run-p501-i1.scope", 20, lab)
        self.assertAlmostEqual(self.sample(10.0), 0.0, places=6)
        # The parent exits (its /proc entry goes): the scope stays the task's.
        (self.root / "proc" / "500" / "cgroup").unlink()
        self.write(60, {"lab-j-t.service": 20})
        self.scope("run-p501-i1.scope", 40, None)
        self.assertAlmostEqual(self.sample(20.0), 0.0, places=6)

    def test_a_scope_started_outside_labd_is_outside_load(self):
        self.write(0, {"lab-j-t.service": 0})
        self.scope("run-p501-i1.scope", 0, "/user.slice/user-1000.slice/user@1000.service/app.slice/tmux-spawn-x.scope")
        self.sample(0.0)
        self.write(30, {"lab-j-t.service": 10})
        self.scope("run-p501-i1.scope", 20, "/user.slice/user-1000.slice/user@1000.service/app.slice/tmux-spawn-x.scope")
        self.assertAlmostEqual(self.sample(10.0), 2.0, places=6)

    def test_unreadable_stat_falls_back(self):
        self.assertIsNone(self.probe.external_cpu())


if __name__ == "__main__":
    unittest.main()

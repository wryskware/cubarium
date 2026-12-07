"""LABD-SPREAD (2026-12-05): the desktop GPU reserve must not stall the desktop, and CPU work spreads.

Wrysk: "prioritize the desktop rebuild over your test runs, or spread them better around the cluster.
i dont see nearly any cluster utilization". Expectations come from the placement rules, not from
the code's output:

- the reserve kept for a waiting GPU task that needs one L3 group is room inside one group, so
  that task can start (a floating reserve spread over two groups is room it cannot use);
- a task that can run only on the desktop is not held by a waiting GPU task: priority decides,
  so a higher-priority desktop-only job starts, and a lower-priority one still waits behind a
  higher-priority GPU task it would delay (the ordinary reservation rule);
- a CPU task that another host can take goes to an idle remote host before the desktop, even when
  the desktop has more free threads; one no other host can take stays on the desktop;
- a GPU command's CPU prebuild floats (no L3 group); its GPU phase keeps the spec's L3 placement;
- a cargo-test job can bring named build outputs home (the remote app extension build).

Fake launches, fake hosts, isolated sqlite state; never the live daemon.
"""

from types import SimpleNamespace
import unittest

from labkit.core import SpecError
from labkit.kinds.cargo_test import CargoTest

from test_gpu_reserve import DESKTOP, ReserveCase

# Two L3 groups of 8 CPUs: 16 usable threads, 8 per group; the reserve is 6 threads, 16 GB.
TWO_GROUPS = dict(DESKTOP, groups=[list(range(8)), list(range(8, 16))])


class TwoGroupCase(ReserveCase):
    def setUp(self):
        super().setUp()
        desktop = self.d.inv.hosts["desktop"]
        desktop.groups = [list(range(8)), list(range(8, 16))]


class L3ReserveTests(TwoGroupCase):
    def test_reserve_for_an_l3_gpu_task_is_kept_inside_one_group(self):
        # Each group runs a 2-thread L3 task: 6 free in each, so the 6-thread L3 GPU task fits now.
        # A floating 2-thread CPU task would take 1 thread from each group (5 left in each) while
        # 10 threads stay free overall: a floating 6-thread reserve still "fits", the GPU task not.
        self.remote(cpus=4)
        self.busy(4, job="farbusy", host="far")
        self.task("g0", state="running", host="desktop", threads=2, l3=True, est_h=5)
        self.d.store.update("tasks", dict(job="g0", name="run"), grp=0)
        self.task("g1", state="running", host="desktop", threads=2, l3=True, est_h=5)
        self.d.store.update("tasks", dict(job="g1", name="run"), grp=1)
        self.task("cpu", jp=10, threads=2, mem_gb=2)              # mobile: far could take it later
        self.task("gpu", submitted=2, threads=6, mem_gb=8, gpu=True, l3=True)
        self.d.schedule()
        self.assertEqual(self.launched, [("gpu", "run", "desktop")])
        self.assertEqual(self.row("cpu")["state"], "pending")

    def test_without_a_waiting_gpu_task_the_mobile_task_may_use_the_desktop(self):
        self.remote(cpus=4)
        self.busy(4, job="farbusy", host="far")
        self.task("cpu", threads=2, mem_gb=2)
        self.d.schedule()
        self.assertEqual(self.launched, [("cpu", "run", "desktop")])


class DesktopOnlyTests(TwoGroupCase):
    def test_higher_priority_desktop_only_job_is_not_held_by_a_gpu_task_that_cannot_start(self):
        # The incident: the GPU task (priority 10) needs 8 threads in one group, and floating work
        # leaves no group that room, so it cannot start. The desktop-only job (priority 20) needs 8
        # threads and fits the host; it would dip into the reserve, which used to hold it.
        self.busy(4)
        self.task("gpu", jp=10, threads=8, mem_gb=8, gpu=True, l3=True)
        self.task("ext", jp=20, submitted=2, threads=8, mem_gb=8, local_only=True)
        self.d.schedule()
        self.assertIn(("ext", "run", "desktop"), self.launched)
        self.assertNotIn("held off", self.row("ext")["reason"] or "")

    def test_lower_priority_desktop_only_job_does_not_jump_a_higher_priority_gpu_task(self):
        # 12 of 16 threads run with no known end: the GPU task (6 threads, priority 20) waits and
        # holds a reservation; the desktop-only job (2 threads, priority 0) would delay it.
        self.task("busy", state="running", host="desktop", threads=12)
        self.task("gpu", jp=20, threads=6, mem_gb=8, gpu=True)
        self.task("cpu", submitted=2, threads=2, mem_gb=2, local_only=True)
        self.d.schedule()
        self.assertEqual(self.launched, [])
        self.assertEqual(self.row("cpu")["state"], "pending")
        self.d.store.update("tasks", dict(job="busy", name="run"), state="done")
        self.d.schedule()
        self.assertEqual(self.launched[0], ("gpu", "run", "desktop"))


class SpreadTests(ReserveCase):
    def test_mobile_cpu_task_prefers_an_idle_remote_over_an_idle_desktop(self):
        # The desktop has 16 free threads, far 6: most-free order alone would pick the desktop.
        self.remote(cpus=6)
        self.task("suite", threads=4, mem_gb=4)
        self.d.schedule()
        self.assertEqual(self.launched, [("suite", "run", "far")])
        self.assertIn("sent to far", self.status())

    def test_a_quick_task_in_a_local_tree_keeps_local_first_on_an_idle_desktop(self):
        # LAB-PORTABLE: a quick CPU command that may run anywhere now goes off the desktop like other CPU
        # work (tests/test_lab_portable.py); one in a local tree (cargo-slot.sh's) still goes home first.
        self.remote(cpus=8)
        self.task("q", threads=2, mem_gb=2, quick=True, meta=dict(local_inputs=True))
        self.d.schedule()
        self.assertEqual(self.launched, [("q", "run", "desktop")])

    def test_a_task_no_remote_can_run_stays_on_the_desktop(self):
        # far lacks the tool the task needs; near has it but is too small ever to take 8 threads.
        self.d.inv.hosts["desktop"].tools = ["gizmo"]
        self.remote(cpus=8)
        self.remote("near", cpus=4, tools=["gizmo"])
        self.task("suite", threads=8, mem_gb=4, needs=["gizmo"])
        self.d.schedule()
        self.assertEqual(self.launched, [("suite", "run", "desktop")])

    def test_the_remote_with_the_needed_tool_is_used(self):
        self.d.inv.hosts["desktop"].tools = ["gizmo"]
        self.remote(cpus=8)
        self.remote("near", cpus=6, tools=["gizmo"])
        self.task("suite", threads=4, mem_gb=4, needs=["gizmo"])
        self.d.schedule()
        self.assertEqual(self.launched, [("suite", "run", "near")])

    def test_a_desktop_gpu_task_stays_on_its_lane(self):
        self.remote(cpus=8)
        self.task("render", threads=2, mem_gb=2, gpu=True)
        self.d.schedule()
        self.assertEqual(self.launched, [("render", "run", "desktop")])


class PlanTests(ReserveCase):
    def test_prebuild_floats_and_the_gpu_phase_keeps_l3(self):
        kind = self.d.kinds.get("command")
        if kind is None:
            from labkit.kinds.command import Command
            kind = Command()
        spec = kind.validate(dict(kind="command", argv=["true"], prebuild=["true"], gpu="5090", gpu_share=True,
                                  vram_gb=4, threads=8, mem_gb=16, l3=True, local_only=True, cwd="{out}"),
                             self.d.ctx)
        job = SimpleNamespace(spec=spec, out=self.paths.runs / "godot", id="godot")
        tasks = {t.name: t for t in kind.plan(job, self.d.ctx)}
        self.assertFalse(tasks["run-prebuild"].l3)
        self.assertTrue(tasks["run"].l3)
        self.assertEqual(tasks["run-prebuild"].threads, 8)

    def cargo_plan(self, **extra):
        spec = dict(kind="cargo-test", repo=str(self.paths.runs), commit="a" * 40, pinned=True, dirty=False,
                    command=["cargo", "build", "-p", "cubarium-godot", "--release"], profile="release", **extra)
        spec = CargoTest().validate(spec, self.d.ctx)
        return CargoTest().plan(SimpleNamespace(spec=spec, out=self.paths.runs / "x", id="x"), self.d.ctx)[0]

    def test_cargo_test_artifacts_are_collected_on_either_host(self):
        task = self.cargo_plan(artifacts={"libcubarium_godot.so": "release/libcubarium_godot.so"})
        for argv in (task.argv, task.remote_argv):
            command = argv.index("--")
            self.assertIn("--artifact", argv[:command])
            self.assertEqual(argv[argv.index("--artifact") + 1], "libcubarium_godot.so=release/libcubarium_godot.so")
        self.assertNotIn("--artifact", self.cargo_plan().argv)

    def test_cargo_test_artifact_paths_must_stay_in_the_target_dir(self):
        for bad in ({"x": "/etc/passwd"}, {"x": "../x"}, {"a/b": "release/x"}, {"x": ""}, ["x"]):
            with self.subTest(bad=bad), self.assertRaises(SpecError):
                self.cargo_plan(artifacts=bad)


if __name__ == "__main__":
    unittest.main()

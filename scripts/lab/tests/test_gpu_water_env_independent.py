"""GPU-WATER-DEFAULT, the independent pass: the water's device env labd hands each task.

The rule (Wrysk 2026-11-02, brief GPU-WATER-DEFAULT): no agent run or labd CPU job may ever
open the RTX 5080 (it drives Wrysk's screen); agents' GPU work goes only through the 5090 lane.
So `Daemon.prepare` must
- force `CUBARIUM_WATER_GPU=off` on every task off a GPU lane, whatever the spec asks;
- never hand a compute-lane (5090/3070) task a `CUBARIUM_GPU` that names the 5080: the lane,
  not the spec, decides the card (as `validate_gpu` already refuses a MESA_VK_DEVICE_SELECT that
  conflicts with the lane). Refusing the task is as good as overriding the name;
- name the lane's card when the spec names none, an empty name included (the water's guard
  treats an empty name as none and would silently run the CPU on a GPU lane);
- keep a spec's own kill switch on a compute lane.

Fake hosts and launcher, isolated state; never the live daemon, never a GPU.
"""

import subprocess
from unittest.mock import patch

import test_gpu_guard as guard
from labkit.gpuguard import apply_spec
from labkit.transfer import Recorder

# The display card's Vulkan name; `CUBARIUM_GPU` picks the first adapter whose lowercased name
# contains the lowercased value (crates/cubarium-water-gpu/src/lib.rs, Gpu::open).
DISPLAY_CARD = "nvidia geforce rtx 5080"


class GpuWaterEnvIndependent(guard.GuardCase):
    def setUp(self):
        super().setUp()
        host = self.d.host("desktop")
        host.gpu_lanes = ["5090", "5080", "3070"]
        host.gpu_pci_buses = {"5090": "0000:01:00", "5080": "0000:03:00", "3070": "0000:04:00"}
        self.freezer.python = "python3"
        self.paths.hosts.write_text('[hosts.desktop]\ncpus = 8\ngroups = [[0,1,2,3],[4,5,6,7]]\n'
                                    'gpu_lanes = ["5090", "5080", "3070"]\n')
        probe = patch("labkit.gpuguard.subprocess.run",
                      side_effect=lambda argv, **kw: subprocess.CompletedProcess(argv, 1, "", ""))
        probe.start()
        self.addCleanup(probe.stop)

    def launch_env(self, name, **spec):
        """The env `prepare` launches a one-task command job with."""
        spec = dict(kind="command", argv=["true"], **spec)
        apply_spec(spec, self.d.ctx)
        self.job(name, **spec)
        job = self.d.job(name)
        self.d.add_tasks(job, self.d.kinds["command"].plan(job, self.d.ctx))
        job = self.d.job(name)
        view = next(iter(job.tasks.values()))
        launch, _, _ = self.d.prepare(job, view, view.task, self.d.host("desktop"), -1, Recorder())
        return launch["env"]

    def test_a_cpu_task_cannot_turn_the_water_device_back_on(self):
        # Declared off every lane (gpu = false), the spec asks for the water on a named display
        # card: the kill switch still wins (the guard checks it before the card's name).
        got = self.launch_env("cpu-on", gpu=False, env={"CUBARIUM_WATER_GPU": "on", "CUBARIUM_GPU": "5080"})
        self.assertEqual(got["CUBARIUM_WATER_GPU"], "off")

    def test_a_compute_lane_task_never_names_the_display_card(self):
        # A task on the 5090 or 3070 lane (declared, or inferred by labd because its env names a
        # card) whose spec names the 5080 must not reach the water's guard with that name: the
        # guard lets any named card through, and the name picks the adapter.
        cases = [(lane, named) for lane in ("5090", "3070", None) for named in ("5080", "RTX 5080")]
        for lane, named in cases:
            with self.subTest(lane=lane, named=named):
                spec = dict(env={"CUBARIUM_GPU": named, "CUBARIUM_WATER_GPU": "on"})
                if lane:
                    spec.update(gpu=lane, vram_gb=2)
                try:
                    got = self.launch_env(f"lane{lane}-{named.replace(' ', '')}", **spec)
                except ValueError:
                    continue   # refused: as good as naming the lane's card
                card = got.get("CUBARIUM_GPU", "")
                off = got.get("CUBARIUM_WATER_GPU") == "off"
                self.assertFalse(card and card.lower() in DISPLAY_CARD and not off,
                                 f"a task on lane {lane or 'inferred'} launches the water with "
                                 f"CUBARIUM_GPU={card!r}, the display card")

    def test_a_compute_lane_task_with_an_empty_card_name_gets_the_lane_card(self):
        for lane in ("5090", "3070"):
            got = self.launch_env(f"empty{lane}", gpu=lane, vram_gb=2, env={"CUBARIUM_GPU": ""})
            self.assertEqual(got["CUBARIUM_GPU"], lane)
            self.assertNotEqual(got.get("CUBARIUM_WATER_GPU"), "off")

    def test_a_compute_lane_task_keeps_its_own_kill_switch(self):
        got = self.launch_env("lane-off", gpu="5090", vram_gb=2, env={"CUBARIUM_WATER_GPU": "off"})
        self.assertEqual(got["CUBARIUM_WATER_GPU"], "off")


if __name__ == "__main__":
    import unittest
    unittest.main()

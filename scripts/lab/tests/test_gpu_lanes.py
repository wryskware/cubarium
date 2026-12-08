"""Named GPU lanes; all GPU probes, kernel messages and unit kills are fakes."""

import contextlib
import io
import json
import subprocess
import time
from pathlib import Path
from unittest.mock import Mock, patch

import test_gpu_guard as guard
from labkit import cli, taskwrap
from labkit.core import GPU_DEVICES, Task
from labkit.gpuguard import GpuGuard, apply_spec
from labkit.transfer import Recorder


class NamedLaneTests(guard.GuardCase):
    def setUp(self):
        super().setUp()
        host = self.d.host("desktop")
        host.gpu_lanes = ["5090", "5080"]
        host.gpu_pci_buses = {"5090": "0000:01:00", "5080": "0000:03:00"}
        self.freezer.python = "python3"
        self.paths.hosts.write_text('[hosts.desktop]\ncpus = 8\ngroups = [[0,1,2,3],[4,5,6,7]]\ngpu_lanes = ["5090", "5080"]\n')
        self.free_mib, self.game, self.probe_error = 8 * 1024, False, False
        self.probes = []
        probe = patch("labkit.gpuguard.subprocess.run", side_effect=self.probe)
        probe.start()
        self.addCleanup(probe.stop)

    def probe(self, argv, **kw):
        self.probes.append(argv)
        if self.probe_error:
            raise subprocess.TimeoutExpired(argv, 3)
        if argv[0] == "nvidia-smi":
            self.assertEqual(argv, ["nvidia-smi", "--query-gpu=memory.free", "-i", "1",
                                    "--format=csv,noheader,nounits"])
            return subprocess.CompletedProcess(argv, 0, str(self.free_mib), "")
        self.assertEqual(argv[:2], ["pgrep", "-f"])
        self.assertIn("godot", argv[2])
        return subprocess.CompletedProcess(argv, 0 if self.game else 1, "42" if self.game else "", "")

    def pending_gpu(self, job, gpu, **kw):
        return self.pending(job, "t", 1, preempt=False, l3=False, gpu=gpu,
                            **dict({"vram_gb": 2} if gpu == "5080" else {}, **kw))

    def test_parallel_devices_but_no_second_job_on_either_even_when_paused(self):
        self.pending_gpu("compute", "5090")   # named: exclusive (gpu = true would share: LAB-IDLE)
        self.pending_gpu("display", "5080")
        self.pending_gpu("compute-next", "5090")
        self.pending_gpu("display-next", "5080")
        self.d.schedule()
        self.assertEqual([j for j, *_ in self.launched], ["compute", "display"])
        self.d.pause_control("pause", "display/t")
        self.d.schedule()
        self.assertEqual([j for j, *_ in self.launched], ["compute", "display"])
        self.assertIn("waiting for the GPU", self.row("display-next", "t")["reason"])
        self.end("display", "t")
        self.d.schedule()
        self.assertEqual([j for j, *_ in self.launched], ["compute", "display", "display-next"])

    def test_admission_margin_and_game_wait_leave_compute_lane_available(self):
        self.free_mib = 8 * 1024 - 1
        self.pending_gpu("display", "5080", vram_gb=5)
        self.pending_gpu("compute", "5090")
        self.d.schedule()
        self.assertEqual([j for j, *_ in self.launched], ["compute"])
        self.assertIn("3 GiB reserve", self.row("display", "t")["reason"])
        self.free_mib = 8 * 1024
        self.game = True
        self.d.schedule()
        self.assertIn("Godot app", self.row("display", "t")["reason"])
        self.assertEqual(self.state("display", "t"), "pending")
        self.game = False
        self.d.schedule()
        self.assertEqual(self.state("display", "t"), "running")

    def test_probe_failure_waits_without_holding_cpu_reservations(self):
        self.probe_error = True
        self.pending_gpu("display", "5080")
        self.pending("cpu", "t", 1, preempt=False, l3=False, jp=0)
        self.d.schedule()
        self.assertIn("guard probes", self.row("display", "t")["reason"])
        self.assertEqual([j for j, *_ in self.launched], ["cpu"])

    def test_watchdog_samples_at_two_seconds_and_kills_only_display_unit_tree(self):
        self.running("compute", "t", 1, gpu=True)
        self.running("display", "t", 1, gpu="5080", vram_gb=2)
        self.free_mib = 1536
        self.d.gpu.tick()
        self.assertEqual(self.kills(), [])  # equality is safe
        self.free_mib = 1535
        self.now[0] += 1.9
        self.d.gpu.tick()
        self.assertEqual(len(self.probes), 1)
        self.now[0] += .1
        self.d.gpu.tick()
        self.assertEqual(self.kills(), [("kill", ["u-display-t"], 10.0)])
        self.assertEqual(self.state("display", "t"), "pending")   # LAB-REQUEUE: requeued by itself
        self.assertIn("below 1.5 GiB", self.row("display", "t")["reason"])
        self.assertEqual(self.state("compute", "t"), "running")
        self.assertFalse(self.d.gpu.holds())  # reserve can recover without a fault resume

    def test_watchdog_probe_failure_kills_the_unmonitored_display_task(self):
        self.running("display", "t", 1, gpu="5080", vram_gb=2)
        self.probe_error = True
        self.d.gpu.tick()
        self.assertEqual(self.kills(), [("kill", ["u-display-t"], 10.0)])
        self.assertIn("cannot sample", self.row("display", "t")["reason"])

    def test_gpu1_xid_is_a_note_on_the_display_lane_in_both_status_views(self):
        self.now[0] = time.time()   # the status notes cover the last day by the wall clock
        self.running("compute", "t", 1, gpu=True)
        self.running("display", "t", 1, gpu="5080", vram_gb=2)
        self.kernel.lines = [guard.XID_LINE.replace("0000:01:00", "0000:03:00")]
        self.d.gpu.tick()
        self.assertEqual(self.state("compute", "t"), "running")
        self.assertEqual(self.state("display", "t"), "running")
        self.assertEqual(self.d.gpu.noted_lanes(), {"desktop-5080"})
        self.assertEqual(self.d.gpu.holds(), {})
        argv = ["--state", str(self.paths.state), "--cache", str(self.paths.cache), "--runs", str(self.paths.runs),
                "--hosts", str(self.paths.hosts)]
        for command in (["gpu", "status"], ["status"]):
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                self.assertEqual(cli.main(argv + command), 0)
            self.assertIn("note: GPU fault", out.getvalue())
            self.assertIn("on desktop-5080 (kernel)", out.getvalue())
            self.assertNotIn("HELD", out.getvalue())
            self.assertIn("desktop-5090: open; running compute/t", out.getvalue())
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(cli.main(argv + ["gpu", "resume", "desktop-5080"]), 0)

    def test_gpu0_xid_is_noted_on_the_compute_lane_and_both_lanes_run_on(self):
        self.running("compute", "t", 1, gpu="5090")
        self.running("display", "t", 1, gpu="5080", vram_gb=2)
        self.kernel.lines = [guard.XID_LINE]
        self.d.gpu.tick()
        self.assertEqual(self.state("display", "t"), "running")
        self.assertEqual(self.state("compute", "t"), "running")
        self.assertEqual(self.d.gpu.noted_lanes(), {"desktop"})
        self.assertEqual(self.d.gpu.holds(), {})
        self.d.gpu.resume("desktop-5090")   # a harmless no-op
        self.assertEqual(self.d.gpu.holds(), {})

    def test_old_true_and_named_specs_plan_and_prepare_exact_device_env(self):
        for index, gpu in enumerate((True, "5090", "5080")):
            spec = dict(kind="command", argv=["true"], gpu=gpu, vram_gb=2)
            apply_spec(spec, self.d.ctx)
            self.assertIs(spec["gpu"], gpu)
            self.job(f"job{index}", **spec)
            job = self.d.job(f"job{index}")
            self.d.add_tasks(job, self.d.kinds["command"].plan(job, self.d.ctx))
            job = self.d.job(f"job{index}")
            view = next(iter(job.tasks.values()))
            task = view.task
            launch, _, _ = self.d.prepare(job, view, task, self.d.host("desktop"), -1, Recorder())
            lane = "5090" if gpu is True else gpu
            self.assertEqual(launch["env"]["MESA_VK_DEVICE_SELECT"], GPU_DEVICES[lane])
            self.assertEqual(task.gpu, gpu)
            self.assertEqual(bool(launch["gpu_watch_unit"]), gpu == "5080")

    def launch_env(self, name, **spec):
        spec = dict(kind="command", argv=["true"], **spec)
        apply_spec(spec, self.d.ctx)
        self.job(name, **spec)
        job = self.d.job(name)
        self.d.add_tasks(job, self.d.kinds["command"].plan(job, self.d.ctx))
        job = self.d.job(name)
        view = next(iter(job.tasks.values()))
        launch, _, _ = self.d.prepare(job, view, view.task, self.d.host("desktop"), -1, Recorder())
        return launch["env"]

    def test_gpu_water_opens_only_on_a_gpu_lane_and_names_the_lane_card(self):
        # GPU-WATER-DEFAULT: off a lane the kill switch is forced, even over the spec's own "on".
        for index, env in enumerate(({}, {"CUBARIUM_WATER_GPU": "on"})):
            got = self.launch_env(f"cpu{index}", env=env)
            self.assertEqual(got["CUBARIUM_WATER_GPU"], "off")
            self.assertNotIn("CUBARIUM_GPU", got)
        # Compute lanes always name their own card for the water's agent guard: a spec's name never wins.
        for index, gpu in enumerate((True, "5090")):
            got = self.launch_env(f"lane{index}", gpu=gpu, vram_gb=2)
            self.assertEqual(got["CUBARIUM_GPU"], "5090")
            self.assertNotEqual(got.get("CUBARIUM_WATER_GPU"), "off")
        got = self.launch_env("named", gpu="5090", vram_gb=2, env={"CUBARIUM_GPU": "RTX 5090"})
        self.assertEqual(got["CUBARIUM_GPU"], "5090")
        # The display card's lane keeps the water on the CPU unless the spec asks for it.
        got = self.launch_env("display", gpu="5080", vram_gb=2, env={"CUBARIUM_GPU": "5080"})
        self.assertEqual(got["CUBARIUM_WATER_GPU"], "off")
        got = self.launch_env("display-on", gpu="5080", vram_gb=2, env={"CUBARIUM_WATER_GPU": "on"})
        self.assertEqual(got["CUBARIUM_WATER_GPU"], "on")
        self.assertEqual(got["CUBARIUM_GPU"], "5080")

    def test_task_local_watcher_kills_its_own_unit_and_daemon_recovers_cause(self):
        self.running("display", "t", 1, gpu="5080", vram_gb=2)
        self.running("compute", "t", 1, gpu=True)
        lab = Path(self.d.lab_dir(self.row("display", "t")))
        lab.mkdir(parents=True)
        readings, calls = ["1536", "1535"], []
        stopped = Mock()
        stopped.is_set.return_value = False
        def run(argv, **kw):
            calls.append(argv)
            return subprocess.CompletedProcess(argv, 0, readings.pop(0) if argv[0] == "nvidia-smi" else "", "")
        with patch("labkit.taskwrap.subprocess.run", side_effect=run), \
                patch("labkit.taskwrap.time.monotonic", side_effect=[10, 10.25, 12]):
            taskwrap.watch_display_vram("u-display-t", lab, stopped)
        stopped.wait.assert_called_once_with(1.75)
        self.assertEqual(calls[-1], ["systemctl", "--user", "kill", "--kill-whom=all",
                                    "--signal=SIGKILL", "u-display-t.service"])
        self.assertIn("below 1.5 GiB", json.loads((lab / "gpu-failure.json").read_text())["reason"])
        self.assertFalse((lab / "rc.json").exists())
        self.d.poll_tasks(force=True)
        self.assertEqual(self.state("display", "t"), "pending")   # LAB-REQUEUE: requeued by itself
        self.assertIn("below 1.5 GiB", self.row("display", "t")["reason"])
        self.assertEqual(self.state("compute", "t"), "running")

    def test_invalid_declarations_and_cross_device_env_are_refused_even_on_revalidation(self):
        for vram in (None, 0, -1, float("nan"), float("inf"), True, "2"):
            with self.subTest(vram=vram), self.assertRaisesRegex(ValueError, "vram_gb"):
                apply_spec(dict(gpu="5080", vram_gb=vram, _gpu={}), self.d.ctx)
        for gpu, device in ((True, "10de:2c02!"), ("5090", "10de:2c02!"), ("5080", "10de:2b85!")):
            with self.subTest(gpu=gpu), self.assertRaisesRegex(ValueError, "conflicts"):
                Task("bad", ["true"], gpu=gpu, vram_gb=2, env={"MESA_VK_DEVICE_SELECT": device})
        with self.assertRaisesRegex(ValueError, "gpu must"):
            Task("bad", ["true"], gpu="typo")

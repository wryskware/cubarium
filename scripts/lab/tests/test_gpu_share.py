"""Shared 5090 admission and controls; isolated sqlite, fake probes and fake unit kills."""

import contextlib
import io
import json
import subprocess
from pathlib import Path
from unittest.mock import Mock, patch

import test_gpu_guard as guard
from labkit import cli, taskwrap
from labkit.core import Task
from labkit.gpuguard import GpuGuard, apply_spec
from labkit.transfer import Recorder


class SharedGpuTests(guard.GuardCase):
    def setUp(self):
        super().setUp()
        self.free_gb = 32
        self.probe_error = False
        self.probes = []
        probe = patch("labkit.gpuguard.subprocess.run", side_effect=self.probe)
        probe.start()
        self.addCleanup(probe.stop)
        self.freezer.python = "python3"

    def probe(self, argv, **kwargs):
        self.probes.append(argv)
        self.assertEqual(argv, ["nvidia-smi", "--query-gpu=memory.free", "-i", "0",
                                "--format=csv,noheader,nounits"])
        if self.probe_error:
            raise subprocess.TimeoutExpired(argv, 3)
        return subprocess.CompletedProcess(argv, 0, str(self.free_gb * 1024), "")

    def queued(self, job, shared=True, vram=4, submitted=2, **kwargs):
        # An exclusive task names the 5090: gpu = true asks for any card, and that shares (LAB-IDLE).
        return self.pending(job, "t", 1, preempt=False, l3=False, gpu=True if shared else "5090",
                            gpu_share=shared, vram_gb=vram, submitted=submitted, **kwargs)

    def args(self):
        return ["--state", str(self.paths.state), "--cache", str(self.paths.cache),
                "--runs", str(self.paths.runs), "--hosts", str(self.paths.hosts)]

    def test_two_shared_tasks_stack_and_reconstructed_usage_keeps_budgets(self):
        self.queued("first", submitted=1)
        self.queued("second", submitted=2)
        self.d.schedule()
        self.assertEqual([j for j, *_ in self.launched], ["first", "second"])
        self.d.gpu = GpuGuard(self.d, kernel=self.kernel)
        usage = self.d.usage()["desktop"]
        self.assertEqual(usage.threads, 2)
        self.assertEqual(usage.mem, 2)
        self.assertEqual(sum(t.vram_gb for t, _ in usage.gpu_tasks), 8)

    def test_exclusive_waits_for_both_then_blocks_later_shared_tasks(self):
        self.queued("first", submitted=1)
        self.queued("second", submitted=2)
        self.queued("timing", shared=False, submitted=3)
        self.queued("later", submitted=4)
        self.d.schedule()
        self.assertEqual([j for j, *_ in self.launched], ["first", "second"])
        self.assertIn("earlier exclusive", self.row("later", "t")["reason"])
        self.end("first", "t")
        self.d.schedule()
        self.assertEqual(self.state("timing", "t"), "pending")
        self.assertEqual(self.state("later", "t"), "pending")
        self.end("second", "t")
        self.d.schedule()
        self.assertEqual(self.state("timing", "t"), "running")
        self.assertEqual(self.state("later", "t"), "pending")
        self.end("timing", "t")
        self.d.schedule()
        self.assertEqual(self.state("later", "t"), "running")

    def test_full_declared_vram_budget_refuses_third_even_before_allocation(self):
        self.free_gb = 12
        for index in range(3):
            self.queued(f"job{index}", vram=4, submitted=index)
        self.pending("cpu", "t", 1, preempt=False, l3=False, submitted=4)
        self.d.schedule()
        self.assertEqual([j for j, *_ in self.launched], ["job0", "job1", "cpu"])
        self.assertIn("12 GiB budget + 3 GiB reserve", self.row("job2", "t")["reason"])
        self.free_gb = 15  # exact boundary admits
        self.d.schedule()
        self.assertEqual(self.state("job2", "t"), "running")

    def test_count_knob_includes_paused_and_frozen_claims(self):
        self.d.host("desktop").gpu_share_max = 2
        self.running("first", "t", 1, gpu=True, gpu_share=True, vram_gb=2)
        self.running("second", "t", 1, gpu=True, gpu_share=True, vram_gb=2)
        self.d.pause_control("pause", "first/t")
        self.queued("third")
        self.d.schedule()
        self.assertEqual(self.state("third", "t"), "pending")
        self.assertIn("count limit", self.row("third", "t")["reason"])
        self.assertEqual(len(self.d.usage()["desktop"].gpu_tasks), 2)

    def test_old_persisted_specs_stay_exclusive(self):
        self.queued("old", shared=False, submitted=1)
        row = self.row("old", "t")
        spec = json.loads(row["spec"])
        spec.pop("gpu_share")
        spec.pop("vram_gb")
        self.d.store.update("tasks", dict(job="old", name="t"), spec=json.dumps(spec))
        self.queued("new", submitted=2)
        self.d.schedule()
        self.assertFalse(Task.from_dict(spec).gpu_share)
        self.assertEqual([j for j, *_ in self.launched], ["old"])
        self.assertEqual(self.state("new", "t"), "pending")

    def test_sharing_declarations_require_compute_lane_and_finite_peak(self):
        for vram in (None, 0, -1, True, "4", float("inf"), float("nan")):
            with self.subTest(vram=vram), self.assertRaisesRegex(ValueError, "vram_gb"):
                apply_spec(dict(gpu=True, gpu_share=True, vram_gb=vram, _gpu={}), self.d.ctx)
        for gpu in (False, None):
            with self.subTest(gpu=gpu), self.assertRaisesRegex(ValueError, "gpu_share"):
                Task("bad", ["true"], gpu=gpu, gpu_share=True, vram_gb=2)
        # The 5080 shares while Wrysk is away (gpuguard DESKTOP_IDLE, 2026-12-13), so a shared 5080 task is valid.
        self.assertTrue(Task("ok", ["true"], gpu="5080", gpu_share=True, vram_gb=2).gpu_share)
        with self.assertRaisesRegex(ValueError, "gpu_share"):
            Task("bad", ["true"], gpu=True, gpu_share="yes", vram_gb=2)

    def test_shared_task_plan_and_launch_spec_enable_compute_watchdog(self):
        spec = dict(kind="command", argv=["true"], gpu="5090", gpu_share=True, vram_gb=4)
        apply_spec(spec, self.d.ctx)
        self.job("plan", **spec)
        job = self.d.job("plan")
        self.d.add_tasks(job, self.d.kinds["command"].plan(job, self.d.ctx))
        job = self.d.job("plan")
        view = job.tasks["run"]
        launch, _, _ = self.d.prepare(job, view, view.task, self.d.host("desktop"), -1, Recorder())
        self.assertTrue(view.task.gpu_share)
        self.assertTrue(launch["gpu_watch_unit"])
        self.assertEqual(launch["gpu_watch_lane"], "5090")

    def test_shared_watchdog_probe_failure_kills_only_labd_units(self):
        self.running("first", "t", 1, gpu=True, gpu_share=True, vram_gb=2)
        self.running("second", "t", 1, gpu=True, gpu_share=True, vram_gb=2)
        self.running("cpu", "t", 1)
        self.probe_error = True
        self.d.gpu.tick()
        self.assertEqual(self.kills(), [("kill", ["u-first-t", "u-second-t"], 10.0)])
        self.assertEqual(self.state("cpu", "t"), "running")
        self.assertIn("5090 VRAM watchdog", self.row("first", "t")["reason"])

    def test_task_local_compute_watcher_and_restart_failure_recovery(self):
        self.running("first", "t", 1, gpu=True, gpu_share=True, vram_gb=2)
        lab = Path(self.d.lab_dir(self.row("first", "t")))
        lab.mkdir(parents=True)
        stopped = Mock()
        stopped.is_set.return_value = False
        calls = []
        def run(argv, **kwargs):
            calls.append(argv)
            return subprocess.CompletedProcess(argv, 0, "1024" if argv[0] == "nvidia-smi" else "", "")
        with patch("labkit.taskwrap.subprocess.run", side_effect=run):
            taskwrap.watch_display_vram("u-first-t", lab, stopped, "5090")
        self.assertEqual(calls[0][2:4], ["-i", "0"])
        self.assertEqual(calls[-1][-1], "u-first-t.service")
        self.d.gpu = GpuGuard(self.d, kernel=self.kernel)
        self.d.poll_tasks(force=True)
        self.assertEqual(self.state("first", "t"), "pending")   # LAB-REQUEUE: requeued by itself
        self.assertIn("5090 VRAM watchdog", self.row("first", "t")["reason"])

    def test_xid_is_noted_on_the_compute_lane_and_shared_tasks_run_on(self):
        self.running("first", "t", 1, gpu=True, gpu_share=True, vram_gb=2)
        self.running("second", "t", 1, gpu=True, gpu_share=True, vram_gb=2)
        self.kernel.lines = [guard.XID_LINE]
        self.d.gpu.tick()
        self.assertEqual(self.state("first", "t"), "running")
        self.assertEqual(self.state("second", "t"), "running")
        self.assertEqual(self.d.gpu.noted_lanes(), {"desktop"})
        self.d.gpu = GpuGuard(self.d, kernel=self.kernel)
        self.queued("next")
        self.d.schedule()
        self.assertNotIn("lab gpu resume", self.row("next", "t")["reason"] or "")

    def test_status_labels_each_shared_task_and_held_vram_budget(self):
        self.running("first", "t", 1, gpu=True, gpu_share=True, vram_gb=4)
        self.running("second", "t", 1, gpu=True, gpu_share=True, vram_gb=6)
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(cli.main(self.args() + ["status"]), 0)
        self.assertIn("first/t (shared 4 GiB)", out.getvalue())
        self.assertIn("second/t (shared 6 GiB)", out.getvalue())
        self.assertIn("VRAM budget 10 GiB + 3 GiB reserve", out.getvalue())

    def test_share_control_changes_pending_only_and_future_defaults(self):
        self.running("job", "running", 1, gpu=True, spec=dict(gpu=True))
        self.pending("job", "pending", 1, gpu=True, preempt=False, l3=False)
        self.pending("job", "cpu", 1, preempt=False, l3=False)
        before = self.row("job", "running")["spec"]
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(cli.main(self.args() + ["share", "job", "--vram", "5"]), 0)
        self.assertFalse(json.loads(self.row("job", "pending")["spec"])["gpu_share"])
        self.d.controls()
        spec = json.loads(self.row("job", "pending")["spec"])
        self.assertTrue(spec["gpu_share"])
        self.assertEqual(spec["vram_gb"], 5)
        self.assertEqual(self.row("job", "running")["spec"], before)
        self.assertFalse(json.loads(self.row("job", "cpu")["spec"])["gpu_share"])
        self.assertTrue(self.d.job("job").spec["gpu_share"])
        self.assertTrue(self.events("gpu-sharing-changed"))

    def test_share_control_refuses_invalid_peaks_and_staged_tasks_without_partial_update(self):
        self.queued("job", shared=False)
        before = self.row("job", "t")["spec"]
        self.d.staging[("job", "t")] = object()
        with self.assertRaisesRegex(ValueError, "already launching"):
            self.d.share_job("job", 4)
        self.assertEqual(self.row("job", "t")["spec"], before)
        self.assertNotIn("gpu_share", self.d.job("job").spec)
        self.d.staging.clear()
        for vram in (0, float("inf")):
            with contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(cli.main(self.args() + ["share", "job", "--vram", str(vram)]), 1)
        self.assertEqual(list((self.paths.state / "control").glob("*.json")), [])

"""CPU prebuild -> normal GPU admission; isolated sqlite and fake launchers/probes only."""

import contextlib
import io
from dataclasses import replace
from unittest.mock import Mock

import test_gpu_guard as guard
from labkit import cli, toolchain
from labkit.core import SpecError
from labkit.daemon import Daemon
from labkit.transfer import Recorder


class GpuPrebuildTests(guard.GuardCase):
    def setUp(self):
        super().setUp()
        self.free_gb = 12
        self.d.gpu.free_vram = lambda lane="5090": self.free_gb
        self.freezer.python = "python3"

    def phased(self, job="build", **extra):
        spec = dict(kind="command", argv=["true"], prebuild=["cargo", "test", "-p", "cubarium-gpu", "--no-run"],
                    gpu="5090", gpu_share=True, vram_gb=4, threads=2, mem_gb=2,
                    cwd=str(self.root), timeout_h=1, est_h=0.1)
        spec.update(extra)
        spec = self.d.kinds["command"].validate(spec, self.d.ctx)
        self.job(job, **spec)
        self.d.add_tasks(self.d.job(job), self.d.kinds["command"].plan(self.d.job(job), self.d.ctx))
        return spec

    def gpu_task(self, job="other", **extra):
        return self.pending(job, "t", 1, jp=0, preempt=False, l3=False, gpu=True,
                            gpu_share=True, vram_gb=4, **extra)

    def finish_build(self, job="build", rc=0):
        self.d.task_ended(self.row(job, "run-prebuild"), dict(rc=rc, ended=self.now[0] + 1))

    def gpu_status(self):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            cli.main(["--state", str(self.paths.state), "--cache", str(self.paths.cache),
                      "--runs", str(self.paths.runs), "--hosts", str(self.paths.hosts), "gpu", "status"])
        return out.getvalue()

    def test_build_has_no_vram_or_watchdog_and_does_not_block_gpu(self):
        self.free_gb = 7  # exactly one GPU budget fits, even while the build runs
        self.phased()
        self.gpu_task()
        self.d.schedule()
        self.assertEqual([(j, t) for j, t, *_ in self.launched], [("build", "run-prebuild"), ("other", "t")])
        usage = self.d.usage()["desktop"]
        self.assertEqual(usage.threads, 3)
        self.assertEqual(usage.mem, 3)
        self.assertEqual([t.vram_gb for t, _ in usage.gpu_tasks], [4])
        self.assertIn("prebuild phase", self.row("build", "run")["reason"])
        self.assertIn("prebuild running; no GPU reservation", self.gpu_status())
        job = self.d.job("build")
        view = job.tasks["run-prebuild"]
        launch, _, _ = self.d.prepare(job, view, view.task, self.d.host("desktop"), -1, Recorder())
        self.assertIsNone(launch["gpu_watch_unit"])
        self.assertNotIn("MESA_VK_DEVICE_SELECT", launch["env"])

    def test_gpu_fault_leaves_cpu_build_running_but_holds_its_gpu_phase(self):
        self.running("busy", "t", 1, gpu=True)
        self.phased()
        self.d.schedule()
        self.assertEqual(self.state("build", "run-prebuild"), "running")
        self.kernel.lines = [guard.XID_LINE]
        self.d.gpu.tick()
        self.assertEqual(self.state("busy", "t"), "failed")
        self.assertEqual(self.state("build", "run-prebuild"), "running")
        self.finish_build()
        self.d.schedule()
        self.assertIn("GPU phase: GPU lane held", self.row("build", "run")["reason"])

    def test_build_chooses_gpu_capable_host_and_run_stays_on_build_host(self):
        desktop = self.d.host("desktop")
        self.d.inv.hosts["cpu"] = replace(desktop, name="cpu", cpus=32, gpus=0)
        self.d.inv.hosts["spare"] = replace(desktop, name="spare", cpus=16)
        self.phased()
        self.d.schedule()
        self.assertEqual(self.row("build", "run-prebuild")["host"], "spare")
        self.finish_build()
        self.d.host("desktop").cpus = 64  # now much emptier, but lacks this build's products
        self.d.schedule()
        self.assertEqual(self.row("build", "run")["host"], "spare")

    def test_gpu_phase_waits_without_resources_then_uses_existing_peak_budget(self):
        self.phased()
        self.d.schedule()
        self.finish_build()
        self.free_gb = 6  # needs 4 + 3; the completed build owns no resources
        self.gpu_task()
        self.d.schedule()
        self.assertEqual(self.state("build", "run"), "pending")
        self.assertIn("GPU phase: waiting for 5090 VRAM", self.row("build", "run")["reason"])
        usage = self.d.usage()["desktop"]
        self.assertEqual((usage.threads, usage.mem, usage.gpu), (0, 0, 0))
        self.pending("cpu", "t", 8, preempt=False, l3=False)
        self.d.schedule()
        self.assertEqual(self.state("cpu", "t"), "running")
        self.end("cpu", "t")
        self.free_gb = 7  # exact one-task boundary; another declared peak must wait
        self.d.schedule()
        self.assertEqual(self.state("build", "run"), "running")
        self.assertEqual(self.state("other", "t"), "pending")
        self.assertIn("8 GiB budget + 3 GiB reserve", self.row("other", "t")["reason"])
        self.assertEqual(sum(t.vram_gb for t, _ in self.d.usage()["desktop"].gpu_tasks), 4)
        self.assertIn("GPU phase running", self.gpu_status())

    def test_exclusive_and_shared_count_rules_also_apply_after_build(self):
        self.phased()
        self.d.schedule()
        self.finish_build()
        self.running("exclusive", "t", 1, gpu=True)
        self.d.schedule()
        self.assertEqual(self.state("build", "run"), "pending")
        self.end("exclusive", "t")
        self.d.host("desktop").gpu_share_max = 1
        self.running("shared", "t", 1, gpu=True, gpu_share=True, vram_gb=1)
        self.d.schedule()
        self.assertIn("count limit", self.row("build", "run")["reason"])
        self.end("shared", "t")
        self.d.schedule()
        self.assertEqual(self.state("build", "run"), "running")

    def test_no_prebuild_keeps_single_task_and_reserves_gpu_from_launch(self):
        spec = dict(kind="command", argv=["true"], gpu=True, gpu_share=True, vram_gb=4)
        self.job("legacy", **spec)
        tasks = self.d.kinds["command"].plan(self.d.job("legacy"), self.d.ctx)
        self.assertEqual(len(tasks), 1)
        self.assertEqual(tasks[0].meta.get("prebuild"), None)
        self.d.add_tasks(self.d.job("legacy"), tasks)
        self.d.schedule()
        self.assertEqual([t.vram_gb for t, _ in self.d.usage()["desktop"].gpu_tasks], [4])

    def test_cancel_build_stops_unit_and_skips_gpu_without_leaking_resources(self):
        self.phased()
        self.d.schedule()
        self.d.cancel("build")
        self.assertIn(("stop", ["u-build-run-prebuild"]), self.freezer.calls)
        self.assertEqual(self.state("build", "run-prebuild"), "cancelled")
        self.assertEqual(self.state("build", "run"), "skipped")
        self.assertEqual(self.d.usage()["desktop"].threads, 0)
        self.assertEqual(self.d.usage()["desktop"].gpu, 0)
        self.d.schedule()
        self.assertEqual(len(self.launched), 1)

    def test_cancel_gpu_wait_has_no_unit_or_reservation_to_clean_up(self):
        self.phased()
        self.d.schedule()
        self.finish_build()
        self.free_gb = 6
        self.d.schedule()
        self.assertIn("GPU phase pending", self.gpu_status())
        before = list(self.freezer.calls)
        self.d.cancel("build")
        self.assertEqual(self.freezer.calls, before)
        self.assertEqual(self.state("build", "run"), "skipped")
        self.assertEqual(self.d.usage()["desktop"].gpu, 0)
        self.free_gb = 12
        self.d.schedule()
        self.assertEqual(len(self.launched), 1)

    def test_pause_build_releases_threads_and_job_pause_holds_gpu_wait(self):
        self.phased()
        self.d.schedule()
        self.d.pause_control("pause", "build")
        self.assertEqual(self.d.usage()["desktop"].threads, 0)
        self.assertEqual(self.d.usage()["desktop"].gpu, 0)
        self.d.pause_control("resume", "build")
        self.assertEqual(self.d.usage()["desktop"].threads, 2)
        self.finish_build()
        self.d.pause_control("pause", "build")
        self.d.schedule()
        self.assertEqual(self.state("build", "run"), "pending")
        self.assertIn("paused", self.row("build", "run")["reason"])
        self.d.pause_control("resume", "build")
        self.d.schedule()
        self.assertEqual(self.state("build", "run"), "running")

    def test_reconstructed_daemon_polls_build_result_without_repeating_build(self):
        self.phased()
        self.d.schedule()
        self.d = self.make_daemon()
        self.freezer.poll = lambda entries: {u: (dict(rc=0, ended=self.now[0] + 1), False) for u, _ in entries}
        self.d.poll_tasks(force=True)
        self.assertEqual(self.state("build", "run-prebuild"), "done")
        self.d.gpu.free_vram = lambda lane="5090": 6
        self.d.schedule()
        self.assertEqual(self.state("build", "run"), "pending")
        self.d = self.make_daemon()
        self.d.gpu.free_vram = lambda lane="5090": 12
        self.d.schedule()
        self.assertEqual([(j, t) for j, t, *_ in self.launched], [("build", "run-prebuild"), ("build", "run")])

    def test_build_failure_aborts_run_and_lost_build_uses_existing_retry(self):
        self.phased(retries=1)
        self.d.schedule()
        self.d.task_lost(self.row("build", "run-prebuild"), "fake host loss")
        self.assertEqual(self.state("build", "run-prebuild"), "pending")
        self.d.schedule()
        self.finish_build(rc=1)
        self.assertEqual(self.state("build", "run"), "skipped")
        self.assertEqual(self.d.usage()["desktop"].gpu, 0)

    def test_uncertain_build_start_reconciles_as_cpu_phase(self):
        self.phased()
        self.d.schedule()
        self.d.store.update("tasks", dict(job="build", name="run-prebuild"), state="pending",
                            reason="start uncertain: fake transport timeout")
        self.d.schedule()
        self.assertTrue(self.row("build", "run-prebuild")["reason"].startswith("start uncertain:"))
        self.d.reconcile_start(self.row("build", "run-prebuild"), None, True)
        self.assertIn("CPU only; no GPU reservation", self.row("build", "run-prebuild")["reason"])
        self.assertEqual(self.d.usage()["desktop"].gpu, 0)

    def test_build_timeout_aborts_gpu_phase_using_existing_quick_timeout(self):
        self.phased(quick=True, timeout_h=0.01)
        self.d.schedule()
        self.now[0] += 37
        self.d.quick_timeouts()
        self.assertEqual(self.state("build", "run-prebuild"), "failed")
        self.assertEqual(self.state("build", "run"), "skipped")
        self.assertEqual(self.d.usage()["desktop"].threads, 0)

    def test_real_start_path_labels_phases_and_enables_watchdog_only_for_gpu(self):
        self.phased()
        self.freezer.start = Mock()
        self.d.launch = Daemon.launch.__get__(self.d)
        self.d.transports["desktop"] = Recorder()
        self.d.schedule()
        self.assertIn("CPU only; no GPU reservation", self.row("build", "run-prebuild")["reason"])
        self.finish_build()
        self.d.schedule()
        self.assertEqual(self.row("build", "run")["reason"], "GPU phase: running")
        job = self.d.job("build")
        view = job.tasks["run"]
        launch, _, _ = self.d.prepare(job, view, view.task, self.d.host("desktop"), -1, Recorder())
        self.assertTrue(launch["gpu_watch_unit"])
        self.assertEqual(launch["gpu_watch_lane"], "5090")
        self.kernel.lines = [guard.XID_LINE]
        self.d.gpu.tick()
        self.assertEqual(self.state("build", "run"), "failed")

    def test_prebuild_validation(self):
        command = self.d.kinds["command"]
        for value in (None, [], "cargo build", ["cargo", 4], {}):
            with self.subTest(value=value), self.assertRaisesRegex(SpecError, "prebuild"):
                command.validate(dict(argv=["true"], prebuild=value, gpu=True), self.d.ctx)
        with self.assertRaisesRegex(SpecError, "explicit gpu"):
            command.validate(dict(argv=["true"], prebuild=["true"]), self.d.ctx)
        with self.assertRaisesRegex(SpecError, "windowed"):
            command.validate(dict(argv=["true"], gpu=True, prebuild=["x", "--gpu-target", "window"]), self.d.ctx)

    def test_phases_share_cwd_but_have_separate_outputs_and_result_paths(self):
        self.phased(cwd="{out}/workspace", done_marker="DONE", fail_marker="FAILED", produces={"x": "binary"})
        job = self.d.job("build")
        build, run = job.tasks["run-prebuild"], job.tasks["run"]
        launches = [self.d.prepare(job, v, v.task, self.d.host("desktop"), -1, Recorder())[0] for v in (build, run)]
        self.assertEqual(launches[0]["cwd"], launches[1]["cwd"])
        self.assertNotEqual(launches[0]["lab_dir"], launches[1]["lab_dir"])
        self.assertNotEqual(launches[0]["stdout"], launches[1]["stdout"])
        self.assertIsNone(build.task.done_marker)
        self.assertIsNone(build.task.fail_marker)
        self.assertEqual(build.task.produces, {})
        self.assertEqual((build.task.timeout_h, run.task.timeout_h), (1, 1))

    def test_remote_default_cwd_is_shared_without_sharing_result_directories(self):
        # The cargo prebuild needs labd's rust there (labkit/toolchain.py): the probe found it.
        remote = replace(self.d.host("desktop"), name="remote", kind="ssh", gpu_lanes=["3070"],
                         root=str(self.root / "remote"), probed_tools=[toolchain.rust_tool()])
        self.d.inv.hosts["remote"] = remote
        self.d.launchers["remote"] = self.freezer
        self.phased(hosts=["remote"], cwd=None, gpu="3070")
        job = self.d.job("build")
        build, run = job.tasks["run-prebuild"], job.tasks["run"]
        launches = [self.d.prepare(job, v, v.task, remote, -1, Recorder())[0] for v in (build, run)]
        self.assertEqual(launches[0]["cwd"], launches[1]["cwd"])
        self.assertNotEqual(launches[0]["lab_dir"], launches[1]["lab_dir"])

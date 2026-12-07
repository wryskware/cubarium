"""Shared work -> exclusive measurement; fake units/probes, isolated sqlite, no live labd."""

import contextlib
import io
import json
import os
from pathlib import Path
import subprocess
import unittest
from unittest.mock import Mock, patch

import test_gpu_guard as guard
from labkit import cli
from labkit.core import SpecError, Task
from labkit.daemon import Daemon
from labkit.gpuguard import IDLE_KEY, GpuGuard, pmon_holder, pmon_sm, process_members
from labkit.top import Dashboard
from labkit.transfer import Recorder


class TimingTests(guard.GuardCase):
    def setUp(self):
        super().setUp()
        self.d.gpu.free_vram = lambda lane="5090": 32
        self.freezer.python = "python3"

    def phased(self, **extra):
        spec = dict(kind="command", argv=["prepare", "{out}"], timing=["measure", "{out}"],
                    gpu="5090", vram_gb=2, threads=2, mem_gb=2, cwd=str(self.root))
        spec.update(extra)
        spec = self.d.kinds["command"].validate(spec, self.d.ctx)
        self.job("phased", **spec)
        self.d.add_tasks(self.d.job("phased"), self.d.kinds["command"].plan(self.d.job("phased"), self.d.ctx))
        return spec

    def finish(self, name, rc=0):
        self.d.task_ended(self.row("phased", name), dict(rc=rc, ended=self.now[0]))

    def peer(self, name, shared=True, submitted=2):
        self.pending(name, "t", 1, jp=0, preempt=False, l3=False, gpu=True,
                     gpu_share=shared, vram_gb=2, submitted=submitted)

    def output(self, *argv):
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            cli.main(["--state", str(self.paths.state), "--hosts", str(self.paths.hosts), *argv])
        return output.getvalue()

    def test_phase_order_same_output_final_marker_and_artifacts(self):
        self.phased(prebuild=["compile"], done_marker="DONE", produces={"fixture": "result"})
        job = self.d.job("phased")
        self.assertEqual(list(job.tasks), ["run-prebuild", "run", "run-timing"])
        self.assertFalse(job.tasks["run-prebuild"].task.gpu)
        self.assertTrue(job.tasks["run"].task.gpu_share)
        self.assertFalse(job.tasks["run-timing"].task.gpu_share)
        self.assertEqual(job.tasks["run"].out, job.tasks["run-timing"].out)
        self.assertIsNone(job.tasks["run"].task.done_marker)
        self.assertFalse(job.tasks["run"].task.produces)
        launches = []
        for name in ("run-prebuild", "run", "run-timing"):
            self.d.schedule()
            self.assertEqual(self.launched[-1][1], name)
            job = self.d.job("phased")
            view = job.tasks[name]
            launch, start, _ = self.d.prepare(job, view, view.task, self.d.host("desktop"), -1, Recorder())
            launches.append((launch, start))
            if name == "run-timing":
                (view.out / "DONE").touch()
                (view.out / "result").write_text("ready")
                self.d.register_artifact = Mock()
            self.finish(name)
            self.assertEqual(self.state("phased", name), "done")
        self.assertEqual(launches[1][0]["argv"][1], launches[2][0]["argv"][1])
        self.assertEqual(launches[1][0]["cwd"], launches[2][0]["cwd"])
        self.assertNotEqual(launches[1][1]["lab"], launches[2][1]["lab"])
        self.d.register_artifact.assert_called_once_with("fixture", job.tasks["run"].out / "result", "phased")

    def test_shared_work_drains_peers_then_timing_blocks_later_shared(self):
        self.phased(gpu_share=True)
        self.peer("peer")
        self.d.schedule()
        self.assertEqual([j for j, *_ in self.launched], ["phased", "peer"])
        self.finish("run")
        self.peer("later", submitted=3)
        self.d.schedule()
        self.assertEqual(self.state("phased", "run-timing"), "pending")
        self.assertIn("timing phase", self.row("phased", "run-timing")["reason"])
        self.assertEqual(self.state("later", "t"), "pending")
        self.assertEqual(len(self.d.usage()["desktop"].gpu_tasks), 1)
        self.end("peer", "t")
        self.d.schedule()
        self.assertEqual(self.state("phased", "run-timing"), "running")
        self.assertEqual(self.state("later", "t"), "pending")
        self.assertEqual(self.row("phased", "run")["host"], self.row("phased", "run-timing")["host"])
        self.finish("run-timing")
        self.d.schedule()
        self.assertEqual(self.state("later", "t"), "running")

    def test_timing_cap_stops_only_timing_with_clear_reason(self):
        self.phased(timing_max_min=1)
        self.d.schedule()
        self.now[0] += 120  # work is not subject to the timing cap
        self.d.quick_timeouts()
        self.assertEqual(self.state("phased", "run"), "running")
        self.finish("run")
        self.d.schedule()
        self.now[0] += 61
        self.d.quick_timeouts()
        self.assertEqual(self.state("phased", "run-timing"), "failed")
        self.assertIn(("stop", ["u-phased-run-timing"]), self.freezer.calls)
        self.assertIn("timing phase exceeded its 1 min cap", self.row("phased", "run-timing")["reason"])
        self.assertEqual(self.d.usage()["desktop"].gpu, 0)

    def test_recovery_reattaches_timing_and_recovers_systemd_timeout(self):
        self.phased(timing_max_min=2)
        self.d.schedule()
        self.finish("run")
        self.d.schedule()
        self.d = self.make_daemon()
        self.d.poll_tasks(force=True)
        self.d.schedule()
        self.assertEqual(len(self.launched), 2)
        self.assertFalse(self.d.job("phased").tasks["run-timing"].task.gpu_share)
        self.d.pause_control("pause", "phased/run-timing")
        self.now[0] += 120
        self.freezer.poll = lambda entries: {unit: (dict(rc=-15, ended=self.now[0]), False) for unit, _ in entries}
        self.d.poll_tasks(force=True)
        self.assertIn("timing phase exceeded its 2 min cap", self.row("phased", "run-timing")["reason"])
        self.assertEqual(self.state("phased", "run"), "done")
        self.assertEqual(len(self.launched), 2)

    def test_restart_completed_timing_result_and_missing_marker(self):
        self.phased(done_marker="DONE")
        self.d.schedule()
        self.finish("run")  # the work phase does not require DONE
        self.d.schedule()
        self.d = self.make_daemon()
        self.freezer.poll = lambda entries: {unit: (dict(rc=0, ended=self.now[0]), False) for unit, _ in entries}
        self.d.poll_tasks(force=True)
        self.assertEqual(self.state("phased", "run-timing"), "failed")
        self.assertIn("no done marker DONE", self.row("phased", "run-timing")["reason"])

    def test_pause_resume_cancel_and_share_preserve_exclusive_phase(self):
        self.phased()
        self.d.schedule()
        self.finish("run")
        self.d.pause_control("pause", "phased")
        self.d.schedule()
        self.assertEqual(self.state("phased", "run-timing"), "pending")
        self.d.share_job("phased", 4)
        self.assertFalse(self.d.job("phased").tasks["run-timing"].task.gpu_share)
        self.d.pause_control("resume", "phased")
        self.d.schedule()
        self.d.pause_control("pause", "phased/run-timing")
        self.assertEqual(len(self.d.usage()["desktop"].gpu_tasks), 1)
        self.d.pause_control("resume", "phased/run-timing")
        self.d.cancel("phased")
        self.assertEqual(self.state("phased", "run-timing"), "cancelled")
        self.assertEqual(self.d.usage()["desktop"].gpu, 0)

    def test_status_top_and_real_start_show_exclusive_timing_cap(self):
        self.phased(timing_max_min=3)
        self.d.schedule()
        self.finish("run")
        self.d.launch = Daemon.launch.__get__(self.d)
        self.freezer.start = Mock()
        self.d.schedule()
        self.assertEqual(self.freezer.start.call_args.kwargs["timeout_h"], 3 / 60)
        self.assertIn("timing phase: exclusive GPU", self.row("phased", "run-timing")["reason"])
        self.assertIn("timing phase running; exclusive; 3 min cap", self.output("status"))
        dashboard = Dashboard(self.paths)
        self.addCleanup(dashboard.close)
        self.assertIn("timing phase running; exclusive; 3 min cap", "\n".join(dashboard.frame(160, self.now[0])))

    def test_no_timing_keeps_legacy_exclusive_task(self):
        # A task naming the 5090 keeps it alone (gpu = true asks for any card and shares: LAB-IDLE).
        spec = dict(kind="command", argv=["true"], gpu="5090")
        self.job("old", **spec)
        tasks = self.d.kinds["command"].plan(self.d.job("old"), self.d.ctx)
        self.assertEqual(len(tasks), 1)
        self.assertFalse(tasks[0].gpu_share)
        self.assertIsNone(tasks[0].timeout_h)
        self.d.add_tasks(self.d.job("old"), tasks)
        self.peer("peer")
        self.d.schedule()
        self.assertEqual([j for j, *_ in self.launched], ["old"])

    def test_validation_and_staged_timing_tokens(self):
        command = self.d.kinds["command"]
        for value in (None, [], "true", [1]):
            with self.subTest(timing=value), self.assertRaisesRegex(SpecError, "timing"):
                command.validate(dict(argv=["true"], timing=value, gpu=True, vram_gb=2), self.d.ctx)
        for limit in (0, -1, True, "1", float("inf"), float("nan")):
            with self.subTest(limit=limit), self.assertRaisesRegex(SpecError, "timing_max_min"):
                command.validate(dict(argv=["true"], timing=["true"], gpu=True, vram_gb=2,
                                      timing_max_min=limit), self.d.ctx)
        for gpu, vram in ((False, 2), ("5080", 2), ("3070", 2), (True, None)):
            with self.subTest(gpu=gpu, vram=vram), self.assertRaises(ValueError):
                command.validate(dict(argv=["true"], timing=["true"], gpu=gpu, vram_gb=vram), self.d.ctx)
        source = self.root / "measure.py"
        source.write_text("pass")
        spec = self.phased(timing=["python3", "measure.py"], files={"measure.py": "{job}/inputs/measure.py"},
                           _cwd=str(self.root))
        self.assertEqual(spec["timing"][1], str(source))


class IdleHolderTests(guard.GuardCase):
    def setUp(self):
        super().setUp()
        self.d.gpu.sample_holder = Mock(return_value=(4, 0.0))

    def queue(self, shared=True, gpu=True, **extra):
        self.pending("waiter", "t", 1, jp=0, preempt=False, l3=False, gpu=gpu,
                     gpu_share=shared, vram_gb=2, **extra)

    def window(self, count=21):
        for _ in range(count):
            self.d.gpu.idle_tick()
            self.now[0] += 30

    def test_low_sm_reason_for_shared_and_exclusive_waiters_and_status(self):
        # LAB-IDLE: an idle exclusive holder is no longer visibility only. After the window a shared
        # waiter starts beside it; a task that wants the card alone still waits and says why.
        self.running("holder", "t", 1, gpu="5090")
        self.queue()
        self.window(20)
        self.d.schedule()
        self.assertEqual(self.state("waiter", "t"), "pending")
        self.assertNotIn("GPU 4%", self.row("waiter", "t")["reason"])
        self.window(1)
        self.d.schedule()
        self.assertEqual(self.state("waiter", "t"), "running")
        self.pending("exclusive", "t", 1, jp=0, preempt=False, l3=False, gpu="5090")
        self.d.schedule()
        self.assertEqual(self.state("exclusive", "t"), "pending")
        self.assertIn("waiting behind exclusive holder/t (GPU 4% for 10 min", self.row("exclusive", "t")["reason"])
        output = io.StringIO()
        with contextlib.redirect_stdout(output), patch("labkit.cli.time.time", return_value=self.now[0]):
            cli.main(["--state", str(self.paths.state), "--hosts", str(self.paths.hosts), "status"])
        self.assertIn("waiting behind exclusive holder/t", output.getvalue())
        self.assertFalse(self.kills())
        self.assertEqual(self.state("holder", "t"), "running")

    def test_busy_unknown_and_sampling_gap_do_not_claim_idle(self):
        self.running("holder", "t", 1, gpu=True)
        self.queue()
        self.d.gpu.sample_holder.return_value = (10, 0.0)
        self.window()
        self.assertFalse(self.d.store.kv_get(IDLE_KEY, {}))
        self.d.gpu.sample_holder.side_effect = ValueError("unsupported")
        self.window(1)
        self.d.gpu.sample_holder.side_effect = None
        self.d.gpu.sample_holder.return_value = (0, 0.0)
        self.window(10)
        self.now[0] += 90
        self.window(12)
        self.assertFalse(self.d.store.kv_get(IDLE_KEY, {}))

    def test_only_ready_waiter_on_same_device_triggers_sampling(self):
        self.running("holder", "t", 1, gpu=True)
        self.queue(shared=False, gpu="5080")
        self.window(1)
        self.d.gpu.sample_holder.assert_not_called()
        self.d.store.update("tasks", dict(job="waiter", name="t"), state="done")
        self.pending("blocked", "t", 1, jp=0, preempt=False, l3=False, gpu=True, deps=["not-done"])
        self.window(1)
        self.d.gpu.sample_holder.assert_not_called()

    def test_completed_holder_and_restart_never_reuse_stale_attempt(self):
        self.running("holder", "t", 1, gpu=True)
        self.queue()
        self.window()
        self.assertTrue(self.d.store.kv_get(IDLE_KEY))
        self.end("holder", "t")
        self.assertIsNone(self.d.gpu.idle_reason(Task("probe", ["true"], gpu=True), self.d.host("desktop")))
        self.d.gpu = GpuGuard(self.d, kernel=self.kernel)
        self.d.gpu.idle_tick()
        self.assertFalse(self.d.store.kv_get(IDLE_KEY))

    def test_pmon_sums_only_task_tree_and_rejects_unknown_metrics(self):
        self.assertEqual(pmon_sm("# gpu pid type sm mem\n0 12 G 3 0\n0 13 C 5 0\n0 99 G 80 0", {12, 13}), 8)
        self.assertEqual(pmon_sm("0 - - - -", {12}), 0)
        # nvidia-smi pmon prints "-" for a process with a resident context and no work in the sample:
        # an idle holder, read as 0 % (LAB-IDLE; before, it made every sample of an idle holder unknown).
        self.assertEqual(pmon_sm("0 12 G - 0", {12}), 0)
        for sample in ("", "bad", "0 12 G nan 0"):
            with self.subTest(sample=sample), self.assertRaises(ValueError):
                pmon_sm(sample, {12})

    def test_bounded_probe_and_descendant_membership(self):
        proc = self.root / "proc"
        for pid, parent, session in ((12, 1, 12), (13, 12, 13), (14, 13, 14), (15, 1, 12), (99, 1, 99)):
            directory = proc / str(pid)
            directory.mkdir(parents=True)
            (directory / "stat").write_text(f"{pid} (worker (name)) S {parent} 0 {session} 0")
        self.assertEqual(process_members(12, proc), {12, 13, 14, 15})
        self.running("holder", "t", 1, gpu=True)
        lab = Path(self.d.lab_dir(self.row("holder", "t")))
        lab.mkdir(parents=True)
        (lab / "pid.json").write_text(json.dumps(dict(child=os.getpid())))
        with patch("labkit.gpuguard.subprocess.run", return_value=subprocess.CompletedProcess([], 0,
                f"0 {os.getpid()} C 7 0\n0 99 G 80 0", "")) as probe:
            self.assertEqual(GpuGuard.sample_holder(self.d.gpu, self.row("holder", "t"), "5090"), (7, 0.0))
        self.assertEqual(probe.call_args.kwargs["timeout"], 3)
        self.assertEqual(probe.call_args.args[0][-2:], ["-c", "1"])


if __name__ == "__main__":
    unittest.main()

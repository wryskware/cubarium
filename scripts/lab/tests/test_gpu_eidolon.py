"""3070 lane: isolated state, fake SSH/kernel/VRAM, no real GPU or remote processes."""

import contextlib
import io
import json
from pathlib import Path
import signal
import subprocess
from unittest.mock import Mock, patch

import test_gpu_guard as guard
from labkit import cli, taskwrap
from labkit.core import Task
from labkit.gpuguard import GpuGuard, SshJournalSource, apply_spec
from labkit.hosts import Host, Usage, could_ever_fit, gpu_waiting
from labkit.launch import LocalTransport, SetsidLauncher
from labkit.transfer import Recorder


class EidolonGpuTests(guard.GuardCase):
    def setUp(self):
        super().setUp()
        self.remote = Host("eidolon", kind="ssh", up=True, cpus=8, groups=[[0, 1, 2, 3]],
                           max_cpu_fraction=1, reserve_cpus=0, max_mem_gb=16,
                           gpu_lanes=["3070"], root=str(self.root / "far"))
        self.d.inv.hosts["eidolon"] = self.remote
        self.transport = Mock()
        self.transport.run.side_effect = self.remote_run
        self.d.transports["eidolon"] = self.transport
        self.remote_launcher = guard.FakeKiller()
        self.remote_launcher.name = "setsid"
        self.remote_launcher.python = "python3"
        self.d.launchers["eidolon"] = self.remote_launcher
        self.free = 8
        self.lines = []
        self.journal_error = self.vram_error = False
        self.paths.hosts.write_text(self.paths.hosts.read_text() +
                                   '\n[hosts.eidolon]\nkind="ssh"\ngpu_lanes=["3070"]\n')
        self.d.gpu.tick()

    def remote_run(self, script, **kwargs):
        self.assertLessEqual(kwargs["timeout"], 5)
        if script.startswith("nvidia-smi"):
            if self.vram_error:
                raise subprocess.TimeoutExpired("ssh", 5)
            self.assertIn("-i 0", script)
            return subprocess.CompletedProcess([], 0, str(self.free * 1024), "")
        self.assertIn("journalctl -k", script)
        if self.journal_error:
            return subprocess.CompletedProcess([], 1, "", "Permission denied")
        self.assertIn("--show-cursor", script)
        lines, self.lines = self.lines, []
        return subprocess.CompletedProcess([], 0, "\n".join(lines + ["-- cursor: test-cursor"]), "")

    def queued(self, job, budget=2, **kwargs):
        return self.pending(job, "t", 1, preempt=False, l3=False, gpu="3070", vram_gb=budget,
                            hosts=["eidolon"], **kwargs)

    def remote_running(self, job, **kwargs):
        self.running(job, "t", 1, gpu="3070", vram_gb=1, **kwargs)
        self.d.store.update("tasks", dict(job=job, name="t"), host="eidolon", launcher="setsid")

    def test_named_lane_requires_budget_and_always_shares(self):
        for budget in (None, 0, -1, True, "1", float("nan"), float("inf")):
            with self.subTest(budget=budget), self.assertRaisesRegex(ValueError, "vram_gb"):
                Task("bad", ["true"], gpu="3070", vram_gb=budget)
        spec = dict(gpu="3070", vram_gb=1)
        apply_spec(spec, self.d.ctx)
        self.assertTrue(spec["gpu_share"])
        task = Task("t", ["true"], gpu="3070", vram_gb=1, gpu_share=False)
        self.assertTrue(task.gpu_share)
        self.assertTrue(could_ever_fit(task, self.remote))
        self.assertFalse(could_ever_fit(Task("old", ["true"], gpu=True), self.remote))
        self.assertFalse(could_ever_fit(task, self.d.host("desktop")))
        with self.assertRaisesRegex(ValueError, "conflicts"):
            Task("bad", ["true"], gpu="3070", vram_gb=1,
                 env={"MESA_VK_DEVICE_SELECT": "10de:2b85!"})

    def test_budget_stacks_peaks_and_exact_reserve_boundary(self):
        for i in range(3):
            self.queued(f"gpu{i}", submitted=i)
        self.pending("cpu", "t", 1, preempt=False, l3=False, submitted=4)
        self.d.schedule()
        self.assertEqual([j for j, *_ in self.launched], ["gpu0", "gpu1", "cpu"])
        self.assertIn("6 GiB budget + 3 GiB reserve", self.row("gpu2", "t")["reason"])
        self.free = 9
        self.d.schedule()
        self.assertEqual(self.state("gpu2", "t"), "running")
        self.assertEqual(len(self.d.usage()["eidolon"].gpu_tasks), 3)
        self.assertFalse(self.freezer.calls)

    def test_count_limit_includes_frozen_claims(self):
        task = Task("t", ["true"], gpu="3070", vram_gb=1)
        usage = Usage()
        self.remote.gpu_share_max = 2
        usage.add(task, -1)
        usage.add(task, -1)
        # Releasing CPU for pause/freeze retains GPU occupancy, as for the desktop lanes.
        usage.release(task, -1)
        self.assertTrue(gpu_waiting(task, self.remote, usage))
        self.assertIn("count limit", self.d.gpu.admission(task, self.remote, usage))

    def test_unavailable_probes_close_admission_and_cpu_keeps_running(self):
        self.queued("gpu")
        self.pending("cpu", "t", 1, preempt=False, l3=False)
        self.vram_error = True
        self.d.schedule()
        self.assertEqual(self.state("gpu", "t"), "pending")
        self.assertIn("guard probes", self.row("gpu", "t")["reason"])
        self.assertEqual(self.state("cpu", "t"), "running")
        self.vram_error = False
        self.journal_error = True
        self.d.gpu.tick()
        self.d.schedule()
        self.assertIn("kernel journal unavailable", self.row("gpu", "t")["reason"])

    def test_xid_holds_remote_lane_and_survives_restart_without_touching_desktop(self):
        self.remote_running("remote")
        self.running("desktop", "t", 1, gpu=True)
        self.running("cpu", "t", 1)
        self.lines = [guard.XID_LINE]
        self.d.gpu.tick()
        self.assertEqual(self.state("remote", "t"), "failed")
        self.assertEqual(self.state("desktop", "t"), "running")
        self.assertEqual(self.state("cpu", "t"), "running")
        self.assertFalse(self.freezer.calls)
        self.assertEqual(self.remote_launcher.calls, [("kill", ["u-remote-t"], 10.0)])
        self.d.gpu = GpuGuard(self.d, kernel=self.kernel)
        self.queued("next")
        self.d.schedule()
        self.assertIn("lab gpu resume", self.row("next", "t")["reason"])
        self.assertEqual(self.d.store.kv_get("gpu-cursor:eidolon"), "test-cursor")
        self.d.gpu.resume("eidolon-3070")
        self.assertFalse(self.d.gpu.held("eidolon-3070"))

    def test_remote_daemon_watchdog_stops_only_its_lane(self):
        self.remote_running("remote")
        self.running("cpu", "t", 1)
        self.free = 1
        self.now[0] += 2
        self.d.gpu.tick()
        self.assertEqual(self.state("remote", "t"), "failed")
        self.assertIn("3070 VRAM watchdog", self.row("remote", "t")["reason"])
        self.assertEqual(self.state("cpu", "t"), "running")
        self.assertFalse(self.freezer.calls)

    def test_prepare_uses_remote_staging_selector_and_task_local_watchdog(self):
        config = self.root / "input.toml"
        config.write_text("seed=1\n")
        self.queued("plan", files={str(config): "{job}/inputs/input.toml"})
        job = self.d.job("plan")
        view = job.tasks["t"]
        recorder = Recorder()
        spec, _, _ = self.d.prepare(job, view, view.task, self.remote, -1, recorder)
        self.assertEqual(spec["env"]["MESA_VK_DEVICE_SELECT"], "10de:2484!")
        self.assertEqual(spec["gpu_watch_lane"], "3070")
        self.assertEqual(spec["gpu_watch_launcher"], "setsid")
        self.assertTrue(spec["gpu_watch_unit"])
        self.assertIn("input.toml", repr(recorder.ops))

    def test_remote_failure_from_launcher_is_recovered_after_restart(self):
        self.remote_running("remote")
        self.remote_launcher.poll = lambda entries: {
            unit: (dict(rc=1, gpu_failure="3070 VRAM watchdog: low free VRAM"), False)
            for unit, _ in entries}
        self.d.gpu = GpuGuard(self.d, kernel=self.kernel)
        self.d.poll_tasks(force=True)
        self.assertEqual(self.state("remote", "t"), "failed")
        self.assertIn("low free VRAM", self.row("remote", "t")["reason"])

    def test_status_names_remote_lane_and_budget(self):
        self.remote_running("remote")
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            cli.print_gpu_lanes(self.d.store, self.paths)
        self.assertIn("eidolon-3070: open", out.getvalue())
        self.assertIn("remote/t (shared 1 GiB)", out.getvalue())
        self.assertIn("ssh kernel watch: watching", out.getvalue())

    def test_setsid_watchdog_kills_only_owned_child_group_and_persists_failure(self):
        stopped = Mock()
        stopped.is_set.return_value = False
        with patch("labkit.taskwrap.subprocess.run", return_value=subprocess.CompletedProcess([], 0, "1024", "")), \
                patch("labkit.taskwrap.os.killpg") as kill:
            taskwrap.watch_display_vram("u", self.root, stopped, "3070", "setsid", 4242)
        kill.assert_called_once_with(4242, signal.SIGKILL)
        self.assertIn("3070 VRAM watchdog", json.loads((self.root / "gpu-failure.json").read_text())["reason"])

    def test_launcher_reads_durable_gpu_failure_before_missing_rc(self):
        lab = self.root / "lab"
        lab.mkdir()
        (lab / "gpu-failure.json").write_text(json.dumps(dict(reason="3070 VRAM watchdog: failed probe")))
        launcher = SetsidLauncher(LocalTransport())
        rc, alive = launcher.poll([("test-unit", str(lab))])["test-unit"]
        self.assertFalse(alive)
        self.assertIn("failed probe", rc["gpu_failure"])

    def test_remote_journal_cursor_is_reused_and_queries_are_bounded(self):
        source = SshJournalSource(self.transport, "persisted-cursor")
        source.open()
        self.lines = [guard.XID_LINE]
        self.assertEqual(source.read(), [guard.XID_LINE])
        script = self.transport.run.call_args.args[0]
        self.assertIn("--after-cursor persisted-cursor", script)
        self.assertIn("-n +256", script)
        self.assertEqual(source.cursor, "test-cursor")

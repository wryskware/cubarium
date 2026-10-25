"""Pause/resume (labd-owned and from outside), the GPU slot and GPU lane, and `files` on the
command kind.

Pause and GPU tests use test_preempt's fake host (8 CPUs, two 4-CPU L3 groups, usable 8) with a
fake freezer that also answers FreezerState, isolated sqlite state, never real systemd and never
the live daemon. The files test runs a real command on test_remote's localhost "far" host.
"""

import json
from pathlib import Path
import platform
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import test_lab  # noqa: E402
import test_preempt as base  # noqa: E402  (module import: its test classes are not collected twice)
from labkit.core import Context, SpecError, load_kinds  # noqa: E402
from labkit.preempt import frozen_info, paused_info  # noqa: E402


class FakeSystemd(base.FakeFreezer):
    """The fake freezer plus FreezerState; `outside` freezes or thaws a unit behind labd's back."""

    def freezer_states(self, entries):
        return {unit: ("frozen" if unit in self.frozen else "running", "active") for unit, _ in entries}

    def outside(self, unit, frozen):
        (self.frozen.add if frozen else self.frozen.discard)(unit)


class PauseCase(base.PreemptCase):
    def setUp(self):
        self.freezer = FakeSystemd()
        super().setUp()

    def paused(self):
        return sorted(f"{r['job']}/{r['name']}" for r in self.d.store.q("SELECT * FROM tasks WHERE state='running'")
                      if paused_info(r))

    def launched_names(self):
        return [(job, name) for job, name, _, _ in self.launched]


class PauseTests(PauseCase):
    def test_pause_frees_threads_for_other_work_and_keeps_memory(self):
        self.fill()                                   # 8/8 threads, 4 GB
        self.pending("cpu", "next", 2, jp=0, preempt=False, l3=False)
        self.d.schedule()
        self.assertEqual(self.launched, [])
        self.d.pause_control("pause", "bulk/g0t0")
        self.assertEqual(self.paused(), ["bulk/g0t0"])
        self.assertIn("u-bulk-g0t0", self.freezer.frozen)
        self.assertEqual(self.events("task-paused")[0]["by"], "lab pause")
        usage = self.d.usage()["desktop"]
        self.assertEqual((usage.threads, usage.mem), (6, 4.0))   # threads freed, memory still held
        self.d.schedule()
        self.assertEqual(self.launched_names(), [("cpu", "next")])
        # The thaw pass never resumes a paused task, even with room and no preemptor.
        self.end("cpu", "next")
        self.d.schedule()
        self.assertEqual(self.paused(), ["bulk/g0t0"])

    def test_resume_runs_at_once_and_charges_threads_even_when_oversubscribed(self):
        self.fill()
        self.d.pause_control("pause", "bulk/g0t0")
        self.pending("cpu", "next", 2, jp=0, preempt=False, l3=False)
        self.d.schedule()
        self.assertEqual(self.launched_names(), [("cpu", "next")])
        self.now[0] += 600
        self.d.pause_control("resume", "bulk/g0t0")
        self.assertEqual(self.paused(), [])
        self.assertNotIn("u-bulk-g0t0", self.freezer.frozen)
        self.assertEqual(self.d.usage()["desktop"].threads, 10)   # 10 on 8: counted, not hidden
        live = json.loads(self.row("bulk", "g0t0")["live"])
        self.assertEqual((live["frozen_s"], live["paused_s"]), (600, 600))
        self.assertEqual(live["since"], 10_600)                  # the stall timer skipped the pause
        # Nothing new starts until the load is back under the limit.
        self.pending("cpu", "more", 1, jp=0, preempt=False, l3=False)
        self.d.schedule()
        self.assertEqual(self.launched_names(), [("cpu", "next")])

    def test_job_pause_holds_pending_tasks_until_resume(self):
        self.running("study", "a", 2, group=0)
        self.pending("study", "b", 2, jp=0, preempt=False, l3=False)
        self.d.pause_control("pause", "study")
        self.d.schedule()
        self.assertEqual(self.paused(), ["study/a"])
        self.assertEqual(self.launched, [])
        self.assertIn("paused", self.row("study", "b")["reason"])
        self.d.pause_control("resume", "study")
        self.d.schedule()
        self.assertEqual(self.paused(), [])
        self.assertEqual(self.launched_names(), [("study", "b")])

    def test_refusals_reach_the_events_as_control_errors(self):
        self.running("study", "a", 2, group=0)
        self.pending("study", "b", 2, jp=0, preempt=False)
        with self.assertRaisesRegex(ValueError, "not running"):
            self.d.pause_control("pause", "study/b")
        with self.assertRaisesRegex(ValueError, "no job"):
            self.d.pause_control("pause", "nobody")
        # Through the control queue (what `lab pause` writes): a bad target is an event, not a crash.
        self.paths.ensure()
        (self.paths.state / "control" / "1-pause.json").write_text(json.dumps(dict(op="pause", target="study/zz")))
        self.d.controls()
        self.assertIn("no task", self.events("control-error")[0]["reason"])

    def test_pausing_a_preempted_task_keeps_it_frozen_after_the_preemptor_ends(self):
        self.fill()
        self.pending("short", "check", 2)
        self.d.schedule()
        victim = self.frozen()[0]
        job, name = victim.split("/")
        self.d.pause_control("pause", victim)
        self.assertEqual(frozen_info(self.row(job, name))["by"], ["short", "check"])
        self.end("short", "check")
        self.d.schedule()
        self.assertEqual(self.paused(), [victim])                # the thaw pass leaves it alone
        self.d.pause_control("resume", victim)
        self.assertEqual(self.frozen(), [])

    def test_a_paused_task_resumed_under_a_running_preemptor_returns_to_that_freeze(self):
        self.fill()
        self.pending("short", "check", 2)
        self.d.schedule()
        victim = self.frozen()[0]
        self.d.pause_control("pause", victim)
        self.d.pause_control("resume", victim)
        self.assertEqual((self.frozen(), self.paused()), ([victim], []))
        self.end("short", "check")
        self.d.schedule()
        self.assertEqual(self.frozen(), [])

    def test_paused_time_does_not_use_up_the_max_freeze(self):
        self.running("bulk", "a", 2, group=0)
        self.d.pause_control("pause", "bulk/a")
        self.now[0] += base.MAX_FREEZE_H * 3600 * 2
        self.d.schedule()                                        # no expiry thaw for a pause
        self.assertEqual(self.paused(), ["bulk/a"])
        self.d.pause_control("resume", "bulk/a")
        row = self.d.preempt.running("desktop")[0]
        task = base.Task.from_dict(json.loads(row["spec"]))
        self.assertIsNone(self.d.preempt.freezable(row, task, self.d.host("desktop"), self.now[0]))


class OutsideFreezeTests(PauseCase):
    def test_a_unit_frozen_from_outside_frees_its_threads_and_its_thaw_resumes(self):
        self.fill()
        self.pending("gpu", "still", 2, jp=9, preempt=False, l3=False)
        self.freezer.outside("u-bulk-g1t1", True)                # Wrysk: systemctl --user freeze
        self.d.watch_freezer(force=True)
        self.assertEqual(self.paused(), ["bulk/g1t1"])
        self.assertEqual(paused_info(self.row("bulk", "g1t1"))["by"], "external")
        self.d.schedule()
        self.assertEqual(self.launched_names(), [("gpu", "still")])
        self.now[0] += 120
        self.freezer.outside("u-bulk-g1t1", False)               # ... and systemctl --user thaw
        self.d.watch_freezer(force=True)
        self.assertEqual(self.paused(), [])
        self.assertEqual(json.loads(self.row("bulk", "g1t1")["live"])["paused_s"], 120)

    def test_restart_keeps_outside_freezes_paused_and_recorded_pauses_frozen(self):
        self.running("bulk", "a", 2, group=0)
        self.running("bulk", "b", 2, group=1)
        self.running("bulk", "c", 2, group=1)
        self.d.pause_control("pause", "bulk/b")
        self.freezer.outside("u-bulk-a", True)                   # frozen while labd was down
        self.freezer.calls.clear()
        self.d = self.make_daemon()
        self.d.watch_freezer(force=True)                         # Daemon.start's order
        self.d.preempt.reconcile()
        self.assertEqual(self.paused(), ["bulk/a", "bulk/b"])
        self.assertEqual(self.freezer.frozen, {"u-bulk-a", "u-bulk-b"})
        self.assertNotIn("u-bulk-a", dict(self.freezer.calls).get("thaw", []))


class PauseInterfaceTests(PauseCase):
    def test_lab_pause_and_resume_spool_controls_the_daemon_runs(self):
        self.running("bulk", "a", 2, group=0)
        with base.contextlib.redirect_stdout(base.io.StringIO()):
            self.assertEqual(base.cli.main(["--state", str(self.paths.state), "pause", "bulk/a"]), 0)
            self.assertEqual(base.cli.main(["--state", str(self.paths.state), "pause", "bulk/nope"]), 1)
        self.d.controls()
        self.assertEqual(self.paused(), ["bulk/a"])
        with base.contextlib.redirect_stdout(base.io.StringIO()):
            self.assertEqual(base.cli.main(["--state", str(self.paths.state), "resume", "bulk"]), 0)
        self.d.controls()
        self.assertEqual(self.paused(), [])

    def test_systemd_freezer_states_reads_freezer_and_active_state(self):
        class Transport:
            def run(self, script, timeout=60):
                self.script = script
                return base.subprocess.CompletedProcess([], 0, "u1 frozen active\nu2 running active\n"
                                                        "u3 running inactive\n", "")
        transport = Transport()
        states = base.SystemdLauncher(transport).freezer_states([("u1", "/x"), ("u2", "/y"), ("u3", "/z")])
        self.assertEqual(states, {"u1": ("frozen", "active"), "u2": ("running", "active")})
        self.assertNotIn(" freeze ", transport.script)            # read-only: never freezes or thaws
        self.assertNotIn(" thaw ", transport.script)


class GpuTests(PauseCase):
    def test_one_gpu_task_at_a_time_and_a_gpu_wait_reserves_no_cpus(self):
        self.running("gpu", "a", 2, gpu=True)
        self.pending("gpu2", "b", 2, jp=9, preempt=False, l3=False, gpu=True)
        self.pending("cpu", "c", 2, jp=0, preempt=False, l3=False, est_h=None)
        self.d.schedule()
        self.assertEqual(self.launched_names(), [("cpu", "c")])  # no reservation held for b
        self.assertIn("waiting for the GPU", self.row("gpu2", "b")["reason"])
        # A paused GPU task keeps its slot (its GPU memory is still in use).
        self.d.pause_control("pause", "gpu/a")
        self.d.schedule()
        self.assertEqual(self.launched_names(), [("cpu", "c")])
        self.end("gpu", "a")
        self.d.schedule()
        self.assertEqual(self.launched_names()[-1], ("gpu2", "b"))

    def test_small_gpu_task_passes_cpu_reservations_it_cannot_delay(self):
        for name in ("a", "b"):
            self.running("sim", name, 2)                         # 4/8, no est_h: reservations have no deadline
        self.pending("big", "run", 6, jp=5, preempt=False, l3=False)
        self.pending("cpu", "small", 2, jp=0, preempt=False, l3=False, est_h=0.1)
        self.pending("gpu", "still", 2, jp=0, preempt=False, l3=False, gpu=True)
        self.d.schedule()
        self.assertIn("(reserved)", self.row("big", "run")["reason"])
        self.assertEqual(self.launched_names(), [("gpu", "still")])   # the CPU backfill still waits
        # The reserved task fits beside the GPU task once the CPU work ends.
        self.end("sim", "a")
        self.end("sim", "b")
        self.d.schedule()
        self.assertEqual(self.launched_names()[1], ("big", "run"))

    def test_gpu_lane_refuses_when_it_would_delay_the_reserved_task(self):
        self.running("sim", "a", 2)
        self.pending("big", "run", 8, jp=5, preempt=False, l3=False)     # needs the whole host
        self.pending("gpu", "still", 2, jp=0, preempt=False, l3=False, gpu=True)
        self.d.schedule()
        self.assertEqual(self.launched, [])
        self.assertIn("(reserved)", self.row("gpu", "still")["reason"])

    def test_gpu_lane_is_only_for_small_gpu_tasks(self):
        for name in ("a", "b", "c"):
            self.running("sim", name, 2)                         # 6/8
        self.pending("big", "run", 4, jp=5, preempt=False, l3=False)
        self.pending("gpu", "still", 2, jp=0, preempt=False, l3=False, gpu=True)
        self.d.inv.lab["gpu_lane_max_threads"] = 1
        self.d.schedule()
        self.assertEqual(self.launched, [])
        self.d.inv.lab["gpu_lane_max_threads"] = 2
        self.d.schedule()
        self.assertEqual(self.launched_names(), [("gpu", "still")])


class CommandFilesTests(unittest.TestCase):
    def setUp(self):
        import tempfile
        self.temp = tempfile.TemporaryDirectory(prefix=".files-test-", dir=base.REPO)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        (self.root / "conf").mkdir()
        (self.root / "conf/main.toml").write_text('include = "extra.toml"\n')
        (self.root / "conf/extra.toml").write_text("x = 1\n")
        paths = base.Paths(self.root / "state", self.root / "cache", self.root / "runs", self.root / "hosts.toml")
        self.ctx = Context(paths)
        self.kind = load_kinds()["command"]

    def test_files_resolve_rewrite_argv_and_bring_toml_references(self):
        spec = dict(kind="command", _cwd=str(self.root), argv=["prog", "--config=conf/main.toml", "conf/main.toml"],
                    files={"conf/main.toml": "{job}/inputs/main.toml"})
        spec = self.kind.validate(spec, self.ctx)
        real = str((self.root / "conf/main.toml").resolve())
        self.assertEqual(spec["argv"], ["prog", f"--config={real}", real])
        self.assertEqual(spec["files"], {real: "{job}/inputs/main.toml",
                                         str((self.root / "conf/extra.toml").resolve()): "{job}/inputs/extra.toml"})
        listed = self.kind.validate(dict(kind="command", _cwd=str(self.root), argv=["cat", "conf/extra.toml"],
                                         files=["conf/extra.toml"]), self.ctx)
        self.assertEqual(list(listed["files"].values()), ["{job}/inputs/files/extra.toml"])
        task = self.kind.plan(type("J", (), dict(spec=spec))(), self.ctx)[0]
        self.assertEqual(task.files, spec["files"])

    def test_bad_files_are_refused(self):
        for files in ({"conf/missing.toml": "{job}/inputs/x"}, {"conf/main.toml": "/tmp/x"},
                      {"conf/main.toml": "{job}/../x"}, "conf/main.toml"):
            with self.subTest(files=files), self.assertRaises(SpecError):
                self.kind.validate(dict(kind="command", _cwd=str(self.root), argv=["true"], files=files), self.ctx)


class CommandFilesRemoteTests(test_lab.LabCase):
    def test_command_files_are_staged_on_a_remote_host(self):
        data = self.inventory()
        data["hosts"]["far"] = dict(kind="ssh", address="local", arch=platform.machine(), cpus=2,
                                    groups="auto", max_cpu_fraction=1.0, reserve_cpus=0, max_mem_gb=16,
                                    launcher="setsid", root=str(self.root / "far"), python=sys.executable,
                                    idle=True, external_load=False)
        daemon = self.daemon(data)
        (self.root / "data").mkdir()
        (self.root / "data/input.txt").write_text("staged input\n")
        job = self.submit(dict(kind="command", hosts=["far"], mem_gb=0.1,
                               argv=["sh", "-c", 'echo "$1"; cat "$1"', "sh", "data/input.txt"],
                               files={"data/input.txt": "{job}/inputs/input.txt"}))
        self.assertEqual(self.finished(daemon, job)[0], "done")
        out = (daemon.job(job).tasks["run"].out / "stdout.log").read_text().splitlines()
        self.assertEqual(out[1], "staged input")
        self.assertTrue(out[0].startswith(str(self.root / "far/jobs")), out[0])
        self.assertTrue(out[0].endswith("/inputs/input.txt"), out[0])


if __name__ == "__main__":
    unittest.main()

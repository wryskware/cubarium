"""LAB-REQUEUE, independent tests (Wrysk 2026-12-07: "when the VRAM watchdog kills a task, labd re-queues
it by itself, on any open card, for jobs that are not timings").

Expectations come from /build/scratch/LAB-REQUEUE/brief.md ("Decided by Wrysk", "Deliverable") and the
README paragraph "Requeue after a watchdog stop", not from the implementation or tests/test_lab_requeue.py:

- a `VRAM watchdog:` stop (the free-VRAM floor or "cannot sample free VRAM"; labd's own watchdog, or the
  task-local taskwrap watcher whose cause labd reads back) of a task outside a timing job puts it back to
  pending and its job runs on; `gpu-task-stopped` is still emitted, then `requeued` with the attempt;
- it may then run on any open card, never back on the lane that killed it while that lane is short;
- a timing job (README: "a timing job (`timing`, `same_host = true`)") fails and aborts as before;
- `[lab] watchdog_requeues` requeues per task (explicit here: never the shipped default), then today's
  failure; 0 turns it off; `lab revive` still runs a task that ran out; the count outlives a restart;
- any other stop is unchanged.

Fakes at the boundaries only: per-card nvidia-smi free memory and pgrep (labkit.gpuguard's
subprocess.run), the unit launcher (kill/poll/start) and `prepare`. Scheduler, guard, admission, launch
bookkeeping and the store are labd's own, on a throwaway state dir with a controlled clock.
"""

import json
import subprocess
from pathlib import Path
from unittest.mock import Mock, patch

import test_gpu_guard as guard
from labkit.core import gpu_lane
from labkit.daemon import Daemon

CAP = 3   # explicit [lab] watchdog_requeues for these tests; deliberately not the shipped default
FLOOR_LOW = 0.28   # GiB free: below the 1.5 GiB watchdog floor
OPEN = 24.0        # GiB free: room for a 4 GiB task plus the 3 GiB reserve


def named_5080():
    """A task that names the 5080 (the lane runs one task at a time, exclusive)."""
    return dict(gpu="5080", gpu_share=False)


class RequeueCase(guard.GuardCase):
    cap = CAP

    def setUp(self):
        self.free = {"5090": OPEN, "5080": OPEN}
        self.probe_error = False
        self.prepared = []   # (job, task name, lane) of every launch that reached prepare
        super().setUp()
        self.allow = self.paths.state / "allow-5080"
        self.allow.touch()
        self.paths.hosts.write_text('[hosts.desktop]\ncpus = 8\ngroups = [[0,1,2,3],[4,5,6,7]]\n'
                                    'gpu_lanes = ["5090", "5080"]\n')
        self.wire(self.d)
        probe = patch("labkit.gpuguard.subprocess.run", side_effect=self.probe)
        probe.start()
        self.addCleanup(probe.stop)

    def make_daemon(self):
        d = super().make_daemon()
        if hasattr(self, "allow"):   # a restart: the same configuration as the first daemon
            self.wire(d)
        return d

    def wire(self, d):
        """Both desktop cards, the 5080 open to agents, the explicit cap, and labd's own launch path
        down to the unit start (prepare and the unit start are faked)."""
        d.inv.lab["watchdog_requeues"] = self.cap
        d.inv.lab["gpu_5080_allow_file"] = str(self.allow)
        host = d.host("desktop")
        host.gpu_lanes = ["5090", "5080"]
        host.evict = ()
        d.launch = Daemon.launch.__get__(d)
        d.prepare = self.fake_prepare
        d.gpu.launched = Mock()
        self.freezer.start = Mock()
        self.freezer.python = "python3"

    def probe(self, argv, **kw):
        if argv[0] == "nvidia-smi":
            if self.probe_error:
                raise subprocess.TimeoutExpired(argv, 2)
            lane = {"0": "5090", "1": "5080"}[argv[argv.index("-i") + 1]]
            return subprocess.CompletedProcess(argv, 0, str(int(self.free[lane] * 1024)), "")
        if argv[:2] == ["pgrep", "-f"]:
            return subprocess.CompletedProcess(argv, 1, "", "")   # the Godot app is not running
        return subprocess.CompletedProcess(argv, 1, "", "not faked here")

    def fake_prepare(self, job, view, task, host, group, transport):
        self.prepared.append((job.id, task.name, gpu_lane(task.gpu)))
        return {"cwd": str(self.paths.state)}, {"lab": str(self.paths.state), "taskwrap": "fake"}, []

    # ------------------------------------------------------------------ helpers
    def queue(self, job, vram=4, spec=None, **kw):
        """A pending shared task that names the 5090 (as the failed render suite did)."""
        kw.setdefault("gpu", "5090")
        kw.setdefault("gpu_share", True)
        return self.pending(job, "t", 2, preempt=False, l3=False, vram_gb=vram, spec=spec, **kw)

    def start(self, job, **kw):
        """Queue it and launch it on the card it asks for through labd's scheduler."""
        self.queue(job, **kw)
        self.d.schedule()
        self.assertEqual(self.state(job, "t"), "running", self.row(job, "t")["reason"])
        self.prepared.clear()

    def starve(self, lane="5090"):
        """`lane` falls below the floor and labd's watchdog samples it."""
        self.free[lane] = FLOOR_LOW
        self.now[0] += 5
        self.d.gpu.tick()

    def job_state(self, job):
        return self.d.store.one("SELECT state FROM jobs WHERE id=?", job)["state"]

    def requeued(self, job):
        return [e for e in self.events("requeued") if e["job"] == job]

    def assert_requeued(self, job, attempt):
        row = self.row(job, "t")
        self.assertEqual(row["state"], "pending", row["reason"])
        self.assertEqual(self.job_state(job), "running")
        self.assertEqual([e for e in self.events("aborting") if e.get("job") == job], [])
        stopped = [e for e in self.events("gpu-task-stopped") if e["job"] == job]
        again = self.requeued(job)
        self.assertTrue(stopped and again)
        self.assertLess(stopped[-1]["seq"], again[-1]["seq"])   # the stop is reported first
        self.assertEqual(again[-1]["attempt"], attempt)
        self.assertTrue(again[-1]["reason"].startswith("VRAM watchdog stop"), again[-1]["reason"])
        self.assertIn(f"attempt {attempt} of {self.cap}", again[-1]["reason"])

    def assert_failed_as_before(self, job, requeues=0):
        """Failed, its job aborting, and no requeue beyond the `requeues` it had before this stop."""
        row = self.row(job, "t")
        self.assertEqual(row["state"], "failed", row["reason"])
        self.assertIn("VRAM watchdog", row["reason"])
        self.assertIn(self.job_state(job), ("aborting", "aborted"))
        self.assertEqual(len(self.requeued(job)), requeues)

    def assert_waits(self, job):
        self.assertEqual(self.state(job, "t"), "pending")
        self.assertEqual(self.prepared, [])


class WatchdogRequeueTests(RequeueCase):
    def test_a_named_card_task_requeues_waits_off_the_short_lane_and_starts_on_another_card(self):
        self.allow.unlink()   # only the 5090 is open at first
        self.start("render")
        unit = self.row("render", "t")["unit"]
        self.starve()
        self.assertEqual(self.kills(), [("kill", [unit], 10.0)])
        self.assert_requeued("render", 1)
        self.assertIn("0.28 GiB free", self.requeued("render")[0]["reason"])
        # The 5090 is still short: the requeued task is not put straight back there.
        for _ in range(2):
            self.now[0] += 60
            self.d.schedule()
            self.assert_waits("render")
        # Another card opens: it runs there although its spec named the 5090.
        self.allow.touch()
        self.d.schedule()
        self.assertEqual(self.prepared, [("render", "t", "5080")])
        self.assertEqual(self.state("render", "t"), "running")

    def test_a_task_that_named_the_5080_requeues_and_runs_on_the_5090(self):
        # No older rule moves a 5080 task: only the requeue's "any open card" takes it elsewhere.
        self.free["5090"] = 2.0   # short for 4 + 3 GiB, above the floor
        self.start("display", **named_5080())
        self.starve("5080")
        self.assert_requeued("display", 1)
        self.now[0] += 60
        self.d.schedule()   # both cards short: it waits, and not on the 5080 that stopped it
        self.assert_waits("display")
        self.free["5090"] = OPEN
        self.now[0] += 60
        self.d.schedule()
        self.assertEqual(self.prepared, [("display", "t", "5090")])

    def test_a_task_labd_moved_to_the_5080_and_stopped_there_requeues_and_runs_on_the_5090(self):
        self.free["5090"] = 2.0   # 4 + 3 GiB needed: the 5090 is short, labd moves it to the 5080
        self.queue("render")
        self.d.schedule()
        self.assertEqual(self.prepared, [("render", "t", "5080")])
        self.prepared.clear()
        self.starve("5080")
        self.assert_requeued("render", 1)
        self.assertIn("5080 VRAM watchdog", self.requeued("render")[0]["reason"])
        self.now[0] += 60
        self.d.schedule()   # both cards short
        self.assert_waits("render")
        self.free["5090"] = OPEN   # the 5090 frees; the 5080 that stopped it stays short
        self.now[0] += 60
        self.d.schedule()
        self.assertEqual(self.prepared, [("render", "t", "5090")])

    def test_taskwrap_watchdog_cause_read_by_the_poll_requeues(self):
        # The task-local watcher persisted its cause and killed its unit (no rc.json).
        self.start("wrapped")
        lab = Path(self.d.lab_dir(self.row("wrapped", "t")))
        lab.mkdir(parents=True, exist_ok=True)
        (lab / "gpu-failure.json").write_text(json.dumps(dict(
            reason="5090 VRAM watchdog: 0.40 GiB free, below 1.5 GiB safety floor", at=0)))
        self.d.poll_tasks(force=True)
        self.assert_requeued("wrapped", 1)
        self.assertIn("0.40 GiB free", self.requeued("wrapped")[0]["reason"])

    def test_launcher_rc_gpu_failure_cannot_sample_requeues(self):
        # A remote-style end: the launcher reports rc.json's gpu_failure ("cannot sample" is a watchdog stop).
        self.start("sampled")
        cause = "5090 VRAM watchdog: cannot sample free VRAM: nvidia-smi failed"
        self.freezer.poll = lambda entries: {unit: (dict(rc=1, gpu_failure=cause), False) for unit, _ in entries}
        self.d.poll_tasks(force=True)
        self.assert_requeued("sampled", 1)
        self.assertIn("cannot sample free VRAM", self.requeued("sampled")[0]["reason"])

    def test_labds_own_cannot_sample_stop_requeues(self):
        self.start("blind")
        self.probe_error = True
        self.now[0] += 5
        self.d.gpu.tick()
        self.assert_requeued("blind", 1)

    def test_a_timing_jobs_task_fails_and_aborts_while_a_peer_on_the_same_lane_requeues(self):
        self.start("timed", spec=dict(timing=["measure"]), submitted=1)
        self.start("plain", submitted=2)
        units = sorted(self.row(job, "t")["unit"] for job in ("plain", "timed"))
        self.starve()
        self.assertEqual(sorted(self.kills()[0][1]), units)
        self.assert_failed_as_before("timed")
        self.assertEqual(len([e for e in self.events("gpu-task-stopped") if e["job"] == "timed"]), 1)
        self.assert_requeued("plain", 1)   # judged on its own: the timing job's abort is not its

    def test_a_same_host_job_is_a_timing_job_here_and_is_not_requeued(self):
        # README ("One host only"): "a timing job (`timing`, `same_host = true`)".
        self.start("compare", spec=dict(same_host=True))
        self.starve()
        self.assert_failed_as_before("compare")

    def test_an_opted_out_or_local_task_is_requeued_but_keeps_its_card(self):
        for job, kw in (("pinned", dict(gpu_fallback=False)), ("local", dict(local_only=True))):
            with self.subTest(job=job):
                self.free["5080"] = OPEN
                self.start(job, **named_5080(), **kw)
                self.starve("5080")
                self.assert_requeued(job, 1)
                self.now[0] += 60
                self.d.schedule()   # the 5090 is open, but this task may not leave the 5080
                self.assert_waits(job)
                self.free["5080"] = OPEN
                self.now[0] += 60
                self.d.schedule()
                self.assertEqual(self.prepared, [(job, "t", "5080")])
                self.d.store.x("DELETE FROM tasks")
                self.d.store.x("DELETE FROM jobs")
                self.prepared.clear()

    def test_a_watchdog_stop_whose_kill_failed_leaves_the_task_running(self):
        # Requeueing a task whose unit still runs would run it twice.
        self.start("stuck")
        self.freezer.kill = Mock(side_effect=RuntimeError("systemctl timed out"))
        self.starve()
        self.assertEqual(self.state("stuck", "t"), "running")
        self.assertEqual(self.requeued("stuck"), [])
        self.assertEqual(self.job_state("stuck"), "running")

    def test_a_stop_that_is_not_a_watchdog_stop_fails_as_before(self):
        self.start("faulted")
        self.d.gpu.stop_gpu_tasks("desktop", dict(source="kernel", line="NVRM: Xid (PCI:0000:01:00): 79"))
        self.assertEqual(self.state("faulted", "t"), "failed")
        self.assertIn(self.job_state("faulted"), ("aborting", "aborted"))
        self.assertEqual(self.requeued("faulted"), [])
        self.assertEqual(len(self.events("gpu-task-stopped")), 1)


class RequeueCapTests(RequeueCase):
    def relaunch(self, job):
        """The 5090 recovers and labd starts the requeued task again."""
        self.free["5090"] = OPEN
        self.now[0] += 60
        self.d.schedule()
        self.assertEqual(self.state(job, "t"), "running", self.row(job, "t")["reason"])

    def test_after_the_configured_requeues_the_next_stop_fails_and_aborts(self):
        self.allow.unlink()   # one card: every run is on the 5090
        self.start("render")
        for attempt in range(1, CAP + 1):
            self.starve()
            self.assert_requeued("render", attempt)
            self.relaunch("render")
        self.starve()
        self.assert_failed_as_before("render", requeues=CAP)
        self.assertEqual(len(self.events("gpu-task-stopped")), CAP + 1)

    def test_zero_turns_the_requeue_off(self):
        self.d.inv.lab["watchdog_requeues"] = 0
        self.start("render")
        self.starve()
        self.assert_failed_as_before("render")

    def test_lab_revive_still_runs_a_task_that_ran_out(self):
        self.cap = 1
        self.d.inv.lab["watchdog_requeues"] = 1
        self.allow.unlink()
        self.start("render")
        self.starve()
        self.assert_requeued("render", 1)
        self.relaunch("render")
        self.starve()
        self.assert_failed_as_before("render", requeues=1)
        self.d.finish_jobs()   # labd settles the aborting job
        self.assertEqual(self.job_state("render"), "aborted")
        self.d.revive("render")
        self.assertEqual(self.state("render", "t"), "pending")
        self.assertEqual(self.job_state("render"), "running")
        self.relaunch("render")

    def test_the_count_survives_a_daemon_restart(self):
        self.cap = 1
        self.d.inv.lab["watchdog_requeues"] = 1
        self.allow.unlink()
        self.start("render")
        self.starve()
        self.assert_requeued("render", 1)
        self.d.store.db.close()
        self.d = self.make_daemon()   # a fresh labd on the same state dir and configuration
        self.relaunch("render")
        self.starve()
        self.assert_failed_as_before("render", requeues=1)

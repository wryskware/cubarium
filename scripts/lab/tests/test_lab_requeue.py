"""LAB-REQUEUE (Wrysk 2026-12-07): when a VRAM watchdog kills a task, labd re-queues it by itself, on
any open card, for jobs that are not timings. Expectations from the brief:

- a `VRAM watchdog:` stop (the free-VRAM floor, or "cannot sample free VRAM") of a task outside any timing
  job goes back to pending and its job keeps running; a timing job's task fails and its job aborts;
- the requeued task may take any card even if it named one, and only through normal admission, so the
  lane that stopped it gets it back only once it has its budget plus the 3 GiB reserve free;
- a cargo-test nextest run leaves out the tests that already passed;
- at most [lab] watchdog_requeues (default 2) per task, then today's failure; `lab revive` still works;
- events `gpu-task-stopped` then `requeued` (reason starts `VRAM watchdog stop`, with the attempt number);
  `lab status` shows that reason while the task waits.

Fake units, a fake nvidia-smi and isolated sqlite state; never the live daemon.
"""

import json
from pathlib import Path
import subprocess
from unittest.mock import patch

import test_gpu_guard as guard
from labkit import cli
from labkit.core import Task

LOG = """\
        PASS [   5.989s] (1/3) cubarium-gpu wgpu_backend::render_core::core_tests::far_split::grows
        PASS [   1.000s] (2/3) cubarium::it hosted::frame
"""
COMMAND = ["cargo", "nextest", "run", "-p", "cubarium-gpu", "--no-fail-fast"]


def suite(name="test", gpu="5090", **kw):
    """A cargo-test nextest task as the cargo-test kind plans it (snaprun around the command)."""
    argv = ["python3", "snaprun.py", "--commit", "abc", "--out", "{out}", "--", *COMMAND]
    remote = ["{python}", "{lab}/snaprun.py", "--commit", "abc", "--out", "{out}", "--", *COMMAND]
    return Task(name=name, argv=argv, remote_argv=remote, threads=2, mem_gb=1, gpu=gpu, gpu_share=True,
                vram_gb=4, **kw)


class RequeueCase(guard.GuardCase):
    def setUp(self):
        super().setUp()
        self.free_gb = 32.0
        self.probe_error = False
        probe = patch("labkit.gpuguard.subprocess.run", side_effect=self.probe)
        probe.start()
        self.addCleanup(probe.stop)

    def probe(self, argv, **kwargs):
        if argv[:2] == ["nvidia-smi", "--query-gpu=memory.free"]:
            if self.probe_error:
                raise subprocess.TimeoutExpired(argv, 3)
            return subprocess.CompletedProcess(argv, 0, str(int(self.free_gb * 1024)), "")
        return subprocess.CompletedProcess(argv, 1, "", "not faked here")

    def start(self, job, task, kind="cargo-test", spec=None, log=True):
        """`task` running on the desktop's 5090 in a running job of `kind`."""
        self.job(job, kind=kind, **(spec or {}))
        self.d.store.x("INSERT INTO tasks(job,name,seq,state,spec,host,grp,started,unit,launcher,live,attempts) "
                       "VALUES(?,?,?,?,?,?,?,?,?,?,?,?)", job, task.name, 0, "running", json.dumps(task.to_dict()),
                       "desktop", -1, self.now[0], f"u-{job}-{task.name}", "systemd",
                       json.dumps(dict(since=self.now[0])), 1)
        if log:
            out = self.paths.runs / job / task.name
            out.mkdir(parents=True, exist_ok=True)
            (out / "stderr.log").write_text(LOG)

    def low_vram(self):
        """The 5090 falls below the 1.5 GiB floor and the daemon's watchdog samples it."""
        self.free_gb = 0.28
        self.now[0] += 5
        self.d.gpu.tick()

    def rerun(self, job, name="test"):
        """The requeued task is launched again (as a schedule pass would) and runs."""
        self.d.store.update("tasks", dict(job=job, name=name), state="running", host="desktop",
                            unit=f"u-{job}-{name}", started=self.now[0], live=json.dumps(dict(since=self.now[0])))

    def spec(self, job, name="test"):
        return json.loads(self.row(job, name)["spec"])

    def job_state(self, job):
        return self.d.store.one("SELECT state FROM jobs WHERE id=?", job)["state"]


class RequeueTests(RequeueCase):
    def test_a_watchdog_stop_requeues_the_task_and_its_job_runs_on(self):
        self.start("render", suite())
        self.low_vram()
        self.assertEqual(self.kills(), [("kill", ["u-render-test"], 10.0)])
        row = self.row("render", "test")
        self.assertEqual(row["state"], "pending")
        self.assertEqual(self.job_state("render"), "running")
        self.assertEqual(self.events("aborting"), [])
        self.assertTrue(row["reason"].startswith("requeued: VRAM watchdog stop"))
        self.assertIn("5090 VRAM watchdog: 0.28 GiB free", row["reason"])
        # The stop is still reported, then the requeue, with its attempt number.
        stopped, requeued = self.events("gpu-task-stopped"), self.events("requeued")
        self.assertEqual(len(stopped), 1)
        self.assertEqual(len(requeued), 1)
        self.assertLess(stopped[0]["seq"], requeued[0]["seq"])
        self.assertTrue(requeued[0]["reason"].startswith("VRAM watchdog stop"))
        self.assertEqual(requeued[0]["attempt"], 1)
        self.assertIn("attempt 1 of 2", requeued[0]["reason"])

    def test_the_requeued_task_may_take_any_card_and_leaves_out_tests_that_passed(self):
        self.start("render", suite())
        self.low_vram()
        spec = self.spec("render")
        self.assertIs(spec["gpu"], True)   # the 5090 it named became any card
        for argv in (spec["argv"], spec["remote_argv"]):
            self.assertIn("--resume-skip", argv)
            self.assertEqual(argv[argv.index("--") + 1:], COMMAND)
        self.assertIn("2 tests that passed are left out", self.row("render", "test")["reason"])

    def test_a_task_that_opted_out_of_moving_keeps_its_card_but_is_still_requeued(self):
        self.start("render", suite(gpu_fallback=False))
        self.low_vram()
        self.assertEqual(self.state("render", "test"), "pending")
        self.assertEqual(self.spec("render")["gpu"], "5090")

    def test_the_card_that_stopped_it_takes_it_back_only_once_its_vram_is_free(self):
        self.start("render", suite(), log=False)
        self.low_vram()
        self.assertEqual(self.state("render", "test"), "pending")
        self.d.schedule()   # still 0.28 GiB free: admission refuses the 5090
        self.assertEqual(self.launched, [])
        self.assertEqual(self.state("render", "test"), "pending")
        self.assertIn("VRAM", self.row("render", "test")["reason"])
        self.free_gb = 32.0
        self.now[0] += 60
        self.d.schedule()
        self.assertEqual([(job, name) for job, name, *_ in self.launched], [("render", "test")])

    def test_status_shows_the_requeue_reason_while_the_task_waits(self):
        self.start("render", suite(), log=False)
        self.low_vram()
        self.d.schedule()   # a wait reason replaces the row's reason
        self.assertFalse(self.row("render", "test")["reason"].startswith("requeued:"))
        job = self.d.store.one("SELECT * FROM jobs WHERE id='render'")
        item = next(i for i in cli.task_rows(self.d.store, job, self.now[0]) if i["name"] == "test")
        self.assertEqual(item["state"], "pending")
        self.assertIn("requeued: VRAM watchdog stop, attempt 1 of 2", item["reason"])
        self.assertIn("0.28 GiB free", item["reason"])

    def test_a_cannot_sample_stop_counts_as_a_watchdog_stop(self):
        self.start("render", suite(), log=False)
        self.probe_error = True
        self.now[0] += 5
        self.d.gpu.tick()
        row = self.row("render", "test")
        self.assertEqual(row["state"], "pending")
        self.assertIn("cannot sample free VRAM", row["reason"])
        self.assertEqual(self.job_state("render"), "running")

    def test_a_timing_jobs_task_fails_and_its_job_aborts_as_before(self):
        self.start("timed", suite(meta=dict(timing=True)), kind="command", log=False)
        self.low_vram()
        row = self.row("timed", "test")
        self.assertEqual(row["state"], "failed")
        self.assertIn("5090 VRAM watchdog", row["reason"])
        self.assertEqual(self.events("requeued"), [])
        self.assertEqual(len(self.events("gpu-task-stopped")), 1)
        self.assertIn(self.job_state("timed"), ("aborting", "aborted"))

    def test_past_the_limit_the_task_fails_and_the_job_aborts(self):
        self.start("render", suite(), kind="command", log=False)
        for attempt in (1, 2):
            self.low_vram()
            self.assertEqual(self.state("render", "test"), "pending", attempt)
            self.assertEqual(self.events("requeued")[-1]["attempt"], attempt)
            self.free_gb = 32.0
            self.rerun("render")
        self.low_vram()
        row = self.row("render", "test")
        self.assertEqual(row["state"], "failed")
        self.assertEqual(len(self.events("requeued")), 2)
        self.assertEqual(len(self.events("gpu-task-stopped")), 3)
        self.assertIn(self.job_state("render"), ("aborting", "aborted"))

    def test_the_limit_comes_from_the_lab_config_and_zero_turns_it_off(self):
        self.d.inv.lab["watchdog_requeues"] = 0
        self.start("render", suite(), kind="command", log=False)
        self.low_vram()
        self.assertEqual(self.state("render", "test"), "failed")
        self.assertEqual(self.events("requeued"), [])

    def test_lab_revive_still_runs_a_task_that_ran_out_of_requeues_and_counts_again(self):
        self.d.inv.lab["watchdog_requeues"] = 1
        self.start("render", suite(), kind="command")
        self.low_vram()
        self.free_gb = 32.0
        self.rerun("render")
        self.low_vram()
        self.assertEqual(self.state("render", "test"), "failed")
        # The job aborts through its kind's progress; finish that here as labd would.
        self.d.store.update("jobs", dict(id="render"), state="aborted")
        self.d.revive("render")
        row = self.row("render", "test")
        self.assertEqual(row["state"], "pending")
        self.assertIn("VRAM watchdog stop", row["reason"])
        self.assertEqual(self.job_state("render"), "running")
        # The revived run has its own requeue again.
        self.rerun("render")
        self.low_vram()
        self.assertEqual(self.state("render", "test"), "pending")

    def test_a_stop_that_is_not_a_vram_watchdog_fails_the_task_as_before(self):
        self.start("render", suite(), kind="command", log=False)
        self.d.gpu.stop_gpu_tasks("desktop", dict(source="fixture", line="Xid 79"))
        self.assertEqual(self.state("render", "test"), "failed")
        self.assertEqual(self.events("requeued"), [])

    def test_every_task_the_stop_hit_is_requeued_on_its_own_count(self):
        self.start("a", suite(), log=False)
        self.start("b", suite(), log=False)
        self.low_vram()
        self.assertEqual(sorted(self.kills()[0][1]), ["u-a-test", "u-b-test"])
        self.assertEqual((self.state("a", "test"), self.state("b", "test")), ("pending", "pending"))
        self.assertEqual(sorted(e["job"] for e in self.events("requeued")), ["a", "b"])

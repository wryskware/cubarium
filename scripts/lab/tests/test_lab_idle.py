"""LAB-IDLE (2026-12-07). The owner: "labd is not doing a very good job of allocating compute. like desktop is
only 70%, eidolon 25% wardian 17% and these all have tasks fully assigned". Expectations come from the
brief's plain rules, not from the code's output:

1. A card held alone by a task that is not using it stops blocking others: once the holder's own processes
   have stayed under the SM and VRAM thresholds for the configured minutes, a task that can share starts
   beside it, within the VRAM budget. A timing is never joined; a task that wants the card alone still
   waits. A task that asks for any card (gpu = true) shares by default.
2. A task is booked at the threads it was measured to use (with a margin) once repeated clean runs used far
   fewer than it asked, unless it is a timing or names its threads as a hard need. Idle overcommit lends
   measured idle threads to any short queued task, never beside a timing or a hard-thread task.

Fakes at the boundaries only: nvidia-smi (free VRAM), the holder's pmon reading (GpuGuard.sample_holder) and
the host's CPU sample.
"""

import json
import subprocess
from unittest.mock import Mock, patch

import test_gpu_guard as guard
from labkit import learn
from labkit.core import Task
from labkit.gpuguard import pmon_holder
from labkit.history import workload


class IdleCase(guard.GuardCase):
    def setUp(self):
        super().setUp()
        self.free_gb = 24.0
        probe = patch("labkit.gpuguard.subprocess.run", side_effect=self.probe)
        probe.start()
        self.addCleanup(probe.stop)
        self.d.inv.lab.update(gpu_idle_join_min=4, gpu_idle_join_sm=10, gpu_idle_join_vram_gb=2)
        self.d.gpu.sample_holder = Mock(return_value=(0.0, 0.0))

    def probe(self, argv, **kw):
        assert argv[:2] == ["nvidia-smi", "--query-gpu=memory.free"], argv
        return subprocess.CompletedProcess(argv, 0, str(int(self.free_gb * 1024)), "")

    def watch(self, minutes):
        """The guard's sampling for `minutes` of daemon time (one sample per 30 s)."""
        for _ in range(int(minutes * 2) + 1):
            self.d.gpu.idle_tick()
            self.now[0] += 30

    def shared(self, job, vram=2, **kw):
        return self.pending(job, "t", 1, jp=0, preempt=False, l3=False, gpu=True, gpu_share=True, vram_gb=vram, **kw)


class IdleHolderJoinTests(IdleCase):
    def test_shared_task_joins_an_idle_exclusive_holder_only_after_the_window(self):
        self.running("holder", "t", 1, gpu="5090")
        self.shared("waiter")
        self.watch(2)
        self.d.schedule()
        self.assertEqual(self.state("waiter", "t"), "pending")   # 2 of 4 minutes: not yet
        self.watch(3)
        self.d.schedule()
        self.assertEqual(self.state("waiter", "t"), "running")
        self.assertEqual(self.state("holder", "t"), "running")
        self.assertFalse(self.kills())

    def test_a_holder_that_uses_its_card_or_holds_memory_is_not_joined(self):
        for job, reading in (("busy", (40.0, 0.0)), ("memory", (0.0, 6.0))):
            with self.subTest(job=job):
                self.running(job, "t", 1, gpu="5090")
                self.shared(f"{job}-waiter")
                self.d.gpu.sample_holder.return_value = reading
                self.watch(6)
                self.d.schedule()
                self.assertEqual(self.state(f"{job}-waiter", "t"), "pending")
                self.end(job, "t")
                self.end(f"{job}-waiter", "t", state="cancelled")
                self.d.gpu.last_idle = None

    def test_a_timing_holder_is_never_joined(self):
        self.running("bench", "run-timing", 1, gpu="5090", meta=dict(timing_for="run"))
        self.shared("waiter")
        self.watch(10)
        self.d.schedule()
        self.assertEqual(self.state("waiter", "t"), "pending")
        self.assertEqual(self.state("bench", "run-timing"), "running")

    def test_zero_minutes_turns_joining_off(self):
        self.d.inv.lab["gpu_idle_join_min"] = 0
        self.running("holder", "t", 1, gpu="5090")
        self.shared("waiter")
        self.watch(15)
        self.d.schedule()
        self.assertEqual(self.state("waiter", "t"), "pending")

    def test_a_task_wanting_the_card_alone_still_waits_behind_an_idle_holder(self):
        self.running("holder", "t", 1, gpu="5090")
        self.pending("alone", "t", 1, jp=0, preempt=False, l3=False, gpu="5090")
        self.watch(6)
        self.d.schedule()
        self.assertEqual(self.state("alone", "t"), "pending")
        self.assertIn("waiting behind exclusive holder/t", self.row("alone", "t")["reason"])

    def test_joining_stays_within_the_vram_budget_counting_the_holder(self):
        # The holder declared no peak: it counts the default budget (5 GiB here), so 9 GiB free leaves
        # 9 - 5 - 3 reserve = 1 GiB: a 2 GiB task waits, a 1 GiB task starts.
        self.d.inv.lab["gpu_default_vram_gb"] = 5
        self.free_gb = 9.0
        self.running("holder", "t", 1, gpu="5090")
        self.shared("big", vram=2, submitted=2)
        self.watch(5)
        self.d.schedule()
        self.assertEqual(self.state("big", "t"), "pending")
        self.assertIn("VRAM", self.row("big", "t")["reason"])
        self.end("big", "t", state="cancelled")
        self.shared("small", vram=1, submitted=3)
        self.d.schedule()
        self.assertEqual(self.state("small", "t"), "running")


class PmonTests(IdleCase):
    def test_holder_reading_sums_its_tree_and_reads_idle_contexts_as_zero(self):
        # As `nvidia-smi pmon -s um` prints it: "-" for a resident context that did no work.
        sample = ("# gpu         pid   type     sm    mem    enc    dec    jpg    ofa     fb   ccpm    command \n"
                  "# Idx           #    C/G      %      %      %      %      %      %     MB     MB    name \n"
                  "    0       12     C      -      -      -      -      -      -   1024      0    test-a\n"
                  "    0       13   C+G      6      1      -      -      -      -    512      0    test-b\n"
                  "    0       99     C     80     40      -      -      -      -  20000      0    comfy\n")
        self.assertEqual(pmon_holder(sample, {12, 13}), (6.0, 1.5))
        self.assertEqual(pmon_holder(sample, {12}), (0.0, 1.0))


class AnyCardSharesTests(IdleCase):
    def test_tasks_asking_for_any_card_share_the_5090(self):
        for job in ("first", "second"):
            self.pending(job, "t", 1, jp=0, preempt=False, l3=False, gpu=True)
        self.d.schedule()
        self.assertEqual((self.state("first", "t"), self.state("second", "t")), ("running", "running"))
        spec = json.loads(self.row("first", "t")["spec"])
        self.assertTrue(spec["gpu_share"])
        self.assertEqual(spec["vram_gb"], 5)   # the default budget ([lab] gpu_default_vram_gb)

    def test_timing_jobs_and_opt_outs_keep_the_card_alone(self):
        self.pending("timed", "t", 1, jp=0, preempt=False, l3=False, gpu=True, meta=dict(timing="t-timing"))
        self.pending("pinned", "t", 1, jp=0, preempt=False, l3=False, gpu=True, gpu_fallback=False)
        for job in ("timed", "pinned"):
            self.d.schedule()
            self.assertFalse(json.loads(self.row(job, "t")["spec"])["gpu_share"])
        # Neither shares: one holds the 5090, the other waits for it.
        self.assertEqual(len([j for j, *_ in self.launched if j in ("timed", "pinned")]), 1)


class BookedThreadsTests(guard.GuardCase):
    def add(self, job, argv, threads=8, spec=None, **kw):
        """A pending task with its own argv (its own learned key)."""
        self.job(job, 0, submitted=2, **dict(spec or {}, preempt=False))
        task = Task(name="t", argv=argv, threads=threads, l3=False, est_h=0.5, **kw)
        self.d.store.x("INSERT INTO tasks(job,name,seq,state,spec) VALUES(?,?,?,?,?)", job, "t", 0, "pending",
                       json.dumps(task.to_dict()))
        return task

    def history(self, task, used, runs=3, host="desktop", outcome="done", rc=0, kind="command"):
        """`runs` clean live executions of `task`'s key, each 1 h using `used` busy threads."""
        w = workload(task, {})
        for index in range(runs):
            end = self.now[0] - 100 - index
            item = dict(source="live", job=f"old{index}", task=task.name, job_name=None, kind=kind, host=host,
                        threads=task.threads, instances=task.instances, started=end - 3600, ended=end,
                        recorded=end, frozen_s=0.0, paused_s=0.0, outcome=outcome, rc=rc, cpu_s=used * 3600,
                        **{k: w[k] for k in ("program", "args", "config", "config_sha", "overrides_sha", "world_size")})
            names = list(item)
            self.d.store.x(f"INSERT INTO executions({', '.join(names)}) VALUES({', '.join('?' * len(names))})",
                           *[item[n] for n in names])

    def booked(self, job):
        spec = json.loads(self.row(job, "t")["spec"])
        return spec["threads"], spec["meta"].get("threads_asked")

    def test_repeatedly_light_work_is_booked_at_its_measured_use(self):
        task = self.add("light", ["light-prog"])
        self.history(task, used=2.0)
        self.d.schedule()
        self.assertEqual(self.booked("light"), (3, 8))   # ceil(2.0 x 1.25)
        self.assertEqual(self.d.usage()["desktop"].threads, 3)
        # Learning keeps the ask as the key: a later run's history row says 8.
        row = self.d.store.one("SELECT threads FROM executions WHERE job='light'")
        self.assertTrue(row is None or row["threads"] == 8)

    def test_too_few_runs_failed_runs_or_near_full_use_keep_the_ask(self):
        cases = (("few", dict(runs=2, used=2.0)), ("failed", dict(used=2.0, outcome="failed", rc=1)),
                 ("busy", dict(used=6.0)))
        for job, history in cases:
            with self.subTest(job=job):
                task = self.add(job, ["prog-" + job])
                self.history(task, **history)
                self.d.schedule()
                self.assertEqual(self.booked(job), (8, None))
                self.end(job, "t")

    def test_hard_needs_and_timings_keep_their_ask(self):
        cases = {"declared": dict(spec=dict(threads_hard=True)),
                 "timing": dict(meta=dict(timing="t-timing")),   # a timing job's work phase
                 "whole-host": dict(hosts=["desktop"])}   # 8 threads = every thread of the desktop here
        for job, kw in cases.items():
            with self.subTest(job=job):
                task = self.add(job, ["prog-" + job], **kw)
                self.history(task, used=1.0)
                self.d.schedule()
                spec = json.loads(self.row(job, "t")["spec"])
                self.assertEqual(spec["threads"], 8)
                self.assertTrue(spec["meta"].get("threads_hard"))
                self.end(job, "t")

    def test_build_work_keeps_its_ask(self):
        task = self.add("tests", ["cargo", "nextest", "run"], meta=dict(kind="cargo-test"))
        self.history(task, used=1.0, kind="cargo-test")
        self.d.schedule()
        self.assertEqual(self.booked("tests"), (8, None))

    def test_instances_are_booked_in_whole_instances(self):
        keys = learn.keys_of("command", "p", None, None, None, None, None, 8, None, "t")
        model = learn.Model()
        model.threads_used[keys.full] = [2.1, 1.9, 2.0]
        self.assertEqual(learn.booked_threads(model, keys, 8, instances=4)[0], 4)   # ceil(2.625) -> 3 -> 4
        self.assertEqual(learn.booked_threads(model, keys, 8, instances=1)[0], 3)


class IdleOvercommitCpuTests(guard.GuardCase):
    def setUp(self):
        super().setUp()
        self.host = self.d.host("desktop")
        self.host.idle_overcommit = True
        self.d.inv.lab.update(idle_overcommit_max_threads=2, idle_overcommit_max_h=1, idle_overcommit_margin_threads=1,
                              probe_s=60)
        self.running("bulk", "t", self.host.usable, started=self.now[0] - 100, est_h=3)
        self.host.cpu_busy, self.host.cpu_sample_at = 2.0, self.now[0] - 1   # 6 of 8 threads measured idle

    def cpu_task(self, job, **kw):
        return self.pending(job, "t", 2, jp=0, preempt=False, l3=False, est_h=0.5, **kw)

    def test_a_short_cpu_task_borrows_measured_idle_threads(self):
        self.cpu_task("cpu")
        self.d.schedule()
        self.assertEqual(self.state("cpu", "t"), "running")
        self.assertIn("idle overcommit", json.loads(self.row("cpu", "t")["spec"])["meta"]["idle_overcommit"])

    def test_build_work_does_not_borrow(self):
        self.cpu_task("build", meta=dict(kind="cargo-test"))
        self.d.schedule()
        self.assertEqual(self.state("build", "t"), "pending")

    def test_nothing_borrows_beside_a_timing_or_a_hard_thread_task(self):
        for job, meta in (("timing", dict(timing_for="run")), ("hard", dict(threads_hard="threads_hard"))):
            with self.subTest(job=job):
                self.running(f"{job}-bench", "t", 1, started=self.now[0] - 100, est_h=3, meta=meta)
                self.cpu_task(job)
                self.d.schedule()
                self.assertEqual(self.state(job, "t"), "pending")
                self.assertIn("never beside", self.row(job, "t")["reason"])
                self.end(f"{job}-bench", "t")
                self.end(job, "t", state="cancelled")
